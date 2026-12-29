//! The crate's integration tests, one binary (slice 74's S2, D-101): each file below is a module,
//! so a test is named `<file>::<test>`, and an edit low in the graph relinks one test binary per
//! crate rather than one per file.

mod accounts;
mod api_codes;
mod auth;
mod cli;
mod common;
mod dex;
mod dex_grpc;
mod health;
mod http_metrics;
mod postgres;
mod register;
mod routes;
mod rules_only;
mod rules_view;
mod serve;
mod trace;
