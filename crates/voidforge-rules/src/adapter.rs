//! Maps a catalog onto the engine's rules, one to one (slice 72 PR 1, D-088; PR 2b, D-091).
//!
//! The engine is on the catalog: every resource, building and ship of a valid catalog runs, by
//! its id and its role or capabilities. Display text stays here; it is never part of gameplay.

use std::collections::BTreeMap;

use voidforge_core::key::Key;
use voidforge_core::rules::{
    BuildingSpec, HomeworldSpec, MassPoints, ResourceSpec, Role as EngineRole, Rules, ShipSpec,
};
use voidforge_core::state::{BuildingKind, ShipKind};

use crate::catalog::{Catalog, Id, Role};

/// The engine key of a catalog id. Both are `[a-z][a-z0-9_]{0,31}`, checked on load.
fn key(id: &Id) -> Key {
    Key::new(id.as_str()).expect("a catalog id has the key form, checked when it was read")
}

fn amounts(map: &BTreeMap<Id, i64>) -> BTreeMap<Key, i64> {
    map.iter().map(|(id, g)| (key(id), *g)).collect()
}

/// The engine's rules for a catalog. The caller validates the result with [`Rules::validate`].
#[must_use]
pub fn to_rules(c: &Catalog) -> Rules {
    let resources = c
        .resources
        .iter()
        .map(|(id, r)| {
            (
                key(id),
                ResourceSpec {
                    planet_cap_g: r.planet_cap_g,
                    score: MassPoints {
                        points: r.score.points,
                        per_g: r.score.per_g,
                    },
                },
            )
        })
        .collect();
    let buildings = c
        .buildings
        .iter()
        .map(|(id, b)| {
            let role = match &b.role {
                Role::Extractor {
                    resource,
                    rate_g_per_h,
                } => EngineRole::Extractor {
                    resource: key(resource),
                    rate_g_per_h: *rate_g_per_h,
                },
                Role::Converter {
                    input,
                    a,
                    output,
                    b,
                    intake_g_per_h,
                } => EngineRole::Converter {
                    input: key(input),
                    a: *a,
                    output: key(output),
                    b: *b,
                    intake_g_per_h: *intake_g_per_h,
                },
                Role::Shipyard { parallel_builds } => EngineRole::Shipyard {
                    parallel_builds: *parallel_builds,
                },
            };
            (
                BuildingKind(key(id)),
                BuildingSpec {
                    cost: amounts(&b.cost),
                    build_time_ms: b.build_time_ms,
                    demolition_time_ms: b.demolition_time_ms,
                    score: b.score,
                    role,
                },
            )
        })
        .collect();
    let ships = c
        .ships
        .iter()
        .map(|(id, s)| {
            (
                ShipKind(key(id)),
                ShipSpec {
                    cost: amounts(&s.cost),
                    build_time_ms: s.build_time_ms,
                    speed_du_per_h: s.speed_du_per_h,
                    cargo_capacity_g: s.cargo_capacity_g,
                    colonizes: s.colonizes,
                    score: s.score,
                },
            )
        })
        .collect();
    Rules {
        version: c.version,
        name: c.name.clone(),
        hash: crate::hash::rules_hash(c),
        slots: c.slots,
        resources,
        buildings,
        ships,
        homeworld: HomeworldSpec {
            buildings: c
                .homeworld
                .buildings
                .iter()
                .map(|(id, n)| (BuildingKind(key(id)), *n))
                .collect(),
            stocks: amounts(&c.homeworld.stocks),
        },
        planet_score: c.planet_score,
        worldgen: c.worldgen,
    }
}
