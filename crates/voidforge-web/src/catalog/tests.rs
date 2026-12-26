//! The catalog's phrases on Rules v0 (the pages' wording before the catalog, byte for byte, but
//! §10.4) and on phase4-ux §10's worked set: v0 plus steel and a Hauler.

use serde_json::{Value, json};

use super::*;

fn v0_json() -> Value {
    serde_json::from_str(include_str!("../../tests/fixtures/rules_v0.json")).unwrap()
}

fn catalog(v: Value) -> Catalog {
    Catalog::new(serde_json::from_value(v).expect("a rules view"))
}

fn v0() -> Catalog {
    catalog(v0_json())
}

fn names(name: &str, plural: &str, short: &str, order: i64) -> Value {
    json!({"name": name, "plural": plural, "short": short, "description": "", "order": order})
}

/// §10's worked set: steel, a Hauler that costs ingots and steel and holds 2,000 t, and a
/// Foundry whose cost is two resources.
fn worked() -> Catalog {
    let mut v = v0_json();
    v["resources"].as_array_mut().unwrap().push(json!({
        "id": "steel", "names": names("Steel", "Steel", "steel", 30),
        "cap_g": 1_000_000_000, "score": {"points": 1, "per_g": 10_000_000}
    }));
    v["buildings"].as_array_mut().unwrap().push(json!({
        "id": "foundry", "names": names("Foundry", "Foundries", "Foundry", 40),
        "cost": {"iron_ingot": 100_000_000, "steel": 20_000_000},
        "build_time_ms": 14_400_000, "demolition_time_ms": 3_600_000, "score": 10,
        "role": {"kind": "converter", "input": "iron_ingot", "a": 1, "output": "steel", "b": 1,
            "intake_g_per_h": 1_000_000, "output_g_per_h": 1_000_000}
    }));
    v["ships"].as_array_mut().unwrap().push(json!({
        "id": "hauler", "names": names("Hauler", "Haulers", "Hauler", 30),
        "cost": {"iron_ingot": 900_000_000, "steel": 50_000_000}, "build_time_ms": 28_800_000,
        "speed_du_per_h": 8_000, "cargo_capacity_g": 2_000_000_000_i64, "colonizes": false,
        "score": 300
    }));
    catalog(v)
}

fn id<T: TryFrom<String, Error = String>>(s: &str) -> T {
    T::try_from(s.to_owned()).unwrap()
}

fn ts(s: &str) -> Timestamp {
    serde_json::from_value(json!(s)).unwrap()
}

fn part(delivered: i64, cost: i64, rate: i64) -> Part {
    Part {
        delivered_g: delivered,
        cost_g: cost,
        rate_g_per_h: rate,
    }
}

#[test]
fn articles_and_lists() {
    assert_eq!(with_article("Ore Barge"), "an Ore Barge");
    assert_eq!(with_article("Colony Ship"), "a Colony Ship");
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    assert_eq!(and_list(&s(&[])), "");
    assert_eq!(and_list(&s(&["X"])), "X");
    assert_eq!(and_list(&s(&["X", "Y"])), "X and Y");
    assert_eq!(or_list(&s(&["X", "Y", "Z"])), "X, Y or Z");
    assert_eq!(
        (raised("ingots"), lowered("Iron ore")),
        ("Ingots".to_owned(), "iron ore".to_owned())
    );
}

#[test]
fn v0_names_and_counts() {
    let c = v0();
    assert_eq!(c.resource_name(&id("iron_ore")), "Iron ore");
    assert_eq!(c.short(&id("iron_ingot")), "ingots");
    assert_eq!(c.building_name(&id("drill")), "Drill");
    assert_eq!(c.ship_count(1, &id("colony_ship")), "1 Colony Ship");
    assert_eq!(c.ship_count(2, &id("cargo_vessel")), "2 Cargo Vessels");
    // An id the rules don't hold reads as itself.
    assert_eq!(c.ship_name(&id("hauler")), "hauler");
    assert_eq!(c.one_resource().map(ResourceId::as_str), Some("iron_ingot"));
    assert_eq!(worked().one_resource(), None);
}

