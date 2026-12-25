//! Rules v0's ids, and reads of a rule set in v0's terms, for tests and tools that speak v0
//! (slice 72 PR 2b, D-091). The engine names no id; this module is where v0's are written once.
//! Every read panics if the rule set lacks the v0 id it reads: it is for v0 and its variants.

use voidforge_core::key::Key;
use voidforge_core::rules::{BuildingSpec, Role, Rules, ShipSpec, build_rate_g_per_h};
use voidforge_core::state::{BuildingKind, ShipKind};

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
    intake * k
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
