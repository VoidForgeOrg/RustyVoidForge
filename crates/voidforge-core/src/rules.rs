//! Typed rules: the game's numbers as data (Architectural Design, State model: "Rules are data
//! in one versioned table"; decision log D-020), in the catalog's shape since slice 72 PR 2b
//! (D-091).
//!
//! Every mass is in grams, every duration in milliseconds, every rate in grams per hour, and
//! every distance in distance units, fixed-point thousandths of a world unit (speeds in distance
//! units per hour). Resources, buildings and ships are keyed by their catalog ids; what a building
//! does is its [`Role`], and what a ship can do is its capabilities. The core never names a
//! particular id. `voidforge-rules` loads a rule set into these types and calls
//! [`Rules::validate`]; code that builds rules by hand, such as tests, should validate them too.

use std::collections::BTreeMap;

use crate::key::Key;
use crate::quantity::MS_PER_HOUR;
use crate::state::{BuildingKind, ShipKind};

/// Grams per metric ton; the game design writes masses in tons.
pub const GRAMS_PER_TON: i64 = 1_000_000;

/// Distance units per world unit: coordinates, distances and speeds are fixed-point with three
/// decimals (decision log D-021). The game design's "10 units per hour" is 10,000 per hour here.
pub const DISTANCE_UNITS_PER_WORLD_UNIT: i64 = 1_000;

/// Grams of each resource, by id: costs, stocks and cargo.
pub type Amounts = BTreeMap<Key, i64>;

/// One complete, versioned rule set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// Identifies the rule set in log records and snapshots; replay refuses a mismatch.
    pub version: u32,
    /// A human-readable name such as `v0` or `v0-fast`.
    pub name: String,
    /// The rule set's `vf-rules-hash/1`, which a universe is pinned to from its first snapshot
    /// (D-091; PROPOSAL §2.5): set by the loader from the catalog the rules came from. The engine
    /// never reads it, and nothing recomputes it, so rules edited in a test keep their set's
    /// pin. Rules with no catalog behind them (the core's own tests, the legacy test parser)
    /// carry zeros.
    pub hash: [u8; 32],
    /// Building slots on every planet.
    pub slots: u32,
    /// Every resource, by id.
    pub resources: BTreeMap<Key, ResourceSpec>,
    /// Every building, by id.
    pub buildings: BTreeMap<BuildingKind, BuildingSpec>,
    /// Every ship, by id.
    pub ships: BTreeMap<ShipKind, ShipSpec>,
    /// What a new player's homeworld starts with.
    pub homeworld: HomeworldSpec,
    /// Points per owned planet.
    pub planet_score: i64,
    /// Parameters for world generation (Technical Plan, P1.12 defaults).
    pub worldgen: WorldgenSpec,
}

/// A resource: a stock on every planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceSpec {
    /// The most a planet's stock holds.
    pub planet_cap_g: i64,
    /// Points per `per_g` grams held.
    pub score: MassPoints,
}

/// Points for a held mass: `points` per whole `per_g` grams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MassPoints {
    /// Points per unit.
    pub points: i64,
    /// Grams per unit: positive.
    pub per_g: i64,
}

/// What a building does once operational.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Extracts `resource` at a rated rate.
    Extractor {
        /// What it extracts.
        resource: Key,
        /// Its rated rate.
        rate_g_per_h: i64,
    },
    /// Turns `a` grams of `input` into `b` grams of `output`, taking in at most a rated intake.
    Converter {
        /// What it takes in.
        input: Key,
        /// Input grams per batch: positive.
        a: i64,
        /// What it makes.
        output: Key,
        /// Output grams per batch: positive.
        b: i64,
        /// Its rated intake.
        intake_g_per_h: i64,
    },
    /// Builds ships, `parallel_builds` at a time.
    Shipyard {
        /// Builds drawing at once.
        parallel_builds: u32,
    },
}

/// A building.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingSpec {
    /// What it costs, by resource, drawn evenly over its build time.
    pub cost: Amounts,
    /// How long it takes to build.
    pub build_time_ms: i64,
    /// How long it takes to demolish.
    pub demolition_time_ms: i64,
    /// Points while it stands, operational.
    pub score: i64,
    /// What it does.
    pub role: Role,
}

