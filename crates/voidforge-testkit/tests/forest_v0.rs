//! The engine's v0 network (slice 72 PR 2b, D-090, D-091; PROPOSAL v4 §2.7, "the solver
//! oracle"). PR 2a showed, on these same random v0 planets, that the forest on the network below
//! gives the pre-catalog solver's every flow. Here the engine's own builder,
//! [`planet_network`], must build exactly that network from the catalog-shaped World (#102's N2),
//! and the engine's flows must be the forest's on it. The network below is written from v0's
//! rules by hand, sharing no code with the engine's builder. Rules v0 and v0-fast both.

use std::collections::BTreeMap;

use proptest::prelude::*;
use voidforge_core::forest::{self, Class, Converter, Draw, Extractor, Network};
use voidforge_core::key::Key;
use voidforge_core::quantity::Quantity;
use voidforge_core::rules::Rules;
use voidforge_core::solver::{Flow, FlowLabel, planet_flows, planet_network};
use voidforge_core::state::{BuildingState, PlanetId, ShipBuildStatus, World};
use voidforge_testkit::{WorldBuilder, v0, v0_fast_rules, v0_rules};

const ORE: Key = v0::ORE;
const INGOTS: Key = v0::INGOT;

/// The planet as v0's network, by hand: Drills extract ore, Refineries turn 1 ore into k
/// ingots, and constructions and active builds at operational Shipyards draw ingots.
fn network(w: &World, p: PlanetId, rules: &Rules) -> Network<Key> {
    let planet = &w.planets[&p];
    let ore = planet.stocks[&ORE].value_at(w.time_ms).unwrap();
    let ingots = planet.stocks[&INGOTS].value_at(w.time_ms).unwrap();
    let mut n = Network {
        stocks: [
            (ORE, Class::of(ore, v0::ore_cap_g(rules))),
            (INGOTS, Class::of(ingots, v0::ingot_cap_g(rules))),
        ]
        .into(),
        extractors: vec![],
        converters: vec![],
        draws: vec![],
    };
    let mut yards = vec![];
    for id in &planet.buildings {
        let building = &w.buildings[id];
        match (&building.state, building.kind) {
            (BuildingState::Operational, v0::DRILL) => n.extractors.push(Extractor {
                id: id.0,
                resource: ORE,
                rated_g_per_h: v0::drill_output_g_per_h(rules),
            }),
            (BuildingState::Operational, v0::REFINERY) => n.converters.push(Converter {
                id: id.0,
                input: ORE,
                a: 1,
                output: INGOTS,
                b: v0::ingots_per_ore(rules),
                rated_intake_g_per_h: v0::refinery_intake_g_per_h(rules),
            }),
            (BuildingState::Operational, v0::SHIPYARD) => yards.push(*id),
            (BuildingState::Operational, other) => panic!("not a v0 building: {other:?}"),
            (state @ BuildingState::UnderConstruction { .. }, _) => n.draws.push(Draw {
                id: id.0,
                resource: INGOTS,
                rated_g_per_h: v0::construction(state).unwrap().rated_g_per_h,
            }),
            (BuildingState::Demolishing { .. }, _) => {}
        }
    }
    for s in w.ship_builds.values() {
        if s.status == ShipBuildStatus::Active && yards.contains(&s.shipyard) {
            n.draws.push(Draw {
                id: s.id.0,
                resource: INGOTS,
                rated_g_per_h: v0::delivery(&s.parts).rated_g_per_h,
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
        b.building(p, v0::DRILL, BuildingState::Operational);
    }
    for _ in 0..m.refineries {
        b.building(p, v0::REFINERY, BuildingState::Operational);
    }
    let yards: Vec<_> = (0..m.yards)
        .map(|_| b.building(p, v0::SHIPYARD, BuildingState::Operational))
        .collect();
    let kinds = [v0::DRILL, v0::REFINERY, v0::SHIPYARD];
    for &k in &m.constructions {
        b.construction(p, kinds[usize::from(k)], 0);
    }
    for _ in 0..m.demolitions {
        b.demolition(p, v0::DRILL);
    }
    if !yards.is_empty() {
        for (i, &(active, colony)) in m.builds.iter().enumerate() {
            let kind = if colony {
                v0::COLONY_SHIP
            } else {
                v0::CARGO_VESSEL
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
    let (ore_cap, ingot_cap) = (planet.caps[&ORE], planet.caps[&INGOTS]);
    b.stocks(
        p,
        Quantity::new(level(ore_cap, m.ore), 0, 0),
        Quantity::new(level(ingot_cap, m.ingots), 0, 0),
    );
    (b.build(), p, rules)
}

/// A flow as v0 labels it: halted at zero, throttled below its rated rate, otherwise running.
fn expect(rate_g_per_h: i64, rated_g_per_h: i64) -> Flow {
    let label = if rate_g_per_h <= 0 {
        FlowLabel::Halted
    } else if rate_g_per_h < rated_g_per_h {
        FlowLabel::Throttled
    } else {
        FlowLabel::Running
    };
    Flow {
        rate_g_per_h,
        rated_g_per_h,
        label,
    }
}

/// The engine's network is v0's, and its flows are the forest's on it.
fn agrees(m: &Mix) -> Result<(), TestCaseError> {
    let (w, p, rules) = world(m);
    let n = network(&w, p, &rules);
    prop_assert_eq!(
        &planet_network(&w, p, &rules).unwrap(),
        &n,
        "the engine's network"
    );
    let engine = planet_flows(&w, p, &rules).unwrap();
    let f = forest::solve(&n).unwrap();
    prop_assert_eq!(&engine.stocks, &f.stocks, "stocks");
    // On v0 a build's rate divides by ingots per ore (D-025), so nothing is ever discarded.
    prop_assert_eq!((f.stocks[&ORE].discard, f.stocks[&INGOTS].discard), (0, 0));
    // Every building's and build's flow, by hand from v0's rules and the forest's rates: its
    // rate, its rated rate and its label. The entries are exactly these (QA on #102): no
    // demolition, no Shipyard without its row, nothing else.
    let mut want_buildings = BTreeMap::new();
    let mut want_builds = BTreeMap::new();
    let planet = &w.planets[&p];
    for id in &planet.buildings {
        let b = &w.buildings[id];
        let flow = match (&b.state, b.kind) {
            (BuildingState::Operational, v0::DRILL) => Some(expect(
                f.extractors[&id.0],
                v0::drill_output_g_per_h(&rules),
            )),
            (BuildingState::Operational, v0::REFINERY) => Some(expect(
                f.converters[&id.0].intake,
                v0::refinery_intake_g_per_h(&rules),
            )),
            (BuildingState::Operational, v0::SHIPYARD) => {
                // The yard: its active builds' deliveries and rated rates, summed.
                let active: Vec<_> = w
                    .ship_builds
                    .values()
                    .filter(|s| s.shipyard == *id && s.status == ShipBuildStatus::Active)
                    .collect();
                for s in &active {
                    let rated = v0::delivery(&s.parts).rated_g_per_h;
                    want_builds.insert(s.id, expect(f.draws[&(s.id.0, INGOTS)], rated));
                }
                Some(expect(
                    active.iter().map(|s| f.draws[&(s.id.0, INGOTS)]).sum(),
                    active
                        .iter()
                        .map(|s| v0::delivery(&s.parts).rated_g_per_h)
                        .sum(),
                ))
            }
            (state @ BuildingState::UnderConstruction { .. }, _) => Some(expect(
                f.draws[&(id.0, INGOTS)],
                v0::construction(state).unwrap().rated_g_per_h,
            )),
            (BuildingState::Demolishing { .. }, _) => None,
            (BuildingState::Operational, other) => panic!("not a v0 building: {other:?}"),
        };
        if let Some(flow) = flow {
            want_buildings.insert(*id, flow);
        }
    }
    prop_assert_eq!(&engine.buildings, &want_buildings, "every building's flow");
    prop_assert_eq!(&engine.ship_builds, &want_builds, "every build's flow");
    for d in &n.draws {
        prop_assert_eq!(
            engine.deliveries[&(d.id, INGOTS)],
            f.draws[&(d.id, INGOTS)],
            "delivery {}",
            d.id
        );
    }
    // The planet's totals in v0's terms, through the engine's own network.
    let totals = v0::flows(&w, p, &rules).unwrap();
    let refineries = n.converters.len() as i64;
    prop_assert_eq!(
        totals.refinery_demand,
        refineries * v0::refinery_intake_g_per_h(&rules),
        "refinery demand"
    );
    prop_assert_eq!(
        totals.drill_output,
        n.extractors.len() as i64 * v0::drill_output_g_per_h(&rules),
        "drill output"
    );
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
    fn the_engine_builds_v0s_network_and_solves_it_by_the_forest(m in mix()) {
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
