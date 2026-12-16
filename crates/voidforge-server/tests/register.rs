//! `POST /register` (P6.3, D-073), through the real route and the API's own layers, with a fake
//! dex and an in-memory username store, so every answer and every half-done state is staged
//! exactly, without Postgres. The real dex and Postgres are `tests/dex_grpc.rs` and
//! `tests/register_db.rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use uuid::Uuid;
use voidforge_server::dex::{CreateLoginError, LOCAL_CONNECTOR, Password, subject_for};
use voidforge_server::register::{BoxFuture, Cap, Invite, Logins, Registrar, method_router};
use voidforge_store::usernames::{Holder, Login, Reserve, UsernameError, UsernameStore};

const INVITE: &str = "test-only-invite-not-a-secret-0123456789ab";
const ISSUER: &str = "http://127.0.0.1:5556/dex";
/// The fake's key for the password of the request being handled.
const LAST: &str = "<last request>";

// --- A fake dex ---

/// How the fake answers `create`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Normal,
    Unavailable,
    NoAnswer,
    Other,
    /// Wait this long, then create the user anyway: a dex that commits after the client gave up.
    Late(Duration),
    /// Create the user, then answer UNAVAILABLE: a reply lost after dex's commit (Phase 6 gate,
    /// R2's repro).
    CommittedUnavailable,
}

#[derive(Default)]
struct FakeDex {
    /// user ID -> (email as dex stores it, lowercased; username; password).
    users: Mutex<HashMap<Uuid, (String, String, String)>>,
    mode: Mutex<Option<Mode>>,
    lookups_down: Mutex<bool>,
    creates: AtomicU64,
    lists: AtomicU64,
    verifies: AtomicU64,
}

impl FakeDex {
    fn set(&self, mode: Mode) {
        *self.mode.lock().unwrap() = Some(mode);
    }
    fn calls(&self) -> u64 {
        self.creates.load(Ordering::SeqCst)
            + self.lists.load(Ordering::SeqCst)
            + self.verifies.load(Ordering::SeqCst)
    }
    fn insert(&self, id: Uuid, email: &str, username: &str, password: &str) {
        self.users.lock().unwrap().insert(
            id,
            (
                email.to_ascii_lowercase(),
                username.to_owned(),
                password.to_owned(),
            ),
        );
    }
    fn has_email(&self, email: &str) -> bool {
        let email = email.to_ascii_lowercase();
        self.users.lock().unwrap().values().any(|u| u.0 == email)
    }
}

struct Dex(Arc<FakeDex>, Arc<Mutex<HashMap<String, String>>>);

impl Logins for Dex {
    fn create<'a>(
        &'a self,
        user_id: Uuid,
        email: &'a str,
        username: &'a str,
        password: &'a Password,
    ) -> BoxFuture<'a, Result<(), CreateLoginError>> {
        // `Password` never shows its text, so the fake keeps what the test sent for the email.
        let _ = password;
        Box::pin(async move {
            let f = &self.0;
            f.creates.fetch_add(1, Ordering::SeqCst);
            let mode = f.mode.lock().unwrap().unwrap_or(Mode::Normal);
            let pw = self
                .1
                .lock()
                .unwrap()
                .get(email)
                .cloned()
                .unwrap_or_default();
            match mode {
                Mode::Unavailable => return Err(CreateLoginError::Unavailable),
                Mode::CommittedUnavailable => {
                    f.insert(user_id, email, username, &pw);
                    return Err(CreateLoginError::Unavailable);
                }
                Mode::NoAnswer => {
                    f.insert(user_id, email, username, &pw);
                    return Err(CreateLoginError::NoAnswer);
                }
                Mode::Other => return Err(CreateLoginError::Other("Unknown error")),
                Mode::Late(d) => {
                    // The client's bound fires first; dex commits regardless.
                    let f2 = f.clone();
                    let (email, username) = (email.to_owned(), username.to_owned());
                    tokio::spawn(async move {
                        tokio::time::sleep(d).await;
                        f2.insert(user_id, &email, &username, &pw);
                    });
                    tokio::time::sleep(d * 2).await;
                    return Ok(());
                }
                Mode::Normal => {}
            }
            if f.has_email(email) {
                return Err(CreateLoginError::Taken);
            }
            f.insert(user_id, email, username, &pw);
            Ok(())
        })
    }

    fn email_of(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<String>, CreateLoginError>> {
        Box::pin(async move {
            self.0.lists.fetch_add(1, Ordering::SeqCst);
            if *self.0.lookups_down.lock().unwrap() {
                return Err(CreateLoginError::Unavailable);
            }
            Ok(self
                .0
                .users
                .lock()
                .unwrap()
                .get(&user_id)
                .map(|u| u.0.clone()))
        })
    }

    fn verify<'a>(
        &'a self,
        email: &'a str,
        _password: &'a Password,
    ) -> BoxFuture<'a, Result<bool, CreateLoginError>> {
        Box::pin(async move {
            self.0.verifies.fetch_add(1, Ordering::SeqCst);
            // The password of the request being handled (see `Harness::post`), whatever its email.
            let sent = self
                .1
                .lock()
                .unwrap()
                .get(LAST)
                .cloned()
                .unwrap_or_default();
            Ok(self
                .0
                .users
                .lock()
                .unwrap()
                .values()
                .any(|u| u.0 == email && u.2 == sent))
        })
    }
}

// --- An in-memory username store, with a clock the test moves ---

#[derive(Clone)]
struct Row {
    login: Login,
    username: String,
    reserved_ms: u64,
    confirmed: bool,
}

#[derive(Default)]
struct Memory {
    rows: Mutex<Vec<Row>>,
    now_ms: AtomicU64,
    reserves: AtomicU64,
}

