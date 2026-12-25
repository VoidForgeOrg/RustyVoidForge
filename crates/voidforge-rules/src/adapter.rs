//! Maps a catalog onto today's engine rules (slice 72 PR 1, D-088).
//!
//! Until PR 2 puts the engine on the catalog, the engine knows exactly five kinds (`drill`,
//! `refinery`, `shipyard`, `colony_ship`, `cargo_vessel`) and two resources (`iron_ore`,
//! `iron_ingot`). Anything else is refused here, naming the id, with "not supported until
//! slice 72 PR 2". Nothing is dropped and nothing is guessed.

use std::collections::BTreeMap;

use voidforge_core::rules::{
    BuildCost, BuildingSpecs, DrillSpec, HomeworldSpec, MassPoints, PlanetSpec, RefinerySpec,
    Rules, ScoringSpecs, ShipSpec, ShipSpecs, ShipyardSpec,
};

use crate::catalog::{Building, Catalog, Id, Role, Ship};

/// Why a valid catalog can't run on today's engine.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not supported until slice 72 PR 2: {0}")]
pub struct Unsupported(pub String);

const ORE: &str = "iron_ore";
const INGOT: &str = "iron_ingot";
const RESOURCES: [&str; 2] = [ORE, INGOT];
const BUILDINGS: [&str; 3] = ["drill", "refinery", "shipyard"];
const SHIPS: [&str; 2] = ["colony_ship", "cargo_vessel"];

fn unsupported(what: impl Into<String>) -> Unsupported {
    Unsupported(what.into())
}

/// Exactly these ids, no more and no fewer.
fn exact_ids<T>(category: &str, map: &BTreeMap<Id, T>, known: &[&str]) -> Result<(), Unsupported> {
    let extra: Vec<&str> = map
        .keys()
        .map(Id::as_str)
        .filter(|id| !known.contains(id))
        .collect();
    if !extra.is_empty() {
        return Err(unsupported(format!(
            "{category} {}: today's engine has only {}",
            extra.join(", "),
            known.join(", ")
        )));
    }
    let missing: Vec<&str> = known
        .iter()
        .copied()
        .filter(|id| !map.keys().any(|k| k.as_str() == *id))
        .collect();
    if !missing.is_empty() {
        return Err(unsupported(format!(
            "{category} {} missing: today's engine needs all of {}",
            missing.join(", "),
            known.join(", ")
        )));
    }
    Ok(())
}

fn get<'a, T>(map: &'a BTreeMap<Id, T>, id: &str) -> &'a T {
    map.iter()
        .find(|(k, _)| k.as_str() == id)
        .map(|(_, v)| v)
        .unwrap_or_else(|| unreachable!("exact_ids checked {id}"))
}

/// A cost in ingots only.
fn ingot_cost(
    path: &str,
    cost: &BTreeMap<Id, i64>,
    build_time_ms: i64,
) -> Result<BuildCost, Unsupported> {
    let other: Vec<&str> = cost
        .keys()
        .map(Id::as_str)
        .filter(|r| *r != INGOT)
        .collect();
    if !other.is_empty() {
        return Err(unsupported(format!(
            "{path}.cost in {}: today's engine charges iron_ingot only",
            other.join(", ")
        )));
    }
    let cost_g = cost
        .iter()
        .find(|(k, _)| k.as_str() == INGOT)
        .map(|(_, g)| *g)
        .ok_or_else(|| {
            unsupported(format!(
                "{path}.cost: today's engine needs an iron_ingot cost"
            ))
        })?;
    Ok(BuildCost {
        cost_g,
        build_time_ms,
    })
}

fn building_cost(id: &str, b: &Building) -> Result<BuildCost, Unsupported> {
    ingot_cost(&format!("buildings.{id}"), &b.cost, b.build_time_ms)
}

fn ship(id: &str, s: &Ship, colonizes: bool) -> Result<ShipSpec, Unsupported> {
    if s.colonizes != colonizes {
        return Err(unsupported(format!(
            "ships.{id}: today's engine has colonizes = {colonizes} for it"
        )));
    }
    Ok(ShipSpec {
        build: ingot_cost(&format!("ships.{id}"), &s.cost, s.build_time_ms)?,
        speed_du_per_h: s.speed_du_per_h,
        cargo_capacity_g: s.cargo_capacity_g,
    })
}

