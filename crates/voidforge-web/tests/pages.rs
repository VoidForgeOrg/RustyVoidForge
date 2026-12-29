//! The game's pages by effect through the router against the API stand-in (P4.3, D-060): Planet
//! (phase4-ux §4.2), Fleets (§4.3), Universe (§4.4) and Leaderboard (§4.5), their edge states
//! (§4.6) and their errors (§4.2, §4.4, §5.5, §6).
//!
//! Each page has an HTML snapshot (`tests/snapshots/`), and **beside every snapshot a by-effect
//! assertion** of what it must show and which reads it made (T4), so a wrong first render can't
//! be blessed by the snapshot alone. Snapshots are broken before block tags to read as diffs.

use crate::common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::{Browser, PLAYER, Reply, World, player_view, rules_view, worked_rules};
use serde_json::{Value, json};

/// Another player.
const OTHER: &str = "01928c5e-7a3b-7c2d-9e4f-5a6b7c8d9e0f";
const AS_OF: &str = "2026-10-20T18:04:12.000Z";

async fn logged_in(w: &World) -> Browser {
    let mut b = w.browser();
    assert_eq!(b.login().await.status, 303);
    b
}

/// The tags a snapshot breaks its line before.
const BREAK_BEFORE: [&str; 23] = [
    "<head",
    "<title",
    "<body",
    "<nav",
    "<p>",
    "<p ",
    "<form",
    "<hr",
    "<h1",
    "<h2",
    "<h3",
    "<table",
    "<thead",
    "<tbody",
    "<tr",
    "</table",
    "<ul",
    "<li",
    "</ul",
    "<section",
    "</section",
    "<input",
    "<select",
];

/// The page with each form key replaced by `[key]` (a fresh random value every render), broken
/// before block tags.
/// Rules v0's catalog, as the web reads `/rules`.
fn v0_catalog() -> voidforge_web::catalog::Catalog {
    voidforge_web::catalog::Catalog::new(serde_json::from_value(rules_view("v0")).unwrap())
}

fn pretty(html: &str) -> String {
    let marker = r#"name="key" value=""#;
    let mut redacted = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(marker) {
        let after = &rest[i + marker.len()..];
        let end = after.find('"').unwrap_or(0);
        redacted.push_str(&rest[..i + marker.len()]);
        redacted.push_str("[key]");
        rest = &after[end..];
    }
    redacted.push_str(rest);
    let html = redacted.as_str();
    let mut out = String::with_capacity(html.len() + html.len() / 16);
    for (i, c) in html.char_indices() {
        if i > 0 && BREAK_BEFORE.iter().any(|t| html[i..].starts_with(t)) {
            out.push('\n');
        }
        out.push(c);
    }
    out
}

/// The requests made since `from`, as (path and query, authenticated), sorted: concurrent reads
/// arrive in any order.
fn reads_since(w: &World, from: usize) -> Vec<(String, bool)> {
    let mut r: Vec<_> = w.api.requests.lock().unwrap()[from..]
        .iter()
        .map(|r| (r.uri.clone(), r.authorization.is_some()))
        .collect();
    r.sort();
    r
}

fn count(w: &World) -> usize {
    w.api.requests.lock().unwrap().len()
}

fn reads(paths: &[&str]) -> Vec<(String, bool)> {
    let mut r: Vec<_> = paths
        .iter()
        .map(|p| ((*p).to_owned(), *p != "/rules"))
        .collect();
    r.sort();
    r
}

fn has(body: &str, want: &str) {
    assert!(
        body.contains(want),
        "missing {want:?} in:\n{}",
        pretty(body)
    );
}

fn lacks(body: &str, unwanted: &str) {
    assert!(
        !body.contains(unwanted),
        "unexpected {unwanted:?} in:\n{}",
        pretty(body)
    );
}