impl Memory {
    fn advance(&self, d: Duration) {
        self.now_ms
            .fetch_add(u64::try_from(d.as_millis()).unwrap(), Ordering::SeqCst);
    }
    fn row(&self, username: &str) -> Option<Row> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.username.eq_ignore_ascii_case(username))
            .cloned()
    }
}

struct Store(Arc<Memory>);

impl UsernameStore for Store {
    async fn reserve(&self, login: &Login, username: &str) -> Result<Reserve, UsernameError> {
        let m = &self.0;
        m.reserves.fetch_add(1, Ordering::SeqCst);
        let now = m.now_ms.load(Ordering::SeqCst);
        let mut rows = m.rows.lock().unwrap();
        if let Some(r) = rows
            .iter()
            .find(|r| r.username.eq_ignore_ascii_case(username))
        {
            return Ok(Reserve::Held(Holder {
                login: r.login.clone(),
                username: r.username.clone(),
                confirmed: r.confirmed,
                age_ms: now.saturating_sub(r.reserved_ms),
            }));
        }
        rows.push(Row {
            login: login.clone(),
            username: username.to_owned(),
            reserved_ms: now,
            confirmed: false,
        });
        Ok(Reserve::Reserved)
    }

    async fn confirm(&self, login: &Login) -> Result<bool, UsernameError> {
        let mut rows = self.0.rows.lock().unwrap();
        match rows.iter_mut().find(|r| r.login == *login) {
            Some(r) => {
                r.confirmed = true;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    async fn release(&self, login: &Login, min_age_ms: u64) -> Result<bool, UsernameError> {
        let now = self.0.now_ms.load(Ordering::SeqCst);
        let mut rows = self.0.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|r| {
            !(r.login == *login && !r.confirmed && now.saturating_sub(r.reserved_ms) >= min_age_ms)
        });
        Ok(rows.len() < before)
    }
}

// --- The harness ---

struct Harness {
    base: String,
    http: reqwest::Client,
    dex: Arc<FakeDex>,
    passwords: Arc<Mutex<HashMap<String, String>>>,
    store: Arc<Memory>,
    clock: Arc<Mutex<Instant>>,
}

struct Reply {
    status: u16,
    retry_after: Option<String>,
    body: Value,
    raw: String,
}

struct Setup {
    invite: Option<&'static str>,
    per_minute: u32,
    burst: u32,
    create_bound: Duration,
    grace: Duration,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            invite: Some(INVITE),
            per_minute: 60,
            burst: 20,
            create_bound: Duration::from_secs(20),
            grace: Duration::from_secs(60),
        }
    }
}

async fn harness(setup: Setup) -> Harness {
    let dex = Arc::new(FakeDex::default());
    let passwords = Arc::new(Mutex::new(HashMap::new()));
    let store = Arc::new(Memory::default());
    let clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let registrar = Arc::new(Registrar {
        invite: setup.invite.map(|i| Invite::new(i).unwrap()),
        cap: Cap::new(
            setup.per_minute,
            setup.burst,
            Arc::new(move || *c.lock().unwrap()),
        ),
        issuer: ISSUER.to_owned(),
        usernames: Arc::new(Store(store.clone())),
        logins: Arc::new(Dex(dex.clone(), passwords.clone())),
        create_bound: setup.create_bound,
        grace: setup.grace,
        refusals: voidforge_server::register::refusals(),
    });
    let app = voidforge_server::api::layered(
        axum::Router::new().route("/register", method_router::<Arc<Registrar>>()),
    )
    .with_state(registrar);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Harness {
        base,
        http: reqwest::Client::new(),
        dex,
        passwords,
        store,
        clock,
    }
}

impl Harness {
    async fn raw(&self, content_type: Option<&str>, body: impl Into<reqwest::Body>) -> Reply {
        let mut req = self.http.post(format!("{}/register", self.base)).body(body);
        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }
        let r = req.send().await.unwrap();
        let status = r.status().as_u16();
        let retry_after = r
            .headers()
            .get("retry-after")
            .map(|v| v.to_str().unwrap().to_owned());
        let raw = r.text().await.unwrap();
        let body = serde_json::from_str(&raw).unwrap_or(Value::Null);
        Reply {
            status,
            retry_after,
            body,
            raw,
        }
    }

    async fn post(&self, invite: &str, username: &str, email: &str, password: &str) -> Reply {
        // The fake dex's create reads what this test sent for the email, and verify what it sent
        // last.
        self.passwords
            .lock()
            .unwrap()
            .insert(email.trim().to_ascii_lowercase(), password.to_owned());
        self.passwords
            .lock()
            .unwrap()
            .insert(email.trim().to_owned(), password.to_owned());
        self.passwords
            .lock()
            .unwrap()
            .insert(LAST.to_owned(), password.to_owned());
        let body =
            json!({"invite": invite, "username": username, "email": email, "password": password});
        self.raw(Some("application/json"), body.to_string()).await
    }

    async fn ok(&self, username: &str, email: &str) -> Reply {
        self.post(INVITE, username, email, "correct horse").await
    }

    fn advance_clock(&self, d: Duration) {
        *self.clock.lock().unwrap() += d;
    }
}

fn assert_error(r: &Reply, status: u16, code: &str) {
    assert_eq!(
        (r.status, r.body["code"].as_str()),
        (status, Some(code)),
        "{}",
        r.raw
    );
}

// --- The order: closed, invite, validation, cap ---

