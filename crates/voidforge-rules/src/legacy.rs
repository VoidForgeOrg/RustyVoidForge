//! The pre-catalog single-file parser, kept for tests only (slice 72 PR 1, D-088).
//!
//! It is not reachable from any binary (only tests, and other crates' tests through the
//! `test-support` feature, use it): the loader reads only rule-set directories. Tests use it
//! to prove the new sets equal today's files value for value, and to keep exercising
//! `Rules::validate`'s invariant checks on hand-edited files.

use serde::Deserialize;
use std::collections::BTreeMap;

use voidforge_core::key::Key;
use voidforge_core::rules::{
    BuildingSpec, HomeworldSpec, MassPoints, ResourceSpec, Role, Rules, RulesError, ShipSpec,
    WorldgenSpec,
};
use voidforge_core::state::{BuildingKind, ShipKind};

/// Why a legacy rules file was rejected.
#[derive(Debug, thiserror::Error)]
pub enum LegacyError {
    /// Not valid TOML, or not the rules schema: a missing, unknown or mistyped field. The
    /// message names the field and the line.
    #[error("invalid rules file: {0}")]
    Schema(String),
    /// Well-formed, but a value breaks a rules invariant.
    #[error("invalid rules: {0}")]
    Invalid(#[from] RulesError),
}

/// Parses and validates the text of a rules file.
pub fn parse(text: &str) -> Result<Rules, LegacyError> {
    let file: File =
        toml::from_str(text).map_err(|error| LegacyError::Schema(error.to_string()))?;
    let rules = file.into_rules()?;
    rules.validate()?;
    Ok(rules)
}

// The file schema. It mirrors the core types field for field; keeping it separate lets the core
// stay free of serde until it needs serde for snapshots.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    name: String,
    planet: Planet,
    homeworld: Homeworld,
    buildings: Buildings,
    ships: Ships,
    scoring: Scoring,
    worldgen: Worldgen,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Planet {
    slots: u32,
    ore_cap_g: i64,
    ingot_cap_g: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Homeworld {
    drills: u32,
    refineries: u32,
    ore_g: i64,
    ingots_g: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Buildings {
    drill: Drill,
    refinery: Refinery,
    shipyard: Shipyard,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drill {
    cost_g: i64,
    build_time_ms: i64,
    demolition_time_ms: i64,
    output_g_per_h: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Refinery {
    cost_g: i64,
    build_time_ms: i64,
    demolition_time_ms: i64,
    intake_g_per_h: i64,
    ingots_per_ore: i64,
    output_g_per_h: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shipyard {
    cost_g: i64,
    build_time_ms: i64,
    demolition_time_ms: i64,
    parallel_builds: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ships {
    colony_ship: Ship,
    cargo_vessel: Ship,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ship {
    cost_g: i64,
    build_time_ms: i64,
    speed_du_per_h: i64,
    cargo_capacity_g: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scoring {
    planet: i64,
    drill: i64,
    refinery: i64,
    shipyard: i64,
    colony_ship: i64,
    cargo_vessel: i64,
    ore: Mass,
    ingots: Mass,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mass {
    points: i64,
    per_g: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Worldgen {
    planets_per_expected_player: u32,
    cube_size_du: i64,
    min_planet_spacing_du: i64,
    homeworld_min_spacing_du: i64,
    homeworld_neighbor_radius_du: i64,
    homeworld_min_neighbors: u32,
}

impl File {
    /// The legacy file in the catalog's shape, under Rules v0's ids (D-091). Its refinery is a
    /// `1 iron_ore -> k iron_ingot` converter; the file's own `output_g_per_h` must be the
    /// intake times k, as the legacy rules required.
    fn into_rules(self) -> Result<Rules, RulesError> {
        let r = &self.buildings.refinery;
        let expected = i128::from(r.intake_g_per_h).strict_mul(i128::from(r.ingots_per_ore));
        if i128::from(r.output_g_per_h) != expected {
            return Err(RulesError {
                field: "buildings.refinery.output_g_per_h".to_owned(),
                problem: format!(
                    "must be intake_g_per_h times ingots_per_ore ({} x {} = {expected}), got {}",
                    r.intake_g_per_h, r.ingots_per_ore, r.output_g_per_h
                ),
            });
        }
        let key = Key::from_static;
        let (ore, ingot) = (key("iron_ore"), key("iron_ingot"));
        let ingots = |g: i64| BTreeMap::from([(ingot, g)]);
        let b = self.buildings;
        let s = self.ships;
        let sc = self.scoring;
        let building = |cost_g, build_time_ms, demolition_time_ms, score, role| BuildingSpec {
            cost: ingots(cost_g),
            build_time_ms,
            demolition_time_ms,
            score,
            role,
        };
        let ship = |ship: Ship, colonizes, score| ShipSpec {
            cost: ingots(ship.cost_g),
            build_time_ms: ship.build_time_ms,
            speed_du_per_h: ship.speed_du_per_h,
            cargo_capacity_g: ship.cargo_capacity_g,
            colonizes,
            score,
        };
        let mass = |mass: Mass| MassPoints {
            points: mass.points,
            per_g: mass.per_g,
        };
        let (drill, refinery, shipyard) = (
            BuildingKind(key("drill")),
            BuildingKind(key("refinery")),
            BuildingKind(key("shipyard")),
        );
        Ok(Rules {
            version: self.version,
            name: self.name,
            // A legacy file has no catalog, so no rules hash (Rules::hash).
            hash: [0; 32],
            slots: self.planet.slots,
            resources: BTreeMap::from([
                (
                    ore,
                    ResourceSpec {
                        planet_cap_g: self.planet.ore_cap_g,
                        score: mass(sc.ore),
                    },
                ),
                (
                    ingot,
                    ResourceSpec {
                        planet_cap_g: self.planet.ingot_cap_g,
                        score: mass(sc.ingots),
                    },
                ),
            ]),
            buildings: BTreeMap::from([
                (
                    drill,
                    building(
                        b.drill.cost_g,
                        b.drill.build_time_ms,
                        b.drill.demolition_time_ms,
                        sc.drill,
                        Role::Extractor {
                            resource: ore,
                            rate_g_per_h: b.drill.output_g_per_h,
                        },
                    ),
                ),
                (
                    refinery,
                    building(
                        b.refinery.cost_g,
                        b.refinery.build_time_ms,
                        b.refinery.demolition_time_ms,
                        sc.refinery,
                        Role::Converter {
                            input: ore,
                            a: 1,
                            output: ingot,
                            b: b.refinery.ingots_per_ore,
                            intake_g_per_h: b.refinery.intake_g_per_h,
                        },
                    ),
                ),
                (
                    shipyard,
                    building(
                        b.shipyard.cost_g,
                        b.shipyard.build_time_ms,
                        b.shipyard.demolition_time_ms,
                        sc.shipyard,
                        Role::Shipyard {
                            parallel_builds: b.shipyard.parallel_builds,
                        },
                    ),
                ),
            ]),
            ships: BTreeMap::from([
                (
                    ShipKind(key("colony_ship")),
                    ship(s.colony_ship, true, sc.colony_ship),
                ),
                (
                    ShipKind(key("cargo_vessel")),
                    ship(s.cargo_vessel, false, sc.cargo_vessel),
                ),
            ]),
            homeworld: HomeworldSpec {
                buildings: BTreeMap::from([
                    (drill, self.homeworld.drills),
                    (refinery, self.homeworld.refineries),
                ]),
                stocks: BTreeMap::from([
                    (ore, self.homeworld.ore_g),
                    (ingot, self.homeworld.ingots_g),
                ]),
            },
            planet_score: sc.planet,
            worldgen: WorldgenSpec {
                planets_per_expected_player: self.worldgen.planets_per_expected_player,
                cube_size_du: self.worldgen.cube_size_du,
                min_planet_spacing_du: self.worldgen.min_planet_spacing_du,
                homeworld_min_spacing_du: self.worldgen.homeworld_min_spacing_du,
                homeworld_neighbor_radius_du: self.worldgen.homeworld_neighbor_radius_du,
                homeworld_min_neighbors: self.worldgen.homeworld_min_neighbors,
            },
        })
    }
}
