//! Postgres access, migrations and the snapshot codec.
//!
//! P2.1 adds the schema: `log_records`, `snapshots` and `accounts`, created by the sqlx migrations
//! in `migrations/` (decision log D-034). Migrations only ever add. P2.2 adds the snapshot codec
//! ([`snapshot`]) and the canonical encoding it hashes ([`canonical`]; D-024, D-035).
//! P2.3 adds the log ([`log`]): typed records, the `LogStore` interface, an in-memory store and the
//! Postgres store (D-036). P2.5 adds snapshot storage and [`replay`], the one record→core function
//! the host and the replay tool share (D-038). P2.6 and P2.7 add the golden format ([`golden`]) and
//! offline verification ([`verify`]), which the host's tests and the replay tool share (D-040,
//! D-041). P3.4s adds the universe's durable epoch: [`bootstrap`] records it and
//! [`open_universe`] reads it for `serve` (D-050). P7.3 adds the write [`fence`] `serve` closes when
//! it loses the universe's lock (D-078).

pub mod accounts;
pub mod canonical;
pub mod checked;
pub mod fence;
pub mod golden;
pub mod log;
pub mod pool;
pub mod replay;
pub mod snapshot;
pub mod timing;
pub mod usernames;
pub mod verify;

use sqlx::PgPool;
use sqlx::migrate::{MigrateError, Migrator};

/// The schema migrations, embedded at compile time from `migrations/`.
pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// A store failure.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Applying the migrations failed, including a migration that changed after it was applied.
    #[error("migrations failed: {0}")]
    Migrate(#[from] MigrateError),
}

/// Applies every migration not yet applied to the database. Re-running is a no-op.
///
/// # Errors
/// [`StoreError::Migrate`] if a migration fails, or if an applied migration's checksum no longer
/// matches the embedded file.
pub async fn migrate(pool: &PgPool) -> Result<(), StoreError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// The first epoch a universe may have: 1970-01-01T00:00:00Z, in Unix milliseconds (D-050).
pub const EPOCH_MIN_UNIX_MS: i64 = 0;

/// The first epoch past the window: 2100-01-01T00:00:00Z. The window keeps every stamped time
/// formattable: a stamp is max(wall − epoch, last stamp), so epoch + stamp is at most the later of
/// the wall clock and the epoch, both far below year 9999 (D-050, closing the P3.4 QA's I2).
pub const EPOCH_END_UNIX_MS: i64 = 4_102_444_800_000;

/// Whether `epoch_unix_ms` is in the window [`EPOCH_MIN_UNIX_MS`, [`EPOCH_END_UNIX_MS`]).
#[must_use]
pub fn epoch_in_window(epoch_unix_ms: i64) -> bool {
    (EPOCH_MIN_UNIX_MS..EPOCH_END_UNIX_MS).contains(&epoch_unix_ms)
}

/// Why a universe could not be bootstrapped.
#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    /// The database URL is not a Postgres URL.
    #[error("the database URL is not a Postgres URL")]
    Url,
    /// The epoch is outside the window; nothing was written (D-050).
    #[error(
        "the epoch {0} ms is outside 1970-01-01 to 2100-01-01 ({EPOCH_MIN_UNIX_MS} to {EPOCH_END_UNIX_MS} ms, exclusive)"
    )]
    EpochOutOfRange(i64),
    /// The database could not be reached or written.
    #[error("database: {}", crate::checked::Checked(.0))]
    Database(#[from] sqlx::Error),
    /// Applying the migrations failed.
    #[error("migrations failed: {0}")]
    Migrate(#[from] MigrateError),
    /// The snapshot row's rules version exceeds the column.
    #[error("rules version {0} exceeds i32")]
    RulesVersion(u32),
    /// The database already holds a universe (any snapshot or log record): never overwritten.
    #[error("the database already holds a universe")]
    NotEmpty {
        /// The existing seq-0 snapshot's state hash, if there is one.
        seq0_state_hash: Option<Vec<u8>>,
    },
    /// The database has no universe but has accounts: the universe was lost, not never made.
    /// Seeding would give those players a fresh start under old identities, so the accounts must
    /// be cleared by hand first (D-047).
    #[error(
        "the database has no universe but has {count} accounts; clear them by hand before seeding"
    )]
    HasAccounts {
        /// How many accounts exist.
        count: i64,
    },
    /// The database holds tables that aren't a Voidforge universe's: it isn't empty, and it
    /// isn't ours. Nothing was migrated or written (D-055).
    #[error(
        "the database holds {count} tables that aren't a Voidforge universe's (for example {example}); seed only an empty database"
    )]
    Foreign {
        /// How many such tables.
        count: usize,
        /// One of them, schema-qualified.
        example: String,
    },
}

