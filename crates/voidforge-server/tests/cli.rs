//! `voidforge-server seed` and `serve` without a database (P2.9, D-043; P3.4s, D-050): the
//! world-size cap, an epoch out of range and bad input are refused before anything is generated
//! or connected, with D-041's exit codes.

use std::path::Path;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_voidforge-server");

fn rules() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rules/v0")
        .to_str()
        .unwrap()
        .to_owned()
}

/// Runs `seed` with a URL that is not a Postgres URL, so nothing reaches a database.
fn seed(players: &str) -> (i32, String) {
    let out = Command::new(BIN)
        .args([
            "seed",
            "--seed",
            "1",
            "--players",
            players,
            "--rules",
            &rules(),
        ])
        .env(
            "VOIDFORGE_DATABASE_URL",
            "mysql://u:secret-password@127.0.0.1/none",
        )
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}

#[test]
fn a_universe_beyond_the_cap_is_refused_before_anything_else() {
    // 5,001 players × 20 planets is 100,020 planets, past MAX_PLANETS.
    let (code, out) = seed("5001");
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("the limit is 100000 planets"), "{out}");
    let (code, out) = seed("4294967295");
    assert_eq!(code, 3, "{out}");
    let (code, _) = seed("0");
    assert_eq!(code, 3, "no players");
}

#[test]
fn a_bad_database_url_is_an_input_error_and_is_never_printed() {
    let (code, out) = seed("1");
    assert_eq!(code, 4, "{out}");
    assert!(!out.contains("secret-password"), "{out}");
}

/// `seed` never reads `DATABASE_URL` (D-055, review-r1's R1-G3): with only that set, the database
/// is missing, a usage error, and nothing is connected.
#[test]
fn seed_never_reads_database_url() {
    let out = Command::new(BIN)
        .args(["seed", "--seed", "1", "--players", "1", "--rules", &rules()])
        .env(
            "DATABASE_URL",
            "postgres://u:secret-password@127.0.0.1:1/voidforge",
        )
        .env_remove("VOIDFORGE_DATABASE_URL")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--database-url"), "{stderr}");
    assert!(!stderr.contains("secret-password"), "{stderr}");
    let help = Command::new(BIN).args(["seed", "--help"]).output().unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("VOIDFORGE_DATABASE_URL"), "{help}");
}

#[test]
fn usage_errors_exit_2() {
    let out = Command::new(BIN).arg("seed").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let help = Command::new(BIN).args(["seed", "--help"]).output().unwrap();
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("Exit codes: 0 seeded")
    );
}

/// The epoch window (D-050) is checked before the URL is even parsed: with a URL that isn't a
/// Postgres URL, an out-of-range epoch is still a refusal (3), not an input error (4).
#[test]
fn seed_refuses_an_epoch_outside_the_window_before_connecting() {
    for epoch in ["-1", "4102444800000"] {
        let out = Command::new(BIN)
            .args(["seed", "--seed", "1", "--players", "1", "--rules", &rules()])
            .args(["--epoch-unix-ms", epoch])
            .env(
                "VOIDFORGE_DATABASE_URL",
                "mysql://u:secret-password@127.0.0.1/none",
            )
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(3), "{epoch}: {stdout}");
        assert!(
            stdout.contains("outside 1970-01-01 to 2100-01-01"),
            "{stdout}"
        );
    }
    // Before the rules file is even read: a missing one would be an input error (4).
    let out = Command::new(BIN)
        .args(["seed", "--seed", "1", "--players", "1"])
        .args([
            "--rules",
            "/nonexistent/rules.toml",
            "--epoch-unix-ms",
            "-1",
        ])
        .env(
            "VOIDFORGE_DATABASE_URL",
            "mysql://u:secret-password@127.0.0.1/none",
        )
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}

/// `serve`'s exit is one line (P7.4, D-079): `serve stopped`, its exit and cause, and no copy.
fn stopped(out: &str, exit: &str, cause: &str) {
    let lines: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("serve stopped"))
        .collect();
    assert_eq!(lines.len(), 1, "one exit line: {out}");
    assert!(
        lines[0].contains(&format!(
            "serve stopped exit=\"{exit}\" cause=\"{cause}\" error="
        )),
        "{out}"
    );
    assert!(
        !out.contains("serve: ERROR") && !out.contains("REFUSED"),
        "{out}"
    );
}

