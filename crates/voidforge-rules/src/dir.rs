//! Reading a rule set from disk (slice 72, D-088): the crate's only file access.
//!
//! A set is a directory; every `*.toml` file directly in it is read and handed, as text, to the
//! pure [`crate::catalog::parse_set`]. A derived set names a sibling directory as its base. A
//! single-file path is read only when it is one of the two legacy files (`v0.toml`,
//! `v0-fast.toml`) byte for byte, as compiled into the binary from 537781c: then it stands for the
//! set directory of the same name, and that set must hash to the rules hash the legacy file had,
//! or the load is refused. Any other file is refused, never swapped (RULING-2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::catalog::{self, Catalog, Set};

/// A legacy single file the alias accepts. Every value is frozen at 537781c and compiled in, so
/// nothing beside the file can vouch for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Legacy {
    /// The file's name.
    pub file: &'static str,
    /// The BLAKE3 of its exact bytes.
    pub file_blake3: &'static str,
    /// The set directory it stands for, beside it.
    pub set: &'static str,
    /// The rules hash that set must have: the legacy file's own content as a catalog.
    pub rules_hash: &'static str,
}

/// The two legacy files.
pub const LEGACY: [Legacy; 2] = [
    Legacy {
        file: "v0.toml",
        file_blake3: "a20ced879a60a906e665c1211ee499fc89e992e8c9cdd3ec826bdac2683e3007",
        set: "v0",
        rules_hash: "abe40f51465150c6b42b1d1c6b41f7f61e81ebd4423d2871bcb6fbb6ad31dec8",
    },
    Legacy {
        file: "v0-fast.toml",
        file_blake3: "1b168c7984400f0d2b2fcf84f29f86c7fdc1dfe7fbc7aa77168322d098912bbf",
        set: "v0-fast",
        rules_hash: "abda48887fd36900ef8825e2e623ffef96954233d56ec65746d74e42efad54c7",
    },
];

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io(format!("{}: {e}", path.display()))
}

/// Reads every `*.toml` file directly in `dir`, as `(file name, text)`, by name.
///
/// Any other file in a set is refused and named, so a misnamed file (`hauler.tml`) cannot be
/// silently left out, and so is a subdirectory (a set is flat: `more/ships.toml` would otherwise
/// never be read). Dotfiles and dot-directories (editor and tool state) and `README*` that isn't `*.toml` are
/// skipped; a `README.toml` is read like any set file.
pub fn read_set_files(dir: &Path) -> Result<Vec<(String, String)>, Error> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| io(dir, e))? {
        let entry = entry.map_err(|e| io(dir, e))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_toml = path.extension().is_some_and(|x| x == "toml");
        // A README is skipped unless it is a *.toml file: then it is read like any other.
        if name.starts_with('.') || (name.starts_with("README") && !is_toml) {
            continue;
        }
        if path.is_dir() {
            return Err(Error::Io(format!(
                "{}: a directory in a set: a set is flat, its *.toml files directly in it; move them up or out",
                path.display()
            )));
        }
        // A link to a file reads as the file. A dangling link, or anything that is not a regular
        // file, is refused by name, never skipped: a missing file would silently drop its tables
        // (R1 on #100).
        if !path.is_file() {
            return Err(Error::Io(format!(
                "{}: not a readable file (a dangling link, or not a regular file); fix or remove it",
                path.display()
            )));
        }
        if !is_toml {
            return Err(Error::Io(format!(
                "{}: not a rules file: a set holds only *.toml files (and README*); rename it to .toml or move it out",
                path.display()
            )));
        }
        let text = std::fs::read_to_string(&path).map_err(|e| io(&path, e))?;
        files.push((name, text));
    }
    files.sort();
    Ok(files)
}

fn parse_dir(dir: &Path) -> Result<(Set, catalog::Sources), Error> {
    let files = read_set_files(dir)?;
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    catalog::parse_set_sourced(&borrowed).map_err(|e| Error::Catalog(located(dir, e)))
}

/// The line of a field path in a set's file, read again (slice 73 PR 1): for a refusal found
/// after parsing, such as the engine's. `None` if the file no longer reads or lacks the path.
pub fn line_in(file: &Path, path: &str) -> Option<usize> {
    let text = std::fs::read_to_string(file).ok()?;
    crate::locate::line_of(&text, path)
}