#[test]
fn v0_costs_read_as_before() {
    let c = v0();
    let b = |t: &str| c.building(&id(t)).unwrap().clone();
    let (drill, refinery) = (b("drill"), b("refinery"));
    assert_eq!(
        c.cost_over(&drill.cost, drill.build_time_ms, true, true),
        "150.0 t of ingots over 3 h (50.0 t/h)"
    );
    assert_eq!(
        c.cost_over(&refinery.cost, refinery.build_time_ms, false, true),
        "250.0 t over 4 h (62.5 t/h)"
    );
    let colony = c.ship(&id("colony_ship")).unwrap();
    assert_eq!(
        c.cost_over(&colony.cost, colony.build_time_ms, false, false),
        "800.0 t over 10 h"
    );
    assert_eq!(c.role_words(&drill.role), "mines 10.0 t of ore per hour");
    assert_eq!(
        c.role_words(&refinery.role),
        "turns 8.0 t of ore into 16.0 t of ingots per hour"
    );
    assert_eq!(
        c.role_words(&b("shipyard").role),
        "builds up to 3 ships at once"
    );
}

#[test]
fn worked_costs_name_their_resources() {
    let c = worked();
    let foundry = c.building(&id("foundry")).unwrap();
    assert_eq!(
        c.cost_over(&foundry.cost, foundry.build_time_ms, true, true),
        "100.0 t of ingots and 20.0 t of steel over 4 h (25.0 and 5.0 t/h)"
    );
    let drill = c.building(&id("drill")).unwrap();
    assert_eq!(
        c.cost_over(&drill.cost, drill.build_time_ms, false, true),
        "150.0 t of ingots over 3 h (50.0 t/h)"
    );
    let hauler = c.ship(&id("hauler")).unwrap();
    assert_eq!(
        c.cost_over(&hauler.cost, hauler.build_time_ms, false, false),
        "900.0 t of ingots and 50.0 t of steel over 8 h"
    );
    let ids: Vec<_> = c
        .building_cost_resources()
        .iter()
        .map(|r| r.as_str())
        .collect();
    assert_eq!(ids, ["iron_ingot", "steel"]);
}

#[test]
fn progress_in_both_modes() {
    let as_of = ts("2026-01-01T00:00:00.000Z");
    let eta = ts("2026-01-01T00:00:03.000Z");
    let v0 = v0();
    let one = [(id("iron_ingot"), part(63_000_000, 150_000_000, 50_000_000))].into();
    assert_eq!(
        v0.progress(&one, Some(&eta), &as_of),
        format!(
            "42% (63.0 of 150.0 t), +50.0 t/h, done at {}",
            format::at(&eta, &as_of)
        )
    );
    assert_eq!(
        v0.progress(&one, None, &as_of),
        "42% (63.0 of 150.0 t), waiting for ingots"
    );
    let w = worked();
    let two = [
        (id("steel"), part(8_400_000, 20_000_000, 5_000_000)),
        (id("iron_ingot"), part(63_000_000, 150_000_000, 25_000_000)),
    ]
    .into();
    assert_eq!(
        w.progress(&two, Some(&eta), &as_of),
        format!(
            "42% (63.0 of 150.0 t of ingots, +25.0 t/h; 8.4 of 20.0 t of steel, +5.0 t/h), done at {}",
            format::at(&eta, &as_of)
        )
    );
    // The least part decides; a part that has arrived reads done; waiting names what's owed.
    let arrived = [
        (id("iron_ingot"), part(150_000_000, 150_000_000, 0)),
        (id("steel"), part(2_000_000, 20_000_000, 0)),
    ]
    .into();
    assert_eq!(
        w.progress(&arrived, None, &as_of),
        "10% (150.0 of 150.0 t of ingots, done; 2.0 of 20.0 t of steel), waiting for steel"
    );
}

#[test]
fn v0_flows_with_section_10_4() {
    use FlowStatus::{Halted, Running, Throttled};
    let c = v0();
    let b = |t: &str| Flow::Building(id(t));
    let ingots = vec![id::<ResourceId>("iron_ingot")];
    for (of, status, s) in [
        (b("drill"), Running, "running"),
        (b("drill"), Throttled, "slowed: storage for ore is full"),
        (b("drill"), Halted, "halted: storage for ore is full"),
        (b("refinery"), Running, "running"),
        (
            b("refinery"),
            Throttled,
            "slowed: short of ore, or storage for ingots is full",
        ),
        (
            b("refinery"),
            Halted,
            "halted: no ore, or storage for ingots is full",
        ),
        (b("shipyard"), Throttled, "slowed: short of ingots"),
        (Flow::Shipyard(ingots.clone()), Running, "running"),
        (
            Flow::Shipyard(ingots.clone()),
            Throttled,
            "slowed: short of ingots",
        ),
        (Flow::Shipyard(ingots.clone()), Halted, "halted: no ingots"),
        (Flow::Receiving(ingots.clone()), Running, "receiving ingots"),
        (
            Flow::Receiving(ingots.clone()),
            Throttled,
            "slowed: short of ingots",
        ),
        (Flow::Receiving(ingots), Halted, "halted: no ingots"),
    ] {
        assert_eq!(c.flow(status, &of), s, "{of:?} {status:?}");
    }
    let w = worked();
    let both = vec![id::<ResourceId>("steel"), id("iron_ingot")];
    assert_eq!(
        w.flow(Running, &Flow::Receiving(both.clone())),
        "receiving ingots and steel"
    );
    assert_eq!(
        w.flow(Halted, &Flow::Receiving(both)),
        "halted: no ingots or steel"
    );
}