/// A ship.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipSpec {
    /// What it costs, by resource, drawn evenly over its build time.
    pub cost: Amounts,
    /// How long it takes to build.
    pub build_time_ms: i64,
    /// Its speed.
    pub speed_du_per_h: i64,
    /// The cargo it carries: 0 for a ship that colonizes (D-027).
    pub cargo_capacity_g: i64,
    /// Whether it colonizes an unowned planet, consumed on use.
    pub colonizes: bool,
    /// Points while it exists.
    pub score: i64,
}

/// What a new player's homeworld starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeworldSpec {
    /// Operational buildings, by kind.
    pub buildings: BTreeMap<BuildingKind, u32>,
    /// Stocks, by resource; a resource not named starts empty.
    pub stocks: Amounts,
}

/// The rate at which a build draws `cost_g` over `build_time_ms`: `None` unless that is an exact
/// whole number of grams per hour within 64 bits, so a build fed at this rate takes exactly its
/// build time. Validated rules always have one, for every resource of every cost.
#[must_use]
pub fn build_rate_g_per_h(cost_g: i64, build_time_ms: i64) -> Option<i64> {
    if build_time_ms <= 0 {
        return None;
    }
    // An i64 times MS_PER_HOUR (< 2^22) is below 2^85 (D-032).
    let scaled = i128::from(cost_g).strict_mul(i128::from(MS_PER_HOUR));
    let time = i128::from(build_time_ms);
    // time is positive, checked above (D-032).
    if scaled.strict_rem(time) != 0 {
        return None;
    }
    i64::try_from(scaled.strict_div(time)).ok()
}

impl BuildingSpec {
    /// The building's draw rate per resource of its cost (see [`build_rate_g_per_h`]).
    #[must_use]
    pub fn rates(&self) -> Amounts {
        rates(&self.cost, self.build_time_ms)
    }
}

impl ShipSpec {
    /// The ship's draw rate per resource of its cost (see [`build_rate_g_per_h`]).
    #[must_use]
    pub fn rates(&self) -> Amounts {
        rates(&self.cost, self.build_time_ms)
    }
}

fn rates(cost: &Amounts, build_time_ms: i64) -> Amounts {
    cost.iter()
        .map(|(r, &g)| (*r, build_rate_g_per_h(g, build_time_ms).unwrap_or_default()))
        .collect()
}

/// World generation parameters (Technical Plan, P1.12 defaults, stored as rules data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldgenSpec {
    /// Planets generated per expected player.
    pub planets_per_expected_player: u32,
    /// Edge of the cube the planets are spread through, in distance units.
    pub cube_size_du: i64,
    /// Minimum distance between any two planets, in distance units.
    pub min_planet_spacing_du: i64,
    /// Minimum distance between homeworld candidates, in distance units.
    pub homeworld_min_spacing_du: i64,
    /// Radius within which a homeworld candidate needs neighbors, in distance units.
    pub homeworld_neighbor_radius_du: i64,
    /// Planets a homeworld candidate needs within that radius.
    pub homeworld_min_neighbors: u32,
}

/// The largest worldgen distance supported, in distance units: 10^12, a billion world units. It
/// keeps every feasibility product exact in i128 (D-031); the defaults are a million times smaller.
pub const MAX_WORLDGEN_DU: i64 = 1_000_000_000_000;

/// A rules value that breaks an invariant, naming the field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("rules field `{field}`: {problem}")]
pub struct RulesError {
    /// The field's path, as in the rule set, for example `buildings.drill.cost.iron_ingot`.
    pub field: String,
    /// What is wrong with it.
    pub problem: String,
}

impl Rules {
    /// The resource's planet cap, or 0 for an id the rules don't have.
    #[must_use]
    pub fn cap_g(&self, resource: Key) -> i64 {
        self.resources.get(&resource).map_or(0, |r| r.planet_cap_g)
    }

