//! The kinds and resources the pages name, from `GET /rules` (slice 72 PR 3, D-092; phase4-ux
//! §10). Every list is in the catalog's display order (§10.1), which `/rules` already gives, and
//! every phrase is built from the catalog's name forms: rendered with Rules v0 the words are the
//! pages' wording before the catalog, byte for byte, but for §10.4's "storage for … is full".
//!
//! An id the catalog doesn't hold (it shouldn't happen: the universe is pinned to its rules)
//! reads as the id itself and is logged, never a blank (§10.1).

use std::collections::BTreeMap;

use voidforge_api_types::rules::{BuildingRules, ResourceRules, RoleRules, RulesView, ShipRules};
use voidforge_api_types::view::{FlowStatus, Part};
use voidforge_api_types::wire::{BuildingType, ResourceId, ShipType, Timestamp};

use crate::format;

/// `a` or `an` before a name (§10.1): `an` before A, E, I, O or U. A known limit: "Unit" or
/// "Hour" get the wrong one.
#[must_use]
pub fn article(name: &str) -> &'static str {
    match name.chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('A' | 'E' | 'I' | 'O' | 'U') => "an",
        _ => "a",
    }
}

/// `name` with its article: `a Colony Ship`, `an Ore Barge`.
#[must_use]
pub fn with_article(name: &str) -> String {
    format!("{} {name}", article(name))
}

/// A list in a sentence: `X`, `X and Y`, `X, Y and Z`, with no serial comma (§10.1); `word` is
/// `and` or `or`.
#[must_use]
pub fn list(items: &[String], word: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} {word} {last}", head.join(", ")),
    }
}

/// An "and" list.
#[must_use]
pub fn and_list(items: &[String]) -> String {
    list(items, "and")
}

/// An "or" list.
#[must_use]
pub fn or_list(items: &[String]) -> String {
    list(items, "or")
}

