//! The pre-catalog engine's serialized types, frozen, and a strict mapping onto the catalog
//! engine (slice 72 PR 2b, D-091; PROPOSAL §2.7; tests/oracle/pre-catalog/README.md, "What PR 2
//! must do").
//!
//! The oracle's recording (PR 0, D-089) holds what the engine before the catalog read and wrote:
//! Worlds as JSON dumps and format-1 hashes, commands, events and rejections. The types below
//! are copies of the ones the engine had at 67579df that the catalog changed, field for field
//! and in the same order, so they read the recording and write its bytes again. The types the
//! catalog left unchanged (ids, players, positions, quantities, fleet states, the queue) are the
//! engine's own.
//!
//! The mapping is test-only and strict. Forward, a pre-catalog value becomes Rules v0's ids, and
//! the World passes the engine's own deserialization, `check_links` included. Backward, the
//! engine's value must be exactly representable: a resource, kind, delivery or rejection
//! outside v0's is [`Unmapped`], never dropped or renamed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use voidforge_core::command as now_command;
use voidforge_core::key::Key;
use voidforge_core::quantity::Quantity;
use voidforge_core::state::{
    self as now, BuildingId, FleetId, FleetState, Mission, PlanetId, Player, PlayerId, Position,
    QueueEntry, ScheduledEvent, ShipBuildId, ShipBuildStatus, ShipId, ShipLocation,
};

use crate::v0;

/// A catalog value the pre-catalog types have no place for.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not representable before the catalog: {0}")]
pub struct Unmapped(pub String);

fn unmapped(what: impl Into<String>) -> Unmapped {
    Unmapped(what.into())
}

// --- The frozen types (voidforge-core at 67579df) ---

/// A planet and what is on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
    missing_docs,
    reason = "a frozen copy; the fields are the pre-catalog engine's"
)]
pub struct Planet {
    pub id: PlanetId,
    pub position: Position,
    pub owner: Option<PlayerId>,
    pub slots: u32,
    pub ore_cap_g: i64,
    pub ingot_cap_g: i64,
    pub ore: Quantity,
    pub ingots: Quantity,
    pub buildings: BTreeSet<BuildingId>,
    pub roster: BTreeSet<ShipId>,
    pub version: u64,
    pub next_event: Option<ScheduledEvent>,
}

/// Drill, Refinery or Shipyard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum BuildingKind {
    Drill,
    Refinery,
    Shipyard,
}

/// A building's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum BuildingState {
    UnderConstruction {
        delivered: Quantity,
        cost_g: i64,
        rated_g_per_h: i64,
    },
    Operational,
    Demolishing {
        ends_at_ms: i64,
    },
}

/// A building on a planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct Building {
    pub id: BuildingId,
    pub planet: PlanetId,
    pub kind: BuildingKind,
    pub state: BuildingState,
}

/// Colony Ship or Cargo Vessel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum ShipKind {
    ColonyShip,
    CargoVessel,
}

/// A ship being built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct ShipBuild {
    pub id: ShipBuildId,
    pub shipyard: BuildingId,
    pub kind: ShipKind,
    pub delivered: Quantity,
    pub cost_g: i64,
    pub rated_g_per_h: i64,
    pub status: ShipBuildStatus,
}

/// A finished ship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct Ship {
    pub id: ShipId,
    pub kind: ShipKind,
    pub owner: PlayerId,
    pub location: ShipLocation,
}

/// Cargo: ore and ingots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct Cargo {
    pub ore_g: i64,
    pub ingots_g: i64,
}

/// Ships traveling together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct Fleet {
    pub id: FleetId,
    pub owner: PlayerId,
    pub ships: BTreeSet<ShipId>,
    pub cargo: Cargo,
    pub version: u64,
    pub state: FleetState,
}

/// The World as the pre-catalog engine serialized it (its `WorldData`, in the same order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct World {
    pub time_ms: i64,
    pub rules_version: u32,
    pub seed: u64,
    pub next_id: u64,
    pub players: BTreeMap<PlayerId, Player>,
    pub planets: BTreeMap<PlanetId, Planet>,
    pub buildings: BTreeMap<BuildingId, Building>,
    pub ship_builds: BTreeMap<ShipBuildId, ShipBuild>,
    pub ships: BTreeMap<ShipId, Ship>,
    pub fleets: BTreeMap<FleetId, Fleet>,
    pub homeworld_candidates: Vec<PlanetId>,
    pub queue: BTreeSet<QueueEntry>,
}

