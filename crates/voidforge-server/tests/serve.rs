//! `voidforge-server serve` as a process (Technical Plan P3.4s; decision log D-050): the real
//! binary over a seeded `_sqlx_test_*` database and a dex stand-in, stopped with real signals.
//! The cases are the slice's proof contract: restart with the same epoch and a continuing game
//! time, recovery from the shutdown snapshot, the refusals, dex down, a request in flight at
//! shutdown, a second signal, SIGKILL, and the host dying while serving. These need Postgres, so
//! they are `#[ignore]`d outside the database stage (`just db-test`, the CI `database` job).
//!
//! Every wait is bounded: a child that doesn't print `ready:` or doesn't exit in time is killed,
//! and the test fails rather than hangs. The dex stand-in and every HTTP call run on threads of
//! their own, so a blocking wait on the child never starves them.

use crate::common;

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::dex::{Dex, TestKey, claims, discovery, jwks};
use serde_json::{Value, json};
use sqlx::PgPool;

const BIN: &str = env!("CARGO_BIN_EXE_voidforge-server");

/// The epoch the tests seed with: 2025-10-09T08:53:20Z, in the past, so game time runs.
const EPOCH: i64 = 1_760_000_000_000;
/// The window's ends (D-050), as the contract's numbers.
const EPOCH_END: i64 = 4_102_444_800_000;

/// How long a child may take to print `ready:` or to exit.
const PATIENCE: Duration = Duration::from_secs(30);

const ALICE_SUB: &str = "CgVhbGljZRIFbG9jYWw";
/// A command the core refuses (no such ship build), so it's a durable record without needing to
/// know any ID.
const COMMAND: &str = r#"{"type":"cancel_ship_build","payload":{"ship_build_id":1}}"#;

fn url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").expect("the database stage sets DATABASE_URL");
    let db = pool.connect_options().get_database().unwrap().to_owned();
    format!("{}/{db}", base.rsplit_once('/').unwrap().0)
}

fn rules_path() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rules/v0")
        .to_str()
        .unwrap()
        .to_owned()
}

/// `seed` with a small universe and `epoch`; its exit code.
fn seed(url: &str, epoch: i64) -> i32 {
    let out = Command::new(BIN)
        .args([
            "seed",
            "--seed",
            "7",
            "--players",
            "10",
            "--rules",
            &rules_path(),
        ])
        .args(["--epoch-unix-ms", &epoch.to_string(), "--json"])
        .env("VOIDFORGE_DATABASE_URL", url)
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    out.status.code().unwrap()
}

// --- The dex stand-in, on a thread of its own ---

struct DexServer {
    dex: Arc<Dex>,
    key: TestKey,
    issuer: String,
}

impl DexServer {
    /// A stand-in on a free port.
    fn start() -> Self {
        Self::on(std::net::TcpListener::bind("127.0.0.1:0").unwrap())
    }

    /// A stand-in on `listener`.
    fn on(listener: std::net::TcpListener) -> Self {
        let addr = listener.local_addr().unwrap();
        let issuer = format!("http://{addr}/dex");
        let dex = Arc::new(Dex::default());
        let key = TestKey::new("k1");
        *dex.keys.lock().unwrap() = vec![key.jwk.clone()];
        *dex.issuer.lock().unwrap() = issuer.clone();
        let state = dex.clone();
        listener.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let router = axum::Router::new()
                    .route(
                        "/dex/.well-known/openid-configuration",
                        axum::routing::get(discovery),
                    )
                    .route("/dex/keys", axum::routing::get(jwks))
                    .with_state(state);
                axum::serve(listener, router).await.unwrap();
            });
        });
        Self { dex, key, issuer }
    }

    fn token(&self, sub: &str) -> String {
        let mut c = claims(&self.issuer);
        c["sub"] = json!(sub);
        self.key.sign(&c)
    }
}

// --- HTTP, on a thread of its own per call ---

#[derive(Debug)]
struct Reply {
    status: u16,
    retry_after: Option<String>,
    body: Value,
}

/// A request started on its own thread: `Err` when the connection failed.
fn request(
    method: &'static str,
    url: String,
    token: Option<String>,
    key: Option<&'static str>,
) -> JoinHandle<Result<Reply, String>> {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let client = reqwest::Client::new();
            let mut r = match method {
                "POST" => client
                    .post(&url)
                    .header("content-type", "application/json")
                    .body(COMMAND),
                _ => client.get(&url),
            };
            if let Some(t) = token {
                r = r.bearer_auth(t);
            }
            if let Some(k) = key {
                r = r.header("idempotency-key", k);
            }
            let response = r
                .timeout(PATIENCE)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get("retry-after")
                .map(|v| v.to_str().unwrap().to_owned());
            let text = response.text().await.map_err(|e| e.to_string())?;
            Ok(Reply {
                status,
                retry_after,
                body: serde_json::from_str(&text).unwrap_or(Value::String(text)),
            })
        })
    })
}

fn call(
    method: &'static str,
    url: String,
    token: Option<String>,
    key: Option<&'static str>,
) -> Reply {
    request(method, url, token, key).join().unwrap().unwrap()
}

// --- The process ---

struct Serve {
    child: Child,
    addr: String,
    ready: String,
    stderr: Arc<Mutex<String>>,
}

/// Starts `serve` and waits (bounded) for its `ready:` line.
fn serve(url: &str, issuer: &str, extra: &[&str]) -> Serve {
    wait_ready(spawn_serve(url, issuer, extra, &[]))
}

/// Waits (bounded) for a spawned `serve`'s `ready:` line, and fills in its address.
fn wait_ready((mut s, rx): (Serve, mpsc::Receiver<String>)) -> Serve {
    let ready = loop {
        match rx.recv_timeout(PATIENCE) {
            Ok(line) if line.starts_with("ready: ") => break line,
            Ok(_) => {}
            Err(_) => {
                let _ = s.child.kill();
                let status = s.child.wait().unwrap();
                panic!("no ready line ({status}); stderr:\n{}", s.stderr());
            }
        }
    };
    s.addr = ready
        .strip_prefix("ready: listening on ")
        .and_then(|r| r.split(',').next())
        .unwrap()
        .to_owned();
    s.ready = ready;
    s
}

/// Starts `serve` with `env` added, without waiting: a `Serve` with no address yet, and its stdout
/// lines.
fn spawn_serve(
    url: &str,
    issuer: &str,
    extra: &[&str],
    env: &[(&str, &str)],
) -> (Serve, mpsc::Receiver<String>) {
    let mut child = Command::new(BIN)
        .args(["serve", "--database-url", url, "--rules", &rules_path()])
        // A test's own --bind replaces the free port.
        .args(if extra.contains(&"--bind") {
            &[][..]
        } else {
            &["--bind", "127.0.0.1:0"][..]
        })
        .args(["--issuer", issuer, "--audience", "voidforge-cli"])
        .args(extra)
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("DATABASE_URL")
        .env("RUST_LOG", "info")
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = Arc::new(Mutex::new(String::new()));
    let sink = stderr.clone();
    let mut err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        let mut buf = [0; 4096];
        while let Ok(n) = err.read(&mut buf) {
            if n == 0 {
                break;
            }
            sink.lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    });
    let (lines, rx) = mpsc::channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            if lines.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    (
        Serve {
            child,
            addr: String::new(),
            ready: String::new(),
            stderr,
        },
        rx,
    )
}

impl Serve {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn signal(&self, name: &str) {
        let ok = Command::new("kill")
            .args(["-s", name, &self.child.id().to_string()])
            .status()
            .unwrap()
            .success();
        assert!(ok, "kill -s {name}");
    }

    /// The `ready:` line's seq.
    fn seq(&self) -> i64 {
        self.ready.rsplit_once("seq ").unwrap().1.parse().unwrap()
    }

    /// The `ready:` line's epoch text.
    fn epoch(&self) -> String {
        let after = self.ready.split_once("epoch ").unwrap().1;
        after.split(',').next().unwrap().to_owned()
    }

    fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    /// Waits until stderr contains `text`, bounded.
    fn logged(&self, text: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.stderr().contains(text) {
            assert!(
                Instant::now() < deadline,
                "never logged {text:?}:\n{}",
                self.stderr()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits for the exit, bounded by `within`; its code and stderr. A child still running then
    /// is killed and the test fails.
    fn exit(mut self, within: Duration) -> (i32, String) {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                // The stderr reader ends with the pipe; give it a moment to drain.
                std::thread::sleep(Duration::from_millis(100));
                let code = status.code().unwrap_or(-1);
                return (code, self.stderr());
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "serve didn't exit within {within:?}; stderr:\n{}",
                    self.stderr()
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

/// A failing test never leaves a `serve` running: it would hold its test database's sessions,
/// and the next run's cleanup couldn't drop it.
impl Drop for Serve {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

// --- What Postgres holds ---

/// (the newest snapshot's seq, the log head).
async fn snapshot_and_head(pool: &PgPool) -> (i64, i64) {
    let snapshot: i64 = sqlx::query_scalar("SELECT max(seq) FROM snapshots")
        .fetch_one(pool)
        .await
        .unwrap();
    let head: i64 = sqlx::query_scalar("SELECT coalesce(max(seq), 0) FROM log_records")
        .fetch_one(pool)
        .await
        .unwrap();
    (snapshot, head)
}

async fn epoch_row(pool: &PgPool) -> Option<i64> {
    sqlx::query_scalar("SELECT epoch_unix_ms FROM universe")
        .fetch_optional(pool)
        .await
        .unwrap()
}

async fn tables(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM pg_tables WHERE schemaname = 'public'")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Waits until the host's append is waiting on a lock: the request is certainly in flight.
async fn append_waits_on_a_lock(pool: &PgPool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
              WHERE datname = current_database() AND wait_event_type = 'Lock'
                AND query LIKE 'INSERT INTO log_records%'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if waiting > 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the append never waited on the lock"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A seeded universe, a dex stand-in, and alice joined through a first call.
async fn seeded(pool: &PgPool) -> (String, DexServer) {
    let url = url(pool);
    assert_eq!(seed(&url, EPOCH), 0);
    (url, DexServer::start())
}

// --- The cases ---

/// The done-when: seed, serve, act, SIGINT → exit 0 with the final snapshot at the head; serve
/// again → the same epoch, recovered from that snapshot (nothing left to replay), and game time
/// continues.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn sigint_stops_cleanly_and_the_next_start_recovers_the_same_universe(pool: PgPool) {
    restart_cycle(&pool, "INT").await;
}

/// The same with SIGTERM, which compose sends.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn sigterm_stops_cleanly_and_the_next_start_recovers_the_same_universe(pool: PgPool) {
    restart_cycle(&pool, "TERM").await;
}

async fn restart_cycle(pool: &PgPool, signal: &str) {
    let (url, dex) = seeded(pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), 0);
    assert_eq!(s.epoch(), "2025-10-09T08:53:20.000Z");
    // The first call joins alice; then a command, refused by the core but durable.
    let me = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(me.status, 200, "{:?}", me.body);
    let first = call("POST", s.url("/commands"), Some(token.clone()), Some("k-1"));
    assert_eq!(first.status, 422, "{:?}", first.body);
    s.signal(signal);
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains(&format!("signal=\"SIG{signal}\"")),
        "{stderr}"
    );
    let (snapshot, head) = snapshot_and_head(pool).await;
    assert!(head >= 2, "the join and the command are records");
    assert_eq!(snapshot, head, "the final snapshot is at the log head");
    assert_eq!(epoch_row(pool).await, Some(EPOCH), "the epoch is unchanged");
    let last_time: i64 = sqlx::query_scalar("SELECT max(game_time) FROM log_records")
        .fetch_one(pool)
        .await
        .unwrap();

    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.epoch(), "2025-10-09T08:53:20.000Z", "the same epoch");
    assert_eq!(s.seq(), head, "recovered to the head");
    let recovered: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM log_records WHERE seq > (SELECT max(seq) FROM snapshots)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        recovered, 0,
        "recovered from the shutdown snapshot: no tail to replay"
    );
    // A repeated key gets its first answer; a new command's game time is later.
    let again = call("POST", s.url("/commands"), Some(token.clone()), Some("k-1"));
    assert_eq!(
        again.body, first.body,
        "the key's first answer, across the restart"
    );
    let later = call("POST", s.url("/commands"), Some(token), Some("k-2"));
    assert_eq!(later.status, 422);
    let times: Vec<i64> = sqlx::query_scalar("SELECT game_time FROM log_records ORDER BY seq")
        .fetch_all(pool)
        .await
        .unwrap();
    assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
    let later_time: i64 =
        sqlx::query_scalar("SELECT game_time FROM log_records WHERE idempotency_key = 'k-2'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(
        later_time > last_time,
        "game time continues: {later_time} after {last_time}"
    );
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// A database without a universe is refused before anything is migrated: `serve` never creates
/// a schema (the lead's T2 amendment).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn an_empty_database_is_refused_and_left_without_tables(pool: PgPool) {
    let dex = DexServer::start();
    assert_eq!(tables(&pool).await, 0);
    let out = Command::new(BIN)
        .args([
            "serve",
            "--database-url",
            &url(&pool),
            "--rules",
            &rules_path(),
        ])
        .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(stderr.contains("no universe; seed it first"), "{stderr}");
    assert!(!stderr.contains("password"), "the URL is never printed");
    stopped(&stderr, "refused", "no_universe");
    assert_eq!(tables(&pool).await, 0, "nothing was migrated");
}

/// A universe seeded before the epoch was recorded (reproduced by effect: the row removed) is
/// refused with the next step, and nothing is written. An epoch is never invented.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_universe_without_a_recorded_epoch_is_refused(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    sqlx::query("DELETE FROM universe")
        .execute(&pool)
        .await
        .unwrap();
    let before = snapshot_and_head(&pool).await;
    let out = Command::new(BIN)
        .args(["serve", "--database-url", &url, "--rules", &rules_path()])
        .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("seeded before its epoch was recorded"),
        "{stderr}"
    );
    assert!(stderr.contains("just seed-reset"), "{stderr}");
    assert_eq!(snapshot_and_head(&pool).await, before);
    assert_eq!(epoch_row(&pool).await, None, "no epoch was invented");
}