/// P4.4: the page's forms, in order, by the action each posts; besides them only Log out's. Each
/// posts to `/act` with the page's one key (T1) and returns to the page.
fn forms_are(body: &str, here: &str, actions: &[&str]) {
    let marker = r#"name="action" value=""#;
    let found: Vec<&str> = body
        .match_indices(marker)
        .map(|(i, _)| {
            let rest = &body[i + marker.len()..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    assert_eq!(found, actions, "{}", pretty(body));
    assert_eq!(
        body.matches("<form").count(),
        actions.len() + 1,
        "{}",
        pretty(body)
    );
    assert_eq!(
        body.matches(r#"<form method="post" action="/act">"#)
            .count(),
        actions.len()
    );
    let keys: Vec<&str> = body
        .match_indices(r#"name="key" value=""#)
        .map(|(i, _)| &body[i + 18..i + 18 + 22])
        .collect();
    assert_eq!(keys.len(), actions.len());
    assert!(keys.windows(2).all(|k| k[0] == k[1]), "one key per render");
    assert_eq!(
        body.matches(&format!(r#"name="return_to" value="{here}""#))
            .count(),
        actions.len()
    );
    // No key ever rides in a link (§5.4, dev-design's note 1).
    lacks(body, "key=");
}

fn reply(w: &World, path: &str, body: &Value) {
    w.api.reply(path, Reply::json(StatusCode::OK, body));
}

fn stock(amount_g: i64, rate_g_per_h: i64, cap_g: i64) -> Value {
    json!({"amount_g": amount_g, "rate_g_per_h": rate_g_per_h, "cap_g": cap_g})
}

/// The server's own route snapshot of a homeworld (`planet_view_alice_home.json`), as planet 7,
/// owned by `owner`.
fn planet_home(owner: Option<&str>) -> Value {
    let mut p: Value =
        serde_json::from_str(include_str!("fixtures/planet_view_alice_home.json")).unwrap();
    p["planet_id"] = json!(7);
    p["owner"] = json!(owner);
    p
}

fn planet(id: u64, owner: Option<&str>, buildings: Value, builds: Value, roster: Value) -> Value {
    json!({
        "planet_id": id, "owner": owner, "as_of": AS_OF,
        "valid_until": "2026-10-20T18:04:15.000Z",
        "stocks": {
            "iron_ore": stock(1_234_567_890, 2_000_000, 10_000_000_000_i64),
            "iron_ingot": stock(5_000_000_000_i64, 0, 5_000_000_000_i64),
        },
        "buildings": buildings, "position": {"x": 150_000, "y": -20_500, "z": 999_999},
        "slots": 8, "ship_builds": builds, "roster": roster,
    })
}

fn fleets_view(fleets: Value, valid_until: Option<&str>) -> Value {
    json!({"as_of": AS_OF, "valid_until": valid_until, "fleets": fleets})
}

/// A view's cargo: the nonzero amounts only, as the server lists them (D-092).
fn cargo(ore: i64, ingots: i64) -> Value {
    let mut c = serde_json::Map::new();
    if ore != 0 {
        c.insert("iron_ore".to_owned(), json!(ore));
    }
    if ingots != 0 {
        c.insert("iron_ingot".to_owned(), json!(ingots));
    }
    Value::Object(c)
}

fn stationed(id: u64, at: u64, ships: Value, ore: i64, ingots: i64, capacity: i64) -> Value {
    json!({
        "state": "stationed", "fleet_id": id, "ships": ships,
        "cargo": cargo(ore, ingots),
        "capacity_g": capacity, "speed_du_per_h": 10_000, "at_planet_id": at,
    })
}

fn ships(list: &[(u64, &str)]) -> Value {
    Value::Array(
        list.iter()
            .map(|(id, t)| json!({"ship_id": id, "ship_type": t}))
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// Planet (§4.2)

/// phase4-ux §10 on the worked set: every cost and progress amount names its resources, the
/// Storage rows and cargo inputs are the catalog's resources in order (one input a line from
/// three), and the capability phrases list the Hauler.
#[tokio::test]
async fn a_planet_with_the_worked_set_names_every_resource() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &worked_rules());
    let eta = "2026-10-20T18:10:00.000Z";
    let mut p = planet(
        7,
        Some(PLAYER),
        json!([
            {"state": "operational", "id": 2, "type": "foundry", "status": "throttled"},
            {"state": "operational", "id": 15, "type": "shipyard", "status": "running"},
            {"state": "under_construction", "id": 17, "type": "foundry", "status": "running",
             "parts": {
                 "steel": {"delivered_g": 8_400_000, "cost_g": 20_000_000, "rate_g_per_h": 5_000_000},
                 "iron_ingot": {"delivered_g": 63_000_000, "cost_g": 100_000_000, "rate_g_per_h": 25_000_000},
             }, "eta": eta},
        ]),
        json!([{
            "id": 20, "shipyard_id": 15, "ship_type": "hauler", "state": "active", "status": "running",
            "parts": {
                "iron_ingot": {"delivered_g": 900_000_000, "cost_g": 900_000_000, "rate_g_per_h": 0},
                "steel": {"delivered_g": 2_000_000, "cost_g": 50_000_000, "rate_g_per_h": 0},
            }, "eta": null,
        }]),
        json!([
            {"ship_id": 31, "ship_type": "hauler", "owner": PLAYER},
            {"ship_id": 30, "ship_type": "cargo_vessel", "owner": PLAYER},
        ]),
    );
    p["stocks"]["steel"] = stock(50_000_000, -2_000_000, 1_000_000_000);
    reply(&w, "/planets/7", &p);
    let here = json!({
        "state": "stationed", "fleet_id": 21,
        "ships": ships(&[(40, "hauler"), (41, "cargo_vessel")]),
        "cargo": {"iron_ore": 250_000_000, "iron_ingot": 500_000_000, "steel": 40_000_000},
        "capacity_g": 2_500_000_000_i64, "speed_du_per_h": 8_000, "at_planet_id": 7,
    });
    let away = stationed(22, 9, ships(&[(42, "hauler")]), 0, 0, 2_000_000_000);
    reply(
        &w,
        "/players/me/fleets",
        &fleets_view(json!([here, away]), None),
    );
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 200, "{}", page.body);
    let body = &page.body;
    for want in [
        r#"<th scope="row">Steel</th>"#,
        "Foundry #2</th><td>slowed: short of ingots, or storage for steel is full",
        "42% (63.0 of 100.0 t of ingots, +25.0 t/h; 8.4 of 20.0 t of steel, +5.0 t/h), done at",
        "4% (900.0 of 900.0 t of ingots, done; 2.0 of 50.0 t of steel), waiting for steel",
        "100.0 t of ingots and 20.0 t of steel over 4 h (25.0 and 5.0 t/h)",
        "900.0 t of ingots and 50.0 t of steel over 8 h",
        "In storage: 5,000.0 t of ingots (0 t/h), 50.0 t of steel (−2.0 t/h).",
        r#"name="cargo_steel""#,
        "Transport needs a Cargo Vessel or a Hauler and one of your planets.",
        "its Cargo Vessels and Haulers",
        "1 Cargo Vessel",
        "1 Hauler",
        "250.0 t of ore, 500.0 t of ingots, 40.0 t of steel",
        "Fleet #22 at Planet #9 (1 Hauler)",
    ] {
        has(body, want);
    }
    insta::assert_snapshot!("planet_worked_set", pretty(body));
}

/// A status names what an item still waits on (QA's copy note on #105): a Hauler build with all
/// its ingots and none of its steel, halted, reads "halted: no steel", never "no ingots or steel"
/// beside "ingots, done"; so does its Shipyard's row, and a construction owed only steel.
#[tokio::test]
async fn a_halted_status_names_only_the_parts_still_owed() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &worked_rules());
    let p = planet(
        7,
        Some(PLAYER),
        json!([
            {"state": "operational", "id": 15, "type": "shipyard", "status": "halted"},
            {"state": "under_construction", "id": 17, "type": "foundry", "status": "halted",
             "parts": {
                 "steel": {"delivered_g": 0, "cost_g": 20_000_000, "rate_g_per_h": 0},
                 "iron_ingot": {"delivered_g": 100_000_000, "cost_g": 100_000_000, "rate_g_per_h": 0},
             }, "eta": null},
        ]),
        json!([{
            "id": 20, "shipyard_id": 15, "ship_type": "hauler", "state": "active", "status": "halted",
            "parts": {
                "iron_ingot": {"delivered_g": 900_000_000, "cost_g": 900_000_000, "rate_g_per_h": 0},
                "steel": {"delivered_g": 0, "cost_g": 50_000_000, "rate_g_per_h": 0},
            }, "eta": null,
        }]),
        json!([]),
    );
    reply(&w, "/planets/7", &p);
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 200, "{}", page.body);
    let body = &page.body;
    for want in [
        "Shipyard #15</th><td>halted: no steel</td>",
        "0 of 50.0 t of steel), waiting for steel; halted: no steel</td>",
        "0 of 20.0 t of steel), waiting for steel; halted: no steel</td>",
    ] {
        has(body, want);
    }
    assert!(!body.contains("no ingots or steel"), "{body}");
}

#[tokio::test]
async fn your_homeworld_from_the_server_s_own_view() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(&w, "/planets/7", &planet_home(Some(PLAYER)));
    let here = stationed(
        21,
        7,
        ships(&[(31, "cargo_vessel"), (30, "cargo_vessel")]),
        0,
        500_000_000,
        1_000_000_000,
    );
    let away = stationed(22, 9, ships(&[(40, "colony_ship")]), 0, 0, 0);
    reply(
        &w,
        "/players/me/fleets",
        &fleets_view(json!([away, here]), Some("2025-10-09T09:00:00.000Z")),
    );
    let from = count(&w);
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 200, "{}", page.body);
    // All four reads, once each; `/rules` without the token (T1).
    assert_eq!(
        reads_since(&w, from),
        reads(&["/planets/7", "/players/me", "/players/me/fleets", "/rules"])
    );
    let body = &page.body;
    has(body, "<h1>Planet #7</h1>");
    has(
        body,
        "Owner: you (homeworld) · Position (0.0, 0.0, 0.0) · Slots: 3 of 8 used",
    );
    has(
        body,
        r#"<a href="/universe?around=7">Look around this planet</a>"#,
    );
    // The earliest valid_until of the two views shown (§2): the fleets', not the planet's.
    has(
        body,
        "As of 08:53:20 UTC. These values hold until 09:00:00 UTC, unless another player's fleet arrives. <a href=\"/planets/7\">Refresh</a>",
    );
    has(
        body,
        r#"<th scope="row">Iron ore</th><td>2,000.0 t of 10,000.0 t</td><td>+2.0 t/h</td>"#,
    );
    has(
        body,
        r#"<th scope="row">Iron ingots</th><td>1,500.0 t of 5,000.0 t</td><td>−34.0 t/h</td>"#,
    );
    has(body, r#"<th scope="row">Drill #2</th><td>running</td>"#);
    has(body, r#"<th scope="row">Refinery #3</th><td>running</td>"#);
    has(
        body,
        r#"<th scope="row">Drill #8</th><td>under construction: 0% (0 of 150.0 t), +50.0 t/h, done at 11:53:20 UTC (in 3 h)</td>"#,
    );
    has(
        body,
        r##"Fleet #21: 2 Cargo Vessels, carrying 500.0 t of ingots. <a href="/fleets#fleet-21">Manage on the Fleets page</a>"##,
    );
    // Fleet 22 is elsewhere: not under "Your fleets here", only offered to send here.
    lacks(body, "Fleet #22:");
    lacks(body, "<h2>Shipyards</h2>");
    lacks(body, "<h2>Your ships here</h2>");
    // D3: on a planet page all four are links.
    has(
        body,
        r#"<a href="/">Home</a> · <a href="/fleets">Fleets</a> · <a href="/universe">Universe</a> · <a href="/leaderboard">Leaderboard</a>"#,
    );
    forms_are(body, "/planets/7", &["build_building", "send_fleet"]);
    has(
        body,
        r#"<option value="22">Fleet #22 at Planet #9 (1 Colony Ship)</option>"#,
    );
    has(
        body,
        r#"<td><a href="/planets/7/demolish/2">Demolish…</a></td>"#,
    );
    has(
        body,
        r#"<td><a href="/planets/7/cancel-construction/8">Cancel construction…</a></td>"#,
    );
    insta::assert_snapshot!("planet_owner", pretty(body));
}

#[tokio::test]
async fn every_building_and_build_state() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let eta = "2026-10-20T18:10:00.000Z";
    let buildings = json!([
        // First in the view, so its block is placed by the view's order, not appended after.
        {"state": "demolishing", "id": 19, "type": "shipyard", "demolition_ends_at": "2026-10-21T06:00:00.000Z"},
        {"state": "operational", "id": 2, "type": "drill", "status": "running"},
        {"state": "operational", "id": 3, "type": "refinery", "status": "throttled"},
        {"state": "operational", "id": 4, "type": "drill", "status": "halted"},
        {"state": "operational", "id": 5, "type": "refinery", "status": "halted"},
        {"state": "operational", "id": 15, "type": "shipyard", "status": "running"},
        // Idle: the server sends `halted` for a Shipyard with no builds (D-025; QA's F1).
        {"state": "operational", "id": 16, "type": "shipyard", "status": "halted"},
        {"state": "operational", "id": 13, "type": "drill"},
        {"state": "under_construction", "id": 17, "type": "shipyard", "status": "throttled",
         "parts": {"iron_ingot": {"delivered_g": 504_000_000, "cost_g": 1_200_000_000, "rate_g_per_h": 100_000_000}}, "eta": eta},
        {"state": "under_construction", "id": 18, "type": "refinery", "status": "halted",
         "parts": {"iron_ingot": {"delivered_g": 1, "cost_g": 250_000_000, "rate_g_per_h": 0}}, "eta": null},
        {"state": "demolishing", "id": 12, "type": "drill", "demolition_ends_at": "2026-10-20T18:05:00.000Z"},
    ]);
    let build = |id: u64,
                 yard: u64,
                 t: &str,
                 state: &str,
                 status: Option<&str>,
                 eta: Option<&str>| {
        let mut v = json!({
            "id": id, "shipyard_id": yard, "ship_type": t, "state": state,
            "parts": {"iron_ingot": {"delivered_g": 240_000_000, "cost_g": 800_000_000, "rate_g_per_h": 80_000_000}}, "eta": eta,
        });
        if let Some(s) = status {
            v["status"] = json!(s);
        }
        v
    };
    let builds = json!([
        build(20, 15, "colony_ship", "active", Some("running"), Some(eta)),
        build(21, 15, "cargo_vessel", "waiting", None, None),
        build(
            22,
            15,
            "cargo_vessel",
            "active",
            Some("throttled"),
            Some(eta)
        ),
        build(23, 15, "colony_ship", "waiting", None, None),
        // A demolishing Shipyard keeps its block while it has builds.
        build(24, 19, "cargo_vessel", "active", Some("halted"), None),
    ]);
    let roster = json!([
        {"ship_id": 33, "ship_type": "cargo_vessel", "owner": PLAYER},
        {"ship_id": 30, "ship_type": "cargo_vessel", "owner": PLAYER},
        {"ship_id": 31, "ship_type": "colony_ship", "owner": PLAYER},
    ]);
    reply(
        &w,
        "/planets/7",
        &planet(7, Some(PLAYER), buildings, builds, roster),
    );
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 200, "{}", page.body);
    let body = &page.body;
    has(body, "Slots: 11 of 8 used");
    for (row, state) in [
        ("Drill #2", "running"),
        (
            "Refinery #3",
            "slowed: short of ore, or storage for ingots is full",
        ),
        ("Drill #4", "halted: storage for ore is full"),
        (
            "Refinery #5",
            "halted: no ore, or storage for ingots is full",
        ),
        ("Shipyard #15", "running"),
        // QA's F1: no builds is idle, not short of ingots, whatever the status.
        ("Shipyard #16", "idle: no ships building"),
        // §4.6 E1: an operational building with no flow.
        ("Drill #13", "operational"),
        // E2: the status after the progress, only when it isn't running.
        (
            "Shipyard #17",
            "under construction: 42% (504.0 of 1,200.0 t), +100.0 t/h, done at 18:10:00 UTC (in 5 min 48 s); slowed: short of ingots",
        ),
        (
            "Refinery #18",
            "under construction: 0% (&lt; 0.1 of 250.0 t), waiting for ingots; halted: no ingots",
        ),
        (
            "Drill #12",
            "being demolished; the slot frees at 18:05:00 UTC (in 48 s)",
        ),
        (
            "Shipyard #19",
            "being demolished; the slot frees at 2026-10-21 06:00:00 UTC (in 11 h 55 min)",
        ),
    ] {
        has(
            body,
            &format!(r#"<th scope="row">{row}</th><td>{state}</td>"#),
        );
    }
    // A block per Shipyard operational or with builds, in view order; not #17 (neither).
    let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}"));
    assert!(at("<h3>Shipyard #19</h3>") < at("<h3>Shipyard #15</h3>"));
    assert!(at("<h3>Shipyard #15</h3>") < at("<h3>Shipyard #16</h3>"));
    lacks(body, "<h3>Shipyard #17</h3>");
    has(body, "<h3>Shipyard #16</h3><p>No ships building.</p>");
    for (build, ship, state) in [
        (
            20,
            "Colony Ship",
            "building: 30% (240.0 of 800.0 t), +80.0 t/h, done at 18:10:00 UTC (in 5 min 48 s)",
        ),
        (21, "Cargo Vessel", "waiting (1st in line)"),
        (
            22,
            "Cargo Vessel",
            "building: 30% (240.0 of 800.0 t), +80.0 t/h, done at 18:10:00 UTC (in 5 min 48 s); slowed: short of ingots",
        ),
        (23, "Colony Ship", "waiting (2nd in line)"),
        (
            24,
            "Cargo Vessel",
            "building: 30% (240.0 of 800.0 t), waiting for ingots; halted: no ingots",
        ),
    ] {
        has(
            body,
            &format!(r#"<th scope="row">build #{build}</th><td>{ship}</td><td>{state}</td>"#),
        );
    }
    // Your ships, grouped by type, ascending ID.
    has(
        body,
        concat!(
            r#"<p><label><input type="checkbox" name="ship" value="31"> Colony Ship #31 (carries nothing, 10.0 u/h)</label></p>"#,
            r#"<p><label><input type="checkbox" name="ship" value="30"> Cargo Vessel #30 (carries 500.0 t, 15.0 u/h)</label></p>"#,
            r#"<p><label><input type="checkbox" name="ship" value="33"> Cargo Vessel #33 (carries 500.0 t, 15.0 u/h)</label></p>"#,
        ),
    );
    lacks(body, "<h2>Your fleets here</h2>");
    forms_are(
        body,
        "/planets/7",
        &[
            "build_building",
            "queue_ship",
            "queue_ship",
            "assemble_fleet",
        ],
    );
    // Eleven buildings on eight slots: Build stays, disabled, with the line (§4.2).
    has(
        body,
        r#"<p>Every slot is taken: demolish or cancel a building to free one.</p><p><button type="submit" disabled>Build</button></p>"#,
    );
    // Queue forms only for the operational Shipyards, 15 and 16 (not 19, demolishing).
    has(
        body,
        r#"<input type="hidden" name="shipyard_id" value="15">"#,
    );
    has(
        body,
        r#"<input type="hidden" name="shipyard_id" value="16">"#,
    );
    lacks(body, r#"name="shipyard_id" value="19""#);
    // The Action column: Demolish on operational buildings, including the idle Shipyard; the
    // reason on the one with builds; nothing while demolishing.
    has(
        body,
        r#"<th scope="row">Shipyard #15</th><td>running</td><td>Cancel its ship builds first</td>"#,
    );
    has(
        body,
        r#"<td><a href="/planets/7/demolish/16">Demolish…</a></td>"#,
    );
    has(
        body,
        r#"<td><a href="/planets/7/cancel-construction/18">Cancel construction…</a></td>"#,
    );
    has(
        body,
        r#"<th scope="row">Drill #12</th><td>being demolished; the slot frees at 18:05:00 UTC (in 48 s)</td><td></td>"#,
    );
    has(
        body,
        r#"<td><a href="/planets/7/cancel-build/24">Cancel…</a></td>"#,
    );
    // Cargo fields on your planet, with the stock beside each (§5.3).
    has(body, r#"name="cargo_iron_ore""#);
    has(body, r#"name="cargo_iron_ingot""#);
    insta::assert_snapshot!("planet_every_state", pretty(body));
}

/// D-049: someone else's planet shows its public state and only the viewer's own ships.
#[tokio::test]
async fn someone_else_s_planet_and_an_unowned_empty_one() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let buildings =
        json!([{"state": "operational", "id": 2, "type": "shipyard", "status": "running"}]);
    let builds = json!([{
        "id": 20, "shipyard_id": 2, "ship_type": "colony_ship", "state": "active", "status": "running",
        "parts": {"iron_ingot": {"delivered_g": 0, "cost_g": 800_000_000, "rate_g_per_h": 80_000_000}}, "eta": "2026-10-20T18:14:12.000Z",
    }]);
    // The server sends only the viewer's ships; one of another player's would be left out too.
    let roster = json!([
        {"ship_id": 30, "ship_type": "cargo_vessel", "owner": PLAYER},
        {"ship_id": 31, "ship_type": "colony_ship", "owner": OTHER},
    ]);
    reply(
        &w,
        "/planets/4",
        &planet(4, Some(OTHER), buildings, builds, roster),
    );
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let page = b.get("/planets/4").await;
    assert_eq!(page.status, 200, "{}", page.body);
    let body = &page.body;
    has(
        body,
        &format!(r#"Owner: <span title="{OTHER}">player 7c8d9e0f</span> · Position"#),
    );
    lacks(body, "Owner: you");
    lacks(body, "(homeworld)");
    // The public queue, without buttons.
    has(
        body,
        r#"<th scope="row">build #20</th><td>Colony Ship</td>"#,
    );
    has(
        body,
        r#"<p><label><input type="checkbox" name="ship" value="30"> Cargo Vessel #30 (carries 500.0 t, 15.0 u/h)</label></p><p>A fleet carries"#,
    );
    lacks(body, "#31");
    // Your ship on their planet: Assemble without cargo, and no other action (§4.2).
    forms_are(body, "/planets/4", &["assemble_fleet"]);
    has(body, "<p>You can load cargo only at your own planets.</p>");
    lacks(body, r#"name="cargo_iron_ore""#);
    lacks(body, "Demolish…");
    lacks(body, "Cancel…");
    insta::assert_snapshot!("planet_non_owner", pretty(body));

    // The viewer's homeworld number owned by someone else isn't "(homeworld)": the line is
    // about the viewer's own planet.
    reply(
        &w,
        "/planets/7",
        &planet(7, Some(OTHER), json!([]), json!([]), json!([])),
    );
    let taken = b.get("/planets/7").await.body;
    has(&taken, "Owner: <span");
    lacks(&taken, "(homeworld)");

    let mut empty = planet(9, None, json!([]), json!([]), json!([]));
    empty["valid_until"] = Value::Null;
    empty["stocks"] = json!({"iron_ore": stock(0, 0, 10_000_000_000_i64), "iron_ingot": stock(99_999, 0, 5_000_000_000_i64)});
    reply(&w, "/planets/9", &empty);
    let page = b.get("/planets/9").await;
    let body = &page.body;
    has(
        body,
        "Owner: unowned · Position (150.0, −20.5, 999.9) · Slots: 0 of 8 used",
    );
    has(
        body,
        "As of 18:04:12 UTC. Nothing is scheduled to change these values, unless another player's fleet arrives.",
    );
    has(body, "<td>0 t of 10,000.0 t (empty)</td><td>0 t/h</td>");
    has(body, "<td>&lt; 0.1 t of 5,000.0 t</td>");
    has(body, "<h2>Buildings</h2><p>No buildings.</p>");
    for absent in [
        "<h2>Shipyards</h2>",
        "<h2>Your ships here</h2>",
        "<h2>Your fleets here</h2>",
    ] {
        lacks(body, absent);
    }
    insta::assert_snapshot!("planet_empty", pretty(body));
}

/// A stale view: times at or before `as_of` read without "in", never "in −3 s" or "in 0 s".
#[tokio::test]
async fn times_at_or_before_as_of_have_no_in() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let buildings = json!([
        {"state": "under_construction", "id": 17, "type": "drill", "status": "running",
         "parts": {"iron_ingot": {"delivered_g": 150_000_000, "cost_g": 150_000_000, "rate_g_per_h": 0}}, "eta": AS_OF},
        {"state": "demolishing", "id": 12, "type": "drill", "demolition_ends_at": "2026-10-20T18:04:09.000Z"},
    ]);
    reply(
        &w,
        "/planets/7",
        &planet(7, Some(PLAYER), buildings, json!([]), json!([])),
    );
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let body = b.get("/planets/7").await.body;
    has(
        &body,
        "under construction: 100% (150.0 of 150.0 t), 0 t/h, done at 18:04:12 UTC</td>",
    );
    has(
        &body,
        "being demolished; the slot frees at 18:04:09 UTC</td>",
    );
    lacks(&body, "(in ");
}

#[tokio::test]
async fn a_planet_number_the_web_can_t_use_is_refused_before_any_call() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    for path in [
        "/planets/abc",
        "/planets/-1",
        "/planets/+4",
        "/planets/1.5",
        "/planets/18446744073709551616",
        "/planets/%37",
    ] {
        let from = count(&w);
        let page = b.get(path).await;
        assert_eq!(page.status, 400, "{path}: {}", page.body);
        // No game call: only the public `/rules`, for the frame (R3).
        assert_eq!(
            reads_since(&w, from),
            reads(&["/rules"]),
            "{path} called the API"
        );
        has(
            &page.body,
            "<h1>No such planet</h1><p>That isn't a planet number. Planet numbers look like 12. (<code>invalid_query</code>)</p>",
        );
        has(
            &page.body,
            r#"<a href="/universe">Find a planet on the Universe page</a>"#,
        );
        if path == "/planets/abc" {
            insta::assert_snapshot!("planet_not_a_number", pretty(&page.body));
        }
    }
}

#[tokio::test]
async fn an_unknown_planet_is_its_own_page_at_404() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    w.api
        .reply("/planets/5", Reply::error(404, "unknown_planet"));
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let page = b.get("/planets/5").await;
    assert_eq!(page.status, 404, "{}", page.body);
    has(
        &page.body,
        "<h1>No such planet</h1><p>There's no planet #5. Check the number on the Universe page. (<code>unknown_planet</code>)</p>",
    );
    insta::assert_snapshot!("planet_unknown", pretty(&page.body));
}

/// The first failing read decides the page, `/players/me` first; each is §5.5's retry page with
/// the API's status, or the expired notice for a refused token.
#[tokio::test]
async fn a_failed_read_on_the_planet_page() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(&w, "/planets/7", &planet_home(Some(PLAYER)));
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    w.api
        .reply("/players/me/fleets", Reply::error(500, "internal"));
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 500, "{}", page.body);
    has(
        &page.body,
        "<h1>Couldn't load this page</h1><p>Something went wrong on the game server. Try again. (<code>internal</code>)</p><p><a href=\"/planets/7\">Try again</a></p>",
    );
    insta::assert_snapshot!("planet_retry", pretty(&page.body));

    // `/players/me` decides before the page's own failures.
    w.api.reply(
        "/players/me",
        Reply::error(503, "busy").header("retry-after", "4"),
    );
    w.api.reply("/planets/7", Reply::error(429, "rate_limited"));
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 503, "{}", page.body);
    has(
        &page.body,
        "The game is busy. Try again in 4 seconds. (<code>busy</code>)",
    );

    // A refused token ends the session, and the login returns here.
    w.api
        .reply("/players/me", Reply::error(401, "invalid_token"));
    let page = b.get("/planets/7").await;
    assert_eq!(page.status, 200, "{}", page.body);
    has(&page.body, "Your login has expired. Log in again.");
    has(
        &page.body,
        r#"<a href="/login?next=%2Fplanets%2F7">Log in</a>"#,
    );
    // The login ended: the old session is gone, and the page logged out.
    w.api
        .reply("/players/me", Reply::json(StatusCode::OK, &player_view(42)));
    let again = b.get("/planets/7").await;
    has(
        &again.body,
        r#"<a href="/login?next=%2Fplanets%2F7">Log in</a>"#,
    );
    lacks(&again.body, "Logged in as");
}

