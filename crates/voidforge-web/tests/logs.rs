//! The tests that read the log (P4.1, D-057; P4.2, D-059): nothing secret is logged, and the
//! session store's refusals don't flood it. They're in a binary of their own, with one global
//! subscriber writing to one sink and the tests taking turns, so they hold under plain
//! `cargo test` too: libtest runs a binary's tests as threads of one process, and a per-thread
//! subscriber there loses events to tracing's process-wide callsite cache (QA's I2).

use crate::common;

use std::sync::{Mutex, MutexGuard, OnceLock};

use axum::http::StatusCode;
use common::{Browser, Options, Reply, SECRET, World, api_stand_in};
use serde_json::json;
use voidforge_api_types::command::{BuildBuilding, CommandRequest, IdempotencyKey};
use voidforge_api_types::wire::{BuildingType, PlanetId};
use voidforge_web::api::Api;
use voidforge_web::config::Secret;

static SINK: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// The same events through the web binary's own filter (`store::QUIET`, P5.1 T4).
static QUIET_SINK: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct QuietWriter;

impl std::io::Write for QuietWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        QUIET_SINK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
static TURN: Mutex<()> = Mutex::new(());

struct Writer;

impl std::io::Write for Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        SINK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Installs the global subscriber once, takes this test's turn, and empties the sink.
fn capture() -> MutexGuard<'static, ()> {
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(|| Writer)
                    .with_ansi(false)
                    .with_filter(tracing_subscriber::filter::LevelFilter::TRACE),
            )
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(|| QuietWriter)
                    .with_ansi(false)
                    .with_filter(voidforge_telemetry::Quieting::new(
                        voidforge_web::store::QUIET,
                    )),
            )
            .init();
    });
    let turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    SINK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    QUIET_SINK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    turn
}

fn captured() -> String {
    String::from_utf8_lossy(
        &SINK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
    .into_owned()
}

async fn logged_in_browser(w: &World) -> Browser {
    let mut b = w.browser();
    assert_eq!(b.login().await.status, 303);
    b
}

const TOKEN: &str = "eyJ.the-id-token-itself.sig";

fn token() -> Secret {
    Secret::new(TOKEN.to_owned())
}

fn client(base: &str) -> Api {
    Api::new(base.to_owned()).unwrap()
}

fn key() -> IdempotencyKey {
    IdempotencyKey::parse(Some("form-key-1")).unwrap()
}

fn build() -> CommandRequest {
    CommandRequest::BuildBuilding(BuildBuilding {
        planet_id: PlanetId(4),
        building_type: BuildingType::try_from("drill".to_owned()).unwrap(),
    })
}

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "the turn orders whole tests; no task inside a test takes it"
)]
async fn no_token_code_or_secret_reaches_a_page_or_the_log() {
    let _logs = capture();

    let w = World::start().await;
    let mut b = w.browser();
    let login = b.get("/login").await;
    let auth_url = login.location.clone().unwrap();
    let callback = {
        let r = b.http.get(&auth_url).send().await.unwrap();
        r.headers()["location"].to_str().unwrap().to_owned()
    };
    let mut pages = vec![login.body, b.get(&callback).await.body];
    pages.push(b.get("/").await.body);
    pages.push(b.get(&callback).await.body); // a refused replay
    pages.push(b.post("/logout").await.body);
    w.behave(|x| x.claims = json!({ "nonce": "wrong" }));
    pages.push(b.login().await.body); // a refused token

    let query = |url: &str, key: &str| {
        url.split(['?', '&'])
            .find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(str::to_owned))
            .unwrap()
    };
    let mut secrets = vec![
        query(&auth_url, "state"),
        query(&auth_url, "nonce"),
        query(&auth_url, "code_challenge"),
        query(&callback, "code"),
        SECRET.to_owned(),
    ];
    secrets.extend(w.dex.issued.lock().unwrap().iter().cloned());
    let log = captured();
    assert!(
        log.contains("a login completed"),
        "the log was captured: {log}"
    );
    for s in &secrets {
        assert!(
            !log.contains(s.as_str()),
            "the log holds a secret: {s:.12}…"
        );
        for p in &pages {
            assert!(!p.contains(s.as_str()), "a page holds a secret: {s:.12}…");
        }
    }
}

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "the turn orders whole tests; no task inside a test takes it"
)]
async fn refusals_at_the_cap_log_one_warn_then_one_info_on_recovery() {
    let _logs = capture();

    let w = World::start_with(
        Options {
            max_sessions: 1,
            ..Options::default()
        },
        |_| {},
    )
    .await;
    let mut alice = logged_in_browser(&w).await;
    for _ in 0..40 {
        assert_eq!(w.browser().get("/login").await.status, 503);
    }
    alice.post("/logout").await;
    assert_eq!(w.browser().get("/login").await.status, 303);
    // INFO and above, as the server logs by default (the capture keeps every level).
    let log: String = captured()
        .lines()
        .filter(|l| !l.contains(" DEBUG ") && !l.contains(" TRACE "))
        .map(|l| format!("{l}\n"))
        .collect();
    let lines = |what: &str| log.lines().filter(|l| l.contains(what)).count();
    assert_eq!(lines("refusing new logins"), 1, "{log}");
    assert!(log.contains("WARN") && log.contains("refused=1 "), "{log}");
    assert_eq!(lines("has room again"), 1, "{log}");
    assert!(log.contains("refused=40"), "{log}");
}

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "the turn orders whole tests; no task inside a test takes it"
)]
async fn no_failure_logs_or_shows_the_token() {
    let _logs = capture();

    let (stand_in, base) = api_stand_in().await;
    let api = client(&base);
    let mut errors = Vec::new();
    for reply in [
        Reply::error(401, "invalid_token"),
        Reply::error(503, "busy").header("retry-after", "1"),
        Reply::error(400, "busy"),
        Reply::raw(StatusCode::OK, "nope"),
        Reply::raw(StatusCode::FOUND, "").header("location", "/elsewhere"),
    ] {
        stand_in.reply("/commands", reply);
        errors.push(api.command(&token(), &key(), &build()).await.unwrap_err());
    }
    let refused = voidforge_telemetry::testing::RefusedPort::new();
    let closed = refused.address();
    errors.push(
        client(&format!("http://{closed}"))
            .me(&token())
            .await
            .unwrap_err(),
    );

    let log = captured();
    assert!(log.contains("the API refused"), "{log}");
    assert!(log.contains("the API can't be reached"), "{log}");
    assert!(!log.contains(TOKEN), "{log}");
    assert!(!log.contains("the-id-token-itself"), "{log}");
    let shown = format!("{errors:?} {api:?} {:?}", token());
    assert!(!shown.contains("the-id-token-itself"), "{shown}");
}

