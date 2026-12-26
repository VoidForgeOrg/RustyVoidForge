//! Even-split tests: the solver's pure arithmetic (Flows, "Even split"). The named solver
//! tests, on real Rules v0 worlds, are in testkit's `tests/solver.rs`.

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

use super::*;
use crate::quantity::Quantity;
use crate::rules::ids::*;
use crate::rules::test_rules;
use crate::state::{
    Building, BuildingState, Delivery, Planet, Player, PlayerId, Position, ShipBuild, World,
};

const T: i64 = 1_000_000; // grams per ton

#[test]
fn even_split_equal_demands_get_equal_shares() {
    // The game design's example: 10 t/h shared by two Refineries wanting 8 t/h gives 5 t/h each.
    assert_eq!(
        even_split(10 * T, &[(4, 8 * T), (5, 8 * T)]),
        [5 * T, 5 * T]
    );
}

#[test]
fn even_split_a_small_demand_passes_the_rest_evenly_to_the_others() {
    // 12 among 2, 9 and 9: the first takes 2, the others split the remaining 10.
    assert_eq!(even_split(12, &[(1, 2), (2, 9), (3, 9)]), [2, 5, 5]);
    // A second round: 30 among 20, 4, 20 and 6 gives 4 and 6, then 10 each.
    assert_eq!(
        even_split(30, &[(7, 20), (3, 4), (9, 20), (5, 6)]),
        [10, 4, 10, 6]
    );
}

#[test]
fn even_split_leftover_grams_go_one_at_a_time_to_the_lowest_ids() {
    // 11 among three that each want more: 3 each, then 2 left over to IDs 2 and 5.
    assert_eq!(even_split(11, &[(9, 100), (2, 100), (5, 100)]), [3, 4, 4]);
    // Fewer grams than consumers: the lowest IDs get one each.
    assert_eq!(even_split(2, &[(9, 100), (2, 100), (5, 100)]), [0, 1, 1]);
}

#[test]
fn even_split_a_demand_equal_to_the_share_is_met_and_the_rest_goes_on() {
    // 10 among 3, 5 and 5: the share is 3, which exactly meets the first; the other two split
    // the remaining 7 as 3 each, and the leftover gram goes to the lower ID.
    assert_eq!(even_split(10, &[(1, 3), (2, 5), (3, 5)]), [3, 4, 3]);
}

#[test]
fn even_split_one_consumer_takes_up_to_its_demand() {
    assert_eq!(even_split(7, &[(3, 10)]), [7]);
    assert_eq!(even_split(70, &[(3, 10)]), [10]);
}

#[test]
fn even_split_supply_beyond_demand_meets_every_demand() {
    assert_eq!(even_split(100, &[(1, 3), (2, 0), (3, 40)]), [3, 0, 40]);
}

#[test]
fn even_split_of_nothing_gives_nothing() {
    assert_eq!(even_split(0, &[(1, 3), (2, 5)]), [0, 0]);
    assert_eq!(even_split(5, &[]), Vec::<i64>::new());
}

