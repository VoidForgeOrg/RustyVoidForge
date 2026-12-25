//! Every converted value of a catalog, one line each, as `rules-check` prints them (slice 72,
//! D-088). A number the units accept can still be the wrong one ("1.200 t" is 1.2 t, not 1,200 t),
//! so `rules-check` shows what each value became, in the largest unit it is a whole number of.

use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_core::rules::{DISTANCE_UNITS_PER_WORLD_UNIT, GRAMS_PER_TON};

use crate::catalog::{Catalog, Role};

/// `1234567` as `1,234,567`.
fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        let left = digits.len().saturating_sub(i);
        if i > 0 && left.is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// `value` in the largest unit of `units` it is a whole number of (each list ends with a unit of
/// size 1, so one always fits).
fn in_unit(value: i64, units: &[(&str, i64)]) -> String {
    let (name, size) = units
        .iter()
        .find(|(_, size)| value.checked_rem(*size) == Some(0))
        .copied()
        .unwrap_or(("", 1));
    let whole = value.checked_div(size).unwrap_or(value);
    format!("{} {name}", grouped(whole))
}

fn mass(g: i64) -> String {
    in_unit(g, &[("t", GRAMS_PER_TON), ("kg", 1_000), ("g", 1)])
}

fn rate(g_per_h: i64) -> String {
    in_unit(
        g_per_h,
        &[("t/h", GRAMS_PER_TON), ("kg/h", 1_000), ("g/h", 1)],
    )
}

fn duration(ms: i64) -> String {
    in_unit(
        ms,
        &[
            ("d", 86_400_000),
            ("h", MS_PER_HOUR),
            ("min", 60_000),
            ("s", 1_000),
            ("ms", 1),
        ],
    )
}

fn distance(du: i64) -> String {
    in_unit(du, &[("u", DISTANCE_UNITS_PER_WORLD_UNIT), ("du", 1)])
}

fn speed(du_per_h: i64) -> String {
    in_unit(
        du_per_h,
        &[("u/h", DISTANCE_UNITS_PER_WORLD_UNIT), ("du/h", 1)],
    )
}

/// Every value, as `(path, value)`, in a fixed order.
#[must_use]
pub fn values(c: &Catalog) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut put = |path: String, value: String| v.push((path, value));
    put("planet.slots".into(), c.slots.to_string());
    put("scoring.planet".into(), grouped(c.planet_score));
    for (id, r) in &c.resources {
        put(format!("resources.{id}.planet_cap"), mass(r.planet_cap_g));
        put(
            format!("resources.{id}.score"),
            format!("{} per {}", grouped(r.score.points), mass(r.score.per_g)),
        );
    }
    for (id, b) in &c.buildings {
        for (r, g) in &b.cost {
            put(format!("buildings.{id}.cost.{r}"), mass(*g));
        }
        put(
            format!("buildings.{id}.build_time"),
            duration(b.build_time_ms),
        );
        put(
            format!("buildings.{id}.demolition_time"),
            duration(b.demolition_time_ms),
        );
        put(format!("buildings.{id}.score"), grouped(b.score));
        match &b.role {
            Role::Extractor {
                resource,
                rate_g_per_h,
            } => put(
                format!("buildings.{id}.extractor"),
                format!("{} of {resource}", rate(*rate_g_per_h)),
            ),
            Role::Converter {
                input,
                a,
                output,
                b: out,
                intake_g_per_h,
            } => {
                put(
                    format!("buildings.{id}.converter.recipe"),
                    format!("{a} {input} -> {out} {output}"),
                );
                put(
                    format!("buildings.{id}.converter.intake"),
                    format!("{} of {input}", rate(*intake_g_per_h)),
                );
            }
            Role::Shipyard { parallel_builds } => put(
                format!("buildings.{id}.shipyard.parallel_builds"),
                parallel_builds.to_string(),
            ),
        }
    }
    for (id, s) in &c.ships {
        for (r, g) in &s.cost {
            put(format!("ships.{id}.cost.{r}"), mass(*g));
        }
        put(format!("ships.{id}.build_time"), duration(s.build_time_ms));
        put(format!("ships.{id}.speed"), speed(s.speed_du_per_h));
        put(
            format!("ships.{id}.cargo_capacity"),
            mass(s.cargo_capacity_g),
        );
        put(format!("ships.{id}.colonizes"), s.colonizes.to_string());
        put(format!("ships.{id}.score"), grouped(s.score));
    }
    for (id, n) in &c.homeworld.buildings {
        put(format!("homeworld.buildings.{id}"), n.to_string());
    }
    for (id, g) in &c.homeworld.stocks {
        put(format!("homeworld.stocks.{id}"), mass(*g));
    }
    let w = &c.worldgen;
    put(
        "worldgen.planets_per_expected_player".into(),
        w.planets_per_expected_player.to_string(),
    );
    put("worldgen.cube_size".into(), distance(w.cube_size_du));
    put(
        "worldgen.min_planet_spacing".into(),
        distance(w.min_planet_spacing_du),
    );
    put(
        "worldgen.homeworld_min_spacing".into(),
        distance(w.homeworld_min_spacing_du),
    );
    put(
        "worldgen.homeworld_neighbor_radius".into(),
        distance(w.homeworld_neighbor_radius_du),
    );
    put(
        "worldgen.homeworld_min_neighbors".into(),
        w.homeworld_min_neighbors.to_string(),
    );
    v
}
