//! Usernames (iteration 2, P6.3; decision log D-073): each registered username with the dex login
//! it was created for, keyed like accounts by (issuer, subject), unique on `lower(username)`.
//!
//! A registration writes its row **before** asking dex to create the login, with the dex user ID
//! (and so the subject) chosen up front; the row is *pending* until dex confirms. The server
//! deletes a pending row only when dex certainly didn't create the login, and resolves a pending
//! row it collides with by asking dex. This module only stores; the rules are the server's.
//!
//! The subject and username are personal data: no error here carries them ([`DbFailure`]).

use std::future::Future;

pub use crate::accounts::DbFailure;
use sqlx::PgPool;

use crate::pool::{Pool, PoolName, statement, traced};

/// One login's identity and the dex user behind it.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    /// The token issuer (dex's).
    pub issuer: String,
    /// The token subject dex gives this user.
    pub subject: String,
    /// The dex user ID the subject encodes: a UUIDv7, as text (the column checks it).
    pub dex_user_id: String,
}

/// Shows the user ID only: the subject is personal data.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("dex_user_id", &self.dex_user_id)
            .finish_non_exhaustive()
    }
}

/// The row that already holds a username (case ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// Its login.
    pub login: Login,
    /// The username as stored.
    pub username: String,
    /// Whether dex has confirmed the login.
    pub confirmed: bool,
    /// How long ago it was reserved, in milliseconds, by the database's clock (0 if in the
    /// future).
    pub age_ms: u64,
}

/// What a reservation found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reserve {
    /// The row is written, pending.
    Reserved,
    /// Another row holds the username.
    Held(Holder),
}

/// A database failure, redacted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UsernameError {
    /// The database failed or refused the statement.
    #[error("usernames database: {0}")]
    Database(DbFailure),
    /// The insert yielded to a row that was gone by the time it was read, twice.
    #[error("the username's row kept vanishing between the insert and the read")]
    Vanished,
}

impl From<sqlx::Error> for UsernameError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(DbFailure::from(e))
    }
}

/// Where usernames live. The server's registration takes any implementation, so its tests can
/// stage every half-done state without Postgres.
pub trait UsernameStore: Send + Sync + 'static {
    /// Write `username` for `login`, pending, unless a row already holds it (case ignored); then
    /// return that row.
    fn reserve(
        &self,
        login: &Login,
        username: &str,
    ) -> impl Future<Output = Result<Reserve, UsernameError>> + Send;

    /// Mark `login`'s row confirmed, keeping the first confirmation's time. True if the row
    /// exists for `login`, whether this call or an earlier one confirmed it (a collider's
    /// resolution can confirm it first, QA's F1); false if there is no row for it.
    fn confirm(&self, login: &Login) -> impl Future<Output = Result<bool, UsernameError>> + Send;

    /// Delete `login`'s row if it is still pending and at least `min_age_ms` old by the database's
    /// clock (0: any age). False if no such row.
    fn release(
        &self,
        login: &Login,
        min_age_ms: u64,
    ) -> impl Future<Output = Result<bool, UsernameError>> + Send;
}

/// Usernames in Postgres.
#[derive(Debug, Clone)]
pub struct PgUsernames {
    pool: Pool,
}

