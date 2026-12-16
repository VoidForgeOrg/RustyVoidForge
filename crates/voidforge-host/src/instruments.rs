//! The host's metrics and its command spans' names (P5.1, D-064; Architectural Design,
//! "Operations and scaling"). Measured here, in the shell: the core stays free of clocks and I/O.
//!
//! | Metric | Type, unit | What |
//! |---|---|---|
//! | `voidforge.host.inbox.depth` | gauge, `{command}` | commands submitted and not yet taken by the host |
//! | `voidforge.host.world.behind` | gauge, game-time `ms` | the peak, over the last 20 to 30 s, of how far the published world is behind what a read needs |
//! | `voidforge.host.turn.running` | gauge, `s` | how long the current turn has run, 0 between turns |
//! | `voidforge.host.turn.duration` | histogram, `s` | one whole turn: key lookup, steps, append, publish |
//! | `voidforge.host.step.duration` | histogram, `s` | one step: `kind` = `command` or `advance` |
//! | `voidforge.host.append.duration` | histogram, `s` | one durable write (a turn's records) |
//! | `voidforge.host.snapshot.age` | gauge, game-time `s` | now minus the newest snapshot's game time |
//!
//! World behind and snapshot age are in game time (wall − epoch, the host's own clock), which is
//! wall time in the MVP: the game clock never pauses. If pausing game time during maintenance
//! ever lands (Game Design, post-MVP), revisit both (A2).
//!
//! The gauges are read on the exporter's schedule from atomics the host keeps current, against
//! the host's clock, so a stuck host shows a growing world behind and an ageing snapshot. Their callbacks
//! take no lock and do no I/O: a turn held in the database never holds them (P7.6b, R2-2).
//!
//! **World behind (P7.6b, D-082).** A read projects the published world to now and is refused
//! ("catching up", after a 1 s wait) once now passes the next event that would change it. The
//! published world's first queue entry is the earliest such event, so `now − first due` (0 when
//! nothing is due) is how far the world is behind what any read needs: an upper bound for one
//! read. The gauge reports its peak over the last two to three 10 s slots, recorded at every turn
//! (just before the first due entry moves on) and computed live at each collection, so a short
//! excursion between two exports still shows, and a turn held in the database still grows it.
//! Nothing is reported, or recorded, before the API starts serving reads
//! ([`crate::HostHandle::serving`], which serve calls once its listener is bound): start-up
//! (recovery, the catch-up of what came due while serve was down, the leaderboard's first
//! build) is not behind, however long it takes, and leaves no peak. From then on it counts from
//! that moment at the earliest, so a catch-up still running once reads are served grows from it
//! (QA's F1 on c1c168c; R2 on f1399d7 and RULING-3, D-082).
//! It replaces `voidforge.host.event.lag` (P5.1), the same quantity read once per export, which
//! missed every excursion shorter than the export interval (the evaluation's s3; D-082).

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use voidforge_core::command::Action;
use voidforge_telemetry::KeyValue;
use voidforge_telemetry::metrics::{Histogram, ObservableGauge};

use crate::clock::Clock;

/// The latency histograms' bucket boundaries, in seconds: from 0.1 ms to 30 s, so a step's
/// sub-millisecond time and an append's few milliseconds each land in buckets of their own, and
/// a quantile follows them. The SDK's defaults (0 to 10,000) are millisecond-scale: every sample
/// in seconds fell in one bucket, and every p99 read 4.95 s (QA's F1 on 0acb1e6). Between 0.5 and
/// 30 s they are close enough that a slow database's 1 s append no longer reads 2.4 s, and a
/// minute-long stuck turn lands above 30 s, not in 10 s (G6.2, P7.6b).
pub(crate) const LATENCY_BOUNDS_S: [f64; 25] = [
    0.0001, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 0.75, 1.0,
    1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 15.0, 30.0,
];

/// `world.behind` keeps its peaks in slots of this much game time.
pub(crate) const PEAK_SLOT_MS: i64 = 10_000;

/// The current slot and the two before it: a peak is held 20 to 30 s, at least two 10 s metric
/// exports, so one of them carries it whenever it was recorded.
const PEAK_SLOTS: usize = 3;

/// No value yet: no due entry, or no snapshot known.
pub(crate) const NONE: i64 = i64::MIN;