/// `seed` refuses an epoch outside [1970, 2100) before connecting (the database stays empty),
/// and accepts the window's last millisecond.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn seed_refuses_an_epoch_outside_the_window(pool: PgPool) {
    let url = url(&pool);
    for epoch in [-1, EPOCH_END, i64::MAX, i64::MIN] {
        assert_eq!(seed(&url, epoch), 3, "epoch {epoch}");
        assert_eq!(tables(&pool).await, 0, "nothing written for {epoch}");
    }
    assert_eq!(seed(&url, EPOCH_END - 1), 0);
    assert_eq!(epoch_row(&pool).await, Some(EPOCH_END - 1));
}

/// `serve` refuses a recorded epoch outside the window, apart from the table's CHECK (dropped
/// here to write one), and the CHECK itself holds the window, by effect.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn serve_refuses_a_recorded_epoch_outside_the_window_and_the_check_holds_it(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    for (epoch, ok) in [
        (-1, false),
        (EPOCH_END, false),
        (0, true),
        (EPOCH_END - 1, true),
    ] {
        let r = sqlx::query("UPDATE universe SET epoch_unix_ms = $1")
            .bind(epoch)
            .execute(&pool)
            .await;
        match r {
            Ok(_) => assert!(ok, "the CHECK let {epoch} through"),
            Err(sqlx::Error::Database(e)) => {
                assert!(!ok, "{epoch}: {e}");
                assert_eq!(e.code().as_deref(), Some("23514"));
                assert_eq!(e.constraint(), Some("universe_epoch_in_window"));
            }
            Err(e) => panic!("{e}"),
        }
    }
    let second = sqlx::query("INSERT INTO universe (epoch_unix_ms) VALUES ($1)")
        .bind(EPOCH)
        .execute(&pool)
        .await
        .unwrap_err();
    let second = second.as_database_error().unwrap();
    assert_eq!(second.code().as_deref(), Some("23505"), "one row only");
    sqlx::query("ALTER TABLE universe DROP CONSTRAINT universe_epoch_in_window")
        .execute(&pool)
        .await
        .unwrap();
    for epoch in [-1, EPOCH_END] {
        sqlx::query("UPDATE universe SET epoch_unix_ms = $1")
            .bind(epoch)
            .execute(&pool)
            .await
            .unwrap();
        let out = Command::new(BIN)
            .args(["serve", "--database-url", &url, "--rules", &rules_path()])
            .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{epoch}: {stderr}");
        assert!(
            stderr.contains("outside 1970-01-01 to 2100-01-01"),
            "{stderr}"
        );
    }
}

/// The window's last millisecond serves end to end: the wall clock is far behind the epoch, so
/// game time is held at 0 (stamps never go negative), each record's `wall_time` is the real wall
/// clock, and the views' `as_of` is the epoch itself, formatted. This is the record path
/// the P3.4 QA's `wall_time` carry was about: the epoch never reaches that column.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn an_epoch_at_the_windows_end_serves_and_its_records_are_durable(pool: PgPool) {
    let url = url(&pool);
    assert_eq!(seed(&url, EPOCH_END - 1), 0);
    let dex = DexServer::start();
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.epoch(), "2099-12-31T23:59:59.999Z");
    let token = dex.token(ALICE_SUB);
    let me = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(me.status, 200, "{:?}", me.body);
    assert_eq!(me.body["as_of"], "2099-12-31T23:59:59.999Z");
    let r = call("POST", s.url("/commands"), Some(token), Some("edge"));
    assert_eq!(r.status, 422, "{:?}", r.body);
    let times: Vec<i64> = sqlx::query_scalar("SELECT game_time FROM log_records")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(
        !times.is_empty() && times.iter().all(|&t| t == 0),
        "{times:?}"
    );
    let wall_ok: bool = sqlx::query_scalar(
        "SELECT bool_and(wall_time BETWEEN now() - interval '1 hour' AND now()) FROM log_records",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(wall_ok, "wall_time is the real wall clock");
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// dex down at startup (D-046): `serve` starts anyway; a token gets 503 `unavailable` with
/// Retry-After, never an accept, and `/openapi.json` answers; once dex comes up, the keys load
/// within the backoff and the token is accepted.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn dex_down_at_startup_answers_503_until_the_keys_load(pool: PgPool) {
    let url = url(&pool);
    assert_eq!(seed(&url, EPOCH), 0);
    // A port with nothing listening: taken, then freed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let issuer = format!("http://127.0.0.1:{port}/dex");
    let s = serve(&url, &issuer, &[]);
    assert_eq!(call("GET", s.url("/openapi.json"), None, None).status, 200);
    // Signed by the key the stand-in will publish, for the issuer serve was given.
    let key = TestKey::new("k1");
    let mut c = claims(&issuer);
    c["sub"] = json!(ALICE_SUB);
    let token = key.sign(&c);
    let r = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(r.status, 503, "{:?}", r.body);
    assert_eq!(r.body["code"], "unavailable");
    assert!(r.retry_after.is_some());
    // dex comes up on that port, publishing the key.
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let dex = DexServer::on(listener);
    *dex.dex.keys.lock().unwrap() = vec![key.jwk.clone()];
    let deadline = Instant::now() + PATIENCE;
    loop {
        let r = call("GET", s.url("/players/me"), Some(token.clone()), None);
        if r.status == 200 {
            break;
        }
        assert_eq!(
            r.status, 503,
            "never anything but 503 before the keys load: {:?}",
            r.body
        );
        assert!(Instant::now() < deadline, "the keys never loaded");
        std::thread::sleep(Duration::from_millis(250));
    }
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// `GET /rules` from the real binary is the view of the rule set it was started with (P4.1r,
/// D-058, D-092): the body is built from the catalog `serve` loaded and verified, and it's public,
/// so no token is sent. tests/rules_view.rs checks that view against the set's files.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn rules_answers_the_loaded_rules_file(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let s = serve(&url, &dex.issuer, &[]);
    let r = call("GET", s.url("/rules"), None, None);
    assert_eq!(r.status, 200, "{:?}", r.body);
    let set = voidforge_rules::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/v0"))
        .unwrap();
    let want: Value = serde_json::from_slice(
        &voidforge_server::rules_view::body(&set.catalog, &set.hash).unwrap(),
    )
    .unwrap();
    assert_eq!(r.body, want);
    assert_eq!(
        r.body["rules_hash"].as_str(),
        Some(voidforge_rules::hash::hex(&set.hash).as_str())
    );
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// A request in flight at shutdown, made certain with no hook in the code: the test holds
/// `log_records` locked, so the host's append waits, and the drain waits for it. Released within
/// the drain, the request is answered, its record is durable, and the stop is clean.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_request_in_flight_at_shutdown_finishes_within_the_drain(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let (_, head) = snapshot_and_head(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request("POST", s.url("/commands"), Some(token), Some("flight"));
    append_waits_on_a_lock(&pool).await;
    s.signal("TERM");
    s.logged("shutting down");
    lock.commit().await.unwrap();
    let reply = in_flight
        .join()
        .unwrap()
        .expect("answered within the drain");
    assert_eq!(reply.status, 422, "{:?}", reply.body);
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    let (snapshot, now_head) = snapshot_and_head(&pool).await;
    assert_eq!(now_head, head + 1, "the in-flight command is durable");
    assert_eq!(snapshot, now_head);
}

/// Held past the drain: the connection is cut off and the stop is unclean (exit 6). Once the
/// cut-off request's handle is gone, the host still stops and writes its snapshot, and a restart
/// answers a retry of the same key with the first receipt.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_request_held_past_the_drain_is_cut_off_and_the_stop_is_unclean(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &["--drain-secs", "1"]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let (_, head) = snapshot_and_head(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("held"),
    );
    append_waits_on_a_lock(&pool).await;
    s.signal("TERM");
    s.logged("cutting them off");
    // The host is still waiting in its append; let it finish now.
    lock.commit().await.unwrap();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert!(
        in_flight.join().unwrap().is_err(),
        "the client saw its connection cut"
    );
    let (snapshot, now_head) = snapshot_and_head(&pool).await;
    assert_eq!(now_head, head + 1, "the append the host was in completed");
    assert_eq!(
        snapshot, now_head,
        "the host stopped and wrote its snapshot anyway"
    );
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), now_head);
    let retry = call("POST", s.url("/commands"), Some(token), Some("held"));
    assert_eq!(retry.status, 422);
    assert_eq!(
        snapshot_and_head(&pool).await.1,
        now_head,
        "the retry appended nothing"
    );
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// A second signal while draining exits at once with 6; recovery then holds.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_second_signal_exits_at_once_and_recovery_holds(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &["--drain-secs", "60"]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let (_, head) = snapshot_and_head(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("second"),
    );
    append_waits_on_a_lock(&pool).await;
    s.signal("INT");
    s.logged("shutting down");
    let started = Instant::now();
    s.signal("INT");
    let (code, stderr) = s.exit(Duration::from_secs(5));
    assert_eq!(code, 6, "{stderr}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "at once, not after the 60 s drain"
    );
    assert!(
        stderr.contains("cause=\"second_signal\" error=a second SIGINT while draining"),
        "{stderr}"
    );
    lock.rollback().await.unwrap();
    let _ = in_flight.join().unwrap();
    // The process is gone, so its append's transaction is too: the command is absent.
    let (snapshot, now_head) = snapshot_and_head(&pool).await;
    assert_eq!(
        now_head, head,
        "the unacknowledged command was never written"
    );
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), now_head);
    assert!(snapshot <= now_head);
    let retry = call("POST", s.url("/commands"), Some(token), Some("second"));
    assert_eq!(retry.status, 422);
    assert_eq!(
        snapshot_and_head(&pool).await.1,
        now_head + 1,
        "applied once, now"
    );
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// SIGKILL while serving: no shutdown snapshot, and the next start replays the log from the
/// seq-0 snapshot, with every acknowledged command in it.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn after_sigkill_serve_recovers_from_the_log(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    let me = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(me.status, 200);
    let first = call(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("kill-1"),
    );
    assert_eq!(first.status, 422);
    s.kill();
    let (snapshot, head) = snapshot_and_head(&pool).await;
    assert_eq!(snapshot, 0, "no shutdown snapshot");
    assert!(head >= 2);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), head, "the tail was replayed");
    let after = call("GET", s.url("/players/me"), Some(token.clone()), None).body;
    // The same player and homeworld (as_of is the request's now, so it differs).
    assert_eq!(after["player_id"], me.body["player_id"]);
    assert_eq!(after["homeworld_id"], me.body["homeworld_id"]);
    let again = call("POST", s.url("/commands"), Some(token), Some("kill-1"));
    assert_eq!(
        again.body, first.body,
        "the acknowledged command is in the log"
    );
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// The host dies while serving: an append fails (a raising trigger, which a superuser can't
/// bypass, unlike a revoked privilege), the host stops, and `serve` exits 6 rather than answer
/// 503 forever. The failure is proven to have fired: the host's fatal error is logged. Without
/// the trigger, a restart recovers.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_host_dying_while_serving_exits_6_and_a_restart_recovers(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let (_, head) = snapshot_and_head(&pool).await;
    sqlx::query(
        "CREATE FUNCTION refuse_append() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN RAISE EXCEPTION 'the test refuses this append'; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_append BEFORE INSERT ON log_records
           FOR EACH ROW EXECUTE FUNCTION refuse_append()",
    )
    .execute(&pool)
    .await
    .unwrap();
    let r = call(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("dies"),
    );
    assert_eq!(r.status, 503, "{:?}", r.body);
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert!(
        stderr.contains("the test refuses this append"),
        "the failure fired:\n{stderr}"
    );
    assert!(stderr.contains("the host stopped on its own"), "{stderr}");
    stopped(&stderr, "unclean", "host_failed");
    assert_eq!(
        snapshot_and_head(&pool).await.1,
        head,
        "nothing was written"
    );
    sqlx::query("DROP TRIGGER refuse_append ON log_records")
        .execute(&pool)
        .await
        .unwrap();
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), head);
    assert_eq!(
        call("POST", s.url("/commands"), Some(token), Some("dies")).status,
        422
    );
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// A database migrated but never seeded holds no universe either: exit 3, "seed it first".
#[sqlx::test(migrator = "voidforge_store::MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_migrated_but_unseeded_database_is_refused(pool: PgPool) {
    let dex = DexServer::start();
    let out = Command::new(BIN)
        .args([
            "serve",
            "--database-url",
            &url(&pool),
            "--rules",
            &rules_path(),
        ])
        .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(stderr.contains("no universe; seed it first"), "{stderr}");
}

/// An epoch row without a universe (only possible by hand) counts as used: `seed` refuses rather
/// than half-seeds, and writes nothing.
#[sqlx::test(migrator = "voidforge_store::MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn seed_refuses_a_database_holding_only_an_epoch(pool: PgPool) {
    sqlx::query("INSERT INTO universe (epoch_unix_ms) VALUES ($1)")
        .bind(EPOCH)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(seed(&url(&pool), EPOCH + 1), 3);
    assert_eq!(epoch_row(&pool).await, Some(EPOCH));
    let snapshots: i64 = sqlx::query_scalar("SELECT count(*) FROM snapshots")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(snapshots, 0);
}

