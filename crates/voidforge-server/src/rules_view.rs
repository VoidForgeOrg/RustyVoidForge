//! `GET /rules` (P4.1r, D-058): the rules the running universe was loaded with, as
//! [`RulesView`]. `serve` maps the `Rules` it verified against the universe (D-050) once, and
//! the route answers the bytes built then: no file is read per request, and nothing can go
//! stale, since the rules are fixed for the process.
//!
//! The wire's rules view is closed until slice 72 PR 3: Rules v0's two resources, three
//! buildings and two ships, each in v0's shape. [`view`] maps exactly that and refuses anything
//! else, naming it, so `serve` refuses at start a catalog the wire can't carry (D-091) rather
//! than dropping or renaming what it can't show. Worldgen is dropped, as before (the advisor's
//! A1: a seed-time detail).

use axum::body::Bytes;
use voidforge_api_types::rules::{
    BuildingRules, DrillRules, HomeworldRules, MassPointsRules, PlanetRules, RefineryRules,
    RulesView, ScoringRules, ShipKindRules, ShipRules, ShipyardRules,
};
use voidforge_host::{Key, MassPoints, Role, Rules};
use voidforge_rules::v0;

/// Why the wire can't carry a rule set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the API can't show these rules until slice 72 PR 3: {0}")]
pub struct Unrepresentable(pub String);

fn refuse(what: impl Into<String>) -> Unrepresentable {
    Unrepresentable(what.into())
}

/// Exactly these ids.
fn exactly<'a>(
    what: &str,
    have: impl Iterator<Item = &'a Key>,
    want: &[Key],
) -> Result<(), Unrepresentable> {
    let have: Vec<Key> = have.copied().collect();
    let mut want = want.to_vec();
    want.sort();
    if have != want {
        let names = |v: &[Key]| v.iter().map(Key::as_str).collect::<Vec<_>>().join(", ");
        return Err(refuse(format!(
            "{what} are {}; the API has exactly {}",
            names(&have),
            names(&want)
        )));
    }
    Ok(())
}

/// The ingots a v0-shaped build costs, refusing any other resource.
fn ingots_only(
    path: &str,
    cost: &std::collections::BTreeMap<Key, i64>,
) -> Result<i64, Unrepresentable> {
    if cost.keys().any(|r| *r != v0::INGOT) {
        return Err(refuse(format!(
            "{path} costs something other than iron_ingot"
        )));
    }
    Ok(cost.get(&v0::INGOT).copied().unwrap_or(0))
}

/// Whether the wire can carry `rules`: the check `serve` runs at start.
///
/// # Errors
/// [`Unrepresentable`], naming the first id or shape the wire has no place for.
pub fn representable(rules: &Rules) -> Result<(), Unrepresentable> {
    view(rules).map(|_| ())
}