/// The tables Voidforge's migrations create, and sqlx's own bookkeeping.
const OWN_TABLES: [&str; 6] = [
    "_sqlx_migrations",
    "snapshots",
    "log_records",
    "accounts",
    "universe",
    "usernames",
];

/// Refuses a database that isn't empty **before anything is migrated**, so a refused seed writes
/// no schema (D-055, review-r1's R1-G3). It reads the catalogue first, since the database may
/// be unmigrated, or migrated only partly: any table outside [`OWN_TABLES`] is
/// [`BootstrapError::Foreign`], and each of Voidforge's own tables that exists is read for rows.
/// The locked check in [`bootstrap`] still decides a race between two seeds.
async fn refuse_unless_empty(pool: &PgPool) -> Result<(), BootstrapError> {
    let tables = sqlx::query!(
        r#"SELECT schemaname AS "schema!", tablename AS "table!" FROM pg_tables
            WHERE schemaname NOT IN ('pg_catalog', 'information_schema')
            ORDER BY 1, 2"#
    )
    .fetch_all(pool)
    .await?;
    let foreign: Vec<_> = tables
        .iter()
        .filter(|t| !(t.schema == "public" && OWN_TABLES.contains(&t.table.as_str())))
        .collect();
    if let Some(first) = foreign.first() {
        return Err(BootstrapError::Foreign {
            count: foreign.len(),
            example: format!("{}.{}", first.schema, first.table),
        });
    }
    let has = |name: &str| {
        tables
            .iter()
            .any(|t| t.schema == "public" && t.table == name)
    };
    let mut used = false;
    if has("snapshots") {
        used |= sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM snapshots) AS "used!""#)
            .fetch_one(pool)
            .await?;
    }
    if has("log_records") {
        used |= sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM log_records) AS "used!""#)
            .fetch_one(pool)
            .await?;
    }
    if has("universe") {
        used |= sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM universe) AS "used!""#)
            .fetch_one(pool)
            .await?;
    }
    if used {
        let seq0_state_hash = if has("snapshots") {
            sqlx::query_scalar!("SELECT state_hash FROM snapshots WHERE seq = 0")
                .fetch_optional(pool)
                .await?
        } else {
            None
        };
        return Err(BootstrapError::NotEmpty { seq0_state_hash });
    }
    if has("accounts") {
        let count = sqlx::query_scalar!(r#"SELECT count(*) AS "count!" FROM accounts"#)
            .fetch_one(pool)
            .await?;
        if count > 0 {
            return Err(BootstrapError::HasAccounts { count });
        }
    }
    Ok(())
}

