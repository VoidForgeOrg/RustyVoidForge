//! Player accounts: an issuer and subject map to a player UUIDv7 (Technical Plan, Decision 9;
//! decision log D-034, D-047).
//!
//! The server draws each new player ID; this module only finds or records it. Two first calls for
//! the same (issuer, subject) at once end with one row and one ID: the insert does nothing on the
//! unique constraint, and the loser reads the winner's row. The subject is personal data, so no
//! error here carries it.

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use sqlx::PgPool;
use voidforge_core::state::PlayerId;

use tracing::Instrument as _;

use crate::fence::WriteFence;
use crate::log::{parse_player_uuid, player_uuid};
use crate::pool::{self, Pool, PoolName, statement, traced};
use crate::timing::{Observe, Wait};

/// The accounts pool's size unless `serve` is told otherwise (`--accounts-connections`, P7.6c,
/// D-083): sqlx's own default, which it had before.
pub const DEFAULT_CONNECTIONS: u32 = 10;

/// Why an account could not be found or created.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// The database could not be reached, or refused the write (a check constraint, or a player
    /// ID that collides with another account's). Redacted: see [`DbFailure`].
    #[error("accounts database: {0}")]
    Database(DbFailure),
    /// The insert yielded to an existing row, and then no row was there: it was deleted in
    /// between. Never answered with a fresh ID.
    #[error("the account row vanished between the insert and the read")]
    Vanished,
    /// The issuer or subject holds a NUL byte, which Postgres text cannot store. Permanent: a
    /// retry can't succeed.
    #[error("the issuer or subject holds a NUL byte and can't be stored")]
    Unstorable,
    /// A stored player ID is not a UUID: the table's check makes this unreachable.
    #[error("a stored player ID is not a UUID: {0:?}")]
    Corrupt(String),
    /// The universe's lock was lost, so no account may be created (P7.3, D-078). Finding an
    /// existing account still works.
    #[error(transparent)]
    Fenced(#[from] crate::fence::Fenced),
}

impl AccountError {
    /// The failure's kind for a span: fixed text.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Database(_) => "database",
            Self::Vanished => "vanished",
            Self::Unstorable => "unstorable",
            Self::Corrupt(_) => "corrupt",
            Self::Fenced(_) => "fenced",
        }
    }
}

impl From<sqlx::Error> for AccountError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(DbFailure::from(e))
    }
}

/// A database failure with nothing of the row in it. Postgres's message and DETAIL can quote the
/// values a statement wrote ("Failing row contains (…)"), the subject among them, so an error the
/// server refused keeps only its SQLSTATE and constraint name, in `Display` and `Debug` alike
/// (D-047, dev-qa's L1). Any other failure (a connection, a pool timeout) keeps sqlx's text, which
/// carries no row data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbFailure {
    /// The SQLSTATE of an error the server returned (`23514` for a check violation).
    pub sqlstate: Option<String>,
    /// The constraint it names, if any.
    pub constraint: Option<String>,
    /// What failed, when the server didn't return the error.
    pub other: Option<String>,
}

impl From<sqlx::Error> for DbFailure {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::Database(db) => Self {
                sqlstate: db.code().map(|c| c.into_owned()),
                constraint: db.constraint().map(str::to_owned),
                other: None,
            },
            other => Self {
                sqlstate: None,
                constraint: None,
                other: Some(crate::checked::Checked(&other).to_string()),
            },
        }
    }
}

impl std::fmt::Display for DbFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(other) = &self.other {
            return f.write_str(other);
        }
        f.write_str("the database refused the statement")?;
        if let Some(code) = &self.sqlstate {
            write!(f, " (SQLSTATE {code}")?;
            if let Some(c) = &self.constraint {
                write!(f, ", constraint {c}")?;
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

/// Where accounts live. The server's account path takes any implementation, so the crash tests
/// can wrap the Postgres one without a hook in production code (D-042).
pub trait AccountStore: Send + Sync + 'static {
    /// The player ID for (issuer, subject). On first sight, records `fresh` and returns it; when
    /// the row exists, or another call records it first, returns the stored ID.
    fn lookup_or_create(
        &self,
        issuer: &str,
        subject: &str,
        fresh: PlayerId,
    ) -> impl Future<Output = Result<PlayerId, AccountError>> + Send;
}

/// Accounts in Postgres.
#[derive(Debug, Clone)]
pub struct PgAccounts {
    pool: Pool,
    fence: Option<Arc<WriteFence>>,
    /// When set, the lookup's timings go to it (P7.4, D-079).
    observe: Option<Observe>,
}

impl PgAccounts {
    /// Accounts over `pool`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool: Pool::new(pool),
            fence: None,
            observe: None,
        }
    }

    /// These accounts with their pool's metrics reported as [`PoolName::Accounts`] (P7.6c,
    /// D-083): `serve`'s.
    #[must_use]
    pub fn metered(self) -> Self {
        Self {
            pool: self.pool.with_name(PoolName::Accounts),
            ..self
        }
    }

    /// These accounts with every insert behind `fence` (P7.3, D-078): `serve`'s, so a first
    /// sight after the universe's lock is lost creates no account. The insert holds a guard and
    /// checks the fence again before its commit, as the host's log does.
    #[must_use]
    pub fn fenced(self, fence: Arc<WriteFence>) -> Self {
        Self {
            fence: Some(fence),
            ..self
        }
    }

    /// These accounts, reporting the lookup's acquire and whole call (`account_lookup`) to
    /// `observe` (P7.4's D5 and D6, D-079).
    #[must_use]
    pub fn observed(self, observe: Observe) -> Self {
        Self {
            observe: Some(observe),
            ..self
        }
    }

    /// Accounts over a pool that connects on first use, on the runtime that uses it (`serve`,
    /// P3.4s). The URL was checked by the caller; `None` if it is not a Postgres URL.
    #[must_use]
    pub fn lazy_url(url: &str) -> Option<Self> {
        Self::lazy_url_with(url, DEFAULT_CONNECTIONS)
    }

    /// [`PgAccounts::lazy_url`] with a pool of at most `connections` (`serve
    /// --accounts-connections`, P7.6c).
    #[must_use]
    pub fn lazy_url_with(url: &str, connections: u32) -> Option<Self> {
        let options: sqlx::postgres::PgConnectOptions = url.parse().ok()?;
        Some(Self::new(
            crate::timing::pool_options()
                .max_connections(connections)
                .connect_lazy_with(crate::timing::quiet_slow_logs(options)),
        ))
    }
}

