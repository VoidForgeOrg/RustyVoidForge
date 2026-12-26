//! `GET /rules`'s view of a catalog (P4.1r, D-058; the catalog view since slice 72 PR 3, D-092),
//! field by field.
//!
//! Each answer is built from a rule set as `serve` loads it (`voidforge_rules::load`) and checked
//! against JSON written by hand from the set's files, never through the server's mapping: a
//! swapped field, the wrong kind, a missing or an extra field, or a list out of display order
//! (phase4-ux §10.1) all fail.

use std::path::Path;

use serde_json::{Value, json};

fn rules_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules")
}

/// The answer `serve` would give for the rule set at this path, and the set's hash.
fn answer(set: &Path) -> (Value, String) {
    let loaded = voidforge_rules::load(set).expect("the rule set loads");
    let body = voidforge_server::rules_view::body(&loaded.catalog, &loaded.hash).unwrap();
    (
        serde_json::from_slice(&body).expect("the body is JSON"),
        voidforge_rules::hash::hex(&loaded.hash),
    )
}

/// Compares `got` with `want`, naming the first differing path.
fn equal(name: &str, got: &Value, want: &Value) {
    fn walk(path: &str, got: &Value, want: &Value) {
        match (got, want) {
            (Value::Object(g), Value::Object(w)) => {
                let mut gs: Vec<_> = g.keys().collect();
                let mut ws: Vec<_> = w.keys().collect();
                gs.sort();
                ws.sort();
                assert_eq!(gs, ws, "the keys at {path}");
                for k in ws {
                    walk(&format!("{path}.{k}"), &g[k], &w[k]);
                }
            }
            (Value::Array(g), Value::Array(w)) => {
                assert_eq!(g.len(), w.len(), "the length of {path}");
                for (n, (g, w)) in g.iter().zip(w).enumerate() {
                    walk(&format!("{path}[{n}]"), g, w);
                }
            }
            _ => assert_eq!(got, want, "{path}"),
        }
    }
    walk(name, got, want);
    assert_eq!(got, want, "{name}");
}

fn names(name: &str, plural: &str, short: &str, order: Option<i64>) -> Value {
    json!({"name": name, "plural": plural, "short": short, "description": "", "order": order})
}

/// Rules v0 from `rules/v0/*.toml`, by hand: lists in `order` (ore before ingots, though ingots
/// sort first by id), a missing plural or short is the name.
fn v0(rules_hash: &str) -> Value {
    json!({
        "version": 0,
        "name": "v0",
        "rules_hash": rules_hash,
        "slots": 8,
        "planet_score": 1000,
        "resources": [
            {"id": "iron_ore", "names": names("Iron ore", "Iron ore", "ore", Some(10)),
                "cap_g": 10_000_000_000_i64, "score": {"points": 1, "per_g": 10_000_000}},
            {"id": "iron_ingot", "names": names("Iron ingots", "Iron ingots", "ingots", Some(20)),
                "cap_g": 5_000_000_000_i64, "score": {"points": 2, "per_g": 10_000_000}}
        ],
        "buildings": [
            {"id": "drill", "names": names("Drill", "Drills", "Drill", Some(10)),
                "cost": {"iron_ingot": 150_000_000}, "build_time_ms": 10_800_000,
                "demolition_time_ms": 3_600_000, "score": 100,
                "role": {"kind": "extractor", "resource": "iron_ore", "rate_g_per_h": 10_000_000}},
            {"id": "refinery", "names": names("Refinery", "Refineries", "Refinery", Some(20)),
                "cost": {"iron_ingot": 250_000_000}, "build_time_ms": 14_400_000,
                "demolition_time_ms": 3_600_000, "score": 150,
                "role": {"kind": "converter", "input": "iron_ore", "a": 1, "output": "iron_ingot",
                    "b": 2, "intake_g_per_h": 8_000_000, "output_g_per_h": 16_000_000}},
            {"id": "shipyard", "names": names("Shipyard", "Shipyards", "Shipyard", Some(30)),
                "cost": {"iron_ingot": 1_200_000_000}, "build_time_ms": 43_200_000,
                "demolition_time_ms": 7_200_000, "score": 500,
                "role": {"kind": "shipyard", "parallel_builds": 3}}
        ],
        "ships": [
            {"id": "colony_ship", "names": names("Colony Ship", "Colony Ships", "Colony Ship", Some(10)),
                "cost": {"iron_ingot": 800_000_000}, "build_time_ms": 36_000_000,
                "speed_du_per_h": 10_000, "cargo_capacity_g": 0, "colonizes": true, "score": 400},
            {"id": "cargo_vessel", "names": names("Cargo Vessel", "Cargo Vessels", "Cargo Vessel", Some(20)),
                "cost": {"iron_ingot": 300_000_000}, "build_time_ms": 14_400_000,
                "speed_du_per_h": 15_000, "cargo_capacity_g": 500_000_000, "colonizes": false,
                "score": 150}
        ],
        "homeworld": {
            "buildings": {"drill": 1, "refinery": 1},
            "stocks": {"iron_ingot": 1_500_000_000, "iron_ore": 2_000_000_000_i64}
        }
    })
}