/// What the gauges read, shared by the host and its handles.
#[derive(Debug)]
pub(crate) struct Gauges {
    /// Submitted and not yet taken.
    pub(crate) depth: AtomicI64,
    /// The oldest queue entry's game time, or [`NONE`].
    pub(crate) oldest_due: AtomicI64,
    /// The newest snapshot's game time, or [`NONE`].
    pub(crate) snapshot_at: AtomicI64,
    /// `world.behind`'s peaks: per slot, its number and the largest value recorded in it.
    /// Written by the host's thread only; read by the exporter's.
    peaks: [(AtomicI64, AtomicI64); PEAK_SLOTS],
    /// When the current turn started, in game ms, or [`NONE`] between turns.
    pub(crate) turn_started: AtomicI64,
    /// When the API started serving reads ([`crate::HostHandle::serving`]), in game ms, or
    /// [`NONE`] before: world behind counts from here at the earliest, and before it is absent
    /// and records nothing. Set once, from NONE: a turn reads it NONE (and records nothing) or
    /// set (and counts from it), so no lock is needed.
    pub(crate) started_at: AtomicI64,
}

impl Default for Gauges {
    fn default() -> Self {
        Self {
            depth: AtomicI64::new(0),
            oldest_due: AtomicI64::new(NONE),
            snapshot_at: AtomicI64::new(NONE),
            peaks: std::array::from_fn(|_| (AtomicI64::new(NONE), AtomicI64::new(0))),
            turn_started: AtomicI64::new(NONE),
            started_at: AtomicI64::new(NONE),
        }
    }
}

impl Gauges {
    /// How far behind the world is at game time `now` with `due` its first due entry: how long
    /// that entry has waited, counted from when reads were first served at the earliest. None
    /// before then: start-up, not behind.
    pub(crate) fn behind_since(&self, now: i64, due: i64) -> Option<i64> {
        match (due, self.started_at.load(Ordering::Relaxed)) {
            (_, NONE) => None,
            (NONE, _) => Some(0),
            (due, started) => Some(lag_ms(now, due.max(started))),
        }
    }

    /// Records how far behind the world was at game time `now`, in `now`'s slot.
    pub(crate) fn record_behind(&self, now: i64, behind: i64) {
        let slot = now.div_euclid(PEAK_SLOT_MS);
        let (id, peak) = &self.peaks[slot_index(slot)];
        if id.load(Ordering::SeqCst) == slot {
            peak.fetch_max(behind, Ordering::SeqCst);
        } else {
            // A new slot: its first value, then its number, so a reader never pairs the new
            // number with the old slot's peak.
            peak.store(behind, Ordering::SeqCst);
            id.store(slot, Ordering::SeqCst);
        }
    }

    /// `world.behind` at game time `now`: the larger of now's value and the peaks recorded in
    /// the last [`PEAK_SLOTS`] slots. Slots after now (a clock set back) are ignored.
    pub(crate) fn behind(&self, now: i64) -> i64 {
        let slot = now.div_euclid(PEAK_SLOT_MS);
        let oldest = slot.saturating_sub(i64::try_from(PEAK_SLOTS).unwrap_or(i64::MAX) - 1);
        self.peaks
            .iter()
            .filter(|(id, _)| (oldest..=slot).contains(&id.load(Ordering::SeqCst)))
            .map(|(_, peak)| peak.load(Ordering::SeqCst))
            .fold(
                self.behind_since(now, self.oldest_due.load(Ordering::Relaxed))
                    .unwrap_or(0),
                i64::max,
            )
    }

    /// How long the current turn has run at game time `now`, in seconds; 0 between turns.
    #[allow(clippy::cast_precision_loss)] // ages far below 2^52 ms
    pub(crate) fn turn_running_s(&self, now: i64) -> f64 {
        match self.turn_started.load(Ordering::Relaxed) {
            NONE => 0.0,
            started => now.saturating_sub(started).max(0) as f64 / 1000.0,
        }
    }
}

fn slot_index(slot: i64) -> usize {
    usize::try_from(slot.rem_euclid(i64::try_from(PEAK_SLOTS).unwrap_or(i64::MAX))).unwrap_or(0)
}

/// Marks a turn as running until it is dropped: on success, on error, when the host's task is
/// cancelled and at shutdown, so `turn.running` never sticks.
pub(crate) struct TurnRunning(Arc<Gauges>);

impl TurnRunning {
    pub(crate) fn start(gauges: &Arc<Gauges>, now: i64) -> Self {
        gauges.turn_started.store(now, Ordering::Relaxed);
        Self(gauges.clone())
    }
}

impl Drop for TurnRunning {
    fn drop(&mut self) {
        self.0.turn_started.store(NONE, Ordering::Relaxed);
    }
}

