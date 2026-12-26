//! `voidforge-server serve`: run the API for real (Technical Plan P3.4s; decision log D-050).
//!
//! Two runtimes. The **control** runtime (current-thread) lives for the whole process: it owns
//! the one signal stream, the universe's lock, and every step of the shutdown. The **server**
//! runtime (multi-thread) runs the API, its connections and the key refresher.
//!
//! Startup:
//! 1. the token-check settings ([`AuthArgs`]) and the rule set are checked;
//! 2. [`voidforge_store::open_universe`] refuses a database without a universe *before* migrating
//!    it, then migrates and reads the recorded epoch: never one from a flag or the clock;
//! 3. [`voidforge_store::lock_universe`] takes the universe's advisory lock, so a second `serve` on
//!    it refuses (exit 3) before recovering or binding;
//! 4. [`voidforge_host::recover`] restores the newest snapshot and replays the tail (D-038), and
//!    [`voidforge_host::spawn`] starts the host over Postgres on the system clock;
//! 5. `refresh_forever` keeps dex's keys fresh beside the server (D-046): with dex down the server
//!    still starts, and tokens get 503 until the keys load;
//! 6. the listener binds, and one `ready:` line goes to stdout.
//!
//! Shutdown, on the first SIGINT or SIGTERM, or when the host stops on its own:
//! 1. stop accepting, and drain in-flight requests for at most `--drain-secs`;
//! 2. shut the server runtime down: the router, its `AppState` and every connection the drain cut
//!    off go with it, and so does every [`HostHandle`]. Nothing else holds one, so the host stops
//!    and writes its clean-shutdown snapshot (D-038);
//! 3. join the host, bounded at [`JOIN_BOUND`]: a handle that survived would otherwise block
//!    forever;
//! 4. read Postgres, bounded at [`CHECK_BOUND`]: exit 0 only if the newest snapshot is at the log
//!    head. `HostTask::join` doesn't report a failed shutdown snapshot, and the database is the
//!    truth anyway.
//!
//! Every step, from the first signal to the exit, is selected against the same signal stream, so a
//! second signal at any moment exits at once (review-r2's M1 and QA's D1 on 6707d85: two runtimes'
//! streams once left gaps between and after the phases). Every unclean stop is exit 6, and recovery
//! then replays the log from the last snapshot: every acknowledged command's record is durable
//! (D-036).
//!
//! As a container's PID 1 (P5.2, D-065; the Phase 3 gate's R1-G4 and the P3.4s QA's I6):
//! - **Startup is selected against signals too.** A signal while opening, locking or recovering
//!   stops at once with exit 0: the host hasn't started, so nothing is in the log or the snapshots
//!   that wasn't there before (migrations only add, each in its own transaction, D-034). A signal
//!   after recovery, while the host starts and the listener binds, waits for `ready:` and takes
//!   the clean shutdown above.
//! - **The lock outlives the host.** Released only once the host is joined; on every other path
//!   it stays held until the process ends, so no second serve takes the universe while this
//!   host may still append.
//! - **A lost lock stops serve at once.** The lock's connection always has a watch in flight
//!   ([`UniverseLock::watch`]); if it fails, another serve may take the universe, so this one
//!   exits 6: no drain, no snapshot, no further append. Recovery replays the log. P7.3 (D-078):
//!   the host's write fence closes first ([`voidforge_store::fence`]), and only once no write is
//!   in flight may the telemetry flush run; if one still is after [`FENCE_BOUND`], the exit is
//!   immediate, as before.
//!
//! Every exit (P7.3, D-078) closes the `serve` span, flushes traces, metrics and logs within
//! [`EXIT_BOUND`] (a signal ends the flush at once) and calls [`std::process::exit`] with
//! `serve`'s own code: a collector that is down holds no exit longer.
//!
//! Every exit is one ERROR, `serve stopped`, with its `exit`, a closed [`Cause`] and the `error`
//! (P7.4, D-079). The lock watch tells its two silences apart by its timer's lateness
//! ([`watched`]): on time, Postgres didn't answer; late, the process was paused or its runtime
//! blocked. Recovery says when it replayed records past the newest snapshot, and records the
//! numbers on `serve`.

use std::io::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::signal::unix::{Signal, SignalKind, signal};
use tracing::Instrument as _;
use voidforge_host::{
    Clock, HostConfig, HostHandle, HostTask, RecoverError, Recovered, Rules, SystemClock,
};
use voidforge_store::accounts::PgAccounts;
use voidforge_store::fence::{Closed, WriteFence};
use voidforge_store::log::{LogStore, PgLog};
use voidforge_store::pool::PoolName;
use voidforge_store::replay::ReplayError;
use voidforge_store::snapshot::{ENGINE_BUILD, EngineBuild, SnapshotError};
use voidforge_store::usernames::PgUsernames;
use voidforge_store::{LockError, OpenError, UniverseLock};

use crate::accounts::Players;
use crate::api::{self, AppState};
use crate::auth::{AuthArgs, TokenVerifier};
use crate::leaderboard;
use crate::limit::{Budget, Limiter, Limits};

/// The default bind address: loopback, so a local run is never exposed by accident.
pub const DEFAULT_BIND: &str = "127.0.0.1:8080";

/// The longest interval `--leaderboard-secs` accepts.
pub const MAX_LEADERBOARD_SECS: u64 = 3_600;

/// The most connections `--accounts-connections` gives the accounts pool (P7.6c, D-083).
pub const MAX_ACCOUNTS_CONNECTIONS: u32 = 100;

/// The longest drain `--drain-secs` accepts.
pub const MAX_DRAIN_SECS: u64 = 60;

/// The highest steady rate `--read-rate` and `--write-rate` accept, a second.
pub const MAX_RATE: u32 = 1_000;

/// The largest burst `--read-burst` and `--write-burst` accept.
pub const MAX_BURST: u32 = 10_000;

/// How long the host may take to stop and write its snapshot once every handle is gone.
pub const JOIN_BOUND: Duration = Duration::from_secs(10);

/// How long the final check of the snapshot in Postgres may take (review-r2's MEDIUM: every step
/// of the shutdown is bounded and watches for a second signal).
pub const CHECK_BOUND: Duration = Duration::from_secs(5);

/// How long each watch of the lock's connection sleeps on the server (D-065).
pub const LOCK_WATCH_SECS: f64 = 2.0;

/// How long a watch may take to come back before the lock counts as lost: a silent network never
/// fails the sleep, so the bound does (D-065).
pub const LOCK_WATCH_BOUND: Duration = Duration::from_secs(5);

/// The longest any exit of `serve` takes once it is decided (P7.3, D-078): the write fence's wait
/// after a lock loss, closing the `serve` span, and flushing traces, metrics and logs. A collector
/// that doesn't answer can't hold the exit longer.
pub const EXIT_BOUND: Duration = Duration::from_secs(3);

/// How long, inside [`EXIT_BOUND`], a lost lock's exit waits for writes in flight to end before
/// giving up on the flush and exiting at once (D-078).
pub const FENCE_BOUND: Duration = Duration::from_secs(1);

