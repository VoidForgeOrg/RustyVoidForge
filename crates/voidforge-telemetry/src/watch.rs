//! G0.1 (P7.3, D-078): a WARN when a signal's export fails and an INFO when it recovers, read from
//! the exporters' own results, never from the SDK's diagnostics (`internal-logs` stays off).
//!
//! Each exporter is wrapped in [`Watched`], which records every `export` result in the signal's
//! [`Watch`]. For each signal, at most one line a minute:
//! - the first failure after a success: WARN `telemetry export failed` (`signal`, `count`, `error`);
//! - while it keeps failing: one WARN a minute, `count` being the failures since the last line;
//! - the first success after failures: INFO `telemetry export recovered` (`signal`, `failed`,
//!   `outage_ms`). Within a minute of the last line it is held, never dropped: a timer of its own
//!   reports it when the window ends (R2's M1: a signal gone quiet sends no later export to carry
//!   it), unless an export after the window or the exit's flush ([`Watch::pending`]) does first.
//!   One timer per signal at most, sleeping, never polling; it ends once the recovery is said.
//!
//! A line is decided on the exporter's thread but logged on a thread of our own: the SDK runs every
//! export in a scope where telemetry is suppressed, so a line logged there would reach stderr and
//! never Loki. Logging only enqueues into the batch, so a failing logs exporter can't recurse: its
//! own WARN waits in the queue like any other line. Nothing here touches the game's path.

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use opentelemetry_sdk::Resource;
use opentelemetry_sdk::error::OTelSdkResult;

/// The most often a signal's lines are logged.
pub(crate) const EVERY: Duration = Duration::from_secs(60);

/// The target the lines are logged under.
const TARGET: &str = "voidforge_telemetry";

/// One line about a signal's exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Line {
    /// Exports are failing.
    Failed {
        signal: &'static str,
        /// Failures since the last line.
        count: u64,
        /// The latest failure, as the exporter reported it.
        error: String,
    },
    /// Exports work again.
    Recovered {
        signal: &'static str,
        /// Every failure of the outage.
        failed: u64,
        /// From the first failure to the first success.
        outage_ms: u64,
    },
}

impl Line {
    /// Logs the line on the current thread.
    pub(crate) fn emit(&self) {
        match self {
            Self::Failed {
                signal,
                count,
                error,
            } => tracing::warn!(target: TARGET, signal, count, error, "telemetry export failed"),
            Self::Recovered {
                signal,
                failed,
                outage_ms,
            } => tracing::info!(
                target: TARGET,
                signal,
                failed,
                outage_ms,
                "telemetry export recovered"
            ),
        }
    }
}

/// Where a decided line goes.
pub(crate) type Report = Arc<dyn Fn(Line) + Send + Sync>;

/// The process's reporter: a thread that logs each line it is sent, outside the SDK's suppressed
/// scope. At most one line a minute per signal, so the channel stays short.
pub(crate) fn reporter() -> Report {
    let (sender, lines) = mpsc::channel::<Line>();
    let spawned = std::thread::Builder::new()
        .name("voidforge-telemetry-watch".to_owned())
        .spawn(move || {
            for line in lines {
                line.emit();
            }
        });
    if spawned.is_err() {
        // Without the thread, log in place: stderr still has the line, OTLP doesn't.
        return Arc::new(|line: Line| line.emit());
    }
    Arc::new(move |line| {
        let _ = sender.send(line);
    })
}

/// An outage in progress.
#[derive(Debug, Clone, Copy)]
struct Outage {
    since: Instant,
    failed: u64,
    unreported: u64,
}

#[derive(Debug)]
struct State {
    /// The rate window: [`EVERY`], shorter in tests.
    every: Duration,
    outage: Option<Outage>,
    /// A recovery not yet reported, and when it happened.
    recovered: Option<(Outage, Instant)>,
    last_line: Option<Instant>,
    /// A timer is sleeping until the held recovery may be reported.
    armed: bool,
}

impl State {
    fn may_log(&self, now: Instant) -> bool {
        self.last_line
            .is_none_or(|last| now.saturating_duration_since(last) >= self.every)
    }

    /// When the held recovery may go out, if one is held.
    fn due(&self) -> Option<Instant> {
        self.recovered?;
        Some(
            self.last_line
                .map_or_else(Instant::now, |last| last + self.every),
        )
    }

    fn recovered_line(signal: &'static str, outage: Outage, ended: Instant) -> Line {
        Line::Recovered {
            signal,
            failed: outage.failed,
            outage_ms: u64::try_from(ended.saturating_duration_since(outage.since).as_millis())
                .unwrap_or(u64::MAX),
        }
    }

