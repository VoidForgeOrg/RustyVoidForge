//! Catalog ids in the engine (slice 72 PR 2b, D-091; PROPOSAL v4 §2.3).
//!
//! A [`Key`] is an id from the rule set: a lowercase letter, then up to 31 lowercase letters,
//! digits or `_`, the form the rules crate's loader enforces. It is stored inline, so it is
//! `Copy`, and it orders by its bytes, which for this alphabet is the order of the text. JSON and
//! postcard both write it as its text, so a snapshot names its kinds and resources.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The longest id, in bytes.
pub const MAX_LEN: usize = 32;

/// A catalog id.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    len: u8,
    bytes: [u8; MAX_LEN],
}

/// Why text is not an id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not an id: use a lowercase letter, then up to 31 lowercase letters, digits or _")]
pub struct KeyError(pub String);

const fn valid(text: &[u8]) -> bool {
    if text.is_empty() || text.len() > MAX_LEN || !text[0].is_ascii_lowercase() {
        return false;
    }
    let mut i = 1;
    while i < text.len() {
        let c = text[i];
        if !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
            return false;
        }
        // i < text.len() ≤ MAX_LEN, so this cannot overflow.
        i = i.strict_add(1);
    }
    true
}

impl Key {
    /// The id `text`, checked.
    ///
    /// # Errors
    /// [`KeyError`] when `text` is not of the id form.
    pub fn new(text: &str) -> Result<Self, KeyError> {
        if valid(text.as_bytes()) {
            Ok(Self::copy(text.as_bytes()))
        } else {
            Err(KeyError(text.to_owned()))
        }
    }

    /// The id `text`, for constants: an invalid id fails to compile.
    ///
    /// # Panics
    /// At compile time in a `const`, when `text` is not of the id form.
    #[must_use]
    pub const fn from_static(text: &'static str) -> Self {
        assert!(valid(text.as_bytes()), "not an id");
        Self::copy(text.as_bytes())
    }

    const fn copy(text: &[u8]) -> Self {
        let mut bytes = [0u8; MAX_LEN];
        let mut i = 0;
        while i < text.len() {
            bytes[i] = text[i];
            // i < text.len() ≤ MAX_LEN.
            i = i.strict_add(1);
        }
        // The length is at most MAX_LEN = 32, so it fits a u8.
        Self {
            len: text.len() as u8,
            bytes,
        }
    }

    /// The id's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Only ASCII bytes are ever stored, and len ≤ MAX_LEN.
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Key::new(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked_ordered_and_round_trip() {
        assert_eq!(Key::new("iron_ore").unwrap().as_str(), "iron_ore");
        for bad in ["", "Iron", "1ore", "ore-x", "o re", &"a".repeat(33)] {
            assert!(Key::new(bad).is_err(), "{bad:?}");
        }
        assert!(Key::new(&"a".repeat(32)).is_ok());
        let mut keys: Vec<Key> = ["shipyard", "drill", "refinery", "drill_2"]
            .iter()
            .map(|k| Key::new(k).unwrap())
            .collect();
        keys.sort();
        let names: Vec<&str> = keys.iter().map(Key::as_str).collect();
        assert_eq!(names, ["drill", "drill_2", "refinery", "shipyard"]);
        const DRILL: Key = Key::from_static("drill");
        assert_eq!(serde_json::to_string(&DRILL).unwrap(), "\"drill\"");
        assert_eq!(serde_json::from_str::<Key>("\"drill\"").unwrap(), DRILL);
        assert!(serde_json::from_str::<Key>("\"Drill\"").is_err());
    }
}
