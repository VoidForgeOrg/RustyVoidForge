//! Rules file tests. Expected values are written in the game design's own units (tons, hours,
//! world units per hour) and converted here, so each assertion traces to a Rules v0 cell.

use voidforge_core::quantity::{MS_PER_HOUR, Quantity};
use voidforge_core::rules::{DISTANCE_UNITS_PER_WORLD_UNIT, GRAMS_PER_TON, Role, Rules};

use crate::v0::{Build as BuildCost, *};

use voidforge_core::rules::RulesError;

use super::legacy::{LegacyError as Error, parse};
use super::{catalog_from_files, engine_rules};

// The legacy single files, kept as fixtures: the new sets must equal them value for value, and
// the invalid-file tests below edit them to exercise `Rules::validate` (slice 72 PR 1, D-088).
const V0: &str = include_str!("../../../rules/v0.toml");
const V0_FAST: &str = include_str!("../../../rules/v0-fast.toml");

/// The files of `rules/v0/`.
pub(crate) const V0_SET: [(&str, &str); 4] = [
    (
        "buildings.toml",
        include_str!("../../../rules/v0/buildings.toml"),
    ),
    (
        "resources.toml",
        include_str!("../../../rules/v0/resources.toml"),
    ),
    ("rules.toml", include_str!("../../../rules/v0/rules.toml")),
    ("ships.toml", include_str!("../../../rules/v0/ships.toml")),
];

/// The files of `rules/main/`.
const MAIN_SET: [(&str, &str); 4] = [
    (
        "buildings.toml",
        include_str!("../../../rules/main/buildings.toml"),
    ),
    (
        "resources.toml",
        include_str!("../../../rules/main/resources.toml"),
    ),
    ("rules.toml", include_str!("../../../rules/main/rules.toml")),
    ("ships.toml", include_str!("../../../rules/main/ships.toml")),
];

/// The files of `rules/v0-fast/`.
const V0_FAST_SET: [(&str, &str); 1] = [(
    "rules.toml",
    include_str!("../../../rules/v0-fast/rules.toml"),
)];

/// The fast variant's factor: an hour of play takes a second.
const SPEEDUP: i64 = 3_600;

fn t(tons: i64) -> i64 {
    tons * GRAMS_PER_TON
}

fn h(hours: i64) -> i64 {
    hours * MS_PER_HOUR
}

fn per_h(tons_per_hour: i64) -> i64 {
    tons_per_hour * GRAMS_PER_TON
}

fn units(world_units: i64) -> i64 {
    world_units * DISTANCE_UNITS_PER_WORLD_UNIT
}

/// Rules v0, from the `rules/v0/` set.
fn v0() -> Rules {
    engine_rules(&catalog_from_files(&V0_SET, None).expect("rules/v0/ is valid"))
        .expect("rules/v0/ runs on today's engine")
}

/// Rules without their set's pin, to compare with the legacy parser's, which has none.
fn unpinned(rules: Rules) -> Rules {
    Rules {
        hash: [0; 32],
        ..rules
    }
}

/// Rules v0-fast, derived from `rules/v0/`.
fn v0_fast() -> Rules {
    engine_rules(&catalog_from_files(&V0_FAST_SET, Some(&V0_SET)).expect("rules/v0-fast/ is valid"))
        .expect("rules/v0-fast/ runs on today's engine")
}

#[test]
fn the_v0_set_equals_the_legacy_v0_file_value_for_value() {
    assert_eq!(unpinned(v0()), parse(V0).expect("rules/v0.toml is valid"));
}

#[test]
fn the_derived_v0_fast_set_equals_the_legacy_v0_fast_file_value_for_value() {
    assert_eq!(
        unpinned(v0_fast()),
        parse(V0_FAST).expect("rules/v0-fast.toml is valid")
    );
}

#[test]
/// `rules/main/` is Tom's working set (RULING-4 Q5): it must be valid and run, never equal to
/// v0, so adding content by docs/adding-content.md keeps `just test` green (R1-1 on #105). v0's
/// own identity is pinned on `rules/v0/`.
fn main_is_a_valid_set_that_runs() {
    let main =
        engine_rules(&catalog_from_files(&MAIN_SET, None).expect("rules/main/ is valid")).unwrap();
    assert_eq!(main.name, "main");
}