#[tokio::test]
async fn closed_registration_is_503_registration_closed_without_retry_after() {
    let h = harness(Setup {
        invite: None,
        ..Setup::default()
    })
    .await;
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "registration_closed");
    assert_eq!(r.retry_after, None);
    assert_eq!(h.dex.calls() + h.store.reserves.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_wrong_invite_is_403_and_touches_nothing() {
    let h = harness(Setup::default()).await;
    let prefix = &INVITE[..INVITE.len() - 1];
    let longer = format!("{INVITE}x");
    let upper = INVITE.to_ascii_uppercase();
    for wrong in [
        "",
        "x",
        prefix,
        longer.as_str(),
        upper.as_str(),
        " test-only-invite",
    ] {
        let r = h.ok_with_invite(wrong).await;
        assert_error(&r, 403, "invalid_invite");
    }
    // A wrong invite with an invalid body still says invalid_invite: the invite comes first.
    let r = h.post("nope", "x", "not an email", "short").await;
    assert_error(&r, 403, "invalid_invite");
    assert_eq!(h.dex.calls(), 0, "no hashing and no dex call");
    assert_eq!(
        h.store.reserves.load(Ordering::SeqCst),
        0,
        "no database work"
    );
    // And no slot of the cap: a burst of 1 still admits the next good registration.
    let h = harness(Setup {
        burst: 1,
        per_minute: 1,
        ..Setup::default()
    })
    .await;
    for _ in 0..5 {
        assert_error(&h.ok_with_invite("wrong").await, 403, "invalid_invite");
    }
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 201);
}

impl Harness {
    async fn ok_with_invite(&self, invite: &str) -> Reply {
        self.post(invite, "Alice", "alice@example.com", "correct horse")
            .await
    }
}

#[tokio::test]
async fn each_invalid_field_is_its_400_and_spends_nothing() {
    let h = harness(Setup {
        burst: 1,
        per_minute: 1,
        ..Setup::default()
    })
    .await;
    let a73 = "a".repeat(73);
    let long_email = format!("{}@example.com", "a".repeat(243)); // 255 bytes
    // Past the body limit (a 5 MB one, which D-072 found dex accepts, is refused the same way).
    let huge = format!("{}@example.com", "a".repeat(8 * 1024));
    let cases: Vec<(&str, &str, String, &str)> = vec![
        (
            "invalid_username",
            "ab",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "abcdefghijklmnopqrstu",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "1alice",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "al ice",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "alicé",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "YOU",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "Unowned",
            "a@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_username",
            "",
            "a@example.com".into(),
            "correct horse",
        ),
        ("invalid_email", "alice", String::new(), "correct horse"),
        ("invalid_email", "alice", "alice".into(), "correct horse"),
        ("invalid_email", "alice", "a@b".into(), "correct horse"),
        (
            "invalid_email",
            "alice",
            "a@@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_email",
            "alice",
            "a b@example.com".into(),
            "correct horse",
        ),
        (
            "invalid_email",
            "alice",
            "ä@example.com".into(),
            "correct horse",
        ),
        ("invalid_email", "alice", "a@-x.com".into(), "correct horse"),
        (
            "invalid_email",
            "alice",
            "a@xn--exmple-cua.com".into(),
            "correct horse",
        ),
        ("invalid_email", "alice", "a@x..com".into(), "correct horse"),
        (
            "invalid_email",
            "alice",
            format!("{}@example.com", "a".repeat(65)),
            "correct horse",
        ),
        ("invalid_email", "alice", long_email, "correct horse"),
        (
            "invalid_password",
            "alice",
            "a@example.com".into(),
            "1234567",
        ),
        (
            "invalid_password",
            "alice",
            "a@example.com".into(),
            "ééééééé",
        ),
        ("invalid_password", "alice", "a@example.com".into(), &a73),
        (
            "invalid_password",
            "alice",
            "a@example.com".into(),
            "correct\0horse",
        ),
        (
            "invalid_password",
            "alice",
            "a@example.com".into(),
            "correct\x7fhorse",
        ),
        (
            "invalid_password",
            "alice",
            "a@example.com".into(),
            "correct\nhorse",
        ),
    ];
    for (code, username, email, password) in &cases {
        let r = h.post(INVITE, username, email, password).await;
        assert_error(&r, 400, code);
    }
    // 25 € (75 bytes): too long, though 25 characters.
    let r = h
        .post(INVITE, "alice", "a@example.com", &"€".repeat(25))
        .await;
    assert_error(&r, 400, "invalid_password");
    let r = h.post(INVITE, "alice", &huge, "correct horse").await;
    assert_error(&r, 400, "malformed_body");
    // The first failure answers: username before email before password.
    assert_error(
        &h.post(INVITE, "x", "bad", "short").await,
        400,
        "invalid_username",
    );
    assert_error(
        &h.post(INVITE, "alice", "bad", "short").await,
        400,
        "invalid_email",
    );
    assert_eq!(h.dex.calls() + h.store.reserves.load(Ordering::SeqCst), 0);
    // None spent the cap (burst 1).
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 201);
}

#[tokio::test]
async fn the_bounds_that_pass() {
    let h = harness(Setup::default()).await;
    let ok = [
        ("abc", "a@b.co", "12345678".to_owned()),
        ("A-b_c9", "x.y+z@sub.example.com", "ééééééé€".to_owned()), // 8 characters
        ("Twenty_characters_ok", "q@example.com", "€".repeat(24)),  // 72 bytes
        (
            "Spaced",
            "  spaced@example.com\t",
            "  spaces kept  ".to_owned(),
        ),
    ];
    for (i, (u, e, p)) in ok.iter().enumerate() {
        let r = h.post(INVITE, &format!(" {u} "), e, p).await;
        assert_eq!(r.status, 201, "case {i}: {}", r.raw);
        assert_eq!(r.body, json!({"username": u}), "trimmed, case kept");
    }
    let local64 = format!("{}@example.com", "a".repeat(64));
    assert_eq!(h.ok("local64", &local64).await.status, 201);
    let email254 = format!("a@{}.com", "b".repeat(248));
    assert_eq!(email254.len(), 254);
    // A 248-byte label is a plausibility pass here (labels aren't capped at 63).
    assert_eq!(h.ok("max254", &email254).await.status, 201);
}

