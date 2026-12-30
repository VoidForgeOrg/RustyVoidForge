//! The crate's integration tests, one binary (slice 74's S2, D-101): each file below is a module,
//! so a test is named `<file>::<test>`, and an edit low in the graph relinks one test binary per
//! crate rather than one per file.

mod calls;
mod checked;
mod database;
mod determinism;
mod line;
mod oracle;
mod replay_read;
mod snapshot;
mod timing;
mod verify;