fn config() -> Config {
    Config {
        cases: 512,
        rng_seed: RngSeed::Fixed(0x0f10_5e7e_0000_0001),
        failure_persistence: None,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Max-min fairness, checked against its definition rather than the algorithm: nobody gets
    /// more than they want; the supply is used up unless every demand is met; and while anyone
    /// is short, nobody else has more than one gram per hour over them, that extra gram going
    /// only to a lower ID.
    #[test]
    fn even_split_is_max_min_fair(
        supply in 0i64..1_000,
        demands in prop::collection::vec((0u64..50, 0i64..200), 0..8),
    ) {
        let mut seen = BTreeSet::new();
        let demands: Vec<(u64, i64)> = demands.into_iter().filter(|d| seen.insert(d.0)).collect();
        let given = even_split(supply, &demands);
        let total: i64 = given.iter().sum();
        let wanted: i64 = demands.iter().map(|d| d.1).sum();
        prop_assert_eq!(total, supply.min(wanted));
        for (g, d) in given.iter().zip(&demands) {
            prop_assert!(*g >= 0 && *g <= d.1);
        }
        for (i, (gi, di)) in given.iter().zip(&demands).enumerate() {
            if *gi < di.1 {
                for (j, (gj, dj)) in given.iter().zip(&demands).enumerate() {
                    if i != j {
                        prop_assert!(*gj <= gi + 1, "{:?} -> {:?}", demands, given);
                        if *gj == gi + 1 {
                            prop_assert!(dj.0 < di.0, "the extra gram goes to the lower ID: {:?} -> {:?}", demands, given);
                        }
                    }
                }
            }
        }
    }
}

// --- The loop guard (Next event; D-026) ---

/// A homeworld with a Shipyard (2), an active build already at its cost (3) and a waiting build
/// already at its cost too (4): completing 3 starts 4, which is due at once, so step 2 needs two
/// rounds. No command makes such a state; it is built to reach the guard.
fn two_round_world() -> (World, PlanetId) {
    let alice = PlayerId(7);
    let p = PlanetId(1);
    let mut w = World::new(0, 0, 0);
    w.players.insert(
        alice,
        Player {
            id: alice,
            homeworld: p,
        },
    );
    w.planets.insert(
        p,
        Planet {
            id: p,
            position: Position { x: 0, y: 0, z: 0 },
            owner: Some(alice),
            slots: 8,
            caps: BTreeMap::from([(ORE, 10_000 * T), (INGOT, 5_000 * T)]),
            stocks: BTreeMap::from([
                (ORE, Quantity::new(0, 0, 0)),
                (INGOT, Quantity::new(0, 0, 0)),
            ]),
            buildings: [BuildingId(2)].into(),
            roster: BTreeSet::new(),
            version: 0,
            next_event: None,
        },
    );
    w.buildings.insert(
        BuildingId(2),
        Building {
            id: BuildingId(2),
            planet: p,
            kind: SHIPYARD,
            state: BuildingState::Operational,
        },
    );
    for (id, status) in [(3, ShipBuildStatus::Active), (4, ShipBuildStatus::Waiting)] {
        w.ship_builds.insert(
            ShipBuildId(id),
            ShipBuild {
                id: ShipBuildId(id),
                shipyard: BuildingId(2),
                kind: CARGO_VESSEL,
                parts: Deliveries::from([(
                    INGOT,
                    Delivery {
                        delivered: Quantity::new(300 * T, 0, 0),
                        cost_g: 300 * T,
                        rated_g_per_h: 75 * T,
                    },
                )]),
                status,
            },
        );
    }
    w.next_id = 5;
    w.check_links().unwrap();
    (w, p)
}

#[test]
fn loop_guard_too_many_transition_rounds_stop_the_engine() {
    let rules = test_rules();
    let (mut w, p) = two_round_world();
    assert_eq!(
        w.settle_transitions(p, &rules, 1),
        Err(EngineError::TransitionLoop {
            planet: p,
            rounds: 2
        })
    );
    // At the bound itself, two rounds are allowed.
    let (mut w, p) = two_round_world();
    let events = w.settle_transitions(p, &rules, 2).unwrap();
    assert_eq!(events.len(), 2);
}

#[test]
fn loop_guard_the_production_bound_is_buildings_plus_builds() {
    let (w, p) = two_round_world();
    assert_eq!(w.transition_bound(p), 1 + 2);
    // So the two-round state solves in production.
    let (mut w, p) = two_round_world();
    assert_eq!(w.solve_planet(p, &test_rules()).unwrap().len(), 2);
}

#[test]
fn loop_guard_a_next_event_not_strictly_after_now_stops_the_engine() {
    assert_eq!(
        after_now(Some(10), 10),
        Err(EngineError::NotAfterNow { at_ms: 10, now: 10 })
    );
    assert_eq!(
        after_now(Some(9), 10),
        Err(EngineError::NotAfterNow { at_ms: 9, now: 10 })
    );
    assert_eq!(after_now(Some(11), 10), Ok(()));
    assert_eq!(after_now(None, 10), Ok(()));
}

/// RULING-11 (2): a planet solved more often at one instant than its own change and two per
/// fleet is a typed, loud error, never clamped. Outside an advance solves are not counted.
#[test]
fn loop_guard_same_instant_resolves_past_the_cap_stop_the_engine() {
    let (mut w, p) = two_round_world();
    // Commands' solves, outside an advance, are one per command and never counted.
    for _ in 0..5 {
        w.count_solve(p).unwrap();
    }
    // Inside an advance with no fleets the cap is 1.
    w.set_advancing(true);
    w.reset_solves();
    w.begin_instant();
    w.count_solve(p).unwrap();
    assert_eq!(
        w.count_solve(p),
        Err(EngineError::ResolveLoop {
            planet: p,
            at_ms: 0,
            solves: 2,
            limit: 1,
        })
    );
    // A new instant counts afresh.
    w.time_ms = 1;
    w.count_solve(p).unwrap();
    w.set_advancing(false);
}

/// QA on #102: two extractors on one resource, of different kinds and rates. Below the cap
/// both run at their rated rates and production is the sum. At a full stock the extractors
/// together make exactly what is drawn (the least sufficient input), so the stock stays at its
/// cap, and the cut is the forest's: max-min fair, ties to the lower id.
#[test]
fn two_extractors_on_one_resource() {
    const DEEP_DRILL: crate::state::BuildingKind =
        crate::state::BuildingKind(Key::from_static("deep_drill"));
    let mut rules = test_rules();
    let mut deep = rules.buildings[&DRILL].clone();
    deep.role = Role::Extractor {
        resource: ORE,
        rate_g_per_h: 4 * T,
    };
    rules.buildings.insert(DEEP_DRILL, deep);
    rules.validate().unwrap();
    let (mut w, p) = two_round_world();
    w.ship_builds.clear();
    w.buildings.clear();
    let planet = w.planets.get_mut(&p).unwrap();
    planet.buildings = [BuildingId(2), BuildingId(3), BuildingId(4)].into();
    for (id, kind) in [(2, DRILL), (3, DEEP_DRILL), (4, REFINERY)] {
        w.buildings.insert(
            BuildingId(id),
            Building {
                id: BuildingId(id),
                planet: p,
                kind,
                state: BuildingState::Operational,
            },
        );
    }
    let at = |w: &World, id: u64| w_flow(w, p, &rules, id);
    // Below the cap: 10 + 4 t/h extracted, 8 t/h refined.
    let f = planet_flows(&w, p, &rules).unwrap();
    assert_eq!(f.stocks[&ORE].production, 14 * T);
    assert_eq!(f.net(ORE), 6 * T);
    assert_eq!(at(&w, 2), (10 * T, FlowLabel::Running));
    assert_eq!(at(&w, 3), (4 * T, FlowLabel::Running));
    // Full: exactly the Refinery's 8 t/h, cut 4 and 4 (the deep drill's rated 4 t/h is its fair
    // share, so the drill makes the rest).
    let cap = w.planets[&p].caps[&ORE];
    w.planets
        .get_mut(&p)
        .unwrap()
        .stocks
        .insert(ORE, Quantity::new(cap, 0, 0));
    let f = planet_flows(&w, p, &rules).unwrap();
    assert_eq!(f.stocks[&ORE].production, 8 * T);
    assert_eq!(f.net(ORE), 0);
    assert_eq!(at(&w, 2), (4 * T, FlowLabel::Throttled));
    assert_eq!(at(&w, 3), (4 * T, FlowLabel::Running));
    assert_eq!(at(&w, 4), (8 * T, FlowLabel::Running));
}

fn w_flow(w: &World, p: PlanetId, rules: &Rules, id: u64) -> (i64, FlowLabel) {
    let f = planet_flows(w, p, rules).unwrap().buildings[&BuildingId(id)];
    (f.rate_g_per_h, f.label)
}

// --- Real world advances over catalog shapes (PROPOSAL §2.7's PR 2 acceptance, RULING-5) ---

/// The production steps, counting each planet step's instant and checking conservation at every
/// solve: production = discard + outflow + net, with a discard only at a full stock.
struct Counted<'a> {
    inner: Solver<'a>,
    steps: Vec<i64>,
}