/// What serve's log drops (P7.4's D3, D-079): sqlx's notice that the migrations table already
/// exists, which every start printed. One filter covers stderr and OTLP alike (D-078).
pub const QUIET: &[voidforge_telemetry::Quiet] = &[voidforge_telemetry::Quiet {
    target: "sqlx::postgres::notice",
    level: tracing::Level::INFO,
    contains: "_sqlx_migrations",
}];

/// The binary, on the `serve` span.
const BINARY: &str = "voidforge-server";

/// When `serve` found its lock lost: the exit's bound counts from there, the fence's wait included.
static LOCK_LOST_AT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// `POST /register`'s settings, checked before anything starts.
struct Registration {
    invite: Option<crate::register::Invite>,
    per_minute: u32,
    burst: u32,
}

/// What `serve` takes. The database URL is required and has no default, and it is deliberately
/// not `DATABASE_URL`: a stray one, set for sqlx's tooling, could point here at the owner's
/// database (D-050).
#[derive(Debug, Clone, clap::Args)]
pub struct ServeArgs {
    /// The universe's database. Required; never printed.
    #[arg(long, env = "VOIDFORGE_DATABASE_URL", hide_env_values = true)]
    pub database_url: String,
    /// The rule set directory (for example rules/main); its version must be the universe's (D-088).
    #[arg(long, env = "VOIDFORGE_RULES")]
    pub rules: PathBuf,
    /// The address to listen on. Port 0 picks a free port; the `ready:` line names it.
    #[arg(long, env = "VOIDFORGE_BIND", default_value = DEFAULT_BIND)]
    pub bind: SocketAddr,
    /// How long in-flight requests may finish after a stop signal, in seconds (0 to 60).
    #[arg(
        long,
        env = "VOIDFORGE_DRAIN_SECS",
        default_value_t = 5,
        value_parser = clap::value_parser!(u64).range(0..=MAX_DRAIN_SECS)
    )]
    pub drain_secs: u64,
    /// How often the leaderboard is rebuilt, in seconds (1 to 3,600; the Game Design's 60).
    #[arg(
        long,
        env = "VOIDFORGE_LEADERBOARD_SECS",
        default_value_t = 60,
        value_parser = clap::value_parser!(u64).range(1..=MAX_LEADERBOARD_SECS)
    )]
    pub leaderboard_secs: u64,
    /// The accounts pool's connections: at most this many account lookups reach Postgres at
    /// once, the API's share of its `max_connections` (1 to 100; P7.6c, D-083). The default is
    /// sqlx's own, what the pool had before the setting existed.
    #[arg(
        long,
        env = "VOIDFORGE_ACCOUNTS_CONNECTIONS",
        default_value_t = voidforge_store::accounts::DEFAULT_CONNECTIONS,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_ACCOUNTS_CONNECTIONS))
    )]
    pub accounts_connections: u32,
    /// How often serve's verifier replays one interval between snapshots of its own log, in
    /// seconds: 0, or 10 to 86,400 (P7.6e, D-085). 0 turns it off, which the startup line and the
    /// `voidforge.replay.period` gauge (0) say. The 10 s floor bounds its load (slice 71's §9).
    #[arg(
        long,
        env = "VOIDFORGE_VERIFY_EVERY_SECS",
        default_value_t = crate::verifier::DEFAULT_VERIFY_EVERY_SECS,
        value_parser = crate::verifier::parse_period
    )]
    pub verify_every_secs: u64,
    /// Each player's steady read rate, a second (1 to 1,000; D-054).
    #[arg(
        long,
        env = "VOIDFORGE_READ_RATE",
        default_value_t = Limits::DEFAULT.read.per_sec,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_RATE))
    )]
    pub read_rate: u32,
    /// Each player's reads back to back (1 to 10,000).
    #[arg(
        long,
        env = "VOIDFORGE_READ_BURST",
        default_value_t = Limits::DEFAULT.read.burst,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_BURST))
    )]
    pub read_burst: u32,
    /// Each player's steady command rate, a second (1 to 1,000).
    #[arg(
        long,
        env = "VOIDFORGE_WRITE_RATE",
        default_value_t = Limits::DEFAULT.write.per_sec,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_RATE))
    )]
    pub write_rate: u32,
    /// Each player's commands back to back (1 to 10,000).
    #[arg(
        long,
        env = "VOIDFORGE_WRITE_BURST",
        default_value_t = Limits::DEFAULT.write.burst,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_BURST))
    )]
    pub write_burst: u32,
    /// dex's gRPC API, where registration creates logins (P6.2, D-072): plaintext, so loopback.
    #[arg(long, env = "VOIDFORGE_DEX_GRPC", default_value = crate::dex::DEFAULT_DEX_GRPC)]
    pub dex_grpc: String,
    /// The invite secret for `POST /register` (P6.3, D-073): at least 32 bytes of printable ASCII
    /// without spaces; a shorter one refuses to start. Unset, registration is closed. Never
    /// printed.
    #[arg(long, env = "VOIDFORGE_REGISTER_INVITE", hide_env_values = true)]
    pub register_invite: Option<String>,
    /// Registrations a minute, steady, for the whole server (1 to 60; D-073).
    #[arg(
        long,
        env = "VOIDFORGE_REGISTER_PER_MINUTE",
        default_value_t = crate::register::DEFAULT_PER_MINUTE,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(crate::register::MAX_PER_MINUTE))
    )]
    pub register_per_minute: u32,
    /// Registrations back to back (1 to 20).
    #[arg(
        long,
        env = "VOIDFORGE_REGISTER_BURST",
        default_value_t = crate::register::DEFAULT_BURST,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(crate::register::MAX_BURST))
    )]
    pub register_burst: u32,
    /// The token checks (D-046).
    #[command(flatten)]
    pub auth: AuthArgs,
}

impl ServeArgs {
    /// The rate limits the flags name.
    #[must_use]
    pub fn limits(&self) -> Limits {
        Limits {
            read: Budget {
                per_sec: self.read_rate,
                burst: self.read_burst,
            },
            write: Budget {
                per_sec: self.write_rate,
                burst: self.write_burst,
            },
        }
    }
}

/// How `serve` ended: its exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeExit {
    /// Stopped cleanly: the final snapshot is at the log head.
    Clean = 0,
    /// A setting out of range (clap's own usage errors exit 2 too).
    Usage = 2,
    /// No universe, no recorded epoch, an epoch out of range, or another rules version.
    Refused = 3,
    /// The database, the rule set, recovery or the bind failed.
    Input = 4,
    /// A second signal, a drain timeout, the host stopping on its own or not stopping, or no
    /// snapshot at the head.
    Unclean = 6,
}

impl ServeExit {
    /// The exit's label on the `serve stopped` line.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Usage => "usage",
            Self::Refused => "refused",
            Self::Input => "input",
            Self::Unclean => "unclean",
        }
    }
}