/// Another rules version than the universe's is a refusal (3), not an input error: Rules v0-fast
/// is version 1, and this universe was seeded under version 0.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn another_rules_version_is_refused(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let fast = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/v0-fast");
    let out = Command::new(BIN)
        .args([
            "serve",
            "--database-url",
            &url,
            "--rules",
            fast.to_str().unwrap(),
        ])
        .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(stderr.contains("rules version"), "{stderr}");
    stopped(&stderr, "refused", "recovery_refused");
}

/// A final snapshot that fails to write (a raising trigger on `snapshots`) isn't an error to the
/// host's join, only a counter; `serve` reads Postgres, finds no snapshot at the head, and exits 6.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_final_snapshot_that_fails_is_an_unclean_stop(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token), None).status,
        200
    );
    sqlx::query(
        "CREATE FUNCTION refuse_snapshot() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN RAISE EXCEPTION 'the test refuses this snapshot'; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_snapshot BEFORE INSERT ON snapshots
           FOR EACH ROW EXECUTE FUNCTION refuse_snapshot()",
    )
    .execute(&pool)
    .await
    .unwrap();
    s.signal("INT");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert!(
        stderr.contains("the test refuses this snapshot"),
        "the failure fired:\n{stderr}"
    );
    assert!(stderr.contains("is not at the log head"), "{stderr}");
    stopped(&stderr, "unclean", "unclean_stop");
    let (snapshot, head) = snapshot_and_head(&pool).await;
    assert!(snapshot < head);
}

/// The store refuses an epoch outside the window itself, before connecting: the URL here leads
/// nowhere, and the answer is still the epoch.
#[tokio::test]
async fn bootstrap_refuses_an_epoch_outside_the_window_before_connecting() {
    let rules = voidforge_rules::load(Path::new(&rules_path()))
        .unwrap()
        .rules;
    let world = voidforge_worldgen::generate(7, 1, &rules).unwrap();
    let build = voidforge_store::snapshot::EngineBuild::new("serve-test").unwrap();
    let snap =
        voidforge_store::snapshot::encode(&world, &build, &voidforge_testkit::v0_rules().hash)
            .unwrap();
    for epoch in [-1, EPOCH_END] {
        let e = voidforge_store::bootstrap("postgres://u@127.0.0.1:1/none", &snap, epoch)
            .await
            .unwrap_err();
        assert!(
            matches!(e, voidforge_store::BootstrapError::EpochOutOfRange(x) if x == epoch),
            "{e}"
        );
    }
}

// --- Repair round 1: every shutdown step watches for a second signal and is bounded (review-r2's
// M1, QA's D1), the join bound (Q2), seed's default epoch (Q3), and one serve per universe (I4) ---

/// Makes the host's shutdown snapshot take at least 2 s: an AFTER INSERT trigger that sleeps.
async fn slow_snapshots(pool: &PgPool) {
    sqlx::query(
        "CREATE FUNCTION slow_snapshot() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN PERFORM pg_sleep(2); RETURN NEW; END $$",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER slow_snapshot AFTER INSERT ON snapshots
           FOR EACH ROW EXECUTE FUNCTION slow_snapshot()",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Waits (bounded) until a session in this database runs a statement starting with `query` and
/// waits on `wait`: a `wait_event_type` ('Lock') or a `wait_event` ('PgSleep').
async fn waits(pool: &PgPool, query: &str, wait: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
              WHERE datname = current_database() AND (wait_event_type = $2 OR wait_event = $2)
                AND query LIKE $1 || '%'",
        )
        .bind(query)
        .bind(wait)
        .fetch_one(pool)
        .await
        .unwrap();
        if n > 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{query:?} never waited on {wait}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Holds the final verification's SELECT behind a snapshots lock (review-r2's probe): the
/// shutdown snapshot's INSERT is slowed, and an ACCESS EXCLUSIVE lock queued behind it is granted
/// after it commits and before the check reads. Returns the transaction holding the lock.
async fn hold_the_final_check<'a>(
    pool: &'a PgPool,
    s: &Serve,
) -> sqlx::Transaction<'a, sqlx::Postgres> {
    slow_snapshots(pool).await;
    let mut tx = pool.begin().await.unwrap();
    s.signal("INT");
    waits(pool, "INSERT INTO snapshots", "PgSleep").await;
    sqlx::query("LOCK TABLE snapshots IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    waits(
        pool,
        "SELECT seq, game_time, rules_version, engine_build, state_hash, payload",
        "Lock",
    )
    .await;
    tx
}

/// Review-r2's M1, as a regression: a second signal while the final check waits on Postgres
/// exits 6 at once, rather than waiting for the query and then exiting 0.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_second_signal_during_the_final_check_exits_6_at_once(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call(
            "GET",
            s.url("/players/me"),
            Some(dex.token(ALICE_SUB)),
            None
        )
        .status,
        200
    );
    let tx = hold_the_final_check(&pool, &s).await;
    s.signal("TERM");
    let (code, stderr) = s.exit(Duration::from_secs(2));
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("while checking the snapshot"), "{stderr}");
    tx.rollback().await.unwrap();
}

/// The final check is bounded: held past 5 s with no second signal, it's exit 6, not a wait for
/// as long as Postgres holds it.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_final_check_is_bounded_at_5_s(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call(
            "GET",
            s.url("/players/me"),
            Some(dex.token(ALICE_SUB)),
            None
        )
        .status,
        200
    );
    let tx = hold_the_final_check(&pool, &s).await;
    let held = Instant::now();
    let (code, stderr) = s.exit(Duration::from_secs(10));
    let after = held.elapsed();
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("did not finish within 5 s"), "{stderr}");
    assert!(
        after > Duration::from_secs(4) && after < Duration::from_secs(8),
        "{after:?}"
    );
    tx.rollback().await.unwrap();
}

/// QA's D1, as a regression: one signal stream covers every step from the first signal to the
/// exit, so a second signal at any moment of the shutdown is exit 6. Each round appends a record
/// first, so the stop always has a snapshot to write, and that write is slowed to 2 s, so every
/// delay here falls inside the stop. (Without a new record the newest snapshot is already at the
/// head, nothing is written, and a stop takes under 100 ms.) The exit must come within 1 s of the
/// second signal, inside the 2 s the snapshot holds the stop: a step that ignored the signal would
/// leave it pending for a later step, and exit 6 only after the snapshot. The first signal is SIGINT
/// and the second SIGTERM, which the kernel can't merge into one delivery.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_second_signal_at_any_moment_of_the_shutdown_exits_6(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    slow_snapshots(&pool).await;
    let token = dex.token(ALICE_SUB);
    for delay_ms in [0, 2, 5, 10, 20, 40, 80, 200, 1000] {
        let s = serve(&url, &dex.issuer, &[]);
        let key: &'static str = Box::leak(format!("sweep-{delay_ms}").into_boxed_str());
        let r = call("POST", s.url("/commands"), Some(token.clone()), Some(key));
        assert_eq!(r.status, 422, "{:?}", r.body);
        let (snapshot, head) = snapshot_and_head(&pool).await;
        assert!(snapshot < head, "the stop has a snapshot to write");
        s.signal("INT");
        std::thread::sleep(Duration::from_millis(delay_ms));
        s.signal("TERM");
        // At once: well inside the 2 s the slowed snapshot holds the stop, so a step that
        // ignores the signal (and leaves it pending for a later step) fails here.
        let (code, stderr) = s.exit(Duration::from_secs(1));
        assert_eq!(
            code, 6,
            "second signal {delay_ms} ms after the first:\n{stderr}"
        );
        assert!(
            stderr.contains("cause=\"second_signal\" error=a second SIGTERM"),
            "{delay_ms} ms: {stderr}"
        );
    }
}

/// QA's Q2: the join is bounded at 10 s. The host can't stop while its append waits on a held
/// lock, so one signal gives exit 6 about 10 s later (no drain, a 1 s margin either side).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_host_join_is_bounded_at_10_s(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &["--drain-secs", "0"]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request("POST", s.url("/commands"), Some(token), Some("bound"));
    append_waits_on_a_lock(&pool).await;
    s.signal("INT");
    let sent = Instant::now();
    let (code, stderr) = s.exit(Duration::from_secs(20));
    let after = sent.elapsed();
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("did not stop within 10 s"), "{stderr}");
    assert!(
        after > Duration::from_secs(9) && after < Duration::from_secs(13),
        "{after:?}"
    );
    lock.rollback().await.unwrap();
    let _ = in_flight.join().unwrap();
}

/// QA's Q3: seed's default epoch is the wall clock when it runs.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn seed_defaults_the_epoch_to_the_wall_clock(pool: PgPool) {
    let now = || {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap()
    };
    let before = now();
    let out = Command::new(BIN)
        .args([
            "seed",
            "--seed",
            "7",
            "--players",
            "10",
            "--rules",
            &rules_path(),
        ])
        .env("VOIDFORGE_DATABASE_URL", url(&pool))
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let after = now();
    assert_eq!(out.status.code(), Some(0));
    let epoch = epoch_row(&pool).await.unwrap();
    assert!(
        (before..=after).contains(&epoch),
        "{before} <= {epoch} <= {after}"
    );
}

/// QA's I4, the lead's addition: one serve per universe. A second gets exit 3 before it recovers
/// or binds, and the first serves on, unaffected, and stops cleanly. Once it has stopped, the
/// universe can be served again.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_second_serve_on_the_same_universe_is_refused(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let first = serve(&url, &dex.issuer, &[]);
    let out = Command::new(BIN)
        .args(["serve", "--database-url", &url, "--rules", &rules_path()])
        .args(["--bind", "127.0.0.1:0", "--issuer", &dex.issuer])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("another serve already holds this universe"),
        "{stderr}"
    );
    stopped(&stderr, "refused", "lock_held");
    assert!(
        !stderr.contains("recovered the universe"),
        "refused before recovery"
    );
    assert!(!stdout.contains("ready:"), "refused before binding");
    assert_eq!(
        call("GET", first.url("/players/me"), Some(token), None).status,
        200
    );
    first.signal("INT");
    assert_eq!(first.exit(PATIENCE).0, 0);
    let again = serve(&url, &dex.issuer, &[]);
    again.signal("INT");
    assert_eq!(again.exit(PATIENCE).0, 0);
}

// --- The rate limits inside serve (P3.8, D-054) ---

/// serve's flags reach the limiter, by effect on the real binary: each budget is its own, a burst
/// over it is 429 with Retry-After 1, and waiting that long succeeds. The effective limits are
/// logged at startup. (The mutation table's "flags ignored" survivor: nothing else ran serve with
/// limits a test could reach.)
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_rate_limit_flags_reach_the_limiter(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(
        &url,
        &dex.issuer,
        &[
            "--read-rate",
            "1",
            "--read-burst",
            "2",
            "--write-rate",
            "1",
            "--write-burst",
            "1",
        ],
    );
    s.logged("read_rate=1 read_burst=2 write_rate=1 write_burst=1");
    for _ in 0..2 {
        let r = call("GET", s.url("/players/me"), Some(token.clone()), None);
        assert_eq!(r.status, 200, "{:?}", r.body);
    }
    let limited = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(limited.status, 429, "{:?}", limited.body);
    assert_eq!(limited.body["code"], "rate_limited");
    assert_eq!(limited.retry_after.as_deref(), Some("1"));
    // The write budget is its own: one command, then 429.
    let first = call(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("rl-1"),
    );
    assert_ne!(first.status, 429, "{:?}", first.body);
    let second = call(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("rl-2"),
    );
    assert_eq!(second.status, 429, "{:?}", second.body);
    std::thread::sleep(Duration::from_millis(1_050));
    let again = call("GET", s.url("/players/me"), Some(token.clone()), None);
    assert_eq!(again.status, 200, "{:?}", again.body);
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

// --- The leaderboard job inside serve (P3.5, D-051) ---

/// The board exists from the first request (the first build runs before `ready:`), and with
/// `--leaderboard-secs 1` its `as_of` advances within a few seconds.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_board_is_there_at_ready_and_its_as_of_advances(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &["--leaderboard-secs", "1"]);
    let first = call("GET", s.url("/leaderboard"), Some(token.clone()), None);
    assert_eq!(first.status, 200, "{:?}", first.body);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = call("GET", s.url("/leaderboard"), Some(token.clone()), None);
        assert_eq!(now.status, 200);
        if now.body["as_of"].as_str() > first.body["as_of"].as_str() {
            assert!(
                now.body["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["rank"] == 1),
                "alice joined, so she's on it: {:?}",
                now.body
            );
            break;
        }
        assert!(Instant::now() < deadline, "the as_of never advanced");
        std::thread::sleep(Duration::from_millis(200));
    }
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// The lead's T3 condition, explicit: the job holds a host handle while it waits (here, asleep for
/// an hour between builds), and the host's join still completes within its bound, because the
/// shutdown drops the job's task with the server runtime. A job holding its handle elsewhere would
/// keep the host alive: exit 6 after the 10 s join bound.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_host_joins_with_the_job_mid_wait(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let s = serve(&url, &dex.issuer, &["--leaderboard-secs", "3600"]);
    assert_eq!(
        call(
            "GET",
            s.url("/players/me"),
            Some(dex.token(ALICE_SUB)),
            None
        )
        .status,
        200
    );
    s.signal("INT");
    let sent = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("the final snapshot is at the log head"),
        "{stderr}"
    );
    assert!(
        sent.elapsed() < Duration::from_secs(5),
        "joined well inside the 10 s bound: {:?}",
        sent.elapsed()
    );
}