#[test]
fn v0_matches_the_game_design_tables() {
    let r = v0();
    assert_eq!((r.version, r.name.as_str()), (0, "v0"));

    // Planet values.
    assert_eq!(r.slots, 8);
    assert_eq!(ore_cap_g(&r), t(10_000));
    assert_eq!(ingot_cap_g(&r), t(5_000));

    // Starting conditions and Rules v0: 1 Drill, 1 Refinery, 2,000 t ore, 1,500 t ingots.
    assert_eq!((home_count(&r, DRILL), home_count(&r, REFINERY)), (1, 1));
    assert_eq!(home_ore_g(&r), t(2_000));
    assert_eq!(home_ingots_g(&r), t(1_500));

    // Buildings: cost, build time, demolition time, output.
    assert_eq!(
        building_build(&r, DRILL),
        BuildCost {
            cost_g: t(150),
            build_time_ms: h(3)
        }
    );
    assert_eq!(building(&r, DRILL).demolition_time_ms, h(1));
    assert_eq!(drill_output_g_per_h(&r), per_h(10));
    assert_eq!(
        building_build(&r, REFINERY),
        BuildCost {
            cost_g: t(250),
            build_time_ms: h(4)
        }
    );
    assert_eq!(building(&r, REFINERY).demolition_time_ms, h(1));
    assert_eq!(refinery_intake_g_per_h(&r), per_h(8));
    assert_eq!(refinery_output_g_per_h(&r), per_h(16));
    assert_eq!(ingots_per_ore(&r), 2);
    assert_eq!(
        building_build(&r, SHIPYARD),
        BuildCost {
            cost_g: t(1_200),
            build_time_ms: h(12)
        }
    );
    assert_eq!(building(&r, SHIPYARD).demolition_time_ms, h(2));
    assert_eq!(parallel_builds(&r), 3);

    // Ships: cost, build time, speed, cargo capacity.
    assert_eq!(
        ship_build(&r, COLONY_SHIP),
        BuildCost {
            cost_g: t(800),
            build_time_ms: h(10)
        }
    );
    assert_eq!(ship(&r, COLONY_SHIP).speed_du_per_h, units(10));
    assert_eq!(ship(&r, COLONY_SHIP).cargo_capacity_g, 0);
    assert_eq!(
        ship_build(&r, CARGO_VESSEL),
        BuildCost {
            cost_g: t(300),
            build_time_ms: h(4)
        }
    );
    assert_eq!(ship(&r, CARGO_VESSEL).speed_du_per_h, units(15));
    assert_eq!(ship(&r, CARGO_VESSEL).cargo_capacity_g, t(500));

    // Score items.
    assert_eq!(
        (
            r.planet_score,
            building(&r, DRILL).score,
            building(&r, REFINERY).score,
            building(&r, SHIPYARD).score,
            ship(&r, COLONY_SHIP).score,
            ship(&r, CARGO_VESSEL).score
        ),
        (1_000, 100, 150, 500, 400, 150)
    );
    let (ore, ingots) = (r.resources[&ORE].score, r.resources[&INGOT].score);
    assert_eq!((ore.points, ore.per_g), (1, t(10)));
    assert_eq!((ingots.points, ingots.per_g), (2, t(10)));

    // Technical Plan, P1.12 world generation defaults.
    let w = r.worldgen;
    assert_eq!(w.planets_per_expected_player, 20);
    assert_eq!(w.cube_size_du, units(1_000));
    assert_eq!(w.min_planet_spacing_du, units(10));
    assert_eq!(w.homeworld_min_spacing_du, units(150));
    assert_eq!(w.homeworld_neighbor_radius_du, units(100));
    assert_eq!(w.homeworld_min_neighbors, 5);
}

#[test]
fn v0_matches_the_game_designs_worked_examples() {
    let r = v0();
    // "A Drill takes 50 t of ingots per hour for 3 hours."
    assert_eq!(building_build(&r, DRILL).rate_g_per_h(), Some(per_h(50)));
    // "...while its Drill and Refinery bring in 16 t of ingots per hour."
    assert_eq!(refinery_output_g_per_h(&r), per_h(16));
    // "Refined into Iron Ingots at 1 t of ore to 2 t of ingots."
    assert_eq!(refinery_output_g_per_h(&r), 2 * refinery_intake_g_per_h(&r));
    // "...enough to start a Shipyard on day one": 1,500 t of ingots covers its 1,200 t.
    assert!(home_ingots_g(&r) >= building_build(&r, SHIPYARD).cost_g);
}

