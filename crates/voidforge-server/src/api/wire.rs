//! The core ↔ wire mapping (decision log D-045, D-049): requests in, views and events out. Every
//! match is exhaustive, with no wildcard arm, so a new core variant fails to compile until it's
//! mapped here, as `codes::game_code` does for reason codes.

use std::collections::{BTreeMap, BTreeSet};

use voidforge_api_types::command::CommandRequest;
use voidforge_api_types::error::ErrorCode;
use voidforge_api_types::event::Event;
use voidforge_api_types::view as api;
use voidforge_api_types::wire as w;
use voidforge_host::view::{self as core, BuildingStatus};
use voidforge_host::{
    Action, BuildingKind, Cargo, DomainEvent, FleetState, FlowLabel, Key, Mission, PlayerId, Rules,
    ShipBuildStatus, ShipKind,
};

use super::error::ApiError;
use super::time::{OutOfRange, timestamp};

/// A request's action under the loaded `rules`. Every id the request names must be one `/rules`
/// lists, or it is 400 `malformed_body` naming it, as an unknown kind always was (D-092,
/// RULING-12): checked first, since serde refused one before anything else (R1's N1 on #104).
/// Then the duplicate-ship check (400 `duplicate_ship_ids`). The core's 422 `unknown_kind` is its
/// own defence, for callers that bypass the API.
///
/// # Errors
/// [`ErrorCode::DuplicateShipIds`] or [`ErrorCode::MalformedBody`], with its message.
pub fn action(request: CommandRequest, rules: &Rules) -> Result<Action, ApiError> {
    Ok(match request {
        CommandRequest::BuildBuilding(b) => Action::BuildBuilding {
            planet: voidforge_host::PlanetId(b.planet_id.0),
            kind: building_kind(&b.building_type, rules)?,
        },
        CommandRequest::CancelConstruction(b) => Action::CancelConstruction {
            building: voidforge_host::BuildingId(b.building_id.0),
        },
        CommandRequest::DemolishBuilding(b) => Action::DemolishBuilding {
            building: voidforge_host::BuildingId(b.building_id.0),
        },
        CommandRequest::QueueShip(q) => Action::QueueShip {
            shipyard: voidforge_host::BuildingId(q.shipyard_id.0),
            kind: ship_kind(&q.ship_type, rules)?,
        },
        CommandRequest::CancelShipBuild(c) => Action::CancelShipBuild {
            build: voidforge_host::ShipBuildId(c.ship_build_id.0),
        },
        CommandRequest::AssembleFleet(a) => {
            let cargo = request_cargo(&a.cargo, rules)?;
            a.check_unique_ships()
                .map_err(|code| ApiError::new(code, "the command names a ship more than once"))?;
            Action::AssembleFleet {
                planet: voidforge_host::PlanetId(a.planet_id.0),
                ships: a
                    .ship_ids
                    .iter()
                    .map(|s| voidforge_host::ShipId(s.0))
                    .collect::<BTreeSet<_>>(),
                cargo,
            }
        }
        CommandRequest::SendFleet(s) => Action::SendFleet {
            fleet: voidforge_host::FleetId(s.fleet_id.0),
            target: voidforge_host::PlanetId(s.target_planet_id.0),
            mission: mission(s.mission),
        },
        CommandRequest::RecallFleet(f) => Action::RecallFleet {
            fleet: voidforge_host::FleetId(f.fleet_id.0),
        },
        CommandRequest::DisbandFleet(f) => Action::DisbandFleet {
            fleet: voidforge_host::FleetId(f.fleet_id.0),
        },
        CommandRequest::TriggerUnload(f) => Action::TriggerUnload {
            fleet: voidforge_host::FleetId(f.fleet_id.0),
        },
    })
}

/// A request's id as the engine's: the wire's id form is the catalog's (D-088), so the text is
/// always a `Key`; whether the rules have it is the caller's check.
fn request_key(text: &str, what: &str) -> Result<Key, ApiError> {
    Key::new(text).map_err(|_| unknown(what, text))
}

fn unknown(what: &str, id: &str) -> ApiError {
    ApiError::new(
        ErrorCode::MalformedBody,
        format!("the body is malformed: {what} `{id}` is not in /rules"),
    )
}