/// Why `serve` stopped, on its one `serve stopped` line (P7.4, D-079): a closed set, so a reader,
/// a query or a panel can count by it. `error` carries the detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// A setting refused before anything starts: the token checks, dex's address, the invite.
    Usage,
    /// The rule set can't be read, or is invalid or not yet runnable (D-088).
    Rules,
    /// No universe, no recorded epoch, or one outside the window.
    NoUniverse,
    /// `--database-url` isn't a Postgres URL.
    DatabaseUrl,
    /// The database refused or failed while opening or taking the universe (G6.4 names why).
    Database,
    /// Another serve holds the universe.
    LockHeld,
    /// Recovery refused the universe: another rules version, or no snapshot.
    RecoveryRefused,
    /// Recovery failed: a record or snapshot it can't use.
    RecoveryFailed,
    /// Something the process needs couldn't start: a runtime, the signal handlers, the engine
    /// build, the host's thread, the token checks.
    StartFailed,
    /// The listener couldn't bind.
    BindFailed,
    /// The universe's lock connection failed (s1 iv: terminated).
    LockLost,
    /// The lock watch ran late past its bound: the process was paused, or its runtime blocked
    /// (G2.5).
    LockWatchLate,
    /// Postgres didn't answer the lock watch within its bound, though the watch ran (G2.5).
    PostgresSilent,
    /// A second signal during the shutdown.
    SecondSignal,
    /// The host failed: it stopped on an error, its thread failed, or it didn't stop in time.
    HostFailed,
    /// The stop wasn't clean: the drain cut requests off, the host or server ended on its own,
    /// or the final snapshot isn't confirmed at the log head.
    UncleanStop,
}

impl Cause {
    /// The label on the line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Rules => "rules",
            Self::NoUniverse => "no_universe",
            Self::DatabaseUrl => "database_url",
            Self::Database => "database",
            Self::LockHeld => "lock_held",
            Self::RecoveryRefused => "recovery_refused",
            Self::RecoveryFailed => "recovery_failed",
            Self::StartFailed => "start_failed",
            Self::BindFailed => "bind_failed",
            Self::LockLost => "lock_lost",
            Self::LockWatchLate => "lock_watch_late",
            Self::PostgresSilent => "postgres_silent",
            Self::SecondSignal => "second_signal",
            Self::HostFailed => "host_failed",
            Self::UncleanStop => "unclean_stop",
        }
    }
}

/// Why serving stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// A first SIGINT or SIGTERM: the clean path.
    Signal(&'static str),
    /// The host stopped on its own (a failed append, an engine error).
    HostStopped,
    /// The server itself ended, which it never should.
    ServerEnded,
}

/// Runs `serve` to the end, then exits the process (P7.3, D-078): every exit closes the `serve`
/// span, flushes traces, metrics and logs within [`EXIT_BOUND`], and calls
/// [`std::process::exit`], so no exporter's drop can hold it. A signal during the flush ends it at
/// once. The exit code is always `serve`'s own.
pub fn run(args: &ServeArgs, telemetry: &voidforge_telemetry::Telemetry) -> ! {
    // Recovery records what it measured on `serve` (G1.2, D-079).
    let span = tracing::info_span!(
        "serve",
        binary = BINARY,
        snapshot_seq = tracing::field::Empty,
        last_seq = tracing::field::Empty,
        replayed = tracing::field::Empty,
    );
    // The control runtime lives for the whole process: it owns the one signal stream, the
    // universe's lock, and every step of the shutdown, so no signal ever falls between phases.
    let control = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            let exit = span.in_scope(|| {
                fail(
                    ServeExit::Input,
                    Cause::StartFailed,
                    &format_args!("runtime: {e}"),
                )
            });
            end(span, telemetry, exit, None, None)
        }
    };
    let version = api::version_body(telemetry.version());
    let mut signals = match control.block_on(async { Signals::new() }) {
        Ok(signals) => signals,
        Err(e) => {
            let exit = span.in_scope(|| {
                fail(
                    ServeExit::Input,
                    Cause::StartFailed,
                    &format_args!("signal handlers: {e}"),
                )
            });
            end(span, telemetry, exit, None, None)
        }
    };
    let fence = WriteFence::new();
    let exit =
        control.block_on(serve(args, version, &mut signals, &fence).instrument(span.clone()));
    end(span, telemetry, exit, Some(&control), Some(&mut signals))
}

/// The end of every `serve`: report the trace, close the `serve` span, flush within the bound (or
/// until a signal), exit with `exit`'s code.
fn end(
    span: tracing::Span,
    telemetry: &voidforge_telemetry::Telemetry,
    exit: ServeExit,
    control: Option<&tokio::runtime::Runtime>,
    signals: Option<&mut Signals>,
) -> ! {
    let decided = LOCK_LOST_AT.get().copied().unwrap_or_else(Instant::now);
    let deadline = decided + EXIT_BOUND;
    if let Some(trace_id) = voidforge_telemetry::trace_id(&span) {
        eprintln!("trace_id={trace_id}");
    }
    // The last handle: `serve` ends here, before the flush, so the flush carries it.
    drop(span);
    let code = exit as i32;
    if telemetry.exports() {
        let left = deadline.saturating_duration_since(Instant::now());
        eprintln!(
            "voidforge-server serve: flushing telemetry before exit {code} (at most {} ms)",
            left.as_millis()
        );
    }
    let flushing = telemetry.flush_for_exit();
    let flushed = match (control, signals) {
        (Some(control), Some(signals)) => control.block_on(async {
            let waiting = tokio::task::spawn_blocking(move || flushing.wait_until(deadline));
            tokio::select! {
                flushed = waiting => flushed.ok(),
                name = signals.next() => {
                    eprintln!("voidforge-server serve: {name} during the telemetry flush: exiting {code} at once");
                    None
                }
            }
        }),
        _ => Some(flushing.wait_until(deadline)),
    };
    match flushed {
        Some(voidforge_telemetry::Flushed::Failed(error)) => {
            eprintln!(
                "voidforge-server: ERROR: {error}; the exit code still reports the command (D-064)"
            );
        }
        Some(voidforge_telemetry::Flushed::TimedOut) => eprintln!(
            "voidforge-server serve: telemetry not delivered within {} s; exiting {code}",
            EXIT_BOUND.as_secs()
        ),
        Some(voidforge_telemetry::Flushed::Delivered) | None => {}
    }
    std::process::exit(code)
}

/// The server's runtime: the API, its connections and the key refresher. Shutting it down drops
/// every connection the drain cut off, with the host handle its request holds. Dropping it shuts it
/// down in the background, which is allowed from async code, so no exit path blocks or panics.
struct ServerRuntime(Option<tokio::runtime::Runtime>);

impl ServerRuntime {
    fn handle(&self) -> tokio::runtime::Handle {
        self.0.as_ref().expect("running").handle().clone()
    }
}

impl Drop for ServerRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// What the server runtime hands back once it serves.
struct Started {
    task: HostTask,
    /// The one handle `serve` keeps, to notice the host stopping; dropped before the drain.
    watch: HostHandle,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    drain: tokio::sync::oneshot::Sender<()>,
    addr: SocketAddr,
    seq: i64,
}

