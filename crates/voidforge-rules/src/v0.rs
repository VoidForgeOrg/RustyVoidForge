//! Rules v0's ids, and reads of a rule set in v0's terms, for tests and tools that speak v0
//! (slice 72 PR 2b, D-091). The engine names no id; this module is where v0's are written once.
//! Every read panics if the rule set lacks the v0 id it reads: it is for v0 and its variants.

use std::collections::BTreeMap;

use voidforge_core::key::Key;
use voidforge_core::rules::{BuildingSpec, Role, Rules, ShipSpec, build_rate_g_per_h};
use voidforge_core::solver::{Flow, planet_flows, planet_network};
use voidforge_core::state::{
    BuildingId, BuildingKind, BuildingState, Cargo, Deliveries, Delivery, EngineError, PlanetId,
    ShipBuildId, ShipKind, World,
};

/// Iron Ore.
pub const ORE: Key = Key::from_static("iron_ore");
/// Iron Ingots.
pub const INGOT: Key = Key::from_static("iron_ingot");
/// The Drill.
pub const DRILL: BuildingKind = BuildingKind(Key::from_static("drill"));
/// The Refinery.
pub const REFINERY: BuildingKind = BuildingKind(Key::from_static("refinery"));
/// The Shipyard.
pub const SHIPYARD: BuildingKind = BuildingKind(Key::from_static("shipyard"));
/// The Colony Ship.
pub const COLONY_SHIP: ShipKind = ShipKind(Key::from_static("colony_ship"));
/// The Cargo Vessel.
pub const CARGO_VESSEL: ShipKind = ShipKind(Key::from_static("cargo_vessel"));

/// A v0 build: its ingot cost over its build time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    /// The ingots it costs.
    pub cost_g: i64,
    /// How long it takes.
    pub build_time_ms: i64,
}

impl Build {
    /// Its even delivery rate, if exact.
    #[must_use]
    pub fn rate_g_per_h(&self) -> Option<i64> {
        build_rate_g_per_h(self.cost_g, self.build_time_ms)
    }
}

/// The building `kind`.
#[must_use]
pub fn building(r: &Rules, kind: BuildingKind) -> &BuildingSpec {
    &r.buildings[&kind]
}

/// The ship `kind`.
#[must_use]
pub fn ship(r: &Rules, kind: ShipKind) -> &ShipSpec {
    &r.ships[&kind]
}

/// A building's ingot build.
#[must_use]
pub fn building_build(r: &Rules, kind: BuildingKind) -> Build {
    let b = building(r, kind);
    Build {
        cost_g: b.cost.get(&INGOT).copied().unwrap_or(0),
        build_time_ms: b.build_time_ms,
    }
}

/// A ship's ingot build.
#[must_use]
pub fn ship_build(r: &Rules, kind: ShipKind) -> Build {
    let s = ship(r, kind);
    Build {
        cost_g: s.cost.get(&INGOT).copied().unwrap_or(0),
        build_time_ms: s.build_time_ms,
    }
}

/// The Drill's rated output.
#[must_use]
pub fn drill_output_g_per_h(r: &Rules) -> i64 {
    match building(r, DRILL).role {
        Role::Extractor { rate_g_per_h, .. } => rate_g_per_h,
        _ => panic!("the drill is not an extractor"),
    }
}

/// The Refinery's rated intake and its ingots per gram of ore.
#[must_use]
pub fn refinery(r: &Rules) -> (i64, i64) {
    match building(r, REFINERY).role {
        Role::Converter {
            a: 1,
            b,
            intake_g_per_h,
            ..
        } => (intake_g_per_h, b),
        _ => panic!("the refinery is not a 1 -> k converter"),
    }
}

/// The Refinery's rated intake.
#[must_use]
pub fn refinery_intake_g_per_h(r: &Rules) -> i64 {
    refinery(r).0
}

/// Ingots per gram of ore.
#[must_use]
pub fn ingots_per_ore(r: &Rules) -> i64 {
    refinery(r).1
}

/// The Refinery's rated output: intake times the ratio.
#[must_use]
pub fn refinery_output_g_per_h(r: &Rules) -> i64 {
    let (intake, k) = refinery(r);
    intake.strict_mul(k)
}

/// The Shipyard's parallel builds.
#[must_use]
pub fn parallel_builds(r: &Rules) -> u32 {
    match building(r, SHIPYARD).role {
        Role::Shipyard { parallel_builds } => parallel_builds,
        _ => panic!("the shipyard is not a shipyard"),
    }
}

/// The ore cap.
#[must_use]
pub fn ore_cap_g(r: &Rules) -> i64 {
    r.cap_g(ORE)
}

/// The ingot cap.
#[must_use]
pub fn ingot_cap_g(r: &Rules) -> i64 {
    r.cap_g(INGOT)
}

/// The homeworld's starting ore.
#[must_use]
pub fn home_ore_g(r: &Rules) -> i64 {
    r.homeworld.stocks.get(&ORE).copied().unwrap_or(0)
}