const RENEWED: &str = "<p><strong>Your session had ended; you're logged in again.</strong></p>";

/// §5.6 (carried by D-059, ruled by the lead): after an ended session, logging in again shows
/// the line on the next page, once; the flag is the web's own, never a URL's.
#[tokio::test]
async fn logging_in_again_after_an_ended_session_says_so_once() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    reply(&w, "/leaderboard", &board(json!([])));
    // A normal login shows nothing.
    lacks(&b.get("/").await.body, "Your session had ended");
    w.api
        .reply("/players/me", Reply::error(401, "invalid_token"));
    let ended = b.get("/fleets").await;
    has(&ended.body, "Your login has expired. Log in again.");
    w.api
        .reply("/players/me", Reply::json(StatusCode::OK, &player_view(42)));
    // The login link is the plain one: nothing in it carries the flag.
    has(&ended.body, r#"<a href="/login?next=%2Ffleets">Log in</a>"#);
    let callback = b.start_login("/login?next=%2Ffleets").await;
    let back = b.get(&callback).await;
    assert_eq!(
        (back.status, back.location.as_deref()),
        (303, Some("/fleets"))
    );
    let cookies = b.set_cookies.len();
    let first = b.get("/fleets").await;
    assert_eq!(first.status, 200, "{}", first.body);
    // Removing the notice saved the session, keeping its login's lifetime (keep_expiry), not
    // the anonymous 10 minutes.
    let set: Vec<String> = b.set_cookies[cookies..]
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let max_age: Option<u64> = set
        .first()
        .and_then(|c| c.split("max-age=").nth(1))
        .and_then(|v| v.split(';').next()?.trim().parse().ok());
    // The token's hour plus the 24 h grace, well past an anonymous session's 600 s.
    assert!(
        set.len() == 1 && max_age.is_some_and(|a| a > 24 * 3600),
        "{set:?}"
    );
    has(&first.body, &format!("<hr>{RENEWED}<h1>Your fleets</h1>"));
    // Exactly once: the next page, and every page after, doesn't have it.
    for path in ["/fleets", "/", "/leaderboard"] {
        lacks(&b.get(path).await.body, "Your session had ended");
    }
}