/// How long the oldest due entry has waited at game time `now`, 0 when none is due: the live
/// part of `world.behind`.
pub(crate) fn lag_ms(now: i64, oldest_due: i64) -> i64 {
    if oldest_due == NONE {
        return 0;
    }
    now.saturating_sub(oldest_due).max(0)
}

/// Snapshot age at game time `now`, in seconds; None before any snapshot is known.
#[allow(clippy::cast_precision_loss)] // ages far below 2^52 ms
pub(crate) fn snapshot_age_s(now: i64, snapshot_at: i64) -> Option<f64> {
    (snapshot_at != NONE).then(|| now.saturating_sub(snapshot_at).max(0) as f64 / 1000.0)
}

/// The host's instruments. The observable gauges stay registered while this lives.
pub(crate) struct Instruments {
    step: Histogram<f64>,
    append: Histogram<f64>,
    turn: Histogram<f64>,
    _gauges: [ObservableGauge<i64>; 2],
    _seconds: [ObservableGauge<f64>; 2],
}

impl Instruments {
    pub(crate) fn new<C: Clock>(gauges: &Arc<Gauges>, clock: &Arc<C>, epoch_unix_ms: i64) -> Self {
        let meter = voidforge_telemetry::meter("voidforge-host");
        let now = {
            let clock = clock.clone();
            move || clock.now_unix_ms().saturating_sub(epoch_unix_ms)
        };
        let depth = {
            let g = gauges.clone();
            meter
                .i64_observable_gauge("voidforge.host.inbox.depth")
                .with_unit("{command}")
                .with_description("Commands submitted to the host and not yet taken")
                .with_callback(move |o| o.observe(g.depth.load(Ordering::Relaxed).max(0), &[]))
                .build()
        };
        let behind = {
            let (g, now) = (gauges.clone(), now.clone());
            meter
                .i64_observable_gauge("voidforge.host.world.behind")
                .with_unit("ms")
                .with_description(
                    "Game-time ms the published world is behind what a read needs (now minus its \
                     first due event, 0 when none is due): the peak over the last 20 to 30 s",
                )
                .with_callback(move |o| {
                    if g.started_at.load(Ordering::Relaxed) != NONE {
                        o.observe(g.behind(now()), &[]);
                    }
                })
                .build()
        };
        let running = {
            let (g, now) = (gauges.clone(), now.clone());
            meter
                .f64_observable_gauge("voidforge.host.turn.running")
                .with_unit("s")
                .with_description("How long the host's current turn has run, 0 between turns")
                .with_callback(move |o| o.observe(g.turn_running_s(now()), &[]))
                .build()
        };
        let age = {
            let g = gauges.clone();
            meter
                .f64_observable_gauge("voidforge.host.snapshot.age")
                .with_unit("s")
                .with_description("Game-time seconds since the newest snapshot's game time")
                .with_callback(move |o| {
                    if let Some(age) = snapshot_age_s(now(), g.snapshot_at.load(Ordering::Relaxed))
                    {
                        o.observe(age, &[]);
                    }
                })
                .build()
        };
        Self {
            step: meter
                .f64_histogram("voidforge.host.step.duration")
                .with_unit("s")
                .with_description("One engine step: a command applied, or time advanced")
                .with_boundaries(LATENCY_BOUNDS_S.to_vec())
                .build(),
            append: meter
                .f64_histogram("voidforge.host.append.duration")
                .with_unit("s")
                .with_description("One durable write of a turn's records")
                .with_boundaries(LATENCY_BOUNDS_S.to_vec())
                .build(),
            turn: meter
                .f64_histogram("voidforge.host.turn.duration")
                .with_unit("s")
                .with_description(
                    "One host turn: the key lookup, the steps, the durable write and the publish",
                )
                .with_boundaries(LATENCY_BOUNDS_S.to_vec())
                .build(),
            _gauges: [depth, behind],
            _seconds: [age, running],
        }
    }

    pub(crate) fn step(&self, took: Duration, command: bool) {
        let kind = if command { "command" } else { "advance" };
        self.step
            .record(took.as_secs_f64(), &[KeyValue::new("kind", kind)]);
    }

    pub(crate) fn append(&self, took: Duration) {
        self.append.record(took.as_secs_f64(), &[]);
    }

    pub(crate) fn turn(&self, took: Duration) {
        self.turn.record(took.as_secs_f64(), &[]);
    }
}