#[tokio::test]
async fn every_malformed_body_is_400_with_a_fixed_message() {
    let h = harness(Setup::default()).await;
    let good = json!({"invite": INVITE, "username": "alice", "email": "a@example.com", "password": "correct horse"});
    let mut missing = good.clone();
    missing.as_object_mut().unwrap().remove("password");
    let mut extra = good.clone();
    extra["admin"] = json!(true);
    let mut typed = good.clone();
    typed["password"] = json!(12_345_678);
    let bodies: Vec<(Option<&str>, String)> = vec![
        (Some("application/json"), "not json".into()),
        (Some("application/json"), String::new()),
        (Some("application/json"), "[]".into()),
        (Some("text/plain"), good.to_string()),
        (None, good.to_string()),
        (Some("application/json"), missing.to_string()),
        (Some("application/json"), extra.to_string()),
        (Some("application/json"), typed.to_string()),
        (Some("application/json"), format!("{} ", good).repeat(100)),
    ];
    let mut messages = std::collections::BTreeSet::new();
    for (ct, body) in bodies {
        let r = h.raw(ct, body).await;
        assert_error(&r, 400, "malformed_body");
        messages.insert(r.body["message"].as_str().unwrap().to_owned());
    }
    assert_eq!(messages.len(), 1, "one fixed message: {messages:?}");
    // `application/json; charset=utf-8` is JSON.
    let r = h
        .raw(Some("application/json; charset=utf-8"), good.to_string())
        .await;
    assert_eq!(r.status, 201, "{}", r.raw);
    // The body limit: 4 KiB.
    let padded = |n: usize| {
        let mut b = json!({"invite": INVITE, "username": "bob", "email": "b@example.com", "password": "correct horse"}).to_string();
        let pad = n - b.len();
        b.insert_str(1, &" ".repeat(pad));
        b
    };
    let r = h.raw(Some("application/json"), padded(4096)).await;
    assert_eq!(r.status, 201, "exactly 4 KiB is accepted: {}", r.raw);
    let r = h.raw(Some("application/json"), padded(4097)).await;
    assert_error(&r, 400, "malformed_body");
}

#[tokio::test]
async fn the_cap_admits_exactly_its_burst_in_parallel_then_429_with_the_real_wait() {
    let h = Arc::new(
        harness(Setup {
            per_minute: 6,
            burst: 3,
            ..Setup::default()
        })
        .await,
    );
    let mut tasks = Vec::new();
    for i in 0..12 {
        let h = h.clone();
        tasks.push(tokio::spawn(async move {
            h.ok(&format!("racer{i}"), &format!("racer{i}@example.com"))
                .await
        }));
    }
    let mut created = 0;
    let mut limited = Vec::new();
    for t in tasks {
        let r = t.await.unwrap();
        match r.status {
            201 => created += 1,
            429 => {
                assert_eq!(r.body["code"], "rate_limited");
                limited.push(r.retry_after.unwrap());
            }
            s => panic!("{s}: {}", r.raw),
        }
    }
    assert_eq!(created, 3, "exactly the burst");
    // The clock hasn't moved: the next slot is one period (10 s) away.
    assert!(limited.iter().all(|s| s == "10"), "{limited:?}");
    assert_eq!(h.dex.creates.load(Ordering::SeqCst), 3);
    // 9.5 s on: 1 s to wait (rounded up). 10 s on: one more conforms, then 10 s again.
    h.advance_clock(Duration::from_millis(9_500));
    assert_eq!(
        h.ok("later1", "later1@example.com")
            .await
            .retry_after
            .as_deref(),
        Some("1")
    );
    h.advance_clock(Duration::from_millis(500));
    assert_eq!(h.ok("later2", "later2@example.com").await.status, 201);
    assert_eq!(
        h.ok("later3", "later3@example.com")
            .await
            .retry_after
            .as_deref(),
        Some("10")
    );
}

#[tokio::test]
async fn refused_attempts_after_the_cap_count_and_are_not_refunded() {
    let h = harness(Setup {
        per_minute: 1,
        burst: 2,
        ..Setup::default()
    })
    .await;
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 201);
    // Taken username: counted (a database read happened).
    assert_error(
        &h.ok("ALICE", "other@example.com").await,
        409,
        "username_taken",
    );
    // Both slots are spent.
    assert_error(
        &h.ok("Carol", "carol@example.com").await,
        429,
        "rate_limited",
    );
}

// --- Success, the taken answers, and dex's failures ---

#[tokio::test]
async fn a_registration_creates_the_login_and_confirms_its_row() {
    let h = harness(Setup::default()).await;
    let r = h.ok("Alice", "Alice@Example.com").await;
    assert_eq!((r.status, &r.body), (201, &json!({"username": "Alice"})));
    let row = h.store.row("alice").unwrap();
    assert!(row.confirmed);
    assert_eq!(row.login.issuer, ISSUER);
    let id = Uuid::parse_str(&row.login.dex_user_id).unwrap();
    assert_eq!(id.get_version_num(), 7);
    assert_eq!(
        row.login.subject,
        subject_for(&id.to_string(), LOCAL_CONNECTOR)
    );
    let users = h.dex.users.lock().unwrap();
    assert_eq!(users[&id].0, "alice@example.com");
    assert_eq!(users[&id].1, "Alice");
}

#[tokio::test]
async fn a_taken_username_ignores_case_and_a_taken_email_releases_the_row() {
    let h = harness(Setup::default()).await;
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 201);
    assert_error(
        &h.ok("aLiCe", "new@example.com").await,
        409,
        "username_taken",
    );
    let r = h.ok("Bob", "ALICE@example.com").await;
    assert_error(&r, 409, "email_taken");
    assert!(
        h.store.row("bob").is_none(),
        "dex said taken: the row is gone"
    );
    // So Bob can register with another email at once.
    assert_eq!(h.ok("Bob", "bob@example.com").await.status, 201);
}

