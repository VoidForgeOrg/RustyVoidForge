//! Where a field is in its set's files (slice 73 PR 1): the line of a dotted path's key, found by
//! parsing the file again with spans. It reads only the text it is given.

use toml::de::{DeTable, DeValue};

/// How far `path` matched in `text` (how many of its keys) and the 1-based line of the deepest
/// key that matched: the field's own key, or its entry's table header when the field is absent.
/// `None` when the first key is absent or the text doesn't parse.
fn deepest(text: &str, path: &str) -> Option<(usize, usize)> {
    let doc = DeTable::parse(text).ok()?;
    let mut table: &DeTable<'_> = doc.get_ref();
    let mut found: Option<(usize, usize)> = None;
    for (depth, key) in path.split('.').enumerate() {
        let Some((k, v)) = table.iter().find(|(k, _)| k.get_ref().as_ref() == key) else {
            break;
        };
        found = Some((depth.saturating_add(1), k.span().start));
        match v.get_ref() {
            DeValue::Table(t) => table = t,
            _ => break,
        }
    }
    found.map(|(depth, offset)| (depth, line_at(text, offset)))
}

/// The 1-based line of a byte offset.
pub fn line_at(text: &str, offset: usize) -> usize {
    text.get(..offset)
        .map_or(0, |before| before.matches('\n').count())
        .saturating_add(1)
}

/// The line of `path` in `text` (see [`deepest`]).
#[must_use]
pub fn line_of(text: &str, path: &str) -> Option<usize> {
    deepest(text, path).map(|(_, line)| line)
}

/// The file among `files` that holds the most of `path`, and the line there.
#[must_use]
pub fn find<'a>(files: &[(&'a str, &str)], path: &str) -> Option<(&'a str, usize)> {
    files
        .iter()
        .filter_map(|(name, text)| deepest(text, path).map(|(depth, line)| (depth, *name, line)))
        .max_by_key(|(depth, _, _)| *depth)
        .map(|(_, name, line)| (name, line))
}
