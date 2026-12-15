//! Slow database calls, in our own words (P7.4's D5 and D6, D-079).
//!
//! The store reports each host call's and account lookup's time, and each acquire's
//! ([`voidforge_store::timing`]); sqlx's own slow-statement and slow-acquire WARNs are at debug.
//! Over [`SLOW`], a call is a WARN `a database call was slow` and an acquire a WARN `database
//! connections are slow to acquire`, each with its fixed `operation` and `elapsed_ms`, logged
//! inline so it lands in the call's span (`host.keys`, `host.append`, `host.snapshot`,
//! `api.request`). At most one a minute per operation ([`Tally`]); the window's count is said when
//! it ends. Like sqlx's, the line comes once the call returns: a call still stuck says nothing
//! yet (live detection is P7.6b's `world.behind`).

use std::sync::Arc;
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
    let calls = Tally::new(|operation, count| {
        tracing::warn!(operation, count, "a database call was slow");
    });
    let acquires = Tally::new(|operation, count| {
        tracing::warn!(operation, count, "database connections are slow to acquire");
    });
    Observe(Arc::new(move |wait, operation, elapsed| {
        if elapsed < slow {
            return;
        }
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        match wait {
            Wait::Call => {
                if calls.first(operation) {
                    tracing::warn!(operation, elapsed_ms, count = 1, "a database call was slow");
                }
            }
            Wait::Acquire => {
                if acquires.first(operation) {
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
}
