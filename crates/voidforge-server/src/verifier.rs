//! serve's verifier (Technical Plan P7.6e; G7.2, G7.3; decision log D-085): serve, the one process
//! that is both its log's build and long-lived, replays its own log in the background, one interval
//! between two snapshots per period, and reports the verdict as metrics and a `replay` span.
//!
//! - **What a run verifies:** the closed interval `(k, k1]` between consecutive snapshots: snapshot
//!   k decoded, every record after it replayed through the same function as recovery and
//!   `voidforge-replay` ([`verify::load`] and [`verify::check_until`]), and k1's state hash. Only
//!   intervals whose every record is this build's are verifiable: replay never crosses builds
//!   (D-038), so another build's interval is **skipped**, never run and never REFUSED (A3).
//! - **Order:** after each new snapshot the newest verifiable interval goes first (the one behind
//!   the newest snapshot, which recovery never reads: s7 `old`), then the rest, oldest first,
//!   cycling.
//! - **Never the host's time (A0):** a pool of its own ([`replay_pool`]: one read-only connection,
//!   open only while a run reads), never the host's `log` pool or the lock's connection. Each
//!   interval is read in one `REPEATABLE READ, READ ONLY` transaction ([`ReadSnapshot`], A6),
//!   which ends before the replay, and the replay runs on a blocking thread, never a runtime worker.
//! - **Never the exits (A1):** [`Verifier`]'s drop cancels it, and serve drops it before the drain;
//!   the blocking replay asks between records and ends within one. Each run is its own root span.
//! - **Report only (A2):** a finding never changes what serve does. The verdict is sticky for the
//!   process's life: `diverged` and `refused` stay, an error never overwrites a verdict, and a
//!   later verified interval never clears one (§1). Nothing is persisted (A4).
//! - **Never values (D-047):** spans, metrics and lines carry seq, kind (a closed list), the
//!   interval's seqs and closed results only, never expected/found or an error's text.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tracing::Instrument as _;
use voidforge_host::Rules;
use voidforge_store::log::{ReadSnapshot, replay_pool};
use voidforge_store::pool::Pool;
use voidforge_store::snapshot::EngineBuild;
use voidforge_store::verify::{self, Outcome};
use voidforge_telemetry::KeyValue;
use voidforge_telemetry::metrics::{Counter, ObservableGauge};

/// `--verify-every-secs`'s default: one interval a minute.
pub const DEFAULT_VERIFY_EVERY_SECS: u64 = 60;
/// `--verify-every-secs`'s smallest value but 0: one interval every 10 s at most bounds the
/// verifier's load on Postgres and the host (slice 71's §9 measurements).
pub const MIN_VERIFY_EVERY_SECS: u64 = 10;
/// `--verify-every-secs`'s largest value: a day. 0 turns the verifier off.
pub const MAX_VERIFY_EVERY_SECS: u64 = 86_400;

/// Parses `--verify-every-secs`: 0 (off), or 10 to 86,400.
///
/// # Errors
/// Anything else, as text for clap's usage error (exit 2).
pub fn parse_period(text: &str) -> Result<u64, String> {
    let secs: u64 = text
        .parse()
        .map_err(|_| format!("{text:?} is not a whole number of seconds"))?;
    if secs == 0 || (MIN_VERIFY_EVERY_SECS..=MAX_VERIFY_EVERY_SECS).contains(&secs) {
        Ok(secs)
    } else {
        Err(format!(
            "{secs} is outside 0 (off) or {MIN_VERIFY_EVERY_SECS} to {MAX_VERIFY_EVERY_SECS}"
        ))
    }
}
/// Each statement of a run's read.
const STATEMENT_TIMEOUT: Duration = Duration::from_secs(30);
/// A run's whole read: past it, the run is `error` (`timeout`).
const READ_DEADLINE: Duration = Duration::from_secs(25);
/// A run's replay: past it, the run is `error` (`timeout`).
const CHECK_DEADLINE: Duration = Duration::from_secs(60);