/// `serve` without a database: its help lists the exit codes; no `--database-url` is a usage
/// error even with `DATABASE_URL` set (it is deliberately not read); settings out of range are
/// usage errors before any connection; a bad URL is an input error and is never printed.
#[test]
fn serve_usage_settings_and_a_bad_url() {
    let help = Command::new(BIN)
        .args(["serve", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("Exit codes: 0 stopped cleanly"), "{help}");
    assert!(help.contains("6 stopped uncleanly"), "{help}");
    assert!(help.contains("VOIDFORGE_DATABASE_URL"), "{help}");

    let serve = |args: &[&str], url: Option<&str>| {
        let mut c = Command::new(BIN);
        c.arg("serve").args(["--rules", &rules()]).args(args);
        c.env(
            "DATABASE_URL",
            "postgres://u:secret-password@127.0.0.1/voidforge",
        )
        .env_remove("VOIDFORGE_DATABASE_URL")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT");
        if let Some(url) = url {
            c.args(["--database-url", url]);
        }
        let out = c.output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stderr).unwrap() + &String::from_utf8(out.stdout).unwrap(),
        )
    };
    let (code, out) = serve(&[], None);
    assert_eq!(code, 2, "DATABASE_URL is never read: {out}");
    assert!(out.contains("--database-url"), "{out}");
    // Port 1: nothing listens, so no server is reached.
    let bad = Some("postgres://u:secret-password@127.0.0.1:1/none");
    let (code, out) = serve(&["--drain-secs", "61"], bad);
    assert_eq!(code, 2, "{out}");
    for secs in ["0", "3601"] {
        let (code, out) = serve(&["--leaderboard-secs", secs], bad);
        assert_eq!(code, 2, "--leaderboard-secs {secs}: {out}");
    }
    // The rate limits (D-054): rates 1 to 1,000 a second, bursts 1 to 10,000. The inclusive ends
    // are pinned in serve.rs's unit tests, without a database to time out on.
    for (flag, over) in [
        ("--read-rate", "1001"),
        ("--write-rate", "1001"),
        ("--read-burst", "10001"),
        ("--write-burst", "10001"),
    ] {
        for bad_value in ["0", over] {
            let (code, out) = serve(&[flag, bad_value], bad);
            assert_eq!(code, 2, "{flag} {bad_value}: {out}");
        }
    }
    // The accounts pool (P7.6c, D-083): 1 to 100 connections, exit 2 outside.
    assert!(help.contains("VOIDFORGE_ACCOUNTS_CONNECTIONS"), "{help}");
    for connections in ["0", "101"] {
        let (code, out) = serve(&["--accounts-connections", connections], bad);
        assert_eq!(code, 2, "--accounts-connections {connections}: {out}");
    }
    let (code, out) = serve(&["--token-leeway-secs", "301"], bad);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("token-leeway-secs"), "{out}");
    // dex's gRPC address (P6.2, D-072): plaintext http only, refused before the database.
    assert!(help.contains("VOIDFORGE_DEX_GRPC"), "{help}");
    for address in ["https://127.0.0.1:5557", "127.0.0.1:5557"] {
        let (code, out) = serve(&["--dex-grpc", address], bad);
        assert_eq!(code, 2, "--dex-grpc {address}: {out}");
        assert!(out.contains("http://"), "{out}");
    }
    // Registration (P6.3, D-073): a weak invite refuses to start, before the database, and is
    // never printed; the cap's flags are bounded.
    assert!(help.contains("VOIDFORGE_REGISTER_INVITE"), "{help}");
    let short = "x".repeat(31);
    let spaced = format!("{} y", "x".repeat(40));
    let non_ascii = format!("{}é", "x".repeat(40));
    for (invite, says) in [
        ("", "at least 32"),
        (short.as_str(), "31 bytes"),
        (spaced.as_str(), "printable ASCII"),
        (non_ascii.as_str(), "printable ASCII"),
    ] {
        let (code, out) = serve(&["--register-invite", invite], bad);
        assert_eq!(code, 2, "invite {invite:?}: {out}");
        assert!(out.contains(says), "{out}");
        stopped(&out, "usage", "usage");
        if !invite.is_empty() {
            assert!(!out.contains(invite), "the invite was printed: {out}");
        }
    }
    for (flag, over) in [("--register-per-minute", "61"), ("--register-burst", "21")] {
        for bad_value in ["0", over] {
            let (code, out) = serve(&[flag, bad_value], bad);
            assert_eq!(code, 2, "{flag} {bad_value}: {out}");
        }
    }
    let (code, out) = serve(&[], bad);
    assert_eq!(code, 4, "{out}");
    assert!(!out.contains("secret-password"), "{out}");
    // G6.4: the refused connect is named, not "pool timed out" (sqlx retried it for 30 s).
    stopped(&out, "input", "database");
    assert!(
        out.contains("error=the database refused the connection: Connection refused"),
        "{out}"
    );
    // A 32-byte invite passes the startup check (and the run fails later, at the database).
    let (code, out) = serve(&["--register-invite", &"k".repeat(32)], bad);
    assert_eq!(code, 4, "{out}");
    let (code, out) = serve(&[], Some("not a url"));
    assert_eq!(code, 4, "{out}");
    assert!(out.contains("not a Postgres URL"), "{out}");
    stopped(&out, "input", "database_url");
    let mut missing_rules = Command::new(BIN);
    let out = missing_rules
        .args(["serve", "--rules", "/nonexistent/rules.toml"])
        .args([
            "--database-url",
            "postgres://u:secret-password@127.0.0.1:1/none",
        ])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let text = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(4), "{text}");
    stopped(&text, "input", "rules");
}