/// Logs the exit's one line (P7.4, D-079: one event, one line; the evaluation's D1) and returns
/// the exit.
fn fail(exit: ServeExit, cause: Cause, error: &dyn std::fmt::Display) -> ServeExit {
    tracing::error!(
        exit = exit.label(),
        cause = cause.as_str(),
        error = %error,
        "serve stopped"
    );
    exit
}

/// SIGINT or SIGTERM, whichever comes first.
struct Signals {
    interrupt: Signal,
    terminate: Signal,
}

impl Signals {
    fn new() -> std::io::Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
        })
    }

    async fn next(&mut self) -> &'static str {
        tokio::select! {
            _ = self.interrupt.recv() => "SIGINT",
            _ = self.terminate.recv() => "SIGTERM",
        }
    }
}

/// A second signal: stop at once, with exit 6.
fn second_signal(name: &str, during: &str) -> ServeExit {
    fail(
        ServeExit::Unclean,
        Cause::SecondSignal,
        &format_args!(
            "a second {name} {during}: stopping without waiting; recovery replays the log from the last snapshot"
        ),
    )
}

/// A signal before serving (R1-G4, D-065): the host never started, so nothing was written; exit 0.
fn stopped_before_serving(name: &str, phase: &'static str) -> ServeExit {
    tracing::info!(
        signal = name,
        phase,
        "stopped before serving; nothing was written"
    );
    ServeExit::Clean
}

/// The universe's lock, watched: a task on the control runtime that holds it and ends only once it
/// is lost (I6, D-065). Dropped without [`Held::release`], the task keeps running, so the
/// connection, and the lock, stay until the process ends: on those paths the host may still be
/// running, and no other serve may take the universe while it can append.
///
/// A spawned task, not a future polled inside `serve` (G7.1, D-078): sqlx wraps each query in the
/// span current when it starts, so a watch polled inside `serve` held a clone of it in the query
/// left in flight, and `serve` was never exported. A task is polled outside every span.
struct Held(Option<tokio::task::JoinHandle<LockLoss>>);

impl Held {
    /// Starts watching `lock`. Call it on the control runtime.
    fn new(lock: UniverseLock) -> Self {
        Self(Some(tokio::spawn(watch_lock(lock))))
    }

    /// Resolves once the lock is lost, with why.
    async fn lost(&mut self) -> LockLoss {
        match self.0.as_mut() {
            Some(watch) => watch.await.unwrap_or_else(|e| LockLoss {
                cause: Cause::LockLost,
                error: format!("the universe's lock watch ended: {e}"),
                elapsed: None,
            }),
            None => std::future::pending().await,
        }
    }

    /// Releases the lock: only once the host is known to have stopped. The connection closes when
    /// the runtime drops the aborted task, at the latest when the process exits.
    fn release(mut self) {
        if let Some(watch) = self.0.take() {
            watch.abort();
        }
    }
}

/// How late past [`LOCK_WATCH_BOUND`] the watch's timer may fire and still count as on time
/// (G2.5, D-079). A running runtime fires it within milliseconds; a paused process, or a runtime
/// blocked by a call, fires it late by about the pause.
pub const LATE_MARGIN: Duration = Duration::from_secs(1);

/// How a watch that ran past its bound is read (G2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watched {
    /// The timer fired on time: Postgres didn't answer.
    OnTime,
    /// The timer fired late by `late`: the watch wasn't polled, so the process was paused or its
    /// runtime blocked. What Postgres did in that time is unknown.
    Late {
        /// How far past the bound (elapsed minus the bound; the margin only decides lateness).
        late: Duration,
    },
}

/// Reads a watch that took from `started` to `ended` against `bound`, by the timer's lateness,
/// never by the total: a 6 s pause and a silent Postgres both take over 5 s (R1, D-079).
#[must_use]
pub fn watched(started: Instant, ended: Instant, bound: Duration) -> Watched {
    let elapsed = ended.saturating_duration_since(started);
    if elapsed > bound + LATE_MARGIN {
        Watched::Late {
            late: elapsed - bound,
        }
    } else {
        Watched::OnTime
    }
}

