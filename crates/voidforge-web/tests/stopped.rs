//! P7.4 (D2, D-079): the web's stop is one line, `web stopped`, with its cause and error, and no
//! stderr copy of it.

use crate::common;

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_voidforge-web");

fn run(args: &[&str], secret: Option<&str>) -> (i32, String) {
    let mut c = Command::new(BIN);
    c.args(args)
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("VOIDFORGE_WEB_CLIENT_SECRET");
    if let Some(secret) = secret {
        c.env("VOIDFORGE_WEB_CLIENT_SECRET", secret);
    }
    let out = c.output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn stopped(stderr: &str, cause: &str) {
    let lines: Vec<&str> = stderr
        .lines()
        .filter(|l| l.contains("web stopped"))
        .collect();
    assert_eq!(lines.len(), 1, "one line:\n{stderr}");
    assert!(
        lines[0].contains(" ERROR ")
            && lines[0].contains(&format!("web stopped cause=\"{cause}\" error=")),
        "{stderr}"
    );
    assert_eq!(
        stderr.lines().count(),
        1,
        "nothing else, no eprintln copy:\n{stderr}"
    );
}

#[test]
fn a_missing_secret_is_one_config_line() {
    let (code, stderr) = run(&["--bind", "127.0.0.1:0"], None);
    assert_eq!(code, 1, "{stderr}");
    stopped(&stderr, "config");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_port_is_one_bind_failed_line_without_the_secret() {
    let (dex, _) = common::World::config_only(|_| {}).await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = taken.local_addr().unwrap().to_string();
    let secret = "p74-web-secret-marker";
    let issuer = dex.issuer.clone();
    let (code, stderr) = tokio::task::spawn_blocking(move || {
        run(&["--bind", &bind, "--issuer", &issuer], Some(secret))
    })
    .await
    .unwrap();
    assert_eq!(code, 1, "{stderr}");
    stopped(&stderr, "bind_failed");
    assert!(!stderr.contains(secret), "{stderr}");
}