/// A player's command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub struct Command {
    pub player: PlayerId,
    pub action: Action,
}

/// What a command asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum Action {
    JoinGame,
    BuildBuilding {
        planet: PlanetId,
        kind: BuildingKind,
    },
    CancelConstruction {
        building: BuildingId,
    },
    DemolishBuilding {
        building: BuildingId,
    },
    QueueShip {
        shipyard: BuildingId,
        kind: ShipKind,
    },
    CancelShipBuild {
        build: ShipBuildId,
    },
    AssembleFleet {
        planet: PlanetId,
        ships: BTreeSet<ShipId>,
        cargo: Cargo,
    },
    SendFleet {
        fleet: FleetId,
        target: PlanetId,
        mission: Mission,
    },
    RecallFleet {
        fleet: FleetId,
    },
    DisbandFleet {
        fleet: FleetId,
    },
    TriggerUnload {
        fleet: FleetId,
    },
}

/// A domain event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum DomainEvent {
    BuildingCompleted {
        planet: PlanetId,
        building: BuildingId,
        kind: BuildingKind,
    },
    ShipCompleted {
        planet: PlanetId,
        shipyard: BuildingId,
        ship: ShipId,
        kind: ShipKind,
    },
    DemolitionCompleted {
        planet: PlanetId,
        building: BuildingId,
        kind: BuildingKind,
    },
    FleetArrived {
        fleet: FleetId,
        planet: PlanetId,
        mission: Mission,
    },
    PlanetColonized {
        planet: PlanetId,
        owner: PlayerId,
        fleet: FleetId,
        ship: ShipId,
    },
    ColonizationFailed {
        planet: PlanetId,
        fleet: FleetId,
    },
    CargoUnloaded {
        planet: PlanetId,
        fleet: FleetId,
        cargo: Cargo,
    },
    FleetRemoved {
        fleet: FleetId,
        planet: PlanetId,
    },
    FleetReturned {
        fleet: FleetId,
        planet: PlanetId,
    },
}

/// The 31 reason codes before the catalog (`unknown_kind` is the catalog's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs, reason = "a frozen copy")]
pub enum Rejection {
    AlreadyJoined,
    NoFreeHomeworld,
    NotJoined,
    UnknownPlanet,
    UnknownBuilding,
    UnknownShipBuild,
    NotOwner,
    NoFreeSlot,
    NotUnderConstruction,
    NotOperational,
    ShipyardHasBuilds,
    NotAShipyard,
    ShipyardNotOperational,
    UnknownFleet,
    UnknownShip,
    NoShips,
    InvalidCargo,
    ShipNotOnRoster,
    InsufficientStock,
    InsufficientCapacity,
    FleetNotStationed,
    FleetNotInTransit,
    AlreadyRecalled,
    SamePlanet,
    NoColonyShip,
    TargetOwned,
    NoCargoVessel,
    TargetNotOwned,
    UnreachableTarget,
    CargoAboard,
    PlanetNotOwned,
}

// --- Forward: the recording onto the catalog engine ---

/// A kind as Rules v0's id.
#[must_use]
pub fn building_kind(k: BuildingKind) -> now::BuildingKind {
    match k {
        BuildingKind::Drill => v0::DRILL,
        BuildingKind::Refinery => v0::REFINERY,
        BuildingKind::Shipyard => v0::SHIPYARD,
    }
}

/// A ship kind as Rules v0's id.
#[must_use]
pub fn ship_kind(k: ShipKind) -> now::ShipKind {
    match k {
        ShipKind::ColonyShip => v0::COLONY_SHIP,
        ShipKind::CargoVessel => v0::CARGO_VESSEL,
    }
}

/// Cargo as the catalog's map. A negative amount is kept, so a command the engine refused
/// before is refused again.
#[must_use]
pub fn cargo(c: Cargo) -> now::Cargo {
    v0::cargo(c.ore_g, c.ingots_g)
}

/// A build's ingot delivery as the catalog's single part.
fn parts(delivered: Quantity, cost_g: i64, rated_g_per_h: i64) -> now::Deliveries {
    BTreeMap::from([(
        v0::INGOT,
        now::Delivery {
            delivered,
            cost_g,
            rated_g_per_h,
        },
    )])
}

