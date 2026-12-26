//! `GET /rules` (P4.1r, D-058; the catalog view since slice 72 PR 3, D-092): the rules the
//! running universe was loaded with, as [`RulesView`]. `serve` maps the catalog it verified
//! against the universe (D-050) once, and the route answers the bytes built then: no file is
//! read per request, and nothing can go stale, since the rules are fixed for the process.
//!
//! Every list is in display order (phase4-ux §10.1): the catalog's `order` ascending, ties by
//! id, entries without an `order` last. A missing plural or short is the name. Worldgen is
//! dropped, as before (the advisor's A1: a seed-time detail).

use std::collections::BTreeMap;

use axum::body::Bytes;
use voidforge_api_types::rules::{
    BuildingRules, HomeworldRules, MassPointsRules, Names, ResourceRules, RoleRules, RulesView,
    ShipRules,
};
use voidforge_api_types::wire::{BuildingType, ResourceId, ShipType};
use voidforge_rules::catalog::{Catalog, Display, Id, MassScore, Role};

/// A catalog id as the wire's: the catalog's id form is the wire's (D-088), so this holds.
fn id<T: TryFrom<String, Error = String>>(i: &Id) -> T {
    T::try_from(i.as_str().to_owned()).expect("a catalog id has the wire's id form")
}

fn names(d: &Display) -> Names {
    Names {
        name: d.name.clone(),
        plural: d.plural.clone().unwrap_or_else(|| d.name.clone()),
        short: d.short.clone().unwrap_or_else(|| d.name.clone()),
        description: d.description.clone(),
        order: d.order,
    }
}

/// Entries in display order: `order` ascending, ties by id, those without one last.
fn ordered<T>(entries: &BTreeMap<Id, T>, display: impl Fn(&T) -> &Display) -> Vec<(&Id, &T)> {
    let mut v: Vec<_> = entries.iter().collect();
    // A BTreeMap iterates by id, and the sort is stable, so ties stay in id order.
    v.sort_by_key(|(_, t)| {
        let order = display(t).order;
        (order.is_none(), order)
    });
    v
}

fn amounts(m: &BTreeMap<Id, i64>) -> BTreeMap<ResourceId, i64> {
    m.iter().map(|(r, g)| (id(r), *g)).collect()
}

fn mass(s: MassScore) -> MassPointsRules {
    MassPointsRules {
        points: s.points,
        per_g: s.per_g,
    }
}

fn role(r: &Role) -> RoleRules {
    match r {
        Role::Extractor {
            resource,
            rate_g_per_h,
        } => RoleRules::Extractor {
            resource: id(resource),
            rate_g_per_h: *rate_g_per_h,
        },
        Role::Converter {
            input,
            a,
            output,
            b,
            intake_g_per_h,
        } => RoleRules::Converter {
            input: id(input),
            a: *a,
            output: id(output),
            b: *b,
            intake_g_per_h: *intake_g_per_h,
            // The intake is a whole number of batches (validation), so this is exact, and it
            // fits: validation bounds the output rate too.
            output_g_per_h: intake_g_per_h / a * b,
        },
        Role::Shipyard { parallel_builds } => RoleRules::Shipyard {
            parallel_builds: *parallel_builds,
        },
    }
}

/// The view of `catalog`, pinned to `hash`.
#[must_use]
pub fn view(catalog: &Catalog, hash: &[u8; 32]) -> RulesView {
    RulesView {
        version: catalog.version,
        name: catalog.name.clone(),
        rules_hash: voidforge_rules::hash::hex(hash),
        slots: catalog.slots,
        planet_score: catalog.planet_score,
        resources: ordered(&catalog.resources, |r| &r.display)
            .into_iter()
            .map(|(i, r)| ResourceRules {
                id: id(i),
                names: names(&r.display),
                cap_g: r.planet_cap_g,
                score: mass(r.score),
            })
            .collect(),
        buildings: ordered(&catalog.buildings, |b| &b.display)
            .into_iter()
            .map(|(i, b)| BuildingRules {
                id: id::<BuildingType>(i),
                names: names(&b.display),
                cost: amounts(&b.cost),
                build_time_ms: b.build_time_ms,
                demolition_time_ms: b.demolition_time_ms,
                score: b.score,
                role: role(&b.role),
            })
            .collect(),
        ships: ordered(&catalog.ships, |s| &s.display)
            .into_iter()
            .map(|(i, s)| ShipRules {
                id: id::<ShipType>(i),
                names: names(&s.display),
                cost: amounts(&s.cost),
                build_time_ms: s.build_time_ms,
                speed_du_per_h: s.speed_du_per_h,
                cargo_capacity_g: s.cargo_capacity_g,
                colonizes: s.colonizes,
                score: s.score,
            })
            .collect(),
        homeworld: HomeworldRules {
            buildings: catalog
                .homeworld
                .buildings
                .iter()
                .map(|(b, n)| (id(b), *n))
                .collect(),
            stocks: amounts(&catalog.homeworld.stocks),
        },
    }
}

/// The view as the JSON `GET /rules` answers, built once.
///
/// # Panics
/// Never in practice: the view is plain integers and strings, which always serialize.
#[must_use]
pub fn body(catalog: &Catalog, hash: &[u8; 32]) -> Bytes {
    Bytes::from(serde_json::to_vec(&view(catalog, hash)).expect("the rules view serializes"))
}