/// Bootstraps a universe (Technical Plan P2.9; decision log D-043): connects to `url`, refuses a
/// database that isn't empty **before migrating it** (D-055), applies the migrations, and writes
/// `snapshot` at seq 0 and the universe's epoch, in one transaction that holds the four tables
/// locked and refuses unless the database is empty. A universe is
/// never overwritten, an accounts-only database is not empty (D-047), and a universe never
/// exists without its epoch (D-050).
///
/// # Errors
/// [`BootstrapError::EpochOutOfRange`] before connecting, if the epoch is outside the window;
/// [`BootstrapError::Foreign`] if any table isn't Voidforge's;
/// [`BootstrapError::NotEmpty`] if any snapshot, log record or epoch exists;
/// [`BootstrapError::HasAccounts`] if only accounts exist; otherwise the connection, migration
/// or write failure. The first three come before anything is migrated.
pub async fn bootstrap(
    url: &str,
    snapshot: &snapshot::Snapshot,
    epoch_unix_ms: i64,
) -> Result<(), BootstrapError> {
    if !epoch_in_window(epoch_unix_ms) {
        return Err(BootstrapError::EpochOutOfRange(epoch_unix_ms));
    }
    let row = log::SnapshotRow::new(0, snapshot);
    let options: sqlx::postgres::PgConnectOptions = url.parse().map_err(|_| BootstrapError::Url)?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    refuse_unless_empty(&pool).await?;
    migrate(&pool).await.map_err(|StoreError::Migrate(e)| e)?;
    let rules_version = i32::try_from(row.rules_version)
        .map_err(|_| BootstrapError::RulesVersion(row.rules_version))?;
    let mut tx = pool.begin().await?;
    // Two seeds at once cannot both find the database empty, and no account can appear between
    // the check and the commit.
    sqlx::query!("LOCK TABLE snapshots, log_records, accounts, universe IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    // An epoch can't exist without a snapshot, but one written by hand still counts as used:
    // seeding refuses rather than half-seeds.
    let used = sqlx::query_scalar!(
        r#"SELECT (EXISTS (SELECT 1 FROM snapshots) OR EXISTS (SELECT 1 FROM log_records)
                   OR EXISTS (SELECT 1 FROM universe)) AS "used!""#
    )
    .fetch_one(&mut *tx)
    .await?;
    if used {
        let seq0_state_hash = sqlx::query_scalar!("SELECT state_hash FROM snapshots WHERE seq = 0")
            .fetch_optional(&mut *tx)
            .await?;
        return Err(BootstrapError::NotEmpty { seq0_state_hash });
    }
    let count = sqlx::query_scalar!(r#"SELECT count(*) AS "count!" FROM accounts"#)
        .fetch_one(&mut *tx)
        .await?;
    if count > 0 {
        return Err(BootstrapError::HasAccounts { count });
    }
    sqlx::query!(
        r#"INSERT INTO snapshots (seq, game_time, rules_version, engine_build, state_hash, payload)
               VALUES ($1, $2, $3, $4, $5, $6)"#,
        row.seq,
        row.game_time,
        rules_version,
        row.engine_build,
        row.state_hash,
        row.payload,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO universe (epoch_unix_ms) VALUES ($1)",
        epoch_unix_ms
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Why `serve` can't open a universe (D-050).
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// The database URL is not a Postgres URL.
    #[error("the database URL is not a Postgres URL")]
    Url,
    /// The database could not be reached or read.
    #[error("database: {}", crate::checked::Checked(.0))]
    Database(#[from] sqlx::Error),
    /// Applying the migrations failed.
    #[error("migrations failed: {0}")]
    Migrate(#[from] MigrateError),
    /// The database holds no universe (no `snapshots` table, or an empty one). Nothing was
    /// migrated or written: `serve` never creates a schema; `seed` does.
    #[error("the database holds no universe; seed it first")]
    NoUniverse,
    /// The universe was seeded before its epoch was recorded, so its game time can't be placed.
    /// An epoch is never invented (D-044, D-048).
    #[error(
        "this universe was seeded before its epoch was recorded (D-048), so its game time can't \
         be placed, and an epoch is never invented; re-seed it (for voidforge_dev: just seed-reset)"
    )]
    NoEpoch,
    /// The recorded epoch is outside the window (only possible past the table's CHECK).
    #[error(
        "the recorded epoch {0} ms is outside 1970-01-01 to 2100-01-01 ({EPOCH_MIN_UNIX_MS} to {EPOCH_END_UNIX_MS} ms, exclusive)"
    )]
    EpochOutOfRange(i64),
    /// The first connect timed out (sqlx retries a refused connect, `too many clients` and a
    /// starting server inside its acquire timeout, then reports only the timeout), so one direct
    /// connect said why (P7.4's G6.4, D-079).
    #[error("{0}")]
    Connect(ConnectFailure),
}

/// What the one direct connect after a pool timeout found.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectFailure {
    /// The direct connect failed too: its cause, checked ([`checked::Checked`]).
    #[error("the database refused the connection: {cause}")]
    Refused {
        /// The checked cause.
        cause: String,
        /// Its SQLSTATE, when the server returned one (`53300` for too many clients).
        sqlstate: Option<String>,
    },
    /// The direct connect succeeded: a slot freed in the meantime. The connection was closed.
    #[error("the pool timed out; a direct connect then succeeded")]
    ThenConnected,
    /// The direct connect didn't answer within [`DIRECT_CONNECT_BOUND`] either.
    #[error("the pool timed out, and a direct connect didn't answer within 5 s")]
    NoAnswer,
}

/// The bound on the direct connect after a pool timeout at open, so a silent server can't hold
/// the start (R1's bar, D-079).
pub const DIRECT_CONNECT_BOUND: std::time::Duration = std::time::Duration::from_secs(5);