fn building_kind(t: &w::BuildingType, rules: &Rules) -> Result<BuildingKind, ApiError> {
    let kind = BuildingKind(request_key(t.as_str(), "building type")?);
    if rules.buildings.contains_key(&kind) {
        Ok(kind)
    } else {
        Err(unknown("building type", t.as_str()))
    }
}

fn ship_kind(t: &w::ShipType, rules: &Rules) -> Result<ShipKind, ApiError> {
    let kind = ShipKind(request_key(t.as_str(), "ship type")?);
    if rules.ships.contains_key(&kind) {
        Ok(kind)
    } else {
        Err(unknown("ship type", t.as_str()))
    }
}

/// A request's cargo: every key a resource the rules have. The amounts pass as given: a zero is
/// none, and a negative one is the core's 422 `invalid_cargo`, as before.
fn request_cargo(c: &w::Cargo, rules: &Rules) -> Result<Cargo, ApiError> {
    let mut amounts = Vec::new();
    for (resource, &g) in &c.0 {
        let key = request_key(resource.as_str(), "resource")?;
        if !rules.resources.contains_key(&key) {
            return Err(unknown("resource", resource.as_str()));
        }
        amounts.push((key, g));
    }
    Ok(Cargo::new(amounts))
}

/// An engine id as the wire's. A `Key` has the wire's id form, so this can't fail; a failure
/// would be a bug, a 500, never a made-up value.
fn wire_id<T: TryFrom<String, Error = String>>(k: Key) -> Result<T, MapError> {
    T::try_from(k.as_str().to_owned()).map_err(|_| MapError::NotAnId(k))
}

fn building_type(k: BuildingKind) -> Result<w::BuildingType, MapError> {
    wire_id(k.0)
}

fn ship_type(k: ShipKind) -> Result<w::ShipType, MapError> {
    wire_id(k.0)
}

fn mission(m: w::Mission) -> Mission {
    match m {
        w::Mission::Colonize => Mission::Colonize,
        w::Mission::Transport => Mission::Transport,
        w::Mission::Move => Mission::Move,
    }
}

fn wire_mission(m: Mission) -> w::Mission {
    match m {
        Mission::Colonize => w::Mission::Colonize,
        Mission::Transport => w::Mission::Transport,
        Mission::Move => w::Mission::Move,
    }
}

/// Cargo on the wire: the positive amounts only (the core never stores a zero).
fn cargo(c: &Cargo) -> Result<w::Cargo, MapError> {
    Ok(w::Cargo(
        c.iter()
            .filter(|(_, g)| *g > 0)
            .map(|(r, g)| Ok((wire_id(r)?, g)))
            .collect::<Result<_, MapError>>()?,
    ))
}

/// A build's progress per resource of its cost (RULING-14).
fn parts(p: &core::Progress) -> Result<api::Parts, MapError> {
    p.parts
        .iter()
        .map(|(r, part)| {
            Ok((
                wire_id(*r)?,
                api::Part {
                    delivered_g: part.delivered_g,
                    cost_g: part.cost_g,
                    rate_g_per_h: part.rate_g_per_h,
                },
            ))
        })
        .collect()
}

fn status(l: Option<FlowLabel>) -> Option<api::FlowStatus> {
    l.map(|l| match l {
        FlowLabel::Running => api::FlowStatus::Running,
        FlowLabel::Throttled => api::FlowStatus::Throttled,
        FlowLabel::Halted => api::FlowStatus::Halted,
    })
}

/// A core player ID as the wire's UUID text.
pub fn player_id(p: PlayerId) -> w::PlayerId {
    w::PlayerId::try_from(uuid::Uuid::from_u128(p.0).hyphenated().to_string())
        .expect("a UUID's hyphenated form is the wire's player ID")
}

fn position(p: voidforge_host::Position) -> w::Position {
    w::Position {
        x: p.x,
        y: p.y,
        z: p.z,
    }
}

/// Why a view can't be put on the wire: a 500, never a made-up value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MapError {
    /// A time the wire can't carry.
    #[error(transparent)]
    Time(#[from] OutOfRange),
    /// A building under construction without its progress: the core's views always give one.
    #[error("building {0} is under construction but has no progress")]
    MissingProgress(u64),
    /// An engine id the wire's id form refuses: unreachable, since a `Key` has that form.
    #[error("\"{0}\" is not of the wire's id form")]
    NotAnId(Key),
}

