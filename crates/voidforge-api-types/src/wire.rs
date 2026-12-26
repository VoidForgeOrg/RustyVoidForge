//! The values every message shares: IDs, times, positions, the enums and cargo (D-045, Q1).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

macro_rules! entity_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        ///
        /// A JSON integer. Entity IDs come from one engine counter, so leaving JavaScript's safe
        /// range (2^53) would take about 9×10^15 entities (D-045).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(transparent)]
        #[schema(value_type = u64)]
        pub struct $name(pub u64);
    };
}

entity_id!(
    /// A planet.
    PlanetId
);
entity_id!(
    /// A building.
    BuildingId
);
entity_id!(
    /// A ship.
    ShipId
);
entity_id!(
    /// A ship build in a Shipyard.
    ShipBuildId
);
entity_id!(
    /// A fleet.
    FleetId
);

/// A player: the UUIDv7 the accounts table assigns (Decision 9), hyphenated lowercase. The
/// server converts it; this crate checks only the text's form, the same form the schema's
/// pattern requires, so serde and the schema refuse the same strings.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
#[serde(try_from = "String")]
#[schema(
    value_type = String,
    format = "uuid",
    pattern = "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$",
    example = "01928c5e-7a3b-7c2d-9e4f-5a6b7c8d9e0f"
)]
pub struct PlayerId(String);

impl PlayerId {
    /// The ID's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PlayerId {
    type Error = String;

    /// Lowercase hex in groups of 8, 4, 4, 4 and 12, joined by hyphens.
    fn try_from(text: String) -> Result<Self, String> {
        let valid = text.len() == 36
            && text.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
            });
        if valid {
            Ok(Self(text))
        } else {
            Err(format!("not a lowercase hyphenated UUID: {text:?}"))
        }
    }
}

/// A game time: the universe epoch plus game time, as RFC 3339 UTC with milliseconds, always
/// (`2026-10-01T21:00:00.000Z`). Game time is in milliseconds, so a time cut to seconds would be
/// off by up to 999 ms. The server formats it (P3.4, with D-044's stable epoch); this crate
/// checks the form and the calendar, as the schema's pattern and `date-time` format do.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
#[serde(try_from = "String")]
#[schema(
    value_type = String,
    format = DateTime,
    pattern = "^[0-9]{4}-[0-9]{2}-[0-9]{2}T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\\.[0-9]{3}Z$",
    example = "2026-10-01T21:00:00.000Z"
)]
pub struct Timestamp(String);

impl Timestamp {
    /// The time's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Timestamp {
    type Error = String;

    /// `YYYY-MM-DDTHH:MM:SS.mmmZ`, with a real calendar date (leap years included) and a time
    /// of day. Never a leap second: game time has none.
    fn try_from(text: String) -> Result<Self, String> {
        let b = text.as_bytes();
        let shape = b.len() == 24
            && b.iter().enumerate().all(|(i, c)| match i {
                4 | 7 => *c == b'-',
                10 => *c == b'T',
                13 | 16 => *c == b':',
                19 => *c == b'.',
                23 => *c == b'Z',
                _ => c.is_ascii_digit(),
            });
        let number = |from: usize, to: usize| -> u32 {
            b[from..to]
                .iter()
                .fold(0, |n, c| n * 10 + u32::from(c - b'0'))
        };
        let valid = shape && {
            let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let days = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 if leap => 29,
                2 => 28,
                _ => 0,
            };
            (1..=days).contains(&day)
                && number(11, 13) < 24
                && number(14, 16) < 60
                && number(17, 19) < 60
        };
        if valid {
            Ok(Self(text))
        } else {
            Err(format!(
                "not an RFC 3339 UTC time with milliseconds: {text:?}"
            ))
        }
    }
}

/// A point in the universe, in distance units (D-021: 1,000 per world unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Position {
    /// X, in distance units.
    pub x: i64,
    /// Y, in distance units.
    pub y: i64,
    /// Z, in distance units.
    pub z: i64,
}

/// The id form every rules id has: a lowercase letter, then up to 31 lowercase letters, digits
/// or `_` (the catalog's ids, D-088). The schema's pattern is the same rule.
fn id_form(text: &str) -> bool {
    let mut bytes = text.bytes();
    text.len() <= 32
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

macro_rules! rules_id {
    ($(#[$meta:meta])* $name:ident, $what:literal, $example:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(try_from = "String")]
        #[schema(value_type = String, pattern = "^[a-z][a-z0-9_]{0,31}$", example = $example)]
        pub struct $name(String);

        impl $name {
            /// The id's text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;

            /// The id form only: whether `/rules` has the id is the server's check (D-092).
            fn try_from(text: String) -> Result<Self, String> {
                if id_form(&text) {
                    Ok(Self(text))
                } else {
                    Err(format!(concat!("not a ", $what, " id: {:?}"), text))
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

rules_id!(
    /// What a building is: an id in `/rules`' `buildings`, such as `drill` (D-092).
    BuildingType,
    "building",
    "drill"
);
rules_id!(
    /// What a ship is: an id in `/rules`' `ships`, such as `colony_ship` (D-092).
    ShipType,
    "ship",
    "colony_ship"
);
rules_id!(
    /// A resource: an id in `/rules`' `resources`, such as `iron_ore` (D-092).
    ResourceId,
    "resource",
    "iron_ore"
);

/// What a fleet does at its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mission {
    /// Colonize an unowned planet (needs a Colony Ship).
    Colonize,
    /// Carry cargo to one of the player's planets (needs a Cargo Vessel).
    Transport,
    /// Move to another planet.
    Move,
}

/// Grams of each resource, loaded or carried, by resource id: `{"iron_ingot": 150000000}`
/// (D-092). A resource not listed is none, and a response lists only positive amounts. In a
/// request a zero means none, and a negative amount is the core's 422 `invalid_cargo`, as
/// before; a key `/rules` doesn't have is refused by the server as the body is decoded.
///
/// A key given twice is refused, naming it, as the struct before it refused a repeated field
/// (R1-2 on #104): never last-wins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(transparent)]
#[schema(example = json!({"iron_ingot": 150000000}))]
pub struct Cargo(pub std::collections::BTreeMap<ResourceId, i64>);

impl<'de> Deserialize<'de> for Cargo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Amounts;

        impl<'de> serde::de::Visitor<'de> for Amounts {
            type Value = Cargo;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("grams of each resource, by resource id")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Cargo, M::Error> {
                let mut amounts = std::collections::BTreeMap::new();
                while let Some((resource, grams)) = map.next_entry::<ResourceId, i64>()? {
                    if amounts.contains_key(&resource) {
                        return Err(serde::de::Error::custom(format!(
                            "resource `{}` is given twice in the cargo",
                            resource.as_str()
                        )));
                    }
                    amounts.insert(resource, grams);
                }
                Ok(Cargo(amounts))
            }
        }

        deserializer.deserialize_map(Amounts)
    }
}

impl Cargo {
    /// The grams of `resource`, 0 if none.
    #[must_use]
    pub fn get(&self, resource: &str) -> i64 {
        self.0
            .iter()
            .find(|(r, _)| r.as_str() == resource)
            .map_or(0, |(_, g)| *g)
    }
}
