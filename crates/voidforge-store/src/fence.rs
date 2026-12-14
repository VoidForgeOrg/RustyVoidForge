//! The write fence (P7.3, D-078): once `serve` loses the universe's lock, another serve may take
//! the universe, so this process must not append or snapshot again. Before P7.3 the process exit
//! was the fence (D-065). Now [`WriteFence::close`] is, so the telemetry can be flushed before the
//! exit without the host writing meanwhile.
//!
//! Every write the host makes goes through a [`PgLog`](crate::log::PgLog) built with
//! [`PgLog::fenced`](crate::log::PgLog::fenced). Each write holds a [`Writing`] guard from before
//! its first statement until it ends, and checks the fence again just before `COMMIT`: a write that
//! finds the fence closed rolls back. `close` flips the flag at once, then waits, bounded, for the
//! writes in flight to end.
//!
//! **The residual window (a known limit, D-078):** a write whose pre-commit check passed just
//! before the flag flipped still commits while `close` waits. Before P7.3 the same commit raced the
//! exit; the fence narrows that (a write not yet at its check now rolls back) and widens nothing.
//! The lock loss itself happened at an unknown moment before the watch noticed it.
//!
//! The fence is a `std` mutex and condvar, not a tokio one: the host writes from its own thread
//! and runtime, and `serve` closes the fence from another.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The writes allowed so far, and whether more may start.
#[derive(Debug, Default)]
struct State {
    closed: bool,
    in_flight: u32,
}

/// The fence: open until [`close`](Self::close), closed for good after.
#[derive(Debug, Default)]
pub struct WriteFence {
    state: Mutex<State>,
    idle: Condvar,
}

/// A write refused by a closed fence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("fenced: the universe's lock was lost, so no write may start or commit")]
pub struct Fenced;

/// Whether `close` saw every write in flight end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// No write is in flight, and none can start or commit.
    Established,
    /// The bound passed with writes still in flight (for example, an append blocked on a lock in
    /// Postgres). None of them can commit after its pre-commit check, but they haven't ended.
    StillInFlight(u32),
}

impl WriteFence {
    /// An open fence.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // The state is two plain fields, each always valid, so a panic elsewhere can't break it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a write: refused once the fence is closed. Hold the guard until the write ends.
    ///
    /// # Errors
    /// [`Fenced`] once [`close`](Self::close) has run.
    pub fn enter(self: &Arc<Self>) -> Result<Writing, Fenced> {
        let mut state = self.lock();
        if state.closed {
            return Err(Fenced);
        }
        state.in_flight += 1;
        Ok(Writing(self.clone()))
    }

    /// Whether the fence is closed: a write checks it just before `COMMIT`.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Closes the fence at once, so no write starts or commits from now on. Doesn't wait.
    pub fn close_now(&self) {
        self.lock().closed = true;
    }

    /// Closes the fence, then waits at most `bound` for the writes in flight to end.
    #[must_use]
    pub fn close(&self, bound: Duration) -> Closed {
        let deadline = Instant::now() + bound;
        let mut state = self.lock();
        state.closed = true;
        while state.in_flight > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Closed::StillInFlight(state.in_flight);
            }
            state = self
                .idle
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        Closed::Established
    }
}

/// One write in flight; dropping it ends the write.
#[derive(Debug)]
#[must_use = "the write counts as in flight only while the guard lives"]
pub struct Writing(Arc<WriteFence>);

impl Writing {
    /// The fence's pre-commit check.
    ///
    /// # Errors
    /// [`Fenced`] if the fence closed after this write started.
    pub fn check(&self) -> Result<(), Fenced> {
        if self.0.is_closed() {
            Err(Fenced)
        } else {
            Ok(())
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.in_flight -= 1;
        if state.in_flight == 0 {
            self.0.idle.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn a_closed_fence_refuses_new_writes_and_fails_their_check() {
        let fence = WriteFence::new();
        let early = fence.enter().expect("open");
        assert_eq!(early.check(), Ok(()));
        fence.close_now();
        assert_eq!(
            early.check(),
            Err(Fenced),
            "the pre-commit check sees the flag"
        );
        assert!(fence.enter().is_err(), "no write starts after close");
        drop(early);
        assert_eq!(fence.close(Duration::ZERO), Closed::Established);
    }

    #[test]
    fn close_waits_for_the_write_in_flight_and_no_longer_than_its_bound() {
        let fence = WriteFence::new();
        let writing = fence.enter().unwrap();
        let started = Instant::now();
        assert_eq!(
            fence.close(Duration::from_millis(100)),
            Closed::StillInFlight(1)
        );
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(100) && waited < Duration::from_secs(1));
        let ends = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            drop(writing);
        });
        assert_eq!(fence.close(Duration::from_secs(5)), Closed::Established);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "woken, not timed out"
        );
        ends.join().unwrap();
    }

    #[test]
    fn an_open_fence_with_nothing_in_flight_closes_at_once() {
        assert_eq!(WriteFence::new().close(Duration::ZERO), Closed::Established);
    }
}