/// Times on the wire for one universe.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    /// The universe epoch, Unix milliseconds.
    pub epoch_unix_ms: i64,
}

impl Clock {
    fn at(self, t: i64) -> Result<w::Timestamp, OutOfRange> {
        timestamp(self.epoch_unix_ms, t)
    }

    fn maybe(self, t: Option<i64>) -> Result<Option<w::Timestamp>, OutOfRange> {
        t.map(|t| self.at(t)).transpose()
    }

    /// A command's own events. Events carry no times; they can't fail but for a bug.
    ///
    /// # Errors
    /// [`MapError::NotAnId`].
    pub fn events(self, events: &[DomainEvent]) -> Result<Vec<Event>, MapError> {
        events.iter().map(|e| event(e.clone())).collect()
    }

    /// A planet view.
    ///
    /// # Errors
    /// [`MapError`] for a time the wire can't carry, or an inconsistent view.
    pub fn planet(self, v: core::PlanetView) -> Result<api::PlanetView, MapError> {
        let stock = |s: core::StockView| api::Stock {
            amount_g: s.amount_g,
            rate_g_per_h: s.rate_g_per_h,
            cap_g: s.cap_g,
        };
        let buildings = v
            .buildings
            .into_iter()
            .map(|b| self.building(b))
            .collect::<Result<_, _>>()?;
        let ship_builds = v
            .ship_builds
            .into_iter()
            .map(|s| {
                Ok(api::ShipBuildView {
                    id: w::ShipBuildId(s.id.0),
                    shipyard_id: w::BuildingId(s.shipyard.0),
                    ship_type: ship_type(s.kind)?,
                    state: match s.status {
                        ShipBuildStatus::Active => api::ShipBuildState::Active,
                        ShipBuildStatus::Waiting => api::ShipBuildState::Waiting,
                    },
                    status: status(s.label),
                    parts: parts(&s.progress)?,
                    eta: self.maybe(s.progress.eta_ms)?,
                })
            })
            .collect::<Result<_, MapError>>()?;
        Ok(api::PlanetView {
            planet_id: w::PlanetId(v.id.0),
            owner: v.owner.map(player_id),
            as_of: self.at(v.as_of)?,
            valid_until: self.maybe(v.valid_until)?,
            stocks: api::Stocks(
                v.stocks
                    .iter()
                    .map(|(r, s)| Ok((wire_id(*r)?, stock(*s))))
                    .collect::<Result<BTreeMap<_, _>, MapError>>()?,
            ),
            buildings,
            position: position(v.position),
            slots: v.slots,
            ship_builds,
            roster: v
                .roster
                .into_iter()
                .map(|(ship, kind, owner)| {
                    Ok(api::RosterShip {
                        ship_id: w::ShipId(ship.0),
                        ship_type: ship_type(kind)?,
                        owner: player_id(owner),
                    })
                })
                .collect::<Result<_, MapError>>()?,
        })
    }

    fn building(self, b: core::BuildingView) -> Result<api::BuildingView, MapError> {
        let id = w::BuildingId(b.id.0);
        let building_type = building_type(b.kind)?;
        let status = status(b.label);
        Ok(match b.status {
            BuildingStatus::UnderConstruction => {
                let p = b.progress.ok_or(MapError::MissingProgress(b.id.0))?;
                api::BuildingView::UnderConstruction {
                    id,
                    building_type,
                    status,
                    parts: parts(&p)?,
                    eta: self.maybe(p.eta_ms)?,
                }
            }
            BuildingStatus::Operational => api::BuildingView::Operational {
                id,
                building_type,
                status,
            },
            BuildingStatus::Demolishing { ends_at_ms } => api::BuildingView::Demolishing {
                id,
                building_type,
                status,
                demolition_ends_at: self.at(ends_at_ms)?,
            },
        })
    }