/// The first letter raised: `Ingots`.
#[must_use]
pub fn raised(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The first letter lowered: `iron ore`.
#[must_use]
pub fn lowered(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

/// What a flow belongs to, which decides its words (§3's flow table, §10.3's per role).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flow {
    /// An operational building of this kind: its role decides.
    Building(BuildingType),
    /// A building under construction or a ship build, receiving these resources (its cost's).
    Receiving(Vec<ResourceId>),
    /// An operational Shipyard drawing these resources (its active builds' costs).
    Shipyard(Vec<ResourceId>),
}

/// The catalog the pages name kinds from: `/rules`, as it answered.
#[derive(Debug, Clone)]
pub struct Catalog {
    rules: RulesView,
}

impl Catalog {
    /// The catalog of these rules.
    #[must_use]
    pub fn new(rules: RulesView) -> Self {
        Self { rules }
    }

    /// A catalog with nothing in it, for words after a failed `/rules` read: every id then
    /// reads as itself (§10.1) and every capability list as §10.3's generic words.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(RulesView {
            version: 0,
            name: String::new(),
            rules_hash: String::new(),
            slots: 0,
            planet_score: 0,
            resources: Vec::new(),
            buildings: Vec::new(),
            ships: Vec::new(),
            homeworld: voidforge_api_types::rules::HomeworldRules {
                buildings: BTreeMap::new(),
                stocks: BTreeMap::new(),
            },
        })
    }

    /// The rules themselves.
    #[must_use]
    pub fn rules(&self) -> &RulesView {
        &self.rules
    }

    fn missing(&self, what: &str, id: &str) {
        tracing::warn!(
            kind = what,
            id,
            rules = %self.rules.name,
            "an id the rules don't hold: shown as the id"
        );
    }

    // --- Lookups.

    /// A resource's rules.
    #[must_use]
    pub fn resource(&self, id: &ResourceId) -> Option<&ResourceRules> {
        self.rules.resources.iter().find(|r| &r.id == id)
    }

    /// A building kind's rules.
    #[must_use]
    pub fn building(&self, t: &BuildingType) -> Option<&BuildingRules> {
        self.rules.buildings.iter().find(|b| &b.id == t)
    }

    /// A ship kind's rules.
    #[must_use]
    pub fn ship(&self, t: &ShipType) -> Option<&ShipRules> {
        self.rules.ships.iter().find(|s| &s.id == t)
    }

    /// Every resource, in order.
    pub fn resources(&self) -> impl Iterator<Item = &ResourceRules> {
        self.rules.resources.iter()
    }

    /// Every building kind, in order.
    pub fn buildings(&self) -> impl Iterator<Item = &BuildingRules> {
        self.rules.buildings.iter()
    }

    /// Every ship kind, in order.
    pub fn ships(&self) -> impl Iterator<Item = &ShipRules> {
        self.rules.ships.iter()
    }

    /// Where a resource sorts: its place in the catalog, an unknown one last.
    #[must_use]
    pub fn resource_rank(&self, id: &ResourceId) -> usize {
        self.rules
            .resources
            .iter()
            .position(|r| &r.id == id)
            .unwrap_or(usize::MAX)
    }

    /// Where a ship kind sorts: its place in the catalog, an unknown one last.
    #[must_use]
    pub fn ship_rank(&self, t: &ShipType) -> usize {
        self.rules
            .ships
            .iter()
            .position(|s| &s.id == t)
            .unwrap_or(usize::MAX)
    }

    /// Resource ids in catalog order (an unknown one last, by id).
    #[must_use]
    pub fn in_order<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a ResourceId>,
    ) -> Vec<&'a ResourceId> {
        let mut v: Vec<_> = ids.into_iter().collect();
        v.sort_by_key(|id| (self.resource_rank(id), (*id).clone()));
        v
    }

    /// Whether a building kind builds ships.
    #[must_use]
    pub fn is_shipyard(&self, t: &BuildingType) -> bool {
        self.building(t)
            .is_some_and(|b| matches!(b.role, RoleRules::Shipyard { .. }))
    }

    // --- Name forms (§10.1).

    /// A resource's `name`: `Iron ore`.
    #[must_use]
    pub fn resource_name(&self, id: &ResourceId) -> String {
        self.resource(id).map_or_else(
            || {
                self.missing("resource", id.as_str());
                id.as_str().to_owned()
            },
            |r| r.names.name.clone(),
        )
    }

    /// A resource's `short`: `ingots`.
    #[must_use]
    pub fn short(&self, id: &ResourceId) -> String {
        self.resource(id).map_or_else(
            || {
                self.missing("resource", id.as_str());
                id.as_str().to_owned()
            },
            |r| r.names.short.clone(),
        )
    }

    /// A building kind's name: `Drill`.
    #[must_use]
    pub fn building_name(&self, t: &BuildingType) -> String {
        self.building(t).map_or_else(
            || {
                self.missing("building", t.as_str());
                t.as_str().to_owned()
            },
            |b| b.names.name.clone(),
        )
    }

    /// A ship kind's name: `Cargo Vessel`.
    #[must_use]
    pub fn ship_name(&self, t: &ShipType) -> String {
        self.ship(t).map_or_else(
            || {
                self.missing("ship", t.as_str());
                t.as_str().to_owned()
            },
            |s| s.names.name.clone(),
        )
    }

    /// A ship kind's plural: `Cargo Vessels`.
    #[must_use]
    pub fn ship_plural(&self, t: &ShipType) -> String {
        self.ship(t).map_or_else(
            || {
                self.missing("ship", t.as_str());
                t.as_str().to_owned()
            },
            |s| s.names.plural.clone(),
        )
    }

    /// A count of ships of one kind: `1 Colony Ship`, `2 Cargo Vessels`.
    #[must_use]
    pub fn ship_count(&self, n: usize, t: &ShipType) -> String {
        if n == 1 {
            format!("1 {}", self.ship_name(t))
        } else {
            format!("{n} {}", self.ship_plural(t))
        }
    }

    // --- Costs and amounts (§10.2).

    /// The one resource every building and ship cost is in, if there is one (v0: the ingots):
    /// one-resource mode, where costs read as before the catalog.
    #[must_use]
    pub fn one_resource(&self) -> Option<&ResourceId> {
        let mut costs = self
            .rules
            .buildings
            .iter()
            .map(|b| &b.cost)
            .chain(self.rules.ships.iter().map(|s| &s.cost));
        let first = costs.next()?;
        let [(only, _)] = first.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        costs
            .all(|c| c.len() == 1 && c.contains_key(only))
            .then_some(only)
    }

    /// Every resource some building cost uses, in order: what "draws … from storage" names.
    #[must_use]
    pub fn building_cost_resources(&self) -> Vec<&ResourceId> {
        self.in_order(
            self.rules
                .buildings
                .iter()
                .flat_map(|b| b.cost.keys())
                .collect::<std::collections::BTreeSet<_>>(),
        )
    }

    /// Resources' shorts as an "and" list.
    #[must_use]
    pub fn shorts_and(&self, ids: &[&ResourceId]) -> String {
        and_list(&ids.iter().map(|r| self.short(r)).collect::<Vec<_>>())
    }

    /// Resources' shorts as an "or" list.
    #[must_use]
    pub fn shorts_or(&self, ids: &[&ResourceId]) -> String {
        or_list(&ids.iter().map(|r| self.short(r)).collect::<Vec<_>>())
    }

    /// Amounts as a sentence's list, nonzero only, in order: `250.0 t of ore and 500.0 t of
    /// ingots`; None when every amount is 0.
    #[must_use]
    pub fn amounts_and(&self, amounts: &BTreeMap<ResourceId, i64>) -> Option<String> {
        let parts = self.amount_parts(amounts);
        (!parts.is_empty()).then(|| and_list(&parts))
    }

    /// Amounts as a summary line's list, nonzero only, in order: `250.0 t of ore, 500.0 t of
    /// ingots`; None when every amount is 0.
    #[must_use]
    pub fn amounts_summary(&self, amounts: &BTreeMap<ResourceId, i64>) -> Option<String> {
        let parts = self.amount_parts(amounts);
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    fn amount_parts(&self, amounts: &BTreeMap<ResourceId, i64>) -> Vec<String> {
        self.in_order(amounts.keys())
            .into_iter()
            .filter(|r| amounts[*r] != 0)
            .map(|r| format!("{} of {}", format::mass(amounts[r]), self.short(r)))
            .collect()
    }

    /// A cost spread over a build time (§5.7, §10.2). In one-resource mode: `150.0 t of ingots
    /// over 3 h (50.0 t/h)` when `name_it`, else `250.0 t over 4 h (62.5 t/h)`. Otherwise
    /// `100.0 t of ingots and 20.0 t of steel over 4 h (25.0 and 5.0 t/h)`. With `rates` false
    /// the bracket is left out (the Queue radios).
    #[must_use]
    pub fn cost_over(
        &self,
        cost: &BTreeMap<ResourceId, i64>,
        build_time_ms: i64,
        name_it: bool,
        rates: bool,
    ) -> String {
        let time = format::duration(build_time_ms);
        let ids = self.in_order(cost.keys());
        let per_h: Vec<Option<String>> = ids
            .iter()
            .map(|r| format::per_hour(cost[*r], build_time_ms))
            .collect();
        let bracket = if rates && per_h.iter().all(Option::is_some) {
            let numbers: Vec<String> = per_h
                .into_iter()
                .flatten()
                .map(|r| r.trim_end_matches(" t/h").to_owned())
                .collect();
            format!(" ({} t/h)", and_list(&numbers))
        } else {
            String::new()
        };
        if self.one_resource().is_some() {
            let g = cost.values().sum::<i64>();
            let what = match ids.first() {
                Some(r) if name_it => format!(" of {}", self.short(r)),
                _ => String::new(),
            };
            format!("{}{what} over {time}{bracket}", format::mass(g))
        } else {
            let amounts: Vec<String> = ids
                .iter()
                .map(|r| format!("{} of {}", format::mass(cost[*r]), self.short(r)))
                .collect();
            format!("{} over {time}{bracket}", and_list(&amounts))
        }
    }

    /// Progress towards a cost, from the view's parts (§3, §10.2): `42% (63.0 of 150.0 t),
    /// +50.0 t/h, done at …` in one-resource mode; otherwise `42% (63.0 of 150.0 t of ingots,
    /// +25.0 t/h; 8.4 of 20.0 t of steel, +5.0 t/h), done at …`, a part that has all arrived
    /// reading `150.0 of 150.0 t of ingots, done`. The percent is the least part's, rounded
    /// down. A null `eta` (nothing flows) reads `waiting for …`, the resources still owed.
    #[must_use]
    pub fn progress(
        &self,
        parts: &BTreeMap<ResourceId, Part>,
        eta: Option<&Timestamp>,
        as_of: &Timestamp,
    ) -> String {
        let ids = self.in_order(parts.keys());
        let percent = ids
            .iter()
            .map(|r| {
                let p = &parts[*r];
                if p.cost_g > 0 {
                    (i128::from(p.delivered_g) * 100 / i128::from(p.cost_g)).clamp(0, 100)
                } else {
                    100
                }
            })
            .min()
            .unwrap_or(100);
        // What's still owed; every part when none is (a null eta then names them all).
        let mut owed: Vec<&ResourceId> = ids
            .iter()
            .copied()
            .filter(|r| parts[*r].delivered_g < parts[*r].cost_g)
            .collect();
        if owed.is_empty() {
            owed.clone_from(&ids);
        }
        let tail = |rate: Option<i64>| match eta {
            Some(eta) => {
                let rate = rate
                    .map(|r| format!(", {}", format::rate(r)))
                    .unwrap_or_default();
                format!("{rate}, done at {}", format::at(eta, as_of))
            }
            None => format!(", waiting for {}", self.shorts_or(&owed)),
        };
        if self.one_resource().is_some() && ids.len() == 1 {
            let p = &parts[ids[0]];
            format!(
                "{percent}% ({} of {} t){}",
                format::tonnes(p.delivered_g),
                format::tonnes(p.cost_g),
                tail(Some(p.rate_g_per_h))
            )
        } else {
            let each: Vec<String> = ids
                .iter()
                .map(|r| {
                    let p = &parts[*r];
                    let head = format!(
                        "{} of {} t of {}",
                        format::tonnes(p.delivered_g),
                        format::tonnes(p.cost_g),
                        self.short(r)
                    );
                    if p.delivered_g >= p.cost_g {
                        format!("{head}, done")
                    } else if eta.is_some() {
                        format!("{head}, {}", format::rate(p.rate_g_per_h))
                    } else {
                        head
                    }
                })
                .collect();
            format!("{percent}% ({}){}", each.join("; "), tail(None))
        }
    }

    // --- Flows (§3, §10.3, §10.4).

    /// A flow status's words.
    #[must_use]
    pub fn flow(&self, status: FlowStatus, of: &Flow) -> String {
        let role = match of {
            Flow::Building(t) => self.building(t).map(|b| &b.role),
            Flow::Receiving(_) | Flow::Shipyard(_) => None,
        };
        match (of, role, status) {
            (Flow::Receiving(r), _, FlowStatus::Running) => {
                format!("receiving {}", self.shorts_and(&self.in_order(r)))
            }
            (_, _, FlowStatus::Running) => "running".to_owned(),
            (_, Some(RoleRules::Extractor { resource, .. }), s) => format!(
                "{}: storage for {} is full",
                slowed_or_halted(s),
                self.short(resource)
            ),
            (_, Some(RoleRules::Converter { input, output, .. }), FlowStatus::Throttled) => {
                format!(
                    "slowed: short of {}, or storage for {} is full",
                    self.short(input),
                    self.short(output)
                )
            }
            (_, Some(RoleRules::Converter { input, output, .. }), FlowStatus::Halted) => {
                format!(
                    "halted: no {}, or storage for {} is full",
                    self.short(input),
                    self.short(output)
                )
            }
            (Flow::Receiving(r) | Flow::Shipyard(r), _, FlowStatus::Throttled) => {
                format!("slowed: short of {}", self.shorts_or(&self.in_order(r)))
            }
            (Flow::Receiving(r) | Flow::Shipyard(r), _, FlowStatus::Halted) => {
                format!("halted: no {}", self.shorts_or(&self.in_order(r)))
            }
            // An operational Shipyard named by kind, or a kind the rules lack: its own cost
            // resources can't be known here, so the words name every building cost resource.
            (Flow::Building(_), _, s) => format!(
                "{}{}",
                if s == FlowStatus::Throttled {
                    "slowed: short of "
                } else {
                    "halted: no "
                },
                self.shorts_or(&self.building_cost_resources())
            ),
        }
    }

    /// A building's role after its cost on a Build radio (§10.3): `mines 10.0 t of ore per
    /// hour`, `turns 8.0 t of ore into 16.0 t of ingots per hour`, `builds up to 3 ships at once`.
    #[must_use]
    pub fn role_words(&self, role: &RoleRules) -> String {
        match role {
            RoleRules::Extractor {
                resource,
                rate_g_per_h,
            } => format!(
                "mines {} of {} per hour",
                format::mass(*rate_g_per_h),
                self.short(resource)
            ),
            RoleRules::Converter {
                input,
                output,
                intake_g_per_h,
                output_g_per_h,
                ..
            } => format!(
                "turns {} of {} into {} of {} per hour",
                format::mass(*intake_g_per_h),
                self.short(input),
                format::mass(*output_g_per_h),
                self.short(output)
            ),
            RoleRules::Shipyard { parallel_builds } => {
                format!("builds up to {parallel_builds} ships at once")
            }
        }
    }

    // --- Capability lists (§10.3).

    fn colonizers(&self) -> Vec<&ShipRules> {
        self.rules.ships.iter().filter(|s| s.colonizes).collect()
    }

    fn carriers(&self) -> Vec<&ShipRules> {
        self.rules
            .ships
            .iter()
            .filter(|s| s.cargo_capacity_g > 0)
            .collect()
    }

    /// `a Colony Ship` (with two: `a Colony Ship or a Seed Ark`); `a ship that can colonize`
    /// without one.
    #[must_use]
    pub fn a_colonizer(&self) -> String {
        let names: Vec<String> = self
            .colonizers()
            .iter()
            .map(|s| with_article(&s.names.name))
            .collect();
        if names.is_empty() {
            A_COLONIZER.to_owned()
        } else {
            or_list(&names)
        }
    }

    /// `a Cargo Vessel` (with two: `a Cargo Vessel or a Hauler`).
    #[must_use]
    pub fn a_carrier(&self) -> String {
        let names: Vec<String> = self
            .carriers()
            .iter()
            .map(|s| with_article(&s.names.name))
            .collect();
        if names.is_empty() {
            A_CARRIER.to_owned()
        } else {
            or_list(&names)
        }
    }

    /// The carriers' plurals as a list with `word`: `Cargo Vessels or Haulers`.
    #[must_use]
    pub fn carriers_list(&self, word: &str) -> String {
        let names: Vec<String> = self
            .carriers()
            .iter()
            .map(|s| s.names.plural.clone())
            .collect();
        if names.is_empty() {
            CARRIERS.to_owned()
        } else {
            list(&names, word)
        }
    }

    /// The colonizers' plurals as an "or" list: `Colony Ships`.
    #[must_use]
    pub fn colonizers_or(&self) -> String {
        let names: Vec<String> = self
            .colonizers()
            .iter()
            .map(|s| s.names.plural.clone())
            .collect();
        if names.is_empty() {
            "ships that can colonize".to_owned()
        } else {
            or_list(&names)
        }
    }

    /// `a Shipyard`: the shipyard-role buildings, an "or" list with articles.
    #[must_use]
    pub fn a_shipyard(&self) -> String {
        let names: Vec<String> = self
            .rules
            .buildings
            .iter()
            .filter(|b| matches!(b.role, RoleRules::Shipyard { .. }))
            .map(|b| with_article(&b.names.name))
            .collect();
        if names.is_empty() {
            A_SHIPYARD.to_owned()
        } else {
            or_list(&names)
        }
    }

    /// The one shipyard-role building's name, when there is exactly one (v0: `Shipyard`).
    #[must_use]
    pub fn sole_shipyard(&self) -> Option<&str> {
        let mut yards = self
            .rules
            .buildings
            .iter()
            .filter(|b| matches!(b.role, RoleRules::Shipyard { .. }));
        let one = yards.next()?;
        yards.next().is_none().then_some(one.names.name.as_str())
    }

    /// The mission hint under every Send form (§4.2, §4.3, §10.3).
    #[must_use]
    pub fn mission_hint(&self) -> String {
        format!(
            "Colonize needs {} and an unowned planet. Transport needs {} and one of your planets. Move goes anywhere.",
            self.a_colonizer(),
            self.a_carrier()
        )
    }

    // --- The starting economy (§10.5).

    /// The homeworld's clauses, with `lead` before each kind's name (`a` takes the article;
    /// `whose` replaces it): `a Drill mines iron ore and a Refinery turns it into ingots`. None
    /// for a homeworld without buildings.
    fn homeworld_clauses(&self, whose: bool) -> Option<String> {
        let mut clauses = Vec::new();
        let mut previous: Option<&ResourceId> = None;
        for b in &self.rules.buildings {
            let Some(&n) = self.rules.homeworld.buildings.get(&b.id) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            let (subject, one) = if n == 1 {
                let name = &b.names.name;
                if whose {
                    (format!("whose {name}"), true)
                } else {
                    (with_article(name), true)
                }
            } else {
                let plural = &b.names.plural;
                if whose {
                    (format!("whose {n} {plural}"), false)
                } else {
                    (format!("{n} {plural}"), false)
                }
            };
            match &b.role {
                RoleRules::Extractor { resource, .. } => {
                    let verb = if one { "mines" } else { "mine" };
                    clauses.push(format!(
                        "{subject} {verb} {}",
                        lowered(&self.resource_name(resource))
                    ));
                    previous = Some(resource);
                }
                RoleRules::Converter { input, output, .. } => {
                    let verb = if one { "turns" } else { "turn" };
                    let what = if previous == Some(input) {
                        "it".to_owned()
                    } else {
                        self.short(input)
                    };
                    clauses.push(format!(
                        "{subject} {verb} {what} into {}",
                        self.short(output)
                    ));
                    previous = Some(output);
                }
                RoleRules::Shipyard { .. } => {}
            }
        }
        (!clauses.is_empty()).then(|| and_list(&clauses))
    }

    /// The welcome note (§4.1, §10.5).
    #[must_use]
    pub fn welcome(&self, home: u64) -> String {
        let yard = self.a_shipyard_or_none();
        match (self.homeworld_clauses(false), yard) {
            (Some(c), Some(y)) => format!(
                "Welcome. Planet #{home} is your homeworld: {c}. Build more, then {y} to make ships."
            ),
            (Some(c), None) => {
                format!("Welcome. Planet #{home} is your homeworld: {c}. Build more.")
            }
            (None, Some(y)) => format!(
                "Welcome. Planet #{home} is your homeworld. Build on it, then {y} to make ships."
            ),
            (None, None) => format!("Welcome. Planet #{home} is your homeworld. Build on it."),
        }
    }

    fn a_shipyard_or_none(&self) -> Option<String> {
        self.rules
            .buildings
            .iter()
            .any(|b| matches!(b.role, RoleRules::Shipyard { .. }))
            .then(|| self.a_shipyard())
    }

    /// The landing's "You start with …" paragraph (phase6-ux §3, §10.5).
    #[must_use]
    pub fn landing_start(&self) -> String {
        let spend = format!(
            "Spend the {} on more buildings and {}, then send {} to claim new planets, with {} to supply them, because a new colony starts empty.",
            self.shorts_and(&self.building_cost_resources()),
            self.a_shipyard(),
            self.colonizers_or(),
            self.carriers_list("or")
        );
        match self.homeworld_clauses(true) {
            Some(c) => format!("You start with a homeworld {c}. {spend}"),
            None => spend,
        }
    }
}

fn slowed_or_halted(s: FlowStatus) -> &'static str {
    if s == FlowStatus::Throttled {
        "slowed"
    } else {
        "halted"
    }
}

/// §10.3's words when `/rules` failed: a list that needs the catalog.
pub const A_COLONIZER: &str = "a ship that can colonize";
/// §10.3.
pub const A_CARRIER: &str = "a ship with a hold";
/// §10.3.
pub const CARRIERS: &str = "ships with a hold";
/// §10.3.
pub const A_SHIPYARD: &str = "a building that builds ships";

mod page;

#[cfg(test)]
mod tests;