/// Today's engine rules for a catalog, or what it can't represent. The caller validates the
/// result with [`Rules::validate`].
pub fn to_rules(c: &Catalog) -> Result<Rules, Unsupported> {
    exact_ids("resources", &c.resources, &RESOURCES)?;
    exact_ids("buildings", &c.buildings, &BUILDINGS)?;
    exact_ids("ships", &c.ships, &SHIPS)?;

    let drill = get(&c.buildings, "drill");
    let output_g_per_h = match &drill.role {
        Role::Extractor {
            resource,
            rate_g_per_h,
        } if resource.as_str() == ORE => *rate_g_per_h,
        _ => {
            return Err(unsupported(
                "buildings.drill: today's engine needs it to extract iron_ore",
            ));
        }
    };
    let refinery = get(&c.buildings, "refinery");
    let (intake_g_per_h, ingots_per_ore) = match &refinery.role {
        Role::Converter {
            input,
            a: 1,
            output,
            b,
            intake_g_per_h,
        } if input.as_str() == ORE && output.as_str() == INGOT => (*intake_g_per_h, *b),
        Role::Converter { .. } => {
            return Err(unsupported(
                "buildings.refinery: today's engine needs a recipe of the form \"1 iron_ore -> k iron_ingot\"",
            ));
        }
        _ => {
            return Err(unsupported(
                "buildings.refinery: today's engine needs it to be a converter",
            ));
        }
    };
    let refinery_output = intake_g_per_h
        .checked_mul(ingots_per_ore)
        .ok_or_else(|| unsupported("buildings.refinery: its output rate is too large"))?;
    let shipyard = get(&c.buildings, "shipyard");
    let parallel_builds = match &shipyard.role {
        Role::Shipyard { parallel_builds } => *parallel_builds,
        _ => {
            return Err(unsupported(
                "buildings.shipyard: today's engine needs it to be a shipyard",
            ));
        }
    };

    let home = &c.homeworld;
    let extra: Vec<&str> = home
        .buildings
        .keys()
        .map(Id::as_str)
        .filter(|b| *b != "drill" && *b != "refinery")
        .collect();
    if !extra.is_empty() {
        return Err(unsupported(format!(
            "homeworld.buildings {}: today's engine starts a homeworld with drills and refineries only",
            extra.join(", ")
        )));
    }
    let count = |id: &str| {
        home.buildings
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .map(|(_, n)| *n)
            .unwrap_or(0)
    };
    let stock = |id: &str| {
        home.stocks
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .map(|(_, g)| *g)
            .unwrap_or(0)
    };
    let ore = get(&c.resources, ORE);
    let ingot = get(&c.resources, INGOT);

    Ok(Rules {
        version: c.version,
        name: c.name.clone(),
        planet: PlanetSpec {
            slots: c.slots,
            ore_cap_g: ore.planet_cap_g,
            ingot_cap_g: ingot.planet_cap_g,
        },
        homeworld: HomeworldSpec {
            drills: count("drill"),
            refineries: count("refinery"),
            ore_g: stock(ORE),
            ingots_g: stock(INGOT),
        },
        buildings: BuildingSpecs {
            drill: DrillSpec {
                build: building_cost("drill", drill)?,
                demolition_time_ms: drill.demolition_time_ms,
                output_g_per_h,
            },
            refinery: RefinerySpec {
                build: building_cost("refinery", refinery)?,
                demolition_time_ms: refinery.demolition_time_ms,
                intake_g_per_h,
                ingots_per_ore,
                output_g_per_h: refinery_output,
            },
            shipyard: ShipyardSpec {
                build: building_cost("shipyard", shipyard)?,
                demolition_time_ms: shipyard.demolition_time_ms,
                parallel_builds,
            },
        },
        ships: ShipSpecs {
            colony_ship: ship("colony_ship", get(&c.ships, "colony_ship"), true)?,
            cargo_vessel: ship("cargo_vessel", get(&c.ships, "cargo_vessel"), false)?,
        },
        scoring: ScoringSpecs {
            planet: c.planet_score,
            drill: drill.score,
            refinery: refinery.score,
            shipyard: shipyard.score,
            colony_ship: get(&c.ships, "colony_ship").score,
            cargo_vessel: get(&c.ships, "cargo_vessel").score,
            ore: MassPoints {
                points: ore.score.points,
                per_g: ore.score.per_g,
            },
            ingots: MassPoints {
                points: ingot.score.points,
                per_g: ingot.score.per_g,
            },
        },
        worldgen: c.worldgen,
    })
}