/// Every run's result: the `result` label's closed list, each born at 0 (D-081).
pub const RESULTS: [&str; 5] = ["verified", "diverged", "refused", "error", "none"];

/// The sticky verdict, as `voidforge.replay.verdict` exports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum Verdict {
    /// Nothing verified yet (or the verifier is off).
    None = 0,
    /// Every interval verified so far verified.
    Verified = 1,
    /// An interval diverged.
    Diverged = 2,
    /// An interval was refused: a record the classification called this build's wasn't.
    Refused = 3,
}

impl Verdict {
    /// The verdict after a run with `result`: diverged and refused stick, an error or `none`
    /// changes nothing, and verified replaces only none (§1). Diverged outranks refused, so a
    /// real divergence is never hidden behind an earlier refusal (R1-1, RULING-4).
    #[must_use]
    pub fn after(self, result: &str) -> Self {
        match (self, result) {
            (Self::Diverged, _) => self,
            (_, "diverged") => Self::Diverged,
            (Self::Refused, _) => self,
            (_, "refused") => Self::Refused,
            (Self::None, "verified") => Self::Verified,
            (verdict, _) => verdict,
        }
    }
}

/// What the gauges read, written by the run loop.
#[derive(Debug)]
struct State {
    period_s: i64,
    verdict: AtomicI64,
    /// The sticky finding: its seq and kind.
    finding: Mutex<Option<(i64, &'static str)>>,
    last_attempt_ms: AtomicI64,
    last_success_ms: AtomicI64,
    full_pass_ms: AtomicI64,
    verifiable: AtomicI64,
    other_build: AtomicI64,
    from_seq: AtomicI64,
    to_seq: AtomicI64,
}

const NONE: i64 = i64::MIN;

impl State {
    fn new(period_s: i64) -> Self {
        Self {
            period_s,
            verdict: AtomicI64::new(Verdict::None as i64),
            finding: Mutex::new(None),
            last_attempt_ms: AtomicI64::new(NONE),
            last_success_ms: AtomicI64::new(NONE),
            full_pass_ms: AtomicI64::new(NONE),
            verifiable: AtomicI64::new(NONE),
            other_build: AtomicI64::new(NONE),
            from_seq: AtomicI64::new(NONE),
            to_seq: AtomicI64::new(NONE),
        }
    }