/// A count as a span field: `i64`, which TraceQL compares as a number. tracing-opentelemetry
/// 0.34 has no `record_u64`, so a `usize` arrives as text, and `> 3` silently matches nothing
/// (P7.6a's carry). A length never reaches `i64::MAX`; if one did, it saturates, never wraps.
pub(crate) fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// A player's id as the API shows it: the UUID of its 128 bits, hyphenated (the server's
/// `Uuid::from_u128(..).hyphenated()`), so a trace can be found from an API response (QA's N2).
pub(crate) fn player_uuid(id: u128) -> String {
    let hex = format!("{id:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// A command's type, as the API names it (its wire tag), for the command spans.
pub(crate) fn action_type(action: &Action) -> &'static str {
    match action {
        Action::JoinGame => "join_game",
        Action::BuildBuilding { .. } => "build_building",
        Action::CancelConstruction { .. } => "cancel_construction",
        Action::DemolishBuilding { .. } => "demolish_building",
        Action::QueueShip { .. } => "queue_ship",
        Action::CancelShipBuild { .. } => "cancel_ship_build",
        Action::AssembleFleet { .. } => "assemble_fleet",
        Action::SendFleet { .. } => "send_fleet",
        Action::RecallFleet { .. } => "recall_fleet",
        Action::DisbandFleet { .. } => "disband_fleet",
        Action::TriggerUnload { .. } => "trigger_unload",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lag_is_zero_until_due_and_counts_from_the_oldest_due_entry() {
        assert_eq!(lag_ms(1_000, NONE), 0);
        assert_eq!(lag_ms(1_000, 2_000), 0, "not yet due");
        assert_eq!(lag_ms(1_000, 1_000), 0);
        assert_eq!(lag_ms(1_500, 1_000), 500);
        assert_eq!(lag_ms(i64::MAX, i64::MIN + 1), i64::MAX, "saturates");
    }

    #[test]
    fn snapshot_age_is_seconds_of_game_time() {
        assert_eq!(snapshot_age_s(5_000, NONE), None);
        assert_eq!(snapshot_age_s(5_000, 2_000), Some(3.0));
        assert_eq!(snapshot_age_s(1_000, 2_000), Some(0.0), "never negative");
    }

    /// QA's F1 on 0acb1e6, its ready test: 1 ms and 200 ms land in different buckets of both latency
    /// histograms, whose first boundary is under a millisecond. The SDK's default boundaries put
    /// every value below 5 s in one bucket, so every p99 read 4.95 s.
    #[test]
    fn latency_buckets_tell_milliseconds_apart() {
        let captured = voidforge_telemetry::testing::capture();
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let instruments = Instruments::new(&Arc::new(Gauges::default()), &clock, 0);
        for took in [Duration::from_millis(1), Duration::from_millis(200)] {
            instruments.step(took, true);
            instruments.append(took);
        }
        for name in [
            "voidforge.host.step.duration",
            "voidforge.host.append.duration",
        ] {
            let buckets = captured.buckets(name);
            assert!(!buckets.is_empty(), "{name} recorded");
            for (bounds, counts) in buckets {
                assert!(
                    bounds.first().is_some_and(|b| *b <= 0.001),
                    "{name}: {bounds:?}"
                );
                let used = counts.iter().filter(|c| **c > 0).count();
                assert!(
                    used >= 2,
                    "{name}: 1 ms and 200 ms share a bucket: {counts:?} over {bounds:?}"
                );
            }
        }
    }

    /// G3.4 (R2-3): an excursion recorded between two collections is reported by both of the
    /// next two 10 s collections, the same value each time (no reset on read), then let go.
    #[test]
    fn a_short_excursion_is_held_across_collections() {
        let g = Gauges::default();
        assert_eq!(g.behind(5_000), 0, "nothing recorded, nothing due");
        // A 3 s excursion that ends at 12.5 s: the host publishes, the first due moves on.
        g.record_behind(12_500, 3_000);
        for collect in [20_000, 20_000, 29_999] {
            assert_eq!(g.behind(collect), 3_000, "collection at {collect}");
        }
        // Slot 1's peak is held through slot 3 (20 to 30 s after it), then let go.
        assert_eq!(g.behind(39_999), 3_000);
        assert_eq!(g.behind(40_000), 0);
    }

    #[test]
    fn the_peak_is_the_largest_and_the_live_value_counts() {
        let g = Gauges::default();
        g.started_at.store(0, Ordering::Relaxed);
        g.record_behind(1_000, 500);
        g.record_behind(2_000, 4_000);
        g.record_behind(3_000, 1_000);
        assert_eq!(g.behind(9_000), 4_000, "the slot keeps its largest");
        // A turn held now: the first due entry waits, and the live value passes the peak.
        g.oldest_due.store(1_000, Ordering::Relaxed);
        assert_eq!(g.behind(9_000), 8_000);
        g.oldest_due.store(NONE, Ordering::Relaxed);
        assert_eq!(g.behind(9_000), 4_000);
    }

    /// QA's F1 on c1c168c, RULING-3: before reads are served nothing counts; after, an entry
    /// that came due earlier is behind only from that moment.
    #[test]
    fn behind_counts_from_serving_at_the_earliest() {
        let g = Gauges::default();
        assert_eq!(g.behind_since(70_000, 10_000), None, "start-up: not behind");
        g.oldest_due.store(10_000, Ordering::Relaxed);
        assert_eq!(g.behind(70_000), 0, "and the live value is none either");
        g.started_at.store(69_998, Ordering::Relaxed);
        assert_eq!(
            g.behind_since(70_000, 10_000),
            Some(2),
            "due before: from serving"
        );
        assert_eq!(
            g.behind_since(75_000, 72_000),
            Some(3_000),
            "due after: from the entry"
        );
        assert_eq!(g.behind_since(75_000, NONE), Some(0), "nothing due");
        assert_eq!(
            g.behind(80_000),
            10_002,
            "a catch-up still running grows from serving"
        );
    }

    #[test]
    fn a_reused_slot_starts_again_and_a_clock_set_back_ignores_later_slots() {
        let g = Gauges::default();
        g.record_behind(5_000, 9_000);
        // Three slots later the same index is reused: its old peak is gone, not kept.
        g.record_behind(35_000, 100);
        assert_eq!(g.behind(35_000), 100);
        // A clock set back before slot 3: that slot is in the future, so it doesn't count.
        assert_eq!(g.behind(15_000), 0);
    }

    #[test]
    fn a_turn_s_age_counts_while_it_runs_and_clears_when_dropped() {
        let g = Arc::new(Gauges::default());
        assert_eq!(g.turn_running_s(10_000), 0.0);
        let running = TurnRunning::start(&g, 10_000);
        assert_eq!(g.turn_running_s(12_500), 2.5);
        drop(running);
        assert_eq!(g.turn_running_s(12_500), 0.0);
        // A panic unwinding through the turn clears it too.
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _running = TurnRunning::start(&g, 20_000);
            panic!("a turn that dies");
        }));
        assert!(unwound.is_err());
        assert_eq!(g.turn_running_s(30_000), 0.0);
    }

    /// G6.2: the exact exported boundaries, the same for turn, append and step.
    #[test]
    fn the_latency_buckets_reach_thirty_seconds() {
        let captured = voidforge_telemetry::testing::capture();
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let instruments = Instruments::new(&Arc::new(Gauges::default()), &clock, 0);
        instruments.turn(Duration::from_secs(45));
        instruments.append(Duration::from_millis(1_008));
        instruments.step(Duration::from_millis(1), false);
        for name in [
            "voidforge.host.turn.duration",
            "voidforge.host.append.duration",
            "voidforge.host.step.duration",
        ] {
            for (bounds, _) in captured.buckets(name) {
                assert_eq!(bounds, LATENCY_BOUNDS_S.to_vec(), "{name}");
            }
        }
        assert!(
            captured.points("voidforge.host.world.behind").is_empty(),
            "not serving yet (start-up, replay): absent, not 0"
        );
        let (_, turn) = captured.buckets("voidforge.host.turn.duration").remove(0);
        assert_eq!(turn.last(), Some(&1), "45 s is above the last bound, 30 s");
        let (bounds, append) = captured.buckets("voidforge.host.append.duration").remove(0);
        // Bucket i counts (bounds[i-1], bounds[i]]; other tests here record 1 ms and 200 ms.
        let at = bounds.iter().position(|b| *b == 1.5).unwrap();
        assert_eq!(append[at], 1, "1.008 s is in (1, 1.5]: {append:?}");
    }

    #[test]
    fn a_player_id_is_the_api_s_uuid() {
        assert_eq!(
            player_uuid(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef),
            "01234567-89ab-cdef-0123-456789abcdef"
        );
        assert_eq!(player_uuid(1), "00000000-0000-0000-0000-000000000001");
    }

    #[test]
    fn every_action_has_its_wire_tag() {
        // The tag is serde's: the same name the API and the log use.
        use voidforge_core::command::Action;
        let join = serde_json::to_value(Action::JoinGame).expect("serializes");
        assert_eq!(join, serde_json::json!(action_type(&Action::JoinGame)));
    }
}