/// A command for the catalog engine.
#[must_use]
pub fn command(c: &Command) -> now_command::Command {
    use now_command::Action as A;
    let action = match &c.action {
        Action::JoinGame => A::JoinGame,
        Action::BuildBuilding { planet, kind } => A::BuildBuilding {
            planet: *planet,
            kind: building_kind(*kind),
        },
        Action::CancelConstruction { building } => A::CancelConstruction {
            building: *building,
        },
        Action::DemolishBuilding { building } => A::DemolishBuilding {
            building: *building,
        },
        Action::QueueShip { shipyard, kind } => A::QueueShip {
            shipyard: *shipyard,
            kind: ship_kind(*kind),
        },
        Action::CancelShipBuild { build } => A::CancelShipBuild { build: *build },
        Action::AssembleFleet {
            planet,
            ships,
            cargo: c,
        } => A::AssembleFleet {
            planet: *planet,
            ships: ships.clone(),
            cargo: cargo(*c),
        },
        Action::SendFleet {
            fleet,
            target,
            mission,
        } => A::SendFleet {
            fleet: *fleet,
            target: *target,
            mission: *mission,
        },
        Action::RecallFleet { fleet } => A::RecallFleet { fleet: *fleet },
        Action::DisbandFleet { fleet } => A::DisbandFleet { fleet: *fleet },
        Action::TriggerUnload { fleet } => A::TriggerUnload { fleet: *fleet },
    };
    now_command::Command {
        player: c.player,
        action,
    }
}

/// The catalog's World for a pre-catalog one, through the engine's own deserialization (so
/// `check_links` runs).
///
/// # Errors
/// The engine's refusal, as text.
pub fn world(w: &World) -> Result<now::World, String> {
    let planets: BTreeMap<PlanetId, now::Planet> = w
        .planets
        .iter()
        .map(|(id, p)| {
            (
                *id,
                now::Planet {
                    id: p.id,
                    position: p.position,
                    owner: p.owner,
                    slots: p.slots,
                    caps: BTreeMap::from([(v0::ORE, p.ore_cap_g), (v0::INGOT, p.ingot_cap_g)]),
                    stocks: BTreeMap::from([(v0::ORE, p.ore), (v0::INGOT, p.ingots)]),
                    buildings: p.buildings.clone(),
                    roster: p.roster.clone(),
                    version: p.version,
                    next_event: p.next_event,
                },
            )
        })
        .collect();
    let buildings: BTreeMap<BuildingId, now::Building> = w
        .buildings
        .iter()
        .map(|(id, b)| {
            let state = match b.state {
                BuildingState::UnderConstruction {
                    delivered,
                    cost_g,
                    rated_g_per_h,
                } => now::BuildingState::UnderConstruction {
                    parts: parts(delivered, cost_g, rated_g_per_h),
                },
                BuildingState::Operational => now::BuildingState::Operational,
                BuildingState::Demolishing { ends_at_ms } => {
                    now::BuildingState::Demolishing { ends_at_ms }
                }
            };
            (
                *id,
                now::Building {
                    id: b.id,
                    planet: b.planet,
                    kind: building_kind(b.kind),
                    state,
                },
            )
        })
        .collect();
    let ship_builds: BTreeMap<ShipBuildId, now::ShipBuild> = w
        .ship_builds
        .iter()
        .map(|(id, s)| {
            (
                *id,
                now::ShipBuild {
                    id: s.id,
                    shipyard: s.shipyard,
                    kind: ship_kind(s.kind),
                    parts: parts(s.delivered, s.cost_g, s.rated_g_per_h),
                    status: s.status,
                },
            )
        })
        .collect();
    let ships: BTreeMap<ShipId, now::Ship> = w
        .ships
        .iter()
        .map(|(id, s)| {
            (
                *id,
                now::Ship {
                    id: s.id,
                    kind: ship_kind(s.kind),
                    owner: s.owner,
                    location: s.location,
                },
            )
        })
        .collect();
    let fleets: BTreeMap<FleetId, now::Fleet> = w
        .fleets
        .iter()
        .map(|(id, f)| {
            (
                *id,
                now::Fleet {
                    id: f.id,
                    owner: f.owner,
                    ships: f.ships.clone(),
                    cargo: cargo(f.cargo),
                    version: f.version,
                    state: f.state,
                },
            )
        })
        .collect();
    // The catalog World's serialized form, by field name (player ids are 128-bit, so through
    // text rather than serde_json's Value).
    #[derive(Serialize)]
    struct Now<'a> {
        time_ms: i64,
        rules_version: u32,
        seed: u64,
        next_id: u64,
        players: &'a BTreeMap<PlayerId, Player>,
        planets: BTreeMap<PlanetId, now::Planet>,
        buildings: BTreeMap<BuildingId, now::Building>,
        ship_builds: BTreeMap<ShipBuildId, now::ShipBuild>,
        ships: BTreeMap<ShipId, now::Ship>,
        fleets: BTreeMap<FleetId, now::Fleet>,
        homeworld_candidates: &'a Vec<PlanetId>,
        queue: &'a BTreeSet<QueueEntry>,
    }
    let text = serde_json::to_string(&Now {
        time_ms: w.time_ms,
        rules_version: w.rules_version,
        seed: w.seed,
        next_id: w.next_id,
        players: &w.players,
        planets,
        buildings,
        ship_builds,
        ships,
        fleets,
        homeworld_candidates: &w.homeworld_candidates,
        queue: &w.queue,
    })
    .map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