#[test]
fn v0_is_its_files_field_by_field() {
    let (got, hash) = answer(&rules_dir().join("v0"));
    equal("v0", &got, &v0(&hash));
}

#[test]
fn v0_fast_differs_from_v0_only_where_its_files_do() {
    let (fast, hash) = answer(&rules_dir().join("v0-fast"));
    let (v0_answer, v0_hash) = answer(&rules_dir().join("v0"));
    assert_ne!(hash, v0_hash);
    assert_ne!(fast, v0_answer);
    assert_eq!(
        (fast["name"].as_str(), fast["version"].as_u64()),
        (Some("v0-fast"), Some(1))
    );
    // Its lists hold the same ids in the same order: only numbers differ.
    for list in ["resources", "buildings", "ships"] {
        let ids = |v: &Value| -> Vec<String> {
            v[list]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(&fast), ids(&v0_answer), "{list}");
    }
}

/// `rules/test_extra/` (slice 72 PR 4, D-093) is v0's answer with Steel, the Foundry and the
/// Hauler in their places, by hand. The Foundry's plural is its own (QA's LOW-2 on #104).
#[test]
fn test_extra_is_v0_with_its_three_kinds_in_place() {
    let (got, hash) = answer(&rules_dir().join("test_extra"));
    let mut want = v0(&hash);
    want["name"] = json!("test_extra");
    let with_description = |mut n: Value, d: &str| {
        n["description"] = json!(d);
        n
    };
    want["resources"].as_array_mut().unwrap().push(json!(
        {"id": "steel", "names": names("Steel", "Steel", "steel", Some(30)),
            "cap_g": 2_000_000_000_i64, "score": {"points": 5, "per_g": 10_000_000}}
    ));
    want["buildings"].as_array_mut().unwrap().insert(
        2,
        json!(
            {"id": "foundry",
                "names": with_description(names("Foundry", "Foundries", "Foundry", Some(25)),
                    "Turns iron ingots into steel."),
                "cost": {"iron_ingot": 200_000_000}, "build_time_ms": 14_400_000,
                "demolition_time_ms": 3_600_000, "score": 120,
                "role": {"kind": "converter", "input": "iron_ingot", "a": 2, "output": "steel",
                    "b": 1, "intake_g_per_h": 10_000_000, "output_g_per_h": 5_000_000}}
        ),
    );
    want["ships"].as_array_mut().unwrap().push(json!(
        {"id": "hauler",
            "names": with_description(names("Hauler", "Haulers", "Hauler", Some(30)),
                "A slow freighter with a deep hold."),
            "cost": {"iron_ingot": 900_000_000, "steel": 100_000_000}, "build_time_ms": 28_800_000,
            "speed_du_per_h": 8_000, "cargo_capacity_g": 2_000_000_000_i64, "colonizes": false,
            "score": 350}
    ));
    equal("test_extra", &got, &want);
}

#[test]
fn the_answer_is_the_contracts_rules_view() {
    // The body deserializes as the api-types view, whose fields deny anything unknown.
    let loaded = voidforge_rules::load(&rules_dir().join("v0")).unwrap();
    let body = voidforge_server::rules_view::body(&loaded.catalog, &loaded.hash).unwrap();
    let view: voidforge_api_types::rules::RulesView = serde_json::from_slice(&body).unwrap();
    assert_eq!(view.ships[1].cargo_capacity_g, 500_000_000);
    assert!(matches!(
        view.buildings[2].role,
        voidforge_api_types::rules::RoleRules::Shipyard { parallel_builds: 3 }
    ));
}

// --- dev-qa's ready test (P4.1r QA F1): equal values in the shipped files hide swaps ---

fn write_set(name: &str, text: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rules.toml"), text).unwrap();
    dir
}

