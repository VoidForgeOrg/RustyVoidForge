//! serve's database pools, measured (P7.6c, D-083): one way in, [`Pool::acquire`], and the spans
//! the calls make.
//!
//! **One way in.** The run-time stores (the host's log, accounts, usernames) hold a [`Pool`],
//! whose only door is [`Pool::acquire`]: every statement they run takes its connection there,
//! the implicit `fetch_*(&pool)` paths included. One `Instant` around sqlx's acquire feeds D-079's
//! slow-acquire WARN (through [`Observe`]), the wait histogram, the waiting peak, and the
//! `store.acquire` span, which encloses exactly that interval. `BEGIN` is not in it: a
//! transaction is the acquire, then `begin` on that connection, the two awaits sqlx's own
//! `Pool::begin` makes (sqlx-core 0.9.0 `pool/mod.rs:371`).
//!
//! **The metrics**, for a named pool only ([`PoolName`]: `log`, `accounts`, `usernames`, `replay`; the
//! label is the enum's text, never a URL, host, user or database):
//!
//! | Metric | Type | |
//! |---|---|---|
//! | `db.client.connection.count` | gauge, `{connection}`, `db.client.connection.state` = `used` / `idle` | sqlx's `size − num_idle` and `num_idle`: atomic loads |
//! | `db.client.connection.max` | gauge, `{connection}` | the pool's `max_connections` |
//! | `voidforge.db.pool.waiting` | gauge, `{request}` | callers that have gone [`WAITING_AFTER`] (10 ms) without a connection, on every path: queued for one, or opening one; not while our check of an idle connection in hand runs ([`checking`]); the peak of the last 20 to 30 s, live included |
//! | `db.client.connection.wait_time` | histogram, `s` | each acquire; `error.type` when it failed (`pool_timeout`, `pool_closed`, …) |
//! | `db.client.connection.timeouts` | counter, `{timeout}` | acquires that timed out |
//!
//! Waiting is ours, not the conventions' `pending_requests` (an instantaneous count): sqlx 0.9
//! has none, and a held peak under that name would misread. The callbacks read atomics only (no
//! lock the write path takes, no I/O): the live pools are found through a registry of weak
//! references, taken only by a pool's constructor and the exporter's thread, and a dropped pool's
//! series go absent.
//!
//! **Never values** (D-047, R1's bar 4): every span field here is a `&'static str` from a closed
//! list or an integer. No SQL text, parameters, database name, address or user; a failure says
//! `error.type` and the SQLSTATE (`db.response.status_code`), never a message. The cause is the
//! caller's checked error line (D-079's [`crate::checked::Checked`]).

use std::future::Future;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Instant;

use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgPool, Postgres};
use tracing::Instrument as _;
use voidforge_telemetry::KeyValue;
use voidforge_telemetry::metrics::{Counter, Histogram, ObservableGauge};
use voidforge_telemetry::peak::{LATENCY_BOUNDS_S, Peak};

use crate::timing::{Observe, Operation, Wait};

/// A pool's name in the metrics: a closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolName {
    /// The host's log (one connection): its keys, appends and snapshots.
    Log,
    /// The account lookup on every authenticated request.
    Accounts,
    /// Registration's usernames.
    Usernames,
    /// serve's verifier (P7.6e, D-085): one read-only connection, open only while a run reads.
    Replay,
}

impl PoolName {
    /// The label's text.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Accounts => "accounts",
            Self::Usernames => "usernames",
            Self::Replay => "replay",
        }
    }
}

/// A sqlx pool with its waiting count, held peak and name.
#[derive(Debug)]
struct Metered {
    pool: PgPool,
    name: Option<PoolName>,
    waiting: AtomicI64,
    peak: Peak,
    born: Instant,
}

