//! Rule sets: the data-driven catalog and its loader (decision log D-020, slice 72 D-088).
//!
//! A rule set is a directory of TOML files (`rules/main/`, `rules/v0/`, `rules/v0-fast/`) keyed by
//! snake_case ids, with quantities written as unit strings (`"150 t"`, `"3 h"`, `"10 t/h"`).
//! [`catalog::parse_set`] turns the files' text into a validated [`Catalog`]; it is pure, and the
//! caller supplies the text. [`load`] is the one function that reads files: it reads a set's
//! directory, resolves a derived set from its base, and accepts the two legacy single files only
//! when their bytes are the legacy files' and their set still hashes to the legacy rules hash. [`engine_rules`] maps a catalog onto today's engine rules,
//! refusing, with the id named, anything the engine can't run until slice 72 PR 2.
//! [`hash::rules_hash`] is the set's `vf-rules-hash/1`.
//!
//! Every value is checked: unknown fields are rejected, every unit string converts exactly or is
//! refused, and nothing falls back to a default except the documented optional fields.

// Determinism guardrails (Technical Plan P0.4). Forbidden, so no item can opt out; the banned
// paths are in this crate's clippy.toml.
// Every integer operation in the library is checked or strict (D-032), so nothing wraps
// silently in release; unit tests are exempt.
#![cfg_attr(not(test), forbid(clippy::arithmetic_side_effects))]
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::float_arithmetic
)]

pub mod adapter;
pub mod catalog;
pub mod dir;
pub mod hash;
pub mod locate;
pub mod sheet;
pub mod show;
pub mod units;
pub mod v0;

/// The pre-catalog single-file parser: for tests only, here and, through the `test-support`
/// feature, in other crates' tests (the oracle's frozen rules, RULING-10). No binary enables it.
#[cfg(any(test, feature = "test-support"))]
pub mod legacy;
/// The legacy parser, as `voidforge_rules::parse`, which the oracle calls.
#[cfg(any(test, feature = "test-support"))]
pub use legacy::parse;

use std::path::{Path, PathBuf};

pub use catalog::{Catalog, CatalogError, Id};
use voidforge_core::rules::{Rules, RulesError};

/// Why a rule set was refused.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file or directory couldn't be read, or a single file isn't an exact legacy file.
    #[error("{0}")]
    Io(String),
    /// The set's files are not a valid catalog: the file, the field and the problem are named.
    #[error("invalid rules: {0}")]
    Catalog(CatalogError),
    /// Mapped onto the engine's rules, a value breaks one of the engine's invariants.
    #[error("invalid rules: {0}")]
    Invalid(#[from] RulesError),
    /// One of the errors above, about the set at this path.
    #[error("{0}: {1}")]
    InSet(String, Box<Error>),
}

/// A loaded rule set.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The set's directory (for a legacy file, the set it stands for).
    pub dir: PathBuf,
    /// Whether the path given was a legacy single file aliased to `dir`.
    pub aliased: bool,
    /// The validated catalog.
    pub catalog: Catalog,
    /// Its `vf-rules-hash/1`.
    pub hash: [u8; 32],
    /// The engine's rules for it, validated.
    pub rules: Rules,
}

/// The engine's rules for a catalog, validated by [`Rules::validate`].
pub fn engine_rules(catalog: &Catalog) -> Result<Rules, Error> {
    let rules = adapter::to_rules(catalog);
    rules.validate()?;
    Ok(rules)
}

/// A set from its files' text, without reading any file: `base` holds the base set's files
/// when `files` is a derived set (as `rules/v0-fast/` derives from `rules/v0/`).
pub fn catalog_from_files(
    files: &[(&str, &str)],
    base: Option<&[(&str, &str)]>,
) -> Result<Catalog, Error> {
    match catalog::parse_set(files).map_err(Error::Catalog)? {
        catalog::Set::Full(c) => Ok(c),
        catalog::Set::Derived(d) => {
            let base = base.ok_or_else(|| {
                Error::Io(format!(
                    "the set derives from {}; its files are needed too",
                    d.from
                ))
            })?;
            match catalog::parse_set(base).map_err(Error::Catalog)? {
                catalog::Set::Full(b) => {
                    catalog::derive(&b, &d).map_err(|e| Error::Catalog(catalog::placed(e, base)))
                }
                catalog::Set::Derived(_) => Err(Error::Catalog(CatalogError {
                    file: None,
                    problem: format!("derive.from = \"{}\" is itself derived", d.from),
                    ..CatalogError::default()
                })),
            }
        }
    }
}

/// Reads, validates and maps the rule set at `path`: a set directory, or one of the exact legacy
/// files `rules/v0.toml` and `rules/v0-fast.toml`. Every error names the path or file it is about,
/// so callers print it as it is.
pub fn load(path: &Path) -> Result<Loaded, Error> {
    let (dir, legacy) = dir::resolve(path)?;
    let (catalog, sources) = dir::load_catalog_sourced(&dir)?;
    let hash = hash::rules_hash(&catalog);
    if let Some(legacy) = legacy {
        let found = hash::hex(&hash);
        if found != legacy.rules_hash {
            return Err(Error::Io(format!(
                "{}: the legacy {} stands for {}, but that set's rules hash is {found}, not the legacy file's {}; load {} by its directory instead",
                path.display(),
                legacy.file,
                dir.display(),
                legacy.rules_hash,
                dir.display()
            )));
        }
    }
    let aliased = legacy.is_some();
    // A refusal of the engine's validation names the file its field is in, when one is
    // (QA LOW C on #100); one spanning tables, such as a cycle, names the set.
    let rules = engine_rules(&catalog).map_err(|e| {
        let at = match &e {
            Error::Invalid(re) => {
                let sources: catalog::Sources = sources
                    .iter()
                    .map(|(t, p)| (t.clone(), p.display().to_string()))
                    .collect();
                catalog::file_of(&re.field, &sources).map(|file| {
                    // With the field's line when the file still reads (slice 73 PR 1).
                    dir::line_in(Path::new(file), &re.field)
                        .map_or_else(|| file.clone(), |line| format!("{file}:{line}"))
                })
            }
            _ => None,
        };
        Error::InSet(at.unwrap_or_else(|| dir.display().to_string()), Box::new(e))
    })?;
    Ok(Loaded {
        dir,
        aliased,
        catalog,
        hash,
        rules,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod catalog_tests;

#[cfg(test)]
mod sheet_tests;