    /// Checks every invariant the engine relies on. Fails on the first broken one. The rules
    /// crate's loader checks the authoring rules (the narrowed model, units, names) first.
    ///
    /// # Errors
    /// [`RulesError`], naming the field.
    pub fn validate(&self) -> Result<(), RulesError> {
        if self.name.trim().is_empty() {
            return Err(problem("name", "must not be empty"));
        }
        positive("planet.slots", i64::from(self.slots))?;
        not_negative("scoring.planet", self.planet_score)?;
        if self.resources.is_empty() {
            return Err(problem("resources", "the game needs at least one resource"));
        }
        for (id, r) in &self.resources {
            positive(format!("resources.{id}.planet_cap"), r.planet_cap_g)?;
            not_negative(format!("resources.{id}.score.points"), r.score.points)?;
            positive(format!("resources.{id}.score.per"), r.score.per_g)?;
        }
        let known = |field: String, r: &Key| {
            if self.resources.contains_key(r) {
                Ok(())
            } else {
                Err(problem(field, format!("unknown resource \"{r}\"")))
            }
        };
        let costs = |path: String, cost: &Amounts, build_time_ms: i64| -> Result<(), RulesError> {
            positive(format!("{path}.build_time"), build_time_ms)?;
            if cost.is_empty() {
                return Err(problem(format!("{path}.cost"), "must cost something"));
            }
            for (r, &g) in cost {
                known(format!("{path}.cost"), r)?;
                positive(format!("{path}.cost.{r}"), g)?;
                if build_rate_g_per_h(g, build_time_ms).is_none() {
                    return Err(problem(
                        format!("{path}.cost.{r}"),
                        format!("{g} g over {build_time_ms} ms is not an exact whole rate in g/h"),
                    ));
                }
            }
            Ok(())
        };
        let mut shipyards = 0usize;
        for (id, b) in &self.buildings {
            let path = format!("buildings.{id}");
            costs(path.clone(), &b.cost, b.build_time_ms)?;
            positive(format!("{path}.demolition_time"), b.demolition_time_ms)?;
            not_negative(format!("{path}.score"), b.score)?;
            match b.role {
                Role::Extractor {
                    resource,
                    rate_g_per_h,
                } => {
                    known(format!("{path}.extractor"), &resource)?;
                    positive(format!("{path}.extractor.extracts"), rate_g_per_h)?;
                }
                Role::Converter {
                    input,
                    a,
                    output,
                    b,
                    intake_g_per_h,
                } => {
                    known(format!("{path}.converter.input"), &input)?;
                    known(format!("{path}.converter.output"), &output)?;
                    positive(format!("{path}.converter.recipe"), a)?;
                    positive(format!("{path}.converter.recipe"), b)?;
                    positive(format!("{path}.converter.speed"), intake_g_per_h)?;
                }
                Role::Shipyard { parallel_builds } => {
                    positive(
                        format!("{path}.shipyard.parallel_builds"),
                        i64::from(parallel_builds),
                    )?;
                    // At most usize::MAX buildings.
                    shipyards = shipyards.strict_add(1);
                }
            }
        }
        if shipyards == 0 && !self.ships.is_empty() {
            return Err(problem(
                "buildings",
                "ships need a building with the shipyard role",
            ));
        }
        // The forest shape (PROPOSAL §2.4): each resource made one way, no cycles.
        let mut made: BTreeMap<Key, Option<Key>> = BTreeMap::new();
        for (id, b) in &self.buildings {
            let (output, input) = match b.role {
                Role::Extractor { resource, .. } => (resource, None),
                Role::Converter { input, output, .. } => (output, Some(input)),
                Role::Shipyard { .. } => continue,
            };
            match made.get(&output) {
                Some(other) if *other != input => {
                    return Err(problem(
                        format!("buildings.{id}"),
                        format!(
                            "{output} is made two ways; recipes into one resource must share an input, and a resource is either extracted or converted"
                        ),
                    ));
                }
                _ => {
                    made.insert(output, input);
                }
            }
        }
        for start in made.keys() {
            let mut at = *start;
            let mut steps = 0usize;
            while let Some(Some(input)) = made.get(&at) {
                at = *input;
                steps = steps.strict_add(1);
                if steps > made.len() {
                    return Err(problem(
                        "buildings",
                        format!("{start} is made, through its inputs, from itself"),
                    ));
                }
            }
        }
        for (id, s) in &self.ships {
            let path = format!("ships.{id}");
            costs(path.clone(), &s.cost, s.build_time_ms)?;
            positive(format!("{path}.speed"), s.speed_du_per_h)?;
            not_negative(format!("{path}.cargo_capacity"), s.cargo_capacity_g)?;
            not_negative(format!("{path}.score"), s.score)?;
            // Fleet capacity is the plain sum of every ship's capacity, so a colonizer that
            // carried cargo would let colony fleets carry it (D-027).
            if s.colonizes && s.cargo_capacity_g != 0 {
                return Err(problem(
                    format!("{path}.cargo_capacity"),
                    format!(
                        "a ship that colonizes must carry 0, got {}",
                        s.cargo_capacity_g
                    ),
                ));
            }
        }
        let mut standing = 0i64;
        for (kind, &n) in &self.homeworld.buildings {
            if !self.buildings.contains_key(kind) {
                return Err(problem(
                    "homeworld.buildings",
                    format!("unknown building \"{kind}\""),
                ));
            }
            // A sum of u32 values, at most a few billion, in i64.
            standing = standing.strict_add(i64::from(n));
        }
        if standing > i64::from(self.slots) {
            return Err(problem(
                "homeworld",
                format!(
                    "{standing} starting buildings do not fit in {} slots",
                    self.slots
                ),
            ));
        }
        for (r, &g) in &self.homeworld.stocks {
            known("homeworld.stocks".to_owned(), r)?;
            within(
                format!("homeworld.stocks.{r}"),
                g,
                self.cap_g(*r),
                &format!("resources.{r}.planet_cap"),
            )?;
        }
        validate_worldgen(&self.worldgen)
    }
}