impl PgUsernames {
    /// Usernames over `pool`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool: Pool::new(pool),
        }
    }

    /// These usernames with their pool's metrics reported as [`PoolName::Usernames`] (P7.6c,
    /// D-083): `serve`'s.
    #[must_use]
    pub fn metered(self) -> Self {
        Self {
            pool: self.pool.with_name(PoolName::Usernames),
        }
    }

    /// Usernames over a pool that connects on first use, on the runtime that uses it. `None` if
    /// `url` is not a Postgres URL.
    #[must_use]
    pub fn lazy_url(url: &str) -> Option<Self> {
        let options: sqlx::postgres::PgConnectOptions = url.parse().ok()?;
        Some(Self::new(
            crate::timing::pool_options()
                .connect_lazy_with(crate::timing::quiet_slow_logs(options)),
        ))
    }

    async fn holder(&self, username: &str) -> Result<Option<Holder>, sqlx::Error> {
        let mut connection = self.pool.acquire("username_reserve", None).await?;
        let row = traced(
            statement!("store.select", "username_reserve", "SELECT", "usernames"),
            sqlx::query!(
                r#"SELECT issuer, subject, dex_user_id::text AS "dex_user_id!", username,
                      confirmed_at IS NOT NULL AS "confirmed!",
                      greatest(0, floor(extract(epoch FROM now() - reserved_at) * 1000))::bigint
                          AS "age_ms!"
               FROM usernames WHERE lower(username) = lower($1)"#,
                username,
            )
            .fetch_optional(&mut *connection),
        )
        .await?;
        Ok(row.map(|r| Holder {
            login: Login {
                issuer: r.issuer,
                subject: r.subject,
                dex_user_id: r.dex_user_id,
            },
            username: r.username,
            confirmed: r.confirmed,
            age_ms: u64::try_from(r.age_ms).unwrap_or(0),
        }))
    }
}

impl UsernameStore for PgUsernames {
    async fn reserve(&self, login: &Login, username: &str) -> Result<Reserve, UsernameError> {
        // Two tries: a holder can be released between the insert and the read.
        for _ in 0..2 {
            let mut connection = self.pool.acquire("username_reserve", None).await?;
            let inserted = traced(
                statement!(
                    "store.insert",
                    "username_reserve",
                    "INSERT",
                    "usernames",
                    statements = 1_i64
                ),
                sqlx::query_scalar!(
                    r#"INSERT INTO usernames (issuer, subject, dex_user_id, username)
                   VALUES ($1, $2, $3::text::uuid, $4)
                   ON CONFLICT (lower(username)) DO NOTHING
                   RETURNING 1 AS "one!""#,
                    login.issuer,
                    login.subject,
                    login.dex_user_id,
                    username,
                )
                .fetch_optional(&mut *connection),
            )
            .await?;
            // One connection at a time, as before: the read below takes its own.
            drop(connection);
            if inserted.is_some() {
                return Ok(Reserve::Reserved);
            }
            if let Some(holder) = self.holder(username).await? {
                return Ok(Reserve::Held(holder));
            }
        }
        Err(UsernameError::Vanished)
    }

    async fn confirm(&self, login: &Login) -> Result<bool, UsernameError> {
        let mut connection = self.pool.acquire("username_confirm", None).await?;
        let done = traced(
            statement!(
                "store.update",
                "username_confirm",
                "UPDATE",
                "usernames",
                statements = 1_i64
            ),
            sqlx::query!(
                r#"UPDATE usernames SET confirmed_at = COALESCE(confirmed_at, now())
               WHERE issuer = $1 AND subject = $2 AND dex_user_id = $3::text::uuid"#,
                login.issuer,
                login.subject,
                login.dex_user_id,
            )
            .execute(&mut *connection),
        )
        .await?;
        Ok(done.rows_affected() == 1)
    }

    async fn release(&self, login: &Login, min_age_ms: u64) -> Result<bool, UsernameError> {
        let min_age_ms = i64::try_from(min_age_ms).unwrap_or(i64::MAX);
        let mut connection = self.pool.acquire("username_release", None).await?;
        let done = traced(
            statement!(
                "store.delete",
                "username_release",
                "DELETE",
                "usernames",
                statements = 1_i64
            ),
            sqlx::query!(
                r#"DELETE FROM usernames
               WHERE issuer = $1 AND subject = $2 AND dex_user_id = $3::text::uuid
                 AND confirmed_at IS NULL
                 AND reserved_at <= now() - make_interval(secs => $4::bigint / 1000.0)"#,
                login.issuer,
                login.subject,
                login.dex_user_id,
                min_age_ms,
            )
            .execute(&mut *connection),
        )
        .await?;
        Ok(done.rows_affected() == 1)
    }
}
