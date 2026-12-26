//! The `/catalog` page's words (slice 73 PR 3, D-096; layout: the slice's DESIGN.md §2): every
//! resource, building and ship of the rules, in the game's words (§10) and formatting (§3).

use voidforge_api_types::rules::{BuildingRules, ResourceRules, RoleRules, ShipRules};

use super::{Catalog, and_list, raised, with_article};
use crate::format;

impl Catalog {
    /// `Every resource, building and ship in this game's rules (test_extra, version 0).`
    #[must_use]
    pub fn catalog_intro(&self) -> String {
        format!(
            "Every resource, building and ship in this game's rules ({}, version {}).",
            self.rules.name, self.rules.version
        )
    }

    /// `A homeworld with 8 building slots, a Drill and a Refinery, 2,000.0 t of ore and
    /// 1,500.0 t of ingots.` A clause with nothing in it is left out.
    #[must_use]
    pub fn catalog_start(&self) -> String {
        let hw = &self.rules.homeworld;
        let built: Vec<String> = self
            .buildings()
            .filter_map(|b| match hw.buildings.get(&b.id).copied() {
                Some(0) | None => None,
                Some(1) => Some(with_article(&b.names.name)),
                Some(n) => Some(format!("{n} {}", b.names.plural)),
            })
            .collect();
        let stocked: Vec<String> = self
            .resources()
            .filter_map(|r| {
                hw.stocks
                    .get(&r.id)
                    .map(|g| format!("{} of {}", format::mass(*g), r.names.short))
            })
            .collect();
        let mut parts = vec![format!(
            "A homeworld with {} building slots",
            self.rules.slots
        )];
        if !built.is_empty() {
            parts.push(and_list(&built));
        }
        if !stocked.is_empty() {
            parts.push(and_list(&stocked));
        }
        format!("{}.", parts.join(", "))
    }

    /// `Each planet you hold is worth 1,000 points.`
    #[must_use]
    pub fn catalog_planet_points(&self) -> String {
        format!(
            "Each planet you hold is worth {} points.",
            format::thousands(self.rules.planet_score)
        )
    }

    /// `Each takes one of a planet's 8 slots, from the start of construction until its
    /// demolition ends.`
    #[must_use]
    pub fn catalog_buildings_intro(&self) -> String {
        format!(
            "Each takes one of a planet's {} slots, from the start of construction until its demolition ends.",
            self.rules.slots
        )
    }

    /// `Ships are built at a Shipyard. A fleet flies at its slowest ship's speed and carries the
    /// total of its ships' holds.`
    #[must_use]
    pub fn catalog_ships_intro(&self) -> String {
        format!(
            "Ships are built at {}. A fleet flies at its slowest ship's speed and carries the total of its ships' holds.",
            self.a_shipyard()
        )
    }

    /// A resource's Made by: the buildings that mine or make it, or `nothing`.
    #[must_use]
    pub fn catalog_made_by(&self, r: &ResourceRules) -> String {
        let makers: Vec<String> = self
            .buildings()
            .filter(|b| match &b.role {
                RoleRules::Extractor { resource, .. } => resource == &r.id,
                RoleRules::Converter { output, .. } => output == &r.id,
                RoleRules::Shipyard { .. } => false,
            })
            .map(|b| b.names.name.clone())
            .collect();
        if makers.is_empty() {
            "nothing".into()
        } else {
            and_list(&makers)
        }
    }

    /// A resource's Used for: the converters taking it, then `the cost of every building and
    /// ship` or `the cost of a Hauler`; `nothing` when nothing uses it.
    #[must_use]
    pub fn catalog_used_for(&self, r: &ResourceRules) -> String {
        let takers: Vec<String> = self
            .buildings()
            .filter(|b| matches!(&b.role, RoleRules::Converter { input, .. } if input == &r.id))
            .map(|b| b.names.name.clone())
            .collect();
        let kinds = self
            .buildings()
            .count()
            .saturating_add(self.ships().count());
        let paying: Vec<String> = self
            .buildings()
            .filter(|b| b.cost.contains_key(&r.id))
            .map(|b| with_article(&b.names.name))
            .chain(
                self.ships()
                    .filter(|s| s.cost.contains_key(&r.id))
                    .map(|s| with_article(&s.names.name)),
            )
            .collect();
        let cost = if paying.is_empty() {
            None
        } else if paying.len() == kinds {
            Some("the cost of every building and ship".to_owned())
        } else {
            Some(format!("the cost of {}", and_list(&paying)))
        };
        match (takers.is_empty(), cost) {
            (true, None) => "nothing".into(),
            (true, Some(c)) => c,
            (false, None) => and_list(&takers),
            (false, Some(c)) => format!("{}, and {c}", and_list(&takers)),
        }
    }

    /// `1 per 10.0 t held`.
    #[must_use]
    pub fn catalog_resource_points(&self, r: &ResourceRules) -> String {
        format!(
            "{} per {} held",
            format::thousands(r.score.points),
            format::mass(r.score.per_g)
        )
    }

    /// A building's What it does: its role as §10.3's sentence, then its description.
    #[must_use]
    pub fn catalog_building_does(&self, b: &BuildingRules) -> String {
        sentences(
            &[format!("{}.", raised(&self.role_words(&b.role)))],
            &b.names.description,
        )
    }

    /// A ship's What it does: `Claims an unowned planet as a colony, and is used up doing it.`
    /// for a colonizer, then `Carries 500.0 t.` or `Carries nothing.`, then its description.
    #[must_use]
    pub fn catalog_ship_does(&self, s: &ShipRules) -> String {
        let mut parts = Vec::new();
        if s.colonizes {
            parts.push("Claims an unowned planet as a colony, and is used up doing it.".to_owned());
        }
        parts.push(if s.cargo_capacity_g > 0 {
            format!("Carries {}.", format::mass(s.cargo_capacity_g))
        } else {
            "Carries nothing.".to_owned()
        });
        sentences(&parts, &s.names.description)
    }
}

/// The sentences, then the description as its own sentence when there is one.
fn sentences(parts: &[String], description: &str) -> String {
    let mut all = parts.to_vec();
    let d = description.trim();
    if !d.is_empty() {
        all.push(d.to_owned());
    }
    all.join(" ")
}