fn validate_worldgen(w: &WorldgenSpec) -> Result<(), RulesError> {
    let world = w;
    positive(
        "worldgen.planets_per_expected_player",
        i64::from(world.planets_per_expected_player),
    )?;
    positive("worldgen.cube_size_du", world.cube_size_du)?;
    positive(
        "worldgen.min_planet_spacing_du",
        world.min_planet_spacing_du,
    )?;
    if world.min_planet_spacing_du >= world.cube_size_du {
        return Err(problem(
            "worldgen.min_planet_spacing_du",
            format!("must be less than cube_size_du ({})", world.cube_size_du),
        ));
    }
    positive(
        "worldgen.homeworld_min_spacing_du",
        world.homeworld_min_spacing_du,
    )?;
    positive(
        "worldgen.homeworld_neighbor_radius_du",
        world.homeworld_neighbor_radius_du,
    )?;
    // Feasibility that does not depend on the player count (D-031); generation checks the
    // rest. World generation places planets on whole world units (D-021).
    for (field, value) in [
        ("worldgen.cube_size_du", world.cube_size_du),
        (
            "worldgen.min_planet_spacing_du",
            world.min_planet_spacing_du,
        ),
        (
            "worldgen.homeworld_min_spacing_du",
            world.homeworld_min_spacing_du,
        ),
        (
            "worldgen.homeworld_neighbor_radius_du",
            world.homeworld_neighbor_radius_du,
        ),
    ] {
        // The supported range keeps every feasibility product exact in i128 (D-031).
        if value > MAX_WORLDGEN_DU {
            return Err(problem(
                field,
                format!("must be at most {MAX_WORLDGEN_DU} (the supported range), got {value}"),
            ));
        }
        if value % DISTANCE_UNITS_PER_WORLD_UNIT != 0 {
            return Err(problem(
                field,
                format!(
                    "must be whole world units (a multiple of {DISTANCE_UNITS_PER_WORLD_UNIT}), got {value}"
                ),
            ));
        }
    }
    let (side, spacing) = (
        i128::from(world.cube_size_du),
        i128::from(world.min_planet_spacing_du),
    );
    let (home, radius) = (
        i128::from(world.homeworld_min_spacing_du),
        i128::from(world.homeworld_neighbor_radius_du),
    );
    if home < spacing {
        return Err(problem(
            "worldgen.homeworld_min_spacing_du",
            format!("must be at least min_planet_spacing_du ({spacing})"),
        ));
    }
    // Every value is at most MAX_WORLDGEN_DU, so these products are exact.
    if home.strict_mul(home) > side.strict_mul(side).strict_mul(3) {
        return Err(problem(
            "worldgen.homeworld_min_spacing_du",
            format!("must not exceed the cube's diagonal (side {side})"),
        ));
    }
    let neighbors = i128::from(world.homeworld_min_neighbors);
    if neighbors > 0 {
        if radius < spacing {
            return Err(problem(
                "worldgen.homeworld_neighbor_radius_du",
                format!(
                    "must be at least min_planet_spacing_du ({spacing}) when neighbors are required"
                ),
            ));
        }
        // Necessary packing bound: balls of radius s/2 around the candidate and its
        // neighbors are disjoint and lie in the ball of radius r + s/2, so
        // (n + 1) × s³ ≤ (2r + s)³. The right side is exact (r, s ≤ MAX_WORLDGEN_DU); a
        // left side beyond i128 is larger still.
        // r, s ≤ MAX_WORLDGEN_DU (10^12): 2r + s < 2^42 and its cube < 2^126 (D-032).
        let reach = radius.strict_mul(2).strict_add(spacing);
        let fits = neighbors
            .strict_add(1)
            .checked_mul(spacing.strict_mul(spacing).strict_mul(spacing))
            .is_some_and(|need| need <= reach.strict_mul(reach).strict_mul(reach));
        if !fits {
            return Err(problem(
                "worldgen.homeworld_min_neighbors",
                format!(
                    "{neighbors} neighbors cannot keep min_planet_spacing_du within homeworld_neighbor_radius_du"
                ),
            ));
        }
    }
    if i128::from(world.planets_per_expected_player) < neighbors.strict_add(1) {
        return Err(problem(
            "worldgen.planets_per_expected_player",
            format!(
                "must be at least 1 + homeworld_min_neighbors ({})",
                neighbors.strict_add(1)
            ),
        ));
    }
    Ok(())
}