impl Counted<'_> {
    fn check(world: &World, planet: PlanetId, rules: &Rules) {
        let f = planet_flows(world, planet, rules).unwrap();
        for (r, s) in &f.stocks {
            assert_eq!(
                s.production,
                s.discard + s.outflow + s.net,
                "{r} at {} ms: {s:?}",
                world.time_ms
            );
            let p = &world.planets[&planet];
            let full = p.stocks[r].value_at(world.time_ms).unwrap() == p.caps[r];
            assert!(s.discard >= 0 && (s.discard == 0 || full), "{r}: {s:?}");
        }
    }
}

impl Steps for Counted<'_> {
    type Event = DomainEvent;
    fn planet_change(
        &mut self,
        world: &mut World,
        planet: PlanetId,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        self.steps.push(world.time_ms);
        let events = self.inner.planet_change(world, planet)?;
        Self::check(world, planet, self.inner.rules);
        Ok(events)
    }
    fn fleet_arrival(
        &mut self,
        w: &mut World,
        f: FleetId,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        self.inner.fleet_arrival(w, f)
    }
    fn fleet_return(&mut self, w: &mut World, f: FleetId) -> Result<Vec<DomainEvent>, EngineError> {
        self.inner.fleet_return(w, f)
    }
}

const H: i64 = crate::quantity::MS_PER_HOUR;

