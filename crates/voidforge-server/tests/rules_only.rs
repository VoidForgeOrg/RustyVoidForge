//! `voidforge-server rules-only` (slice 73 PR 3, D-096), through the binary: it serves a set's
//! `/rules`, `/version` and `/openapi.json` as `serve` builds them, answers every other route 503
//! `unavailable`, refuses a bad set at its file:line, fails loudly on a busy port, and stops on
//! SIGTERM. It binds 127.0.0.1:0, so no test takes a fixed port.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn rules(set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rules")
        .join(set)
}

fn command(set: &Path, bind: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_voidforge-server"));
    c.args(["rules-only", "--rules"])
        .arg(set)
        .args(["--bind", bind])
        // Nothing exported: telemetry stays local.
        .env("OTEL_EXPORTER_OTLP_ENDPOINT", "")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// The server, and the address its `ready:` line names.
fn start(set: &Path) -> (Child, String) {
    let mut child = command(set, "127.0.0.1:0").spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert!(line.starts_with("ready: rules-only "), "{line}");
    let addr = line.rsplit("http://").next().unwrap().trim().to_owned();
    (child, addr)
}

/// One request; the status and the body.
fn call(addr: &str, method: &str, path: &str) -> (u16, Vec<u8>) {
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    (status, body)
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let end = b.windows(2).position(|w| w == b"\r\n").unwrap();
        let n = usize::from_str_radix(std::str::from_utf8(&b[..end]).unwrap().trim(), 16).unwrap();
        if n == 0 {
            return out;
        }
        out.extend_from_slice(&b[end + 2..end + 2 + n]);
        b = &b[end + 2 + n + 2..];
    }
}

fn stop(mut child: Child) -> i32 {
    let pid = child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    child.wait().unwrap().code().unwrap()
}

#[test]
fn it_serves_the_rules_as_serve_builds_them_and_refuses_the_rest() {
    let set = rules("test_extra");
    let (child, addr) = start(&set);
    let loaded = voidforge_rules::load(&set).unwrap();
    let want = voidforge_server::rules_view::body(&loaded.catalog, &loaded.hash).unwrap();
    assert_eq!(call(&addr, "GET", "/rules"), (200, want.to_vec()));
    assert_eq!(
        call(&addr, "GET", "/openapi.json"),
        (200, voidforge_api_types::openapi_json().into_bytes())
    );
    let (status, version) = call(&addr, "GET", "/version");
    assert_eq!(status, 200);
    let v: serde_json::Value = serde_json::from_slice(&version).unwrap();
    assert_eq!(v["service"], "voidforge-server", "{v}");
    // Every other route, as `serve` declares them, and one it doesn't.
    let served = ["/rules", "/version", "/openapi.json"];
    let mut others: Vec<(String, String)> = voidforge_server::api::routes()
        .into_iter()
        .filter(|r| !served.contains(&r.path))
        .map(|r| (r.method.to_string(), r.path.replace("{id}", "1")))
        .collect();
    assert!(others.len() >= 7, "{others:?}");
    others.push(("GET".into(), "/no-such-route".into()));
    for (method, path) in &others {
        let (status, body) = call(&addr, method, path);
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, 503, "{method} {path}: {body}");
        assert_eq!(body["code"], "unavailable", "{method} {path}: {body}");
        assert_eq!(
            body["message"],
            voidforge_server::api::RULES_ONLY,
            "{method} {path}: {body}"
        );
    }
    // A wrong method on a route it serves is `serve`'s own answer.
    let (status, body) = call(&addr, "POST", "/rules");
    assert_eq!(status, 404, "{}", String::from_utf8_lossy(&body));
    assert_eq!(stop(child), 0, "a clean stop on SIGTERM");
}

#[test]
fn a_refused_set_names_its_file_and_line() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rules-only-refused");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(rules("v0")).unwrap() {
        let p = entry.unwrap().path();
        std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
    }
    let ships = dir.join("ships.toml");
    let text = std::fs::read_to_string(&ships).unwrap();
    std::fs::write(
        &ships,
        text.replacen("speed = \"15 u/h\"", "speeed = \"15 u/h\"", 1),
    )
    .unwrap();
    let out = command(&dir, "127.0.0.1:0").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("{}:", ships.display())) && err.contains("unknown field `speeed`"),
        "{err}"
    );
    assert!(out.stdout.is_empty(), "no ready line");
}

#[test]
fn a_busy_port_fails_loudly_and_names_the_cause() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = held.local_addr().unwrap().to_string();
    let out = command(&rules("v0"), &addr).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!(
            "bind {addr}: the port is in use; is `just serve` or another `just catalog` running?"
        )),
        "{err}"
    );
}