impl AccountStore for PgAccounts {
    async fn lookup_or_create(
        &self,
        issuer: &str,
        subject: &str,
        fresh: PlayerId,
    ) -> Result<PlayerId, AccountError> {
        let started = Instant::now();
        // The lookup's span (G6.1): its outcome, never the issuer or subject.
        let span = tracing::info_span!(
            "store.account_lookup",
            operation = "account_lookup",
            db.system.name = "postgresql",
            outcome = tracing::field::Empty,
            error.type = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let found = self
            .lookup_or_create_timed(issuer, subject, fresh)
            .instrument(span.clone())
            .await;
        match &found {
            Ok((_, outcome)) => {
                span.record("outcome", *outcome);
            }
            Err(AccountError::Fenced(_)) => {
                span.record("outcome", "fenced");
            }
            Err(AccountError::Unstorable) => {
                span.record("outcome", "unstorable");
            }
            Err(e) => {
                span.record("error.type", e.kind());
                span.record("otel.status_code", "ERROR");
            }
        }
        let found = found.map(|(player, _)| player);
        crate::timing::report(
            self.observe.as_ref(),
            Wait::Call,
            "account_lookup",
            started.elapsed(),
        );
        found
    }
}

impl PgAccounts {
    async fn lookup_or_create_timed(
        &self,
        issuer: &str,
        subject: &str,
        fresh: PlayerId,
    ) -> Result<(PlayerId, &'static str), AccountError> {
        if issuer.contains('\0') || subject.contains('\0') {
            return Err(AccountError::Unstorable);
        }
        // Every authenticated request comes here, so the common case is one indexed read.
        if let Some(stored) = self.find(issuer, subject).await? {
            return Ok((parse(stored)?, "found"));
        }
        let writing = self.fence.as_ref().map(WriteFence::enter).transpose()?;
        // At READ COMMITTED a concurrent insert of the same pair waits for the first one's
        // transaction: if it commits, this does nothing and the read below sees its row.
        let mut connection = self
            .pool
            .acquire("account_lookup", self.observe.as_ref())
            .await?;
        let mut tx = pool::begin(&mut connection, "account_lookup").await?;
        let insert = sqlx::query_scalar!(
            r#"INSERT INTO accounts (player_id, issuer, subject) VALUES ($1::text::uuid, $2, $3)
               ON CONFLICT (issuer, subject) DO NOTHING
               RETURNING player_id::text AS "player_id!""#,
            player_uuid(fresh),
            issuer,
            subject,
        )
        .fetch_optional(&mut *tx);
        let inserted = traced(
            statement!(
                "store.insert",
                "account_lookup",
                "INSERT",
                "accounts",
                statements = 1_i64
            ),
            insert,
        )
        .await?;
        let commit = pool::commit_span("account_lookup");
        let committing = async {
            let span = tracing::Span::current();
            if let Some(Err(fenced)) = writing.as_ref().map(crate::fence::Writing::check) {
                span.record("db.operation.name", "ROLLBACK");
                span.record("outcome", "fenced");
                tx.rollback().await?;
                return Err(AccountError::Fenced(fenced));
            }
            span.record("db.operation.name", "COMMIT");
            tx.commit().await?;
            span.record("outcome", "committed");
            Ok(())
        };
        committing.instrument(commit).await?;
        drop(connection);
        drop(writing);
        let (stored, outcome) = match inserted {
            Some(id) => (id, "created"),
            None => (
                self.find(issuer, subject)
                    .await?
                    .ok_or(AccountError::Vanished)?,
                "raced",
            ),
        };
        Ok((parse(stored)?, outcome))
    }

    async fn find(&self, issuer: &str, subject: &str) -> Result<Option<String>, sqlx::Error> {
        let mut connection = self
            .pool
            .acquire("account_lookup", self.observe.as_ref())
            .await?;
        traced(
            statement!("store.select", "account_lookup", "SELECT", "accounts"),
            sqlx::query_scalar!(
                r#"SELECT player_id::text AS "player_id!" FROM accounts
               WHERE issuer = $1 AND subject = $2"#,
                issuer,
                subject,
            )
            .fetch_optional(&mut *connection),
        )
        .await
    }
}

fn parse(stored: String) -> Result<PlayerId, AccountError> {
    parse_player_uuid(&stored).ok_or(AccountError::Corrupt(stored))
}
