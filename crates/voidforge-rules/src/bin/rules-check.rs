//! `rules-check`: checks rule sets without running the suite (slice 72, D-088; `just rules-check`).
//!
//! `rules-check [PATH ...]` loads each set directory (or exact legacy file) exactly as serve and
//! seed do, and prints its version, hash and ids by category, or the first problem with its file and
//! field. With no path it checks every set directory under `rules/`. Exit 0 when every set is
//! valid and runs on today's engine, 1 otherwise, 2 on a usage error.
//! `rules-check --lock` prints the legacy-file lines `rules/LOCK` should hold.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn sets_under(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("usage: rules-check [PATH ...] | rules-check --lock");
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|a| a == "--lock") {
        for name in ["v0.toml", "v0-fast.toml"] {
            let path = Path::new("rules").join(name);
            match std::fs::read(&path) {
                Ok(bytes) => println!(
                    "legacy-file {name} blake3:{}",
                    voidforge_rules::hash::hex(blake3::hash(&bytes).as_bytes())
                ),
                Err(e) => {
                    eprintln!("{}: {e}", path.display());
                    return ExitCode::FAILURE;
                }
            }
        }
        return ExitCode::SUCCESS;
    }
    let paths: Vec<PathBuf> = if args.is_empty() {
        match sets_under(Path::new("rules")) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: {e}; run from the repository root or name the sets");
                return ExitCode::from(2);
            }
        }
    } else {
        args.iter().map(PathBuf::from).collect()
    };
    let mut ok = true;
    for path in paths {
        match voidforge_rules::load(&path) {
            Ok(set) => {
                let c = &set.catalog;
                let alias = if set.aliased {
                    format!(" (the legacy file for {})", set.dir.display())
                } else {
                    String::new()
                };
                println!(
                    "{}{alias}: ok: version {}, \"{}\", hash {}",
                    path.display(),
                    c.version,
                    c.name,
                    voidforge_rules::hash::hex(&set.hash)
                );
                let ids = |keys: Vec<&str>| keys.join(", ");
                println!(
                    "  resources: {}",
                    ids(c.resources.keys().map(|k| k.as_str()).collect())
                );
                println!(
                    "  buildings: {}",
                    ids(c.buildings.keys().map(|k| k.as_str()).collect())
                );
                println!(
                    "  ships: {}",
                    ids(c.ships.keys().map(|k| k.as_str()).collect())
                );
            }
            Err(e) => {
                ok = false;
                println!("{e}");
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