/// QA's F1 (0421e2d's `qa_s1_collider_confirms_first_then_a_gets_500`): dex commits A's user,
/// B collides on the name, finds A's login and confirms A's row (409 for B), and only then does
/// A's own confirm run. A's login and row are both fine, so A gets 201, not 500.
#[tokio::test]
async fn a_collider_confirming_the_row_first_still_gives_its_owner_201() {
    let h = Arc::new(harness(Setup::default()).await);
    // dex commits A's user at 300 ms and answers A at 600 ms.
    h.dex.set(Mode::Late(Duration::from_millis(300)));
    let ha = h.clone();
    let a = tokio::spawn(async move { ha.ok("Racer", "a@example.com").await });
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert!(h.dex.has_email("a@example.com"), "dex has A by now");
    let b = h.ok("racer", "b@example.com").await;
    assert_error(&b, 409, "username_taken");
    assert!(
        h.store.row("Racer").unwrap().confirmed,
        "B's resolution confirmed A's row"
    );
    let a = a.await.unwrap();
    assert_eq!(a.status, 201, "{}", a.raw);
    assert_eq!(a.body, json!({"username": "Racer"}));
    assert!(h.store.row("Racer").unwrap().confirmed);
}

#[tokio::test]
async fn dex_unavailable_is_503_and_the_row_stays_pending() {
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::Unavailable);
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "unavailable");
    // The row stays pending and holds the name for the grace, so the honest wait is all of it,
    // not a short retry (QA's F2), and the message promises nothing sooner.
    assert_eq!(r.retry_after.as_deref(), Some("60"));
    assert!(!r.raw.contains("shortly"), "{}", r.raw);
    assert!(!h.store.row("alice").unwrap().confirmed);
    // dex back, within the grace: the row may still be in flight, so 503 with the rest of it.
    h.dex.set(Mode::Normal);
    h.store.advance(Duration::from_secs(45));
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "unavailable");
    assert_eq!(r.retry_after.as_deref(), Some("15"));
    assert!(!r.raw.contains("shortly"), "{}", r.raw);
    // Exactly the first Retry-After later, dex has no such user: reclaimed, and the retry
    // succeeds.
    h.store.advance(Duration::from_secs(15));
    let r = h.ok("Alice", "alice@example.com").await;
    assert_eq!(r.status, 201, "{}", r.raw);
    assert!(h.store.row("alice").unwrap().confirmed);
}

/// Phase 6 gate, R2's MEDIUM: UNAVAILABLE doesn't prove nothing was created. dex commits the
/// login and the reply is lost: the 503 says the outcome is uncertain (never "nothing was
/// created"), the row stays pending, and the same person's retry, inside the grace, is 201.
#[tokio::test]
async fn unavailable_after_dex_committed_is_honest_and_the_retry_is_201() {
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::CommittedUnavailable);
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "unavailable");
    assert_eq!(r.retry_after.as_deref(), Some("60"));
    assert!(
        h.dex.has_email("alice@example.com"),
        "dex created the login"
    );
    assert!(!h.store.row("alice").unwrap().confirmed, "kept pending");
    assert!(!r.raw.contains("nothing was created"), "{}", r.raw);
    assert!(
        r.raw.contains("may or may not have been created"),
        "{}",
        r.raw
    );
    // The same details, a little later and well inside the grace: resolved to 201.
    h.dex.set(Mode::Normal);
    h.store.advance(Duration::from_secs(5));
    let r = h.ok("Alice", "alice@example.com").await;
    assert_eq!(
        (r.status, &r.body),
        (201, &json!({"username": "Alice"})),
        "{}",
        r.raw
    );
    assert!(h.store.row("alice").unwrap().confirmed);
}

#[tokio::test]
async fn no_answer_is_500_and_the_same_persons_retry_resumes_to_201() {
    let h = harness(Setup::default()).await;
    // dex created the user but the answer was lost.
    h.dex.set(Mode::NoAnswer);
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 500, "internal");
    assert!(!h.store.row("alice").unwrap().confirmed, "kept pending");
    h.dex.set(Mode::Normal);
    // The same person, the same details: resumed, at any age.
    let r = h.ok("ALICE", " Alice@Example.COM").await;
    assert_eq!(
        (r.status, &r.body),
        (201, &json!({"username": "Alice"})),
        "{}",
        r.raw
    );
    assert!(h.store.row("alice").unwrap().confirmed);
    assert_eq!(h.dex.users.lock().unwrap().len(), 1, "no second login");
}

#[tokio::test]
async fn a_pending_row_with_a_real_login_is_someone_elses_for_another_email_or_password() {
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::NoAnswer);
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 500);
    h.dex.set(Mode::Normal);
    // Another person wants the name, long after: dex has the login, so it's taken, and confirmed.
    h.store.advance(Duration::from_secs(3_600));
    assert_error(
        &h.ok("alice", "mallory@example.com").await,
        409,
        "username_taken",
    );
    assert!(h.store.row("alice").unwrap().confirmed);
    // The right email with a wrong password is not the owner either.
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::NoAnswer);
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 500);
    h.dex.set(Mode::Normal);
    let r = h
        .post(INVITE, "Alice", "alice@example.com", "wrong password")
        .await;
    assert_error(&r, 409, "username_taken");
    assert_eq!(h.dex.verifies.load(Ordering::SeqCst), 1);
}

