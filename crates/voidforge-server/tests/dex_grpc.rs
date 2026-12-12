//! The dex client against the real dex (Technical Plan iteration 2, P6.2; decision log D-072).
//! A login created through [`DexClient::create_login`] logs in through dex's password grant, and
//! its token's `sub` is the one the module computed. Both shapes of "taken", the 72-byte rule, the
//! email's case and the no-secret capture. They need the stack with the CI dex config (password
//! grant on, gRPC on 127.0.0.1:5557), so they're `#[ignore]`d and run by `just dex-test` and the
//! e2e job. "dex down" needs no dex and runs everywhere.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use voidforge_server::dex::{CreateLoginError, DEFAULT_DEX_GRPC, DexClient, Password};

const ISSUER: &str = "http://localhost:5556/dex";

fn client() -> DexClient {
    DexClient::new(DEFAULT_DEX_GRPC).unwrap()
}

fn password(text: &str) -> Password {
    Password::new(text.to_owned()).unwrap()
}

/// A fresh, unique email and username for one test.
fn fresh(name: &str) -> (String, String) {
    let id = uuid::Uuid::now_v7().simple().to_string();
    (
        format!("p62-{name}-{id}@voidforge.test"),
        format!("p62-{name}-{}", &id[20..]),
    )
}

/// dex's password grant through the web client (TEST-ONLY credentials from
/// deploy/dex/config.ci.yaml): the ID token's claims, or `None` when dex refuses the login.
async fn login(email: &str, password: &[u8]) -> Option<serde_json::Value> {
    let form = [
        ("grant_type", "password"),
        ("username", email),
        ("client_id", "voidforge-web"),
        ("client_secret", "voidforge-web-local-test-secret"),
        ("scope", "openid email profile"),
    ];
    let mut body = form
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v.as_bytes())))
        .collect::<Vec<_>>()
        .join("&");
    body.push_str("&password=");
    body.push_str(&encode(password));
    let response = reqwest::Client::new()
        .post(format!("{ISSUER}/token"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .expect("dex answers: run `DEX_CONFIG=config.ci.yaml just up`");
    let status = response.status();
    let reply: serde_json::Value = response.json().await.unwrap();
    if !status.is_success() {
        assert_eq!(status, 401, "a refused login is 401: {reply}");
        return None;
    }
    let token = reply["id_token"].as_str().expect("an ID token").to_owned();
    let payload = token.split('.').nth(1).unwrap();
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .unwrap();
    Some(serde_json::from_slice(&claims).unwrap())
}

/// Percent-encode every byte but the unreserved ones.
fn encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

// --- dex down: no dex needed ---

/// Nothing listens: `Unavailable`, within the connect timeout.
#[tokio::test]
async fn dex_down_is_unavailable() {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let client = DexClient::with_timeouts(
        &format!("http://127.0.0.1:{port}"),
        Duration::from_millis(500),
        Duration::from_secs(2),
    )
    .unwrap()
    .with_bcrypt_cost(4);
    let started = Instant::now();
    let error = client
        .create_login("x@voidforge.test", "x", &password("long-enough"))
        .await
        .unwrap_err();
    assert_eq!(error, CreateLoginError::Unavailable);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

/// A dex that accepts the connection and never answers: `NoAnswer` (P6.3 split it from
/// `Unavailable`: a timeout's outcome is unknown, D-073), at the request timeout.
#[tokio::test]
async fn a_silent_dex_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let held = Arc::new(Mutex::new(Vec::new()));
    let keep = held.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            keep.lock().unwrap().push(socket);
        }
    });
    let client = DexClient::with_timeouts(
        &address,
        Duration::from_millis(500),
        Duration::from_millis(500),
    )
    .unwrap()
    .with_bcrypt_cost(4);
    let started = Instant::now();
    let error = client
        .create_login("x@voidforge.test", "x", &password("long-enough"))
        .await
        .unwrap_err();
    assert_eq!(error, CreateLoginError::NoAnswer);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(!held.lock().unwrap().is_empty(), "the client connected");
}

// --- Against the real dex ---

/// The proof contract's core: create, log in through dex, and the token's `sub` is the module's.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn a_created_login_logs_in_and_its_subject_is_the_tokens() {
    let (email, username) = fresh("login");
    let created = client()
        .create_login(&email, &username, &password("correct horse battery"))
        .await
        .unwrap();
    let claims = login(&email, b"correct horse battery")
        .await
        .expect("the new login logs in");
    assert_eq!(claims["sub"], created.subject.as_str());
    assert_eq!(claims["email"], email.as_str());
    assert_eq!(claims["name"], username.as_str());
    assert!(login(&email, b"correct horse batterY").await.is_none());
}