/// After the pool timed out at open: one direct connect, bounded, to learn why.
async fn why_not(options: &sqlx::postgres::PgConnectOptions) -> ConnectFailure {
    use sqlx::Connection as _;
    match tokio::time::timeout(
        DIRECT_CONNECT_BOUND,
        sqlx::PgConnection::connect_with(options),
    )
    .await
    {
        Ok(Ok(connection)) => {
            let _ = connection.close().await;
            ConnectFailure::ThenConnected
        }
        Ok(Err(e)) => ConnectFailure::Refused {
            cause: checked::Checked(&e).to_string(),
            sqlstate: checked::sqlstate(&e),
        },
        Err(_) => ConnectFailure::NoAnswer,
    }
}

/// The query keys in a database URL that sqlx 0.9 does not recognise: it ignores them with a
/// warning that quotes the value, which may be a secret, so the logs no longer carry it (P7.6c,
/// D-083); `serve` says it in its own line, with the key only. A key is cut to 40 characters, and
/// anything but letters, digits, `_`, `-`, `.`, `[` and `]` is shown as `?`.
#[must_use]
pub fn unrecognized_url_keys(url: &str) -> Vec<String> {
    const KNOWN: [&str; 17] = [
        "sslmode",
        "ssl-mode",
        "sslrootcert",
        "ssl-root-cert",
        "ssl-ca",
        "sslcert",
        "ssl-cert",
        "sslkey",
        "ssl-key",
        "statement-cache-capacity",
        "host",
        "hostaddr",
        "port",
        "dbname",
        "user",
        "password",
        "application_name",
    ];
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split_once('#').map_or(query, |(q, _)| q);
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| percent_decoded(pair.split_once('=').map_or(pair, |(k, _)| k)))
        .filter(|key| {
            !KNOWN.contains(&key.as_str())
                && key != "options"
                && !(key.starts_with("options[") && key.ends_with(']'))
        })
        .map(|key| {
            key.chars()
                .take(40)
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "_-.[]".contains(c) {
                        c
                    } else {
                        '?'
                    }
                })
                .collect()
        })
        .collect()
}

/// A URL query key, `%XX` and `+` decoded as `application/x-www-form-urlencoded` does (sqlx reads
/// the keys so); a malformed escape is kept as written.
fn percent_decoded(key: &str) -> String {
    let bytes = key.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[i], escaped) {
            (_, Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b'+', None) => {
                out.push(b' ');
                i += 1;
            }
            (b, None) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Opens the universe at `url` for `serve` (D-050): refuses a database without a universe
/// **before** migrating it, so a mistyped URL leaves an empty database untouched; then applies
/// any pending migrations (they only add, D-034) and reads the recorded epoch. Returns the epoch.
///
/// # Errors
/// [`OpenError::NoUniverse`], [`OpenError::NoEpoch`] or [`OpenError::EpochOutOfRange`], or the
/// connection, read or migration failure.
pub async fn open_universe(url: &str) -> Result<i64, OpenError> {
    open_universe_within(url, OPEN_ACQUIRE_BOUND).await
}

/// How long [`open_universe`]'s first connect retries: sqlx's default acquire timeout.
pub const OPEN_ACQUIRE_BOUND: std::time::Duration = std::time::Duration::from_secs(30);

/// [`open_universe`] with its first connect bounded by `acquire`, for tests.
///
/// # Errors
/// As [`open_universe`].
#[doc(hidden)]
pub async fn open_universe_within(
    url: &str,
    acquire: std::time::Duration,
) -> Result<i64, OpenError> {
    let options: sqlx::postgres::PgConnectOptions = url.parse().map_err(|_| OpenError::Url)?;
    // sqlx's slow-statement and slow-acquire lines at debug (P7.4's D5 and D6, D-079).
    let options = timing::quiet_slow_logs(options);
    let pool = match timing::pool_options()
        .max_connections(1)
        .acquire_timeout(acquire)
        .connect_with(options.clone())
        .await
    {
        Ok(pool) => pool,
        Err(sqlx::Error::PoolTimedOut) => return Err(OpenError::Connect(why_not(&options).await)),
        Err(e) => return Err(e.into()),
    };
    let has_snapshots =
        sqlx::query_scalar!(r#"SELECT to_regclass('snapshots') IS NOT NULL AS "exists!""#)
            .fetch_one(&pool)
            .await?;
    if !has_snapshots {
        return Err(OpenError::NoUniverse);
    }
    let seeded = sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM snapshots) AS "seeded!""#)
        .fetch_one(&pool)
        .await?;
    if !seeded {
        return Err(OpenError::NoUniverse);
    }
    migrate(&pool).await.map_err(|StoreError::Migrate(e)| e)?;
    let epoch = universe_epoch(&pool).await?.ok_or(OpenError::NoEpoch)?;
    if !epoch_in_window(epoch) {
        return Err(OpenError::EpochOutOfRange(epoch));
    }
    pool.close().await;
    Ok(epoch)
}

/// The recorded epoch, if any. The database has the migrations applied.
///
/// # Errors
/// The read failure.
pub async fn universe_epoch(pool: &PgPool) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar!("SELECT epoch_unix_ms FROM universe")
        .fetch_optional(pool)
        .await
}