    fn verdict(&self) -> Verdict {
        match self.verdict.load(Ordering::Relaxed) {
            1 => Verdict::Verified,
            2 => Verdict::Diverged,
            3 => Verdict::Refused,
            _ => Verdict::None,
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[allow(clippy::cast_precision_loss)] // Unix ms far below 2^52
fn seconds(ms: i64) -> f64 {
    ms as f64 / 1000.0
}

/// The verifier's instruments. The observable gauges stay registered while this lives.
struct Instruments {
    runs: Counter<u64>,
    _gauges: Vec<ObservableGauge<i64>>,
    _seconds: Vec<ObservableGauge<f64>>,
}

impl Instruments {
    fn new(state: &Arc<State>) -> Self {
        let meter = voidforge_telemetry::meter("voidforge-server");
        let runs = meter
            .u64_counter("voidforge.replay.runs")
            .with_unit("{run}")
            .with_description("serve's verifier runs, by result (P7.6e, D-085)")
            .build();
        // Born at 0 with the process (D-081's guarded birth form counts from here).
        for result in RESULTS {
            runs.add(0, &[KeyValue::new("result", result)]);
        }
        let gauge = |name: &'static str,
                     unit: &'static str,
                     description: &'static str,
                     read: fn(&State) -> Option<i64>| {
            let s = state.clone();
            meter
                .i64_observable_gauge(name)
                .with_unit(unit)
                .with_description(description)
                .with_callback(move |o| {
                    if let Some(v) = read(&s) {
                        o.observe(v, &[]);
                    }
                })
                .build()
        };
        let mut gauges = vec![
            gauge(
                "voidforge.replay.period",
                "s",
                "Seconds between the verifier's runs; 0 when it is off",
                |s| Some(s.period_s),
            ),
            gauge(
                "voidforge.replay.verdict",
                "{verdict}",
                "The sticky verdict: 0 none, 1 verified, 2 diverged, 3 refused",
                |s| Some(s.verdict.load(Ordering::Relaxed)),
            ),
            gauge(
                "voidforge.replay.intervals.verifiable",
                "{interval}",
                "Intervals between snapshots whose records are all this build's",
                |s| some(s.verifiable.load(Ordering::Relaxed)),
            ),
            gauge(
                "voidforge.replay.intervals.other_build",
                "{interval}",
                "Intervals holding another build's records: skipped, never verified",
                |s| some(s.other_build.load(Ordering::Relaxed)),
            ),
            gauge(
                "voidforge.replay.interval.from",
                "{seq}",
                "The last run's interval: its start snapshot's seq",
                |s| some(s.from_seq.load(Ordering::Relaxed)),
            ),
            gauge(
                "voidforge.replay.interval.to",
                "{seq}",
                "The last run's interval: its end snapshot's seq",
                |s| some(s.to_seq.load(Ordering::Relaxed)),
            ),
        ];
        let finding = {
            let s = state.clone();
            meter
                .i64_observable_gauge("voidforge.replay.finding")
                .with_unit("{seq}")
                .with_description("The sticky finding's seq, by kind; absent while there is none")
                .with_callback(move |o| {
                    let found = *s.finding.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some((seq, kind)) = found {
                        o.observe(seq, &[KeyValue::new("kind", kind)]);
                    }
                })
                .build()
        };
        gauges.push(finding);
        let time = |name: &'static str, description: &'static str, read: fn(&State) -> i64| {
            let s = state.clone();
            meter
                .f64_observable_gauge(name)
                .with_unit("s")
                .with_description(description)
                .with_callback(move |o| {
                    let ms = read(&s);
                    if ms != NONE {
                        o.observe(seconds(ms), &[]);
                    }
                })
                .build()
        };
        let times = vec![
            time(
                "voidforge.replay.last_attempt.timestamp",
                "When the verifier's last run ended, whatever its result (Unix seconds)",
                |s| s.last_attempt_ms.load(Ordering::Relaxed),
            ),
            time(
                "voidforge.replay.last_success.timestamp",
                "When the verifier's last verified run ended (Unix seconds)",
                |s| s.last_success_ms.load(Ordering::Relaxed),
            ),
            time(
                "voidforge.replay.full_pass.timestamp",
                "When every verifiable interval had last been verified once (Unix seconds)",
                |s| s.full_pass_ms.load(Ordering::Relaxed),
            ),
        ];
        Self {
            runs,
            _gauges: gauges,
            _seconds: times,
        }
    }
}

fn some(v: i64) -> Option<i64> {
    (v != NONE).then_some(v)
}

/// Which interval a run takes, and when a full pass ended (A5).
#[derive(Debug, Default)]
struct Rotation {
    /// Every closed interval classified so far: start → (end, records of another build).
    known: BTreeMap<i64, (i64, i64)>,
    /// The newest verifiable interval's start that a run has already taken.
    newest_taken: Option<i64>,
    /// The next interval of the oldest-first cycle, by start seq.
    next: Option<i64>,
    /// Whether every interval of this cycle so far verified.
    clean: bool,
}

/// Which kind of pick a run made: the newest interval, or the cycle's next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    /// The newest verifiable interval, new since the last run: outside the cycle.
    Newest,
    /// The oldest-first cycle's next interval; `closes` when it is the cycle's last.
    Cycle { opens: bool, closes: bool },
}

impl Rotation {
    /// Records newly classified intervals.
    fn add(&mut self, intervals: &[(i64, i64, i64)]) {
        for &(start, end, other) in intervals {
            self.known.insert(start, (end, other));
        }
    }

    /// Where the next classification read starts: after the newest known interval.
    fn classify_from(&self) -> i64 {
        self.known
            .keys()
            .next_back()
            .map_or(0, |s| s.saturating_add(1))
    }

    fn verifiable(&self) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.known
            .iter()
            .filter(|(_, (_, other))| *other == 0)
            .map(|(s, (e, _))| (*s, *e))
    }

    fn counts(&self) -> (i64, i64) {
        let verifiable = self.verifiable().count();
        let other = self.known.len() - verifiable;
        (
            i64::try_from(verifiable).unwrap_or(i64::MAX),
            i64::try_from(other).unwrap_or(i64::MAX),
        )
    }

    /// The next interval: the newest verifiable interval first whenever it's new, then the
    /// oldest-first cycle.
    fn choose(&mut self) -> Option<((i64, i64), Pick)> {
        let newest = self.verifiable().last()?;
        if self.newest_taken != Some(newest.0) {
            self.newest_taken = Some(newest.0);
            return Some((newest, Pick::Newest));
        }
        let opens = self.next.is_none();
        let from = self.next.unwrap_or(i64::MIN);
        let chosen = self
            .verifiable()
            .find(|(s, _)| *s >= from)
            .or_else(|| self.verifiable().next())?;
        let closes = self.verifiable().last().map(|(s, _)| s) == Some(chosen.0);
        self.next = if closes {
            None
        } else {
            Some(chosen.0.saturating_add(1))
        };
        Some((chosen, Pick::Cycle { opens, closes }))
    }

    /// Records a run's result; whether it ended a full pass: a cycle whose every run verified.
    fn ran(&mut self, pick: Pick, verified: bool) -> bool {
        let Pick::Cycle { opens, closes } = pick else {
            return false;
        };
        if opens {
            self.clean = true;
        }
        self.clean &= verified;
        closes && self.clean
    }
}

/// serve's running verifier. Dropping it cancels it: no further run starts, and a replay in
/// flight ends within one record, recording nothing.
#[derive(Debug)]
pub struct Verifier {
    cancel: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Verifier {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Starts the verifier on `runtime` for the universe at `url`, every `every` (zero: off, said
/// once at start and exported as a period of 0, never as a stuck verifier).
#[must_use]
pub fn start(
    runtime: &tokio::runtime::Handle,
    url: &str,
    rules: Rules,
    every: Duration,
) -> Verifier {
    let period_s = i64::try_from(every.as_secs()).unwrap_or(i64::MAX);
    let state = Arc::new(State::new(period_s));
    let instruments = Instruments::new(&state);
    let cancel = Arc::new(AtomicBool::new(false));
    if every.is_zero() {
        tracing::info!(
            verify_every_secs = 0,
            "the verifier is off (--verify-every-secs 0): nothing replays this log in the background"
        );
        let task = runtime.spawn(async move {
            // The gauges stay registered (period 0, verdict none) while serve runs.
            let _held = (instruments, state);
            std::future::pending::<()>().await;
        });
        return Verifier {
            cancel,
            task: Some(task),
        };
    }
    let pool = match replay_pool(url, STATEMENT_TIMEOUT) {
        Ok(pool) => pool,
        Err(_) => {
            // serve's own URL already opened the log; this can't happen past `ready:`.
            tracing::error!("the verifier's pool couldn't be made; it is off");
            return Verifier { cancel, task: None };
        }
    };
    tracing::info!(
        verify_every_secs = every.as_secs(),
        "the verifier replays one interval between snapshots per period"
    );
    let task = runtime.spawn(run(pool, rules, every, state, instruments, cancel.clone()));
    Verifier {
        cancel,
        task: Some(task),
    }
}

async fn run(
    pool: Pool,
    rules: Rules,
    every: Duration,
    state: Arc<State>,
    instruments: Instruments,
    cancel: Arc<AtomicBool>,
) {
    let Ok(build) = EngineBuild::new(voidforge_store::snapshot::ENGINE_BUILD) else {
        tracing::error!("the verifier has no engine build; it is off");
        return;
    };
    let rules = Arc::new(rules);
    let mut rotation = Rotation::default();
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first tick is immediate: the newest interval is verified as soon as serve is up.
    loop {
        ticks.tick().await;
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let span = tracing::info_span!(
            parent: None,
            "replay",
            binary = "voidforge-server",
            from_seq = tracing::field::Empty,
            to_seq = tracing::field::Empty,
            result = tracing::field::Empty,
            error.type = tracing::field::Empty,
            seq = tracing::field::Empty,
            kind = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let ran = once(&pool, &rules, &build, &mut rotation, &state, &cancel)
            .instrument(span.clone())
            .await;
        let Some((outcome, interval, full_pass)) = ran else {
            return; // cancelled: no verdict, no attempt
        };
        outcome.record(&span);
        if let Some((from, to)) = interval {
            span.record("from_seq", from);
            span.record("to_seq", to);
        }
        drop(span);
        report(&state, &instruments, &outcome, interval, full_pass);
    }
}

/// One run: the outcome, the interval it took, and whether it closed a clean full pass. `None`
/// when cancelled. Once an interval is chosen it is the run's, whatever happens after: a read
/// that fails or times out still reports which interval it was reading (RULING-2).
async fn once(
    pool: &Pool,
    rules: &Arc<Rules>,
    build: &EngineBuild,
    rotation: &mut Rotation,
    state: &State,
    cancel: &Arc<AtomicBool>,
) -> Option<(Outcome, Option<(i64, i64)>, bool)> {
    let mut chosen: Option<(i64, i64)> = None;
    let read = tokio::time::timeout(READ_DEADLINE, async {
        let mut snapshot = ReadSnapshot::begin(pool)
            .await
            .map_err(|_| Outcome::error("unreachable"))?;
        let new = snapshot
            .intervals(build.as_str(), rotation.classify_from())
            .await
            .map_err(|_| Outcome::error("input"))?;
        rotation.add(&new);
        let (verifiable, other) = rotation.counts();
        state.verifiable.store(verifiable, Ordering::Relaxed);
        state.other_build.store(other, Ordering::Relaxed);
        let Some(((from, to), pick)) = rotation.choose() else {
            snapshot.finish().await;
            return Ok(None);
        };
        chosen = Some((from, to));
        // A record of this build's interval that doesn't decode is damage: a finding, diverged
        // and malformed at its seq, never an input error (RULING-2; the CLI keeps its exit 4).
        let loaded = verify::load_with(
            &mut snapshot,
            Some(from),
            Some(to),
            verify::corrupt_is_malformed,
        )
        .await;
        snapshot.finish().await;
        let loaded = loaded.map_err(|e| Outcome::of::<()>(&Err(e)))?;
        Ok(Some(((from, to), pick, loaded)))
    })
    .await;
    // A failed read spoils the cycle's pass: the cycle goes on, but this pass isn't full.
    let (interval, pick, loaded) = match read {
        Err(_) => {
            rotation.clean = false;
            return Some((Outcome::error("timeout"), chosen, false));
        }
        Ok(Err(outcome)) => {
            rotation.clean = false;
            return Some((outcome, chosen, false));
        }
        Ok(Ok(None)) => return Some((NOTHING, None, false)),
        Ok(Ok(Some(read))) => read,
    };
    let (rules, build, stop) = (rules.clone(), build.clone(), cancel.clone());
    let span = tracing::Span::current();
    let started = Instant::now();
    // It asks `stop` between records (A1).
    let checked = off_runtime(move || {
        span.in_scope(|| {
            verify::check_until(loaded, &rules, &build, || {
                stop.load(Ordering::SeqCst) || started.elapsed() > CHECK_DEADLINE
            })
        })
    })
    .await;
    let outcome = match checked {
        Err(_) => Outcome::error("input"), // the blocking task panicked
        Ok(Ok(Some(_))) => Outcome::VERIFIED,
        Ok(Ok(None)) if cancel.load(Ordering::SeqCst) => return None,
        Ok(Ok(None)) => Outcome::error("timeout"),
        Ok(Err(e)) => Outcome::of::<()>(&Err(e)),
    };
    let full_pass = rotation.ran(pick, outcome.result == "verified");
    Some((outcome, Some(interval), full_pass))
}

/// Runs the CPU-bound replay on a blocking thread, never on a runtime worker (A0): serve's
/// requests and the host's turns keep their workers while it runs.
async fn off_runtime<T: Send + 'static>(
    check: impl FnOnce() -> T + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    tokio::task::spawn_blocking(check).await
}

/// A run that found nothing of this build's to verify (a cold universe, A3).
const NOTHING: Outcome = Outcome {
    result: "none",
    error_type: None,
    seq: None,
    kind: None,
};

fn report(
    state: &State,
    instruments: &Instruments,
    outcome: &Outcome,
    interval: Option<(i64, i64)>,
    full_pass: bool,
) {
    let now = now_ms();
    instruments
        .runs
        .add(1, &[KeyValue::new("result", outcome.result)]);
    state.last_attempt_ms.store(now, Ordering::Relaxed);
    if let Some((from, to)) = interval {
        state.from_seq.store(from, Ordering::Relaxed);
        state.to_seq.store(to, Ordering::Relaxed);
    }
    let before = state.verdict();
    let after = before.after(outcome.result);
    state.verdict.store(after as i64, Ordering::Relaxed);
    if before != after
        && let (Some(seq), Some(kind)) = (outcome.seq, outcome.kind)
    {
        *state.finding.lock().unwrap_or_else(PoisonError::into_inner) = Some((seq, kind));
    }
    let (from, to) = interval.unwrap_or((-1, -1));
    match outcome.result {
        "verified" => {
            state.last_success_ms.store(now, Ordering::Relaxed);
            if full_pass {
                state.full_pass_ms.store(now, Ordering::Relaxed);
            }
            tracing::debug!(
                from_seq = from,
                to_seq = to,
                "the verifier verified an interval"
            );
        }
        "none" => tracing::debug!("the verifier found no interval of this build's to verify"),
        "diverged" | "refused" => tracing::warn!(
            result = outcome.result,
            seq = outcome.seq.unwrap_or(-1),
            kind = outcome.kind.unwrap_or("other"),
            from_seq = from,
            to_seq = to,
            "the log behind a snapshot doesn't replay: serve keeps serving; run voidforge-replay by hand (RUNBOOK)"
        ),
        _ => tracing::warn!(
            error.type = outcome.error_type.unwrap_or("input"),
            "the verifier couldn't verify an interval this run"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §1: diverged and refused stick; an error or none changes nothing; verified replaces none
    /// only.
    #[test]
    fn the_verdict_is_sticky() {
        use Verdict::{Diverged, None, Refused, Verified};
        assert_eq!(None.after("verified"), Verified);
        assert_eq!(None.after("error"), None);
        assert_eq!(None.after("none"), None);
        assert_eq!(Verified.after("diverged"), Diverged);
        assert_eq!(Verified.after("refused"), Refused);
        for later in RESULTS {
            assert_eq!(Diverged.after(later), Diverged, "{later}");
            let want = if later == "diverged" {
                Diverged
            } else {
                Refused
            };
            assert_eq!(
                Refused.after(later),
                want,
                "{later}: only diverged outranks refused"
            );
        }
        assert_eq!(Verified.after("error"), Verified);
    }

    fn finding(result: &'static str, seq: i64, kind: &'static str) -> Outcome {
        Outcome {
            result,
            error_type: Some(result),
            seq: Some(seq),
            kind: Some(kind),
        }
    }

    /// R1-1 (RULING-4): refused, then a divergence elsewhere: the verdict becomes diverged (2,
    /// what vf-replay-diverged fires on) and the finding moves to the divergence.
    #[test]
    fn a_divergence_after_a_refusal_is_reported() {
        let state = State::new(10);
        let instruments = Instruments::new(&Arc::new(State::new(10)));
        report(
            &state,
            &instruments,
            &finding("refused", 5, "rules_version"),
            Some((0, 10)),
            false,
        );
        assert_eq!(state.verdict(), Verdict::Refused);
        assert_eq!(*state.finding.lock().unwrap(), Some((5, "rules_version")));
        report(
            &state,
            &instruments,
            &finding("diverged", 17, "outcome"),
            Some((10, 20)),
            false,
        );
        assert_eq!(state.verdict() as i64, 2, "the rule's condition");
        assert_eq!(*state.finding.lock().unwrap(), Some((17, "outcome")));
        report(
            &state,
            &instruments,
            &finding("refused", 25, "build"),
            Some((20, 30)),
            false,
        );
        assert_eq!(
            state.verdict(),
            Verdict::Diverged,
            "a later refusal doesn't take it back"
        );
        assert_eq!(*state.finding.lock().unwrap(), Some((17, "outcome")));
    }

    /// A0 (R1's N1, RULING-4): the replay leaves the runtime's workers free. On a current-thread
    /// runtime, its only worker, a timer due during a 400 ms replay fires before the replay ends.
    /// A replay run inline on the runtime (R1's M-inline mutant) holds the worker, and the timer
    /// fires only after it.
    #[tokio::test(flavor = "current_thread")]
    async fn the_replay_leaves_the_runtime_s_worker_free() {
        let started = Instant::now();
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            started.elapsed()
        });
        tokio::task::yield_now().await; // the timer is armed
        off_runtime(|| std::thread::sleep(Duration::from_millis(400)))
            .await
            .unwrap();
        let replay_ended = started.elapsed();
        let fired = timer.await.unwrap();
        assert!(
            fired < Duration::from_millis(300) && fired < replay_ended,
            "the timer fired at {fired:?}, the replay ended at {replay_ended:?}"
        );
    }

    /// A5: the newest verifiable interval first whenever it's new, then oldest first, cycling;
    /// another build's interval is never chosen (A3).
    #[test]
    fn the_rotation_takes_the_newest_first_then_cycles() {
        let mut r = Rotation::default();
        let cycle = |opens, closes| Pick::Cycle { opens, closes };
        assert_eq!(r.choose(), None, "a cold universe: nothing to verify");
        // (0, 1000] another build's; (1000, 2000] and (2000, 3000] this build's.
        r.add(&[(0, 1000, 5), (1000, 2000, 0), (2000, 3000, 0)]);
        assert_eq!(r.counts(), (2, 1));
        assert_eq!(
            r.choose(),
            Some(((2000, 3000), Pick::Newest)),
            "the newest first"
        );
        assert_eq!(r.choose(), Some(((1000, 2000), cycle(true, false))));
        assert_eq!(
            r.choose(),
            Some(((2000, 3000), cycle(false, true))),
            "the cycle ends"
        );
        assert_eq!(
            r.choose(),
            Some(((1000, 2000), cycle(true, false))),
            "and starts again"
        );
        // A new snapshot: its interval goes first.
        r.add(&[(3000, 4000, 0)]);
        assert_eq!(r.classify_from(), 3001);
        assert_eq!(
            r.choose(),
            Some(((3000, 4000), Pick::Newest)),
            "the new newest first"
        );
        assert_eq!(
            r.choose(),
            Some(((2000, 3000), cycle(false, false))),
            "then the cycle goes on"
        );
    }

    /// A full pass is a cycle whose every run verified: one error in it, and that pass isn't.
    #[test]
    fn a_full_pass_is_a_cycle_that_all_verified() {
        let mut r = Rotation::default();
        let cycle = |opens, closes| Pick::Cycle { opens, closes };
        assert!(
            !r.ran(Pick::Newest, true),
            "the newest pick is outside the cycle"
        );
        assert!(!r.ran(cycle(true, false), true));
        assert!(
            r.ran(cycle(false, true), true),
            "every run verified: a full pass"
        );
        assert!(!r.ran(cycle(true, false), false), "an error");
        assert!(!r.ran(cycle(false, true), true), "spoils this pass");
        assert!(!r.ran(cycle(true, false), true));
        assert!(
            r.ran(cycle(false, true), true),
            "and the next is full again"
        );
        assert!(r.ran(cycle(true, true), true), "a one-interval cycle");
    }
}
