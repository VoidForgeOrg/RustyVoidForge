//! `voidforge-server rules-only` (slice 73 PR 3, D-096): the rules a set holds, served to the web
//! with no universe, no database and no token checks, so `/catalog` shows a set Tom has just
//! edited even while `serve` refuses his universe for it (RulesChanged). `just catalog` runs it.
//!
//! It loads the set as `serve` does, refusing it with rules-check's file:line message (exit 1),
//! binds, prints one `ready:` line, and serves [`crate::api::rules_only_router`] until SIGINT or
//! SIGTERM (exit 0). A busy port fails loudly and names the likely cause (exit 1).

use std::net::SocketAddr;
use std::path::Path;

use tokio::signal::unix::{SignalKind, signal};

/// Runs it; the exit code.
pub fn run(rules: &Path, bind: SocketAddr, telemetry: &voidforge_telemetry::Telemetry) -> u8 {
    let loaded = match voidforge_rules::load(rules) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("voidforge-server rules-only: {e}");
            return 1;
        }
    };
    let body = match crate::rules_view::body(&loaded.catalog, &loaded.hash) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("voidforge-server rules-only: {}: {e}", rules.display());
            return 1;
        }
    };
    let version = crate::api::version_body(telemetry.version());
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("voidforge-server rules-only: the runtime: {e}");
            return 1;
        }
    };
    runtime.block_on(async move {
        let listener = match tokio::net::TcpListener::bind(bind).await {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                eprintln!(
                    "voidforge-server rules-only: bind {bind}: the port is in use; is `just serve` or another `just catalog` running? Stop it first."
                );
                return 1;
            }
            Err(e) => {
                eprintln!("voidforge-server rules-only: bind {bind}: {e}");
                return 1;
            }
        };
        let (Ok(mut interrupt), Ok(mut terminate)) = (
            signal(SignalKind::interrupt()),
            signal(SignalKind::terminate()),
        ) else {
            eprintln!("voidforge-server rules-only: the signal handlers couldn't be installed");
            return 1;
        };
        let addr = listener.local_addr().unwrap_or(bind);
        println!(
            "ready: rules-only {} (rules {} version {}) on http://{addr}",
            rules.display(),
            loaded.catalog.name,
            loaded.catalog.version
        );
        tracing::info!(%addr, rules = %rules.display(), "serving the rules only");
        let served = axum::serve(
            listener,
            crate::api::rules_only_router(body, version),
        )
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        })
        .await;
        match served {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("voidforge-server rules-only: {e}");
                1
            }
        }
    })
}