/// QA's N3 (Phase 4 gate), settled by effect (P5.1 T4): a stale cookie at the cap logs no
/// error; a save we make ourselves and handle (the callback's, when its slot was taken) makes
/// tower-sessions log "store is full" at ERROR, which the web's filter drops, keeping our own
/// WARN.
#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "the turn orders whole tests; no task inside a test takes it"
)]
async fn a_refused_save_at_the_cap_is_our_warn_not_tower_sessions_error() {
    let _turn = capture();
    let error = |log: &str| {
        log.lines().any(|l| {
            l.contains("ERROR")
                && l.contains("tower_sessions_core")
                && l.contains("the session store is full")
        })
    };
    let warn = |log: &str| {
        log.lines().any(|l| {
            l.contains("WARN")
                && l.contains("voidforge_web::store")
                && l.contains("refusing new logins")
        })
    };
    let w = World::start_with(
        Options {
            max_sessions: 1,
            ..Options::default()
        },
        |_| {},
    )
    .await;
    assert_eq!(w.browser().get("/login").await.status, 303);
    let mut stale = w.browser();
    stale.cookie = Some("AAAAAAAAAAAAAAAAAAAAAA".to_owned());
    assert_eq!(stale.get("/login").await.status, 503);
    let log = captured();
    assert!(
        !error(&log) && warn(&log),
        "a stale cookie at the cap: {log}"
    );

    let once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let taken = once.clone();
    let store = voidforge_web::store::BoundedStore::new(1).after_delete(move |records| {
        if !taken.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let other = tower_sessions::session::Record {
                id: tower_sessions::session::Id::default(),
                data: std::collections::HashMap::new(),
                expiry_date: tower_sessions::cookie::time::OffsetDateTime::now_utc()
                    + tower_sessions::cookie::time::Duration::minutes(10),
            };
            records.insert(other.id, other);
        }
    });
    SINK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    QUIET_SINK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    let w = World::start_with(
        Options {
            store: Some(store),
            ..Options::default()
        },
        |_| {},
    )
    .await;
    assert_eq!(w.browser().login().await.status, 503);
    let raw = captured();
    let quiet = String::from_utf8_lossy(
        &QUIET_SINK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
    .into_owned();
    assert!(error(&raw), "the event happens: {raw}");
    assert!(
        !error(&quiet) && warn(&quiet),
        "the web's log drops it and keeps ours: {quiet}"
    );
}