/// Rules v0 as the fast variant should be: rates and speeds x3,600, durations /3,600 (which
/// must divide exactly), everything else unchanged.
fn accelerated(base: &Rules) -> Rules {
    let rate = |g_per_h: i64| g_per_h.checked_mul(SPEEDUP).expect("fast rate fits in i64");
    let time = |ms: i64| {
        assert_eq!(ms % SPEEDUP, 0, "{ms} ms does not divide by {SPEEDUP}");
        ms / SPEEDUP
    };
    let mut fast = base.clone();
    fast.version = 1;
    fast.name = "v0-fast".to_owned();
    for b in fast.buildings.values_mut() {
        b.build_time_ms = time(b.build_time_ms);
        b.demolition_time_ms = time(b.demolition_time_ms);
        match &mut b.role {
            Role::Extractor { rate_g_per_h, .. } => *rate_g_per_h = rate(*rate_g_per_h),
            Role::Converter { intake_g_per_h, .. } => *intake_g_per_h = rate(*intake_g_per_h),
            Role::Shipyard { .. } => {}
        }
    }
    for ship in fast.ships.values_mut() {
        ship.build_time_ms = time(ship.build_time_ms);
        ship.speed_du_per_h = rate(ship.speed_du_per_h);
    }
    fast
}

#[test]
fn v0_fast_is_exactly_v0_with_an_hour_per_second() {
    assert_eq!(unpinned(v0_fast()), unpinned(accelerated(&v0())));
    // Two sets, two pins.
    assert_ne!(v0_fast().hash, v0().hash);
}

#[test]
fn v0_fast_reads_like_v0_on_the_unchanged_clock() {
    let (slow, fast) = (v0(), v0_fast());
    // A Drill's output: one fast second equals one v0 hour, read through P1.1 quantities.
    let slow_ore = Quantity::new(0, drill_output_g_per_h(&slow), 0);
    let fast_ore = Quantity::new(0, drill_output_g_per_h(&fast), 0);
    assert_eq!(
        fast_ore.value_at(1_000).unwrap(),
        slow_ore.value_at(MS_PER_HOUR).unwrap()
    );
    assert_eq!(fast_ore.value_at(1_000).unwrap(), t(10));
    // Each build, fed at its even rate, completes exactly at its build time in both variants.
    for rules in [&slow, &fast] {
        for build in [
            building_build(rules, DRILL),
            building_build(rules, REFINERY),
            building_build(rules, SHIPYARD),
            ship_build(rules, COLONY_SHIP),
            ship_build(rules, CARGO_VESSEL),
        ] {
            let delivered = Quantity::new(
                0,
                build
                    .rate_g_per_h()
                    .expect("validated rules have exact rates"),
                0,
            );
            assert_eq!(
                delivered.rising_crossing(build.cost_g).unwrap(),
                Some(build.build_time_ms)
            );
        }
    }
    // Fast builds take a 3,600th of the time; the clock itself is not scaled.
    assert_eq!(
        building_build(&fast, SHIPYARD).build_time_ms * SPEEDUP,
        building_build(&slow, SHIPYARD).build_time_ms
    );
    assert_eq!(MS_PER_HOUR, 3_600_000);
}

// Invalid files: each is the legacy v0 file with one edit, so a failure can only come from it.
// They exercise `Rules::validate`, which every loaded set also passes through `engine_rules`.

fn edited(old: &str, new: &str) -> String {
    assert_eq!(
        V0.matches(old).count(),
        1,
        "the edit anchor must occur once: {old}"
    );
    V0.replacen(old, new, 1)
}

fn schema_error(text: &str) -> String {
    match parse(text) {
        Err(Error::Schema(message)) => message,
        other => panic!("expected a schema error, got {other:?}"),
    }
}

fn invalid(text: &str) -> RulesError {
    match parse(text) {
        Err(Error::Invalid(error)) => error,
        other => panic!("expected an invalid-rules error, got {other:?}"),
    }
}