    /// A planets-near view.
    ///
    /// # Errors
    /// [`MapError`] for a time the wire can't carry, or an inconsistent view.
    pub fn near(self, v: core::NearView) -> Result<api::PlanetsNearView, MapError> {
        Ok(api::PlanetsNearView {
            as_of: self.at(v.as_of)?,
            valid_until: self.maybe(v.valid_until)?,
            planets: v
                .planets
                .into_iter()
                .map(|p| api::PlanetSummary {
                    planet_id: w::PlanetId(p.id.0),
                    position: position(p.position),
                    owner: p.owner.map(player_id),
                    distance: p.distance,
                })
                .collect(),
        })
    }

    /// A player view.
    ///
    /// # Errors
    /// [`MapError`] for a time the wire can't carry, or an inconsistent view.
    pub fn player(self, v: core::PlayerView) -> Result<api::PlayerView, MapError> {
        Ok(api::PlayerView {
            player_id: player_id(v.id),
            homeworld_id: w::PlanetId(v.homeworld.0),
            planet_ids: v.planets.into_iter().map(|p| w::PlanetId(p.0)).collect(),
            score: v.score,
            as_of: self.at(v.as_of)?,
            valid_until: self.maybe(v.valid_until)?,
        })
    }

    /// The viewer's fleets.
    ///
    /// # Errors
    /// [`MapError`] for a time the wire can't carry, or an inconsistent view.
    pub fn fleets(self, v: core::FleetsView) -> Result<api::FleetsView, MapError> {
        let fleets = v
            .fleets
            .into_iter()
            .map(|f| {
                let fleet_id = w::FleetId(f.id.0);
                let ships = f
                    .ships
                    .iter()
                    .map(|&(ship, kind)| {
                        Ok(api::FleetShip {
                            ship_id: w::ShipId(ship.0),
                            ship_type: ship_type(kind)?,
                        })
                    })
                    .collect::<Result<_, MapError>>()?;
                let cargo = cargo(&f.cargo)?;
                let (capacity_g, speed_du_per_h) = (f.capacity_g, f.speed_du_per_h);
                Ok(match f.state {
                    FleetState::Stationed { at } => api::FleetView::Stationed {
                        fleet_id,
                        ships,
                        cargo,
                        capacity_g,
                        speed_du_per_h,
                        at_planet_id: w::PlanetId(at.0),
                    },
                    FleetState::InTransit {
                        origin,
                        target,
                        mission,
                        departed_at_ms,
                        arrives_at_ms,
                    } => api::FleetView::InTransit {
                        fleet_id,
                        ships,
                        cargo,
                        capacity_g,
                        speed_du_per_h,
                        origin_planet_id: w::PlanetId(origin.0),
                        target_planet_id: w::PlanetId(target.0),
                        mission: wire_mission(mission),
                        departed_at: self.at(departed_at_ms)?,
                        arrives_at: self.at(arrives_at_ms)?,
                    },
                    FleetState::Returning {
                        origin,
                        arrives_at_ms,
                    } => api::FleetView::Returning {
                        fleet_id,
                        ships,
                        cargo,
                        capacity_g,
                        speed_du_per_h,
                        origin_planet_id: w::PlanetId(origin.0),
                        arrives_at: self.at(arrives_at_ms)?,
                    },
                })
            })
            .collect::<Result<_, MapError>>()?;
        Ok(api::FleetsView {
            as_of: self.at(v.as_of)?,
            valid_until: self.maybe(v.valid_until)?,
            fleets,
        })
    }
}