/// R1's probe (the lead's 14:39Z note): dex answers after the client's bound. The row is kept,
/// the answer is "may or may not", and the retry resolves to 201 once dex has committed.
#[tokio::test]
async fn a_dex_that_commits_after_the_bound_keeps_the_row_and_the_retry_is_201() {
    let h = harness(Setup {
        create_bound: Duration::from_millis(200),
        ..Setup::default()
    })
    .await;
    h.dex.set(Mode::Late(Duration::from_millis(400)));
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 500, "internal");
    assert!(!h.store.row("alice").unwrap().confirmed, "kept pending");
    // Before dex commits, within the grace: 503, never reclaimed.
    h.dex.set(Mode::Normal);
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "unavailable");
    assert!(h.store.row("alice").is_some());
    // dex commits late; then the retry is the same person's: 201.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let r = h.ok("Alice", "alice@example.com").await;
    assert_eq!(r.status, 201, "{}", r.raw);
    assert_eq!(h.dex.users.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_abandoned_row_is_reclaimed_only_after_the_grace() {
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::Other);
    assert_error(&h.ok("Alice", "alice@example.com").await, 500, "internal");
    h.dex.set(Mode::Normal);
    // Someone else, 59.9 s later: may be in flight.
    h.store.advance(Duration::from_millis(59_900));
    let r = h.ok("alice", "bob@example.com").await;
    assert_error(&r, 503, "unavailable");
    assert_eq!(r.retry_after.as_deref(), Some("1"));
    // At 60 s: reclaimed, and the new person gets the name.
    h.store.advance(Duration::from_millis(100));
    let r = h.ok("alice", "bob@example.com").await;
    assert_eq!((r.status, &r.body), (201, &json!({"username": "alice"})));
    let row = h.store.row("alice").unwrap();
    assert!(row.confirmed);
    let id = Uuid::parse_str(&row.login.dex_user_id).unwrap();
    assert_eq!(h.dex.users.lock().unwrap()[&id].0, "bob@example.com");
}

#[tokio::test]
async fn dex_down_while_resolving_is_503() {
    let h = harness(Setup::default()).await;
    h.dex.set(Mode::NoAnswer);
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 500);
    h.dex.set(Mode::Normal);
    *h.dex.lookups_down.lock().unwrap() = true;
    let r = h.ok("Alice", "alice@example.com").await;
    assert_error(&r, 503, "unavailable");
    assert!(!h.store.row("alice").unwrap().confirmed);
}

// --- No secrets ---

struct Writer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The first hyphenated UUID (8-4-4-4-12 hex digits) in `s`, if any.
fn first_uuid(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    (0..b.len().saturating_sub(35)).find_map(|i| {
        let w = &b[i..i + 36];
        let shaped = w.iter().enumerate().all(|(j, c)| match j {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        });
        shaped.then(|| &s[i..i + 36])
    })
}

/// Neither the password nor the invite (nor the email or username) reaches a log, a span field or
/// a response, at TRACE, across every answer and R1's C4 bodies. No dex user ID or subject reaches
/// a log either (D-047, R1-1): the created, resumed and reclaimed lines are all driven, and the log
/// holds no hyphenated UUID at all. The positive control proves the capture sees what is logged.
///
/// Needs a process per test (nextest, as CI and `just` run it): under plain `cargo test`, other
/// tests' threads share tracing's callsite cache, the request spans go uncaptured, and this test
/// fails on its "spans were captured" check. It never passes blind.
#[test]
fn no_secret_reaches_a_log_a_span_or_a_response() {
    let capture = Arc::new(Mutex::new(Vec::new()));
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_writer(move || Writer(writer.clone()))
        .finish();
    let pw = "PWmarker-Zq81x";
    let wrong_invite = "INVmarker-wrong-Kp22";
    let email = "emailmarker@example.com";
    let user = "Usermarker";
    let bodies = tracing::subscriber::with_default(subscriber, || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut bodies = String::new();
            let h = harness(Setup {
                per_minute: 1,
                burst: 7,
                create_bound: Duration::from_millis(100),
                ..Setup::default()
            })
            .await;
            let mut push = |r: Reply| {
                bodies.push_str(&r.raw);
                bodies.push('\n');
            };
            push(h.post(wrong_invite, user, email, pw).await);
            push(h.post(INVITE, "x", email, pw).await);
            push(h.post(INVITE, user, "bad", pw).await);
            push(h.post(INVITE, user, email, "short").await);
            push(h.post(INVITE, user, email, pw).await); // 201
            push(h.post(INVITE, user, email, pw).await); // username_taken
            push(h.post(INVITE, "Other1", email, pw).await); // email_taken
            // dex creates the login but doesn't answer: 500, row pending; the same person's retry
            // resumes it ("resumed").
            h.dex.set(Mode::NoAnswer);
            push(h.post(INVITE, "Resumer", "r@example.com", pw).await);
            h.dex.set(Mode::Normal);
            push(h.post(INVITE, "Resumer", "r@example.com", pw).await); // 201
            h.dex.set(Mode::Unavailable);
            push(h.post(INVITE, "Other2", "o2@example.com", pw).await);
            // After the grace, dex has no such user: reclaimed, then created.
            h.dex.set(Mode::Normal);
            h.store.advance(Duration::from_secs(60));
            push(h.post(INVITE, "Other2", "o2@example.com", pw).await); // 201
            push(h.post(INVITE, "Other3", "o3@example.com", pw).await); // 429
            // R1's C4: wrong-typed and misplaced secrets.
            for body in [
                json!({"invite": INVITE, "username": user, "email": email, "password": [pw]}),
                json!({"invite": INVITE, "username": user, "email": email, "password": {"x": pw}}),
                json!({"invite": [wrong_invite], "username": user, "email": email, "password": pw}),
                json!({"invite": INVITE, "username": user, "email": email, "password": pw, pw: wrong_invite}),
                json!({"invite": INVITE, "username": user, "email": email, "password": 1, "extra": pw}),
            ] {
                push(h.raw(Some("application/json"), body.to_string()).await);
            }
            push(h.raw(Some("application/json"), format!("{{\"password\":\"{pw}\",")).await);
            push(h.raw(Some("text/plain"), format!("{pw} {wrong_invite}")).await);
            // The invite in a query string is ignored, and not logged either.
            let r = h
                .http
                .post(format!("{}/register?invite={wrong_invite}&password={pw}", h.base))
                .header("content-type", "application/json")
                .body("{}")
                .send()
                .await
                .unwrap();
            push(Reply {
                status: r.status().as_u16(),
                retry_after: None,
                body: Value::Null,
                raw: r.text().await.unwrap(),
            });
            // The positive control: the capture sees what is logged.
            tracing::info!(control = "CONTROLmarker", "control");
            let ids: Vec<Uuid> = h.dex.users.lock().unwrap().keys().copied().collect();
            (bodies, ids)
        })
    });
    let (bodies, ids) = bodies;
    assert_eq!(
        ids.len(),
        3,
        "the logins of Usermarker, Resumer and Other2: {ids:?}"
    );
    let logged = String::from_utf8(capture.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("CONTROLmarker"), "the capture works");
    assert!(
        logged.contains("api.request"),
        "the request spans were captured:\n{logged}"
    );
    assert!(logged.contains("registration created a login"), "{logged}");
    assert!(
        logged.contains("registration resumed a half-done login"),
        "{logged}"
    );
    assert!(
        logged.contains("reclaimed an abandoned username"),
        "{logged}"
    );
    // No dex user ID or subject (D-047, R1-1): none of the created logins', and no UUID at all.
    for id in &ids {
        let subject = subject_for(&id.to_string(), LOCAL_CONNECTOR);
        for needle in [id.to_string(), id.simple().to_string(), subject] {
            assert!(!logged.contains(&needle), "{needle:?} logged:\n{logged}");
        }
    }
    assert_eq!(first_uuid(&logged), None, "a UUID logged:\n{logged}");
    for needle in [
        pw,
        "PWmarker",
        wrong_invite,
        "INVmarker",
        INVITE,
        email,
        "emailmarker",
        user,
    ] {
        assert!(!logged.contains(needle), "{needle:?} logged:\n{logged}");
    }
    for needle in [pw, "PWmarker", wrong_invite, "INVmarker", INVITE, email] {
        assert!(
            !bodies.contains(needle),
            "{needle:?} in a response:\n{bodies}"
        );
    }
}