#[test]
fn malformed_toml_is_rejected_with_its_line() {
    let message = schema_error(&edited("slots = 8 ", "slots = = 8 "));
    assert!(message.contains("line 12"), "{message}");
}

#[test]
fn a_missing_field_is_named() {
    let message = schema_error(&edited(
        "parallel_builds = 3                   # up to 3 ships at once\n",
        "",
    ));
    assert!(
        message.contains("missing field `parallel_builds`"),
        "{message}"
    );
}

#[test]
fn an_unknown_field_is_named() {
    let message = schema_error(&edited("slots = 8 ", "sluts = 8 "));
    assert!(message.contains("unknown field `sluts`"), "{message}");
}

#[test]
fn floats_are_rejected_not_rounded() {
    let message = schema_error(&edited("cost_g = 150_000_000 ", "cost_g = 150000000.0 "));
    assert!(
        message.contains("invalid type: floating point"),
        "{message}"
    );
}

#[test]
fn strings_negative_and_out_of_range_integers_are_rejected() {
    let message = schema_error(&edited("slots = 8 ", "slots = \"8\" "));
    assert!(message.contains("invalid type: string"), "{message}");
    let message = schema_error(&edited("slots = 8 ", "slots = -1 "));
    assert!(message.contains("invalid value: integer `-1`"), "{message}");
    let message = schema_error(&edited(
        "cost_g = 150_000_000 ",
        "cost_g = 9_223_372_036_854_775_808 ",
    ));
    assert!(message.contains("line 23"), "{message}");
}

#[test]
fn a_missing_version_is_rejected() {
    let message = schema_error(&edited("version = 0\n", ""));
    assert!(message.contains("missing field `version`"), "{message}");
}

#[test]
fn invariant_violations_name_the_field() {
    let cases: &[(&str, &str, &str, &str)] = &[
        ("name = \"v0\"", "name = \" \"", "name", "must not be empty"),
        (
            "slots = 8 ",
            "slots = 0 ",
            "planet.slots",
            "must be positive, got 0",
        ),
        (
            "drills = 1 ",
            "drills = 9 ",
            "homeworld",
            "10 starting buildings do not fit in 8 slots",
        ),
        (
            "ore_g = 2_000_000_000 ",
            "ore_g = 10_000_000_001 ",
            "homeworld.stocks.iron_ore",
            "exceeds resources.iron_ore.planet_cap",
        ),
        (
            "ingots_g = 1_500_000_000 ",
            "ingots_g = -1 ",
            "homeworld.stocks.iron_ingot",
            "must not be negative",
        ),
        (
            "build_time_ms = 10_800_000 ",
            "build_time_ms = 7 ",
            "buildings.drill.cost.iron_ingot",
            "not an exact whole rate in g/h",
        ),
        (
            "build_time_ms = 43_200_000 ",
            "build_time_ms = 0 ",
            "buildings.shipyard.build_time",
            "must be positive",
        ),
        (
            "output_g_per_h = 16_000_000 ",
            "output_g_per_h = 15_000_000 ",
            "buildings.refinery.output_g_per_h",
            "8000000 x 2 = 16000000",
        ),
        // D-025's "a build rate must be a multiple of ingots_per_ore" is retired: on the forest
        // solver a full stock's claim is the least sufficient input, and its excess is
        // discarded, so the stock holds at its cap whatever the rate (D-090, D-091).
        (
            "parallel_builds = 3 ",
            "parallel_builds = 0 ",
            "buildings.shipyard.shipyard.parallel_builds",
            "must be positive",
        ),
        (
            "speed_du_per_h = 10_000 ",
            "speed_du_per_h = 0 ",
            "ships.colony_ship.speed",
            "must be positive",
        ),
        // A ship that doesn't colonize may carry nothing: Transport needs a ship that carries
        // cargo (D-091), so a Cargo Vessel of capacity 0 is valid and just never transports.
        (
            "cargo_capacity_g = 0 ",
            "cargo_capacity_g = -5 ",
            "ships.colony_ship.cargo_capacity",
            "must not be negative, got -5",
        ),
        (
            "cargo_capacity_g = 0 ",
            "cargo_capacity_g = 1 ",
            "ships.colony_ship.cargo_capacity",
            "a ship that colonizes must carry 0, got 1",
        ),
        (
            "drill = 100\n",
            "drill = -100\n",
            "buildings.drill.score",
            "must not be negative",
        ),
        (
            "ore = { points = 1, per_g = 10_000_000 }",
            "ore = { points = 1, per_g = 0 }",
            "resources.iron_ore.score.per",
            "must be positive",
        ),
        (
            "min_planet_spacing_du = 10_000 ",
            "min_planet_spacing_du = 1_000_000 ",
            "worldgen.min_planet_spacing_du",
            "must be less than cube_size_du",
        ),
        // Feasibility (P1.2 QA LOW carried to P1.12, D-031).
        // review-r2's M1: values whose feasibility products would overflow are out of range.
        (
            "cube_size_du = 1_000_000 ",
            "cube_size_du = 1_000_000_000_000_000_000 ",
            "worldgen.cube_size_du",
            "the supported range",
        ),
        (
            "homeworld_neighbor_radius_du = 100_000 ",
            "homeworld_neighbor_radius_du = 1_000_000_000_000_000 ",
            "worldgen.homeworld_neighbor_radius_du",
            "the supported range",
        ),
        (
            "cube_size_du = 1_000_000 ",
            "cube_size_du = 1_000_500 ",
            "worldgen.cube_size_du",
            "must be whole world units",
        ),
        (
            "homeworld_min_spacing_du = 150_000 ",
            "homeworld_min_spacing_du = 5_000 ",
            "worldgen.homeworld_min_spacing_du",
            "must be at least min_planet_spacing_du",
        ),
        (
            "homeworld_min_spacing_du = 150_000 ",
            "homeworld_min_spacing_du = 1_733_000 ",
            "worldgen.homeworld_min_spacing_du",
            "must not exceed the cube's diagonal",
        ),
        (
            "homeworld_neighbor_radius_du = 100_000 ",
            "homeworld_neighbor_radius_du = 5_000 ",
            "worldgen.homeworld_neighbor_radius_du",
            "must be at least min_planet_spacing_du (10000) when neighbors are required",
        ),
        (
            "homeworld_min_neighbors = 5",
            "homeworld_min_neighbors = 10000",
            "worldgen.homeworld_min_neighbors",
            "cannot keep min_planet_spacing_du",
        ),
        (
            "planets_per_expected_player = 20 ",
            "planets_per_expected_player = 5 ",
            "worldgen.planets_per_expected_player",
            "at least 1 + homeworld_min_neighbors (6)",
        ),
    ];
    for (old, new, field, problem) in cases {
        let error = invalid(&edited(old, new));
        assert_eq!(error.field, *field, "editing `{old}`");
        assert!(error.problem.contains(problem), "editing `{old}`: {error}");
    }
}