    fn decide(
        &mut self,
        signal: &'static str,
        result: &OTelSdkResult,
        now: Instant,
    ) -> Option<Line> {
        match result {
            Err(error) => {
                // A failure while a recovery waits to be reported continues that outage.
                let outage = match (self.outage, self.recovered.take()) {
                    (Some(outage), _) => outage,
                    (None, Some((outage, _))) => outage,
                    (None, None) => Outage {
                        since: now,
                        failed: 0,
                        unreported: 0,
                    },
                };
                let may = self.may_log(now);
                let outage = self.outage.insert(outage);
                outage.failed += 1;
                outage.unreported += 1;
                may.then(|| {
                    let count = std::mem::take(&mut outage.unreported);
                    self.last_line = Some(now);
                    Line::Failed {
                        signal,
                        count,
                        error: error.to_string(),
                    }
                })
            }
            Ok(()) => {
                if let Some(outage) = self.outage.take() {
                    self.recovered = Some((outage, now));
                }
                if self.recovered.is_none() || !self.may_log(now) {
                    return None;
                }
                let (outage, ended) = self.recovered.take()?;
                self.last_line = Some(now);
                Some(Self::recovered_line(signal, outage, ended))
            }
        }
    }
}

/// One signal's export results.
pub(crate) struct Watch {
    signal: &'static str,
    state: Mutex<State>,
    report: Report,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("signal", &self.signal)
            .finish_non_exhaustive()
    }
}

impl Watch {
    pub(crate) fn new(signal: &'static str, report: Report) -> Arc<Self> {
        Self::with_window(signal, report, EVERY)
    }

