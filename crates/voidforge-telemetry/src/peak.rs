//! A held peak (D-082, moved here by P7.6c, D-083): the largest value recorded in the last two
//! to three 10 s slots, so a short excursion between two 10 s exports still reaches one. Atomics
//! only: [`Peak::record`] and [`Peak::read`] take no lock and do no I/O, so a metrics callback
//! can read it while the writer is held anywhere. No reset on read: every collection (a flush, a
//! second reader) sees the same value.
//!
//! Time is the caller's, in ms: the host's game time for `world.behind`, a monotonic clock for
//! a pool's waiting count. A slot is identified by its number, so a slot reused after 30 s starts
//! again, and slots after `now` (a clock set back) are ignored.

use std::sync::atomic::{AtomicI64, Ordering};

/// The latency histograms' bucket boundaries, in seconds (D-082's, shared since P7.6c): from 0.1
/// ms to 30 s, so a step's sub-millisecond time and an append's few milliseconds each land in
/// buckets of their own, and between 0.5 and 30 s close enough that a slow database's 1 s call
/// doesn't read 2.4 s. A histogram whose waits can reach a 30 s timeout adds a bound above it.
pub const LATENCY_BOUNDS_S: [f64; 25] = [
    0.0001, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 0.75, 1.0,
    1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 15.0, 30.0,
];

/// The length of one slot, ms.
pub const SLOT_MS: i64 = 10_000;
/// How many slots are kept: a peak is held 20 to 30 s.
pub const SLOTS: usize = 3;

/// A slot never used.
const NO_SLOT: i64 = i64::MIN;

/// The peaks of the last [`SLOTS`] slots: per slot, its number and the largest value in it.
#[derive(Debug)]
pub struct Peak([(AtomicI64, AtomicI64); SLOTS]);

impl Default for Peak {
    fn default() -> Self {
        Self(std::array::from_fn(|_| {
            (AtomicI64::new(NO_SLOT), AtomicI64::new(0))
        }))
    }
}

impl Peak {
    /// Records `value` at time `now` (ms), in `now`'s slot.
    pub fn record(&self, now: i64, value: i64) {
        let slot = now.div_euclid(SLOT_MS);
        let (id, peak) = &self.0[index(slot)];
        if id.load(Ordering::SeqCst) == slot {
            peak.fetch_max(value, Ordering::SeqCst);
        } else {
            // A new slot: its first value, then its number, so a reader never pairs the new
            // number with the old slot's peak.
            peak.store(value, Ordering::SeqCst);
            id.store(slot, Ordering::SeqCst);
        }
    }

    /// The larger of `live` and the peaks recorded in the last [`SLOTS`] slots before `now`.
    #[must_use]
    pub fn read(&self, now: i64, live: i64) -> i64 {
        let slot = now.div_euclid(SLOT_MS);
        let oldest = slot.saturating_sub(i64::try_from(SLOTS).unwrap_or(i64::MAX) - 1);
        self.0
            .iter()
            .filter(|(id, _)| (oldest..=slot).contains(&id.load(Ordering::SeqCst)))
            .map(|(_, peak)| peak.load(Ordering::SeqCst))
            .fold(live, i64::max)
    }
}

fn index(slot: i64) -> usize {
    usize::try_from(slot.rem_euclid(i64::try_from(SLOTS).unwrap_or(i64::MAX))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_held_20_to_30_s_and_no_longer() {
        let p = Peak::default();
        assert_eq!(p.read(0, 0), 0, "nothing recorded");
        p.record(5_000, 50);
        assert_eq!(p.read(5_000, 0), 50);
        assert_eq!(
            p.read(15_000, 0),
            50,
            "a collection 10 s later still sees it"
        );
        assert_eq!(p.read(29_999, 0), 50, "held to the end of the third slot");
        assert_eq!(
            p.read(30_000, 0),
            0,
            "gone once its slot is out of the window"
        );
        assert_eq!(p.read(5_000, 70), 70, "the live value counts");
    }

    #[test]
    fn a_reused_slot_starts_again_and_a_clock_set_back_ignores_later_slots() {
        let p = Peak::default();
        p.record(1_000, 900);
        p.record(31_000, 10);
        assert_eq!(p.read(31_000, 0), 10, "the slot of 30 s ago starts again");
        assert_eq!(p.read(1_000, 0), 0, "a slot after now is ignored");
        p.record(31_500, 20);
        p.record(31_600, 5);
        assert_eq!(p.read(31_600, 0), 20, "a slot keeps its largest");
    }
}