/// QA's I1, the first shape: the same email again is gRPC OK with `already_exists: true`.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn a_duplicate_email_is_taken() {
    let (email, username) = fresh("dup");
    client()
        .create_login(&email, &username, &password("first password"))
        .await
        .unwrap();
    let again = client()
        .create_login(&email, "someone-else", &password("second password"))
        .await;
    assert_eq!(again.unwrap_err(), CreateLoginError::Taken);
    // The first login stands.
    assert!(login(&email, b"first password").await.is_some());
    assert!(login(&email, b"second password").await.is_none());
}

/// QA's I1, the second shape: a static user's email is gRPC `Unknown` from dex, mapped here.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn a_static_users_email_is_taken() {
    let error = client()
        .create_login(
            "alice@voidforge.test",
            "not-alice",
            &password("not alice's"),
        )
        .await
        .unwrap_err();
    assert_eq!(error, CreateLoginError::Taken);
    assert!(
        login("alice@voidforge.test", b"alice-local-test-password")
            .await
            .is_some()
    );
}

/// Never truncated: a 72-byte password logs in with all 72 bytes and not with its first 71.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn all_72_bytes_count() {
    let (email, username) = fresh("72");
    // 23 three-byte characters and 3 ASCII: 72 bytes, 26 characters.
    let text = format!("{}abc", "€".repeat(23));
    assert_eq!(text.len(), 72);
    client()
        .create_login(&email, &username, &password(&text))
        .await
        .unwrap();
    assert!(login(&email, text.as_bytes()).await.is_some());
    assert!(login(&email, &text.as_bytes()[..71]).await.is_none());
    let mut other_last = text.clone().into_bytes();
    other_last[71] = b'd';
    assert!(login(&email, &other_last).await.is_none());
}

/// The email's case (phase6-ux §6): dex stores the email lowercased and matches any case at
/// login, so the module passes the email as given. The token carries the lowercase form, and the
/// lowercase form of a taken email is taken.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn dex_ignores_the_emails_case() {
    let (email, username) = fresh("case");
    let mixed = format!("Case.{email}").replace("voidforge.test", "VoidForge.Test");
    client()
        .create_login(&mixed, &username, &password("case password"))
        .await
        .unwrap();
    for form in [mixed.clone(), mixed.to_lowercase(), mixed.to_uppercase()] {
        let claims = login(&form, b"case password")
            .await
            .unwrap_or_else(|| panic!("{form} logs in"));
        assert_eq!(claims["email"], mixed.to_lowercase().as_str(), "as {form}");
    }
    let again = client()
        .create_login(&mixed.to_lowercase(), "case-other", &password("other"))
        .await;
    assert_eq!(again.unwrap_err(), CreateLoginError::Taken);
}

/// The bcrypt cost (D-072): dex refuses a hash below 10 (and above 16, measured), and accepts the
/// module's 12. A refusal is `Other`, with the code's fixed description.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn dex_accepts_the_modules_cost_and_refuses_below_10() {
    assert_eq!(voidforge_server::dex::BCRYPT_COST, 12);
    let (email, username) = fresh("cost");
    let error = client()
        .with_bcrypt_cost(9)
        .create_login(&email, &username, &password("cost password"))
        .await
        .unwrap_err();
    // dex refuses with gRPC Unknown, "does not meet minimum cost requirement = 10" (measured); its
    // text isn't kept (review-r2), so only the code's fixed description is.
    assert_eq!(error, CreateLoginError::Other("Unknown error"));
    client()
        .with_bcrypt_cost(10)
        .create_login(&email, &username, &password("cost password"))
        .await
        .unwrap();
    assert!(login(&email, b"cost password").await.is_some());
}

// --- No secret in a log, a span or an error ---

/// Everything `tracing` and `log` emit in this process, at every level (as tests/accounts.rs).
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let line = format!(
            "LOG {} {}: {}\n",
            record.level(),
            record.target(),
            record.args()
        );
        self.0.lock().unwrap().extend_from_slice(line.as_bytes());
    }

    fn flush(&self) {}
}