/// §5.6, review-r1's R1-1: the callback takes the renewing mark, so a second login in the same
/// session (a stale Log in link, another tab) doesn't show the line again.
#[tokio::test]
async fn a_second_login_after_the_renewal_doesn_t_say_it_again() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    w.api
        .reply("/players/me", Reply::error(401, "invalid_token"));
    has(
        &b.get("/fleets").await.body,
        "Your login has expired. Log in again.",
    );
    w.api
        .reply("/players/me", Reply::json(StatusCode::OK, &player_view(42)));
    let callback = b.start_login("/login?next=%2Ffleets").await;
    assert_eq!(b.get(&callback).await.status, 303);
    has(&b.get("/fleets").await.body, RENEWED);
    // Logged in, the same session logs in again: no line.
    let callback = b.start_login("/login?next=%2Ffleets").await;
    assert_eq!(b.get(&callback).await.status, 303);
    lacks(&b.get("/fleets").await.body, "Your session had ended");
}

#[tokio::test]
async fn a_url_can_t_ask_for_the_line() {
    let w = World::start().await;
    let mut b = w.browser();
    for login in [
        "/login?renew",
        "/login?renew=1&next=%2F",
        "/login?notice=true",
    ] {
        let callback = b.start_login(login).await;
        assert_eq!(b.get(&callback).await.status, 303);
        lacks(&b.get("/").await.body, "Your session had ended");
    }
}