/// Places a catalog error in the files of the set in `dir`, read again: for a refusal found after
/// parsing, such as a derivation's. When the files no longer read, the error as it was.
fn placed_in(dir: &Path, e: catalog::CatalogError) -> catalog::CatalogError {
    let Ok(files) = read_set_files(dir) else {
        return e;
    };
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    catalog::placed(e, &borrowed)
}

/// Names the set's directory, or the file in it, in a catalog error.
fn located(dir: &Path, mut e: catalog::CatalogError) -> catalog::CatalogError {
    e.file = Some(match e.file.take() {
        Some(file) => dir.join(file).display().to_string(),
        None => dir.display().to_string(),
    });
    for entry in &mut e.entries {
        entry.file = entry
            .file
            .take()
            .map(|file| dir.join(file).display().to_string());
    }
    e
}

/// Reads the set in `dir`, resolving a derivation from its sibling base set.
pub fn load_catalog(dir: &Path) -> Result<Catalog, Error> {
    load_catalog_sourced(dir).map(|(c, _)| c)
}

/// [`load_catalog`], with each table's file as a path: a derived set's tables are its base
/// set's.
pub fn load_catalog_sourced(dir: &Path) -> Result<(Catalog, BTreeMap<String, PathBuf>), Error> {
    let at = |base: &Path, sources: catalog::Sources| {
        sources
            .into_iter()
            .map(|(table, file)| (table, base.join(file)))
            .collect()
    };
    match parse_dir(dir)? {
        (Set::Full(c), sources) => Ok((c, at(dir, sources))),
        (Set::Derived(d), _) => {
            let base_dir = dir
                .parent()
                .map(|p| p.join(&d.from))
                .ok_or_else(|| io(dir, "a derived set needs a parent directory"))?;
            if !base_dir.is_dir() {
                // Named at the line that names it (QA on #106).
                let e = catalog::CatalogError {
                    problem: format!(
                        "derive.from: there is no set \"{}\" beside this one ({} is not a directory)",
                        d.from,
                        base_dir.display()
                    ),
                    ..catalog::CatalogError::default()
                };
                return Err(Error::Catalog(located(dir, placed_in(dir, e))));
            }
            let (base, sources) = match parse_dir(&base_dir)? {
                (Set::Full(c), sources) => (c, sources),
                (Set::Derived(_), _) => {
                    let e = catalog::CatalogError {
                        problem: format!(
                            "derive.from: \"{}\" is itself derived; derive from a full set",
                            d.from
                        ),
                        ..catalog::CatalogError::default()
                    };
                    return Err(Error::Catalog(located(dir, placed_in(dir, e))));
                }
            };
            // A scaling refusal names the base set's field, and the time scale as a second entry
            // (QA MED-1 on #106).
            let derived = catalog::derive(&base, &d).map_err(|e| {
                let e = located(&base_dir, placed_in(&base_dir, e));
                let mut scale = located(
                    dir,
                    placed_in(
                        dir,
                        catalog::CatalogError {
                            problem: "derive.time_scale".into(),
                            ..catalog::CatalogError::default()
                        },
                    ),
                );
                let mut e = e;
                e.entries.push(catalog::Entry {
                    path: "derive.time_scale".into(),
                    file: scale.file.take(),
                    line: scale.line,
                });
                Error::Catalog(e)
            })?;
            Ok((derived, at(&base_dir, sources)))
        }
    }
}

/// Resolves a rules path to a set directory. A directory is itself. A legacy file is its set
/// directory, with the rules hash the loaded set must have; any other file is refused.
///
/// # Errors
/// [`Error::Io`]: the path cannot be read, or is a single file that is not a legacy file byte for
/// byte.
pub fn resolve(path: &Path) -> Result<(PathBuf, Option<&'static Legacy>), Error> {
    let meta = std::fs::metadata(path).map_err(|e| io(path, e))?;
    if meta.is_dir() {
        return Ok((path.to_path_buf(), None));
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
    let Some(legacy) = LEGACY.iter().find(|l| l.file == name) else {
        return Err(refuse(""));
    };
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    if crate::hash::hex(blake3::hash(&bytes).as_bytes()) != legacy.file_blake3 {
        return Err(refuse(&format!(
            " (it is not the legacy {name}, whose bytes the loader knows)"
        )));
    }
    let parent = path.parent().unwrap_or(Path::new("."));
    Ok((parent.join(legacy.set), Some(legacy)))
}