/// Why the lock counts as lost: the exit's cause and detail.
#[derive(Debug)]
struct LockLoss {
    cause: Cause,
    error: String,
    /// How long the last watch took, when it timed out.
    elapsed: Option<Duration>,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Watches the lock's connection until it fails or stops answering.
async fn watch_lock(mut lock: UniverseLock) -> LockLoss {
    loop {
        let started = Instant::now();
        let watched_now = tokio::time::timeout(LOCK_WATCH_BOUND, lock.watch(LOCK_WATCH_SECS)).await;
        let ended = Instant::now();
        match watched_now {
            Ok(Ok(())) => {
                // A pause the process survived: on resuming, the buffered answer won the race with
                // the timer. Exit 6 is for the timer; this is only said (R1, accepted as cheap).
                if let Watched::Late { late } = watched(started, ended, LOCK_WATCH_BOUND) {
                    tracing::warn!(
                        late_ms = millis(late),
                        elapsed_ms = millis(ended - started),
                        bound_ms = millis(LOCK_WATCH_BOUND),
                        "the lock watch ran late; the lock still answered"
                    );
                }
            }
            Ok(Err(e)) => {
                return LockLoss {
                    cause: Cause::LockLost,
                    error: format!(
                        "the universe's lock connection failed: {}",
                        voidforge_store::checked::Checked(&e)
                    ),
                    elapsed: None,
                };
            }
            Err(_) => {
                let elapsed = ended - started;
                return match watched(started, ended, LOCK_WATCH_BOUND) {
                    Watched::OnTime => LockLoss {
                        cause: Cause::PostgresSilent,
                        error: format!(
                            "Postgres didn't answer the lock watch within {} s",
                            LOCK_WATCH_BOUND.as_secs()
                        ),
                        elapsed: Some(elapsed),
                    },
                    Watched::Late { late } => LockLoss {
                        cause: Cause::LockWatchLate,
                        error: format!(
                            "the lock watch ran {} ms past its bound: the process was paused, or its runtime blocked",
                            millis(late)
                        ),
                        elapsed: Some(elapsed),
                    },
                };
            }
        }
    }
}

/// The lock is lost (I6, D-065): another serve may hold the universe now, so this process never
/// appends, drains or snapshots again. P7.3 (D-078): the write fence closes first, so no write
/// starts or commits from here; then the ERROR; then a bounded wait for the writes in flight. Only
/// once none is left may the telemetry flush run (exit 6 through [`end`]); otherwise the process
/// exits 6 at once, as before P7.3.
///
/// The cause's line reaches Loki only through that flush: when the fence gives up (a silent
/// Postgres under load usually leaves an append in flight), it is on stderr only (D-079).
fn lock_lost(loss: &LockLoss, fence: &WriteFence) -> ServeExit {
    let _ = LOCK_LOST_AT.set(Instant::now());
    fence.close_now();
    let exit = ServeExit::Unclean;
    match loss.elapsed {
        Some(elapsed) => tracing::error!(
            exit = exit.label(),
            cause = loss.cause.as_str(),
            error = %loss.error,
            elapsed_ms = millis(elapsed),
            bound_ms = millis(LOCK_WATCH_BOUND),
            "serve stopped"
        ),
        None => {
            fail(exit, loss.cause, &loss.error);
        }
    }
    match fence.close(FENCE_BOUND) {
        Closed::Established => {
            tracing::info!("writes fenced: no append or snapshot in flight");
            exit
        }
        Closed::StillInFlight(writes) => {
            // A second line for a second event: the flush the first line counted on is skipped.
            tracing::error!(
                exit = exit.label(),
                outcome = "writes_not_fenced",
                in_flight = writes,
                "writes not fenced within 1 s; exiting without the telemetry flush"
            );
            std::process::exit(exit as i32)
        }
    }
}

/// The whole life of `serve`, on the control runtime.
async fn serve(
    args: &ServeArgs,
    version: axum::body::Bytes,
    signals: &mut Signals,
    fence: &Arc<WriteFence>,
) -> ServeExit {
    // `signals` came first: one that arrives while starting is handled once serving starts.
    let auth = match args.auth.config() {
        Ok(auth) => auth,
        Err(e) => return fail(ServeExit::Usage, Cause::Usage, &e),
    };
    if let Err(e) = crate::dex::check_address(&args.dex_grpc) {
        return fail(ServeExit::Usage, Cause::Usage, &e);
    }
    // A weak invite refuses to start (the lead's ruling, D-073); unset is a valid "closed".
    let invite = match args
        .register_invite
        .as_deref()
        .map(crate::register::Invite::new)
        .transpose()
    {
        Ok(invite) => invite,
        Err(e) => return fail(ServeExit::Usage, Cause::Usage, &e),
    };
    let registration = Registration {
        invite,
        per_minute: args.register_per_minute,
        burst: args.register_burst,
    };
    let rules = match voidforge_rules::load(&args.rules) {
        Ok(set) => set.rules,
        Err(e) => {
            return fail(ServeExit::Input, Cause::Rules, &format_args!("{e}"));
        }
    };
    // The wire's types are closed until slice 72 PR 3: a set with ids it can't carry is refused
    // here, naming the first, before the database is touched (D-091).
    if let Err(e) = crate::rules_view::representable(&rules) {
        return fail(ServeExit::Input, Cause::Rules, &format_args!("{e}"));
    }
    let url = args.database_url.as_str();
    // sqlx ignores a key it doesn't know with a line that quotes its value, which the logs drop
    // (P7.6c, D-083); this names the key alone.
    for key in voidforge_store::unrecognized_url_keys(url) {
        tracing::warn!(
            key = %key,
            "--database-url has a parameter the database driver does not recognise: it is ignored"
        );
    }
    // Opening, locking and recovering are each selected against the signals (R1-G4, D-065).
    let opened = tokio::select! {
        opened = voidforge_store::open_universe(url) => opened,
        name = signals.next() => return stopped_before_serving(name, "opening"),
    };
    let epoch = match opened {
        Ok(epoch) => epoch,
        Err(e @ (OpenError::NoUniverse | OpenError::NoEpoch | OpenError::EpochOutOfRange(_))) => {
            return fail(ServeExit::Refused, Cause::NoUniverse, &e);
        }
        // The URL holds a password: the error never echoes it.
        Err(OpenError::Url) => {
            return fail(
                ServeExit::Input,
                Cause::DatabaseUrl,
                &"--database-url is not a Postgres URL",
            );
        }
        Err(other) => return fail(ServeExit::Input, Cause::Database, &other),
    };
    // One serve per universe, before recovering or binding (QA's I4). Held, and watched, until the
    // host is known to have stopped, or else until the process ends (I6, D-065).
    let locked = tokio::select! {
        locked = voidforge_store::lock_universe(url) => locked,
        name = signals.next() => return stopped_before_serving(name, "locking"),
    };
    let mut held = match locked {
        Ok(lock) => Held::new(lock),
        Err(e @ LockError::Held) => return fail(ServeExit::Refused, Cause::LockHeld, &e),
        Err(LockError::Url) => {
            return fail(
                ServeExit::Input,
                Cause::DatabaseUrl,
                &"--database-url is not a Postgres URL",
            );
        }
        Err(e) => return fail(ServeExit::Input, Cause::Database, &e),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => ServerRuntime(Some(runtime)),
        Err(e) => {
            return fail(
                ServeExit::Input,
                Cause::StartFailed,
                &format_args!("runtime: {e}"),
            );
        }
    };
    // Recovery only reads (D-038). A signal during it aborts it: the host never starts.
    // Recovery and start keep `serve` as their parent on the server runtime (G7.1).
    let mut recovering = runtime
        .handle()
        .spawn(recover_universe(url.to_owned(), rules).instrument(tracing::Span::current()));
    let (rules, recovered) = tokio::select! {
        recovered = &mut recovering => match recovered {
            Ok(Ok(recovered)) => recovered,
            Ok(Err(exit)) => return exit,
            Err(e) => return fail(ServeExit::Input, Cause::StartFailed, &format_args!("recovering: the task {}", crate::panics::joined(&e))),
        },
        name = signals.next() => {
            recovering.abort();
            return stopped_before_serving(name, "recovering");
        }
        loss = held.lost() => {
            recovering.abort();
            return lock_lost(&loss, fence);
        }
    };
    // The verifier's copy of the rules (P7.6e, D-085): it replays with the host's own.
    let verify_rules = rules.clone();
    // From here the host runs. A signal while it starts and the listener binds is remembered by
    // the stream and taken at the select after `ready:`: the clean shutdown, with its snapshot.
    let mut start = runtime.handle().spawn(
        start(
            url.to_owned(),
            args.bind,
            rules,
            recovered,
            auth,
            epoch,
            Duration::from_secs(args.leaderboard_secs),
            args.accounts_connections,
            args.limits(),
            args.dex_grpc.clone(),
            registration,
            version,
            fence.clone(),
        )
        .instrument(tracing::Span::current()),
    );
    // Selected against the lock too (D-078): the host may already run inside `start`.
    let started = tokio::select! {
        started = &mut start => started,
        loss = held.lost() => {
            start.abort();
            // Kept until the exit: the host, behind the fence, and the API with it.
            std::mem::forget(runtime);
            return lock_lost(&loss, fence);
        }
    };
    let Started {
        task,
        mut watch,
        mut server,
        drain,
        addr,
        seq,
    } = match started {
        Ok(Ok(started)) => started,
        Ok(Err(exit)) => return exit,
        Err(e) => {
            return fail(
                ServeExit::Input,
                Cause::StartFailed,
                &format_args!("starting: the task {}", crate::panics::joined(&e)),
            );
        }
    };
    let epoch_text = api::time::timestamp(epoch, 0)
        .ok()
        .and_then(|t| serde_json::to_value(t).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| epoch.to_string());
    tracing::info!(%addr, seq, "serving");
    println!("ready: listening on {addr}, epoch {epoch_text}, seq {seq}");
    let _ = std::io::stdout().flush();
    // serve's verifier (P7.6e, D-085): its own read-only connection, a blocking thread, its own
    // root spans. Dropped (cancelled) before the drain, and on every early return.
    let verifier = crate::verifier::start(
        &runtime.handle(),
        url,
        verify_rules,
        Duration::from_secs(args.verify_every_secs),
    );

    let stop = tokio::select! {
        name = signals.next() => Stop::Signal(name),
        () = host_stopped(&mut watch) => Stop::HostStopped,
        _ = &mut server => Stop::ServerEnded,
        loss = held.lost() => {
            // The API stays up until the exit (the lead's Q-C, D-078): reads answer from memory,
            // a writing request meets the gate (`api::fenced`, 503), and a first sight's account
            // the fenced account store. Dropping the drain's sender would start the graceful
            // shutdown, so it is kept too.
            std::mem::forget(drain);
            std::mem::forget(runtime);
            return lock_lost(&loss, fence);
        }
    };
    drop(watch);
    // The verifier stops first: no run starts, and one in flight ends within a record (A1).
    drop(verifier);
    match stop {
        Stop::Signal(name) => {
            tracing::info!(signal = name, drain_secs = args.drain_secs, "shutting down");
        }
        Stop::HostStopped => {
            tracing::error!("the host stopped on its own; shutting down so a restart recovers");
        }
        Stop::ServerEnded => tracing::error!("the server ended on its own; shutting down"),
    }
    // 1. Drain.
    let _ = drain.send(());
    let drain_for = Duration::from_secs(args.drain_secs);
    let drained = tokio::select! {
        ended = tokio::time::timeout(drain_for, &mut server) => ended.is_ok(),
        name = signals.next() => return second_signal(name, "while draining"),
        loss = held.lost() => return lock_lost(&loss, fence),
    };
    if !drained {
        tracing::error!(
            drain_secs = args.drain_secs,
            "requests were still in flight when the drain ended; cutting them off"
        );
    }
    // 2. The server runtime goes, and with it every connection and its host handle.
    drop(server);
    drop(runtime);
    // 3. The host stops once the last handle is gone, and writes its snapshot. Until it is joined,
    // the lock stays held whatever happens (I6, D-065).
    let mut held_until_exit = true;
    let joined = tokio::task::spawn_blocking(move || task.join());
    let stopped = tokio::select! {
        joined = tokio::time::timeout(JOIN_BOUND, joined) => match joined {
            Err(_) => fail(
                ServeExit::Unclean,
                Cause::HostFailed,
                &"the host did not stop within 10 s: something still holds a host handle",
            ),
            Ok(Err(e)) => fail(ServeExit::Unclean, Cause::HostFailed, &format_args!("the host thread {}", crate::panics::joined(&e))),
            Ok(Ok(Err(fatal))) => {
                // The host's thread has ended, even though its shutdown failed.
                held_until_exit = false;
                fail(ServeExit::Unclean, Cause::HostFailed, &format_args!("the host stopped: {fatal}"))
            }
            Ok(Ok(Ok(()))) => {
                held_until_exit = false;
                ServeExit::Clean
            }
        },
        name = signals.next() => return second_signal(name, "while the host stops"),
        loss = held.lost() => return lock_lost(&loss, fence),
    };
    // 4. Postgres says whether the final snapshot is durable.
    let stopped = match stopped {
        ServeExit::Clean => tokio::select! {
            exit = tokio::time::timeout(CHECK_BOUND, snapshot_at_head(url)) => exit.unwrap_or_else(|_| {
                fail(ServeExit::Unclean, Cause::UncleanStop, &"the final snapshot check did not finish within 5 s")
            }),
            name = signals.next() => return second_signal(name, "while checking the snapshot"),
            loss = held.lost() => return lock_lost(&loss, fence),
        },
        exit => exit,
    };
    // The host's thread is gone, so the lock may go now. Otherwise it stays until the process ends.
    if !held_until_exit {
        held.release();
    }
    match (stop, drained, stopped) {
        (Stop::Signal(_), true, ServeExit::Clean) => {
            tracing::info!("stopped cleanly; the final snapshot is at the log head");
            ServeExit::Clean
        }
        (_, _, ServeExit::Clean) => {
            let why = match stop {
                Stop::HostStopped => "the host stopped on its own",
                Stop::ServerEnded => "the server ended on its own",
                Stop::Signal(_) => "requests were still in flight when the drain ended",
            };
            fail(
                ServeExit::Unclean,
                Cause::UncleanStop,
                &format_args!("stopped uncleanly: {why}"),
            )
        }
        (_, _, exit) => exit,
    }
}

/// On the server runtime: recovers the universe (D-038). It only reads, so `serve` can abort it
/// on a signal (R1-G4, D-065).
async fn recover_universe(url: String, rules: Rules) -> Result<(Rules, Recovered), ServeExit> {
    let build = EngineBuild::new(ENGINE_BUILD)
        .map_err(|e| fail(ServeExit::Input, Cause::StartFailed, &e))?;
    let mut log =
        PgLog::lazy_url(&url).map_err(|e| fail(ServeExit::Input, Cause::DatabaseUrl, &e))?;
    let recovered = voidforge_host::recover(&mut log, &rules, &build)
        .await
        .map_err(|e| match e {
            // A pin refusal: other rules than the universe's, or a universe from before the
            // catalog (D-091). Their text is numbers and hex hashes only (D-086).
            RecoverError::Snapshot {
                error:
                    SnapshotError::RulesMismatch { .. }
                    | SnapshotError::RulesChanged { .. }
                    | SnapshotError::PredatesCatalog { .. },
                ..
            }
            | RecoverError::Replay(ReplayError::RulesMismatch { .. }) => fail(
                ServeExit::Refused,
                Cause::RecoveryRefused,
                &format_args!("recovery: {}", e.telemetry()),
            ),
            RecoverError::NoSnapshot => {
                fail(ServeExit::Refused, Cause::RecoveryRefused, &e.telemetry())
            }
            // Never the error's own text: a corrupt row or header can hold any text (the Phase 7
            // gate, R2's HIGH; D-086).
            other => fail(
                ServeExit::Input,
                Cause::RecoveryFailed,
                &format_args!("recovery failed: {}", other.telemetry()),
            ),
        })?;
    drop(log);
    // Records past the newest snapshot: the last stop wrote no snapshot at its head (a crash, a
    // SIGKILL, an exit 6), or the database was restored from a backup taken while serve ran
    // (D-067). Either way recovery replayed them (G1.2, D-079).
    let replayed = recovered.last_seq.saturating_sub(recovered.snapshot_seq);
    let serve = tracing::Span::current();
    serve.record("snapshot_seq", recovered.snapshot_seq);
    serve.record("last_seq", recovered.last_seq);
    serve.record("replayed", replayed);
    if replayed > 0 {
        tracing::warn!(
            outcome = "replayed_tail",
            snapshot_seq = recovered.snapshot_seq,
            last_seq = recovered.last_seq,
            replayed,
            "recovery replayed records past the newest snapshot; the last stop wrote none"
        );
    }
    tracing::info!(
        build = ENGINE_BUILD,
        rules_version = rules.version,
        snapshot_seq = recovered.snapshot_seq,
        last_seq = recovered.last_seq,
        "recovered the universe"
    );
    Ok((rules, recovered))
}

/// On the server runtime: starts the host over the recovered universe, the key refresher and the
/// API.
#[expect(
    clippy::too_many_arguments,
    reason = "the recovered universe joined serve's settings when recovery became abortable (D-065)"
)]
async fn start(
    url: String,
    bind: SocketAddr,
    rules: Rules,
    recovered: Recovered,
    auth: crate::auth::AuthConfig,
    epoch: i64,
    leaderboard_every: Duration,
    accounts_connections: u32,
    limits: Limits,
    dex_grpc: String,
    registration: Registration,
    version: axum::body::Bytes,
    fence: Arc<WriteFence>,
) -> Result<Started, ServeExit> {
    let build = EngineBuild::new(ENGINE_BUILD)
        .map_err(|e| fail(ServeExit::Input, Cause::StartFailed, &e))?;
    tracing::info!(
        epoch_unix_ms = epoch,
        rules_version = rules.version,
        rules_hash = %voidforge_store::snapshot::hex(&rules.hash),
        "starting the host"
    );
    // `GET /rules` answers the rules just verified against the universe, built once (D-058).
    // `representable` passed at the start, so this can't refuse (D-091).
    let rules_body = crate::rules_view::body(&rules)
        .map_err(|e| fail(ServeExit::Input, Cause::StartFailed, &e))?;
    let store_url = url.clone();
    // One fence for every write to the universe (D-078): the host's log, a new account, and the
    // API's gate on writing requests.
    let (accounts_fence, gate, board_fence) = (fence.clone(), fence.clone(), fence.clone());
    let config = HostConfig::new(epoch, build);
    // Our own slow-call lines (P7.4's D5 and D6, D-079): the host's calls and the account lookup.
    let slow = crate::slow::observe();
    let host_slow = slow.clone();
    // `spawn` waits for the host to start: a blocking wait, kept off the async workers.
    let (host, task) = tokio::task::block_in_place(|| {
        voidforge_host::spawn(
            recovered.world,
            rules,
            // The URL parsed above, so this can't fail.
            // Every write the host makes passes the fence (D-078).
            move || {
                PgLog::lazy_url(&store_url)
                    .expect("the URL is a Postgres URL")
                    .metered(PoolName::Log)
                    .fenced(fence)
                    .observed(host_slow)
            },
            SystemClock,
            config,
        )
    })
    .map_err(|e| {
        fail(
            ServeExit::Input,
            Cause::StartFailed,
            &format_args!("the host could not start: {e}"),
        )
    })?;
    let accounts = PgAccounts::lazy_url_with(&url, accounts_connections)
        .expect("the URL is a Postgres URL")
        .metered()
        .fenced(accounts_fence)
        .observed(slow);
    let verifier = Arc::new(TokenVerifier::new(auth.clone()).map_err(|e| {
        fail(
            ServeExit::Input,
            Cause::StartFailed,
            &format_args!("token checks: {e}"),
        )
    })?);
    tokio::spawn(verifier.clone().refresh_forever());
    tracing::info!(
        issuer = %auth.issuer,
        "dex's keys load in the background; until they do, token checks answer 503"
    );
    // The dex client (P6.2, D-072) for P6.3's registration: built here, on the server runtime,
    // without connecting.
    let dex = crate::dex::DexClient::new(&dex_grpc)
        .map_err(|e| fail(ServeExit::Usage, Cause::Usage, &e))?;
    if registration.invite.is_none() {
        tracing::info!("registration is closed: no invite configured");
    }
    tracing::info!(
        per_minute = registration.per_minute,
        burst = registration.burst,
        "the global registration cap"
    );
    let registrar = Arc::new(crate::register::for_serve(
        registration.invite,
        crate::register::Cap::new(
            registration.per_minute,
            registration.burst,
            Arc::new(Instant::now),
        ),
        auth.issuer.clone(),
        PgUsernames::lazy_url(&url)
            .expect("the URL is a Postgres URL")
            .metered(),
        dex,
    ));
    let watch = host.clone();
    let seq = host.read().seq;
    let now_unix_ms: Arc<dyn Fn() -> i64 + Send + Sync> = Arc::new(|| SystemClock.now_unix_ms());
    // The leaderboard (P3.5, D-051): its first build runs before `ready:`, so the board exists
    // from the first request; a failure there is loud, and the job retries every second. The job
    // runs on this runtime, so the shutdown drops it, and its host handle, with the connections.
    let (publish, board) = leaderboard::channel();
    let mut board_host = host.clone();
    match leaderboard::build_now(&mut board_host, now_unix_ms.as_ref(), epoch).await {
        Ok(built) => {
            publish.send_replace(Some(Arc::new(built)));
        }
        Err(error) => tracing::error!(
            %error,
            "the first leaderboard build failed; /leaderboard answers 503 until a build succeeds"
        ),
    }
    tokio::spawn(leaderboard::run(
        board_host,
        now_unix_ms.clone(),
        epoch,
        leaderboard_every,
        publish,
        board_fence,
    ));
    let state = AppState {
        verifier,
        players: Arc::new(Players::new(accounts, host.clone())),
        host,
        now_unix_ms,
        epoch_unix_ms: epoch,
        leaderboard: board,
        limiter: Arc::new(Limiter::new(limits, Arc::new(Instant::now))),
        rules: rules_body,
        registrar,
        version,
    };
    tracing::info!(
        read_rate = limits.read.per_sec,
        read_burst = limits.read.burst,
        write_rate = limits.write.per_sec,
        write_burst = limits.write.burst,
        "each player's rate limits"
    );
    let listener = tokio::net::TcpListener::bind(bind).await.map_err(|e| {
        fail(
            ServeExit::Input,
            Cause::BindFailed,
            &format_args!("bind {bind}: {e}"),
        )
    })?;
    let addr = listener.local_addr().map_err(|e| {
        fail(
            ServeExit::Input,
            Cause::BindFailed,
            &format_args!("bind {bind}: {e}"),
        )
    })?;
    // Bound: connections queue from here, so reads are served from here. World behind counts
    // from now; start-up before it (the catch-up, the leaderboard's first build) is not behind
    // (D-082, RULING-3).
    watch.serving();
    let (drain, drain_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            api::metered(api::fenced(api::router(state), gate)),
        )
        .with_graceful_shutdown(async {
            let _ = drain_rx.await;
        })
        .await
    });
    Ok(Started {
        task,
        watch,
        server,
        drain,
        addr,
        seq,
    })
}

