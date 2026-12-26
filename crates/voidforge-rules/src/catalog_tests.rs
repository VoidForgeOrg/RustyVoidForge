//! Tests of the catalog format, its validation, the adapter, the hash and the loader (slice 72
//! PR 1, D-088). Each invalid set is the real `rules/v0/` set with one edit, so a failure can only
//! come from that edit.

use std::path::{Path, PathBuf};

use crate::dir::read_set_files;

use super::tests::V0_SET;
use super::*;
use voidforge_core::key::Key;
use voidforge_core::rules::Role as EngineRole;
use voidforge_core::state::{BuildingKind, ShipKind};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `rules/v0/` with one edit in one file.
fn edited(file: &str, old: &str, new: &str) -> Vec<(String, String)> {
    V0_SET
        .iter()
        .map(|(name, text)| {
            let text = if *name == file {
                assert_eq!(
                    text.matches(old).count(),
                    1,
                    "the anchor must occur once: {old}"
                );
                text.replacen(old, new, 1)
            } else {
                (*text).to_owned()
            };
            ((*name).to_owned(), text)
        })
        .collect()
}

/// `rules/v0/` plus one extra file.
fn with_file(file: &str, text: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = V0_SET
        .iter()
        .map(|(n, t)| ((*n).to_owned(), (*t).to_owned()))
        .collect();
    files.push((file.to_owned(), text.to_owned()));
    files
}

fn catalog(files: &[(String, String)]) -> Result<Catalog, Error> {
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    catalog_from_files(&borrowed, None)
}

fn refused(files: &[(String, String)]) -> String {
    match catalog(files) {
        Err(e @ Error::Catalog(_)) => e.to_string(),
        other => panic!("expected an invalid catalog, got {other:?}"),
    }
}

fn v0_catalog() -> Catalog {
    catalog_from_files(&V0_SET, None).unwrap()
}

// --- Unit strings ---

#[test]
fn unit_strings_convert_exactly() {
    assert_eq!(units::mass("150 t"), Ok(150_000_000));
    assert_eq!(units::mass("1.5 t"), Ok(1_500_000));
    assert_eq!(units::mass("250 kg"), Ok(250_000));
    assert_eq!(units::mass("1,200 t"), Ok(1_200_000_000));
    assert_eq!(units::mass("1_000_000 g"), Ok(1_000_000));
    assert_eq!(units::mass("1,200,000.5 t"), Ok(1_200_000_500_000));
    // A separator groups three digits, one kind per number: a decimal comma is refused, not read
    // as a larger number.
    for bad in [
        "2,5 t",
        "1,20,0 t",
        "12,00 t",
        "1234,567 t",
        "1,000_000 t",
        ",100 t",
        "100, t",
    ] {
        let message = units::mass(bad).unwrap_err();
        assert!(message.contains("is not a number"), "{bad}: {message}");
    }
    assert!(
        units::mass("2,5 t")
            .unwrap_err()
            .contains("write a fraction with a point, such as 2.5")
    );
    assert_eq!(units::mass("10_000 t"), Ok(10_000_000_000));
    assert_eq!(units::mass("0 t"), Ok(0));
    assert_eq!(units::duration("3 h"), Ok(10_800_000));
    assert_eq!(units::duration("90 min"), Ok(5_400_000));
    assert_eq!(units::duration("1.5 s"), Ok(1_500));
    assert_eq!(units::duration("1 d"), Ok(86_400_000));
    assert_eq!(units::mass_rate("10 t/h"), Ok(10_000_000));
    assert_eq!(units::mass_rate("500 kg/min"), Ok(30_000_000));
    assert_eq!(units::distance("150 u"), Ok(150_000));
    assert_eq!(units::speed("12.5 u/h"), Ok(12_500));
    assert_eq!(
        units::rate_of("8 t/h of iron_ore"),
        Ok((8_000_000, "iron_ore"))
    );
}

#[test]
fn inexact_wrong_kind_and_malformed_unit_strings_are_refused() {
    for (got, needle) in [
        (units::mass("1.0000005 t"), "not a whole number of grams"),
        (units::mass("3 h"), "not a mass"),
        (units::duration("3 t"), "not a duration"),
        (
            units::duration("0.5 ms"),
            "not a whole number of milliseconds",
        ),
        (units::mass("150"), "not a quantity"),
        (units::mass("150t"), "not a quantity"),
        (units::mass("-1 t"), "not a number"),
        (units::mass("1e3 t"), "not a number"),
        (units::mass("1,,000 t"), "not a number"),
        (units::mass(",100 t"), "not a number"),
        (units::mass("1. t"), "not a number"),
        (units::mass("99999999999999999999 t"), "too large"),
        (units::mass_rate("10 t"), "not a mass rate"),
        (
            units::mass_rate("1 g/d"),
            "not a whole number of grams per hour",
        ),
        (units::distance("10 km"), "not a distance"),
        (units::speed("10 u"), "not a speed"),
    ] {
        let message = got.expect_err(needle);
        assert!(
            message.contains(needle),
            "{message:?} should say {needle:?}"
        );
    }
}

#[test]
fn recipes_parse_in_lowest_terms_and_several_inputs_are_refused() {
    let r = units::recipe("6 scrap -> 4 iron_ingot").unwrap();
    assert_eq!((r.a, r.input, r.b, r.output), (3, "scrap", 2, "iron_ingot"));
    let r = units::recipe("1 iron_ore -> 2 iron_ingot").unwrap();
    assert_eq!((r.a, r.b), (1, 2));
    let multi = units::recipe("3 iron_ore + 1 coal -> 2 steel").unwrap_err();
    assert!(
        multi.contains("multi-input recipes are not supported"),
        "{multi}"
    );
    for bad in [
        "iron_ore -> iron_ingot",
        "0 a -> 1 b",
        "1 a => 1 b",
        "1.5 a -> 1 b",
    ] {
        assert!(units::recipe(bad).is_err(), "{bad} should be refused");
    }
}

