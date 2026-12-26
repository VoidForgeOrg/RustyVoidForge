//! `rules-show`: a set's balance sheet (slice 73 PR 2, D-095; `just rules-show`).
//!
//! `rules-show [--markdown] [PATH]` loads the set at `PATH` (default `rules/main`) exactly as
//! serve and seed do and prints its sheet: resources, buildings, ships, production chains and the
//! homeworld, in the authoring units. A set that doesn't load prints rules-check's error, at its
//! file:line, and no sheet. Exit 0 with a sheet, 1 when the set is refused, 2 on a usage error.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut markdown = false;
    let mut path: Option<PathBuf> = None;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "-h" | "--help" => {
                println!("usage: rules-show [--markdown] [PATH]   (PATH defaults to rules/main)");
                return ExitCode::SUCCESS;
            }
            "--markdown" => markdown = true,
            _ if a.starts_with('-') || path.is_some() => {
                eprintln!("usage: rules-show [--markdown] [PATH]");
                return ExitCode::from(2);
            }
            _ => path = Some(PathBuf::from(a)),
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("rules/main"));
    match voidforge_rules::load(&path) {
        Ok(set) => {
            print!(
                "{}",
                voidforge_rules::sheet::sheet(
                    &set.catalog,
                    &path.display().to_string(),
                    &voidforge_rules::hash::hex(&set.hash),
                    markdown,
                )
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{e}");
            ExitCode::FAILURE
        }
    }
}
