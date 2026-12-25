//! The forest solver against today's solver on v0 (slice 72 PR 2a, D-090; PROPOSAL v4 §2.7, "the
//! solver oracle"): on random v0 planets, at and between the stock bounds, over every mix of
//! Drills, Refineries, Shipyards, constructions, demolitions and ship builds, the forest gives
//! `planet_flows`' every field. Rules v0 and v0-fast both.

use proptest::prelude::*;
use voidforge_core::forest::{self, Class, Converter, Draw, Extractor, Network};
use voidforge_core::quantity::Quantity;
use voidforge_core::rules::Rules;
use voidforge_core::solver::planet_flows;
use voidforge_core::state::{
    BuildingKind, BuildingState, PlanetId, ShipBuildStatus, ShipKind, World,
};
use voidforge_testkit::{WorldBuilder, v0_fast_rules, v0_rules};

const ORE: &str = "iron_ore";
const INGOTS: &str = "iron_ingot";

/// The planet as a forest network, built from the World as PR 2b's engine will.
fn network(w: &World, p: PlanetId, rules: &Rules) -> Network<&'static str> {
    let planet = &w.planets[&p];
    let ore = planet.ore.value_at(w.time_ms).unwrap();
    let ingots = planet.ingots.value_at(w.time_ms).unwrap();
    let b = &rules.buildings;
    let mut n = Network {
        stocks: [
            (ORE, Class::of(ore, planet.ore_cap_g)),
            (INGOTS, Class::of(ingots, planet.ingot_cap_g)),
        ]
        .into(),
        extractors: vec![],
        converters: vec![],
        draws: vec![],
    };
    let mut yards = vec![];
    for id in &planet.buildings {
        let building = &w.buildings[id];
        match (building.state, building.kind) {
            (BuildingState::Operational, BuildingKind::Drill) => n.extractors.push(Extractor {
                id: id.0,
                resource: ORE,
                rated_g_per_h: b.drill.output_g_per_h,
            }),
            (BuildingState::Operational, BuildingKind::Refinery) => n.converters.push(Converter {
                id: id.0,
                input: ORE,
                a: 1,
                output: INGOTS,
                b: b.refinery.ingots_per_ore,
                rated_intake_g_per_h: b.refinery.intake_g_per_h,
            }),
            (BuildingState::Operational, BuildingKind::Shipyard) => yards.push(*id),
            (BuildingState::UnderConstruction { rated_g_per_h, .. }, _) => n.draws.push(Draw {
                id: id.0,
                resource: INGOTS,
                rated_g_per_h,
            }),
            (BuildingState::Demolishing { .. }, _) => {}
        }
    }
    for s in w.ship_builds.values() {
        if s.status == ShipBuildStatus::Active && yards.contains(&s.shipyard) {
            n.draws.push(Draw {
                id: s.id.0,
                resource: INGOTS,
                rated_g_per_h: s.rated_g_per_h,
            });
        }
    }
    n
}

/// Where a stock starts: empty, one gram, the middle, one gram short of the cap, or full.
fn level(cap: i64, at: u8) -> i64 {
    match at {
        0 => 0,
        1 => 1,
        2 => cap / 2,
        3 => cap - 1,
        _ => cap,
    }
}

#[derive(Debug, Clone)]
struct Mix {
    fast: bool,
    drills: usize,
    refineries: usize,
    yards: usize,
    constructions: Vec<u8>,
    demolitions: usize,
    builds: Vec<(bool, bool)>,
    ore: u8,
    ingots: u8,
}

fn mix() -> impl Strategy<Value = Mix> {
    (
        any::<bool>(),
        0usize..=4,
        0usize..=4,
        0usize..=2,
        proptest::collection::vec(0u8..3, 0..=3),
        0usize..=2,
        proptest::collection::vec((any::<bool>(), any::<bool>()), 0..=4),
        0u8..5,
        0u8..5,
    )
        .prop_map(
            |(fast, drills, refineries, yards, constructions, demolitions, builds, ore, ingots)| {
                Mix {
                    fast,
                    drills,
                    refineries,
                    yards,
                    constructions,
                    demolitions,
                    builds,
                    ore,
                    ingots,
                }
            },
        )
}