/// P7.4 (D-079): registration's lines at INFO and above. 20 wrong invites are one WARN with the
/// code and the first count (the window's held count is said by `Tally`'s timer, tested there); a
/// user's own mistakes say nothing above debug; a created login is one INFO; dex's failures are
/// one ERROR each with their outcome, and dex's own line stays at debug; over the cap is one WARN.
///
/// Needs a process per test (nextest), like the test above.
#[test]
fn registration_says_each_event_once_at_its_level() {
    let capture = Arc::new(Mutex::new(Vec::new()));
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || Writer(writer.clone()))
        .finish();
    let pw = "PWmarker-Zq81x";
    tracing::subscriber::with_default(subscriber, || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let h = harness(Setup {
                per_minute: 1,
                burst: 5,
                create_bound: Duration::from_millis(100),
                ..Setup::default()
            })
            .await;
            for _ in 0..20 {
                assert_eq!(
                    h.post("INVmarker-wrong-Kp22", "Flood1", "f@example.com", pw)
                        .await
                        .status,
                    403
                );
            }
            assert_eq!(
                h.post(INVITE, "Alice1", "a@example.com", pw).await.status,
                201
            );
            assert_eq!(
                h.post(INVITE, "alice1", "b@example.com", pw).await.status,
                409
            );
            h.dex.set(Mode::NoAnswer);
            assert_eq!(
                h.post(INVITE, "Bob1", "bob@example.com", pw).await.status,
                500
            );
            h.dex.set(Mode::Other);
            assert_eq!(
                h.post(INVITE, "Carol1", "c@example.com", pw).await.status,
                500
            );
            h.dex.set(Mode::Normal);
            // The burst of 5 is spent (4 above; a 403 spends nothing): two over the cap.
            assert_eq!(
                h.post(INVITE, "Dave1", "d@example.com", pw).await.status,
                201
            );
            assert_eq!(
                h.post(INVITE, "Erin1", "e@example.com", pw).await.status,
                429
            );
            assert_eq!(
                h.post(INVITE, "Finn1", "g@example.com", pw).await.status,
                429
            );
        });
    });
    let logged = String::from_utf8(capture.lock().unwrap().clone()).unwrap();
    let lines = |text: &str| logged.lines().filter(|l| l.contains(text)).count();
    assert_eq!(
        lines("registrations were refused code=\"invalid_invite\" count=1"),
        1,
        "{logged}"
    );
    assert_eq!(lines("registrations were refused"), 1, "{logged}");
    assert_eq!(
        lines("registration created a login outcome=\"created\""),
        2,
        "{logged}"
    );
    assert_eq!(
        lines("registration failed outcome=\"dex_timeout\" error=\"dex did not answer in time\""),
        1,
        "{logged}"
    );
    assert_eq!(
        lines("registration failed outcome=\"dex_unknown\" error=\"Unknown error\""),
        1,
        "{logged}"
    );
    assert_eq!(lines(" ERROR "), 2, "{logged}");
    assert_eq!(
        lines("registration over the global cap count=1"),
        1,
        "{logged}"
    );
    assert_eq!(
        lines(" WARN "),
        2,
        "the flood and the cap, nothing else: {logged}"
    );
    assert_eq!(lines("dex did not create a login"), 0, "{logged}");
    assert!(!logged.contains("INVmarker"), "{logged}");
}

