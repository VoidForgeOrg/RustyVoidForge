//! Slow database calls, in our own words (P7.4's D5 and D6, D-079).
//!
//! The store reports each host call's and account lookup's time, and each acquire's
//! ([`voidforge_store::timing`]); sqlx's own slow-statement and slow-acquire WARNs are at debug.
//! Over [`SLOW`], a call is a WARN `a database call was slow` and an acquire a WARN `database
//! connections are slow to acquire`, each with its fixed `operation` and `elapsed_ms`, logged
//! inline so it lands in the call's span (`host.keys`, `host.append`, `host.snapshot`,
//! `api.request`). At most one a minute per operation ([`Tally`]); the window's count is said when
//! it ends, with
//! `max_ms`, the longest of the waits it counted (R1's N1). Like sqlx's, the line comes once the
//! call returns: a call still stuck says nothing yet (live detection is P7.6b's `world.behind`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use voidforge_store::timing::{Observe, Wait};
use voidforge_telemetry::tally::Tally;

/// A call or acquire this long or longer is slow: sqlx's own default for statements.
pub const SLOW: Duration = Duration::from_secs(1);

/// The hook `serve` gives the host's log and the account store.
#[must_use]
pub fn observe() -> Observe {
    observe_over(SLOW)
}

/// [`observe`] with its threshold, for tests.
#[must_use]
pub fn observe_over(slow: Duration) -> Observe {
    observe_within(slow, voidforge_telemetry::tally::EVERY)
}

/// [`observe_over`] with its window, for tests.
#[must_use]
pub fn observe_within(slow: Duration, window: Duration) -> Observe {
    // The longest held wait per operation in the current window, said with the window's count.
    let call_max = Held::default();
    let acquire_max = Held::default();
    let calls = {
        let max = call_max.clone();
        Tally::with_window(window, move |operation, count| {
            let max_ms = max.take(operation);
            tracing::warn!(operation, count, max_ms, "a database call was slow");
        })
    };
    let acquires = {
        let max = acquire_max.clone();
        Tally::with_window(window, move |operation, count| {
            let max_ms = max.take(operation);
            tracing::warn!(
                operation,
                count,
                max_ms,
                "database connections are slow to acquire"
            );
        })
    };
    Observe(Arc::new(move |wait, operation, elapsed| {
        if elapsed < slow {
            return;
        }
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        match wait {
            // Held before the count, so the window that counts it also says it; a wait that opens
            // a window is said on its own line, and leaves nothing held.
            Wait::Call => {
                call_max.hold(operation, elapsed_ms);
                if calls.first(operation) {
                    call_max.take(operation);
                    tracing::warn!(operation, elapsed_ms, count = 1, "a database call was slow");
                }
            }
            Wait::Acquire => {
                acquire_max.hold(operation, elapsed_ms);
                if acquires.first(operation) {
                    acquire_max.take(operation);
                    tracing::warn!(
                        operation,
                        elapsed_ms,
                        count = 1,
                        "database connections are slow to acquire"
                    );
                }
            }
        }
    }))
}

/// The longest wait held per operation, until the window's line takes it.
#[derive(Clone, Default)]
struct Held(Arc<Mutex<HashMap<&'static str, u64>>>);

impl Held {
    fn hold(&self, operation: &'static str, elapsed_ms: u64) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let max = held.entry(operation).or_default();
        *max = (*max).max(elapsed_ms);
    }

    fn take(&self, operation: &'static str) -> u64 {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.remove(operation).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn slow_calls_and_acquires_are_one_warning_each_per_operation() {
        let lines = Lines::default();
        let sink = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let observe = observe_over(Duration::from_secs(1));
            let at = |ms| Duration::from_millis(ms);
            (observe.0)(Wait::Call, "append", at(999));
            (observe.0)(Wait::Call, "append", at(1_500));
            (observe.0)(Wait::Call, "append", at(2_000));
            (observe.0)(Wait::Call, "keys", at(1_000));
            (observe.0)(Wait::Acquire, "account_lookup", at(1_200));
        });
        let logged = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
        let count = |text: &str| logged.lines().filter(|l| l.contains(text)).count();
        assert_eq!(
            count("a database call was slow operation=\"append\" elapsed_ms=1500 count=1"),
            1,
            "{logged}"
        );
        assert_eq!(
            count("a database call was slow operation=\"keys\" elapsed_ms=1000"),
            1,
            "{logged}"
        );
        assert_eq!(
            count(
                "database connections are slow to acquire operation=\"account_lookup\" elapsed_ms=1200"
            ),
            1,
            "{logged}"
        );
        assert_eq!(
            count(" WARN "),
            3,
            "under the threshold and the window's rest: {logged}"
        );
    }

    /// R1's N1: the window's line says its count and the longest of the waits it counted.
    #[test]
    fn the_window_s_line_says_the_longest_wait_it_counted() {
        let lines = Lines::default();
        let sink = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        let window = Duration::from_millis(200);
        tracing::subscriber::with_default(subscriber, || {
            let observe = observe_within(Duration::from_secs(1), window);
            let at = |ms| Duration::from_millis(ms);
            (observe.0)(Wait::Call, "append", at(5_000)); // the first: its own line
            (observe.0)(Wait::Call, "append", at(1_100));
            (observe.0)(Wait::Call, "append", at(2_700));
            (observe.0)(Wait::Call, "append", at(1_300));
            (observe.0)(Wait::Acquire, "keys", at(1_400));
            (observe.0)(Wait::Acquire, "keys", at(3_100));
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let logged = loop {
            let logged = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
            if logged.lines().count() >= 4 || std::time::Instant::now() > deadline {
                break logged;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let count = |text: &str| logged.lines().filter(|l| l.contains(text)).count();
        assert_eq!(
            count("a database call was slow operation=\"append\" count=3 max_ms=2700"),
            1,
            "{logged}"
        );
        assert_eq!(
            count(
                "database connections are slow to acquire operation=\"keys\" count=1 max_ms=3100"
            ),
            1,
            "{logged}"
        );
    }
}
