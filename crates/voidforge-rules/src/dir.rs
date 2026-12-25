//! Reading a rule set from disk (slice 72, D-088): the crate's only file access.
//!
//! A set is a directory; every `*.toml` file directly in it is read and handed, as text, to the
//! pure [`crate::catalog::parse_set`]. A derived set names a sibling directory as its base. A
//! single-file path is read only when it is one of the two legacy files (`v0.toml`,
//! `v0-fast.toml`) and its bytes hash to what `LOCK`, beside it, records for that name: then it
//! stands for the set directory of the same name. Any other file is refused, never swapped.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::catalog::{self, Catalog, Set};

/// The legacy single files the alias accepts, and the set each stands for.
const LEGACY: [(&str, &str); 2] = [("v0.toml", "v0"), ("v0-fast.toml", "v0-fast")];

/// The name of the lock file in the rules directory.
pub const LOCK: &str = "LOCK";

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io(format!("{}: {e}", path.display()))
}

/// Reads every `*.toml` file directly in `dir`, as `(file name, text)`, by name.
pub fn read_set_files(dir: &Path) -> Result<Vec<(String, String)>, Error> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| io(dir, e))? {
        let entry = entry.map_err(|e| io(dir, e))?;
        let path = entry.path();
        let is_toml = path.extension().is_some_and(|x| x == "toml");
        if !is_toml || !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).map_err(|e| io(&path, e))?;
        files.push((name, text));
    }
    files.sort();
    Ok(files)
}

fn parse_dir(dir: &Path) -> Result<Set, Error> {
    let files = read_set_files(dir)?;
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    catalog::parse_set(&borrowed).map_err(|e| Error::Catalog(located(dir, e)))
}

/// Names the set's directory, or the file in it, in a catalog error.
fn located(dir: &Path, mut e: catalog::CatalogError) -> catalog::CatalogError {
    e.file = Some(match e.file.take() {
        Some(file) => dir.join(file).display().to_string(),
        None => dir.display().to_string(),
    });
    e
}

/// Reads the set in `dir`, resolving a derivation from its sibling base set.
pub fn load_catalog(dir: &Path) -> Result<Catalog, Error> {
    match parse_dir(dir)? {
        Set::Full(c) => Ok(c),
        Set::Derived(d) => {
            let base_dir = dir
                .parent()
                .map(|p| p.join(&d.from))
                .ok_or_else(|| io(dir, "a derived set needs a parent directory"))?;
            let base = match parse_dir(&base_dir)? {
                Set::Full(c) => c,
                Set::Derived(_) => {
                    return Err(Error::Catalog(catalog::CatalogError {
                        file: Some(dir.display().to_string()),
                        problem: format!(
                            "derive.from = \"{}\" is itself derived; derive from a full set",
                            d.from
                        ),
                    }));
                }
            };
            catalog::derive(&base, &d).map_err(|e| Error::Catalog(located(dir, e)))
        }
    }
}

/// The set directory a path names: the path itself, or for an exact legacy file the set it
/// stands for.
pub fn resolve(path: &Path) -> Result<(PathBuf, bool), Error> {
    let meta = std::fs::metadata(path).map_err(|e| io(path, e))?;
    if meta.is_dir() {
        return Ok((path.to_path_buf(), false));
    }
    let refuse = |why: &str| {
        Error::Io(format!(
            "{}: a single-file rules file is no longer read{why}; use a rules directory, such as rules/main",
            path.display()
        ))
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some((_, set)) = LEGACY.iter().find(|(file, _)| *file == name) else {
        return Err(refuse(""));
    };
    let parent = path.parent().unwrap_or(Path::new("."));
    let lock_path = parent.join(LOCK);
    let lock = std::fs::read_to_string(&lock_path)
        .map_err(|_| refuse(&format!(" (no {} beside it to check it against)", LOCK)))?;
    let recorded = lock
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            match (parts.next(), parts.next(), parts.next()) {
                (Some("legacy-file"), Some(file), Some(hash)) if file == name => {
                    hash.strip_prefix("blake3:").map(str::to_owned)
                }
                _ => None,
            }
        })
        .next()
        .ok_or_else(|| refuse(&format!(" ({LOCK} records no hash for {name})")))?;
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    let actual = crate::hash::hex(blake3::hash(&bytes).as_bytes());
    if actual != recorded {
        return Err(refuse(&format!(
            " (it differs from the {name} recorded in {LOCK}, so it is not the legacy file)"
        )));
    }
    Ok((parent.join(set), true))
}