/// Runs `seed` on the given rules path for 5,001 players: past the world-size cap, which is
/// checked right after the rules load, so nothing reaches a database.
fn seed_on(rules: &Path) -> (i32, String) {
    let out = Command::new(BIN)
        .args(["seed", "--seed", "1", "--players", "5001", "--rules"])
        .arg(rules)
        .env(
            "VOIDFORGE_DATABASE_URL",
            "mysql://u:secret-password@127.0.0.1/none",
        )
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap()
    );
    (out.status.code().unwrap(), text)
}

/// The old single-file paths keep resolving, to their set directories, while any other single
/// file is refused as input before anything is generated (slice 72 PR 1, D-088).
#[test]
fn legacy_rules_paths_resolve_and_other_files_are_refused() {
    let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules");
    // The sets, and the exact legacy files, load and get as far as the world-size cap.
    for path in ["v0", "v0-fast", "main", "v0.toml", "v0-fast.toml"] {
        let (code, text) = seed_on(&rules.join(path));
        assert_eq!(code, 3, "{path}: {text}");
        assert!(
            text.contains("the limit is 100000 planets"),
            "{path}: {text}"
        );
    }
    // A single file under another name is refused at the rules.
    let custom = Path::new(env!("CARGO_TARGET_TMPDIR")).join("custom-rules.toml");
    std::fs::copy(rules.join("v0.toml"), &custom).unwrap();
    let (code, text) = seed_on(&custom);
    assert_eq!(code, 4, "{text}");
    assert!(
        text.contains("a single-file rules file is no longer read; use a rules directory"),
        "{text}"
    );
}

/// D-091: until slice 72 PR 3 the wire knows only Rules v0's ids, so `serve` refuses a valid set
/// with any other, naming it, as a rules error before the database is touched (the URL here
/// leads nowhere). The same set seeds, so the refusal is serve's, not the loader's.
#[test]
fn serve_refuses_a_set_the_api_cannot_show() {
    let dir = std::env::temp_dir().join(format!("vf-serve-hauler-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(rules()).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
    }
    let ships = dir.join("ships.toml");
    let mut text = std::fs::read_to_string(&ships).unwrap();
    text.push_str(
        "\n[ships.hauler]\nname = \"Hauler\"\norder = 30\ncost = { iron_ingot = \"300 t\" }\n\
         build_time = \"4 h\"\nspeed = \"15 u/h\"\ncargo_capacity = \"900 t\"\nscore = 150\n",
    );
    std::fs::write(&ships, text).unwrap();
    let (code, out) = seed_on(&dir);
    assert_eq!(
        code, 3,
        "the set itself is valid; only the world cap refuses: {out}"
    );
    let out = Command::new(BIN)
        .args(["serve", "--rules"])
        .arg(&dir)
        .args([
            "--database-url",
            "postgres://u:secret-password@127.0.0.1:1/none",
        ])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let text = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(4), "{text}");
    stopped(&text, "input", "rules");
    assert!(text.contains("can't show these rules"), "{text}");
    assert!(text.contains("hauler"), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}