/// The homeworld's starting ingots.
#[must_use]
pub fn home_ingots_g(r: &Rules) -> i64 {
    r.homeworld.stocks.get(&INGOT).copied().unwrap_or(0)
}

/// The homeworld's starting buildings of `kind`.
#[must_use]
pub fn home_count(r: &Rules, kind: BuildingKind) -> u32 {
    r.homeworld.buildings.get(&kind).copied().unwrap_or(0)
}

/// v0 cargo: ore and ingots, in grams.
#[must_use]
pub fn cargo(ore_g: i64, ingots_g: i64) -> Cargo {
    Cargo::new([(ORE, ore_g), (INGOT, ingots_g)])
}

/// A planet's flows in v0's terms, all in grams per hour: the engine's own flows
/// ([`voidforge_core::solver::planet_flows`] on its network, [`planet_network`]) read as the
/// pre-catalog solver's fields (D-090's correspondence).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flows {
    /// e: rated extraction summed over operational Drills.
    pub drill_output: i64,
    /// q: rated intake summed over operational Refineries.
    pub refinery_demand: i64,
    /// A: what the Refineries take in.
    pub refinery_intake: i64,
    /// O: ingots made.
    pub ingot_output: i64,
    /// Rated demand summed over constructions and active ship builds.
    pub ingot_demand: i64,
    /// Ingots delivered to those consumers in total.
    pub ingots_delivered: i64,
    /// What the Drills extract.
    pub drill_actual: i64,
    /// Ore stock net rate.
    pub ore_net: i64,
    /// Ingot stock net rate.
    pub ingot_net: i64,
    /// Every building's and construction's flow.
    pub buildings: BTreeMap<BuildingId, Flow>,
    /// Every active ship build's flow.
    pub ship_builds: BTreeMap<ShipBuildId, Flow>,
}

/// The engine's flows of `planet` at world time, in v0's terms.
///
/// # Errors
/// As [`planet_flows`].
pub fn flows(world: &World, planet: PlanetId, rules: &Rules) -> Result<Flows, EngineError> {
    let n = planet_network(world, planet, rules)?;
    let f = planet_flows(world, planet, rules)?;
    let (ore, ingots) = (f.stocks[&ORE], f.stocks[&INGOT]);
    Ok(Flows {
        drill_output: n.extractors.iter().map(|e| e.rated_g_per_h).sum(),
        refinery_demand: n.converters.iter().map(|c| c.rated_intake_g_per_h).sum(),
        refinery_intake: ingots.granted,
        ingot_output: ingots.production,
        ingot_demand: ingots.demand,
        ingots_delivered: ingots.outflow,
        drill_actual: ore.production,
        ore_net: ore.net,
        ingot_net: ingots.net,
        buildings: f.buildings,
        ship_builds: f.ship_builds,
    })
}

/// A build's single ingot delivery, as v0 builds have.
///
/// # Panics
/// If the build has a delivery other than ingots.
#[must_use]
pub fn delivery(parts: &Deliveries) -> Delivery {
    assert_eq!(parts.len(), 1, "a v0 build delivers ingots only: {parts:?}");
    parts[&INGOT]
}

/// A construction's single ingot delivery; `None` for a building not under construction.
#[must_use]
pub fn construction(state: &BuildingState) -> Option<Delivery> {
    match state {
        BuildingState::UnderConstruction { parts } => Some(delivery(parts)),
        _ => None,
    }
}

/// A ship kind's spec, to edit in a test's rules.
///
/// # Panics
/// If the rules have no such ship.
pub fn ship_mut(rules: &mut Rules, kind: ShipKind) -> &mut ShipSpec {
    rules.ships.get_mut(&kind).expect("a v0 ship")
}

/// Sets the Drill's extraction rate.
///
/// # Panics
/// If the rules have no v0 Drill.
pub fn set_drill_output(rules: &mut Rules, g_per_h: i64) {
    match &mut rules.buildings.get_mut(&DRILL).expect("a v0 drill").role {
        Role::Extractor { rate_g_per_h, .. } => *rate_g_per_h = g_per_h,
        other => panic!("the drill is not an extractor: {other:?}"),
    }
}

/// Sets the Refinery's intake rate and its ingots per ore.
///
/// # Panics
/// If the rules have no v0 Refinery.
pub fn set_refinery(rules: &mut Rules, intake: i64, ingots_per_ore: i64) {
    match &mut rules
        .buildings
        .get_mut(&REFINERY)
        .expect("a v0 refinery")
        .role
    {
        Role::Converter {
            intake_g_per_h, b, ..
        } => {
            *intake_g_per_h = intake;
            *b = ingots_per_ore;
        }
        other => panic!("the refinery is not a converter: {other:?}"),
    }
}

/// Sets a resource's planet cap.
///
/// # Panics
/// If the rules have no such resource.
pub fn set_cap(rules: &mut Rules, resource: Key, g: i64) {
    rules
        .resources
        .get_mut(&resource)
        .expect("a v0 resource")
        .planet_cap_g = g;
}