// --- Backward: the catalog engine's values, exactly as the recording wrote them ---

/// The pre-catalog kind of a catalog building kind.
///
/// # Errors
/// [`Unmapped`] for a kind beyond v0's three.
pub fn building_kind_back(k: now::BuildingKind) -> Result<BuildingKind, Unmapped> {
    match k {
        v0::DRILL => Ok(BuildingKind::Drill),
        v0::REFINERY => Ok(BuildingKind::Refinery),
        v0::SHIPYARD => Ok(BuildingKind::Shipyard),
        other => Err(unmapped(format!("building kind {other:?}"))),
    }
}

/// The pre-catalog kind of a catalog ship kind.
///
/// # Errors
/// [`Unmapped`] for a kind beyond v0's two.
pub fn ship_kind_back(k: now::ShipKind) -> Result<ShipKind, Unmapped> {
    match k {
        v0::COLONY_SHIP => Ok(ShipKind::ColonyShip),
        v0::CARGO_VESSEL => Ok(ShipKind::CargoVessel),
        other => Err(unmapped(format!("ship kind {other:?}"))),
    }
}

/// Pre-catalog cargo.
///
/// # Errors
/// [`Unmapped`] for a resource other than ore and ingots.
pub fn cargo_back(c: &now::Cargo) -> Result<Cargo, Unmapped> {
    if let Some((r, _)) = c.iter().find(|(r, _)| *r != v0::ORE && *r != v0::INGOT) {
        return Err(unmapped(format!("cargo of {r}")));
    }
    Ok(Cargo {
        ore_g: c.get(v0::ORE),
        ingots_g: c.get(v0::INGOT),
    })
}

/// The one ingot delivery of a build.
fn part_back(what: &str, parts: &now::Deliveries) -> Result<now::Delivery, Unmapped> {
    match parts.iter().collect::<Vec<_>>().as_slice() {
        [(r, d)] if **r == v0::INGOT => Ok(**d),
        _ => Err(unmapped(format!(
            "{what} delivers {:?}, not ingots alone",
            parts.keys().collect::<Vec<_>>()
        ))),
    }
}

/// Exactly ore and ingots.
fn pair<T: Copy>(what: &str, m: &BTreeMap<Key, T>) -> Result<(T, T), Unmapped> {
    match (m.len(), m.get(&v0::ORE), m.get(&v0::INGOT)) {
        (2, Some(&ore), Some(&ingots)) => Ok((ore, ingots)),
        _ => Err(unmapped(format!(
            "{what} are {:?}, not ore and ingots",
            m.keys().collect::<Vec<_>>()
        ))),
    }
}