/// Dev-qa's Q1: the job's interval is pinned. With `--leaderboard-secs 1`, every gap between new
/// `as_of`s over 6 s lies between 0.8 and 1.6 s: a job building ten times as often (or not at
/// all) fails here.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_job_rebuilds_on_its_interval_and_no_faster(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    // It polls at 20 a second, over the default read rate (D-054): this test is about the
    // board's interval, so its reads get room.
    let s = serve(
        &url,
        &dex.issuer,
        &[
            "--leaderboard-secs",
            "1",
            "--read-rate",
            "1000",
            "--read-burst",
            "10000",
        ],
    );
    let mut last =
        call("GET", s.url("/leaderboard"), Some(token.clone()), None).body["as_of"].clone();
    let mut seen_at = Vec::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(6) {
        let now = call("GET", s.url("/leaderboard"), Some(token.clone()), None);
        assert_eq!(now.status, 200);
        if now.body["as_of"] != last {
            last = now.body["as_of"].clone();
            seen_at.push(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        seen_at.len() >= 3,
        "at least three rebuilds in 6 s: {}",
        seen_at.len()
    );
    for w in seen_at.windows(2) {
        let gap = w[1] - w[0];
        assert!(
            gap > Duration::from_millis(800) && gap < Duration::from_millis(1_600),
            "a rebuild gap of {gap:?}"
        );
    }
    s.signal("INT");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

// --- serve as a container's PID 1 (P5.2, D-065; the Phase 3 gate's R1-G4, the P3.4s QA's I6) ---

/// (how many snapshots, the log head): what "nothing was written" compares.
async fn written(pool: &PgPool) -> (i64, i64) {
    let snapshots: i64 = sqlx::query_scalar("SELECT count(*) FROM snapshots")
        .fetch_one(pool)
        .await
        .unwrap();
    (snapshots, snapshot_and_head(pool).await.1)
}

/// Whether some session holds the universe's lock: exactly what a second serve would find. Takes
/// it for a moment on a connection of its own when it's free, and gives it back.
async fn universe_taken(pool: &PgPool) -> bool {
    let mut connection = pool.acquire().await.unwrap();
    let got: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(voidforge_store::SERVE_LOCK_KEY)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    if got {
        let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
            .bind(voidforge_store::SERVE_LOCK_KEY)
            .fetch_one(&mut *connection)
            .await
            .unwrap();
    }
    !got
}

/// The backend holding the universe's lock in this database.
async fn lock_backend(pool: &PgPool) -> i32 {
    sqlx::query_scalar(
        "SELECT pid FROM pg_locks
          WHERE locktype = 'advisory' AND granted AND objsubid = 1
            AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
            AND ((classid::bigint << 32) | objid::bigint) = $1",
    )
    .bind(voidforge_store::SERVE_LOCK_KEY)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A collector that accepts every connection and never answers: a binary that exports is held at
/// its exit for seconds (D-064), which keeps the process alive after `serve` itself has returned.
fn hung_collector() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    endpoint
}

/// R1-G4: a SIGTERM while `open_universe` waits (its epoch read held behind a lock) stops at once
/// with exit 0, before serving, and writes nothing.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_signal_while_opening_stops_at_once_and_writes_nothing(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE universe IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (s, rx) = spawn_serve(&url, &dex.issuer, &[], &[]);
    waits(&pool, "SELECT epoch_unix_ms", "Lock").await;
    let started = Instant::now();
    s.signal("TERM");
    let (code, stderr) = s.exit(Duration::from_secs(5));
    assert_eq!(code, 0, "{stderr}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "at once, while the read still waits"
    );
    assert!(
        stderr.contains(
            "stopped before serving; nothing was written signal=\"SIGTERM\" phase=\"opening\""
        ),
        "{stderr}"
    );
    assert!(rx.try_iter().all(|line| !line.starts_with("ready:")));
    lock.rollback().await.unwrap();
    assert_eq!(written(&pool).await, before, "nothing was written");
    assert!(
        !universe_taken(&pool).await,
        "the lock went with the process"
    );
}

/// R1-G4: a SIGTERM while recovery waits (its read of the tail held behind a lock) stops at once
/// with exit 0, before the host starts, and writes nothing; the next start serves.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_signal_while_recovering_stops_at_once_and_writes_nothing(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (s, rx) = spawn_serve(&url, &dex.issuer, &[], &[]);
    waits(&pool, "SELECT", "Lock").await;
    // Recovery, not opening, is what waits: the universe is already taken.
    assert!(universe_taken(&pool).await);
    let started = Instant::now();
    s.signal("TERM");
    let (code, stderr) = s.exit(Duration::from_secs(5));
    assert_eq!(code, 0, "{stderr}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "at once, while the read still waits"
    );
    assert!(
        stderr.contains(
            "stopped before serving; nothing was written signal=\"SIGTERM\" phase=\"recovering\""
        ),
        "{stderr}"
    );
    assert!(rx.try_iter().all(|line| !line.starts_with("ready:")));
    lock.rollback().await.unwrap();
    assert_eq!(written(&pool).await, before, "nothing was written");
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), before.1);
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// I6: on an unclean stop the host may still be running (here its append waits on a lock), so the
/// universe stays taken for as long as the process lives, after `serve` has returned 6 and while
/// the telemetry flush holds the process at a hung collector. Then it goes with the process.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_lock_outlives_the_host_on_an_unclean_stop(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = hung_collector();
    let mut s = wait_ready(spawn_serve(
        &url,
        &dex.issuer,
        &["--drain-secs", "60"],
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", &collector)],
    ));
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let (_, head) = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request("POST", s.url("/commands"), Some(token), Some("held"));
    append_waits_on_a_lock(&pool).await;
    s.signal("INT");
    s.logged("shutting down");
    s.signal("INT");
    // `serve` has returned 6; the process is now flushing telemetry into the hung collector.
    s.logged("cause=\"second_signal\"");
    assert!(s.alive(), "the process outlives serve's return");
    assert!(
        universe_taken(&pool).await,
        "the universe stays taken while the host may still append"
    );
    assert!(
        s.alive(),
        "observed while the process lived, so the check above means something"
    );
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert!(
        !universe_taken(&pool).await,
        "the lock went with the process"
    );
    lock.rollback().await.unwrap();
    let _ = in_flight.join().unwrap();
    assert_eq!(written(&pool).await.1, head, "the held append never landed");
}

/// I6: when the lock's connection is lost (its backend terminated), another serve could take the
/// universe, so serve exits 6 at once: no drain (60 s here), no snapshot, and the append in flight
/// at that moment never lands. Then a new serve takes the universe and recovers.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn losing_the_lock_stops_serve_at_once_and_nothing_is_written_after(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &["--drain-secs", "60"]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("lost"),
    );
    append_waits_on_a_lock(&pool).await;
    let pid = lock_backend(&pool).await;
    let terminated: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(terminated);
    let started = Instant::now();
    let (code, stderr) = s.exit(Duration::from_secs(5));
    assert_eq!(code, 6, "{stderr}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "at once, not after the drain"
    );
    assert!(stderr.contains("lock connection failed"), "{stderr}");
    assert!(
        !stderr.contains("shutting down"),
        "not the clean path: {stderr}"
    );
    lock.rollback().await.unwrap();
    let _ = in_flight.join().unwrap();
    assert_eq!(
        written(&pool).await,
        before,
        "no append and no snapshot after the loss"
    );
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(s.seq(), before.1);
    let retry = call("POST", s.url("/commands"), Some(token), Some("lost"));
    assert_eq!(retry.status, 422, "applied now, once");
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

// --- Every exit reaches the collector, within its bound, behind the write fence (P7.3, D-078) ---

use voidforge_telemetry::testing::collector::{Collector, Span, StatusCode, attribute, text};

/// `serve` exporting to `collector`, waited for `ready:`.
fn serve_exporting(url: &str, issuer: &str, extra: &[&str], collector: &str) -> Serve {
    wait_ready(spawn_serve(
        url,
        issuer,
        extra,
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", collector)],
    ))
}

/// `serve` exporting to `collector`, not waited for: it is expected to fail before `ready:`.
fn spawn_exporting(url: &str, issuer: &str, extra: &[&str], collector: &str) -> Serve {
    spawn_serve(
        url,
        issuer,
        extra,
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", collector)],
    )
    .0
}

/// The one exported `serve` span, its IDs checked non-empty.
fn serve_span(collector: &Collector) -> Span {
    let spans: Vec<Span> = collector
        .spans()
        .into_iter()
        .map(|(_, span)| span)
        .filter(|span| span.name == "serve")
        .collect();
    assert_eq!(spans.len(), 1, "one serve span: {spans:?}");
    let span = spans.into_iter().next().unwrap();
    assert_eq!(span.trace_id.len(), 16);
    assert!(span.trace_id.iter().any(|b| *b != 0), "a trace ID");
    assert_eq!(span.span_id.len(), 8);
    assert!(span.span_id.iter().any(|b| *b != 0), "a span ID");
    span
}

/// `serve`'s status is Error and its `serve stopped` event (P7.4, D-079) has `cause` and an
/// `error` that says `text`.
fn failed_with(span: &Span, cause: &str, text: &str) {
    assert_eq!(
        span.status.as_ref().map(|s| s.code),
        Some(StatusCode::Error as i32),
        "{span:?}"
    );
    assert!(
        span.events.iter().any(|e| e.name == "serve stopped"
            && attribute(&e.attributes, "cause").as_deref() == Some(cause)
            && attribute(&e.attributes, "error").is_some_and(|error| error.contains(text))),
        "no serve stopped event with cause {cause:?} and an error saying {text:?}: {:?}",
        span.events
            .iter()
            .map(|e| (
                &e.name,
                attribute(&e.attributes, "cause"),
                attribute(&e.attributes, "error")
            ))
            .collect::<Vec<_>>()
    );
}

/// The exported `serve stopped` log records whose `error` says `text`.
fn stopped_logs(
    collector: &Collector,
    text: &str,
) -> Vec<voidforge_telemetry::testing::collector::LogRecord> {
    collector
        .logs_saying("serve stopped")
        .into_iter()
        .filter(|l| attribute(&l.attributes, "error").is_some_and(|e| e.contains(text)))
        .collect()
}

/// A tail after the snapshot (a command, then SIGKILL), its newest record stamped with another
/// build: recovery refuses it (exit 4), naming the record. Returns that record's seq.
async fn tail_from_another_build(pool: &PgPool, url: &str, dex: &DexServer) -> i64 {
    let head = tail_record(pool, url, dex).await;
    sqlx::query("UPDATE log_records SET engine_build = '0.0.9+p73tamper' WHERE seq = $1")
        .bind(head)
        .execute(pool)
        .await
        .unwrap();
    head
}

/// One command record past the newest snapshot (serve killed, so no snapshot at its head): its seq.
async fn tail_record(pool: &PgPool, url: &str, dex: &DexServer) -> i64 {
    let s = serve(url, &dex.issuer, &[]);
    let token = dex.token(ALICE_SUB);
    let r = call("POST", s.url("/commands"), Some(token), Some("tail"));
    assert_eq!(r.status, 422);
    s.kill();
    let (snapshot, head) = snapshot_and_head(pool).await;
    assert!(head > snapshot, "a tail: snapshot {snapshot}, head {head}");
    head
}

/// `serve`'s exit is one line (P7.4, D-079): `serve stopped` with its exit and cause, no copy.
fn stopped(stderr: &str, exit: &str, cause: &str) {
    let lines: Vec<&str> = stderr
        .lines()
        .filter(|l| l.contains("serve stopped"))
        .collect();
    assert_eq!(lines.len(), 1, "one exit line:\n{stderr}");
    assert!(
        lines[0].contains(&format!(
            "serve stopped exit=\"{exit}\" cause=\"{cause}\" error="
        )),
        "{stderr}"
    );
    assert!(
        !stderr.contains("serve: ERROR") && !stderr.contains("REFUSED"),
        "{stderr}"
    );
}

/// Whether `before` comes before `after` in `stderr`, both present.
fn in_order(stderr: &str, lines: &[&str]) {
    let at: Vec<usize> = lines
        .iter()
        .map(|l| {
            stderr
                .find(l)
                .unwrap_or_else(|| panic!("no {l:?} in:\n{stderr}"))
        })
        .collect();
    assert!(at.is_sorted(), "out of order {lines:?}:\n{stderr}");
}

/// G7.1 (R2-3): a recovery failure exports an error `serve` span whose event names the record.
/// Before P7.3 the lock watch's in-flight query held a clone of `serve` that `Held::drop` forgot,
/// so no `serve` was ever exported, and recovery's ERROR wasn't on it.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_recovery_failure_exports_an_error_serve_naming_the_record(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let seq = tail_from_another_build(&pool, &url, &dex).await;
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 4, "{stderr}");
    assert!(stderr.contains("recovery failed"), "{stderr}");
    let serve = serve_span(&collector);
    failed_with(&serve, "recovery_failed", &format!("record {seq}"));
    failed_with(&serve, "recovery_failed", "recovery failed");
}

/// The Phase 7 gate's canaries (R2's HIGH): planted into stored data, they must reach neither
/// stderr nor any export.
const CANARY_EMAIL: &str = "canary-r2high@example.test";
const CANARY_SECRET: &str = "s3cret-R2HIGH-7f1c";