/// Resolves once the host has stopped: its read model can't change any more.
async fn host_stopped(handle: &mut HostHandle) {
    while handle.changed().await.is_ok() {}
}

/// Whether the newest snapshot in Postgres is at the log head.
async fn snapshot_at_head(url: &str) -> ServeExit {
    let Ok(mut log) = PgLog::lazy_url(url) else {
        return fail(
            ServeExit::Unclean,
            Cause::UncleanStop,
            &"--database-url is not a Postgres URL",
        );
    };
    let snapshot = match log.latest_snapshot(None).await {
        Ok(row) => row.map(|r| r.seq),
        Err(e) => {
            return fail(
                ServeExit::Unclean,
                Cause::UncleanStop,
                &format_args!("reading the snapshots: {e}"),
            );
        }
    };
    let head = match log.last().await {
        Ok(last) => last.map_or(0, |(seq, _)| seq),
        Err(e) => {
            return fail(
                ServeExit::Unclean,
                Cause::UncleanStop,
                &format_args!("reading the log head: {e}"),
            );
        }
    };
    if snapshot == Some(head) {
        tracing::info!(seq = head, "the final snapshot is at the log head");
        ServeExit::Clean
    } else {
        fail(
            ServeExit::Unclean,
            Cause::UncleanStop,
            &format_args!(
                "the newest snapshot ({}) is not at the log head ({head}); recovery replays the tail",
                snapshot.map_or_else(|| "none".to_owned(), |s| s.to_string())
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        serve: ServeArgs,
    }

    fn parse(extra: &[&str]) -> Result<ServeArgs, clap::Error> {
        let base = [
            "serve",
            "--database-url",
            "postgres://x/y",
            "--rules",
            "r.toml",
        ];
        let base = base.iter().chain(["--issuer", "http://dex/dex"].iter());
        Cli::try_parse_from(base.chain(extra.iter())).map(|c| c.serve)
    }

    /// The rate-limit flags (D-054): the advisor's defaults, each flag landing in its own budget,
    /// and the ranges inclusive at both ends.
    #[test]
    fn the_rate_limit_flags() {
        assert_eq!(parse(&[]).unwrap().limits(), Limits::DEFAULT);
        let set = parse(&[
            "--read-rate",
            "3",
            "--read-burst",
            "4",
            "--write-rate",
            "5",
            "--write-burst",
            "6",
        ])
        .unwrap()
        .limits();
        let budget = |per_sec, burst| Budget { per_sec, burst };
        assert_eq!(
            set,
            Limits {
                read: budget(3, 4),
                write: budget(5, 6)
            }
        );
        for (flag, max) in [
            ("--read-rate", 1_000),
            ("--write-rate", 1_000),
            ("--read-burst", 10_000),
            ("--write-burst", 10_000),
        ] {
            for ok in [1, max] {
                assert!(parse(&[flag, &ok.to_string()]).is_ok(), "{flag} {ok}");
            }
            for bad in [0, max + 1] {
                assert!(parse(&[flag, &bad.to_string()]).is_err(), "{flag} {bad}");
            }
        }
    }

    /// The accounts pool's size (P7.6c, D-083): sqlx's default unless set, 1 to 100 inclusive.
    #[test]
    fn the_accounts_connections_flag() {
        assert_eq!(parse(&[]).unwrap().accounts_connections, 10);
        for ok in [1, MAX_ACCOUNTS_CONNECTIONS] {
            let set = parse(&["--accounts-connections", &ok.to_string()]).unwrap();
            assert_eq!(set.accounts_connections, ok);
        }
        for bad in [0, MAX_ACCOUNTS_CONNECTIONS + 1] {
            assert!(parse(&["--accounts-connections", &bad.to_string()]).is_err());
        }
    }

    /// The verifier's period (P7.6e, D-085): 60 s unless set, 0 (off) or 10 s to a day inclusive;
    /// anything else is a usage error (exit 2).
    #[test]
    fn the_verify_every_secs_flag() {
        use crate::verifier::{
            DEFAULT_VERIFY_EVERY_SECS, MAX_VERIFY_EVERY_SECS, MIN_VERIFY_EVERY_SECS,
        };
        assert_eq!(
            parse(&[]).unwrap().verify_every_secs,
            DEFAULT_VERIFY_EVERY_SECS
        );
        assert_eq!(DEFAULT_VERIFY_EVERY_SECS, 60);
        assert_eq!(MIN_VERIFY_EVERY_SECS, 10);
        for ok in [0, MIN_VERIFY_EVERY_SECS, 60, MAX_VERIFY_EVERY_SECS] {
            let set = parse(&["--verify-every-secs", &ok.to_string()]).unwrap();
            assert_eq!(set.verify_every_secs, ok);
        }
        for bad in [1, MIN_VERIFY_EVERY_SECS - 1, MAX_VERIFY_EVERY_SECS + 1] {
            let err = parse(&["--verify-every-secs", &bad.to_string()]).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad}");
        }
        for bad in ["-1", "ten", ""] {
            assert!(parse(&["--verify-every-secs", bad]).is_err(), "{bad:?}");
        }
    }

    /// G2.5 (R1, D-079): the watch is read by its timer's lateness at the edges, never by the
    /// total: a 6 s pause from 0.5 s in takes 6.5 s, and so might a slow-then-silent Postgres
    /// counted by total; only lateness tells them apart.
    #[test]
    fn a_watch_is_read_by_its_timer_s_lateness() {
        let started = Instant::now();
        let at = |ms: u64| started + Duration::from_millis(ms);
        let bound = LOCK_WATCH_BOUND;
        assert_eq!(
            watched(started, at(5_000), bound),
            Watched::OnTime,
            "on time"
        );
        assert_eq!(
            watched(started, at(6_000), bound),
            Watched::OnTime,
            "at the margin"
        );
        assert_eq!(
            watched(started, at(6_001), bound),
            Watched::Late {
                late: Duration::from_millis(1_001)
            },
            "past the margin"
        );
        // A 6 s pause from 0.5 s in: the timer fires at 6.5 s.
        assert_eq!(
            watched(started, at(6_500), bound),
            Watched::Late {
                late: Duration::from_millis(1_500)
            }
        );
        // An answer within the bound is never late.
        assert_eq!(watched(started, at(2_000), bound), Watched::OnTime);
        // A 30 s SIGSTOP (s2 (b)).
        assert_eq!(
            watched(started, at(30_000), bound),
            Watched::Late {
                late: Duration::from_secs(25)
            }
        );
    }

    /// Every cause has its own snake_case label (the RUNBOOK's table and D-079 list them).
    #[test]
    fn every_cause_has_its_own_label() {
        let all = [
            Cause::Usage,
            Cause::Rules,
            Cause::NoUniverse,
            Cause::DatabaseUrl,
            Cause::Database,
            Cause::LockHeld,
            Cause::RecoveryRefused,
            Cause::RecoveryFailed,
            Cause::StartFailed,
            Cause::BindFailed,
            Cause::LockLost,
            Cause::LockWatchLate,
            Cause::PostgresSilent,
            Cause::SecondSignal,
            Cause::HostFailed,
            Cause::UncleanStop,
        ];
        let labels: std::collections::BTreeSet<&str> = all.iter().map(|c| c.as_str()).collect();
        assert_eq!(labels.len(), all.len());
        assert!(
            labels
                .iter()
                .all(|l| l.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        );
        assert_eq!(
            fail(ServeExit::Input, Cause::StartFailed, &"runtime: x"),
            ServeExit::Input
        );
    }
}