fn event(e: DomainEvent) -> Result<Event, MapError> {
    Ok(match e {
        DomainEvent::BuildingCompleted {
            planet,
            building,
            kind,
        } => Event::BuildingCompleted {
            planet_id: w::PlanetId(planet.0),
            building_id: w::BuildingId(building.0),
            building_type: building_type(kind)?,
        },
        DomainEvent::ShipCompleted {
            planet,
            shipyard,
            ship,
            kind,
        } => Event::ShipCompleted {
            planet_id: w::PlanetId(planet.0),
            shipyard_id: w::BuildingId(shipyard.0),
            ship_id: w::ShipId(ship.0),
            ship_type: ship_type(kind)?,
        },
        DomainEvent::DemolitionCompleted {
            planet,
            building,
            kind,
        } => Event::DemolitionCompleted {
            planet_id: w::PlanetId(planet.0),
            building_id: w::BuildingId(building.0),
            building_type: building_type(kind)?,
        },
        DomainEvent::FleetArrived {
            fleet,
            planet,
            mission,
        } => Event::FleetArrived {
            fleet_id: w::FleetId(fleet.0),
            planet_id: w::PlanetId(planet.0),
            mission: wire_mission(mission),
        },
        DomainEvent::PlanetColonized {
            planet,
            owner,
            fleet,
            ship,
        } => Event::PlanetColonized {
            planet_id: w::PlanetId(planet.0),
            owner: player_id(owner),
            fleet_id: w::FleetId(fleet.0),
            ship_id: w::ShipId(ship.0),
        },
        DomainEvent::ColonizationFailed { planet, fleet } => Event::ColonizationFailed {
            planet_id: w::PlanetId(planet.0),
            fleet_id: w::FleetId(fleet.0),
        },
        DomainEvent::CargoUnloaded {
            planet,
            fleet,
            cargo: c,
        } => Event::CargoUnloaded {
            planet_id: w::PlanetId(planet.0),
            fleet_id: w::FleetId(fleet.0),
            cargo: cargo(&c)?,
        },
        DomainEvent::FleetRemoved { fleet, planet } => Event::FleetRemoved {
            fleet_id: w::FleetId(fleet.0),
            planet_id: w::PlanetId(planet.0),
        },
        DomainEvent::FleetReturned { fleet, planet } => Event::FleetReturned {
            fleet_id: w::FleetId(fleet.0),
            planet_id: w::PlanetId(planet.0),
        },
    })
}

/// RULING-12's table against Rules v0, without a database, so a broken id check fails locally
/// and not only in CI's Postgres stage (R1's N3 on #104).
#[cfg(test)]
mod tests {
    use super::*;

    fn v0() -> Rules {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/v0");
        voidforge_rules::load(&dir).expect("rules/v0 loads").rules
    }

    fn request(json: &str) -> CommandRequest {
        serde_json::from_str(json).expect("a well-formed request")
    }

    #[test]
    fn an_id_not_in_rules_is_malformed_body_naming_it() {
        let rules = v0();
        for (json, named) in [
            (
                r#"{"type":"build_building","payload":{"planet_id":1,"building_type":"warp_gate"}}"#,
                "building type `warp_gate`",
            ),
            (
                r#"{"type":"queue_ship","payload":{"shipyard_id":1,"ship_type":"hauler"}}"#,
                "ship type `hauler`",
            ),
            (
                r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1],"cargo":{"unobtainium":1}}}"#,
                "resource `unobtainium`",
            ),
            (
                r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1],"cargo":{"iron_ore_g":0,"iron_ingot_g":0}}}"#,
                "resource `iron_ingot_g`",
            ),
            // An unknown id comes before a repeated ship, as serde's refusal did (N1).
            (
                r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1,1],"cargo":{"unobtainium":1}}}"#,
                "resource `unobtainium`",
            ),
        ] {
            let e = action(request(json), &rules).expect_err(json);
            assert_eq!(e.code, ErrorCode::MalformedBody, "{json}");
            assert!(e.message.contains(named), "{json}: {}", e.message);
        }
    }

    #[test]
    fn v0_ids_pass_and_the_core_keeps_its_own_rules() {
        let rules = v0();
        for json in [
            r#"{"type":"build_building","payload":{"planet_id":1,"building_type":"drill"}}"#,
            r#"{"type":"build_building","payload":{"planet_id":1,"building_type":"shipyard"}}"#,
            r#"{"type":"queue_ship","payload":{"shipyard_id":1,"ship_type":"cargo_vessel"}}"#,
            r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1],"cargo":{"iron_ingot":1}}}"#,
            // The core's to refuse: no cargo, and a negative amount (422 invalid_cargo).
            r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1],"cargo":{}}}"#,
            r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1],"cargo":{"iron_ore":-1}}}"#,
        ] {
            assert!(action(request(json), &rules).is_ok(), "{json}");
        }
        let e = action(
            request(r#"{"type":"assemble_fleet","payload":{"planet_id":1,"ship_ids":[1,1],"cargo":{}}}"#),
            &rules,
        )
        .expect_err("a repeated ship");
        assert_eq!(e.code, ErrorCode::DuplicateShipIds);
    }
}
