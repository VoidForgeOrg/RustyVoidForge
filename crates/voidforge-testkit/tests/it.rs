//! The crate's integration tests, one binary (slice 74's S2, D-101): each file below is a module,
//! so a test is named `<file>::<test>`, and an edit low in the graph relinks one test binary per
//! crate rather than one per file.

mod commands;
mod determinism;
mod fleet_commands;
mod fleets;
mod forest_v0;
mod scenario;
mod solver;
mod transitions;
mod views;
