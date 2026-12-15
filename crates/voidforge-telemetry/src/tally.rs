//! [`Tally`] (P7.4, D-079): one WARN a window per key, and the window's count said when it ends (a window cut short by the process's exit loses it).
//!
//! D-054's pattern (log the first, count the rest, put the count on the next line) never reports
//! the last window of a burst that stops: nothing comes after it to carry the count. P7.3's M1 fixed
//! the same for the export watch with a timer; this is that timer, for any repeated line:
//! - the first event of a key after a quiet window is said at once, in the caller's span, with
//!   `count` 1;
//! - later events in the window are counted, and a timer of the key's own says the count when the
//!   window ends, then keeps the window: events after it are counted again;
//! - the timer sleeps, never polls, and ends once nothing is held; one per key at most.
//!
//! The caller owns the line: [`Tally`] calls its `say(key, count)`, which logs a fixed message
//! with fixed fields. The timer's line is logged on the timer's thread, outside any span.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The window: one line a minute per key at most.
pub const EVERY: Duration = Duration::from_secs(60);

/// Says one line: the key, and how many events it stands for.
pub type Say = Arc<dyn Fn(&'static str, u64) + Send + Sync>;

#[derive(Debug, Default, Clone, Copy)]
struct Key {
    last_line: Option<Instant>,
    held: u64,
    armed: bool,
}

/// Rate-limited lines, keyed by a fixed label (a refusal code, a database operation).
pub struct Tally {
    every: Duration,
    say: Say,
    keys: Mutex<HashMap<&'static str, Key>>,
}

impl std::fmt::Debug for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tally")
            .field("every", &self.every)
            .finish_non_exhaustive()
    }
}

impl Tally {
    /// A tally with [`EVERY`] as its window.
    pub fn new(say: impl Fn(&'static str, u64) + Send + Sync + 'static) -> Arc<Self> {
        Self::with_window(EVERY, say)
    }

    /// A tally whose window is `every` (shorter in tests).
    pub fn with_window(
        every: Duration,
        say: impl Fn(&'static str, u64) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            every,
            say: Arc::new(say),
            keys: Mutex::new(HashMap::new()),
        })
    }

    fn keys(&self) -> std::sync::MutexGuard<'_, HashMap<&'static str, Key>> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One event of `key`, now.
    pub fn record(self: &Arc<Self>, key: &'static str) {
        self.record_at(key, Instant::now());
    }

    /// One event of `key` at `now`.
    pub fn record_at(self: &Arc<Self>, key: &'static str, now: Instant) {
        if self.first_at(key, now) {
            (self.say)(key, 1);
        }
    }

    /// One event of `key`, now; `true` if the caller is to say it now, with its own fields
    /// (`count` 1). The window's later events are counted and said by the timer, with `say`.
    pub fn first(self: &Arc<Self>, key: &'static str) -> bool {
        self.first_at(key, Instant::now())
    }

    /// [`Tally::first`] at `now`.
    pub fn first_at(self: &Arc<Self>, key: &'static str, now: Instant) -> bool {
        let (say_now, arm) = {
            let mut keys = self.keys();
            let state = keys.entry(key).or_default();
            let quiet = state
                .last_line
                .is_none_or(|last| now.saturating_duration_since(last) >= self.every);
            if quiet && state.held == 0 {
                state.last_line = Some(now);
                (true, false)
            } else {
                state.held += 1;
                let arm = !state.armed;
                state.armed = true;
                (false, arm)
            }
        };
        if arm {
            self.arm(key);
        }
        say_now
    }

    /// Starts `key`'s timer.
    fn arm(self: &Arc<Self>, key: &'static str) {
        let tally = Arc::clone(self);
        // The timer's line goes where the recording thread's would: its dispatcher, the global
        // one unless a scoped one is set (a test's).
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let spawned = std::thread::Builder::new()
            .name("voidforge-tally".to_owned())
            .spawn(move || tracing::dispatcher::with_default(&dispatch, || tally.wake(key)));
        if spawned.is_err() {
            // Without a thread, say the held count now rather than lose it.
            let held = {
                let mut keys = self.keys();
                let state = keys.entry(key).or_default();
                state.armed = false;
                state.last_line = Some(Instant::now());
                std::mem::take(&mut state.held)
            };
            if held > 0 {
                (self.say)(key, held);
            }
        }
    }

