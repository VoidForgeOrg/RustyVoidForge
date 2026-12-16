//! Our own timing of the database calls that matter (P7.4's D5 and D6, D-079).
//!
//! sqlx's slow-statement and slow-acquire WARNs carried the whole SQL and fired eight in a
//! millisecond (the evaluation's s6). Here they go to debug ([`quiet_slow_logs`],
//! [`pool_options`]), and the store reports its own timings to an [`Observe`] hook instead: the
//! connection's acquire, and the whole call, under a fixed operation label. `serve` sets the hook
//! and decides what is slow; the store holds no threshold and logs nothing. The hook runs inline,
//! inside the caller's span, so a line it logs keeps the trace.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// Which wait a timing measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Taking a connection from the pool.
    Acquire,
    /// The whole call: acquire, statements and commit.
    Call,
}

/// A call's operation label: fixed, never SQL.
pub type Operation = &'static str;

/// Where the timings go.
#[derive(Clone)]
pub struct Observe(pub Arc<dyn Fn(Wait, Operation, Duration) + Send + Sync>);

impl std::fmt::Debug for Observe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Observe")
    }
}

/// sqlx's slow-statement log at debug: its line holds the whole statement (D5).
#[must_use]
pub fn quiet_slow_logs(
    options: sqlx::postgres::PgConnectOptions,
) -> sqlx::postgres::PgConnectOptions {
    use sqlx::ConnectOptions as _;
    options.log_slow_statements(log::LevelFilter::Debug, Duration::from_secs(1))
}

/// Pool options with sqlx's slow-acquire log at debug (D6), and the idle connection's check
/// ours (P7.6c, D-083): sqlx pings an idle connection before handing it out and drops it if the
/// ping fails, saying why in its own line, whose target the logs no longer carry. This is the
/// same ping and the same hard close, with the cause in our words, through `Checked`.
#[must_use]
pub fn pool_options() -> sqlx::postgres::PgPoolOptions {
    sqlx::postgres::PgPoolOptions::new()
        .acquire_slow_level(log::LevelFilter::Debug)
        .test_before_acquire(false)
        .before_acquire(check_idle)
}

/// sqlx's `test_before_acquire`, with our line: a ping; on failure the connection is closed hard
/// (an `Err`, as sqlx does for its own check) and another is opened.
fn check_idle(
    connection: &mut sqlx::PgConnection,
    _: sqlx::pool::PoolConnectionMetadata,
) -> std::pin::Pin<Box<dyn Future<Output = Result<bool, sqlx::Error>> + Send + '_>> {
    Box::pin(async move {
        use sqlx::Connection as _;
        // Not waiting while this runs: the connection is in hand (D-083, `pool::checking`).
        match crate::pool::checking(connection.ping()).await {
            Ok(()) => Ok(true),
            Err(e) => {
                tracing::info!(
                    error = %crate::checked::Checked(&e),
                    "an idle database connection failed its check: dropped, and another opened"
                );
                Err(e)
            }
        }
    })
}

/// Reports `elapsed` to `observe`, if there is one.
pub(crate) fn report(
    observe: Option<&Observe>,
    wait: Wait,
    operation: Operation,
    elapsed: Duration,
) {
    if let Some(observe) = observe {
        (observe.0)(wait, operation, elapsed);
    }
}
