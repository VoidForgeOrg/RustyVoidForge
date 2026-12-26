//! The server's library: what the binary's subcommands and the integration tests share. P3.2 adds
//! the token checks ([`auth`]). P3.3 adds accounts ([`accounts`]: a principal becomes a player,
//! who joins the game exactly once) and the game-code mapping ([`codes`]). P3.4 adds the routes
//! ([`api`]); P3.4s adds [`serve`], which runs them over a recovered host. P3.5 adds the
//! [`leaderboard`], and P3.8 the rate limits ([`limit`]). P6.2 adds the [`dex`] client, which creates
//! logins for P6.3's registration ([`register`]: `POST /register`).

pub mod accounts;
pub mod api;
pub mod auth;
pub mod codes;
pub mod dex;
pub mod leaderboard;
pub mod limit;
pub mod panics;
pub mod register;
pub mod rules_only;
pub mod rules_view;
pub mod serve;
pub mod slow;
pub mod verifier;
