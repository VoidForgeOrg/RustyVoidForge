//! P7.4 (D-079): a database error as a log line shows it ([`Checked`], the evaluation's D4), and the
//! cause of a refused first connect (G6.4).
//!
//! The fake server and the closed port need no Postgres; the rest are `#[ignore]` and run in the
//! database stage, like `database.rs`.

use std::time::Duration;

use sqlx::PgPool;
use voidforge_store::checked::Checked;
use voidforge_store::{ConnectFailure, OpenError, open_universe_within};

/// Short enough to keep the tests quick; sqlx retries the refused connects inside it.
const ACQUIRE: Duration = Duration::from_millis(800);

const PLANTED: &str = "p74-planted-username";

/// A URL with a password, to check no error ever prints it.
fn url_at(port: u16) -> String {
    format!("postgres://voidforge:p74-not-the-password@127.0.0.1:{port}/voidforge_test")
}

fn no_url_in(text: &str) {
    assert!(!text.contains("postgres://"), "{text}");
    assert!(!text.contains("p74-not-the-password"), "{text}");
}

/// A server that answers every startup with Postgres's `too many clients` ErrorResponse, as a
/// full connection table does. A thread per connection: the test runtime has no network driver.
fn full_server() -> u16 {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            std::thread::spawn(move || {
                loop {
                    let mut len = [0_u8; 4];
                    if socket.read_exact(&mut len).is_err() {
                        return;
                    }
                    let mut body = vec![0_u8; (u32::from_be_bytes(len) as usize).saturating_sub(4)];
                    if socket.read_exact(&mut body).is_err() {
                        return;
                    }
                    // SSLRequest (80877103): no TLS here, then the real startup follows.
                    if body == 80_877_103_u32.to_be_bytes() {
                        let _ = socket.write_all(b"N");
                        continue;
                    }
                    let mut fields = Vec::new();
                    for (tag, value) in [
                        (b'S', "FATAL"),
                        (b'V', "FATAL"),
                        (b'C', "53300"),
                        (b'M', "sorry, too many clients already"),
                    ] {
                        fields.push(tag);
                        fields.extend_from_slice(value.as_bytes());
                        fields.push(0);
                    }
                    fields.push(0);
                    let mut message = vec![b'E'];
                    message.extend_from_slice(
                        &(u32::try_from(fields.len()).unwrap() + 4).to_be_bytes(),
                    );
                    message.extend_from_slice(&fields);
                    let _ = socket.write_all(&message);
                    return;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn a_full_server_is_named_not_reported_as_a_pool_timeout() {
    let port = full_server();
    let error = open_universe_within(&url_at(port), ACQUIRE)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            OpenError::Connect(ConnectFailure::Refused { sqlstate: Some(code), .. }) if code == "53300"
        ),
        "{error:?}"
    );
    let text = error.to_string();
    assert_eq!(
        text,
        "the database refused the connection: sorry, too many clients already (SQLSTATE 53300)"
    );
    no_url_in(&text);
}

#[tokio::test]
async fn a_closed_port_says_connection_refused() {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let error = open_universe_within(&url_at(port), ACQUIRE)
        .await
        .unwrap_err();
    let text = error.to_string();
    assert!(
        matches!(
            &error,
            OpenError::Connect(ConnectFailure::Refused { sqlstate: None, .. })
        ),
        "{error:?}"
    );
    assert!(
        text.starts_with("the database refused the connection: Connection refused"),
        "{text}"
    );
    no_url_in(&text);
}

fn url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").expect("the database stage sets DATABASE_URL");
    let db = pool.connect_options().get_database().unwrap().to_owned();
    format!("{}/{db}", base.rsplit_once('/').unwrap().0)
}

/// `url` with its password replaced (or its user and password, when `user` is given).
fn with_login(url: &str, user: Option<&str>, password: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap();
    let (login, host) = rest.split_once('@').unwrap();
    let user = user.unwrap_or_else(|| login.split_once(':').map_or(login, |(u, _)| u));
    format!("{scheme}://{user}:{password}@{host}")
}

#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_role_over_its_connection_limit_is_named(pool: PgPool) {
    let role = format!("p74_limit_{}", std::process::id());
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {role} LOGIN PASSWORD 'p74-limit' CONNECTION LIMIT 0"
    )))
    .execute(&pool)
    .await
    .unwrap();
    let result =
        open_universe_within(&with_login(&url(&pool), Some(&role), "p74-limit"), ACQUIRE).await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP ROLE {role}")))
        .execute(&pool)
        .await
        .unwrap();
    let error = result.unwrap_err();
    assert!(
        matches!(
            &error,
            OpenError::Connect(ConnectFailure::Refused { sqlstate: Some(code), .. }) if code == "53300"
        ),
        "{error:?}"
    );
    assert!(
        error.to_string().ends_with(&format!(
            "too many connections for role \"{role}\" (SQLSTATE 53300)"
        )),
        "{error}"
    );
}

#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_wrong_password_is_named_without_the_url(pool: PgPool) {
    let wrong = with_login(&url(&pool), None, "p74-not-the-password");
    let error = open_universe_within(&wrong, ACQUIRE).await.unwrap_err();
    let text = error.to_string();
    assert!(
        text.starts_with("database: password authentication failed for user "),
        "{text}"
    );
    assert!(text.ends_with(" (SQLSTATE 28P01)"), "{text}");
    no_url_in(&text);
}

#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_server_error_keeps_its_message_and_code_and_drops_the_source_line(pool: PgPool) {
    let error = sqlx::query("SELECT * FROM p74_no_such_table")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains(" at line "),
        "sqlx's own text: {error}"
    );
    assert_eq!(
        Checked(&error).to_string(),
        "relation \"p74_no_such_table\" does not exist (SQLSTATE 42P01)"
    );
}

#[sqlx::test(migrations = false)]
#[ignore = "needs Postgres: just db-test"]
async fn a_unique_violation_never_shows_the_row_s_value(pool: PgPool) {
    sqlx::query("CREATE TABLE p74_names (name text UNIQUE)")
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        let insert = sqlx::query("INSERT INTO p74_names VALUES ($1)")
            .bind(PLANTED)
            .execute(&pool)
            .await;
        if let Err(error) = insert {
            // Postgres puts the value in DETAIL; sqlx's Debug carries it.
            assert!(format!("{error:?}").contains(PLANTED));
            let text = Checked(&error).to_string();
            assert_eq!(
                text,
                "duplicate key value violates unique constraint \"p74_names_name_key\" (SQLSTATE 23505)"
            );
            assert!(!text.contains(PLANTED));
            return;
        }
    }
    panic!("the second insert should violate the unique constraint");
}
