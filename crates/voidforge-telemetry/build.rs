// The build identity (Technical Plan iteration 2, Decision 9; decision log D-076), read by
// `crate::BUILD`:
// - VOIDFORGE_BUILD_ID: VOIDFORGE_BUILD when set and valid (CI: `<branch>.<run number>`), else
//   "local";
// - VOIDFORGE_BUILD_COMMIT: VOIDFORGE_GIT_SHA when set and a full 40-hex commit (CI and images
//   pass the commit they checked out), else `git rev-parse HEAD`, else "unknown".
// A missing or invalid value falls back with a cargo warning; it never fails the build, and it is
// never a stale earlier value: the script reruns when either variable changes and, when it asks
// git, when HEAD moves. Uncommitted edits aren't marked (as the engine build, D-035).
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn set(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn commit_ok(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn build_ok(s: &str) -> bool {
    s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=VOIDFORGE_BUILD");
    println!("cargo:rerun-if-env-changed=VOIDFORGE_GIT_SHA");
    // What decides whether git finds the repository at all: without these, a build that couldn't
    // ask git ("unknown") would never rerun once it can.
    println!("cargo:rerun-if-env-changed=GIT_DIR");
    println!("cargo:rerun-if-env-changed=GIT_CEILING_DIRECTORIES");

    let build = match set("VOIDFORGE_BUILD") {
        Some(b) if build_ok(&b) => b,
        Some(_) => {
            println!(
                "cargo:warning=VOIDFORGE_BUILD isn't at most 64 bytes of [A-Za-z0-9._-]; the build says \"local\""
            );
            "local".to_owned()
        }
        None => "local".to_owned(),
    };

    let commit = match set("VOIDFORGE_GIT_SHA") {
        Some(c) if commit_ok(&c) => Some(c),
        Some(_) => {
            println!(
                "cargo:warning=VOIDFORGE_GIT_SHA isn't a full lowercase 40-hex commit; the commit says \"unknown\""
            );
            None
        }
        None => {
            // Rerun when HEAD moves. `--git-path` resolves each file where git keeps it, which in
            // a worktree (`.git` is a file) is the worktree's own HEAD and the common dir's refs.
            let mut watched = false;
            for path in ["HEAD", "packed-refs"] {
                if let Some(p) = git(&["rev-parse", "--git-path", path]) {
                    println!("cargo:rerun-if-changed={p}");
                    watched = true;
                }
            }
            if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
                && let Some(p) = git(&["rev-parse", "--git-path", &branch])
            {
                println!("cargo:rerun-if-changed={p}");
            }
            if !watched {
                // No repository found: watch where the checkout's would be (a missing path keeps
                // the script rerunning), so the commit appears once there is one.
                println!("cargo:rerun-if-changed=../../.git");
            }
            git(&["rev-parse", "HEAD"]).filter(|c| commit_ok(c))
        }
    };

    let commit = commit.as_deref().unwrap_or("unknown");
    let short = commit.get(..7).unwrap_or(commit);
    println!("cargo:rustc-env=VOIDFORGE_BUILD_ID={build}");
    println!("cargo:rustc-env=VOIDFORGE_BUILD_COMMIT={commit}");
    // `--version`'s text (clap needs a constant): Decision 9's `main.482 at a1b2c3d`.
    println!("cargo:rustc-env=VOIDFORGE_BUILD_DISPLAY={build} at {short}");
}