fn world(m: &Mix) -> (World, PlanetId, Rules) {
    let rules = if m.fast { v0_fast_rules() } else { v0_rules() };
    let mut b = WorldBuilder::with_rules(rules.clone());
    let p = b.planet(None);
    for _ in 0..m.drills {
        b.building(p, BuildingKind::Drill, BuildingState::Operational);
    }
    for _ in 0..m.refineries {
        b.building(p, BuildingKind::Refinery, BuildingState::Operational);
    }
    let yards: Vec<_> = (0..m.yards)
        .map(|_| b.building(p, BuildingKind::Shipyard, BuildingState::Operational))
        .collect();
    let kinds = [
        BuildingKind::Drill,
        BuildingKind::Refinery,
        BuildingKind::Shipyard,
    ];
    for &k in &m.constructions {
        b.construction(p, kinds[usize::from(k)], 0);
    }
    for _ in 0..m.demolitions {
        b.demolition(p, BuildingKind::Drill);
    }
    if !yards.is_empty() {
        for (i, &(active, colony)) in m.builds.iter().enumerate() {
            let kind = if colony {
                ShipKind::ColonyShip
            } else {
                ShipKind::CargoVessel
            };
            let status = if active {
                ShipBuildStatus::Active
            } else {
                ShipBuildStatus::Waiting
            };
            b.ship_build(yards[i % yards.len()], kind, status);
        }
    }
    let planet = &b.world().planets[&p];
    let (ore_cap, ingot_cap) = (planet.ore_cap_g, planet.ingot_cap_g);
    b.stocks(
        p,
        Quantity::new(level(ore_cap, m.ore), 0, 0),
        Quantity::new(level(ingot_cap, m.ingots), 0, 0),
    );
    (b.build(), p, rules)
}

/// Every field of today's flows, from the forest's.
fn agrees(m: &Mix) -> Result<(), TestCaseError> {
    let (w, p, rules) = world(m);
    let today = planet_flows(&w, p, &rules).unwrap();
    let n = network(&w, p, &rules);
    let f = forest::solve(&n).unwrap();
    let (ore, ingots) = (f.stocks[ORE], f.stocks[INGOTS]);
    prop_assert_eq!(
        today.drill_output,
        n.extractors.iter().map(|e| e.rated_g_per_h).sum::<i64>()
    );
    prop_assert_eq!(today.drill_actual, ore.production, "drill actual");
    prop_assert_eq!(today.refinery_intake, ingots.granted, "refinery intake");
    prop_assert_eq!(today.refinery_intake, ore.outflow, "ore outflow");
    prop_assert_eq!(today.ingot_output, ingots.production, "ingot output");
    prop_assert_eq!(today.ingot_demand, ingots.demand, "ingot demand");
    prop_assert_eq!(today.ingots_delivered, ingots.outflow, "ingots delivered");
    prop_assert_eq!(today.ore_net, ore.net, "ore net");
    prop_assert_eq!(today.ingot_net, ingots.net, "ingot net");
    // On v0 a build's rate divides by ingots per ore (D-025), so nothing is ever discarded.
    prop_assert_eq!((ore.discard, ingots.discard), (0, 0));
    for e in &n.extractors {
        prop_assert_eq!(
            today.buildings[&voidforge_core::state::BuildingId(e.id)].rate_g_per_h,
            f.extractors[&e.id]
        );
    }
    for c in &n.converters {
        prop_assert_eq!(
            today.buildings[&voidforge_core::state::BuildingId(c.id)].rate_g_per_h,
            f.converters[&c.id].intake
        );
    }
    for d in &n.draws {
        let got = f.draws[&(d.id, INGOTS)];
        let want = today
            .buildings
            .get(&voidforge_core::state::BuildingId(d.id))
            .map(|x| x.rate_g_per_h)
            .or_else(|| {
                today
                    .ship_builds
                    .get(&voidforge_core::state::ShipBuildId(d.id))
                    .map(|x| x.rate_g_per_h)
            })
            .unwrap();
        prop_assert_eq!(want, got, "draw {}", d.id);
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 4000,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x0f0e_57f0_0000_00f0),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_forest_gives_todays_flows_on_v0(m in mix()) {
        agrees(&m)?;
    }
}

/// Every stock level for both stocks, on one busy planet, so each bound pair is hit, not left
/// to chance.
#[test]
fn every_pair_of_stock_bounds_agrees() {
    for fast in [false, true] {
        for ore in 0..5 {
            for ingots in 0..5 {
                let m = Mix {
                    fast,
                    drills: 2,
                    refineries: 3,
                    yards: 1,
                    constructions: vec![0, 2],
                    demolitions: 1,
                    builds: vec![(true, true), (true, false), (false, false)],
                    ore,
                    ingots,
                };
                agrees(&m).unwrap();
            }
        }
    }
}