/// Every byte serve exported (logs, spans with their events and attributes, metrics, resources):
/// the protobuf bodies, uncompressed, so stored text would appear in them as itself.
fn exported_bytes(collector: &Collector) -> Vec<u8> {
    collector
        .exports()
        .into_iter()
        .flat_map(|e| e.body)
        .collect()
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

/// Recovery stopped on the planted data with `named` (its seq and field) in stderr and in the
/// exports, the positive controls, and neither canary anywhere.
fn withheld(collector: &Collector, code: i32, stderr: &str, named: &str) {
    assert_eq!(code, 4, "{stderr}");
    stopped(stderr, "input", "recovery_failed");
    assert!(
        stderr.contains(named),
        "the control, {named:?}, in stderr:\n{stderr}"
    );
    let serve = serve_span(collector);
    failed_with(&serve, "recovery_failed", named);
    let bytes = exported_bytes(collector);
    assert!(
        holds(&bytes, named),
        "the control, {named:?}, in the raw exports"
    );
    for canary in [CANARY_EMAIL, CANARY_SECRET] {
        assert!(!stderr.contains(canary), "{canary} in stderr:\n{stderr}");
        assert!(!holds(&bytes, canary), "{canary} in an export");
    }
}

/// The Phase 7 gate, R2's HIGH (D-086): a tail row that doesn't decode stops recovery naming its
/// seq and field, never what it holds. The planted payload's serde message quotes both canaries
/// (the control below shows it), and none of it reaches stderr, the OTLP logs, the `serve`
/// span's events or attributes, or anything else exported.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_corrupt_tail_row_is_named_by_seq_and_field_never_by_what_it_holds(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let seq = tail_record(&pool, &url, &dex).await;
    // An unknown field: serde's message quotes its name.
    let mut planted = serde_json::Map::new();
    planted.insert(format!("{CANARY_EMAIL} {CANARY_SECRET}"), json!(1));
    let planted = Value::Object(planted);
    sqlx::query("UPDATE log_records SET payload = $1 WHERE seq = $2")
        .bind(&planted)
        .bind(seq)
        .execute(&pool)
        .await
        .unwrap();
    // The control: the store's own reading quotes the canaries, kept apart in the detail.
    let mut log = voidforge_store::log::PgLog::lazy_url(&url).unwrap();
    match voidforge_store::log::LogStore::records(&mut log).await {
        Err(e @ voidforge_store::log::LogError::Corrupt { .. }) => {
            let local = e.local_text();
            assert!(
                local.contains(CANARY_EMAIL) && local.contains(CANARY_SECRET),
                "{local}"
            );
            assert!(!e.to_string().contains(CANARY_EMAIL), "{e}");
            assert!(!format!("{e:?}").contains(CANARY_EMAIL), "{e:?}");
        }
        other => panic!("not a corrupt row: {other:?}"),
    }
    drop(log);
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    let (code, stderr) = s.exit(PATIENCE);
    withheld(
        &collector,
        code,
        &stderr,
        &format!("stored record {seq} is invalid: payload"),
    );
}

/// The same for the newest snapshot's header (the lead's addendum), in the workspace's own form
/// (R2's second round: a form is not provenance): a header naming another build than its row's
/// stops recovery with both withheld.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_snapshot_header_naming_another_build_is_withheld(pool: PgPool) {
    use voidforge_store::snapshot::{self, EngineBuild};
    let (url, dex) = seeded(&pool).await;
    let (seq, bytes): (i64, Vec<u8>) =
        sqlx::query_as("SELECT seq, payload FROM snapshots ORDER BY seq DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let world = snapshot::decode_any(&bytes).unwrap().world;
    let planted = EngineBuild::new(format!("0.1.0-{CANARY_SECRET}+deadbee")).unwrap();
    let snap = snapshot::encode(&world, &planted, &voidforge_testkit::v0_rules().hash).unwrap();
    // The control: under the old rendering the mismatch quotes the planted build.
    let expected = EngineBuild::new(
        sqlx::query_scalar::<_, String>("SELECT engine_build FROM snapshots WHERE seq = $1")
            .bind(seq)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    let e = snapshot::decode(
        &snap.bytes,
        &snapshot::Expected {
            rules_version: world.rules_version,
            rules_hash: &voidforge_testkit::v0_rules().hash,
            engine_build: &expected,
        },
    )
    .unwrap_err();
    assert!(e.to_string().contains(CANARY_SECRET), "control: {e}");
    sqlx::query("UPDATE snapshots SET payload = $1 WHERE seq = $2")
        .bind(&snap.bytes)
        .bind(seq)
        .execute(&pool)
        .await
        .unwrap();
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    let (code, stderr) = s.exit(PATIENCE);
    withheld(&collector, code, &stderr, &snapshot_builds_differ(seq));
}

/// What recovery names when a snapshot's header and row disagree on the build: never either.
fn snapshot_builds_differ(seq: i64) -> String {
    format!(
        "the snapshot at seq {seq} is invalid: its header and its row name different engine builds"
    )
}

/// R2's second round (D-086): the snapshot row's own `engine_build` is stored text too. A row
/// naming a planted build, its header kept, stops recovery with the row's build withheld (it was
/// rendered raw as the build recovery expected).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_snapshot_row_naming_another_build_than_its_header_is_withheld(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let seq: i64 = sqlx::query_scalar("SELECT max(seq) FROM snapshots")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE snapshots SET engine_build = $1 WHERE seq = $2")
        .bind(format!("{CANARY_EMAIL}+{CANARY_SECRET}"))
        .bind(seq)
        .execute(&pool)
        .await
        .unwrap();
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    let (code, stderr) = s.exit(PATIENCE);
    withheld(&collector, code, &stderr, &snapshot_builds_differ(seq));
}

/// R2's second round (D-086), the log's side: a tail record naming a planted build, in the
/// workspace's own form, stops recovery naming the record and serve's own running build, never
/// the record's.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_tail_record_naming_another_build_is_withheld(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let seq = tail_record(&pool, &url, &dex).await;
    sqlx::query("UPDATE log_records SET engine_build = $1 WHERE seq = $2")
        .bind(format!("0.1.0-{CANARY_SECRET}+deadbee"))
        .bind(seq)
        .execute(&pool)
        .await
        .unwrap();
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    let (code, stderr) = s.exit(PATIENCE);
    withheld(
        &collector,
        code,
        &stderr,
        &format!(
            "record {seq} was written by another engine build than the running {}",
            voidforge_store::snapshot::ENGINE_BUILD
        ),
    );
}

/// G7.1: a bind failure after the lock (the host already runs) exports an error `serve`, and the
/// lock stays held through the flush: the host may still write (D-065).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_bind_failure_exports_an_error_serve_and_keeps_the_lock_through_the_flush(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = taken.local_addr().unwrap().to_string();
    let collector = Collector::start();
    collector.hold();
    let mut s = spawn_exporting(&url, &dex.issuer, &["--bind", &addr], collector.base());
    s.logged("flushing telemetry before exit 4");
    let flushing = std::time::SystemTime::now();
    assert!(
        collector.wait_for_export_after(Instant::now() - PATIENCE, PATIENCE),
        "the flush reached the collector"
    );
    assert!(s.alive(), "held at the flush");
    assert!(
        universe_taken(&pool).await,
        "the lock is kept through the flush"
    );
    collector.release();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 4, "{stderr}");
    let serve = serve_span(&collector);
    failed_with(&serve, "bind_failed", &format!("bind {addr}"));
    let flushing_ns = flushing
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    assert!(
        u128::from(serve.end_time_unix_nano) <= flushing_ns,
        "serve closed before the flush"
    );
    drop(taken);
}

/// D-065's fence, by test (R2-1, the lead's ruling): the lock is lost while serving, and the
/// collector holds the flush. By then the ERROR was logged and the writes fenced, in that order;
/// a command during the hold doesn't land, and neither the log nor the snapshots advance. Then
/// exit 6 with an error `serve`. A fence that lets the append through fails this (the mutant).
///
/// The residual window (a write whose pre-commit check passed just before the fence closed
/// commits) is a known limit (D-078): nothing here stages it.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn losing_the_lock_fences_writes_before_a_bounded_flush(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = Collector::start();
    // The board rebuilds every second, so it runs during the hold (P7.4's carry (a)).
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--drain-secs", "60", "--leaderboard-secs", "1"],
        collector.base(),
    );
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let before = written(&pool).await;
    collector.hold();
    let pid = lock_backend(&pool).await;
    let terminated: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(terminated);
    s.logged("flushing telemetry before exit 6");
    in_order(
        &s.stderr(),
        &[
            "lock connection failed",
            "writes fenced: no append or snapshot in flight",
            "flushing telemetry before exit 6",
        ],
    );
    // During the hold: the API still answers reads (the lead's Q-C), and a command meets the
    // gate (R2's M2): 503 before any route.
    let tried = request(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("fenced"),
    )
    .join()
    .unwrap()
    .expect("the API still answers during the flush");
    stopping(&tried);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token), None).status,
        200,
        "a known player's read still answers"
    );
    // A first sight meets the fenced account store (D-078).
    let first_sight = request(
        "GET",
        s.url("/players/me"),
        Some(dex.token("CgNib2ISBWxvY2Fs")),
        None,
    )
    .join()
    .unwrap()
    .expect("the API still answers during the flush");
    stopping(&first_sight);
    // At least one board build falls in the hold.
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(
        written(&pool).await,
        before,
        "nothing written during the flush"
    );
    collector.release();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert_eq!(written(&pool).await, before, "nothing written after");
    // R1's bar (P7.4, D-079): a fenced write is part of the exit, not a fault. The leaderboard,
    // the host's snapshot and the account store say nothing at WARN or above; the one WARN-or-
    // ERROR line is the exit's.
    let loud: Vec<&str> = stderr
        .lines()
        .filter(|l| l.contains(" WARN ") || l.contains(" ERROR "))
        .collect();
    assert_eq!(loud.len(), 1, "only the exit's line: {loud:#?}");
    assert!(
        loud[0].contains("serve stopped exit=\"unclean\" cause=\"lock_lost\""),
        "{loud:#?}"
    );
    assert!(
        stderr.contains("account not created: the server is stopping outcome=\"fenced\""),
        "{stderr}"
    );
    let serve = serve_span(&collector);
    failed_with(&serve, "lock_lost", "lock connection failed");
    // The ERROR reached the collector as a log line too, under `serve`.
    let lines = stopped_logs(&collector, "lock connection failed");
    assert!(!lines.is_empty(), "the lock-loss ERROR as a log record");
    assert!(
        lines
            .iter()
            .all(|l| l.trace_id == serve.trace_id && l.span_id == serve.span_id),
        "under serve: {lines:?}"
    );
}

/// The fence waits, bounded, for an append in flight: released within `FENCE_BOUND`, the append
/// meets the pre-commit check and rolls back; then the flush runs.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn an_append_in_flight_at_the_lock_loss_rolls_back_and_the_flush_runs(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &["--drain-secs", "60"], collector.base());
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request("POST", s.url("/commands"), Some(token), Some("rolled"));
    append_waits_on_a_lock(&pool).await;
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    collector.hold();
    s.logged("lock connection failed");
    tokio::time::sleep(Duration::from_millis(200)).await;
    lock.rollback().await.unwrap();
    // The flush is held, so the process outlives the released append: had it committed, the
    // head would show it now.
    s.logged("flushing telemetry before exit 6");
    assert_eq!(
        written(&pool).await,
        before,
        "the append in flight rolled back"
    );
    collector.release();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    in_order(
        &stderr,
        &[
            "lock connection failed",
            "writes fenced",
            "flushing telemetry before exit 6",
        ],
    );
    let _ = in_flight.join().unwrap();
    assert_eq!(
        written(&pool).await,
        before,
        "the append in flight rolled back"
    );
    // The host's stop line says why: the fence, not a database fault (the lead's ruling), and
    // at INFO, as part of the exit (P7.4's carries, D-079).
    let stopped = stderr
        .lines()
        .find(|l| l.contains("append refused: writes are fenced; the host stops"))
        .unwrap_or_else(|| panic!("no host stop line:\n{stderr}"));
    assert!(
        stopped.contains(" INFO ") && stopped.contains("outcome=\"fenced\""),
        "{stopped}"
    );
    assert!(!stderr.contains("append failed"), "{stderr}");
}