/// Every path at TRACE, tonic's, h2's and hyper's own logging included: a login created, both
/// shapes of taken, a refusal (`Other`, the lead's note on the proposal) and
/// dex down. Neither the password nor any bcrypt hash, nor the email, appears in the capture, in
/// an error's Display or Debug, or in the `Password`'s Debug. (nextest runs each test in its own
/// process, so the global subscriber sees only this test.)
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn no_secret_reaches_a_log_or_an_error() {
    let capture = Capture::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(capture.clone())
            .with_ansi(false)
            .finish(),
    )
    .unwrap();
    log::set_boxed_logger(Box::new(capture.clone())).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    let secret = "Never-Logged-Secret-7f3a";
    let (email, username) = fresh("secret");
    let mut shown = Vec::new();
    let created = client()
        .create_login(&email, &username, &password(secret))
        .await
        .unwrap();
    shown.push(format!("{created:?} {:?}", password(secret)));
    let down = DexClient::with_timeouts(
        "http://127.0.0.1:1",
        Duration::from_millis(500),
        Duration::from_secs(1),
    )
    .unwrap();
    let errors = [
        client()
            .create_login(&email, &username, &password(secret))
            .await,
        client()
            .create_login("alice@voidforge.test", &username, &password(secret))
            .await,
        client()
            .with_bcrypt_cost(4)
            .create_login(&fresh("secret4").0, &username, &password(secret))
            .await,
        down.create_login(&email, &username, &password(secret))
            .await,
    ];
    let kinds: Vec<_> = errors
        .iter()
        .map(|e| e.as_ref().unwrap_err().clone())
        .collect();
    assert!(matches!(
        kinds.as_slice(),
        [
            CreateLoginError::Taken,
            CreateLoginError::Taken,
            CreateLoginError::Other(_),
            CreateLoginError::Unavailable
        ]
    ));
    for error in &kinds {
        shown.push(format!("{error} {error:?}"));
    }

    let text = String::from_utf8_lossy(&capture.0.lock().unwrap()).into_owned();
    // The capture saw the module's own line and the layers below it. The line carries no user ID
    // or subject (D-047, R1-1 on P6.3): the user ID is the subject's content. Until c484ce3 this
    // control asserted the ID *was* there, and it passed, so the capture sees that line's fields.
    assert!(text.contains("dex created a login"), "{text}");
    for id in [created.user_id.to_string(), created.subject.clone()] {
        assert!(!text.contains(&id), "{id:?} logged:\n{text}");
    }
    for layer in ["h2::", "tonic", "hyper"] {
        assert!(text.contains(layer), "the capture saw {layer}: {text}");
    }
    let shown = shown.join("\n");
    // A bcrypt hash starts "$2b$" (the crate's form; Go also reads $2a$ and $2y$), as text or as
    // the bytes' Debug, [36, 50, 98, 36, ...].
    let forbidden = [
        secret,
        &email,
        "$2a$",
        "$2b$",
        "$2y$",
        "36, 50, 98, 36",
        "36, 50, 97, 36",
    ];
    for needle in forbidden {
        assert!(
            !text.contains(needle),
            "{needle:?} reached the logs:\n{text}"
        );
        assert!(
            !shown.contains(needle),
            "{needle:?} reached an error:\n{shown}"
        );
    }
}

// --- P6.3's calls (D-073) ---

/// `create_login_as` uses the caller's ID, so the subject is known before dex is asked; then
/// `email_of` finds the login by that ID (lowercased, as dex stores it), and `verify` tells the
/// right password from a wrong one, without logging in.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn the_resolution_calls_find_and_verify_a_login_by_its_id() {
    let (email, username) = fresh("p63-resolve");
    let id = uuid::Uuid::now_v7();
    let mixed = email.to_uppercase();
    let created = client()
        .create_login_as(id, &mixed, &username, &password("correct horse battery"))
        .await
        .unwrap();
    assert_eq!(created.user_id, id);
    assert_eq!(
        created.subject,
        voidforge_server::dex::subject_for(&id.to_string(), "local")
    );
    let claims = login(&email, b"correct horse battery").await.unwrap();
    assert_eq!(claims["sub"], created.subject.as_str());
    assert_eq!(client().email_of(id).await.unwrap(), Some(email.clone()));
    assert_eq!(client().email_of(uuid::Uuid::now_v7()).await.unwrap(), None);
    assert!(
        client()
            .verify(&email, &password("correct horse battery"))
            .await
            .unwrap()
    );
    assert!(
        !client()
            .verify(&email, &password("correct horse batterY"))
            .await
            .unwrap()
    );
    assert!(
        !client()
            .verify(
                "nobody-p63@voidforge.test",
                &password("correct horse battery")
            )
            .await
            .unwrap()
    );
}

/// R1's C5: Rust hashes and Go verifies. Exactly 72 bytes of multibyte characters (24 €) and 8
/// multibyte characters (the minimum, counted in characters) both log in.
#[tokio::test]
#[ignore = "needs dex with the password grant: DEX_CONFIG=config.ci.yaml just up"]
async fn multibyte_passwords_at_both_bounds_log_in() {
    for text in ["€".repeat(24), "éééééééé".to_owned()] {
        let (email, username) = fresh("p63-mb");
        client()
            .create_login(&email, &username, &password(&text))
            .await
            .unwrap();
        assert!(login(&email, text.as_bytes()).await.is_some(), "{text}");
    }
}

/// dex down for the resolution calls: `Unavailable`, as for a create.
#[tokio::test]
async fn the_resolution_calls_report_dex_down() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let down = DexClient::with_timeouts(
        &format!("http://127.0.0.1:{port}"),
        Duration::from_millis(500),
        Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(
        down.email_of(uuid::Uuid::now_v7()).await.unwrap_err(),
        CreateLoginError::Unavailable
    );
    assert_eq!(
        down.verify("a@b.co", &password("12345678"))
            .await
            .unwrap_err(),
        CreateLoginError::Unavailable
    );
}
