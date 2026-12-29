//! The crate's integration tests, one binary (slice 74's S2, D-101): each file below is a module,
//! so a test is named `<file>::<test>`, and an edit low in the graph relinks one test binary per
//! crate rather than one per file.

mod common;
mod crash;
mod determinism;
mod golden;
mod host;
mod idempotency;
mod metrics;
mod nightly;
mod postgres;
mod progress;
mod recovery;
mod restart_caught_up;
mod restart_still_behind;
mod trace;