fn key(s: &'static str) -> Key {
    Key::from_static(s)
}

/// Rules with these resources (cap each), converters and extractors, plus a shipyard and one
/// hull costing `hull_cost` of one resource at `hull_rate` g/h.
fn shaped_rules(
    caps: &[(&'static str, i64)],
    roles: &[(&'static str, Role)],
    hull: (&'static str, i64, i64),
) -> Rules {
    let mut rules = test_rules();
    let first = key(caps[0].0);
    rules.resources = caps
        .iter()
        .map(|&(r, cap)| {
            (
                key(r),
                crate::rules::ResourceSpec {
                    planet_cap_g: cap,
                    score: crate::rules::MassPoints {
                        points: 0,
                        per_g: 1,
                    },
                },
            )
        })
        .collect();
    let spec = |role| crate::rules::BuildingSpec {
        cost: crate::rules::Amounts::from([(first, 1)]),
        build_time_ms: H,
        demolition_time_ms: H,
        score: 0,
        role,
    };
    rules.buildings = roles
        .iter()
        .map(|(id, role)| (crate::state::BuildingKind(key(id)), spec(*role)))
        .collect();
    rules
        .buildings
        .insert(SHIPYARD, spec(Role::Shipyard { parallel_builds: 1 }));
    let (res, cost, rate) = hull;
    let mut ship = rules.ships[&CARGO_VESSEL].clone();
    ship.cost = crate::rules::Amounts::from([(key(res), cost)]);
    ship.build_time_ms = cost / rate * H;
    rules.ships = BTreeMap::from([(CARGO_VESSEL, ship)]);
    rules.homeworld.buildings = BTreeMap::new();
    rules.homeworld.stocks = crate::rules::Amounts::new();
    rules.validate().unwrap();
    rules
}

/// One owned planet with these stocks (at time 0), its buildings operational in the order
/// given (ids from 2), a shipyard after them and one active hull build at it. Solved at 0, as
/// a command would, so the advance starts from a scheduled planet.
fn shaped_world(
    rules: &Rules,
    stocks: &[(&'static str, i64)],
    kinds: &[&'static str],
) -> (World, PlanetId) {
    let (alice, p) = (PlayerId(7), PlanetId(1));
    let mut w = World::new(0, 0, 0);
    w.players.insert(
        alice,
        Player {
            id: alice,
            homeworld: p,
        },
    );
    let ids: Vec<u64> = (2..).take(kinds.len() + 1).collect();
    let yard = BuildingId(*ids.last().unwrap());
    w.planets.insert(
        p,
        Planet {
            id: p,
            position: Position { x: 0, y: 0, z: 0 },
            owner: Some(alice),
            slots: 8,
            caps: rules
                .resources
                .iter()
                .map(|(r, s)| (*r, s.planet_cap_g))
                .collect(),
            stocks: stocks
                .iter()
                .map(|&(r, g)| (key(r), Quantity::new(g, 0, 0)))
                .collect(),
            buildings: ids.iter().map(|&i| BuildingId(i)).collect(),
            roster: BTreeSet::new(),
            version: 0,
            next_event: None,
        },
    );
    for (&id, kind) in ids.iter().zip(
        kinds
            .iter()
            .map(|k| crate::state::BuildingKind(key(k)))
            .chain([SHIPYARD]),
    ) {
        w.buildings.insert(
            BuildingId(id),
            Building {
                id: BuildingId(id),
                planet: p,
                kind,
                state: BuildingState::Operational,
            },
        );
    }
    let hull = &rules.ships[&CARGO_VESSEL];
    let (res, &cost) = hull.cost.iter().next().unwrap();
    let build = ShipBuildId(yard.0 + 1);
    w.ship_builds.insert(
        build,
        ShipBuild {
            id: build,
            shipyard: yard,
            kind: CARGO_VESSEL,
            parts: Deliveries::from([(
                *res,
                Delivery {
                    delivered: Quantity::new(0, 0, 0),
                    cost_g: cost,
                    rated_g_per_h: crate::rules::build_rate_g_per_h(cost, hull.build_time_ms)
                        .unwrap(),
                },
            )]),
            status: ShipBuildStatus::Active,
        },
    );
    w.next_id = build.0 + 1;
    w.check_links().unwrap();
    w.check_against(rules).unwrap();
    w.solve_planet(p, rules).unwrap();
    (w, p)
}

fn advance(w: &mut World, t: i64, rules: &Rules) -> Vec<i64> {
    let mut steps = Counted {
        inner: Solver { rules },
        steps: Vec::new(),
    };
    w.advance_with(t, &mut steps).unwrap();
    steps.steps
}

fn stock(w: &World, p: PlanetId, r: &'static str) -> i64 {
    w.planets[&p].stocks[&key(r)].value_at(w.time_ms).unwrap()
}

fn intake(w: &World, p: PlanetId, rules: &Rules, id: u64) -> i64 {
    planet_flows(w, p, rules).unwrap().buildings[&BuildingId(id)].rate_g_per_h
}

/// PROPOSAL §2.4's case on a real advance: X extracted at 13 g/h; Y from X by A (`1 -> 1`) and
/// B (`2 -> 1`), both rated 10; Z from X by C (`1 -> 1`, rated 10); a build drawing 6 g/h of Y.
/// With X empty and Y full, Y's least sufficient claim is 8 and Z's 10, so X's 13 splits 7 and
/// 6: Y gets [4, 3], makes 5 and drains at 1 g/h, full or not (no bounce). Then, by hand: Z
/// fills at 10 h (its claim falls to 0, Y gets 13 as [7, 6] and rises at 4 g/h); Y refills at
/// 12.5 h (its claim is 8, as [4, 4]); X rises at 5 g/h and fills at 18.5 h, where the extractor
/// makes the 8 drawn. Exactly those three crossings are stepped, and nothing after.
#[test]
fn the_sections_2_4_case_on_a_real_advance() {
    let conv = |input, a, output, b| Role::Converter {
        input: key(input),
        a,
        output: key(output),
        b,
        intake_g_per_h: 10,
    };
    let rules = shaped_rules(
        &[("x", 30), ("y", 100), ("z", 60)],
        &[
            (
                "e",
                Role::Extractor {
                    resource: key("x"),
                    rate_g_per_h: 13,
                },
            ),
            ("a", conv("x", 1, "y", 1)),
            ("b", conv("x", 2, "y", 1)),
            ("c", conv("x", 1, "z", 1)),
        ],
        ("y", 6_000, 6),
    );
    let (mut w, p) = shaped_world(
        &rules,
        &[("x", 0), ("y", 100), ("z", 0)],
        &["e", "a", "b", "c"],
    );
    let (e, a, b, c) = (2, 3, 4, 5);
    let at = |w: &World| {
        let f = planet_flows(w, p, &rules).unwrap();
        (
            [
                intake(w, p, &rules, a),
                intake(w, p, &rules, b),
                intake(w, p, &rules, c),
            ],
            [f.net(key("x")), f.net(key("y")), f.net(key("z"))],
        )
    };
    assert_eq!(at(&w), ([4, 3, 6], [0, -1, 6]));
    // Just below full, the same split: leaving the bound changes nothing.
    assert_eq!(advance(&mut w, H, &rules), Vec::<i64>::new());
    assert_eq!(stock(&w, p, "y"), 99);
    assert_eq!(at(&w), ([4, 3, 6], [0, -1, 6]));
    let steps = advance(&mut w, 100 * H, &rules);
    assert_eq!(
        steps,
        [10 * H, 25 * H / 2, 37 * H / 2],
        "the crossings stepped"
    );
    assert_eq!(
        [stock(&w, p, "x"), stock(&w, p, "y"), stock(&w, p, "z")],
        [30, 100, 60]
    );
    assert_eq!(at(&w), ([4, 4, 0], [0, 0, 0]));
    let f = planet_flows(&w, p, &rules).unwrap();
    assert_eq!(
        f.buildings[&BuildingId(e)].rate_g_per_h,
        8,
        "the extractor makes what is drawn"
    );
    assert_eq!(f.stocks[&key("y")].discard, 0);
    // The build was delivered its 6 g/h throughout.
    let build = &w.ship_builds[&ShipBuildId(7)];
    assert_eq!(
        build.parts[&key("y")]
            .delivered
            .value_at(w.time_ms)
            .unwrap(),
        600
    );
}

/// R2's `3 X -> 2 Y` world: X extracted at 2 g/h, one converter rated 3, Y at 50 g drawn by a
/// 2 g/h build (ids: extractor 2, converter 3, shipyard 4, build 5).
fn three_two() -> (Rules, World, PlanetId) {
    let rules = shaped_rules(
        &[("x", 1_000), ("y", 1_000)],
        &[
            (
                "e",
                Role::Extractor {
                    resource: key("x"),
                    rate_g_per_h: 2,
                },
            ),
            (
                "k",
                Role::Converter {
                    input: key("x"),
                    a: 3,
                    output: key("y"),
                    b: 2,
                    intake_g_per_h: 3,
                },
            ),
        ],
        ("y", 20_000, 2),
    );
    let (w, p) = shaped_world(&rules, &[("x", 0), ("y", 50)], &["e", "k"]);
    (rules, w, p)
}

/// R2's `3 X -> 2 Y` on a real advance: X extracted at 2 g/h feeds one converter rated 3, so it
/// makes ⌊2 · 2 ÷ 3⌋ = 1 g/h of Y (the partial batch's loss: 2 g of X for 1 g of Y). A build
/// drawing 2 g/h drains Y at 1 g/h: it reads empty just past 49 h, the one crossing stepped, and
/// the build then gets the 1 g/h made. X stays empty throughout.
#[test]
fn three_x_to_two_y_on_a_real_advance() {
    // 2 g/h for 49 h + 1 ms (98 g, and 2 g·ms/h over), then 1 g/h for the 11 h less 1 ms left:
    // 109 g. The balance: Y's 50 g and the 60 g made, less the < 1 g the empty snap dropped.
    const DELIVERED_AT_60_H: i64 = 109;
    let (rules, mut w, p) = three_two();
    let f = planet_flows(&w, p, &rules).unwrap();
    assert_eq!(intake(&w, p, &rules, 3), 2);
    assert_eq!(
        (
            f.stocks[&key("y")].production,
            f.net(key("y")),
            f.net(key("x"))
        ),
        (1, -1, 0)
    );
    let steps = advance(&mut w, 60 * H, &rules);
    // Y reads 0 at the first millisecond its floored value does (D-018): 49 h + 1 ms, with
    // 0.9999997 g left, which the snap to the bound drops, as before the catalog.
    assert_eq!(steps, [49 * H + 1], "the one crossing stepped");
    assert_eq!((stock(&w, p, "x"), stock(&w, p, "y")), (0, 0));
    let build = &w.ship_builds[&ShipBuildId(5)];
    assert_eq!(
        build.parts[&key("y")]
            .delivered
            .value_at(w.time_ms)
            .unwrap(),
        DELIVERED_AT_60_H,
        "2 g/h while Y lasts, then the 1 g/h made"
    );
    let f = planet_flows(&w, p, &rules).unwrap();
    assert_eq!(f.ship_builds[&ShipBuildId(5)].label, FlowLabel::Throttled);
}

/// RULING-11 (2) through the real event loop: a step that re-solves its planet past the cap
/// stops the advance with `ResolveLoop`, naming the planet, the instant and the limit; the
/// World is poisoned, so the next advance is refused and the host must recover it (the host
/// logs this error's text, numbers only, and stops: D-086). The production steps never do this;
/// a bug that did would surface here, never clamped.
#[test]
fn a_re_solve_past_the_cap_poisons_the_advance() {
    struct ReSolves<'a>(Solver<'a>);
    impl Steps for ReSolves<'_> {
        type Event = DomainEvent;
        fn planet_change(
            &mut self,
            w: &mut World,
            p: PlanetId,
        ) -> Result<Vec<DomainEvent>, EngineError> {
            let mut events = w.solve_planet(p, self.0.rules)?;
            events.extend(w.solve_planet(p, self.0.rules)?);
            Ok(events)
        }
        fn fleet_arrival(
            &mut self,
            w: &mut World,
            f: FleetId,
        ) -> Result<Vec<DomainEvent>, EngineError> {
            self.0.fleet_arrival(w, f)
        }
        fn fleet_return(
            &mut self,
            w: &mut World,
            f: FleetId,
        ) -> Result<Vec<DomainEvent>, EngineError> {
            self.0.fleet_return(w, f)
        }
    }
    let (rules, mut w, p) = three_two();
    let due = w.planets[&p]
        .next_event
        .expect("Y's empty crossing is scheduled")
        .at_ms;
    let e = w
        .advance_with(due, &mut ReSolves(Solver { rules: &rules }))
        .unwrap_err();
    assert_eq!(
        e,
        EngineError::ResolveLoop {
            planet: p,
            at_ms: due,
            solves: 2,
            limit: 1
        }
    );
    assert_eq!(
        e.to_string(),
        format!("planet 1: solved 2 times at {due} ms, past the same-instant limit of 1")
    );
    assert!(w.is_poisoned());
    assert_eq!(w.advance_to(due + 1, &rules), Err(EngineError::Poisoned));
}