    /// The timer: sleeps to the window's end, says the held count, and ends once nothing is held.
    fn wake(&self, key: &'static str) {
        loop {
            let due = {
                let mut keys = self.keys();
                let state = keys.entry(key).or_default();
                if state.held == 0 {
                    state.armed = false;
                    return;
                }
                state
                    .last_line
                    .map_or_else(Instant::now, |last| last + self.every)
            };
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let held = {
                let mut keys = self.keys();
                let state = keys.entry(key).or_default();
                let now = Instant::now();
                if state
                    .last_line
                    .is_some_and(|last| now.saturating_duration_since(last) < self.every)
                {
                    continue;
                }
                state.last_line = Some(now);
                std::mem::take(&mut state.held)
            };
            if held > 0 {
                (self.say)(key, held);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Said = Arc<Mutex<Vec<(&'static str, u64)>>>;

    fn tally(every: Duration) -> (Arc<Tally>, Said) {
        let said: Said = Arc::default();
        let sink = said.clone();
        let tally = Tally::with_window(every, move |key, count| {
            sink.lock().unwrap().push((key, count));
        });
        (tally, said)
    }

    fn take(said: &Said) -> Vec<(&'static str, u64)> {
        std::mem::take(&mut *said.lock().unwrap())
    }

    fn wait_for(said: &Said, until: Instant) {
        while said.lock().unwrap().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_first_event_is_said_at_once_and_the_rest_are_counted() {
        let (tally, said) = tally(Duration::from_secs(60));
        let t0 = Instant::now();
        for i in 0..20 {
            tally.record_at("invalid_invite", t0 + Duration::from_millis(i));
        }
        assert_eq!(
            take(&said),
            [("invalid_invite", 1)],
            "one line in the window"
        );
    }

    /// R1: a burst that stops still has its last window's count said, with nothing after it.
    #[test]
    fn a_burst_that_stops_has_its_count_said_when_the_window_ends() {
        let every = Duration::from_millis(200);
        let (tally, said) = tally(every);
        let t0 = Instant::now();
        for _ in 0..20 {
            tally.record_at("invalid_invite", Instant::now());
        }
        assert_eq!(take(&said), [("invalid_invite", 1)]);
        std::thread::sleep(every / 2);
        assert!(take(&said).is_empty(), "not before the window ends");
        wait_for(&said, t0 + every + Duration::from_millis(500));
        assert_eq!(take(&said), [("invalid_invite", 19)], "the held count");
        assert!(Instant::now() >= t0 + every);
        std::thread::sleep(every * 2);
        assert!(take(&said).is_empty(), "said once");
        assert!(!tally.keys()["invalid_invite"].armed, "the timer ended");
    }

    #[test]
    fn a_continuing_burst_is_said_once_a_window_with_its_count() {
        let every = Duration::from_millis(150);
        let (tally, said) = tally(every);
        let t0 = Instant::now();
        while Instant::now() < t0 + every * 2 + every / 2 {
            tally.record("operation");
            std::thread::sleep(Duration::from_millis(10));
        }
        let lines = take(&said);
        assert_eq!(lines.len(), 3, "the first, then one per window: {lines:?}");
        assert_eq!(lines[0], ("operation", 1));
        assert!(lines[1..].iter().all(|&(_, n)| n > 1), "{lines:?}");
    }

    #[test]
    fn first_leaves_the_first_line_to_the_caller_and_counts_the_rest() {
        let every = Duration::from_millis(150);
        let (tally, said) = tally(every);
        assert!(tally.first("append"));
        assert!(!tally.first("append"));
        assert!(!tally.first("append"));
        assert!(take(&said).is_empty(), "the caller said the first");
        wait_for(&said, Instant::now() + every + Duration::from_millis(500));
        assert_eq!(take(&said), [("append", 2)]);
    }

    #[test]
    fn keys_keep_their_own_windows() {
        let (tally, said) = tally(Duration::from_secs(60));
        let t0 = Instant::now();
        tally.record_at("append", t0);
        tally.record_at("keys", t0);
        tally.record_at("append", t0);
        assert_eq!(take(&said), [("append", 1), ("keys", 1)]);
    }

    #[test]
    fn after_a_quiet_window_the_first_event_is_said_at_once_again() {
        let (tally, said) = tally(Duration::from_secs(60));
        let t0 = Instant::now();
        tally.record_at("k", t0);
        tally.record_at("k", t0 + Duration::from_secs(61));
        assert_eq!(take(&said), [("k", 1), ("k", 1)]);
    }
}