    /// A watch whose rate window is `every`.
    pub(crate) fn with_window(signal: &'static str, report: Report, every: Duration) -> Arc<Self> {
        Arc::new(Self {
            signal,
            state: Mutex::new(State {
                every,
                outage: None,
                recovered: None,
                last_line: None,
                armed: false,
            }),
            report,
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records one export's result, at `now`.
    pub(crate) fn record(self: &Arc<Self>, result: &OTelSdkResult, now: Instant) {
        let (line, arm) = {
            let mut state = self.state();
            let line = state.decide(self.signal, result, now);
            let arm = state.recovered.is_some() && !state.armed;
            state.armed |= arm;
            (line, arm)
        };
        if let Some(line) = line {
            (self.report)(line);
        }
        if arm {
            self.arm();
        }
    }

    /// Starts the timer that reports a held recovery when the window ends.
    fn arm(self: &Arc<Self>) {
        let watch = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("voidforge-telemetry-wake".to_owned())
            .spawn(move || watch.wake());
        if spawned.is_err() {
            // Without the timer, the next export or the exit's flush still reports it.
            self.state().armed = false;
        }
    }

    /// The timer: sleeps until the held recovery may go out, then reports it. A later line moves
    /// the window, so it sleeps again; a renewed failure takes the recovery back, so it ends.
    fn wake(&self) {
        loop {
            let due = {
                let mut state = self.state();
                match state.due() {
                    Some(due) => due,
                    None => {
                        state.armed = false;
                        return;
                    }
                }
            };
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let line = {
                let mut state = self.state();
                let now = Instant::now();
                if state.recovered.is_none() || !state.may_log(now) {
                    continue;
                }
                let (outage, ended) = state.recovered.take().expect("held, checked above");
                state.last_line = Some(now);
                state.armed = false;
                State::recovered_line(self.signal, outage, ended)
            };
            (self.report)(line);
            return;
        }
    }

    /// What the rate limit holds back, whatever the window: a recovery not yet reported, or
    /// failures since the last WARN. For the exit, so nothing is left unsaid.
    pub(crate) fn pending(&self, now: Instant) -> Option<Line> {
        let mut state = self.state();
        if let Some((outage, ended)) = state.recovered.take() {
            state.last_line = Some(now);
            return Some(State::recovered_line(self.signal, outage, ended));
        }
        let outage = state.outage.as_mut()?;
        if outage.unreported == 0 {
            return None;
        }
        let count = std::mem::take(&mut outage.unreported);
        state.last_line = Some(now);
        Some(Line::Failed {
            signal: self.signal,
            count,
            error: "still failing at exit".to_owned(),
        })
    }
}

/// An exporter whose every export result goes to its signal's [`Watch`].
#[derive(Debug)]
pub(crate) struct Watched<E> {
    inner: E,
    watch: Arc<Watch>,
}

impl<E> Watched<E> {
    pub(crate) fn new(inner: E, watch: Arc<Watch>) -> Self {
        Self { inner, watch }
    }
}

impl<E: opentelemetry_sdk::trace::SpanExporter> opentelemetry_sdk::trace::SpanExporter
    for Watched<E>
{
    async fn export(&self, batch: Vec<opentelemetry_sdk::trace::SpanData>) -> OTelSdkResult {
        let result = self.inner.export(batch).await;
        self.watch.record(&result, Instant::now());
        result
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn shutdown(&self) -> OTelSdkResult {
        self.inner.shutdown()
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

impl<E: opentelemetry_sdk::logs::LogExporter> opentelemetry_sdk::logs::LogExporter for Watched<E> {
    async fn export(&self, batch: opentelemetry_sdk::logs::LogBatch<'_>) -> OTelSdkResult {
        let result = self.inner.export(batch).await;
        self.watch.record(&result, Instant::now());
        result
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn shutdown(&self) -> OTelSdkResult {
        self.inner.shutdown()
    }

    fn event_enabled(
        &self,
        level: opentelemetry::logs::Severity,
        target: &str,
        name: Option<&str>,
    ) -> bool {
        self.inner.event_enabled(level, target, name)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

impl<E: opentelemetry_sdk::metrics::exporter::PushMetricExporter>
    opentelemetry_sdk::metrics::exporter::PushMetricExporter for Watched<E>
{
    async fn export(
        &self,
        metrics: &opentelemetry_sdk::metrics::data::ResourceMetrics,
    ) -> OTelSdkResult {
        let result = self.inner.export(metrics).await;
        self.watch.record(&result, Instant::now());
        result
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn shutdown(&self) -> OTelSdkResult {
        self.inner.shutdown()
    }

    fn temporality(&self) -> opentelemetry_sdk::metrics::Temporality {
        self.inner.temporality()
    }
}

#[cfg(test)]
mod tests {
    use opentelemetry_sdk::error::OTelSdkError;

    use super::*;

    /// A watch whose lines land in a list.
    fn watch() -> (Arc<Watch>, Arc<Mutex<Vec<Line>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let report: Report = Arc::new(move |line| sink.lock().unwrap().push(line));
        (Watch::new("logs", report), lines)
    }

    fn fail() -> OTelSdkResult {
        Err(OTelSdkError::InternalFailure("refused".to_owned()))
    }

    fn take(lines: &Mutex<Vec<Line>>) -> Vec<Line> {
        std::mem::take(&mut *lines.lock().unwrap())
    }

    /// (kind, count or failed) of each line.
    fn shape(lines: &[Line]) -> Vec<(&'static str, u64)> {
        lines
            .iter()
            .map(|l| match l {
                Line::Failed { count, .. } => ("failed", *count),
                Line::Recovered { failed, .. } => ("recovered", *failed),
            })
            .collect()
    }

    #[test]
    fn a_failure_warns_at_once_then_once_a_minute_with_its_count() {
        let (watch, lines) = watch();
        let t0 = Instant::now();
        watch.record(&Ok(()), t0);
        assert!(take(&lines).is_empty(), "success alone says nothing");
        for i in 0..50 {
            watch.record(&fail(), t0 + Duration::from_secs(i));
        }
        let warned = take(&lines);
        assert_eq!(
            shape(&warned),
            [("failed", 1)],
            "one WARN within the minute"
        );
        assert!(
            matches!(&warned[0], Line::Failed { signal: "logs", error, .. } if error.contains("refused")),
            "{warned:?}"
        );
        watch.record(&fail(), t0 + Duration::from_secs(61));
        assert_eq!(
            shape(&take(&lines)),
            [("failed", 50)],
            "the next WARN counts every failure since the last line"
        );
    }

    #[test]
    fn recovery_is_reported_once_with_the_outage_and_never_dropped() {
        let (watch, lines) = watch();
        let t0 = Instant::now();
        watch.record(&fail(), t0);
        watch.record(&fail(), t0 + Duration::from_secs(5));
        // Recovered inside the window: held, not dropped.
        watch.record(&Ok(()), t0 + Duration::from_secs(10));
        assert_eq!(shape(&take(&lines)), [("failed", 1)]);
        watch.record(&Ok(()), t0 + Duration::from_secs(30));
        assert!(take(&lines).is_empty(), "still inside the window");
        watch.record(&Ok(()), t0 + Duration::from_secs(60));
        let recovered = take(&lines);
        assert_eq!(
            recovered,
            [Line::Recovered {
                signal: "logs",
                failed: 2,
                outage_ms: 10_000
            }],
            "reported with the first export after the window"
        );
        watch.record(&Ok(()), t0 + Duration::from_secs(200));
        assert!(take(&lines).is_empty(), "once");
    }

    /// R2's M1: a signal that goes quiet after it recovers sends no later export, so the held
    /// recovery is reported by its own timer when the window ends.
    #[test]
    fn a_held_recovery_is_reported_when_the_window_ends_without_another_export() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let report: Report = Arc::new(move |line| sink.lock().unwrap().push(line));
        let every = Duration::from_millis(200);
        let watch = Watch::with_window("logs", report, every);
        let failed_at = Instant::now();
        watch.record(&fail(), failed_at);
        watch.record(&Ok(()), Instant::now());
        assert_eq!(
            shape(&take(&lines)),
            [("failed", 1)],
            "held inside the window"
        );
        std::thread::sleep(every / 2);
        assert!(take(&lines).is_empty(), "not before the window ends");
        let deadline = failed_at + every + Duration::from_millis(500);
        while lines.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = take(&lines);
        assert_eq!(shape(&said), [("recovered", 1)], "with no export after it");
        assert!(
            Instant::now() >= failed_at + every,
            "not before the window ends"
        );
        assert!(!watch.state().armed, "the timer ended");
        std::thread::sleep(every * 2);
        assert!(take(&lines).is_empty(), "said once");
        assert_eq!(
            watch.pending(Instant::now()),
            None,
            "nothing left for the exit"
        );
    }

    /// The timer keeps the window: a renewed failure takes the held recovery back, and the WARN
    /// rule stays one line a window.
    #[test]
    fn a_failure_after_a_held_recovery_cancels_the_timer_s_line() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let report: Report = Arc::new(move |line| sink.lock().unwrap().push(line));
        let every = Duration::from_millis(200);
        let watch = Watch::with_window("logs", report, every);
        watch.record(&fail(), Instant::now());
        watch.record(&Ok(()), Instant::now());
        watch.record(&fail(), Instant::now());
        std::thread::sleep(every + Duration::from_millis(200));
        assert_eq!(
            shape(&take(&lines)),
            [("failed", 1)],
            "no recovery while failing, no extra WARN"
        );
        assert!(!watch.state().armed, "the timer ended");
    }

    #[test]
    fn a_renewed_failure_warns_again_after_the_window() {
        let (watch, lines) = watch();
        let t0 = Instant::now();
        watch.record(&fail(), t0);
        watch.record(&Ok(()), t0 + Duration::from_secs(70));
        assert_eq!(shape(&take(&lines)), [("failed", 1), ("recovered", 1)]);
        watch.record(&fail(), t0 + Duration::from_secs(80));
        assert!(take(&lines).is_empty(), "inside the window after the INFO");
        watch.record(&fail(), t0 + Duration::from_secs(131));
        assert_eq!(shape(&take(&lines)), [("failed", 2)]);
    }

    #[test]
    fn a_flap_inside_the_window_continues_the_outage() {
        let (watch, lines) = watch();
        let t0 = Instant::now();
        watch.record(&fail(), t0);
        watch.record(&Ok(()), t0 + Duration::from_secs(1));
        watch.record(&fail(), t0 + Duration::from_secs(2));
        watch.record(&Ok(()), t0 + Duration::from_secs(61));
        assert_eq!(
            take(&lines),
            [
                Line::Failed {
                    signal: "logs",
                    count: 1,
                    error: fail().unwrap_err().to_string()
                },
                Line::Recovered {
                    signal: "logs",
                    failed: 2,
                    outage_ms: 61_000
                }
            ]
        );
    }

    #[test]
    fn pending_says_what_the_window_held_back_at_the_exit() {
        let (watch, lines) = watch();
        let t0 = Instant::now();
        watch.record(&fail(), t0);
        watch.record(&fail(), t0 + Duration::from_secs(1));
        take(&lines);
        assert_eq!(
            watch
                .pending(t0 + Duration::from_secs(2))
                .map(|l| shape(&[l])),
            Some(vec![("failed", 1)])
        );
        assert_eq!(watch.pending(t0 + Duration::from_secs(3)), None);
        watch.record(&Ok(()), t0 + Duration::from_secs(4));
        assert!(take(&lines).is_empty());
        assert_eq!(
            watch
                .pending(t0 + Duration::from_secs(5))
                .map(|l| shape(&[l])),
            Some(vec![("recovered", 2)])
        );
        assert_eq!(watch.pending(t0 + Duration::from_secs(6)), None);
    }
}