// --- P7.6a (D-081; R1's bar 5): one code per refused registration ---

/// One staged request.
type Stage = Box<dyn Fn(&Harness) -> BoxFuture<'_, Reply>>;

/// Each refused registration is exactly one `voidforge.register.refusals` increment, under the
/// closed code its exit maps to; a created login is none. The exits the fakes can't stage
/// (`dex_refused_valid`, `pending_row_gone`, `bad_dex_id`, `usernames_database`) are mapped in
/// `register`'s own unit test.
#[tokio::test]
async fn every_refused_registration_is_one_count_under_its_code() {
    let captured = voidforge_telemetry::testing::capture();
    let count = |code: &str| -> f64 {
        captured
            .points("voidforge.register.refusals")
            .iter()
            .filter(|(_, a)| a.iter().any(|x| x == &format!("code={code}")))
            .map(|(v, _)| v)
            .sum()
    };
    let all = || -> f64 {
        captured
            .points("voidforge.register.refusals")
            .iter()
            .map(|(v, _)| v)
            .sum()
    };
    let expect = |code: &str, before: (f64, f64)| {
        assert!(
            (count(code) - before.0 - 1.0).abs() < f64::EPSILON,
            "{code}: {:?}",
            captured.points("voidforge.register.refusals")
        );
        assert!(
            (all() - before.1 - 1.0).abs() < f64::EPSILON,
            "{code}: exactly one"
        );
    };

    let closed = harness(Setup {
        invite: None,
        ..Setup::default()
    })
    .await;
    let before = (count("registration_closed"), all());
    assert_error(
        &closed.ok("Alice", "alice@example.com").await,
        503,
        "registration_closed",
    );
    expect("registration_closed", before);

    let h = harness(Setup {
        create_bound: Duration::from_millis(200),
        per_minute: 1,
        burst: 9,
        ..Setup::default()
    })
    .await;
    let pw = "correct horse";
    let cases: Vec<(&str, u16, Stage)> = vec![
        (
            "invalid_invite",
            403,
            Box::new(move |h| Box::pin(h.post("wrong", "Alice", "a@example.com", pw))),
        ),
        (
            "invalid_username",
            400,
            Box::new(move |h| Box::pin(h.post(INVITE, "1x", "a@example.com", pw))),
        ),
        (
            "invalid_email",
            400,
            Box::new(move |h| Box::pin(h.post(INVITE, "Alice", "not-an-email", pw))),
        ),
        (
            "invalid_password",
            400,
            Box::new(|h| Box::pin(h.post(INVITE, "Alice", "a@example.com", "short"))),
        ),
        (
            "malformed_body",
            400,
            Box::new(|h| Box::pin(h.raw(None, "{}"))),
        ),
    ];
    for (code, status, send) in &cases {
        let before = (count(code), all());
        let r = send(&h).await;
        assert_eq!(r.status, *status, "{code}: {}", r.raw);
        expect(code, before);
    }

    let before = all();
    assert_eq!(h.ok("Alice", "alice@example.com").await.status, 201);
    assert!(
        (all() - before).abs() < f64::EPSILON,
        "a 201 counts nothing"
    );

    let staged: [(&str, u16, Mode, &str, &str); 5] = [
        (
            "username_taken",
            409,
            Mode::Normal,
            "alice",
            "x@example.com",
        ),
        (
            "email_taken",
            409,
            Mode::Normal,
            "Other",
            "alice@example.com",
        ),
        (
            "dex_unavailable",
            503,
            Mode::Unavailable,
            "Bob",
            "bob@example.com",
        ),
        (
            "dex_timeout",
            500,
            Mode::NoAnswer,
            "Carol",
            "carol@example.com",
        ),
        ("dex_unknown", 500, Mode::Other, "Dave", "dave@example.com"),
    ];
    for (code, status, mode, username, email) in staged {
        h.dex.set(mode);
        let before = (count(code), all());
        let r = h.ok(username, email).await;
        assert_eq!(r.status, status, "{code}: {}", r.raw);
        expect(code, before);
    }
    // Dave's row is pending, dex has no login for it, and it's within the grace: in flight.
    h.dex.set(Mode::Normal);
    let before = (count("in_flight"), all());
    assert_error(&h.ok("dave", "erin@example.com").await, 503, "unavailable");
    expect("in_flight", before);
    // Carol's row is pending and dex has her login: resolving it needs dex's lookup.
    *h.dex.lookups_down.lock().unwrap() = true;
    let before = (count("dex_unavailable"), all());
    assert_error(
        &h.ok("Carol", "carol@example.com").await,
        503,
        "unavailable",
    );
    expect("dex_unavailable", before);
    *h.dex.lookups_down.lock().unwrap() = false;
    // Hashing and dex together past the bound: serve's own timeout, not dex's.
    h.dex.set(Mode::Late(Duration::from_millis(400)));
    let before = (count("create_timeout"), all());
    assert_error(&h.ok("Finn", "finn@example.com").await, 500, "internal");
    expect("create_timeout", before);
    h.dex.set(Mode::Normal);
    // Created logins until the cap's burst is spent: each 201 counts nothing, and the first 429
    // is one `rate_limited`.
    let mut limited = false;
    for n in 0..20 {
        let before = (count("rate_limited"), all());
        let r = h
            .ok(&format!("Gus{n}"), &format!("gus{n}@example.com"))
            .await;
        if r.status == 429 {
            assert_error(&r, 429, "rate_limited");
            expect("rate_limited", before);
            limited = true;
            break;
        }
        assert_eq!(r.status, 201, "{}", r.raw);
        assert!((all() - before.1).abs() < f64::EPSILON);
    }
    assert!(limited, "the cap answered 429");
}