/// `DISTINCT_SET`'s view, by hand. No entry has an `order`, so every list is in id order.
fn distinct(rules_hash: &str) -> Value {
    json!({
        "version": 7,
        "name": "qa-distinct",
        "rules_hash": rules_hash,
        "slots": 9,
        "planet_score": 1_033,
        "resources": [
            {"id": "iron_ingot", "names": names("Iron ingots", "Iron ingots", "Iron ingots", None),
                "cap_g": 5_000_000_012_i64, "score": {"points": 10, "per_g": 20_000_040}},
            {"id": "iron_ore", "names": names("Iron ore", "Iron ore", "Iron ore", None),
                "cap_g": 10_000_000_011_i64, "score": {"points": 6, "per_g": 10_000_039}}
        ],
        "buildings": [
            {"id": "drill", "names": names("Drill", "Drill", "Drill", None),
                "cost": {"iron_ingot": 150_000_012}, "build_time_ms": 10_800_000,
                "demolition_time_ms": 3_600_017, "score": 134,
                "role": {"kind": "extractor", "resource": "iron_ore", "rate_g_per_h": 10_000_018}},
            {"id": "refinery", "names": names("Refinery", "Refinery", "Refinery", None),
                "cost": {"iron_ingot": 250_000_060}, "build_time_ms": 18_000_000,
                "demolition_time_ms": 3_600_021, "score": 135,
                "role": {"kind": "converter", "input": "iron_ore", "a": 1, "output": "iron_ingot",
                    "b": 4, "intake_g_per_h": 8_000_022, "output_g_per_h": 32_000_088}},
            {"id": "shipyard", "names": names("Shipyard", "Shipyard", "Shipyard", None),
                "cost": {"iron_ingot": 1_200_000_100}, "build_time_ms": 46_800_000,
                "demolition_time_ms": 7_200_025, "score": 536,
                "role": {"kind": "shipyard", "parallel_builds": 5}}
        ],
        "ships": [
            {"id": "cargo_vessel", "names": names("Cargo Vessel", "Cargo Vessel", "Cargo Vessel", None),
                "cost": {"iron_ingot": 300_000_036}, "build_time_ms": 25_200_000,
                "speed_du_per_h": 15_031, "cargo_capacity_g": 500_000_032, "colonizes": false,
                "score": 138},
            {"id": "colony_ship", "names": names("Colony Ship", "Colony Ship", "Colony Ship", None),
                "cost": {"iron_ingot": 800_000_036}, "build_time_ms": 39_600_000,
                "speed_du_per_h": 10_028, "cargo_capacity_g": 0, "colonizes": true, "score": 437}
        ],
        "homeworld": {
            "buildings": {"drill": 2, "refinery": 3},
            "stocks": {"iron_ingot": 1_500_000_014, "iron_ore": 2_000_000_013}
        }
    })
}

#[test]
fn a_set_with_every_value_distinct_is_mapped_field_by_field() {
    fn leaves(v: &Value, out: &mut Vec<i64>) {
        match v {
            Value::Object(m) => m.values().for_each(|v| leaves(v, out)),
            Value::Array(a) => a.iter().for_each(|v| leaves(v, out)),
            Value::Number(n) => out.push(n.as_i64().expect("an integer")),
            _ => {}
        }
    }
    let want = distinct("");
    // A guard on the fixture: no two numbers are equal, but the colony ship's required 0, the
    // two 1s of a recipe and homeworld count, and the per-entry repeats of a cost key.
    let mut all = Vec::new();
    leaves(&want, &mut all);
    all.retain(|n| *n > 5);
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n, "every number in the fixture is distinct");
    let (got, hash) = answer(&write_set("rules-view-distinct", DISTINCT_SET));
    equal("distinct", &got, &distinct(&hash));
}