#[test]
fn ids_have_one_form() {
    for good in [
        "drill",
        "iron_ore",
        "a",
        "x2_y",
        "abcdefghijklmnopqrstuvwxyz012345",
    ] {
        assert!(Id::new(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "Drill",
        "2x",
        "_a",
        "iron-ore",
        "iron ore",
        "abcdefghijklmnopqrstuvwxyz0123456",
    ] {
        assert!(Id::new(bad).is_err(), "{bad}");
    }
}

// --- The set: merging, strictness, validation ---

#[test]
fn file_order_and_file_split_do_not_matter() {
    let mut reversed: Vec<(&str, &str)> = V0_SET.to_vec();
    reversed.reverse();
    assert_eq!(catalog_from_files(&reversed, None).unwrap(), v0_catalog());
    // The cargo vessel moved into a file of its own is the same catalog.
    let ships = V0_SET.iter().find(|(n, _)| *n == "ships.toml").unwrap().1;
    let at = ships.find("[ships.cargo_vessel]").unwrap();
    let mut split: Vec<(String, String)> = V0_SET
        .iter()
        .filter(|(n, _)| *n != "ships.toml")
        .map(|(n, t)| ((*n).to_owned(), (*t).to_owned()))
        .collect();
    split.push(("ships.toml".to_owned(), ships[..at].to_owned()));
    split.push(("zz-cargo.toml".to_owned(), ships[at..].to_owned()));
    assert_eq!(catalog(&split).unwrap(), v0_catalog());
}

#[test]
fn a_duplicate_id_names_both_files() {
    let message = refused(&with_file(
        "more.toml",
        "[ships.cargo_vessel]\nname = \"X\"\ncost = { iron_ingot = \"1 t\" }\nbuild_time = \"1 h\"\nspeed = \"1 u/h\"\nscore = 1\n",
    ));
    assert!(
        message.contains("ships.cargo_vessel is also defined in"),
        "{message}"
    );
    assert!(
        message.contains("more.toml") && message.contains("ships.toml"),
        "{message}"
    );
}

#[test]
fn a_setting_given_twice_is_refused() {
    let message = refused(&with_file("more.toml", "[planet]\nslots = 9\n"));
    assert!(message.contains("`planet` is also set in"), "{message}");
}

#[test]
fn unknown_and_missing_fields_are_refused() {
    let message = refused(&edited(
        "ships.toml",
        "score = 150",
        "score = 150\nwarp = true",
    ));
    assert!(
        message.contains("ships.toml") && message.contains("warp"),
        "{message}"
    );
    let message = refused(&edited("buildings.toml", "score = 100\n", ""));
    assert!(
        message.contains("buildings.toml") && message.contains("score"),
        "{message}"
    );
    let message = refused(&edited("rules.toml", "version = 0\n", ""));
    assert!(message.contains("`version` is missing"), "{message}");
}

#[test]
fn an_inexact_quantity_names_its_file_and_field() {
    let message = refused(&edited(
        "ships.toml",
        "cost = { iron_ingot = \"300 t\" }",
        "cost = { iron_ingot = \"300.0000001 t\" }",
    ));
    assert_eq!(
        message,
        "invalid rules: ships.toml:18: ships.cargo_vessel.cost.iron_ingot: `300.0000001 t` is not a whole number of grams"
    );
}

#[test]
fn an_unknown_reference_is_named() {
    let message = refused(&edited(
        "ships.toml",
        "cost = { iron_ingot = \"300 t\" }",
        "cost = { steel = \"300 t\" }",
    ));
    assert_eq!(
        message,
        "invalid rules: ships.toml:18: ships.cargo_vessel.cost: unknown resource \"steel\""
    );
    let message = refused(&edited("rules.toml", "drill = 1,", "deep_drill = 1,"));
    assert_eq!(
        message,
        "invalid rules: rules.toml:16: homeworld.buildings: unknown building \"deep_drill\""
    );
    let message = refused(&edited(
        "buildings.toml",
        "\"10 t/h of iron_ore\"",
        "\"10 t/h of gold\"",
    ));
    assert!(
        message.starts_with("invalid rules: buildings.toml:12: buildings.drill.extractor.extracts: unknown resource \"gold\""),
        "{message}"
    );
    // An entry moved into a file of its own is named by that file.
    let hauler = "[ships.hauler]\nname = \"Hauler\"\ncost = { steel = \"300 t\" }\nbuild_time = \"4 h\"\nspeed = \"12 u/h\"\nscore = 1\n";
    assert_eq!(
        refused(&with_file("hauler.toml", hauler)),
        "invalid rules: hauler.toml:3: ships.hauler.cost: unknown resource \"steel\""
    );
    // A problem across entries names no single file; it names the category's file (slice 73).
    let message = refused(&edited(
        "ships.toml",
        "colonizes = true",
        "colonizes = false",
    ));
    assert_eq!(
        message,
        "invalid rules: the game needs at least one ship with `colonizes = true`\n  ships.toml:4: ships"
    );
}

#[test]
fn a_building_has_exactly_one_role() {
    let message = refused(&edited(
        "buildings.toml",
        "shipyard = { parallel_builds = 3 }",
        "shipyard = { parallel_builds = 3 }\nextractor = { extracts = \"1 t/h of iron_ore\" }",
    ));
    assert!(
        message.contains("buildings.shipyard: a building has exactly one role"),
        "{message}"
    );
    let message = refused(&edited(
        "buildings.toml",
        "shipyard = { parallel_builds = 3 }",
        "",
    ));
    assert!(message.contains("exactly one role"), "{message}");
}

#[test]
fn a_converter_speed_is_measured_on_its_input() {
    let message = refused(&edited(
        "buildings.toml",
        "speed = \"8 t/h of iron_ore\"",
        "speed = \"8 t/h of iron_ingot\"",
    ));
    assert!(
        message.contains("measured on the recipe's input, `iron_ore`"),
        "{message}"
    );
}

#[test]
fn a_converter_intake_is_a_whole_number_of_batches() {
    let message = refused(&edited(
        "buildings.toml",
        "recipe = \"1 iron_ore -> 2 iron_ingot\", speed = \"8 t/h of iron_ore\"",
        "recipe = \"3 iron_ore -> 2 iron_ingot\", speed = \"8 t/h of iron_ore\"",
    ));
    assert!(
        message.contains("not a whole number of batches of 3 g of iron_ore"),
        "{message}"
    );
}

/// R1-1 on #104: a converter whose output rate leaves 64 bits is refused by rules-check, naming
/// it, never left to panic serve's `/rules` (R1's probe recipe, as written).
#[test]
fn a_converter_output_beyond_64_bits_is_refused() {
    let message = refused(&edited(
        "buildings.toml",
        "recipe = \"1 iron_ore -> 2 iron_ingot\", speed = \"8 t/h of iron_ore\"",
        "recipe = \"1 iron_ore -> 1000000000 iron_ingot\", speed = \"1000000 t/h of iron_ore\"",
    ));
    assert!(
        message.contains("buildings.refinery.converter.speed: its output rate")
            && message.contains("beyond 64 bits"),
        "{message}"
    );
    assert_eq!(
        catalog::converter_output_g_per_h(8_000_000, 1, 2),
        Some(16_000_000)
    );
    assert_eq!(catalog::converter_output_g_per_h(8_000_000, 3, 2), None);
    assert_eq!(catalog::converter_output_g_per_h(i64::MAX, 1, 2), None);
}

const SCRAP: &str = "[resources.scrap]\nname = \"Scrap\"\nplanet_cap = \"2,000 t\"\nscore = { points = 1, per = \"20 t\" }\n";

fn converter(id: &str, recipe: &str, speed: &str) -> String {
    format!(
        "[buildings.{id}]\nname = \"{id}\"\ncost = {{ iron_ingot = \"240 t\" }}\nbuild_time = \"3 h\"\ndemolition_time = \"1 h\"\nscore = 120\nconverter = {{ recipe = \"{recipe}\", speed = \"{speed}\" }}\n"
    )
}

#[test]
fn alternative_recipes_must_share_their_input() {
    // A second recipe for ingots from ore, at another ratio, is a valid catalog (RULING-7).
    let bloomery = converter(
        "bloomery",
        "3 iron_ore -> 4 iron_ingot",
        "12 t/h of iron_ore",
    );
    let c = catalog(&with_file("more.toml", &bloomery)).unwrap();
    assert!(c.buildings.contains_key(&Id::new("bloomery").unwrap()));
    // One from a different input is refused, naming both inputs and their buildings.
    let smelter = converter("scrap_smelter", "3 scrap -> 2 iron_ingot", "6 t/h of scrap");
    let message = refused(&with_file("more.toml", &format!("{SCRAP}\n{smelter}")));
    assert_eq!(
        message,
        "invalid rules: iron_ingot is made from iron_ore (by refinery) and scrap (by scrap_smelter); recipes into one resource must share an input (slice 72, RULING-7)\n  buildings.toml:14: buildings.refinery\n  more.toml:6: buildings.scrap_smelter"
    );
}

#[test]
fn a_resource_is_not_both_extracted_and_made() {
    let smelter = converter(
        "ore_maker",
        "1 iron_ingot -> 1 iron_ore",
        "1 t/h of iron_ingot",
    );
    let message = refused(&with_file("more.toml", &smelter));
    assert!(
        message.contains("iron_ore is both extracted and made by a recipe"),
        "{message}"
    );
    // It names both entries, each where it is (slice 73 PR 1).
    assert!(
        message
            .ends_with("\n  buildings.toml:4: buildings.drill\n  more.toml:1: buildings.ore_maker"),
        "{message}"
    );
}

#[test]
fn multi_input_recipes_are_refused() {
    let steel = converter(
        "steelworks",
        "3 iron_ore + 1 iron_ingot -> 2 steel",
        "3 t/h of iron_ore",
    );
    let message = refused(&with_file("more.toml", &steel));
    assert!(
        message.contains("multi-input recipes are not supported"),
        "{message}"
    );
}

#[test]
fn a_recipe_cycle_is_refused() {
    let a = "[resources.aa]\nname = \"A\"\nplanet_cap = \"1 t\"\nscore = { points = 1, per = \"1 t\" }\n";
    let b = "[resources.bb]\nname = \"B\"\nplanet_cap = \"1 t\"\nscore = { points = 1, per = \"1 t\" }\n";
    let text = format!(
        "{a}{b}{}{}",
        converter("ab", "1 aa -> 1 bb", "1 t/h of aa"),
        converter("ba", "1 bb -> 1 aa", "1 t/h of bb")
    );
    let message = refused(&with_file("more.toml", &text));
    assert!(message.contains("recipes form a cycle"), "{message}");
    assert!(
        message.ends_with("\n  more.toml:16: buildings.ba\n  more.toml:9: buildings.ab")
            || message.ends_with("\n  more.toml:9: buildings.ab\n  more.toml:16: buildings.ba"),
        "every converter of the cycle, each at its line: {message}"
    );
}

#[test]
fn a_cost_must_be_an_exact_rate_over_its_build_time() {
    let message = refused(&edited(
        "ships.toml",
        "build_time = \"4 h\"\nspeed = \"15 u/h\"",
        "build_time = \"7 h\"\nspeed = \"15 u/h\"",
    ));
    assert!(
        message.contains("ships.cargo_vessel.cost.iron_ingot")
            && message.contains("not a whole number of grams per hour"),
        "{message}"
    );
}

#[test]
fn a_colonizer_carries_nothing_and_the_game_loop_needs_its_kinds() {
    let message = refused(&edited(
        "ships.toml",
        "colonizes = true",
        "colonizes = true\ncargo_capacity = \"1 t\"",
    ));
    assert!(
        message.contains("a colonizer carries nothing (D-027)"),
        "{message}"
    );
    let message = refused(&edited(
        "ships.toml",
        "colonizes = true",
        "colonizes = false",
    ));
    assert!(
        message.contains("at least one ship with `colonizes = true`"),
        "{message}"
    );
    let message = refused(&edited("ships.toml", "cargo_capacity = \"500 t\"\n", ""));
    assert!(
        message.contains("at least one ship with a cargo capacity"),
        "{message}"
    );
}

/// phase4-ux §10.1: two kinds with one name, or two resources with one short, read as one.
#[test]
fn names_and_shorts_tell_kinds_apart() {
    let message = refused(&edited(
        "buildings.toml",
        "name = \"Refinery\"",
        "name = \"Drill\"",
    ));
    assert!(
        message.contains(
            "buildings.drill and buildings.refinery have the same name \"Drill\"; a player tells them apart by it (D-092)"
        ),
        "{message}"
    );
    let message = refused(&edited(
        "ships.toml",
        "name = \"Cargo Vessel\"",
        "name = \"Colony Ship\"",
    ));
    assert!(
        message.contains("the same name \"Colony Ship\""),
        "{message}"
    );
    let message = refused(&edited(
        "resources.toml",
        "name = \"Iron ingots\"",
        "name = \"Iron ore\"",
    ));
    assert!(message.contains("the same name \"Iron ore\""), "{message}");
    let message = refused(&edited(
        "resources.toml",
        "short = \"ingots\"",
        "short = \"ore\"",
    ));
    assert!(
        message.contains("resources.iron_ingot and resources.iron_ore have the same short \"ore\""),
        "{message}"
    );
    // A short left out reads as the name, so it can collide with another resource's short.
    let message = refused(&edited(
        "resources.toml",
        "name = \"Iron ingots\"\nshort = \"ingots\"",
        "name = \"ore\"",
    ));
    assert!(message.contains("the same short \"ore\""), "{message}");
}

#[test]
fn optional_fields_take_their_documented_defaults() {
    let c = v0_catalog();
    let colony = &c.ships[&Id::new("colony_ship").unwrap()];
    assert_eq!(colony.cargo_capacity_g, 0);
    assert_eq!(colony.display.description, "");
    // v0's buildings all name a plural since slice 73 PR 3; one left without has none.
    let c = catalog(&edited("buildings.toml", "plural = \"Drills\"\n", "")).unwrap();
    let drill = &c.buildings[&Id::new("drill").unwrap()];
    assert_eq!(drill.display.plural, None);
}

// --- The adapter: every valid catalog runs, one to one (PR 2b, D-091) ---

fn runs(files: &[(String, String)]) -> Rules {
    let c = catalog(files).expect("a valid catalog");
    engine_rules(&c).expect("the engine runs every valid catalog")
}

fn k(id: &str) -> Key {
    Key::new(id).unwrap()
}

/// What PR 1 refused as "not supported until PR 2" now runs.
#[test]
fn catalogs_beyond_v0_now_run() {
    let hauler = "[ships.hauler]\nname = \"Hauler\"\ncost = { iron_ingot = \"300 t\" }\nbuild_time = \"4 h\"\nspeed = \"12 u/h\"\ncargo_capacity = \"900 t\"\nscore = 150\n";
    let rules = runs(&with_file("more.toml", hauler));
    let spec = &rules.ships[&ShipKind(k("hauler"))];
    assert_eq!(
        (spec.cargo_capacity_g, spec.colonizes),
        (900_000_000, false)
    );
    let rules = runs(&with_file("more.toml", SCRAP));
    assert!(rules.resources.contains_key(&k("scrap")));
    let bloomery = converter(
        "bloomery",
        "3 iron_ore -> 4 iron_ingot",
        "12 t/h of iron_ore",
    );
    let rules = runs(&with_file("more.toml", &bloomery));
    assert!(matches!(
        rules.buildings[&BuildingKind(k("bloomery"))].role,
        EngineRole::Converter { a: 3, b: 4, .. }
    ));
    let rules = runs(&edited(
        "buildings.toml",
        "\"1 iron_ore -> 2 iron_ingot\"",
        "\"2 iron_ore -> 3 iron_ingot\"",
    ));
    assert!(matches!(
        rules.buildings[&BuildingKind(k("refinery"))].role,
        EngineRole::Converter { a: 2, b: 3, .. }
    ));
    let rules = runs(&edited(
        "ships.toml",
        "cost = { iron_ingot = \"300 t\" }",
        "cost = { iron_ingot = \"300 t\", iron_ore = \"40 t\" }",
    ));
    let cost = &rules.ships[&ShipKind(k("cargo_vessel"))].cost;
    assert_eq!(cost[&k("iron_ore")], 40_000_000);
    assert_eq!(cost[&k("iron_ingot")], 300_000_000);
    let rules = runs(&edited(
        "rules.toml",
        "refinery = 1 }",
        "refinery = 1, shipyard = 1 }",
    ));
    assert_eq!(rules.homeworld.buildings[&BuildingKind(k("shipyard"))], 1);
}

#[test]
fn a_one_to_k_refinery_ratio_runs() {
    let rules = runs(&edited(
        "buildings.toml",
        "\"1 iron_ore -> 2 iron_ingot\"",
        "\"1 iron_ore -> 4 iron_ingot\"",
    ));
    assert!(matches!(
        rules.buildings[&BuildingKind(k("refinery"))].role,
        EngineRole::Converter {
            a: 1,
            b: 4,
            intake_g_per_h: 8_000_000,
            ..
        }
    ));
}

// --- The hash ---

#[test]
fn the_hash_ignores_display_text_and_file_layout_but_not_gameplay() {
    let base = hash::rules_hash(&v0_catalog());
    let renamed = catalog(&edited(
        "ships.toml",
        "name = \"Cargo Vessel\"",
        "name = \"Freighter\"",
    ))
    .unwrap();
    assert_eq!(
        hash::rules_hash(&renamed),
        base,
        "a copy edit never changes the hash"
    );
    // A building's plural is display text too (QA's LOW-2 on #104, RULING-15).
    let plural = catalog(&edited(
        "buildings.toml",
        "plural = \"Drills\"",
        "plural = \"Drill units\"",
    ))
    .unwrap();
    assert_eq!(
        plural.buildings[&Id::new("drill").unwrap()]
            .display
            .plural
            .as_deref(),
        Some("Drill units")
    );
    assert_eq!(
        hash::rules_hash(&plural),
        base,
        "a plural never changes the hash"
    );
    let reordered = catalog(&edited("buildings.toml", "order = 30", "order = 5")).unwrap();
    assert_eq!(hash::rules_hash(&reordered), base);
    let faster = catalog(&edited(
        "ships.toml",
        "speed = \"15 u/h\"",
        "speed = \"16 u/h\"",
    ))
    .unwrap();
    assert_ne!(
        hash::rules_hash(&faster),
        base,
        "a gameplay value changes the hash"
    );
    let versioned = catalog(&edited("rules.toml", "version = 0", "version = 7")).unwrap();
    assert_ne!(hash::rules_hash(&versioned), base);
}

#[test]
fn a_derived_set_hashes_as_the_same_values_written_by_hand() {
    let fast = dir::load_catalog(&repo().join("rules/v0-fast")).unwrap();
    // Written out by hand, the derived values are an ordinary full catalog.
    let mut by_hand = v0_catalog();
    by_hand.version = 1;
    by_hand.name = "v0-fast".to_owned();
    for b in by_hand.buildings.values_mut() {
        b.build_time_ms /= 3_600;
        b.demolition_time_ms /= 3_600;
        match &mut b.role {
            catalog::Role::Extractor { rate_g_per_h, .. } => *rate_g_per_h *= 3_600,
            catalog::Role::Converter { intake_g_per_h, .. } => *intake_g_per_h *= 3_600,
            catalog::Role::Shipyard { .. } => {}
        }
    }
    for s in by_hand.ships.values_mut() {
        s.build_time_ms /= 3_600;
        s.speed_du_per_h *= 3_600;
    }
    assert_eq!(fast, by_hand);
    assert_eq!(hash::rules_hash(&fast), hash::rules_hash(&by_hand));
}

#[test]
fn the_v0_hash_is_pinned() {
    // A change here means the canonical form or v0's gameplay changed: never silently.
    assert_eq!(
        hash::hex(&hash::rules_hash(&v0_catalog())),
        include_str!("../tests/v0.rules-hash").trim()
    );
}

#[test]
fn a_derivation_must_divide_durations_exactly() {
    let base = v0_catalog();
    let d = catalog::Derive {
        version: 9,
        name: "odd".to_owned(),
        from: "v0".to_owned(),
        time_scale: 7,
    };
    let message = catalog::derive(&base, &d).unwrap_err().to_string();
    assert!(
        message.contains("does not divide exactly by the time scale 7"),
        "{message}"
    );
}

// --- The loader and the legacy alias ---

/// A fresh scratch directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vf-rules-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn every_set_under_rules_is_valid_and_runs_today() {
    let mut seen = Vec::new();
    for entry in std::fs::read_dir(repo().join("rules")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            let loaded = load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(!loaded.aliased);
            seen.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        ["main", "test_extra", "test_extra_fast", "v0", "v0-fast"]
    );
}

#[test]
fn the_exact_legacy_files_alias_to_their_sets() {
    for (file, set) in [("v0.toml", "v0"), ("v0-fast.toml", "v0-fast")] {
        let loaded = load(&repo().join("rules").join(file)).unwrap();
        assert!(loaded.aliased);
        assert_eq!(loaded.dir, repo().join("rules").join(set));
        assert_eq!(
            loaded.rules,
            load(&repo().join("rules").join(set)).unwrap().rules
        );
    }
}

/// A copy of the legacy files and their sets, to edit.
fn legacy_copy(name: &str) -> PathBuf {
    let dir = scratch(name);
    let rules = repo().join("rules");
    for file in ["v0.toml", "v0-fast.toml"] {
        std::fs::copy(rules.join(file), dir.join(file)).unwrap();
    }
    for set in ["v0", "v0-fast"] {
        std::fs::create_dir_all(dir.join(set)).unwrap();
        for entry in std::fs::read_dir(rules.join(set)).unwrap() {
            let path = entry.unwrap().path();
            std::fs::copy(&path, dir.join(set).join(path.file_name().unwrap())).unwrap();
        }
    }
    dir
}

/// The compiled-in legacy values are the files' and sets' at 537781c, which the repository keeps.
#[test]
fn the_compiled_legacy_values_are_the_repositorys() {
    for l in &dir::LEGACY {
        let bytes = std::fs::read(repo().join("rules").join(l.file)).unwrap();
        assert_eq!(
            hash::hex(blake3::hash(&bytes).as_bytes()),
            l.file_blake3,
            "{}",
            l.file
        );
        let set = load(&repo().join("rules").join(l.set)).unwrap();
        assert_eq!(hash::hex(&set.hash), l.rules_hash, "{}", l.set);
    }
}

#[test]
fn the_exact_legacy_files_alias_anywhere_their_sets_are_unchanged() {
    let dir = legacy_copy("legacy-ok");
    for (file, set) in [("v0.toml", "v0"), ("v0-fast.toml", "v0-fast")] {
        let loaded = load(&dir.join(file)).unwrap();
        assert!(loaded.aliased);
        assert_eq!(loaded.dir, dir.join(set));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_modified_or_unknown_single_file_is_refused() {
    let dir = legacy_copy("legacy");
    let v0 = std::fs::read(dir.join("v0.toml")).unwrap();
    // One byte changed, with a LOCK beside it regenerated for the new bytes, as review-r2 tried:
    // nothing beside the file vouches for it.
    let mut changed = v0.clone();
    let at = changed.iter().position(|b| *b == b'8').unwrap();
    changed[at] = b'9';
    std::fs::write(dir.join("v0.toml"), &changed).unwrap();
    std::fs::write(
        dir.join("LOCK"),
        format!(
            "legacy-file v0.toml blake3:{}\n",
            hash::hex(blake3::hash(&changed).as_bytes())
        ),
    )
    .unwrap();
    let message = load(&dir.join("v0.toml")).unwrap_err().to_string();
    assert!(
        message
            .contains("a single-file rules file is no longer read (it is not the legacy v0.toml"),
        "{message}"
    );
    // The exact bytes under another name: not a known legacy path.
    std::fs::write(dir.join("custom.toml"), &v0).unwrap();
    let message = load(&dir.join("custom.toml")).unwrap_err().to_string();
    assert!(
        message.contains("a single-file rules file is no longer read; use a rules directory"),
        "{message}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_legacy_files_refuse_an_edited_sibling_set() {
    let dir = legacy_copy("legacy-sibling");
    // The original bytes, with the drill's score changed in the sibling set: refused, never
    // swapped. The edited set still loads by its directory.
    let buildings = dir.join("v0/buildings.toml");
    let text = std::fs::read_to_string(&buildings).unwrap();
    assert_eq!(text.matches("score = 100\n").count(), 1);
    std::fs::write(&buildings, text.replace("score = 100\n", "score = 101\n")).unwrap();
    for (file, set) in [("v0.toml", "v0"), ("v0-fast.toml", "v0-fast")] {
        let message = load(&dir.join(file)).unwrap_err().to_string();
        assert!(
            message.contains(&format!(
                "the legacy {file} stands for {}, but that set's rules hash is",
                dir.join(set).display()
            )) && message.contains("load ")
                && message.contains("by its directory instead"),
            "{message}"
        );
        // v0-fast is derived from v0, so the edit reaches it too.
        assert!(!load(&dir.join(set)).unwrap().aliased);
    }
    // The same with a LOCK beside the files regenerated for everything: still refused.
    let mut lock = String::new();
    for file in ["v0.toml", "v0-fast.toml"] {
        let bytes = std::fs::read(dir.join(file)).unwrap();
        lock.push_str(&format!(
            "legacy-file {file} blake3:{}\n",
            hash::hex(blake3::hash(&bytes).as_bytes())
        ));
    }
    std::fs::write(dir.join("LOCK"), lock).unwrap();
    assert!(load(&dir.join("v0.toml")).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_invalid_set_on_disk_names_its_file_and_field() {
    let dir = scratch("invalid");
    for (name, text) in edited(
        "ships.toml",
        "cost = { iron_ingot = \"300 t\" }",
        "cost = { steel = \"300 t\" }",
    ) {
        std::fs::write(dir.join(name), text).unwrap();
    }
    // A README and editor dotfiles are skipped.
    std::fs::write(dir.join("README.md"), "notes").unwrap();
    std::fs::write(dir.join(".ships.toml.swp"), "editor state").unwrap();
    let message = load(&dir).unwrap_err().to_string();
    assert_eq!(
        message,
        format!(
            "invalid rules: {}:18: ships.cargo_vessel.cost: unknown resource \"steel\"",
            dir.join("ships.toml").display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_derived_set_needs_a_full_base() {
    let root = scratch("derive");
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(
        root.join("a/rules.toml"),
        "version = 2\nname = \"a\"\nderive = { from = \"b\", time_scale = 2 }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("b/rules.toml"),
        "version = 3\nname = \"b\"\nderive = { from = \"a\", time_scale = 2 }\n",
    )
    .unwrap();
    let message = load(&root.join("a")).unwrap_err().to_string();
    assert!(message.contains("is itself derived"), "{message}");
    std::fs::write(root.join("a/more.toml"), "[planet]\nslots = 1\n").unwrap();
    let message = load(&root.join("a")).unwrap_err().to_string();
    assert!(message.contains("a derived set has only"), "{message}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_in_a_set_that_is_not_toml_is_refused_and_named() {
    let dir = scratch("not-toml");
    for (name, text) in V0_SET {
        std::fs::write(dir.join(name), text).unwrap();
    }
    std::fs::write(dir.join("hauler.tml"), "[ships.hauler]").unwrap();
    let message = load(&dir).unwrap_err().to_string();
    assert_eq!(
        message,
        format!(
            "{}: not a rules file: a set holds only *.toml files (and README*); rename it to .toml or move it out",
            dir.join("hauler.tml").display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rules_check_shows_every_value_as_converted() {
    let c = catalog_from_files(&V0_SET, None).unwrap();
    let values = show::values(&c);
    let get = |path: &str| {
        values
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("{path} is not shown"))
    };
    assert_eq!(get("buildings.shipyard.cost.iron_ingot"), "1,200 t");
    assert_eq!(get("buildings.drill.extractor"), "10 t/h of iron_ore");
    assert_eq!(get("ships.colony_ship.speed"), "10 u/h");
    // "1.200 t" is accepted (it is 1.2 t), and shown as what it became, so Tom can catch it.
    let set = edited("buildings.toml", "\"1,200 t\"", "\"1.200 t\"");
    let files: Vec<(&str, &str)> = set.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    let c = catalog_from_files(&files, None).unwrap();
    let values = show::values(&c);
    assert!(values.contains(&(
        "buildings.shipyard.cost.iron_ingot".to_owned(),
        "1,200 kg".to_owned()
    )));
}

#[test]
fn a_directory_in_a_set_is_refused_and_named() {
    let dir = scratch("subdir");
    for (name, text) in V0_SET {
        std::fs::write(dir.join(name), text).unwrap();
    }
    // A dot-directory (tool state) is skipped.
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    assert!(load(&dir).is_ok());
    // README.toml is a set file, not a README: read, so an edit in it is seen.
    std::fs::write(dir.join("README.toml"), "[ships.scout]\nname = \"Scout\"\n").unwrap();
    let message = load(&dir).unwrap_err().to_string();
    assert!(message.contains("README.toml"), "{message}");
    std::fs::remove_file(dir.join("README.toml")).unwrap();
    std::fs::create_dir_all(dir.join("more")).unwrap();
    std::fs::write(
        dir.join("more/ships.toml"),
        "[ships.scout]\nname = \"Scout\"\n",
    )
    .unwrap();
    assert_eq!(
        load(&dir).unwrap_err().to_string(),
        format!(
            "{}: a directory in a set: a set is flat, its *.toml files directly in it; move them up or out",
            dir.join("more").display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// QA LOW C on #100: a refusal from the engine's own validation names the file its field is in,
/// as the catalog's own refusals do, and for a derived set the base set's file.
#[test]
fn an_engine_refusal_names_its_file() {
    let dir = legacy_copy("engine-file");
    let file = dir.join("v0/rules.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    // Two starting buildings in one slot: only the engine's validation checks that.
    let edited = text.replacen("slots = 8", "slots = 1", 1);
    assert_ne!(edited, text);
    std::fs::write(&file, edited).unwrap();
    for set in ["v0", "v0-fast"] {
        let e = load(&dir.join(set)).unwrap_err();
        let message = e.to_string();
        assert!(
            matches!(&e, Error::InSet(_, inner) if matches!(**inner, Error::Invalid(_))),
            "{set}: the engine's refusal: {message}"
        );
        assert!(
            // At the line of `[homeworld]` (slice 73 PR 1).
            message.starts_with(&format!("{}:15: ", file.display())),
            "{set}: {message}"
        );
        assert!(
            message.contains("rules field `homeworld`"),
            "{set}: {message}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// R1 on #100: a dangling link in a set is refused by name, never skipped; a link to a real
/// file reads as the file.
#[cfg(unix)]
#[test]
fn a_dangling_link_in_a_set_is_refused() {
    let dir = legacy_copy("dangling");
    let set = dir.join("v0");
    let ships = std::fs::read_to_string(set.join("ships.toml")).unwrap();
    std::fs::rename(set.join("ships.toml"), dir.join("ships.real")).unwrap();
    std::os::unix::fs::symlink(dir.join("ships.real"), set.join("ships.toml")).unwrap();
    assert_eq!(
        read_set_files(&set)
            .unwrap()
            .iter()
            .find(|(n, _)| n == "ships.toml")
            .unwrap()
            .1,
        ships
    );
    load(&set).unwrap();
    std::fs::remove_file(dir.join("ships.real")).unwrap();
    let message = load(&set).unwrap_err().to_string();
    assert!(
        message.contains(&format!(
            "{}: not a readable file",
            set.join("ships.toml").display()
        )),
        "{message}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

// --- rules/test_extra/: docs/adding-content.md's proof (slice 72 PR 4, D-093) ---

#[test]
fn test_extra_is_v0_plus_one_resource_one_building_and_one_ship() {
    let mut extra = dir::load_catalog(&repo().join("rules/test_extra")).unwrap();
    let steel = extra.resources.remove(&Id::new("steel").unwrap()).unwrap();
    let foundry = extra
        .buildings
        .remove(&Id::new("foundry").unwrap())
        .unwrap();
    let hauler = extra.ships.remove(&Id::new("hauler").unwrap()).unwrap();
    let mut v0 = v0_catalog();
    v0.name = "test_extra".to_owned();
    assert_eq!(extra, v0, "everything else is v0's, value for value");
    assert_eq!(steel.display.name, "Steel");
    assert_eq!(foundry.display.plural.as_deref(), Some("Foundries"));
    assert!(matches!(
        foundry.role,
        catalog::Role::Converter { ref input, ref output, .. }
            if input.as_str() == "iron_ingot" && output.as_str() == "steel"
    ));
    assert_eq!(
        hauler.cost.keys().map(Id::as_str).collect::<Vec<_>>(),
        ["iron_ingot", "steel"],
        "a cost in two resources"
    );
    // Both sets run on the engine, the fast one derived exactly.
    for set in ["rules/test_extra", "rules/test_extra_fast"] {
        let c = dir::load_catalog(&repo().join(set)).unwrap();
        engine_rules(&c).unwrap_or_else(|e| panic!("{set}: {e}"));
    }
}

/// The ```toml blocks of a section of docs/adding-content.md, the one headed `## {heading}`.
fn guide_blocks(heading: &str) -> Vec<String> {
    let guide = std::fs::read_to_string(repo().join("docs/adding-content.md")).unwrap();
    let section = guide
        .split("\n## ")
        .find(|s| s.starts_with(heading))
        .unwrap_or_else(|| panic!("the guide has a `## {heading}` section"));
    section
        .split("```toml\n")
        .skip(1)
        .map(|b| b.split("```").next().unwrap().to_owned())
        .collect()
}

/// R1-1 on #105: the guide's recipe, done literally to a copy of `rules/v0/`, the set `rules/main/`
/// started as, gives a set that passes rules-check and runs, with the new kinds in it. The base is
/// v0, never main: once Tom has added the guide's kinds to main, adding them again would be a
/// duplicate id (R2 on #105 at 7497079), and no test reads main's content
/// (`main_is_a_valid_set_that_runs` checks only that it's valid), so `just test` stays green.
#[test]
fn the_guides_examples_added_to_the_starting_set_make_a_valid_set() {
    let dir = scratch("guide");
    for entry in std::fs::read_dir(repo().join("rules/v0")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
    }
    for (heading, file) in [
        ("A ship", "ships.toml"),
        ("A building", "buildings.toml"),
        ("A resource", "resources.toml"),
    ] {
        let block = guide_blocks(heading).remove(0);
        let mut text = std::fs::read_to_string(dir.join(file)).unwrap();
        text.push('\n');
        text.push_str(&block);
        std::fs::write(dir.join(file), text).unwrap();
    }
    let loaded = load(&dir).unwrap_or_else(|e| panic!("the guide's examples on v0: {e}"));
    for id in ["hauler", "foundry", "steel"] {
        let id = Id::new(id).unwrap();
        assert!(
            loaded.catalog.ships.contains_key(&id)
                || loaded.catalog.buildings.contains_key(&id)
                || loaded.catalog.resources.contains_key(&id),
            "{id} is in the set"
        );
    }
    engine_rules(&loaded.catalog).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

// --- Where a problem is: file:line (slice 73 PR 1) ---

#[test]
fn a_parse_error_is_one_line_at_its_file_and_line() {
    let message = refused(&edited(
        "buildings.toml",
        "name = \"Refinery\"",
        "name = \"Refinery\"\nplurl = \"x\"",
    ));
    assert!(
        message.starts_with(
            "invalid rules: buildings.toml:16: unknown field `plurl`, expected one of"
        ),
        "{message}"
    );
    assert!(
        !message.contains('|'),
        "no snippet: one line an editor links: {message}"
    );
}

#[test]
fn a_missing_field_points_at_its_entrys_table() {
    let message = refused(&edited("ships.toml", "speed = \"15 u/h\"\n", ""));
    assert_eq!(
        message,
        "invalid rules: ships.toml:14: missing field `speed`"
    );
}

#[test]
fn two_kinds_with_one_name_are_both_named_where_they_are() {
    let message = refused(&edited(
        "buildings.toml",
        "name = \"Refinery\"",
        "name = \"Drill\"",
    ));
    assert!(
        message.ends_with(
            "\n  buildings.toml:4: buildings.drill\n  buildings.toml:14: buildings.refinery"
        ),
        "{message}"
    );
}

#[test]
fn the_locator_finds_a_key_in_a_dotted_header_and_an_inline_table() {
    let text =
        "# c\n[ships.hauler]\nname = \"H\"\ncost = { iron_ingot = \"1 t\",\n  steel = \"2 t\" }\n";
    assert_eq!(locate::line_of(text, "ships.hauler"), Some(2));
    assert_eq!(locate::line_of(text, "ships.hauler.cost.steel"), Some(5));
    assert_eq!(
        locate::line_of(text, "ships.hauler.speed"),
        Some(2),
        "absent: the entry"
    );
    assert_eq!(locate::line_of(text, "buildings.x"), None);
}

/// QA MED-1 on #106: a derivation's refusal names the base set's field, where Tom edits it, and
/// the time scale as a second entry.
#[test]
fn a_derived_sets_scaling_refusal_names_the_base_field_and_the_time_scale() {
    let dir = legacy_copy("derive-place");
    let file = dir.join("v0/buildings.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen("build_time = \"3 h\"", "build_time = \"100 s\"", 1),
    )
    .unwrap();
    assert!(load(&dir.join("v0")).is_ok(), "100 s is fine at the base");
    let message = load(&dir.join("v0-fast")).unwrap_err().to_string();
    assert_eq!(
        message,
        format!(
            "invalid rules: {}:9: buildings.drill.build_time: 100000 ms does not divide exactly by the time scale 3600\n  {}:7: derive.time_scale",
            file.display(),
            dir.join("v0-fast/rules.toml").display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// QA LOW-1 on #106: the set-level refusals are at their line too.
#[test]
fn the_set_level_refusals_are_at_their_line() {
    let dir = legacy_copy("set-level");
    let fast = dir.join("v0-fast/rules.toml");
    let text = std::fs::read_to_string(&fast).unwrap();
    let refused = |edited: String| {
        std::fs::write(&fast, edited).unwrap();
        load(&dir.join("v0-fast")).unwrap_err().to_string()
    };
    let f = fast.display();
    assert_eq!(
        refused(text.replacen("time_scale = 3_600", "time_scale = 0", 1)),
        format!("invalid rules: {f}:7: `derive.time_scale` must be a positive whole number")
    );
    assert_eq!(
        refused(text.replacen("from = \"v0\"", "from = \"mian\"", 1)),
        format!(
            "invalid rules: {f}:7: derive.from: there is no set \"mian\" beside this one ({} is not a directory)",
            dir.join("mian").display()
        )
    );
    assert_eq!(
        refused(format!("{text}\n[planet]\nslots = 9\n")),
        format!(
            "invalid rules: {f}: a derived set has only `version`, `name` and `derive`; its values come from `derive.from`\n  {f}:{}: planet",
            text.lines().count().saturating_add(2)
        )
    );
    // Derived from a derived set: at the line that names it.
    for (set, from) in [("fast_one", "v0"), ("faster", "fast_one")] {
        std::fs::create_dir_all(dir.join(set)).unwrap();
        std::fs::write(
            dir.join(set).join("rules.toml"),
            format!(
                "version = 0\nname = \"{set}\"\nderive = {{ from = \"{from}\", time_scale = 2 }}\n"
            ),
        )
        .unwrap();
    }
    std::fs::write(&fast, &text).unwrap();
    assert_eq!(
        load(&dir.join("faster")).unwrap_err().to_string(),
        format!(
            "invalid rules: {}:3: derive.from: \"fast_one\" is itself derived; derive from a full set",
            dir.join("faster/rules.toml").display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_empty_name_is_at_its_line() {
    let message = refused(&edited("rules.toml", "name = \"v0\"", "name = \"\""));
    assert!(
        message.starts_with("invalid rules: rules.toml:")
            && message.ends_with(": `name` must not be empty"),
        "{message}"
    );
    assert!(
        !message.starts_with("invalid rules: rules.toml: "),
        "a line: {message}"
    );
}