/// The advisory lock key a serving process holds: the bytes of "VoidForg". An advisory lock is
/// scoped to its database, and a database holds one universe, so one key per database is one lock
/// per universe (D-050, the P3.4s QA's I4).
pub const SERVE_LOCK_KEY: i64 = 6_228_312_689_076_040_295;

/// Why `serve` can't hold its universe.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// The database URL is not a Postgres URL.
    #[error("the database URL is not a Postgres URL")]
    Url,
    /// The database could not be reached or read.
    #[error("database: {}", crate::checked::Checked(.0))]
    Database(#[from] sqlx::Error),
    /// Another process holds this universe: two hosts on one log would race for its sequence.
    #[error("another serve already holds this universe; only one may run against it")]
    Held,
}

/// A held universe: a session advisory lock on a connection of its own. Postgres releases it when
/// the connection closes, whether this value is dropped or the process dies.
#[derive(Debug)]
pub struct UniverseLock {
    connection: sqlx::PgConnection,
}

impl UniverseLock {
    /// One watch of the lock's connection (P5.2, D-065; the P3.4s QA's I6): a `pg_sleep` of
    /// `secs` on it, so a terminated backend or a closed socket fails at once rather than at the
    /// next poll. The caller bounds it, since a silent network never answers. The backend checks
    /// for a closed client during the sleep ([`lock_universe`] sets the interval), so a dead
    /// process's lock goes at once.
    ///
    /// # Errors
    /// The connection failed: the lock is gone.
    pub async fn watch(&mut self, secs: f64) -> Result<(), sqlx::Error> {
        // No parameters worth a type check and no rows read: the query macro's offline metadata
        // would add nothing.
        sqlx::query("SELECT pg_sleep($1)")
            .bind(secs)
            .execute(&mut self.connection)
            .await
            .map(|_| ())
    }
}

/// Takes the universe at `url` for one serving process, without waiting: a second `serve` on the
/// same universe refuses rather than queue behind the first (D-050).
///
/// # Errors
/// [`LockError::Held`] if another session holds it; otherwise the connection failure.
pub async fn lock_universe(url: &str) -> Result<UniverseLock, LockError> {
    use sqlx::{ConnectOptions as _, Connection as _};
    let options: sqlx::postgres::PgConnectOptions = url.parse().map_err(|_| LockError::Url)?;
    // The watch keeps a `pg_sleep` in flight, which sqlx would log as a slow statement each time.
    // While that sleep runs, Postgres would notice a closed client only when it ends, so the lock
    // would outlive a dead serve by up to the sleep and refuse its restart: the backend checks the
    // socket every 10 ms instead (Linux servers; the compose and CI Postgres are).
    let options = options
        .disable_statement_logging()
        .options([("client_connection_check_interval", "10ms")]);
    let mut connection = sqlx::PgConnection::connect_with(&options).await?;
    let taken = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_lock($1) AS "taken!""#,
        SERVE_LOCK_KEY
    )
    .fetch_one(&mut connection)
    .await?;
    if !taken {
        return Err(LockError::Held);
    }
    Ok(UniverseLock { connection })
}

#[cfg(test)]
mod url_key_tests {
    use super::unrecognized_url_keys;

    #[test]
    fn only_unknown_keys_are_named_and_never_a_value() {
        assert!(unrecognized_url_keys("postgres://u:p@h/db").is_empty());
        assert!(
            unrecognized_url_keys(
                "postgres://h/db?sslmode=disable&application_name=x&options[search_path]=a&ssl%2Dmode=y"
            )
            .is_empty()
        );
        assert_eq!(
            unrecognized_url_keys("postgres://h/db?sslmod=disable&passwrd=planted-secret#frag"),
            ["sslmod", "passwrd"]
        );
        assert_eq!(
            unrecognized_url_keys("postgres://h/db?a%20b=1&&x"),
            ["a?b", "x"]
        );
        let long = format!("postgres://h/db?{}=v", "k".repeat(80));
        assert_eq!(unrecognized_url_keys(&long), ["k".repeat(40)]);
    }
}