/// The gate's answer (R2's M2): 503 `unavailable`, the server stopping, retry shortly.
fn stopping(reply: &Reply) {
    assert_eq!(reply.status, 503, "{reply:?}");
    assert_eq!(reply.body["code"], "unavailable", "{reply:?}");
    assert!(
        reply.body["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("the server is stopping")),
        "{reply:?}"
    );
    assert_eq!(reply.retry_after.as_deref(), Some("5"), "{reply:?}");
}

/// (accounts, usernames) rows.
async fn identities(pool: &PgPool) -> (i64, i64) {
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(pool)
        .await
        .unwrap();
    let usernames: i64 = sqlx::query_scalar("SELECT count(*) FROM usernames")
        .fetch_one(pool)
        .await
        .unwrap();
    (accounts, usernames)
}

/// R2's M2: once the lock is lost, nothing but the host's own writes were fenced. Now, during the
/// held flush, `POST /register` and a first sight that would create an account both get 503;
/// the accounts and usernames are unchanged and dex is never dialled. A known player still reads.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn after_the_lock_loss_no_registration_or_account_is_written(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let alice = dex.token(ALICE_SUB);
    // dex's gRPC API, standing in as a listener that counts connections: a registration past
    // the gate dials it (D-072), after reserving its username.
    let grpc = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let grpc_url = format!("http://{}", grpc.local_addr().unwrap());
    let dialled = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = dialled.clone();
    std::thread::spawn(move || {
        for connection in grpc.incoming() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::mem::forget(connection);
        }
    });
    let invite = "p73-test-invite-not-a-secret-0000000000";
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &[
            "--drain-secs",
            "60",
            "--register-invite",
            invite,
            "--dex-grpc",
            &grpc_url,
        ],
        collector.base(),
    );
    assert_eq!(
        call("GET", s.url("/players/me"), Some(alice.clone()), None).status,
        200
    );
    let before = (written(&pool).await, identities(&pool).await);
    collector.hold();
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    s.logged("flushing telemetry before exit 6");

    let register = reqwest::Client::new()
        .post(s.url("/register"))
        .json(&json!({
            "invite": invite,
            "username": "latecomer",
            "email": "latecomer@voidforge.test",
            "password": "a-long-enough-test-password",
        }))
        .timeout(PATIENCE)
        .send()
        .await
        .unwrap();
    let register = Reply {
        status: register.status().as_u16(),
        retry_after: register
            .headers()
            .get("retry-after")
            .map(|v| v.to_str().unwrap().to_owned()),
        body: register.json().await.unwrap(),
    };
    stopping(&register);
    // A principal seen for the first time: its account would be created by this read.
    let first_sight = call(
        "GET",
        s.url("/players/me"),
        Some(dex.token("CgNib2ISBWxvY2Fs")),
        None,
    );
    stopping(&first_sight);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(alice), None).status,
        200,
        "a known player's read still answers"
    );
    assert_eq!(
        (written(&pool).await, identities(&pool).await),
        before,
        "no record, account or username written"
    );
    assert_eq!(
        dialled.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "dex never dialled"
    );
    collector.release();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert_eq!(
        (written(&pool).await, identities(&pool).await),
        before,
        "nothing written after"
    );
}

/// A fence that can't be established within `FENCE_BOUND` (the append stays blocked): exit 6 at
/// once, with no flush, as before P7.3.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_fence_not_established_in_time_exits_at_once_without_the_flush(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &["--drain-secs", "60"], collector.base());
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let in_flight = request("POST", s.url("/commands"), Some(token), Some("blocked"));
    append_waits_on_a_lock(&pool).await;
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    let started = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(2), "at once");
    assert!(stderr.contains("writes not fenced within 1 s"), "{stderr}");
    assert!(!stderr.contains("flushing telemetry"), "no flush: {stderr}");
    lock.rollback().await.unwrap();
    let _ = in_flight.join().unwrap();
    assert_eq!(written(&pool).await, before, "the held append never landed");
}

/// R2-2: one bound on the whole exit. A collector that never answers holds no exit past
/// `EXIT_BOUND` (3 s), with the code and the original error kept; one that refuses fails fast.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_dead_collector_holds_no_exit_beyond_the_bound(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    tail_from_another_build(&pool, &url, &dex).await;
    let slack = Duration::from_millis(700);
    let hung = Collector::start();
    hung.hang();
    let s = spawn_exporting(&url, &dex.issuer, &[], hung.base());
    s.logged("recovery failed");
    let started = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    let took = started.elapsed();
    assert_eq!(code, 4, "{stderr}");
    assert!(took < Duration::from_secs(3) + slack, "{took:?}");
    assert!(
        stderr.contains("telemetry not delivered within 3 s; exiting 4"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "serve stopped exit=\"input\" cause=\"recovery_failed\" error=recovery failed"
        ),
        "{stderr}"
    );

    let refused = voidforge_telemetry::testing::RefusedPort::new();
    let s = spawn_exporting(&url, &dex.issuer, &[], &refused.base());
    s.logged("recovery failed");
    let started = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 4, "{stderr}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "refused fails fast"
    );
    assert!(stderr.contains("could not be delivered"), "{stderr}");

    // A lost lock's exit 6, at a collector that never answers, within the same bound.
    sqlx::query("UPDATE log_records SET engine_build = (SELECT engine_build FROM snapshots ORDER BY seq DESC LIMIT 1)")
        .execute(&pool)
        .await
        .unwrap();
    let hung = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], hung.base());
    hung.hang();
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    let started = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    let took = started.elapsed();
    assert_eq!(code, 6, "{stderr}");
    // pg_terminate_backend fails the watch's connection at once: the exit takes EXIT_BOUND (3 s)
    // from there (3.1 s in all, measured 3 times at the gate repair; R1 read about 3.7 s), so
    // nothing new may block before `end()`
    // (R1's G-5 at the Phase 7 gate: the old 5 s of the watch's own bound was pure slack).
    assert!(
        took < Duration::from_secs(3) + Duration::from_millis(700) + slack,
        "{took:?}"
    );
    in_order(
        &stderr,
        &[
            "lock connection failed",
            "telemetry not delivered within 3 s; exiting 6",
        ],
    );
}

/// The lead's Q-D: a signal during the flush ends it at once, with the code kept.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_signal_during_the_flush_exits_at_once(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    tail_from_another_build(&pool, &url, &dex).await;
    let collector = Collector::start();
    collector.hold();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    s.logged("flushing telemetry before exit 4");
    s.signal("TERM");
    let started = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 4, "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(1), "at once");
    assert!(
        stderr.contains("SIGTERM during the telemetry flush: exiting 4 at once"),
        "{stderr}"
    );
    collector.release();
}

/// The lead's Q-B: the clean exit goes the same bounded way and, against a healthy collector,
/// still delivers its last batch: the `serve` span and the metrics.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_clean_exit_still_delivers_its_last_batch(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    let serve = serve_span(&collector);
    assert_ne!(
        serve.status.as_ref().map(|s| s.code),
        Some(StatusCode::Error as i32)
    );
    assert!(
        serve
            .events
            .iter()
            .any(|e| e.name.contains("stopped cleanly")),
        "{:?}",
        serve.events
    );
    assert!(
        !collector.metric_resources().is_empty(),
        "the metrics' last export"
    );
}

/// R2-1's phases: the lock lost while recovery waits (its read held behind a table lock). No host
/// has started, so the fence holds trivially; exit 6 with an error `serve`, nothing written.
/// (Losing it during `start`, which is now selected against the lock too, has no deterministic
/// staging: `start`'s reads aren't separable from recovery's from outside.)
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn losing_the_lock_while_recovering_exits_6_and_exports_serve(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let before = written(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let collector = Collector::start();
    let s = spawn_exporting(&url, &dex.issuer, &[], collector.base());
    waits(&pool, "SELECT", "Lock").await;
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    in_order(
        &stderr,
        &[
            "lock connection failed",
            "writes fenced",
            "flushing telemetry before exit 6",
        ],
    );
    lock.rollback().await.unwrap();
    assert_eq!(written(&pool).await, before, "nothing was written");
    failed_with(
        &serve_span(&collector),
        "lock_lost",
        "lock connection failed",
    );
}

/// R2-4 (D-078), end to end: a request's log line carries the request's trace. `player joined` is
/// logged inside the first `/players/me`: it has that `api.request`'s trace and a span of it. The
/// host's own lines are in its `host.turn`, a trace of its own that links to each command it
/// carried: a trigger refuses the append, and `append failed; the host stops` is on that turn,
/// whose link names the command's trace. A startup line has `serve`'s.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn log_lines_carry_their_request_s_or_turn_s_trace(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    sqlx::query(
        "CREATE FUNCTION refuse_append() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN RAISE EXCEPTION 'the test refuses this append'; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_append BEFORE INSERT ON log_records
           FOR EACH ROW EXECUTE FUNCTION refuse_append()",
    )
    .execute(&pool)
    .await
    .unwrap();
    let r = call("POST", s.url("/commands"), Some(token), Some("traced"));
    assert_eq!(r.status, 503, "{:?}", r.body);
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    let spans: Vec<Span> = collector.spans().into_iter().map(|(_, s)| s).collect();
    let joined = collector
        .logs_saying("player joined")
        .into_iter()
        .next()
        .expect("the request's line reached the collector");
    assert!(
        spans
            .iter()
            .any(|s| s.name == "api.request" && s.trace_id == joined.trace_id),
        "in the request's trace"
    );
    assert!(
        spans
            .iter()
            .any(|s| s.trace_id == joined.trace_id && s.span_id == joined.span_id),
        "on a span of that trace"
    );
    let fatal = collector
        .logs_saying("append failed; the host stops")
        .into_iter()
        .next()
        .expect("the host's line reached the collector");
    let turn = spans
        .iter()
        .find(|s| s.name == "host.turn" && s.span_id == fatal.span_id)
        .expect("the host's line is on the turn it was logged in");
    assert_eq!(fatal.trace_id, turn.trace_id);
    let commands: Vec<&Vec<u8>> = spans
        .iter()
        .filter(|s| s.name == "api.request" && s.trace_id != joined.trace_id)
        .map(|s| &s.trace_id)
        .collect();
    assert!(
        turn.links.iter().any(|l| commands.contains(&&l.trace_id)),
        "the turn links to the command's trace"
    );
    let serving = collector
        .logs_saying("serving")
        .into_iter()
        .next()
        .expect("the startup line");
    assert_eq!(serving.trace_id, serve_span(&collector).trace_id);
}

/// G0.1 (R2-5), end to end: while the collector refuses, stderr says which signals fail; once it
/// answers again, the recovery reaches the collector, with the outage's count.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn an_export_outage_warns_on_stderr_and_its_recovery_reaches_the_collector(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    collector.reject();
    // Metrics export every 10 s; their WARN is a log line, so the logs export fails next.
    s.logged(r#"telemetry export failed signal="metrics""#);
    s.logged(r#"telemetry export failed signal="logs""#);
    collector.release();
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    let recovered = collector.logs_saying("telemetry export recovered");
    let signals: Vec<String> = recovered
        .iter()
        .filter_map(|l| attribute(&l.attributes, "signal"))
        .collect();
    for signal in ["metrics", "logs"] {
        assert!(
            signals.iter().any(|s| s == signal),
            "{signal} recovered: {signals:?}\n{stderr}"
        );
    }
    for line in &recovered {
        let failed: u64 = attribute(&line.attributes, "failed")
            .and_then(|f| {
                f.trim_start_matches("IntValue(")
                    .trim_end_matches(')')
                    .parse()
                    .ok()
            })
            .expect("failed is a count");
        assert!(failed >= 1, "{line:?}");
    }
}

/// G1.1 (R2-6): one `service.instance.id` per process, the same on each of its signals, and a
/// different one for the next process.
#[test]
fn each_process_has_its_own_instance_id_on_every_signal() {
    let ids: Vec<String> = (0..2)
        .map(|_| {
            let collector = Collector::start();
            let out = Command::new(BIN)
                .arg("telemetry-check")
                .env("OTEL_EXPORTER_OTLP_ENDPOINT", collector.base())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let mut ids: Vec<String> = collector
                .spans()
                .into_iter()
                .map(|(r, _)| r["service.instance.id"].clone())
                .chain(
                    collector
                        .logs()
                        .into_iter()
                        .map(|(r, _)| r["service.instance.id"].clone()),
                )
                .collect();
            assert!(ids.len() >= 2, "a span and a log line");
            ids.dedup();
            assert_eq!(ids.len(), 1, "one ID across the signals: {ids:?}");
            ids.remove(0)
        })
        .collect();
    assert_ne!(ids[0], ids[1], "a fresh ID per process");
    assert_eq!(ids[0].len(), 36, "a UUID: {}", ids[0]);
}

// The lock lost during the shutdown snapshot (R2-1's remaining phase; dev-qa's probes, adopted
// per the lead's RULING-2): a trigger makes the snapshot's INSERT sleep, longer or shorter than
// FENCE_BOUND.

async fn snapshots_sleep(pool: &PgPool, secs: f64) {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION snapshot_sleeps() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN PERFORM pg_sleep({secs}); RETURN NEW; END $$"
    )))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER snapshot_sleeps AFTER INSERT ON snapshots
           FOR EACH ROW EXECUTE FUNCTION snapshot_sleeps()",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// The lock lost while the shutdown snapshot's write is in flight and outlasts `FENCE_BOUND`:
/// exit 6 at once, no flush, and the snapshot never lands.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn losing_the_lock_during_a_long_shutdown_snapshot_exits_at_once(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    let r = call(
        "POST",
        s.url("/commands"),
        Some(dex.token(ALICE_SUB)),
        Some("snap"),
    );
    assert_eq!(r.status, 422);
    let before = written(&pool).await;
    snapshots_sleep(&pool, 3.0).await;
    s.signal("INT");
    waits(&pool, "INSERT INTO snapshots", "PgSleep").await;
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    let t = Instant::now();
    let (code, stderr) = s.exit(PATIENCE);
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "at once: {:?}",
        t.elapsed()
    );
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("writes not fenced within 1 s"), "{stderr}");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        written(&pool).await,
        before,
        "no snapshot after the lock loss"
    );
}

/// The same, but the snapshot's INSERT returns inside `FENCE_BOUND`: its pre-commit check rolls
/// it back, then the fenced flush runs; exit 6, no snapshot.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn losing_the_lock_during_a_short_shutdown_snapshot_rolls_it_back(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    let r = call(
        "POST",
        s.url("/commands"),
        Some(dex.token(ALICE_SUB)),
        Some("snap"),
    );
    assert_eq!(r.status, 422);
    let before = written(&pool).await;
    snapshots_sleep(&pool, 0.6).await;
    s.signal("INT");
    waits(&pool, "INSERT INTO snapshots", "PgSleep").await;
    let pid = lock_backend(&pool).await;
    let _: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 6, "{stderr}");
    in_order(
        &stderr,
        &[
            "lock connection failed",
            "writes fenced: no append",
            "flushing telemetry before exit 6",
        ],
    );
    assert_eq!(written(&pool).await, before, "the snapshot rolled back");
    // P7.4's carry (b): the refused snapshot is part of the exit, at INFO, never "failed".
    assert!(
        stderr.contains("snapshot skipped: writes are fenced"),
        "{stderr}"
    );
    assert!(!stderr.contains("snapshot failed"), "{stderr}");
    let serve = serve_span(&collector);
    failed_with(&serve, "lock_lost", "lock connection failed");
}

