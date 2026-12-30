//! The kinds the bots choose among, read from `GET /rules` (slice 72 PR 3, D-092): by role and
//! capability, never by name, so a kind added to the catalog is built, queued and flown too.
//! Each list is in the catalog's display order, so on Rules v0 the bots draw as they did when
//! the kinds were fixed.

use voidforge_api_types::rules::{RoleRules, RulesView};
use voidforge_api_types::wire::{BuildingType, ResourceId, ShipType};

/// The kinds of one rule set, by what they do.
#[derive(Debug, Clone)]
pub struct Kinds {
    /// Every building.
    pub buildings: Vec<BuildingType>,
    /// The buildings that build ships.
    pub shipyards: Vec<BuildingType>,
    /// Every ship.
    pub ships: Vec<ShipType>,
    /// The ships that found a colony.
    pub colonizers: Vec<ShipType>,
    /// The ships with a hold: a Transport needs one.
    pub carriers: Vec<ShipType>,
    /// What the bots carry: the first converter's output (on v0, the ingots), else the last
    /// resource.
    pub product: ResourceId,
}

impl Kinds {
    /// The kinds of `rules`.
    ///
    /// # Errors
    /// A rule set the bots can't play: one without a building, a Shipyard, a ship or a
    /// resource (a catalog serve runs always has them, but the bots check what they rely on).
    pub fn of(rules: &RulesView) -> Result<Self, String> {
        let kinds = Self {
            buildings: rules.buildings.iter().map(|b| b.id.clone()).collect(),
            shipyards: rules
                .buildings
                .iter()
                .filter(|b| matches!(b.role, RoleRules::Shipyard { .. }))
                .map(|b| b.id.clone())
                .collect(),
            ships: rules.ships.iter().map(|s| s.id.clone()).collect(),
            colonizers: rules
                .ships
                .iter()
                .filter(|s| s.colonizes)
                .map(|s| s.id.clone())
                .collect(),
            carriers: rules
                .ships
                .iter()
                .filter(|s| s.cargo_capacity_g > 0)
                .map(|s| s.id.clone())
                .collect(),
            product: rules
                .buildings
                .iter()
                .find_map(|b| match &b.role {
                    RoleRules::Converter { output, .. } => Some(output.clone()),
                    _ => None,
                })
                .or_else(|| rules.resources.last().map(|r| r.id.clone()))
                .ok_or_else(|| format!("the rules {} have no resource", rules.name))?,
        };
        if kinds.buildings.is_empty() || kinds.shipyards.is_empty() || kinds.ships.is_empty() {
            return Err(format!(
                "the rules {} have no building, Shipyard or ship to play with",
                rules.name
            ));
        }
        Ok(kinds)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// Rules v0's `/rules` answer, as the server's routes snapshot pins it.
    fn v0() -> Value {
        let snap = include_str!("../../voidforge-server/tests/snapshots/it__routes__rules_v0.snap");
        let body = snap.splitn(3, "---\n").nth(2).expect("an insta snapshot");
        serde_json::from_str(body).expect("the snapshot is the view's JSON")
    }

    fn kinds(v: &Value) -> Kinds {
        Kinds::of(&serde_json::from_value(v.clone()).expect("a rules view")).unwrap()
    }

    fn ids<T: AsRef<str>>(v: impl IntoIterator<Item = T>) -> Vec<String> {
        v.into_iter().map(|t| t.as_ref().to_owned()).collect()
    }

    #[test]
    fn v0_by_role_and_capability_in_display_order() {
        let k = kinds(&v0());
        assert_eq!(
            ids(k.buildings.iter().map(BuildingType::as_str)),
            ["drill", "refinery", "shipyard"]
        );
        assert_eq!(
            ids(k.shipyards.iter().map(BuildingType::as_str)),
            ["shipyard"]
        );
        assert_eq!(
            ids(k.ships.iter().map(ShipType::as_str)),
            ["colony_ship", "cargo_vessel"]
        );
        assert_eq!(
            ids(k.colonizers.iter().map(ShipType::as_str)),
            ["colony_ship"]
        );
        assert_eq!(
            ids(k.carriers.iter().map(ShipType::as_str)),
            ["cargo_vessel"]
        );
        assert_eq!(k.product.as_str(), "iron_ingot");
    }

    #[test]
    fn a_new_ship_is_drawn_and_carries_by_its_hold() {
        let mut v = v0();
        let mut hauler = v["ships"][1].clone();
        hauler["id"] = json!("hauler");
        hauler["cargo_capacity_g"] = json!(900_000_000);
        v["ships"].as_array_mut().unwrap().push(hauler);
        let k = kinds(&v);
        assert_eq!(
            ids(k.ships.iter().map(ShipType::as_str)),
            ["colony_ship", "cargo_vessel", "hauler"]
        );
        assert_eq!(
            ids(k.carriers.iter().map(ShipType::as_str)),
            ["cargo_vessel", "hauler"]
        );
    }

    #[test]
    fn a_set_without_a_shipyard_is_refused() {
        let mut v = v0();
        v["buildings"].as_array_mut().unwrap().pop();
        let view = serde_json::from_value(v).unwrap();
        assert!(Kinds::of(&view).unwrap_err().contains("Shipyard"));
    }
}