#[test]
fn capability_phrases() {
    let c = v0();
    assert_eq!(
        c.mission_hint(),
        "Colonize needs a Colony Ship and an unowned planet. Transport needs a Cargo Vessel and one of your planets. Move goes anywhere."
    );
    assert_eq!(c.carriers_list("and"), "Cargo Vessels");
    assert_eq!(c.a_shipyard(), "a Shipyard");
    assert_eq!(c.sole_shipyard(), Some("Shipyard"));
    let w = worked();
    assert_eq!(
        w.mission_hint(),
        "Colonize needs a Colony Ship and an unowned planet. Transport needs a Cargo Vessel or a Hauler and one of your planets. Move goes anywhere."
    );
    assert_eq!(w.carriers_list("and"), "Cargo Vessels and Haulers");
    assert_eq!(w.carriers_list("or"), "Cargo Vessels or Haulers");
}

#[test]
fn the_starting_economy_reads_as_before_on_v0() {
    let c = v0();
    assert_eq!(
        c.welcome(7),
        "Welcome. Planet #7 is your homeworld: a Drill mines iron ore and a Refinery turns it into ingots. Build more, then a Shipyard to make ships."
    );
    assert_eq!(c.landing_start(), crate::pages::LANDING_START);
    let w = worked();
    assert!(
        w.landing_start()
            .contains("Spend the ingots and steel on more buildings and a Shipyard, then send Colony Ships to claim new planets, with Cargo Vessels or Haulers to supply them"),
        "{}",
        w.landing_start()
    );
    let mut bare = v0_json();
    bare["homeworld"]["buildings"] = json!({});
    assert_eq!(
        catalog(bare).welcome(7),
        "Welcome. Planet #7 is your homeworld. Build on it, then a Shipyard to make ships."
    );
    let mut two = v0_json();
    two["homeworld"]["buildings"] = json!({"drill": 2, "refinery": 1});
    two["buildings"][0]["names"]["plural"] = json!("Drills");
    assert!(
        catalog(two)
            .welcome(7)
            .contains("2 Drills mine iron ore and a Refinery turns it into ingots"),
    );
}

#[test]
fn progress_floors_its_percent_and_never_invents_an_eta() {
    let c = v0();
    let as_of = ts("2026-10-20T18:04:12.000Z");
    let eta = ts("2026-10-20T18:04:15.000Z");
    let one = |d, cost, r| [(id::<ResourceId>("iron_ingot"), part(d, cost, r))].into();
    assert_eq!(
        c.progress(
            &one(63_000_000, 150_000_000, 50_000_000),
            Some(&eta),
            &as_of
        ),
        "42% (63.0 of 150.0 t), +50.0 t/h, done at 18:04:15 UTC (in 3 s)"
    );
    assert_eq!(
        c.progress(
            &one(149_999_999, 150_000_000, 50_000_000),
            Some(&eta),
            &as_of
        ),
        "99% (149.9 of 150.0 t), +50.0 t/h, done at 18:04:15 UTC (in 3 s)"
    );
    assert_eq!(
        c.progress(&one(150_000_000, 150_000_000, 0), Some(&as_of), &as_of),
        "100% (150.0 of 150.0 t), 0 t/h, done at 18:04:12 UTC"
    );
    assert_eq!(
        c.progress(&one(0, 150_000_000, 0), None, &as_of),
        "0% (0 of 150.0 t), waiting for ingots"
    );
    assert_eq!(
        c.progress(&one(i64::MAX, i64::MAX, 0), None, &as_of)
            .get(..4),
        Some("100%")
    );
    assert_eq!(
        c.progress(&one(5, 0, 0), None, &as_of).get(..4),
        Some("100%")
    );
}