/// T1: a page's reads run at once, so a slow API holds it for one read's time, not four.
#[tokio::test]
async fn a_page_s_reads_run_at_once() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let slow = |v: &Value| Reply::json(StatusCode::OK, v).delay(600);
    w.api.reply("/planets/7", slow(&planet_home(Some(PLAYER))));
    w.api
        .reply("/players/me/fleets", slow(&fleets_view(json!([]), None)));
    w.api.reply("/players/me", slow(&player_view(42)));
    *w.api.rules.lock().unwrap() = slow(&rules_view("v0"));
    let started = Instant::now();
    let page = b.get("/planets/7").await;
    let took = started.elapsed();
    assert_eq!(page.status, 200, "{}", page.body);
    // One after another would take 2.4 s.
    assert!(took < Duration::from_millis(1_200), "{took:?}");
}

// ---------------------------------------------------------------------------------------------
// Fleets (§4.3)

#[tokio::test]
async fn fleets_in_every_state_in_their_order() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let mut me = player_view(3450);
    me["planet_ids"] = json!([7, 9]);
    w.api.reply("/players/me", Reply::json(StatusCode::OK, &me));
    let in_transit = json!({
        "state": "in_transit", "fleet_id": 8, "ships": ships(&[(41, "colony_ship")]),
        "cargo": {}, "capacity_g": 0, "speed_du_per_h": 10_000,
        "origin_planet_id": 7, "target_planet_id": 12, "mission": "colonize",
        "departed_at": "2026-10-20T18:00:00.000Z", "arrives_at": "2026-10-20T18:20:00.000Z",
    });
    let returning = json!({
        "state": "returning", "fleet_id": 3, "ships": ships(&[(50, "cargo_vessel")]),
        "cargo": {"iron_ore": 250_000_000}, "capacity_g": 500_000_000,
        "speed_du_per_h": 15_000, "origin_planet_id": 7, "arrives_at": "2026-10-20T18:07:00.000Z",
    });
    let list = json!([
        returning,
        in_transit,
        // At your planet, with cargo: unload is P4.4's; disband says why it isn't offered.
        stationed(
            7,
            9,
            ships(&[
                (33, "cargo_vessel"),
                (30, "colony_ship"),
                (31, "cargo_vessel")
            ]),
            250_000_000,
            500_000_000,
            1_000_000_000
        ),
        // Not at your planet, with cargo: both lines.
        stationed(
            9,
            12,
            ships(&[(60, "cargo_vessel")]),
            0,
            100_000_000,
            500_000_000
        ),
        // No cargo, some capacity (§4.6 E6), and none.
        stationed(5, 7, ships(&[(61, "cargo_vessel")]), 0, 0, 500_000_000),
        stationed(6, 7, ships(&[(62, "colony_ship")]), 0, 0, 0),
    ]);
    reply(
        &w,
        "/players/me/fleets",
        &fleets_view(list, Some("2026-10-20T18:07:00.000Z")),
    );
    let from = count(&w);
    let page = b.get("/fleets").await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(
        reads_since(&w, from),
        reads(&["/players/me", "/players/me/fleets", "/rules"])
    );
    let body = &page.body;
    // Without the other-player clause (§2).
    has(
        body,
        r#"As of 18:04:12 UTC. These values hold until 18:07:00 UTC. <a href="/fleets">Refresh</a>"#,
    );
    // Stationed, in transit, returning; by ID within each.
    let order: Vec<usize> = [5, 6, 7, 9, 8, 3]
        .iter()
        .map(|id| {
            body.find(&format!(r#"<h2 id="fleet-{id}">"#))
                .unwrap_or_else(|| panic!("fleet {id}"))
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    for want in [
        r#"<h2 id="fleet-7">Fleet #7: stationed at <a href="/planets/9">Planet #9</a></h2>"#,
        "<p>Ships: 1 Colony Ship, 2 Cargo Vessels (#30, #31, #33)</p>",
        "<p>Cargo: 250.0 t of ore, 500.0 t of ingots (750.0 t of 1,000.0 t capacity) · Speed 10.0 u/h</p>",
        r#"<h2 id="fleet-8">Fleet #8: flying to <a href="/planets/12">Planet #12</a> (Colonize)</h2><p>Left <a href="/planets/7">Planet #7</a> at 18:00:00 UTC; arrives 18:20:00 UTC (in 15 min 48 s)</p>"#,
        "<p>Cargo: none · Speed 10.0 u/h</p>",
        r#"<h2 id="fleet-3">Fleet #3: returning to <a href="/planets/7">Planet #7</a></h2><p>Arrives back 18:07:00 UTC (in 2 min 48 s)</p>"#,
        "<p>Already turned back; it can't be recalled again.</p>",
        "<p>Cargo: none (500.0 t capacity) · Speed 10.0 u/h</p>",
    ] {
        has(body, want);
    }
    let section = |id: u64| {
        let start = body.find(&format!(r#"<h2 id="fleet-{id}">"#)).unwrap();
        &body[start..start + body[start..].find("</section>").unwrap()]
    };
    let move_line = "Move this fleet to one of your planets to unload its cargo.";
    let unload_line = "Unload the cargo before disbanding.";
    assert!(section(7).contains(unload_line) && !section(7).contains(move_line));
    assert!(section(9).contains(unload_line) && section(9).contains(move_line));
    for id in [5, 6, 8, 3] {
        assert!(
            !section(id).contains(unload_line) && !section(id).contains(move_line),
            "{id}"
        );
    }
    has(
        body,
        r#"<nav><p><strong>Voidforge</strong> <a href="/">Home</a> · Fleets · <a href="/universe">Universe</a>"#,
    );
    forms_are(
        body,
        "/fleets",
        &[
            "send_fleet",
            "disband_fleet",
            "send_fleet",
            "disband_fleet",
            "send_fleet",
            "trigger_unload",
            "send_fleet",
        ],
    );
    has(body, r#"<a href="/fleets/8/turn-back">Turn back…</a>"#);
    lacks(body, "/fleets/3/turn-back");
    insta::assert_snapshot!("fleets_every_state", pretty(body));

    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    let body = b.get("/fleets").await.body;
    has(
        &body,
        "<p>You have no fleets. Assemble one from ships on a planet's roster.</p>",
    );
    has(
        &body,
        "As of 18:04:12 UTC. Nothing is scheduled to change these values.",
    );
    insta::assert_snapshot!("fleets_empty", pretty(&body));
}

/// The server's own route snapshot of a fleet in transit (`fleets_bob.json`).
#[tokio::test]
async fn fleets_from_the_server_s_own_view() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let view: Value = serde_json::from_str(include_str!("fixtures/fleets_bob.json")).unwrap();
    reply(&w, "/players/me/fleets", &view);
    let body = b.get("/fleets").await.body;
    has(
        &body,
        r#"Fleet #11: flying to <a href="/planets/7">Planet #7</a> (Colonize)</h2><p>Left <a href="/planets/4">Planet #4</a> at 08:53:20 UTC; arrives 09:53:20 UTC (in 1 h)</p><p>Ships: 1 Colony Ship (#10)</p><p>Cargo: none · Speed 10.0 u/h</p>"#,
    );
}

#[tokio::test]
async fn a_failed_fleets_read_is_the_retry_page() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    w.api
        .reply("/players/me/fleets", Reply::raw(StatusCode::OK, "{}"));
    let page = b.get("/fleets").await;
    assert_eq!(page.status, 502, "{}", page.body);
    has(
        &page.body,
        "The game server answered something unexpected. This is a bug; please report it.</p>",
    );
}

// ---------------------------------------------------------------------------------------------
// Universe (§4.4)

fn near(planets: Value) -> Value {
    json!({"as_of": AS_OF, "valid_until": null, "planets": planets})
}

fn summary(id: u64, owner: Option<&str>, distance: i64, x: i64) -> Value {
    json!({"planet_id": id, "owner": owner, "distance": distance, "position": {"x": x, "y": -20_500, "z": 0}})
}

/// The default: the homeworld's position, then the planets within 100 u of it (Q5).
#[tokio::test]
async fn the_universe_around_your_homeworld() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(
        &w,
        "/planets/7",
        &planet(7, Some(PLAYER), json!([]), json!([]), json!([])),
    );
    reply(
        &w,
        "/planets",
        &near(json!([
            summary(12, Some(OTHER), 40_000, 190_000),
            summary(11, None, 32_100, 182_100),
            summary(7, Some(PLAYER), 0, 150_000),
            summary(10, None, 40_000, 110_000),
        ])),
    );
    let from = count(&w);
    let page = b.get("/universe").await;
    assert_eq!(page.status, 200, "{}", page.body);
    // The homeworld's position comes from its own read, in distance units.
    assert_eq!(
        reads_since(&w, from),
        reads(&[
            "/planets/7",
            "/planets?near=150000,-20500,999999&radius=100000",
            "/players/me",
            "/rules"
        ])
    );
    let body = &page.body;
    has(
        body,
        r#"Planets within 100.0 u of (150.0, −20.5, 999.9), around <a href="/planets/7">Planet #7</a>."#,
    );
    has(
        body,
        r#"As of 18:04:12 UTC. Nothing is scheduled to change these values, unless another player's fleet arrives. <a href="/universe">Refresh</a>"#,
    );
    // D1: the form's values use the hyphen, and read back to the same search.
    for field in [
        r#"name="x" value="150.0""#,
        r#"name="y" value="-20.5""#,
        r#"name="z" value="999.999""#,
        r#"name="radius" value="100.0""#,
    ] {
        has(body, field);
    }
    has(body, r#"<form method="get" action="/universe">"#);
    // By distance, then planet number (the API promises no order).
    let rows: Vec<usize> = [7, 11, 10, 12]
        .iter()
        .map(|id| {
            body.find(&format!(r#"<th scope="row"><a href="/planets/{id}">"#))
                .unwrap()
        })
        .collect();
    assert!(rows.windows(2).all(|w| w[0] < w[1]), "{rows:?}");
    has(
        body,
        r#"Planet #7</a></th><td>you (homeworld)</td><td>0.0 u</td><td>(150.0, −20.5, 0.0)</td>"#,
    );
    has(
        body,
        r#"Planet #11</a></th><td>unowned</td><td>32.1 u</td>"#,
    );
    has(
        body,
        &format!(
            r#"Planet #12</a></th><td><span title="{OTHER}">player 7c8d9e0f</span></td><td>40.0 u</td>"#
        ),
    );
    has(
        body,
        r#"<strong>Voidforge</strong> <a href="/">Home</a> · <a href="/fleets">Fleets</a> · Universe · "#,
    );
    insta::assert_snapshot!("universe_default", pretty(body));
}

/// An explicit search goes straight to `/planets?near`, beside `/players/me`, in exact units.
#[tokio::test]
async fn an_explicit_search_converts_exactly_and_accepts_both_minus_signs() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    reply(&w, "/planets", &near(json!([])));
    for (query, want) in [
        (
            "x=150&y=%E2%88%9220.5&z=0.001&radius=5",
            "/planets?near=150000,-20500,1&radius=5000",
        ),
        (
            "x=-20.5&y=0&z=.5&radius=0",
            "/planets?near=-20500,0,500&radius=0",
        ),
    ] {
        let from = count(&w);
        let page = b.get(&format!("/universe?{query}")).await;
        assert_eq!(page.status, 200, "{query}: {}", page.body);
        assert_eq!(
            reads_since(&w, from),
            reads(&[want, "/players/me", "/rules"]),
            "{query}"
        );
    }
    let body = b.get("/universe?x=150&y=-20.5&z=0.001&radius=5").await.body;
    has(&body, "Planets within 5.0 u of (150.0, −20.5, 0.0).</p>");
    has(&body, "<p>No planets within 5.0 u of that point.</p>");
    has(&body, r#"name="z" value="0.001""#);
}

/// The Phase 4 gate's R2-G2: the explicit search needs neither `/players/me` nor `/rules`, so it
/// starts beside them, and a slow API holds the page for one bound, not two. By arrival order:
/// the search reaches the API before `/players/me` has answered.
#[tokio::test]
async fn an_explicit_search_starts_beside_players_me() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let slow = |v: &Value| Reply::json(StatusCode::OK, v).delay(600);
    w.api.reply("/players/me", slow(&player_view(42)));
    *w.api.rules.lock().unwrap() = slow(&rules_view("v0"));
    w.api.reply("/planets", slow(&near(json!([]))));
    let from = count(&w);
    let started = Instant::now();
    let page = b.get("/universe?x=0&y=0&z=0&radius=5").await;
    let took = started.elapsed();
    assert_eq!(page.status, 200, "{}", page.body);
    let arrived = |path: &str| {
        let r = w.api.requests.lock().unwrap()[from..]
            .iter()
            .find(|r| r.uri.split('?').next() == Some(path))
            .map(|r| r.arrived);
        r.unwrap_or_else(|| panic!("no request to {path}"))
    };
    let (me, search) = (arrived("/players/me"), arrived("/planets"));
    assert!(
        search < me + Duration::from_millis(600),
        "the search arrived {:?} after /players/me, after its answer",
        search.saturating_duration_since(me)
    );
    // One after the other would take 1.2 s.
    assert!(took < Duration::from_millis(1_100), "{took:?}");
}

/// The explicit search runs beside `/players/me`, but `/players/me`'s failure still decides the
/// page (the first failing read, D-060): its 503 is the page's, not the search's 500.
#[tokio::test]
async fn an_explicit_search_still_lets_players_me_decide_first() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    w.api.reply("/players/me", Reply::error(503, "unavailable"));
    w.api.reply("/planets", Reply::error(500, "internal"));
    let page = b.get("/universe?x=0&y=0&z=0&radius=5").await;
    assert_eq!(page.status, 503, "{}", page.body);
}

#[tokio::test]
async fn around_a_planet_reads_it_beside_players_me() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let mut p4 = planet(4, Some(OTHER), json!([]), json!([]), json!([]));
    p4["position"] = json!({"x": -1, "y": 2, "z": 3});
    reply(&w, "/planets/4", &p4);
    reply(
        &w,
        "/planets",
        &near(json!([summary(4, Some(OTHER), 0, -1)])),
    );
    w.api.reply(
        "/players/me",
        Reply::json(StatusCode::OK, &player_view(1)).delay(400),
    );
    w.api
        .reply("/planets/4", Reply::json(StatusCode::OK, &p4).delay(400));
    let from = count(&w);
    let started = Instant::now();
    let page = b.get("/universe?around=4").await;
    // Side by side: one after the other would take 0.8 s.
    assert!(
        started.elapsed() < Duration::from_millis(750),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(
        reads_since(&w, from),
        reads(&[
            "/planets/4",
            "/planets?near=-1,2,3&radius=100000",
            "/players/me",
            "/rules"
        ])
    );
    has(
        &page.body,
        r#"Planets within 100.0 u of (0.0, 0.0, 0.0), around <a href="/planets/4">Planet #4</a>."#,
    );
    has(&page.body, r#"name="x" value="-0.001""#);

    w.api
        .reply("/planets/5", Reply::error(404, "unknown_planet"));
    let page = b.get("/universe?around=5").await;
    assert_eq!(page.status, 404, "{}", page.body);
    has(
        &page.body,
        "There's no planet #5. Check the number on the Universe page. (<code>unknown_planet</code>)",
    );
}

#[tokio::test]
async fn a_search_the_web_can_t_use_is_refused_before_any_call() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    for query in [
        "x=abc&y=0&z=0&radius=1",
        "x=0&y=0&z=0&radius=-1",
        "x=0&y=0&z=0&radius=%E2%88%921",
        "x=0&y=0&z=0",
        "x=1.2345&y=0&z=0&radius=1",
        "radius=5",
        "x=1,000&y=0&z=0&radius=1",
        "around=abc",
        "around=-4",
        "around=",
        "x=9223372036854776&y=0&z=0&radius=1",
    ] {
        let from = count(&w);
        let page = b.get(&format!("/universe?{query}")).await;
        assert_eq!(page.status, 400, "{query}: {}", page.body);
        assert_eq!(
            reads_since(&w, from),
            reads(&["/rules"]),
            "{query} called the API"
        );
        has(
            &page.body,
            "<p><strong>Enter numbers like 150 or −20.5; the radius must be 0 or more.</strong></p>",
        );
    }
    // The form keeps what was typed, escaped.
    let page = b.get("/universe?x=%3Cb%3E&y=1&z=2&radius=3").await;
    has(&page.body, r#"name="x" value="&lt;b&gt;""#);
    lacks(&page.body, "<b>");
    insta::assert_snapshot!("universe_refused_input", pretty(&page.body));
}

/// §4.4: the numbers were checked, so `invalid_query` from the search means too many planets.
#[tokio::test]
async fn too_many_planets_keeps_the_form() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    w.api.reply("/planets", Reply::error(400, "invalid_query"));
    let page = b.get("/universe?x=0&y=0&z=0&radius=1000000").await;
    assert_eq!(page.status, 400, "{}", page.body);
    has(
        &page.body,
        "<p><strong>Too many planets in that area (more than 1,000). Use a smaller radius.</strong> (<code>invalid_query</code>)</p>",
    );
    has(&page.body, r#"name="radius" value="1000000.0""#);
    lacks(&page.body, "<table");
    insta::assert_snapshot!("universe_too_many", pretty(&page.body));

    w.api.reply("/planets", Reply::error(503, "unavailable"));
    let page = b.get("/universe?x=0&y=0&z=0&radius=1").await;
    assert_eq!(page.status, 503, "{}", page.body);
    has(&page.body, "<h1>Couldn't load this page</h1>");
}

// ---------------------------------------------------------------------------------------------
// Leaderboard (§4.5)

fn board(entries: Value) -> Value {
    json!({"as_of": "2026-10-20T18:03:30.000Z", "entries": entries})
}

#[tokio::test]
async fn the_leaderboard_marks_you_and_shares_tied_ranks() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    let third = "01928c5e-7a3b-7c2d-9e4f-4b1a07c3aaaa";
    reply(
        &w,
        "/leaderboard",
        &board(json!([
            {"rank": 1, "player_id": third, "score": 5_200},
            {"rank": 2, "player_id": PLAYER, "score": 3_450},
            {"rank": 2, "player_id": OTHER, "score": 3_450},
            {"rank": 4, "player_id": "01928c5e-7a3b-7c2d-9e4f-000000000004", "score": -1_200},
        ])),
    );
    let from = count(&w);
    let page = b.get("/leaderboard").await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(
        reads_since(&w, from),
        reads(&["/leaderboard", "/players/me", "/rules"])
    );
    let body = &page.body;
    has(
        body,
        r#"Ranked as of 18:03:30 UTC. The board is rebuilt every minute; your score in the header is current. <a href="/leaderboard">Refresh</a>"#,
    );
    has(body, "<p>You're ranked 2 of 4.</p>");
    has(
        body,
        "<tr><td><strong>2</strong></td><td><strong>you</strong></td><td><strong>3,450</strong></td></tr>",
    );
    has(
        body,
        &format!(
            r#"<tr><td>2</td><td><span title="{OTHER}">player 7c8d9e0f</span></td><td>3,450</td></tr>"#
        ),
    );
    has(body, "<td>−1,200</td>");
    // Rank as given: the tie keeps its order and the next rank is 4.
    assert!(
        body.find("<strong>you</strong>").unwrap()
            < body.find("player 7c8d9e0f</span></td><td>3,450").unwrap()
    );
    has(
        body,
        r#"<a href="/universe">Universe</a> · Leaderboard · <a href="/catalog">Catalog</a> · You:"#,
    );
    insta::assert_snapshot!("leaderboard", pretty(body));

    // §4.6 E5: joined since the last build.
    reply(
        &w,
        "/leaderboard",
        &board(json!([{"rank": 1, "player_id": OTHER, "score": 10}])),
    );
    let body = b.get("/leaderboard").await.body;
    has(
        &body,
        "<p>You're not on the board yet; it's rebuilt every minute.</p>",
    );
    lacks(&body, "<strong>you</strong>");
}

#[tokio::test]
async fn before_its_first_build_the_leaderboard_says_so() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    for (retry, copy) in [
        (
            "1",
            "The leaderboard isn't ready yet. Try again in a moment.",
        ),
        (
            "5",
            "The leaderboard isn't ready yet. Try again in 5 seconds.",
        ),
    ] {
        w.api.reply(
            "/leaderboard",
            Reply::error(503, "unavailable").header("retry-after", retry),
        );
        let r = reqwest::Client::new()
            .get(format!("{}/leaderboard", w.web))
            .header(
                "cookie",
                format!(
                    "{}={}",
                    voidforge_web::routes::COOKIE_NAME,
                    b.cookie.clone().unwrap()
                ),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 503);
        assert_eq!(r.headers()["retry-after"], retry);
        let body = r.text().await.unwrap();
        has(
            &body,
            &format!(
                "<p>{copy} (<code>unavailable</code>)</p><p><a href=\"/leaderboard\">Try again</a></p>"
            ),
        );
        if retry == "1" {
            insta::assert_snapshot!("leaderboard_not_ready", pretty(&body));
        }
    }
    // Another 503 keeps the general copy.
    w.api.reply("/leaderboard", Reply::error(503, "busy"));
    has(
        &b.get("/leaderboard").await.body,
        "The game is busy. Try again in a moment. (<code>busy</code>)",
    );
}

// ---------------------------------------------------------------------------------------------
// Every page

/// §4.6 E4: logged out, each page is the logged-out Home at its URL, Log in returning there,
/// and nothing but the public `/rules` is read.
#[tokio::test]
async fn logged_out_each_page_offers_a_login_back_to_it() {
    let w = World::start().await;
    let mut b = w.browser();
    for (path, next) in [
        ("/planets/7", "%2Fplanets%2F7"),
        ("/fleets", "%2Ffleets"),
        ("/universe?around=4", "%2Funiverse%3Faround%3D4"),
        ("/leaderboard", "%2Fleaderboard"),
    ] {
        let from = count(&w);
        let page = b.get(path).await;
        assert_eq!(page.status, 200, "{path}");
        has(
            &page.body,
            &format!(r#"<a href="/login?next={next}">Log in</a>"#),
        );
        lacks(&page.body, "<nav>");
        assert_eq!(reads_since(&w, from), reads(&["/rules"]), "{path}");
        assert_eq!(b.cookie, None, "{path} made a session");
    }
}

#[tokio::test]
async fn the_fast_rules_line_is_on_every_page() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &rules_view("v0-fast"));
    reply(&w, "/planets/7", &planet_home(Some(PLAYER)));
    reply(&w, "/players/me/fleets", &fleets_view(json!([]), None));
    reply(&w, "/planets", &near(json!([])));
    reply(&w, "/leaderboard", &board(json!([])));
    // The pages refused before a game call too (R3).
    for path in [
        "/planets/7",
        "/fleets",
        "/universe",
        "/leaderboard",
        "/planets/abc",
        "/universe?around=x",
    ] {
        has(
            &b.get(path).await.body,
            "<strong>Fast test rules:</strong> an hour of play takes a second.",
        );
    }
    // A failed `/rules` only drops the line where the page names no kind...
    *w.api.rules.lock().unwrap() = Reply::error(500, "internal");
    for path in ["/universe", "/leaderboard"] {
        let page = b.get(path).await;
        assert_eq!(page.status, 200, "{path}: {}", page.body);
        lacks(&page.body, "Fast test rules");
    }
    // ...and a page that names kinds answers the page retry, as a failed read of its own
    // (phase4-ux §10.3).
    for path in ["/planets/7", "/fleets"] {
        let page = b.get(path).await;
        assert_eq!(page.status, 500, "{path}: {}", page.body);
        has(&page.body, "Couldn't load this page");
        lacks(&page.body, "Fast test rules");
    }
}

#[tokio::test]
async fn any_other_path_is_not_found_with_no_call() {
    let w = World::start().await;
    let mut b = logged_in(&w).await;
    for path in [
        "/nowhere",
        "/planets",
        "/planets/",
        "/planets/7/x",
        "/fleets/7",
    ] {
        let from = count(&w);
        let page = b.get(path).await;
        assert_eq!(page.status, 404, "{path}");
        has(
            &page.body,
            r#"<h1>Not found</h1><p>There's no page here. <a href="/">Home</a></p>"#,
        );
        assert!(reads_since(&w, from).is_empty(), "{path}");
    }
    insta::assert_snapshot!("not_found", pretty(&b.get("/nowhere").await.body));
}

/// P6.5: the logged-out `/` is the landing page (phase6-ux §3): §7's copy, a Register link to
/// `/register` and Log in to `/login`, and only the public `/rules` read. Under v0-fast it keeps
/// the fast-rules line; a one-shot notice sits above the `<h1>`.
#[tokio::test]
async fn logged_out_home_is_the_landing_page() {
    use voidforge_web::pages::{self, LANDING_HOW, LANDING_REGISTER, LANDING_WHAT, Notice};
    let w = World::start().await;
    let mut b = w.browser();
    let from = count(&w);
    let page = b.get("/").await;
    assert_eq!(page.status, 200);
    for want in [
        "<title>Home – Voidforge</title>",
        "<h1>Voidforge</h1>",
        LANDING_WHAT,
        &format!("<h2>{LANDING_HOW}</h2>"),
        LANDING_REGISTER,
        r#"<a href="/register">Register</a> · Already registered? <a href="/login">Log in</a>"#,
    ] {
        has(&page.body, want);
    }
    lacks(&page.body, "<nav>");
    lacks(&page.body, "Fast test rules");
    lacks(&page.body, "<form");
    lacks(&page.body, r#"href="/leaderboard""#);
    assert_eq!(reads_since(&w, from), reads(&["/rules"]));
    assert_eq!(b.cookie, None, "the landing page made a session");
    insta::assert_snapshot!("landing", pretty(&page.body));

    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &rules_view("v0-fast"));
    let fast = b.get("/").await.body;
    has(&fast, "<strong>Fast test rules:</strong>");
    has(&fast, LANDING_WHAT);
    insta::assert_snapshot!("landing_fast", pretty(&fast));

    // The notices render through the same function; the routes that set them have their own tests
    // (login.rs, register.rs, the expired-login tests above).
    for (notice, name) in [
        (Notice::LoggedOut, "landing_logged_out"),
        (Notice::Registered, "landing_registered"),
    ] {
        let body = pages::home_logged_out(Some(notice), "/login", false, Some(&v0_catalog()))
            .into_string();
        let (line, h1) = (
            body.find("<p><strong>").expect("the notice"),
            body.find("<h1>").expect("the h1"),
        );
        assert!(line < h1, "{notice:?} is above the h1:\n{}", pretty(&body));
        insta::assert_snapshot!(name, pretty(&body));
    }
}

// --- The catalog (slice 73 PR 3, D-096; the slice's DESIGN.md §2) ---

/// `rules/test_extra` as the server answers `/rules` (kept byte for byte by the server's
/// `the_webs_test_extra_fixture_is_the_servers_answer`).
fn test_extra_rules() -> Value {
    serde_json::from_str(include_str!("fixtures/rules_test_extra.json")).unwrap()
}

/// Logged out, `/catalog` is DESIGN §2.2's page in the landing's frame, from `/rules` alone, and
/// makes no session.
#[tokio::test]
async fn the_catalog_shows_every_kind_to_anyone() {
    let w = World::start().await;
    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &test_extra_rules());
    let mut b = w.browser();
    let from = count(&w);
    let page = b.get("/catalog").await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(reads_since(&w, from), reads(&["/rules"]));
    assert_eq!(b.cookie, None, "the catalog made a session");
    for want in [
        "<title>Catalog – Voidforge</title>",
        "<h1>Catalog</h1>",
        "<p>Every resource, building and ship in this game's rules (test_extra, version 0).</p>",
        "<h2>How a new player starts</h2>",
        "<p>A homeworld with 8 building slots, a Drill and a Refinery, 2,000.0 t of ore and 1,500.0 t of ingots. Each planet you hold is worth 1,000 points.</p>",
        r#"<tr id="resource-iron_ore"><td>Iron ore</td><td>10,000.0 t</td><td>1 per 10.0 t held</td><td>Drill</td><td>Refinery</td></tr>"#,
        r#"<tr id="resource-iron_ingot"><td>Iron ingots</td><td>5,000.0 t</td><td>2 per 10.0 t held</td><td>Refinery</td><td>Foundry, and the cost of every building and ship</td></tr>"#,
        r#"<tr id="resource-steel"><td>Steel</td><td>2,000.0 t</td><td>5 per 10.0 t held</td><td>Foundry</td><td>the cost of a Hauler</td></tr>"#,
        "<p>Each takes one of a planet's 8 slots, from the start of construction until its demolition ends.</p>",
        r#"<tr id="building-drill"><td>Drill</td><td>Mines 10.0 t of ore per hour.</td><td>150.0 t of ingots over 3 h (50.0 t/h)</td><td>1 h</td><td>100</td></tr>"#,
        r#"<tr id="building-refinery"><td>Refinery</td><td>Turns 8.0 t of ore into 16.0 t of ingots per hour.</td><td>250.0 t of ingots over 4 h (62.5 t/h)</td><td>1 h</td><td>150</td></tr>"#,
        r#"<tr id="building-foundry"><td>Foundry</td><td>Turns 10.0 t of ingots into 5.0 t of steel per hour. Turns iron ingots into steel.</td><td>200.0 t of ingots over 4 h (50.0 t/h)</td><td>1 h</td><td>120</td></tr>"#,
        r#"<tr id="building-shipyard"><td>Shipyard</td><td>Builds up to 3 ships at once.</td><td>1,200.0 t of ingots over 12 h (100.0 t/h)</td><td>2 h</td><td>500</td></tr>"#,
        "<p>Ships are built at a Shipyard. A fleet flies at its slowest ship's speed and carries the total of its ships' holds.</p>",
        r#"<tr id="ship-colony_ship"><td>Colony Ship</td><td>Claims an unowned planet as a colony, and is used up doing it. Carries nothing.</td><td>800.0 t of ingots over 10 h (80.0 t/h)</td><td>10.0 u/h</td><td>400</td></tr>"#,
        r#"<tr id="ship-cargo_vessel"><td>Cargo Vessel</td><td>Carries 500.0 t.</td><td>300.0 t of ingots over 4 h (75.0 t/h)</td><td>15.0 u/h</td><td>150</td></tr>"#,
        r#"<tr id="ship-hauler"><td>Hauler</td><td>Carries 2,000.0 t. A slow freighter with a deep hold.</td><td>900.0 t of ingots and 100.0 t of steel over 8 h (112.5 and 12.5 t/h)</td><td>8.0 u/h</td><td>350</td></tr>"#,
        r#"<a href="/register">Register</a> · Already registered? <a href="/login?next=%2Fcatalog">Log in</a>"#,
    ] {
        has(&page.body, want);
    }
    lacks(&page.body, "<nav>");
    lacks(&page.body, "Fast test rules");
    insta::assert_snapshot!("catalog_logged_out", pretty(&page.body));
}

/// Logged in, the frame's navigation names Catalog as the page, with no `You:` part (no game
/// call), and no Register line.
#[tokio::test]
async fn the_catalog_logged_in_is_in_the_navigation() {
    let w = World::start().await;
    let mut b = w.browser();
    b.login().await;
    let from = count(&w);
    let page = b.get("/catalog").await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(reads_since(&w, from), reads(&["/rules"]));
    has(
        &page.body,
        r#"<a href="/leaderboard">Leaderboard</a> · Catalog</p>"#,
    );
    lacks(&page.body, "You:");
    lacks(&page.body, r#"<a href="/register">"#);
    has(
        &page.body,
        "<p>A homeworld with 8 building slots, a Drill and a Refinery, 2,000.0 t of ore and 1,500.0 t of ingots. Each planet you hold is worth 1,000 points.</p>",
    );
    // Every other page links it.
    has(
        &b.get("/leaderboard").await.body,
        r#"<a href="/catalog">Catalog</a>"#,
    );
}

/// A failed `/rules` is the page retry (§5.5); the landing links the catalog with no number.
#[tokio::test]
async fn the_catalog_without_rules_is_the_retry_page_and_the_landing_links_it() {
    let w = World::start().await;
    let mut b = w.browser();
    has(
        &b.get("/").await.body,
        r#"<p>See every resource, building and ship in the <a href="/catalog">catalog</a>.</p>"#,
    );
    *w.api.rules.lock().unwrap() = Reply::error(503, "unavailable");
    let page = b.get("/catalog").await;
    assert_eq!(page.status, 503, "{}", page.body);
    has(&page.body, "Couldn't load this page");
}