/// A pre-catalog event.
///
/// # Errors
/// [`Unmapped`] for a kind or cargo beyond v0's.
pub fn event_back(e: &now::DomainEvent) -> Result<DomainEvent, Unmapped> {
    use now::DomainEvent as E;
    Ok(match e {
        E::BuildingCompleted {
            planet,
            building,
            kind,
        } => DomainEvent::BuildingCompleted {
            planet: *planet,
            building: *building,
            kind: building_kind_back(*kind)?,
        },
        E::ShipCompleted {
            planet,
            shipyard,
            ship,
            kind,
        } => DomainEvent::ShipCompleted {
            planet: *planet,
            shipyard: *shipyard,
            ship: *ship,
            kind: ship_kind_back(*kind)?,
        },
        E::DemolitionCompleted {
            planet,
            building,
            kind,
        } => DomainEvent::DemolitionCompleted {
            planet: *planet,
            building: *building,
            kind: building_kind_back(*kind)?,
        },
        E::FleetArrived {
            fleet,
            planet,
            mission,
        } => DomainEvent::FleetArrived {
            fleet: *fleet,
            planet: *planet,
            mission: *mission,
        },
        E::PlanetColonized {
            planet,
            owner,
            fleet,
            ship,
        } => DomainEvent::PlanetColonized {
            planet: *planet,
            owner: *owner,
            fleet: *fleet,
            ship: *ship,
        },
        E::ColonizationFailed { planet, fleet } => DomainEvent::ColonizationFailed {
            planet: *planet,
            fleet: *fleet,
        },
        E::CargoUnloaded {
            planet,
            fleet,
            cargo,
        } => DomainEvent::CargoUnloaded {
            planet: *planet,
            fleet: *fleet,
            cargo: cargo_back(cargo)?,
        },
        E::FleetRemoved { fleet, planet } => DomainEvent::FleetRemoved {
            fleet: *fleet,
            planet: *planet,
        },
        E::FleetReturned { fleet, planet } => DomainEvent::FleetReturned {
            fleet: *fleet,
            planet: *planet,
        },
    })
}

/// A pre-catalog rejection: by its reason code, which the catalog kept for all 31.
///
/// # Errors
/// [`Unmapped`] for a code the pre-catalog engine did not have (`unknown_kind`).
pub fn rejection_back(r: now_command::Rejection) -> Result<Rejection, Unmapped> {
    let code = serde_json::to_value(r).map_err(|e| unmapped(e.to_string()))?;
    serde_json::from_value(code.clone()).map_err(|_| unmapped(format!("rejection {code}")))
}

/// A pre-catalog command.
///
/// # Errors
/// [`Unmapped`] for a kind or cargo beyond v0's.
pub fn command_back(c: &now_command::Command) -> Result<Command, Unmapped> {
    use now_command::Action as A;
    let action = match &c.action {
        A::JoinGame => Action::JoinGame,
        A::BuildBuilding { planet, kind } => Action::BuildBuilding {
            planet: *planet,
            kind: building_kind_back(*kind)?,
        },
        A::CancelConstruction { building } => Action::CancelConstruction {
            building: *building,
        },
        A::DemolishBuilding { building } => Action::DemolishBuilding {
            building: *building,
        },
        A::QueueShip { shipyard, kind } => Action::QueueShip {
            shipyard: *shipyard,
            kind: ship_kind_back(*kind)?,
        },
        A::CancelShipBuild { build } => Action::CancelShipBuild { build: *build },
        A::AssembleFleet {
            planet,
            ships,
            cargo,
        } => Action::AssembleFleet {
            planet: *planet,
            ships: ships.clone(),
            cargo: cargo_back(cargo)?,
        },
        A::SendFleet {
            fleet,
            target,
            mission,
        } => Action::SendFleet {
            fleet: *fleet,
            target: *target,
            mission: *mission,
        },
        A::RecallFleet { fleet } => Action::RecallFleet { fleet: *fleet },
        A::DisbandFleet { fleet } => Action::DisbandFleet { fleet: *fleet },
        A::TriggerUnload { fleet } => Action::TriggerUnload { fleet: *fleet },
    };
    Ok(Command {
        player: c.player,
        action,
    })
}