/// The view of `rules`.
///
/// # Errors
/// [`Unrepresentable`] for a rule set beyond Rules v0's ids and shapes.
pub fn view(rules: &Rules) -> Result<RulesView, Unrepresentable> {
    exactly(
        "the resources",
        rules.resources.keys(),
        &[v0::ORE, v0::INGOT],
    )?;
    exactly(
        "the buildings",
        rules.buildings.keys().map(|k| &k.0),
        &[v0::DRILL.0, v0::REFINERY.0, v0::SHIPYARD.0],
    )?;
    exactly(
        "the ships",
        rules.ships.keys().map(|k| &k.0),
        &[v0::COLONY_SHIP.0, v0::CARGO_VESSEL.0],
    )?;
    let drill = v0::building(rules, v0::DRILL);
    let output_g_per_h = match drill.role {
        Role::Extractor {
            resource,
            rate_g_per_h,
        } if resource == v0::ORE => rate_g_per_h,
        _ => return Err(refuse("the drill does not extract iron_ore")),
    };
    let refinery = v0::building(rules, v0::REFINERY);
    let (intake_g_per_h, ingots_per_ore) = match refinery.role {
        Role::Converter {
            input,
            a: 1,
            output,
            b,
            intake_g_per_h,
        } if input == v0::ORE && output == v0::INGOT => (intake_g_per_h, b),
        _ => return Err(refuse("the refinery is not \"1 iron_ore -> k iron_ingot\"")),
    };
    let output = intake_g_per_h
        .checked_mul(ingots_per_ore)
        .ok_or_else(|| refuse("the refinery's output rate leaves 64 bits"))?;
    let shipyard = v0::building(rules, v0::SHIPYARD);
    let Role::Shipyard { parallel_builds } = shipyard.role else {
        return Err(refuse("the shipyard does not have the shipyard role"));
    };
    let (colony, cargo) = (
        v0::ship(rules, v0::COLONY_SHIP),
        v0::ship(rules, v0::CARGO_VESSEL),
    );
    if !colony.colonizes || cargo.colonizes {
        return Err(refuse(
            "the colony ship must colonize and the cargo vessel must not",
        ));
    }
    if rules
        .homeworld
        .buildings
        .keys()
        .any(|k| *k != v0::DRILL && *k != v0::REFINERY)
    {
        return Err(refuse(
            "the homeworld starts with buildings other than drills and refineries",
        ));
    }
    let ship_rules = |path: &str, s: &voidforge_host::ShipSpec| {
        Ok::<_, Unrepresentable>(ShipKindRules {
            cost_g: ingots_only(path, &s.cost)?,
            build_time_ms: s.build_time_ms,
            speed_du_per_h: s.speed_du_per_h,
            cargo_capacity_g: s.cargo_capacity_g,
        })
    };
    let mass = |m: MassPoints| MassPointsRules {
        points: m.points,
        per_g: m.per_g,
    };
    Ok(RulesView {
        version: rules.version,
        name: rules.name.clone(),
        planet: PlanetRules {
            slots: rules.slots,
            ore_cap_g: v0::ore_cap_g(rules),
            ingot_cap_g: v0::ingot_cap_g(rules),
        },
        homeworld: HomeworldRules {
            drills: v0::home_count(rules, v0::DRILL),
            refineries: v0::home_count(rules, v0::REFINERY),
            ore_g: v0::home_ore_g(rules),
            ingots_g: v0::home_ingots_g(rules),
        },
        buildings: BuildingRules {
            drill: DrillRules {
                cost_g: ingots_only("buildings.drill", &drill.cost)?,
                build_time_ms: drill.build_time_ms,
                demolition_time_ms: drill.demolition_time_ms,
                output_g_per_h,
            },
            refinery: RefineryRules {
                cost_g: ingots_only("buildings.refinery", &refinery.cost)?,
                build_time_ms: refinery.build_time_ms,
                demolition_time_ms: refinery.demolition_time_ms,
                intake_g_per_h,
                ingots_per_ore,
                output_g_per_h: output,
            },
            shipyard: ShipyardRules {
                cost_g: ingots_only("buildings.shipyard", &shipyard.cost)?,
                build_time_ms: shipyard.build_time_ms,
                demolition_time_ms: shipyard.demolition_time_ms,
                parallel_builds,
            },
        },
        ships: ShipRules {
            colony_ship: ship_rules("ships.colony_ship", colony)?,
            cargo_vessel: ship_rules("ships.cargo_vessel", cargo)?,
        },
        scoring: ScoringRules {
            planet: rules.planet_score,
            drill: drill.score,
            refinery: refinery.score,
            shipyard: shipyard.score,
            colony_ship: colony.score,
            cargo_vessel: cargo.score,
            ore: mass(rules.resources[&v0::ORE].score),
            ingots: mass(rules.resources[&v0::INGOT].score),
        },
    })
}

/// The view as the JSON `GET /rules` answers, built once.
///
/// # Errors
/// [`Unrepresentable`], as [`view`]; `serve` has checked [`representable`] first.
///
/// # Panics
/// Never in practice: the view is plain integers and a string, which always serialize.
pub fn body(rules: &Rules) -> Result<Bytes, Unrepresentable> {
    Ok(Bytes::from(
        serde_json::to_vec(&view(rules)?).expect("the rules view serializes"),
    ))
}