#[test]
fn lists_follow_order_then_id_with_unordered_last_and_names_are_given_forms() {
    // phase4-ux §10.1: `order` ascending, ties by id, entries without one last. And a given
    // plural and description are the catalog's (a ship has no short form: it is the name).
    let set = DISTINCT_SET
        .replace(
            "[buildings.shipyard]\nname = \"Shipyard\"",
            "[buildings.shipyard]\nname = \"Shipyard\"\norder = 5",
        )
        .replace(
            "[buildings.refinery]\nname = \"Refinery\"",
            "[buildings.refinery]\nname = \"Refinery\"\norder = 5",
        )
        .replace(
            "[ships.cargo_vessel]\nname = \"Cargo Vessel\"",
            "[ships.cargo_vessel]\nname = \"Cargo Vessel\"\nplural = \"Cargo Vessels\"\ndescription = \"Hauls cargo.\"",
        );
    assert_ne!(set, DISTINCT_SET);
    let (got, _) = answer(&write_set("rules-view-order", &set));
    let ids: Vec<_> = got["buildings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["refinery", "shipyard", "drill"]);
    assert_eq!(
        got["ships"][0]["names"],
        json!({"name": "Cargo Vessel", "plural": "Cargo Vessels", "short": "Cargo Vessel",
            "description": "Hauls cargo.", "order": null})
    );
}

/// Every viewed number distinct (dev-qa's P4.1r ready test): in v0 several fields share a value
/// (homeworld drills and refineries are both 1; the refinery's and the cargo vessel's scores
/// are both 150; ore and ingots both score per 10 t), so swapping such a pair in the mapping
/// gives the same answer for v0. Here every pair differs. Builds are whole hours with a rate
/// divisible by the recipe, as validation requires (D-025).
const DISTINCT_SET: &str = r#"
version = 7
name = "qa-distinct"

[planet]
slots = 9

[homeworld]
buildings = { drill = 2, refinery = 3 }
stocks = { iron_ore = "2,000,000,013 g", iron_ingot = "1,500,000,014 g" }

[scoring]
planet = 1_033

[worldgen]
planets_per_expected_player = 20
cube_size = "1,000 u"
min_planet_spacing = "10 u"
homeworld_min_spacing = "150 u"
homeworld_neighbor_radius = "100 u"
homeworld_min_neighbors = 5

[resources.iron_ore]
name = "Iron ore"
planet_cap = "10,000,000,011 g"
score = { points = 6, per = "10,000,039 g" }

[resources.iron_ingot]
name = "Iron ingots"
planet_cap = "5,000,000,012 g"
score = { points = 10, per = "20,000,040 g" }

[buildings.drill]
name = "Drill"
cost = { iron_ingot = "150,000,012 g" }
build_time = "10,800,000 ms"
demolition_time = "3,600,017 ms"
score = 134
extractor = { extracts = "10,000,018 g/h of iron_ore" }

[buildings.refinery]
name = "Refinery"
cost = { iron_ingot = "250,000,060 g" }
build_time = "18,000,000 ms"
demolition_time = "3,600,021 ms"
score = 135
converter = { recipe = "1 iron_ore -> 4 iron_ingot", speed = "8,000,022 g/h of iron_ore" }

[buildings.shipyard]
name = "Shipyard"
cost = { iron_ingot = "1,200,000,100 g" }
build_time = "46,800,000 ms"
demolition_time = "7,200,025 ms"
score = 536
shipyard = { parallel_builds = 5 }

[ships.colony_ship]
name = "Colony Ship"
cost = { iron_ingot = "800,000,036 g" }
build_time = "39,600,000 ms"
speed = "10.028 u/h"
score = 437
colonizes = true

[ships.cargo_vessel]
name = "Cargo Vessel"
cost = { iron_ingot = "300,000,036 g" }
build_time = "25,200,000 ms"
speed = "15.031 u/h"
cargo_capacity = "500,000,032 g"
score = 138
"#;

/// R1-1 on #104: a catalog whose converter output leaves 64 bits (validation refuses one, so this
/// one skips it) is a typed refusal naming the building, never a panic.
#[test]
fn an_unshowable_converter_is_refused_not_a_panic() {
    let mut loaded = voidforge_rules::load(&rules_dir().join("v0")).unwrap();
    let refinery = loaded
        .catalog
        .buildings
        .values_mut()
        .find(|b| matches!(b.role, voidforge_rules::catalog::Role::Converter { .. }))
        .unwrap();
    if let voidforge_rules::catalog::Role::Converter {
        b, intake_g_per_h, ..
    } = &mut refinery.role
    {
        *b = 1_000_000_000;
        *intake_g_per_h = 1_000_000_000_000;
    }
    let e = voidforge_server::rules_view::body(&loaded.catalog, &loaded.hash).unwrap_err();
    assert!(
        e.to_string().contains("building refinery's output rate"),
        "{e}"
    );
}

/// The web's `/catalog` tests read test_extra's `/rules` from a fixture, since the web may not
/// depend on the rules crate (check_web_deps.py). This keeps that fixture the server's answer
/// byte for byte; `VOIDFORGE_BLESS=1` rewrites it (slice 73 PR 3).
#[test]
fn the_webs_test_extra_fixture_is_the_servers_answer() {
    let loaded = voidforge_rules::load(&rules_dir().join("test_extra")).unwrap();
    let body = voidforge_server::rules_view::body(&loaded.catalog, &loaded.hash).unwrap();
    let pretty = format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::from_slice::<Value>(&body).unwrap()).unwrap()
    );
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../voidforge-web/tests/fixtures/rules_test_extra.json");
    if std::env::var_os("VOIDFORGE_BLESS").is_some() {
        std::fs::write(&fixture, &pretty).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&fixture).unwrap_or_default(),
        pretty,
        "rerun with VOIDFORGE_BLESS=1 to rewrite {}",
        fixture.display()
    );
}