impl Metered {
    /// Monotonic ms since the pool was made: the peak's clock.
    fn now_ms(&self) -> i64 {
        i64::try_from(self.born.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    /// The waiting count now, or held from the last 20 to 30 s if higher.
    fn waiting(&self) -> i64 {
        self.peak
            .read(self.now_ms(), self.waiting.load(Ordering::SeqCst))
    }
}

/// A database pool the store's calls take their connections from, through [`Pool::acquire`]
/// only. Clones share it.
#[derive(Debug, Clone)]
pub struct Pool(Arc<Metered>);

impl Pool {
    /// `pool`, unnamed: spans and D-079's timings, no metrics (tests, replay, start-up).
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self(Arc::new(Metered {
            pool,
            name: None,
            waiting: AtomicI64::new(0),
            peak: Peak::default(),
            born: Instant::now(),
        }))
    }

    /// `pool`, named: its metrics are reported while it lives.
    #[must_use]
    pub fn named(pool: PgPool, name: PoolName) -> Self {
        let metered = Arc::new(Metered {
            pool,
            name: Some(name),
            waiting: AtomicI64::new(0),
            peak: Peak::default(),
            born: Instant::now(),
        });
        instruments();
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        live.retain(|p| p.strong_count() > 0);
        live.push(Arc::downgrade(&metered));
        Self(metered)
    }

    /// The same sqlx pool, named: its metrics are reported while this lives. For a store built
    /// unnamed and named after (`PgLog::lazy(..).metered(..)`).
    #[must_use]
    pub fn with_name(&self, name: PoolName) -> Self {
        Self::named(self.0.pool.clone(), name)
    }

    /// A connection for `operation`, in a `store.acquire` span. Its time goes to `observe`
    /// (D-079's slow-acquire WARN) when it succeeds, and to the wait histogram either way.
    ///
    /// # Errors
    /// sqlx's: a timeout, a closed pool, a failed connect.
    pub(crate) async fn acquire(
        &self,
        operation: Operation,
        observe: Option<&Observe>,
    ) -> Result<PoolConnection<Postgres>, sqlx::Error> {
        let metered = &*self.0;
        let span = tracing::info_span!(
            "store.acquire",
            operation,
            db.system.name = "postgresql",
            db.client.connection.pool.name = metered.name.map(PoolName::as_str),
            error.type = tracing::field::Empty,
            db.response.status_code = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let acquiring = async {
            let started = Instant::now();
            // Waiting is a starved pool's sign: a caller counts once it has gone WAITING_AFTER
            // without a connection, queued for one or opening one, on every path (RULING-2).
            // An instant hand-off is under the threshold. The one wait not counted is our check
            // of an idle connection already handed to this caller (`check_idle`, one round
            // trip): the caller holds a connection then, and the check tells its own `Call`
            // through the task-local, since sqlx runs it inside this acquire's future. If the
            // check fails the caller is without one again and counts again. Counting every
            // caller from entry held a 1 on the log pool's gauge, and the bots' bursts of 8 on a
            // quick accounts pool, for 30 s at a time (slice 69's first starvation run).
            let call = Arc::new(Call::new(Arc::clone(&self.0)));
            let acquire = CALL.scope(Arc::clone(&call), metered.pool.acquire());
            tokio::pin!(acquire);
            let acquired = tokio::select! {
                biased;
                acquired = &mut acquire => acquired,
                () = tokio::time::sleep(WAITING_AFTER) => {
                    call.due();
                    acquire.await
                }
            };
            drop(call);
            let elapsed = started.elapsed();
            let failed = acquired.as_ref().err().map(error_type);
            match &acquired {
                Ok(_) => crate::timing::report(observe, Wait::Acquire, operation, elapsed),
                Err(e) => failed_on(&tracing::Span::current(), e),
            }
            if let (Some(name), Some(instruments)) = (metered.name, INSTRUMENTS.get()) {
                let mut labels = vec![KeyValue::new(
                    "db.client.connection.pool.name",
                    name.as_str(),
                )];
                if let Some(kind) = failed {
                    labels.push(KeyValue::new("error.type", kind));
                }
                instruments.wait.record(elapsed.as_secs_f64(), &labels);
                if matches!(acquired, Err(sqlx::Error::PoolTimedOut)) {
                    instruments.timeouts.add(1, &labels[..1]);
                }
            }
            acquired
        };
        acquiring.instrument(span).await
    }
}

/// How long a caller goes without a connection (queued for one, or opening one) before it counts as waiting
/// (D-083): longer than a hand-off from a connection being returned, shorter than any wait a
/// player would notice.
pub const WAITING_AFTER: std::time::Duration = std::time::Duration::from_millis(10);

/// Counts a caller as waiting until it is dropped: when the acquire returns, fails, or the call
/// is cancelled, so the count never sticks.
/// One acquire's part in the waiting count: due once [`WAITING_AFTER`] has passed, holding while
/// [`checking`] its idle connection, counted when due and not holding. Dropped (the acquire done or
/// cancelled) it leaves the count.
struct Call {
    metered: Arc<Metered>,
    state: Mutex<CallState>,
}

#[derive(Default)]
struct CallState {
    due: bool,
    holding: bool,
    counted: bool,
}

impl Call {
    fn new(metered: Arc<Metered>) -> Self {
        Self {
            metered,
            state: Mutex::new(CallState::default()),
        }
    }

    fn update(&self, change: impl FnOnce(&mut CallState)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let count = state.due && !state.holding;
        if count != state.counted {
            state.counted = count;
            if count {
                let now = self.metered.waiting.fetch_add(1, Ordering::SeqCst) + 1;
                self.metered.peak.record(self.metered.now_ms(), now);
            } else {
                self.metered.waiting.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    fn due(&self) {
        self.update(|state| state.due = true);
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        if state.counted {
            self.metered.waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

tokio::task_local! {
    /// The acquire in progress on this task, for [`checking`].
    static CALL: Arc<Call>;
}

/// Run by the idle check (`timing::check_idle`) around its ping: the acquire it serves holds a
/// connection for that time, and is not waiting; if the check fails, it is again. Outside an
/// acquire (a pool used without [`Pool`]) it just runs `check`.
pub(crate) async fn checking<T, E>(check: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    let Ok(call) = CALL.try_with(Arc::clone) else {
        return check.await;
    };
    call.update(|state| state.holding = true);
    let checked = check.await;
    if checked.is_err() {
        call.update(|state| state.holding = false);
    }
    checked
}

/// The named pools alive: taken by [`Pool::named`] and by the exporter's callbacks only.
static LIVE: Mutex<Vec<Weak<Metered>>> = Mutex::new(Vec::new());

/// The instruments, registered with the first named pool, on the meter installed then.
static INSTRUMENTS: OnceLock<Instruments> = OnceLock::new();

struct Instruments {
    wait: Histogram<f64>,
    timeouts: Counter<u64>,
    _gauges: [ObservableGauge<i64>; 3],
}

/// Each live named pool, for a callback.
fn each_live(mut f: impl FnMut(&Metered, &[KeyValue])) {
    let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    for pool in live.iter().filter_map(Weak::upgrade) {
        if let Some(name) = pool.name {
            f(
                &pool,
                &[KeyValue::new(
                    "db.client.connection.pool.name",
                    name.as_str(),
                )],
            );
        }
    }
}

fn instruments() -> &'static Instruments {
    INSTRUMENTS.get_or_init(|| {
        let meter = voidforge_telemetry::meter("voidforge-store");
        let count = meter
            .i64_observable_gauge("db.client.connection.count")
            .with_unit("{connection}")
            .with_description("The pool's connections, by state (used, idle)")
            .with_callback(|o| {
                each_live(|pool, labels| {
                    // size and num_idle are atomic loads in sqlx 0.9 (pool/inner.rs:74-85).
                    let size = i64::from(pool.pool.size());
                    let idle = i64::try_from(pool.pool.num_idle()).unwrap_or(i64::MAX);
                    for (state, n) in [("used", (size - idle).max(0)), ("idle", idle)] {
                        let mut kv = labels.to_vec();
                        kv.push(KeyValue::new("db.client.connection.state", state));
                        o.observe(n, &kv);
                    }
                });
            })
            .build();
        let max = meter
            .i64_observable_gauge("db.client.connection.max")
            .with_unit("{connection}")
            .with_description("The most connections the pool opens")
            .with_callback(|o| {
                each_live(|pool, labels| {
                    o.observe(i64::from(pool.pool.options().get_max_connections()), labels);
                });
            })
            .build();
        let waiting = meter
            .i64_observable_gauge("voidforge.db.pool.waiting")
            .with_unit("{request}")
            .with_description(
                "Callers that have gone over 10 ms without a connection, queued for one or \
                 opening one: the peak of the last 20 to 30 s",
            )
            .with_callback(|o| each_live(|pool, labels| o.observe(pool.waiting(), labels)))
            .build();
        let wait = meter
            .f64_histogram("db.client.connection.wait_time")
            .with_unit("s")
            .with_description("The time to get a connection from the pool")
            .with_boundaries(LATENCY_BOUNDS_S.iter().copied().chain([60.0]).collect())
            .build();
        let timeouts = meter
            .u64_counter("db.client.connection.timeouts")
            .with_unit("{timeout}")
            .with_description("Acquires that timed out waiting for a connection")
            .build();
        Instruments {
            wait,
            timeouts,
            _gauges: [count, max, waiting],
        }
    })
}

/// A sqlx error's kind: a closed list, never its text.
#[must_use]
pub fn error_type(error: &sqlx::Error) -> &'static str {
    match error {
        sqlx::Error::PoolTimedOut => "pool_timeout",
        sqlx::Error::PoolClosed => "pool_closed",
        sqlx::Error::Database(_) => "database",
        sqlx::Error::Io(_) => "io",
        sqlx::Error::Tls(_) => "tls",
        sqlx::Error::Protocol(_) => "protocol",
        sqlx::Error::Configuration(_) => "configuration",
        sqlx::Error::RowNotFound => "row_not_found",
        sqlx::Error::ColumnDecode { .. } | sqlx::Error::Decode(_) => "decode",
        _ => "other",
    }
}

/// Marks `span` failed by `error`: its kind, the SQLSTATE if the server gave one, and the error
/// status. No message.
pub(crate) fn failed_on(span: &tracing::Span, error: &sqlx::Error) {
    span.record("error.type", error_type(error));
    span.record("otel.status_code", "ERROR");
    if let sqlx::Error::Database(db) = error
        && let Some(code) = db.code()
        && code.len() == 5
        && code.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        span.record("db.response.status_code", code.as_ref());
    }
}

/// Runs `call` in `span`, marking the span if it fails with a database error.
pub(crate) async fn traced<T, E>(
    span: tracing::Span,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, E>
where
    E: AsDatabaseError,
{
    let done = call.instrument(span.clone()).await;
    if let Err(e) = &done {
        match e.database_error() {
            Some(error) => failed_on(&span, error),
            None => {
                span.record("error.type", "other");
                span.record("otel.status_code", "ERROR");
            }
        }
    }
    done
}

/// The sqlx error inside a store error, if there is one.
pub(crate) trait AsDatabaseError {
    fn database_error(&self) -> Option<&sqlx::Error>;
}

impl AsDatabaseError for sqlx::Error {
    fn database_error(&self) -> Option<&sqlx::Error> {
        Some(self)
    }
}

/// A statement's span: `store.<verb>` with the operation, the SQL verb and the table, fixed
/// text all; the failure fields are filled by [`traced`].
macro_rules! statement {
    ($name:literal, $operation:expr, $verb:literal, $table:literal $(, $field:ident = $value:expr)*) => {
        tracing::info_span!(
            $name,
            operation = $operation,
            db.system.name = "postgresql",
            db.operation.name = $verb,
            db.collection.name = $table,
            $($field = $value,)*
            error.type = tracing::field::Empty,
            db.response.status_code = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        )
    };
}
pub(crate) use statement;

/// A transaction's `BEGIN`, in its own span.
pub(crate) async fn begin<'c>(
    connection: &'c mut PoolConnection<Postgres>,
    operation: Operation,
) -> Result<sqlx::Transaction<'c, Postgres>, sqlx::Error> {
    use sqlx::Connection as _;
    let span = tracing::info_span!(
        "store.begin",
        operation,
        db.system.name = "postgresql",
        db.operation.name = "BEGIN",
        error.type = tracing::field::Empty,
        db.response.status_code = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
    );
    traced(span, connection.begin()).await
}

/// The commit span: `COMMIT`, or `ROLLBACK` with `outcome=fenced` when the write fence closed
/// while the transaction was written (D-078). A fenced commit is not an error.
pub(crate) fn commit_span(operation: Operation) -> tracing::Span {
    tracing::info_span!(
        "store.commit",
        operation,
        db.system.name = "postgresql",
        db.operation.name = tracing::field::Empty,
        outcome = tracing::field::Empty,
        error.type = tracing::field::Empty,
        db.response.status_code = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_the_closed_list() {
        assert_eq!(
            [PoolName::Log, PoolName::Accounts, PoolName::Usernames].map(PoolName::as_str),
            ["log", "accounts", "usernames"]
        );
    }

    #[test]
    fn errors_are_kinds_never_text() {
        assert_eq!(error_type(&sqlx::Error::PoolTimedOut), "pool_timeout");
        assert_eq!(error_type(&sqlx::Error::PoolClosed), "pool_closed");
        assert_eq!(
            error_type(&sqlx::Error::Protocol("a planted-value".into())),
            "protocol"
        );
    }

    /// R1's bar 2: every pool access in the run-time stores goes through [`Pool::acquire`]. The
    /// type makes it so (the stores hold a [`Pool`], whose sqlx pool is private here); this
    /// keeps a raw pool from coming back.
    #[test]
    fn the_stores_reach_a_pool_only_through_acquire() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in ["log.rs", "accounts.rs", "usernames.rs"] {
            let source = std::fs::read_to_string(dir.join(file)).unwrap();
            let code: String = source
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            for forbidden in [
                "(&self.pool)",
                "(&pool)",
                "pool.begin(",
                ".acquire()",
                "pool: PgPool,",
            ] {
                assert!(!code.contains(forbidden), "{file}: `{forbidden}`");
            }
        }
    }
}