/// The pre-catalog World for a catalog one: what the engine before the catalog would have
/// serialized.
///
/// # Errors
/// [`Unmapped`] for anything beyond v0's resources, kinds and deliveries.
pub fn world_back(w: &now::World) -> Result<World, Unmapped> {
    let mut planets = BTreeMap::new();
    for (id, p) in &w.planets {
        let (ore_cap_g, ingot_cap_g) = pair(&format!("planet {}'s caps", id.0), &p.caps)?;
        let (ore, ingots) = pair(&format!("planet {}'s stocks", id.0), &p.stocks)?;
        planets.insert(
            *id,
            Planet {
                id: p.id,
                position: p.position,
                owner: p.owner,
                slots: p.slots,
                ore_cap_g,
                ingot_cap_g,
                ore,
                ingots,
                buildings: p.buildings.clone(),
                roster: p.roster.clone(),
                version: p.version,
                next_event: p.next_event,
            },
        );
    }
    let mut buildings = BTreeMap::new();
    for (id, b) in &w.buildings {
        let state = match &b.state {
            now::BuildingState::UnderConstruction { parts } => {
                let d = part_back(&format!("building {}", id.0), parts)?;
                BuildingState::UnderConstruction {
                    delivered: d.delivered,
                    cost_g: d.cost_g,
                    rated_g_per_h: d.rated_g_per_h,
                }
            }
            now::BuildingState::Operational => BuildingState::Operational,
            now::BuildingState::Demolishing { ends_at_ms } => BuildingState::Demolishing {
                ends_at_ms: *ends_at_ms,
            },
        };
        buildings.insert(
            *id,
            Building {
                id: b.id,
                planet: b.planet,
                kind: building_kind_back(b.kind)?,
                state,
            },
        );
    }
    let mut ship_builds = BTreeMap::new();
    for (id, s) in &w.ship_builds {
        let d = part_back(&format!("ship build {}", id.0), &s.parts)?;
        ship_builds.insert(
            *id,
            ShipBuild {
                id: s.id,
                shipyard: s.shipyard,
                kind: ship_kind_back(s.kind)?,
                delivered: d.delivered,
                cost_g: d.cost_g,
                rated_g_per_h: d.rated_g_per_h,
                status: s.status,
            },
        );
    }
    let mut ships = BTreeMap::new();
    for (id, s) in &w.ships {
        ships.insert(
            *id,
            Ship {
                id: s.id,
                kind: ship_kind_back(s.kind)?,
                owner: s.owner,
                location: s.location,
            },
        );
    }
    let mut fleets = BTreeMap::new();
    for (id, f) in &w.fleets {
        fleets.insert(
            *id,
            Fleet {
                id: f.id,
                owner: f.owner,
                ships: f.ships.clone(),
                cargo: cargo_back(&f.cargo)?,
                version: f.version,
                state: f.state,
            },
        );
    }
    Ok(World {
        time_ms: w.time_ms,
        rules_version: w.rules_version,
        seed: w.seed,
        next_id: w.next_id,
        players: w.players.clone(),
        planets,
        buildings,
        ship_builds,
        ships,
        fleets,
        homeworld_candidates: w.homeworld_candidates.clone(),
        queue: w.queue().clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WorldBuilder, v0_rules};

    const P: PlayerId = PlayerId(7);
    const FACTORY: Key = Key::from_static("factory");
    const COAL: Key = Key::from_static("coal");

    /// Every kind maps forward and back to itself; an id outside the table is refused.
    #[test]
    fn every_kind_round_trips_and_an_unknown_id_is_unmapped() {
        for k in [
            BuildingKind::Drill,
            BuildingKind::Refinery,
            BuildingKind::Shipyard,
        ] {
            assert_eq!(building_kind_back(building_kind(k)), Ok(k));
        }
        for k in [ShipKind::ColonyShip, ShipKind::CargoVessel] {
            assert_eq!(ship_kind_back(ship_kind(k)), Ok(k));
        }
        assert!(building_kind_back(now::BuildingKind(FACTORY)).is_err());
        assert!(ship_kind_back(now::ShipKind(FACTORY)).is_err());
        // A building id is not a ship id, nor the reverse.
        assert!(ship_kind_back(now::ShipKind(v0::DRILL.0)).is_err());
        assert!(building_kind_back(now::BuildingKind(v0::COLONY_SHIP.0)).is_err());
    }

    /// Every action, with every mission, round trips; legacy cargo keeps its sign, so a refused
    /// command is refused again.
    #[test]
    fn every_action_round_trips() {
        let cargo = Cargo {
            ore_g: -1,
            ingots_g: 5,
        };
        let mut actions = vec![
            Action::JoinGame,
            Action::CancelConstruction {
                building: BuildingId(2),
            },
            Action::DemolishBuilding {
                building: BuildingId(2),
            },
            Action::CancelShipBuild {
                build: ShipBuildId(3),
            },
            Action::AssembleFleet {
                planet: PlanetId(1),
                ships: BTreeSet::from([ShipId(4), ShipId(5)]),
                cargo,
            },
            Action::RecallFleet { fleet: FleetId(6) },
            Action::DisbandFleet { fleet: FleetId(6) },
            Action::TriggerUnload { fleet: FleetId(6) },
        ];
        for kind in [
            BuildingKind::Drill,
            BuildingKind::Refinery,
            BuildingKind::Shipyard,
        ] {
            actions.push(Action::BuildBuilding {
                planet: PlanetId(1),
                kind,
            });
        }
        for kind in [ShipKind::ColonyShip, ShipKind::CargoVessel] {
            actions.push(Action::QueueShip {
                shipyard: BuildingId(2),
                kind,
            });
        }
        for mission in [Mission::Colonize, Mission::Transport, Mission::Move] {
            actions.push(Action::SendFleet {
                fleet: FleetId(6),
                target: PlanetId(9),
                mission,
            });
        }
        for action in actions {
            let c = Command { player: P, action };
            assert_eq!(command_back(&command(&c)), Ok(c));
        }
        assert_eq!(cargo_back(&super::cargo(cargo)), Ok(cargo));
    }

    /// Every event round trips through the catalog's events; cargo of another resource is
    /// unmapped.
    #[test]
    fn every_event_round_trips() {
        let events = [
            DomainEvent::BuildingCompleted {
                planet: PlanetId(1),
                building: BuildingId(2),
                kind: BuildingKind::Refinery,
            },
            DomainEvent::ShipCompleted {
                planet: PlanetId(1),
                shipyard: BuildingId(2),
                ship: ShipId(3),
                kind: ShipKind::CargoVessel,
            },
            DomainEvent::DemolitionCompleted {
                planet: PlanetId(1),
                building: BuildingId(2),
                kind: BuildingKind::Shipyard,
            },
            DomainEvent::FleetArrived {
                fleet: FleetId(4),
                planet: PlanetId(1),
                mission: Mission::Transport,
            },
            DomainEvent::PlanetColonized {
                planet: PlanetId(1),
                owner: P,
                fleet: FleetId(4),
                ship: ShipId(3),
            },
            DomainEvent::ColonizationFailed {
                planet: PlanetId(1),
                fleet: FleetId(4),
            },
            DomainEvent::CargoUnloaded {
                planet: PlanetId(1),
                fleet: FleetId(4),
                cargo: Cargo {
                    ore_g: 3,
                    ingots_g: 0,
                },
            },
            DomainEvent::FleetRemoved {
                fleet: FleetId(4),
                planet: PlanetId(1),
            },
            DomainEvent::FleetReturned {
                fleet: FleetId(4),
                planet: PlanetId(1),
            },
        ];
        for e in events {
            // Forward through the frozen JSON, as the recording holds it, and back.
            let now: now::DomainEvent = forward_event(&e);
            assert_eq!(event_back(&now), Ok(e));
        }
        let coal = now::DomainEvent::CargoUnloaded {
            planet: PlanetId(1),
            fleet: FleetId(4),
            cargo: now::Cargo::new([(COAL, 1)]),
        };
        assert!(event_back(&coal).is_err());
    }

    /// The catalog's event for a frozen one (the engine makes these; the test builds them).
    fn forward_event(e: &DomainEvent) -> now::DomainEvent {
        use now::DomainEvent as E;
        match *e {
            DomainEvent::BuildingCompleted {
                planet,
                building,
                kind,
            } => E::BuildingCompleted {
                planet,
                building,
                kind: building_kind(kind),
            },
            DomainEvent::ShipCompleted {
                planet,
                shipyard,
                ship,
                kind,
            } => E::ShipCompleted {
                planet,
                shipyard,
                ship,
                kind: ship_kind(kind),
            },
            DomainEvent::DemolitionCompleted {
                planet,
                building,
                kind,
            } => E::DemolitionCompleted {
                planet,
                building,
                kind: building_kind(kind),
            },
            DomainEvent::FleetArrived {
                fleet,
                planet,
                mission,
            } => E::FleetArrived {
                fleet,
                planet,
                mission,
            },
            DomainEvent::PlanetColonized {
                planet,
                owner,
                fleet,
                ship,
            } => E::PlanetColonized {
                planet,
                owner,
                fleet,
                ship,
            },
            DomainEvent::ColonizationFailed { planet, fleet } => {
                E::ColonizationFailed { planet, fleet }
            }
            DomainEvent::CargoUnloaded {
                planet,
                fleet,
                cargo: c,
            } => E::CargoUnloaded {
                planet,
                fleet,
                cargo: cargo(c),
            },
            DomainEvent::FleetRemoved { fleet, planet } => E::FleetRemoved { fleet, planet },
            DomainEvent::FleetReturned { fleet, planet } => E::FleetReturned { fleet, planet },
        }
    }

    /// The 31 pre-catalog codes map back by name; the catalog's `unknown_kind` is unmapped.
    #[test]
    fn rejections_map_by_code_and_unknown_kind_is_unmapped() {
        assert_eq!(
            rejection_back(now_command::Rejection::NotAShipyard),
            Ok(Rejection::NotAShipyard)
        );
        assert_eq!(
            rejection_back(now_command::Rejection::PlanetNotOwned),
            Ok(Rejection::PlanetNotOwned)
        );
        assert!(rejection_back(now_command::Rejection::UnknownKind).is_err());
    }

    /// The frozen types read only the legacy shapes: catalog-shaped cargo or kinds in a
    /// recorded command, event or World are refused, never coerced.
    #[test]
    fn the_frozen_types_refuse_the_catalogs_shapes() {
        let legacy = r#"{"player":7,"action":{"assemble_fleet":{"planet":1,"ships":[4],"cargo":{"ore_g":0,"ingots_g":5}}}}"#;
        assert!(serde_json::from_str::<Command>(legacy).is_ok());
        let catalog = r#"{"player":7,"action":{"assemble_fleet":{"planet":1,"ships":[4],"cargo":{"iron_ingot":5}}}}"#;
        assert!(serde_json::from_str::<Command>(catalog).is_err());
        let kind = r#"{"player":7,"action":{"build_building":{"planet":1,"kind":"drill"}}}"#;
        assert!(serde_json::from_str::<Command>(kind).is_err());
        let event = r#"{"CargoUnloaded":{"planet":1,"fleet":4,"cargo":{"iron_ore":3}}}"#;
        assert!(serde_json::from_str::<DomainEvent>(event).is_err());
        let fleet = r#"{"id":4,"owner":7,"ships":[3],"cargo":{"iron_ore":3},"version":0,"state":{"Stationed":{"at":1}}}"#;
        assert!(serde_json::from_str::<Fleet>(fleet).is_err());
    }

    /// A World built by the catalog engine maps back and forward to itself; one holding anything
    /// v0 lacks is unmapped, at the field that holds it.
    #[test]
    fn a_world_round_trips_and_anything_beyond_v0_is_unmapped() {
        let mut b = WorldBuilder::with_rules(v0_rules());
        let home = b.player(P);
        b.construction(home, v0::DRILL, 0);
        let yard = b.building(home, v0::SHIPYARD, now::BuildingState::Operational);
        b.ship_build(yard, v0::COLONY_SHIP, ShipBuildStatus::Active);
        b.demolition(home, v0::REFINERY);
        let w = b.build();
        let frozen = world_back(&w).unwrap();
        assert_eq!(world(&frozen).as_ref(), Ok(&w));

        let mut extra = w.clone();
        let planet = extra.planets.get_mut(&home).unwrap();
        planet.caps.insert(COAL, 10);
        assert!(world_back(&extra).unwrap_err().0.contains("caps"));
        let mut extra = w.clone();
        let planet = extra.planets.get_mut(&home).unwrap();
        planet.stocks.insert(COAL, Quantity::new(0, 0, 0));
        assert!(world_back(&extra).unwrap_err().0.contains("stocks"));
        let mut missing = w.clone();
        missing
            .planets
            .get_mut(&home)
            .unwrap()
            .stocks
            .remove(&v0::ORE);
        assert!(world_back(&missing).unwrap_err().0.contains("stocks"));
        let mut foreign = w.clone();
        let ship = foreign.ships.values_mut().next();
        assert!(ship.is_none(), "the builder's world has no ships to rename");
        foreign.buildings.values_mut().next().unwrap().kind = now::BuildingKind(FACTORY);
        assert!(world_back(&foreign).unwrap_err().0.contains("factory"));

        let mut two_parts = w.clone();
        let site = two_parts
            .buildings
            .values_mut()
            .find(|b| matches!(b.state, now::BuildingState::UnderConstruction { .. }))
            .unwrap();
        if let now::BuildingState::UnderConstruction { parts } = &mut site.state {
            parts.insert(v0::ORE, parts[&v0::INGOT]);
        }
        assert!(
            world_back(&two_parts)
                .unwrap_err()
                .0
                .contains("not ingots alone")
        );
    }
}