/// P6.4's done-when (R1 C1's carry; phase6-ux §2.3, §4.1): a distinctive invite and password,
/// sent through the GET's query string, refusals and a success, reach no log line at any level
/// (reqwest's and hyper's included), no `Location`, no session record, and no page except the
/// invite in its own field's value, never after `invalid_invite`.
#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "the turn orders whole tests; no task inside a test takes it"
)]
async fn no_invite_or_password_reaches_the_log_a_url_or_the_session() {
    use tower_sessions::SessionStore as _;
    const INVITE: &str = "INVITEzq7Wx3secret";
    const PASSWORD: &str = "PASSWORDk9Lm2secret";
    let _logs = capture();

    let store = voidforge_web::store::BoundedStore::new(voidforge_web::store::MAX_SESSIONS);
    let w = World::start_with(
        Options {
            store: Some(store.clone()),
            ..Options::default()
        },
        |_| {},
    )
    .await;
    let mut b = w.browser();
    let form = [
        ("invite", INVITE),
        ("username", "carol"),
        ("email", "carol@example.com"),
        ("password", PASSWORD),
    ];
    let mut pages = Vec::new();
    let mut locations = Vec::new();
    let first = b.get(&format!("/register?invite={INVITE}")).await;
    assert!(
        first.body.contains(&format!(r#"value="{INVITE}""#)),
        "the field holds it: {}",
        first.body
    );
    pages.push((first, true));
    for (reply, field_keeps_invite) in [
        (Reply::error(403, "invalid_invite"), false),
        (Reply::error(409, "username_taken"), true),
        (Reply::error(400, "invalid_password"), true),
        (
            Reply::json(StatusCode::CREATED, &json!({ "username": "carol" })),
            false,
        ),
    ] {
        w.api.reply("/register", reply);
        let req = b.http.post(format!("{}/register", b.web)).form(&form);
        let page = b.send(req).await;
        locations.extend(page.location.clone());
        pages.push((page, field_keeps_invite));
    }
    assert_eq!(locations, ["/"], "the 201's 303, and only it");
    // The session the 201 made holds the one-shot mark, and neither secret.
    let cookie = b
        .cookie
        .clone()
        .expect("the 201 keeps the one-shot mark's session");
    let id: tower_sessions::session::Id = cookie.parse().unwrap();
    let record = store.load(&id).await.unwrap().expect("the 201's session");
    let held = serde_json::to_string(&record.data).unwrap();
    assert!(held.contains("registered"), "the record was read: {held}");
    assert!(!held.contains(INVITE) && !held.contains(PASSWORD), "{held}");
    pages.push((b.get("/").await, false));

    let sent = w.api.requests_to("/register");
    assert_eq!(sent.len(), 4);
    for r in &sent {
        let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(
            (body["invite"].as_str(), body["password"].as_str()),
            (Some(INVITE), Some(PASSWORD))
        );
    }

    let log = captured();
    assert!(
        log.contains("a registration"),
        "the log was captured: {log}"
    );
    assert!(
        log.contains("POST /register") && log.contains("for the logs"),
        "DEBUG and the client's lines were captured: {log}"
    );
    assert!(log.contains("TRACE"), "TRACE was captured: {log}");
    for secret in [INVITE, PASSWORD] {
        assert!(!log.contains(secret), "the log holds {secret}");
        for l in &locations {
            assert!(!l.contains(secret), "a Location holds {secret}");
        }
    }
    for (page, field_keeps_invite) in &pages {
        assert!(!page.body.contains(PASSWORD), "a page holds the password");
        let held = page.body.matches(INVITE).count();
        let want = usize::from(*field_keeps_invite);
        assert_eq!(held, want, "the invite only in its field: {}", page.body);
        if *field_keeps_invite {
            assert!(page.body.contains(&format!(r#"name="invite" type="text" required autocomplete="off" spellcheck="false" value="{INVITE}""#)));
        }
    }
}