fn problem(field: impl Into<String>, problem: impl Into<String>) -> RulesError {
    RulesError {
        field: field.into(),
        problem: problem.into(),
    }
}

fn positive(field: impl Into<String>, value: i64) -> Result<(), RulesError> {
    if value > 0 {
        Ok(())
    } else {
        Err(problem(field, format!("must be positive, got {value}")))
    }
}

fn not_negative(field: impl Into<String>, value: i64) -> Result<(), RulesError> {
    if value >= 0 {
        Ok(())
    } else {
        Err(problem(field, format!("must not be negative, got {value}")))
    }
}

fn within(
    field: impl Into<String>,
    value: i64,
    cap: i64,
    cap_field: &str,
) -> Result<(), RulesError> {
    let field = field.into();
    not_negative(field.clone(), value)?;
    if value > cap {
        return Err(problem(
            field,
            format!("{value} exceeds {cap_field} ({cap})"),
        ));
    }
    Ok(())
}

/// Ids for core's own tests. The core names no id outside tests; these match Rules v0's so the
/// tests read naturally.
#[cfg(test)]
pub(crate) mod ids {
    use crate::key::Key;
    use crate::state::{BuildingKind, ShipKind};

    pub(crate) const ORE: Key = Key::from_static("iron_ore");
    pub(crate) const INGOT: Key = Key::from_static("iron_ingot");
    pub(crate) const DRILL: BuildingKind = BuildingKind(Key::from_static("drill"));
    pub(crate) const REFINERY: BuildingKind = BuildingKind(Key::from_static("refinery"));
    pub(crate) const SHIPYARD: BuildingKind = BuildingKind(Key::from_static("shipyard"));
    pub(crate) const COLONY_SHIP: ShipKind = ShipKind(Key::from_static("colony_ship"));
    pub(crate) const CARGO_VESSEL: ShipKind = ShipKind(Key::from_static("cargo_vessel"));
}

