//! `GET /rules` (P4.1r, D-058; the catalog view since slice 72 PR 3, D-092): the rules the
//! universe runs, so a client can name every kind and resource and say what a choice costs. It
//! lists the catalog's resources, buildings (by role) and ships (by capability) with their
//! display names, each list already in display order: the catalog's `order` ascending, ties by
//! id, entries without an `order` last (phase4-ux §10.1). Units are D-045's (grams,
//! milliseconds, distance units per hour). Worldgen is left out: it's a seed-time detail (the
//! advisor's A1).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::wire::{BuildingType, ResourceId, ShipType};

/// `GET /rules`: the rules the running universe was loaded with. Public, and the same for every
/// player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RulesView {
    /// The rules version the universe was seeded with.
    pub version: u32,
    /// The rules' name, such as `v0` or `v0-fast` (the fast test rules).
    pub name: String,
    /// The rules hash the universe is pinned to (`vf-rules-hash/1`, D-088), as lowercase hex.
    pub rules_hash: String,
    /// Building slots per planet.
    pub slots: u32,
    /// Points per planet owned.
    pub planet_score: i64,
    /// Every resource, in display order.
    pub resources: Vec<ResourceRules>,
    /// Every building kind, in display order.
    pub buildings: Vec<BuildingRules>,
    /// Every ship kind, in display order.
    pub ships: Vec<ShipRules>,
    /// What every player starts with on their homeworld.
    pub homeworld: HomeworldRules,
}

/// How a kind or a resource is named (phase4-ux §10.1 says which form goes where). The
/// catalog's optional forms are filled in: a missing plural or short is the name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Names {
    /// The name, such as `Iron ingots` or `Cargo Vessel`.
    pub name: String,
    /// The plural, such as `Cargo Vessels`.
    pub plural: String,
    /// The short form used in amounts, such as `ingots`.
    pub short: String,
    /// The description, possibly empty.
    pub description: String,
    /// The display order; null when the catalog gives none (listed last).
    #[schema(required = true)]
    #[serde(deserialize_with = "Option::deserialize")]
    pub order: Option<i64>,
}

/// A resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourceRules {
    /// Its id.
    pub id: ResourceId,
    /// Its names.
    pub names: Names,
    /// The most a planet holds, in grams.
    pub cap_g: i64,
    /// Points for holding it.
    pub score: MassPointsRules,
}

/// A building kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildingRules {
    /// Its id.
    pub id: BuildingType,
    /// Its names.
    pub names: Names,
    /// Grams of each resource it costs, drawn evenly over the build time.
    pub cost: BTreeMap<ResourceId, i64>,
    /// How long it takes to build, in milliseconds.
    pub build_time_ms: i64,
    /// How long it takes to demolish, in milliseconds.
    pub demolition_time_ms: i64,
    /// Points per one owned.
    pub score: i64,
    /// What it does.
    pub role: RoleRules,
}

/// What a building does: exactly one role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoleRules {
    /// Produces a resource from nothing.
    Extractor {
        /// What it produces.
        resource: ResourceId,
        /// Grams per hour.
        rate_g_per_h: i64,
    },
    /// Turns `a` grams of `input` into `b` grams of `output`.
    Converter {
        /// What it takes.
        input: ResourceId,
        /// Grams of input per batch.
        a: i64,
        /// What it makes.
        output: ResourceId,
        /// Grams of output per batch.
        b: i64,
        /// The input it takes, in grams per hour.
        intake_g_per_h: i64,
        /// The output it makes at that intake, in grams per hour.
        output_g_per_h: i64,
    },
    /// Builds ships.
    Shipyard {
        /// Ships it builds at once.
        parallel_builds: u32,
    },
}

/// A ship kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ShipRules {
    /// Its id.
    pub id: ShipType,
    /// Its names.
    pub names: Names,
    /// Grams of each resource it costs, drawn evenly over the build time.
    pub cost: BTreeMap<ResourceId, i64>,
    /// How long it takes to build, in milliseconds.
    pub build_time_ms: i64,
    /// Its speed, in distance units per hour.
    pub speed_du_per_h: i64,
    /// The cargo it carries, in grams; 0 carries nothing.
    pub cargo_capacity_g: i64,
    /// Whether it founds a colony (and is consumed doing so).
    pub colonizes: bool,
    /// Points per one owned.
    pub score: i64,
}

/// A homeworld at the start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HomeworldRules {
    /// Operational buildings of each kind.
    pub buildings: BTreeMap<BuildingType, u32>,
    /// Grams of each resource in storage.
    pub stocks: BTreeMap<ResourceId, i64>,
}

/// Points for a stock: `points` for every whole `per_g` grams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MassPointsRules {
    /// The points.
    pub points: i64,
    /// Per this many grams.
    pub per_g: i64,
}