#[test]
fn a_build_rate_beyond_64_bits_is_rejected() {
    let text = edited(
        "cost_g = 150_000_000 ",
        "cost_g = 9_000_000_000_000_000_000 ",
    )
    .replacen("build_time_ms = 10_800_000 ", "build_time_ms = 1 ", 1);
    let error = invalid(&text);
    assert_eq!(error.field, "buildings.drill.cost.iron_ingot");
    assert!(error.problem.contains("not an exact whole rate"), "{error}");
}

#[test]
fn a_colony_ship_carries_nothing() {
    // The advisor's ruling (D-027): Colony Ship capacity is exactly 0, so fleet capacity is the
    // plain sum over ships; v0 and v0-fast comply, and any other value is rejected above.
    assert_eq!(ship(&v0(), COLONY_SHIP).cargo_capacity_g, 0);
}

/// review-r1's gate LOW (P1.2 QA): the slot-fit boundary. Starting buildings exactly filling the
/// slots fit; one more does not (kills a `> slots + 1` mutant).
#[test]
fn homeworld_buildings_fit_exactly_in_the_slots_and_not_one_more() {
    let exact = edited("drills = 1 ", "drills = 7 ");
    let rules = parse(&exact).expect("7 Drills and 1 Refinery fit in 8 slots");
    assert_eq!(
        home_count(&rules, DRILL) + home_count(&rules, REFINERY),
        rules.slots
    );
    let error = invalid(&edited("drills = 1 ", "drills = 8 "));
    assert_eq!(error.field, "homeworld");
    assert!(
        error
            .problem
            .contains("9 starting buildings do not fit in 8 slots"),
        "{error}"
    );
}