// --- P7.4 (D-079): one line per exit, the lock watch's two silences, the replayed tail ---

/// A missing database (s1 i) is `cause=database` with Postgres's own words and SQLSTATE, and no
/// source line.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_missing_database_is_named_by_postgres(pool: PgPool) {
    let dex = DexServer::start();
    let base = url(&pool);
    let missing = format!("{}/p74_no_such_database", base.rsplit_once('/').unwrap().0);
    let (s, _rx) = spawn_serve(&missing, &dex.issuer, &[], &[]);
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 4, "{stderr}");
    stopped(&stderr, "input", "database");
    assert!(
        stderr.contains("database \"p74_no_such_database\" does not exist (SQLSTATE 3D000)"),
        "{stderr}"
    );
    assert!(!stderr.contains(" at line "), "{stderr}");
}

/// G1.2 (D7): records past the newest snapshot are a WARN saying what was measured, and the same
/// numbers are on `serve`; a clean stop's restart replays nothing and says so on `serve`. D3:
/// neither stderr nor the collector carries sqlx's migrations notice.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_replayed_tail_is_a_warning_and_on_serve(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call("POST", s.url("/commands"), Some(token), Some("tail")).status,
        422
    );
    s.kill();
    let (snapshot, head) = snapshot_and_head(&pool).await;
    assert!(head > snapshot, "a tail past the snapshot");
    let attributes = |span: &Span| {
        ["snapshot_seq", "last_seq", "replayed"]
            .map(|key| attribute(&span.attributes, key).unwrap_or_default())
    };
    let ints = |values: [i64; 3]| values.map(|v| format!("IntValue({v})"));
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains(&format!(
            "recovery replayed records past the newest snapshot; the last stop wrote none outcome=\"replayed_tail\" snapshot_seq={snapshot} last_seq={head} replayed={}",
            head - snapshot
        )),
        "{stderr}"
    );
    assert!(stderr.contains(" WARN "), "{stderr}");
    assert_eq!(
        attributes(&serve_span(&collector)),
        ints([snapshot, head, head - snapshot])
    );
    assert!(!stderr.contains("_sqlx_migrations"), "D3: {stderr}");
    assert!(
        collector.logs_saying("_sqlx_migrations").is_empty(),
        "D3: the notice never reaches the collector"
    );
    // The clean stop wrote its snapshot at the head: nothing replayed, nothing said.
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    assert!(!stderr.contains("recovery replayed"), "{stderr}");
    assert_eq!(attributes(&serve_span(&collector)), ints([head, head, 0]));
}

/// G2.5: a paused serve. SIGSTOP longer than the lock watch's bound, then SIGCONT: the watch's
/// timer fires late, which only a paused process (or a blocked runtime) does. Either it exits 6
/// with `cause=lock_watch_late`, or the buffered answer won the race on resuming and it carries
/// on, saying it ran late (R1). The test accepts exactly one of the two and says which.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_paused_serve_is_told_from_a_silent_postgres(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let mut s = serve(&url, &dex.issuer, &[]);
    s.signal("STOP");
    std::thread::sleep(Duration::from_secs(7));
    s.signal("CONT");
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.alive()
        && !s
            .stderr()
            .contains("the lock watch ran late; the lock still answered")
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    if s.alive() {
        let stderr = s.stderr();
        assert!(
            stderr.contains("the lock watch ran late; the lock still answered late_ms="),
            "{stderr}"
        );
        assert!(!stderr.contains("serve stopped"), "{stderr}");
        eprintln!("outcome: the answer won the race; serve carried on");
        s.signal("TERM");
        assert_eq!(s.exit(PATIENCE).0, 0);
        return;
    }
    let (code, stderr) = s.exit(PATIENCE);
    eprintln!("outcome: exit {code}");
    assert_eq!(code, 6, "{stderr}");
    stopped(&stderr, "unclean", "lock_watch_late");
    assert!(
        stderr.contains("error=the lock watch ran ")
            && stderr
                .contains(" ms past its bound: the process was paused, or its runtime blocked"),
        "{stderr}"
    );
    let elapsed: u64 = stderr
        .split("elapsed_ms=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("elapsed_ms: {stderr}"));
    assert!(elapsed >= 6_000, "the pause is in elapsed_ms: {elapsed}");
}

/// A TCP relay to Postgres that can go silent: it stops forwarding with every socket left open, as
/// a paused server or a dead network does.
struct Relay {
    port: u16,
    silent: Arc<std::sync::atomic::AtomicBool>,
}

impl Relay {
    fn to(upstream: String) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent = Arc::new(AtomicBool::new(false));
        let flag = silent.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { return };
                let Ok(server) = std::net::TcpStream::connect(&upstream) else {
                    return;
                };
                for (mut from, mut to) in [
                    (client.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server, client),
                ] {
                    let flag = flag.clone();
                    from.set_read_timeout(Some(Duration::from_millis(20)))
                        .unwrap();
                    std::thread::spawn(move || {
                        use std::io::Write as _;
                        let mut buf = [0; 8192];
                        loop {
                            if flag.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(20));
                                continue;
                            }
                            match from.read(&mut buf) {
                                Ok(0) => return,
                                Ok(n) => {
                                    if to.write_all(&buf[..n]).is_err() {
                                        return;
                                    }
                                }
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) => {}
                                Err(_) => return,
                            }
                        }
                    });
                }
            }
        });
        Self { port, silent }
    }

    fn go_silent(&self) {
        self.silent.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// G2.5: a silent Postgres. Every connection goes through a relay that stops forwarding: the
/// watch's timer fires on time, so it's `cause=postgres_silent`, not a paused serve. Nothing is
/// in flight, so the fence closes and the line would reach the collector too.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_silent_postgres_is_told_from_a_paused_serve(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let (scheme_login, rest) = url.split_once('@').unwrap();
    let (host_port, db) = rest.split_once('/').unwrap();
    let relay = Relay::to(host_port.to_owned());
    let relayed = format!("{scheme_login}@127.0.0.1:{}/{db}", relay.port);
    let s = serve(&relayed, &dex.issuer, &[]);
    relay.go_silent();
    let silent_at = Instant::now();
    let (code, stderr) = s.exit(Duration::from_secs(15));
    assert_eq!(code, 6, "{stderr}");
    stopped(&stderr, "unclean", "postgres_silent");
    assert!(
        stderr.contains("error=Postgres didn't answer the lock watch within 5 s"),
        "{stderr}"
    );
    assert!(stderr.contains("bound_ms=5000"), "{stderr}");
    let elapsed: u64 = stderr
        .split("elapsed_ms=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("elapsed_ms: {stderr}"));
    assert!(
        (5_000..6_000).contains(&elapsed),
        "the timer fired on time: {elapsed}"
    );
    assert!(silent_at.elapsed() < Duration::from_secs(12));
    assert!(
        stderr.contains("writes fenced: no append or snapshot in flight"),
        "{stderr}"
    );
}

/// D5 (P7.4, D-079): a slow append and a slow key lookup are each one WARN in our words, with a
/// fixed operation, inside the call's span (`host.append`, `host.keys`); sqlx's slow-statement
/// WARN, with its SQL, is gone. The key lookup waits on a table lock, as in s2 (a).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_slow_database_call_is_one_warning_in_its_span(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let s = serve(&url, &dex.issuer, &[]);
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    // The key lookup: a lock that blocks even reads, held 1.5 s.
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let keyed = request(
        "POST",
        s.url("/commands"),
        Some(token.clone()),
        Some("slow-keys"),
    );
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    lock.commit().await.unwrap();
    assert_eq!(keyed.join().unwrap().unwrap().status, 422);
    // The append: a trigger that sleeps 1.2 s on each record.
    sqlx::query(
        "CREATE FUNCTION record_sleeps() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN PERFORM pg_sleep(1.2); RETURN NEW; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER record_sleeps AFTER INSERT ON log_records
           FOR EACH ROW EXECUTE FUNCTION record_sleeps()",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        call("POST", s.url("/commands"), Some(token), Some("slow-append")).status,
        422
    );
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    let slow: Vec<&str> = stderr
        .lines()
        .filter(|l| l.contains("a database call was slow"))
        .collect();
    let keys = slow
        .iter()
        .find(|l| l.contains("operation=\"keys\""))
        .unwrap_or_else(|| panic!("no slow keys line:\n{stderr}"));
    assert!(
        keys.contains(" WARN ") && keys.contains("host.keys"),
        "{keys}"
    );
    let append = slow
        .iter()
        .find(|l| l.contains("operation=\"append\""))
        .unwrap_or_else(|| panic!("no slow append line:\n{stderr}"));
    assert!(
        append.contains(" WARN ") && append.contains("host.append"),
        "{append}"
    );
    assert!(
        !stderr.contains("slow statement"),
        "sqlx's own line: {stderr}"
    );
    assert!(
        !stderr.contains("INSERT INTO"),
        "no SQL in the log: {stderr}"
    );
}

/// P7.6c (D-083), end to end through the exporter: a player's lookup is under its
/// `api.request`; a command's `host.append` links to the real append, whose children are the
/// acquire (on the `log` pool), BEGIN, one insert and the commit; the three pools are exported by
/// name, and nothing else names them. No span, line or metric carries the player's subject, and no
/// store span carries SQL, a database name, an address or a user.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_database_calls_and_pools_reach_the_collector(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let token = dex.token(ALICE_SUB);
    let collector = Collector::start();
    let s = serve_exporting(&url, &dex.issuer, &[], collector.base());
    assert_eq!(
        call("GET", s.url("/players/me"), Some(token.clone()), None).status,
        200
    );
    // The default command is rejected (no such ship build), and a rejection is appended too.
    let r = call("POST", s.url("/commands"), Some(token), Some("p76c-calls"));
    assert_eq!(r.status, 422, "{:?}", r.body);
    pool_gauges_exported(&collector).await;
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");

    let spans: Vec<Span> = collector.spans().into_iter().map(|(_, s)| s).collect();
    let by_id = |id: &[u8]| spans.iter().find(|s| s.span_id == id);
    let ancestors = |s: &Span| {
        let mut names = Vec::new();
        let mut at = by_id(&s.parent_span_id);
        while let Some(p) = at {
            names.push(p.name.clone());
            at = by_id(&p.parent_span_id);
        }
        names
    };
    // The lookup, under a request.
    let lookups: Vec<&Span> = spans
        .iter()
        .filter(|s| s.name == "store.account_lookup")
        .collect();
    assert!(!lookups.is_empty());
    for l in &lookups {
        assert!(
            ancestors(l).contains(&"api.request".to_owned()),
            "{:?}",
            ancestors(l)
        );
    }
    // The command's append links to the real one, whose children are the phases.
    let command_append = spans
        .iter()
        .find(|s| s.name == "host.append" && ancestors(s).contains(&"host.command".to_owned()))
        .expect("the command's host.append");
    assert_eq!(command_append.links.len(), 1, "{command_append:?}");
    let real = by_id(&command_append.links[0].span_id).expect("the linked append was exported");
    assert_eq!(real.name, "host.append");
    let phases: Vec<&str> = spans
        .iter()
        .filter(|s| s.parent_span_id == real.span_id)
        .map(|s| s.name.as_str())
        .collect();
    for phase in [
        "store.acquire",
        "store.begin",
        "store.insert",
        "store.commit",
    ] {
        assert_eq!(
            phases.iter().filter(|p| **p == phase).count(),
            1,
            "{phase} in {phases:?}"
        );
    }
    let acquire = spans
        .iter()
        .find(|s| s.name == "store.acquire" && s.parent_span_id == real.span_id)
        .unwrap();
    assert_eq!(
        attribute(&acquire.attributes, "db.client.connection.pool.name").as_deref(),
        Some("log")
    );
    for s in spans.iter().filter(|s| s.name.starts_with("store.")) {
        for kv in &s.attributes {
            assert!(
                !kv.key.starts_with("db.query")
                    && !kv.key.starts_with("server.")
                    && !kv.key.starts_with("db.namespace")
                    && !kv.key.starts_with("db.user")
                    && !kv.key.starts_with("user."),
                "{}: {}",
                s.name,
                kv.key
            );
        }
    }

    // The pools, by name: count, max and waiting for each of the four (the verifier's `replay`
    // since P7.6e, D-085).
    let points = collector.metric_points();
    let pools_of = |metric: &str| {
        let mut names: Vec<String> = points
            .iter()
            .filter(|(m, _, _)| m == metric)
            .filter_map(|(_, a, _)| a.get("db.client.connection.pool.name").cloned())
            .collect();
        names.sort();
        names.dedup();
        names
    };
    for metric in [
        "db.client.connection.count",
        "db.client.connection.max",
        "voidforge.db.pool.waiting",
    ] {
        assert_eq!(
            pools_of(metric),
            ["accounts", "log", "replay", "usernames"],
            "{metric}"
        );
    }
    let max = |pool: &str| {
        points
            .iter()
            .rev()
            .find(|(m, a, _)| {
                m == "db.client.connection.max"
                    && a.get("db.client.connection.pool.name").map(String::as_str) == Some(pool)
            })
            .map(|(_, _, v)| v.clone())
    };
    assert_eq!(max("log").as_deref(), Some("1"));
    assert_eq!(
        max("replay").as_deref(),
        Some("1"),
        "the verifier's one connection"
    );
    assert_eq!(max("accounts").as_deref(), Some("10"), "the default");
    assert!(!pools_of("db.client.connection.wait_time").is_empty());

    // The subject, nowhere.
    for s in &spans {
        for kv in &s.attributes {
            assert!(
                !text(kv.value.as_ref()).contains(ALICE_SUB),
                "{} {}",
                s.name,
                kv.key
            );
        }
    }
    for (_, line) in collector.logs() {
        assert!(!format!("{line:?}").contains(ALICE_SUB), "{line:?}");
    }
    for (name, labels, _) in &points {
        assert!(
            !labels.values().any(|v| v.contains(ALICE_SUB)),
            "{name} {labels:?}"
        );
    }
}