/// A valid rules set for core tests, which cannot read rules files. Its numbers are round test
/// values, not Rules v0; tests of the real files live in voidforge-rules and testkit.
#[cfg(test)]
pub(crate) fn test_rules() -> Rules {
    use ids::*;
    let t = |tons: i64| tons * GRAMS_PER_TON;
    let ingots = |tons: i64| Amounts::from([(INGOT, t(tons))]);
    let building =
        |tons: i64, hours: i64, demolition_h: i64, score: i64, role: Role| BuildingSpec {
            cost: ingots(tons),
            build_time_ms: hours * MS_PER_HOUR,
            demolition_time_ms: demolition_h * MS_PER_HOUR,
            score,
            role,
        };
    let ship =
        |tons: i64, hours: i64, speed: i64, cargo: i64, colonizes: bool, score: i64| ShipSpec {
            cost: ingots(tons),
            build_time_ms: hours * MS_PER_HOUR,
            speed_du_per_h: speed * DISTANCE_UNITS_PER_WORLD_UNIT,
            cargo_capacity_g: t(cargo),
            colonizes,
            score,
        };
    let per_10t = |points: i64| MassPoints {
        points,
        per_g: t(10),
    };
    Rules {
        version: 0,
        name: "core test rules".to_string(),
        hash: [0; 32],
        slots: 8,
        resources: BTreeMap::from([
            (
                ORE,
                ResourceSpec {
                    planet_cap_g: t(10_000),
                    score: per_10t(1),
                },
            ),
            (
                INGOT,
                ResourceSpec {
                    planet_cap_g: t(5_000),
                    score: per_10t(2),
                },
            ),
        ]),
        buildings: BTreeMap::from([
            (
                DRILL,
                building(
                    150,
                    3,
                    1,
                    100,
                    Role::Extractor {
                        resource: ORE,
                        rate_g_per_h: t(10),
                    },
                ),
            ),
            (
                REFINERY,
                building(
                    240,
                    4,
                    1,
                    150,
                    Role::Converter {
                        input: ORE,
                        a: 1,
                        output: INGOT,
                        b: 2,
                        intake_g_per_h: t(8),
                    },
                ),
            ),
            (
                SHIPYARD,
                building(1_200, 12, 2, 500, Role::Shipyard { parallel_builds: 3 }),
            ),
        ]),
        ships: BTreeMap::from([
            (COLONY_SHIP, ship(800, 10, 10, 0, true, 400)),
            (CARGO_VESSEL, ship(300, 4, 15, 500, false, 150)),
        ]),
        homeworld: HomeworldSpec {
            buildings: BTreeMap::from([(DRILL, 1), (REFINERY, 1)]),
            stocks: Amounts::from([(ORE, t(2_000)), (INGOT, t(1_500))]),
        },
        planet_score: 1_000,
        worldgen: WorldgenSpec {
            planets_per_expected_player: 20,
            cube_size_du: 1_000 * DISTANCE_UNITS_PER_WORLD_UNIT,
            min_planet_spacing_du: 10 * DISTANCE_UNITS_PER_WORLD_UNIT,
            homeworld_min_spacing_du: 150 * DISTANCE_UNITS_PER_WORLD_UNIT,
            homeworld_neighbor_radius_du: 100 * DISTANCE_UNITS_PER_WORLD_UNIT,
            homeworld_min_neighbors: 5,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::ids::*;
    use super::*;

    #[test]
    fn the_core_test_rules_are_valid() {
        test_rules().validate().unwrap();
    }

    #[test]
    fn a_build_rate_exists_only_when_exact_and_in_range() {
        assert_eq!(
            build_rate_g_per_h(150 * GRAMS_PER_TON, 3 * MS_PER_HOUR),
            Some(50 * GRAMS_PER_TON)
        );
        assert_eq!(build_rate_g_per_h(1, 7), None);
        assert_eq!(build_rate_g_per_h(1, 0), None);
        assert_eq!(build_rate_g_per_h(i64::MAX, 1), None);
    }

    #[test]
    fn rules_outside_the_model_are_refused() {
        let refused = |change: &dyn Fn(&mut Rules), field: &str| {
            let mut r = test_rules();
            change(&mut r);
            let e = r.validate().unwrap_err();
            assert!(e.field.starts_with(field), "{e}");
        };
        refused(
            &|r| {
                r.ships.get_mut(&COLONY_SHIP).unwrap().cargo_capacity_g = 1;
            },
            "ships.colony_ship.cargo_capacity",
        );
        refused(
            &|r| {
                r.buildings.remove(&SHIPYARD);
            },
            "buildings",
        );
        refused(
            &|r| {
                r.buildings
                    .get_mut(&DRILL)
                    .unwrap()
                    .cost
                    .insert(Key::from_static("gold"), 1);
            },
            "buildings.drill.cost",
        );
        refused(
            &|r| {
                r.buildings.get_mut(&DRILL).unwrap().cost.insert(INGOT, 1);
            },
            "buildings.drill.cost.iron_ingot",
        );
        refused(
            &|r| {
                r.homeworld.buildings.insert(SHIPYARD, 7);
            },
            "homeworld",
        );
        refused(
            &|r| {
                r.homeworld.stocks.insert(ORE, t_plus_one(r));
            },
            "homeworld.stocks.iron_ore",
        );
        // A second extractor of a converted resource makes it two ways.
        refused(
            &|r| {
                r.buildings.insert(
                    BuildingKind(Key::from_static("mine")),
                    BuildingSpec {
                        role: Role::Extractor {
                            resource: INGOT,
                            rate_g_per_h: 1,
                        },
                        ..r.buildings[&DRILL].clone()
                    },
                );
            },
            "buildings.",
        );
        // A converter back from ingots to ore closes a cycle.
        refused(
            &|r| {
                r.buildings.insert(
                    BuildingKind(Key::from_static("smelter")),
                    BuildingSpec {
                        role: Role::Converter {
                            input: INGOT,
                            a: 1,
                            output: ORE,
                            b: 1,
                            intake_g_per_h: 1,
                        },
                        ..r.buildings[&DRILL].clone()
                    },
                );
            },
            "buildings.",
        );
    }

    fn t_plus_one(r: &Rules) -> i64 {
        r.cap_g(ORE) + 1
    }
}
