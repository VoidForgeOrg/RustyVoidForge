//! The crate's integration tests, one binary (slice 74's S2, D-101): each file below is a module,
//! so a test is named `<file>::<test>`, and an edit low in the graph relinks one test binary per
//! crate rather than one per file.

mod client;
mod common;
mod copy;
mod forms;
mod health;
mod home;
mod login;
mod logs;
mod metrics;
mod pages;
mod register;
mod session_races;
mod stopped;
mod trace;
mod version;