/// Waits for a periodic metrics export (every 10 s) with the pools' gauges in it: at exit the
/// stores are dropped before the last flush, so their series are already absent then.
async fn pool_gauges_exported(collector: &Collector) {
    let deadline = Instant::now() + Duration::from_secs(25);
    while !collector
        .metric_points()
        .iter()
        .any(|(m, _, _)| m == "db.client.connection.max")
    {
        assert!(Instant::now() < deadline, "no pool gauges exported");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// P7.6c (D-083): `--accounts-connections` sizes the accounts pool, as its `max` says.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn accounts_connections_sizes_the_accounts_pool(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--accounts-connections", "2"],
        collector.base(),
    );
    pool_gauges_exported(&collector).await;
    s.signal("TERM");
    let (code, stderr) = s.exit(PATIENCE);
    assert_eq!(code, 0, "{stderr}");
    let max: Vec<String> = collector
        .metric_points()
        .into_iter()
        .filter(|(m, a, _)| {
            m == "db.client.connection.max"
                && a.get("db.client.connection.pool.name").map(String::as_str) == Some("accounts")
        })
        .map(|(_, _, v)| v)
        .collect();
    assert!(
        !max.is_empty() && max.iter().all(|v| v == "2"),
        "{max:?} {:?}",
        collector
            .metric_points()
            .iter()
            .map(|(m, a, v)| format!("{m} {a:?} {v}"))
            .collect::<Vec<_>>()
    );
}

// --- serve's verifier (P7.6e, D-085) ---

/// The value planted into a record behind a snapshot: a valid rejection reason other than the one
/// replay finds (`unknown_ship_build`). The verifier finds the record; neither value may reach a
/// span, log record, metric or line (D-047).
const PLANTED: &str = "not_owner";
/// The idempotency keys of the commands `two_intervals` sends.
const KEYS: [&str; 6] = ["v00", "v01", "v02", "v10", "v11", "v12"];

/// Two clean runs of serve, each ending in a snapshot at the head: snapshots 0, `a` and `b`, so
/// two closed intervals of this build, `(0, a]` and `(a, b]`. Returns (a, b).
async fn two_intervals(pool: &PgPool, url: &str, dex: &DexServer) -> (i64, i64) {
    for round in 0..2 {
        let s = serve(url, &dex.issuer, &["--verify-every-secs", "0"]);
        for i in 0..3 {
            let r = call(
                "POST",
                s.url("/commands"),
                Some(dex.token(ALICE_SUB)),
                Some(KEYS[round * 3 + i]),
            );
            assert_eq!(r.status, 422);
        }
        s.signal("TERM");
        assert_eq!(s.exit(PATIENCE).0, 0);
    }
    let seqs: Vec<i64> = sqlx::query_scalar("SELECT seq FROM snapshots ORDER BY seq")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(seqs.len(), 3, "snapshots {seqs:?}");
    (seqs[1], seqs[2])
}

fn replay_spans(collector: &Collector) -> Vec<Span> {
    collector
        .spans()
        .into_iter()
        .map(|(_, span)| span)
        .filter(|span| span.name == "replay")
        .collect()
}

/// Waits until `n` replay spans are exported, bounded: the first run is at once, then one each
/// 10 s (the floor), plus the span export's own interval.
fn wait_for_replays(collector: &Collector, n: usize) -> Vec<Span> {
    let deadline = Instant::now() + PATIENCE + Duration::from_secs(10 * n as u64);
    loop {
        let spans = replay_spans(collector);
        if spans.len() >= n {
            return spans;
        }
        assert!(
            Instant::now() < deadline,
            "{} replay spans, wanted {n}",
            spans.len()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn int_attribute(span: &Span, key: &str) -> Option<i64> {
    attribute(&span.attributes, key).and_then(|v| {
        v.trim_start_matches("IntValue(")
            .trim_end_matches(')')
            .parse()
            .ok()
    })
}

/// Waits, bounded, until metric `name` with `labels` is last exported as `want`.
fn wait_for_metric(collector: &Collector, name: &str, labels: &[(&str, &str)], want: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let got = latest(collector, name, labels);
        if got.as_deref() == Some(want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{name} {labels:?}: last {got:?}, wanted {want}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The latest exported value of metric `name` with `labels`.
fn latest(collector: &Collector, name: &str, labels: &[(&str, &str)]) -> Option<String> {
    collector
        .metric_points()
        .into_iter()
        .filter(|(n, l, _)| {
            n == name
                && labels
                    .iter()
                    .all(|(k, v)| l.get(*k).map(String::as_str) == Some(*v))
        })
        .map(|(_, _, v)| v)
        .next_back()
}

/// G7.2 and G7.3 (P7.6e, D-085), through the fake collector: serve's verifier takes the newest
/// interval first (verified: OK), then the older, tampered one (diverged: error, with seq and
/// kind), and holds the verdict; each run is a root `replay` span; the metrics say so; the
/// tampered text reaches nothing; serve keeps serving, and a stop is still clean and prompt.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_verifier_finds_a_damaged_interval_behind_the_snapshots(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let (a, b) = two_intervals(&pool, &url, &dex).await;
    // s7 `old`: a record behind a snapshot, which recovery never reads.
    let tampered: i64 = sqlx::query_scalar(
        "UPDATE log_records SET outcome = jsonb_build_object('result', 'rejected', 'reason', $1::text)
         WHERE seq = (SELECT min(seq) FROM log_records WHERE outcome->>'result' = 'rejected')
         RETURNING seq",
    )
    .bind(PLANTED)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(tampered <= a);
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--verify-every-secs", "10"],
        collector.base(),
    );
    let spans = wait_for_replays(&collector, 3);
    // The newest first, verified.
    let first = &spans[0];
    assert_eq!(int_attribute(first, "from_seq"), Some(a), "{first:?}");
    assert_eq!(int_attribute(first, "to_seq"), Some(b));
    assert_eq!(
        attribute(&first.attributes, "result").as_deref(),
        Some("verified")
    );
    assert_ne!(
        first.status.as_ref().map(|s| s.code),
        Some(StatusCode::Error as i32)
    );
    // Then the older one: diverged at the tampered record.
    let diverged = spans
        .iter()
        .find(|s| attribute(&s.attributes, "result").as_deref() == Some("diverged"))
        .expect("a diverged run");
    assert_eq!(int_attribute(diverged, "from_seq"), Some(0));
    assert_eq!(int_attribute(diverged, "seq"), Some(tampered));
    assert_eq!(
        attribute(&diverged.attributes, "kind").as_deref(),
        Some("outcome")
    );
    assert_eq!(
        attribute(&diverged.attributes, "error.type").as_deref(),
        Some("diverged")
    );
    assert_eq!(
        diverged.status.as_ref().map(|s| s.code),
        Some(StatusCode::Error as i32)
    );
    // Every run is its own root (A1), never a child of `serve`.
    assert!(
        spans.iter().all(|s| s.parent_span_id.is_empty()),
        "root spans"
    );
    // The verdict sticks while later intervals verify (§1).
    let _ = wait_for_replays(&collector, 5);
    wait_for_metric(&collector, "voidforge.replay.verdict", &[], "2");
    assert_eq!(
        latest(
            &collector,
            "voidforge.replay.finding",
            &[("kind", "outcome")]
        ),
        Some(tampered.to_string())
    );
    wait_for_metric(
        &collector,
        "voidforge.replay.intervals.verifiable",
        &[],
        "2",
    );
    wait_for_metric(
        &collector,
        "voidforge.replay.intervals.other_build",
        &[],
        "0",
    );
    wait_for_metric(&collector, "voidforge.replay.period", &[], "10");
    for result in ["verified", "diverged", "refused", "error", "none"] {
        assert!(
            latest(&collector, "voidforge.replay.runs", &[("result", result)]).is_some(),
            "runs {result} born"
        );
    }
    // Report only (A2): serve still answers.
    let r = call(
        "POST",
        s.url("/commands"),
        Some(dex.token(ALICE_SUB)),
        Some("after"),
    );
    assert_eq!(r.status, 422);
    // Never the tampered text (D-047): no span, log record, metric or line carries it.
    let everything = format!(
        "{:?}{:?}{:?}{}",
        collector.spans(),
        collector.logs(),
        collector.metric_points(),
        s.stderr()
    );
    assert!(!everything.contains(PLANTED), "the planted value leaked");
    // The value replay found is a real rejection serve's own API telemetry may name; the
    // verifier's signals never do.
    let verifier = format!(
        "{:?}{:?}{:?}{}",
        replay_spans(&collector),
        collector.logs_saying("replay"),
        collector
            .metric_points()
            .into_iter()
            .filter(|(n, _, _)| n.starts_with("voidforge.replay"))
            .collect::<Vec<_>>(),
        s.stderr()
            .lines()
            .filter(|l| l.contains("verifier") || l.contains("replay"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        !verifier.contains("unknown_ship_build"),
        "the found value leaked"
    );
    // A1: the stop is clean and prompt, the verifier running.
    s.signal("TERM");
    let (code, _) = s.exit(PATIENCE);
    assert_eq!(code, 0);
}

/// RULING-2 (P7.6e, D-085): a record behind a snapshot that no longer decodes (well-formed JSON of
/// the wrong shape) is a finding for serve's verifier, diverged and malformed at its seq, sticky,
/// and the run records the interval it was reading (the read failed, the interval is still its).
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_record_that_no_longer_decodes_is_a_malformed_finding(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let (a, _) = two_intervals(&pool, &url, &dex).await;
    let bad: i64 = sqlx::query_scalar(
        "UPDATE log_records SET outcome = '{\"shape\": \"wrong\"}'::jsonb
         WHERE seq = (SELECT min(seq) FROM log_records WHERE seq > 0) RETURNING seq",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(bad <= a);
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--verify-every-secs", "10"],
        collector.base(),
    );
    let spans = wait_for_replays(&collector, 2);
    let found = spans
        .iter()
        .find(|s| attribute(&s.attributes, "result").as_deref() == Some("diverged"))
        .expect("a diverged run");
    assert_eq!(
        attribute(&found.attributes, "kind").as_deref(),
        Some("malformed")
    );
    assert_eq!(int_attribute(found, "seq"), Some(bad));
    assert_eq!(
        int_attribute(found, "from_seq"),
        Some(0),
        "the interval, though the read failed"
    );
    assert_eq!(int_attribute(found, "to_seq"), Some(a));
    wait_for_metric(&collector, "voidforge.replay.verdict", &[], "2");
    wait_for_metric(
        &collector,
        "voidforge.replay.finding",
        &[("kind", "malformed")],
        &bad.to_string(),
    );
    assert!(!format!("{:?}", replay_spans(&collector)).contains("wrong"));
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// A3: another build's interval is skipped, never run and never refused; the verdict stays
/// none, and the coverage says so.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_verifier_skips_another_build_s_intervals(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let (a, _) = two_intervals(&pool, &url, &dex).await;
    sqlx::query("UPDATE log_records SET engine_build = '0.0.9+p76etamper' WHERE seq <= $1")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--verify-every-secs", "10"],
        collector.base(),
    );
    let spans = wait_for_replays(&collector, 3);
    assert!(
        spans
            .iter()
            .all(|s| attribute(&s.attributes, "result").as_deref() == Some("verified")),
        "only the newest, this build's interval runs: {:?}",
        spans
            .iter()
            .map(|s| attribute(&s.attributes, "result"))
            .collect::<Vec<_>>()
    );
    assert!(
        spans
            .iter()
            .all(|s| int_attribute(s, "from_seq") == Some(a))
    );
    wait_for_metric(
        &collector,
        "voidforge.replay.intervals.other_build",
        &[],
        "1",
    );
    wait_for_metric(
        &collector,
        "voidforge.replay.intervals.verifiable",
        &[],
        "1",
    );
    wait_for_metric(&collector, "voidforge.replay.verdict", &[], "1");
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}

/// `--verify-every-secs 0`: off, said at start, a period of 0 and verdict none, no run.
#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn the_verifier_off_says_so(pool: PgPool) {
    let (url, dex) = seeded(&pool).await;
    let collector = Collector::start();
    let s = serve_exporting(
        &url,
        &dex.issuer,
        &["--verify-every-secs", "0"],
        collector.base(),
    );
    s.logged("the verifier is off");
    wait_for_metric(&collector, "voidforge.replay.period", &[], "0");
    wait_for_metric(&collector, "voidforge.replay.verdict", &[], "0");
    assert!(replay_spans(&collector).is_empty());
    s.signal("TERM");
    assert_eq!(s.exit(PATIENCE).0, 0);
}
