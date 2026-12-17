//! Panics without their payload (the Phase 7 gate, QA's and R1's G-4; D-086).
//!
//! A panic's message can quote whatever the code was holding: an `expect` on a value, or the
//! `Debug` text of what failed. std's default hook prints it to stderr, and a `JoinError`'s
//! `Display` repeats it, so it would reach serve's exit line, the API's `error` field, Loki and a
//! span event. Here a panic is named by its location only:
//! - [`install`] replaces std's hook with one that prints `thread '…' panicked at <file>:<line>`
//!   (and a backtrace when `RUST_BACKTRACE` asks for one: frames, never the payload), and records
//!   the location against the panicking tokio task;
//! - [`joined`] renders a failed task's `JoinError` from that record: `panicked at <file>:<line>`
//!   or `was cancelled`, never the payload.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use tokio::task::{Id, JoinError};

/// The most panic locations held for tasks not joined yet. A task that panics and is never joined
/// through [`joined`] leaves its entry; the oldest goes first.
const HELD: usize = 64;

static LOCATIONS: Mutex<VecDeque<(Id, String)>> = Mutex::new(VecDeque::new());

/// Installs the payload-free panic hook for the whole process. Idempotent in effect: a second
/// call replaces the hook with the same one.
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map_or_else(
            || "an unknown location".to_owned(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        eprintln!("thread '{name}' panicked at {at} (its message is withheld, D-086)");
        let backtrace = std::backtrace::Backtrace::capture();
        if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            eprintln!("{backtrace}");
        }
        if let Some(id) = tokio::task::try_id() {
            record(id, at);
        }
    }));
}

fn record(id: Id, at: String) {
    let mut held = LOCATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if held.len() >= HELD {
        held.pop_front();
    }
    held.push_back((id, at));
}

fn take(id: Id) -> Option<String> {
    let mut held = LOCATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let i = held.iter().position(|(held_id, _)| *held_id == id)?;
    held.remove(i).map(|(_, at)| at)
}

/// A failed task, for a log line or telemetry: `panicked at <file>:<line>` (the location the
/// hook recorded, or "an unrecorded location" without [`install`]), or `was cancelled`. Never
/// the panic's payload.
#[must_use]
pub fn joined(e: &JoinError) -> String {
    if e.is_panic() {
        let at = take(e.id()).unwrap_or_else(|| "an unrecorded location".to_owned());
        format!("panicked at {at}")
    } else {
        "was cancelled".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "canary-panic-secret@example.test";
    /// Set in a child run of [`the_hook_prints_the_location_not_the_payload`]: `hook` or `std`.
    const CHILD: &str = "VOIDFORGE_PANICS_TEST_CHILD";

    /// The hook's own stderr line names the location, never the payload, which std's default
    /// hook prints. A hook writes to the process's stderr, so the test runs itself as a child.
    #[test]
    fn the_hook_prints_the_location_not_the_payload() {
        if let Some(mode) = std::env::var_os(CHILD) {
            if mode == "hook" {
                install();
            }
            let _ = std::thread::Builder::new()
                .name("boom".to_owned())
                .spawn(|| panic!("{SECRET}"))
                .unwrap()
                .join();
            return;
        }
        let run = |mode: &str| {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "panics::tests::the_hook_prints_the_location_not_the_payload",
                    "--exact",
                    "--nocapture",
                ])
                .env(CHILD, mode)
                .env_remove("RUST_BACKTRACE")
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stderr).into_owned()
        };
        // The control: std's own hook prints the payload, and the child's stderr is read.
        let std_line = run("std");
        assert!(std_line.contains(SECRET), "control: {std_line}");
        let line = run("hook");
        assert!(
            line.contains(&format!("thread 'boom' panicked at {}:", file!()))
                && line.contains("(its message is withheld, D-086)"),
            "{line}"
        );
        assert!(!line.contains(SECRET), "{line}");
    }

    /// A panicking task is named by its location, never its payload; a cancelled one says so.
    #[tokio::test]
    async fn a_joined_panic_names_its_location_not_its_payload() {
        install();
        let line = line!() + 1;
        let e = tokio::spawn(async { panic!("{SECRET}") })
            .await
            .unwrap_err();
        let text = joined(&e);
        assert_eq!(text, format!("panicked at {}:{line}", file!()));
        assert!(!text.contains(SECRET));
        // The control: the JoinError itself carries the payload, which is why this exists.
        assert!(e.to_string().contains(SECRET), "control: {e}");
        // Taken once.
        assert!(take(e.id()).is_none());

        let pending = tokio::spawn(std::future::pending::<()>());
        pending.abort();
        assert_eq!(joined(&pending.await.unwrap_err()), "was cancelled");
    }
}
