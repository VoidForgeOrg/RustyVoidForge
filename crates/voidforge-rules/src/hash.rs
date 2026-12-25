//! The rules hash, `vf-rules-hash/1` (slice 72, D-088).
//!
//! BLAKE3-256 over the postcard encoding of [`Canonical`]: every gameplay value of a catalog, in
//! id order, and nothing that is only display (`name`, `short`, `plural`, `order`,
//! `description`, the set's own name). It covers the derived values, not a derivation, so a set
//! written by hand and the same set derived hash the same. Changing what it covers means a new
//! tag, `vf-rules-hash/2`, never a silent change.

use serde::Serialize;

use crate::catalog::{Catalog, Role};

/// The version tag at the start of the hashed bytes.
pub const TAG: &str = "vf-rules-hash/1";

#[derive(Serialize)]
struct Canonical<'a> {
    tag: &'a str,
    version: u32,
    slots: u32,
    planet_score: i64,
    resources: Vec<(&'a str, i64, i64, i64)>,
    buildings: Vec<CanonicalBuilding<'a>>,
    ships: Vec<CanonicalShip<'a>>,
    homeworld_buildings: Vec<(&'a str, u32)>,
    homeworld_stocks: Vec<(&'a str, i64)>,
    worldgen: (u32, i64, i64, i64, i64, u32),
}

#[derive(Serialize)]
struct CanonicalBuilding<'a> {
    id: &'a str,
    cost: Vec<(&'a str, i64)>,
    build_time_ms: i64,
    demolition_time_ms: i64,
    score: i64,
    role: CanonicalRole<'a>,
}

#[derive(Serialize)]
enum CanonicalRole<'a> {
    Extractor(&'a str, i64),
    Converter(&'a str, i64, &'a str, i64, i64),
    Shipyard(u32),
}

#[derive(Serialize)]
struct CanonicalShip<'a> {
    id: &'a str,
    cost: Vec<(&'a str, i64)>,
    build_time_ms: i64,
    speed_du_per_h: i64,
    cargo_capacity_g: i64,
    colonizes: bool,
    score: i64,
}

/// The canonical bytes the hash covers.
pub fn canonical_bytes(c: &Catalog) -> Vec<u8> {
    let canonical = Canonical {
        tag: TAG,
        version: c.version,
        slots: c.slots,
        planet_score: c.planet_score,
        resources: c
            .resources
            .iter()
            .map(|(id, r)| (id.as_str(), r.planet_cap_g, r.score.points, r.score.per_g))
            .collect(),
        buildings: c
            .buildings
            .iter()
            .map(|(id, b)| CanonicalBuilding {
                id: id.as_str(),
                cost: b.cost.iter().map(|(k, v)| (k.as_str(), *v)).collect(),
                build_time_ms: b.build_time_ms,
                demolition_time_ms: b.demolition_time_ms,
                score: b.score,
                role: match &b.role {
                    Role::Extractor {
                        resource,
                        rate_g_per_h,
                    } => CanonicalRole::Extractor(resource.as_str(), *rate_g_per_h),
                    Role::Converter {
                        input,
                        a,
                        output,
                        b,
                        intake_g_per_h,
                    } => CanonicalRole::Converter(
                        input.as_str(),
                        *a,
                        output.as_str(),
                        *b,
                        *intake_g_per_h,
                    ),
                    Role::Shipyard { parallel_builds } => CanonicalRole::Shipyard(*parallel_builds),
                },
            })
            .collect(),
        ships: c
            .ships
            .iter()
            .map(|(id, s)| CanonicalShip {
                id: id.as_str(),
                cost: s.cost.iter().map(|(k, v)| (k.as_str(), *v)).collect(),
                build_time_ms: s.build_time_ms,
                speed_du_per_h: s.speed_du_per_h,
                cargo_capacity_g: s.cargo_capacity_g,
                colonizes: s.colonizes,
                score: s.score,
            })
            .collect(),
        homeworld_buildings: c
            .homeworld
            .buildings
            .iter()
            .map(|(id, n)| (id.as_str(), *n))
            .collect(),
        homeworld_stocks: c
            .homeworld
            .stocks
            .iter()
            .map(|(id, g)| (id.as_str(), *g))
            .collect(),
        worldgen: (
            c.worldgen.planets_per_expected_player,
            c.worldgen.cube_size_du,
            c.worldgen.min_planet_spacing_du,
            c.worldgen.homeworld_min_spacing_du,
            c.worldgen.homeworld_neighbor_radius_du,
            c.worldgen.homeworld_min_neighbors,
        ),
    };
    // Serializing these plain structs into a Vec cannot fail.
    postcard::to_allocvec(&canonical).unwrap_or_else(|e| unreachable!("postcard: {e}"))
}

/// The catalog's `vf-rules-hash/1`.
pub fn rules_hash(c: &Catalog) -> [u8; 32] {
    *blake3::hash(&canonical_bytes(c)).as_bytes()
}

/// A hash as 64 lowercase hex characters.
pub fn hex(hash: &[u8; 32]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}
