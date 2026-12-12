// Two build-time inputs (decision log D-034, D-035):
// - `sqlx::migrate!` embeds the migrations, so a change to them rebuilds the crate;
// - VOIDFORGE_ENGINE_BUILD, the running build's identity for snapshot headers: the workspace
//   version plus the git commit. VOIDFORGE_GIT_SHA wins when set (CI and images); otherwise
//   `git rev-parse` at build time; otherwise "unknown", an honest label rather than a guess.
//   Local builds are identified by their HEAD commit only, not by uncommitted edits.
// The codec never reads this constant itself: it takes the build as an input, so tests pass fixed
// values and stay independent of git state, and the core never sees it.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

// The same rule as voidforge-telemetry's build script (D-076): a full lowercase 40-hex commit, or
// nothing. Both scripts read the same VOIDFORGE_GIT_SHA, so a malformed one gives "unknown" in
// the engine build and in the build identity alike, never two different answers.
fn commit_ok(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=VOIDFORGE_GIT_SHA");
    // As voidforge-telemetry's (D-076): a build that couldn't ask git must rerun once it can.
    println!("cargo:rerun-if-env-changed=GIT_DIR");
    println!("cargo:rerun-if-env-changed=GIT_CEILING_DIRECTORIES");
    let set = std::env::var("VOIDFORGE_GIT_SHA")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let sha = match set {
        Some(sha) => {
            if !commit_ok(&sha) {
                println!(
                    "cargo:warning=VOIDFORGE_GIT_SHA isn't a full lowercase 40-hex commit; the engine build says \"unknown\""
                );
            }
            Some(sha)
        }
        None => {
            // Rebuild when HEAD moves: HEAD itself, the branch it names, and packed refs.
            let mut watched = false;
            for path in ["HEAD", "packed-refs"] {
                if let Some(p) = git(&["rev-parse", "--git-path", path]) {
                    println!("cargo:rerun-if-changed={p}");
                    watched = true;
                }
            }
            if !watched {
                println!("cargo:rerun-if-changed=../../.git");
            }
            if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
                && let Some(p) = git(&["rev-parse", "--git-path", &branch])
            {
                println!("cargo:rerun-if-changed={p}");
            }
            git(&["rev-parse", "HEAD"])
        }
    };
    // Only a full commit counts, as in the build identity (commit_ok); anything else is "unknown".
    // CI and the images pass the full commit since P7.1 (D-076); the engine build keeps its first
    // 12 characters, so its value and meaning don't change.
    let sha = sha
        .filter(|s| commit_ok(s))
        .map(|s| s[..12].to_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    println!("cargo:rustc-env=VOIDFORGE_ENGINE_BUILD={version}+{sha}");
}
