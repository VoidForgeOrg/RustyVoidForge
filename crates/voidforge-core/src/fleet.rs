//! Fleets: derived speed, capacity, distance and travel time; the engine side of send and
//! recall; and what happens on arrival and return (Architectural Design, Fleets; decision log
//! D-027).
//!
//! [`World::send_fleet`] and [`World::recall_fleet`] are the entry points P1.10's commands
//! call. They do no command validation (ownership, mission requirements, another planet): that
//! is the commands' job. Both are atomic. Arrivals and returns run inside the event loop as
//! [`crate::solver::Solver`]'s fleet steps: an arrival brings its target to now, runs the
//! mission, stations the fleet and re-solves the target.

use crate::quantity::{MS_PER_HOUR, Quantity};
use crate::rules::{Rules, ShipSpec};
use crate::state::{
    Cargo, DomainEvent, EngineError, FleetId, FleetState, Mission, PlanetId, Position, ShipId,
    ShipKind, StateError, World,
};

/// The longest trip a fleet may be sent on, and so the longest return: 1,000 Julian years of
/// 365.25 days. A longer one is `unreachable_target` (Game Design, Travel and recall; decision log
/// D-050, amending D-029). Rules v0's longest trip is about 173 hours, so it never constrains
/// play; it keeps every time a player chooses within what the wire can name (years 0000 to 9999).
pub const MAX_TRAVEL_MS: i64 = 31_557_600_000_000;

/// The integer square root of the summed squared coordinate differences, in distance units
/// (D-021), rounded down; `None` if it leaves 64 bits.
pub fn distance(a: Position, b: Position) -> Option<i64> {
    let square = |from: i64, to: i64| {
        // Two i64 values widened: the difference fits in i128 (D-032).
        let d = i128::from(to).strict_sub(i128::from(from));
        d.checked_mul(d)
    };
    let sum = square(a.x, b.x)?
        .checked_add(square(a.y, b.y)?)?
        .checked_add(square(a.z, b.z)?)?;
    i64::try_from(sum.isqrt()).ok()
}

/// ceil(distance × 3,600,000 / speed) milliseconds, with speed in distance units per hour;
/// `None` if it leaves 64 bits. `distance` is not negative and `speed` is positive.
pub fn travel_time_ms(distance: i64, speed_du_per_h: i64) -> Option<i64> {
    // distance < 2^63 and MS_PER_HOUR < 2^22: the product is below 2^85 (D-032).
    let scaled = u128::try_from(distance)
        .ok()?
        .strict_mul(MS_PER_HOUR as u128);
    let speed = u128::try_from(speed_du_per_h).ok().filter(|&s| s > 0)?;
    i64::try_from(scaled.div_ceil(speed)).ok()
}

/// The rules' spec for a ship of `kind`, [`EngineError::UnknownKind`] if they have none.
///
/// # Errors
/// When the rules have no ship `kind`; `ship` names it in the error.
pub fn ship_spec(rules: &Rules, ship: ShipId, kind: ShipKind) -> Result<&ShipSpec, EngineError> {
    rules.ships.get(&kind).ok_or(EngineError::UnknownKind {
        entity: ship.0,
        kind: kind.0,
    })
}

impl World {
    /// The fleet's speed: its slowest ship's, in distance units per hour.
    pub fn fleet_speed(&self, fleet: FleetId, rules: &Rules) -> Result<i64, EngineError> {
        let f = self.fleet(fleet)?;
        let slowest = f.ships.iter().try_fold(i64::MAX, |slowest, id| {
            let speed = ship_spec(rules, *id, self.ship_kind(*id)?)?.speed_du_per_h;
            Ok::<_, EngineError>(slowest.min(speed))
        })?;
        Ok(slowest)
    }

    /// The fleet's cargo capacity: the sum of its ships' capacities, in grams (a Colony Ship's
    /// is 0 by the rules, D-027).
    pub fn fleet_capacity(&self, fleet: FleetId, rules: &Rules) -> Result<i64, EngineError> {
        let f = self.fleet(fleet)?;
        f.ships.iter().try_fold(0i64, |sum, id| {
            let capacity = ship_spec(rules, *id, self.ship_kind(*id)?)?.cargo_capacity_g;
            sum.checked_add(capacity)
                .ok_or(EngineError::FleetOutOfRange {
                    fleet,
                    what: "capacity",
                })
        })
    }

    /// Sends a stationed fleet from its planet to `target` on `mission`, departing now. The
    /// arrival time is fixed here: now plus the travel time at the fleet's speed. Changes nothing
    /// on error. A target at zero distance gives a zero travel time, which the scheduler refuses
    /// ([`EngineError::NotAfterNow`]).
    pub fn send_fleet(
        &mut self,
        fleet: FleetId,
        target: PlanetId,
        mission: Mission,
        rules: &Rules,
    ) -> Result<(), EngineError> {
        self.not_poisoned()?;
        let FleetState::Stationed { at: origin } = self.fleet(fleet)?.state else {
            return Err(EngineError::FleetNotStationed(fleet));
        };
        let out_of_range = |what| EngineError::FleetOutOfRange { fleet, what };
        let from = self.planet_at(origin)?;
        let to = self.planet_at(target)?;
        let distance = distance(from, to).ok_or(out_of_range("distance"))?;
        let speed = self.fleet_speed(fleet, rules)?;
        let travel = travel_time_ms(distance, speed).ok_or(out_of_range("travel time"))?;
        let arrives_at_ms = self
            .time_ms
            .checked_add(travel)
            .ok_or(out_of_range("arrival time"))?;
        let state = FleetState::InTransit {
            origin,
            target,
            mission,
            departed_at_ms: self.time_ms,
            arrives_at_ms,
        };
        self.reschedule(fleet, state)
    }

    /// Recalls a fleet in transit: it turns around now and returns to its origin in the time it
    /// has traveled, arriving stationed with its cargo and ships. Its version goes up, so the old
    /// arrival entry goes stale. A recall at the departure instant has traveled 0 ms, so the
    /// fleet is stationed at its origin at once, with no entry (D-027). Changes nothing on error.
    pub fn recall_fleet(&mut self, fleet: FleetId) -> Result<(), EngineError> {
        self.not_poisoned()?;
        let FleetState::InTransit {
            origin,
            departed_at_ms,
            ..
        } = self.fleet(fleet)?.state
        else {
            return Err(EngineError::FleetNotInTransit(fleet));
        };
        let now = self.time_ms;
        if departed_at_ms == now {
            let f = self.fleets.get_mut(&fleet).expect("checked above");
            f.version = f
                .version
                .checked_add(1)
                .ok_or(EngineError::VersionExhausted(fleet.0))?;
            f.state = FleetState::Stationed { at: origin };
            return Ok(());
        }
        // Departure is never after now, so the time traveled is not negative.
        let arrives_at_ms = now
            .checked_sub(departed_at_ms)
            .and_then(|traveled| traveled.checked_add(now))
            .ok_or(EngineError::FleetOutOfRange {
                fleet,
                what: "return time",
            })?;
        self.reschedule(
            fleet,
            FleetState::Returning {
                origin,
                arrives_at_ms,
            },
        )
    }

    /// Puts a fleet into a moving state and queues its entry, or changes nothing.
    fn reschedule(&mut self, fleet: FleetId, state: FleetState) -> Result<(), EngineError> {
        let f = self.fleets.get_mut(&fleet).expect("checked by the caller");
        let before = f.state;
        f.state = state;
        let result = self.schedule_fleet(fleet);
        if result.is_err() {
            self.fleets.get_mut(&fleet).expect("still there").state = before;
        }
        result
    }

    /// A fleet's arrival at now (the [`crate::solver::Solver`] step): brings the target to now,
    /// runs the mission, stations the fleet there (removing it if colonizing used its last
    /// ship), then re-solves the target. Returns the arrival's events, then the re-solve's.
    pub(crate) fn arrive(
        &mut self,
        fleet: FleetId,
        rules: &Rules,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        let f = self.fleet(fleet)?;
        let FleetState::InTransit {
            target, mission, ..
        } = f.state
        else {
            return Err(link(format!("fleet {} arrived but is not in transit", fleet.0)).into());
        };
        let owner = f.owner;
        self.bring_planet(target)?;

        let mut events = vec![DomainEvent::FleetArrived {
            fleet,
            planet: target,
            mission,
        }];
        let unloads = match mission {
            Mission::Colonize if self.planets[&target].owner.is_none() => {
                let ship = self.fleets[&fleet]
                    .ships
                    .iter()
                    .copied()
                    .find(|id| {
                        rules
                            .ships
                            .get(&self.ships[id].kind)
                            .is_some_and(|s| s.colonizes)
                    })
                    .ok_or(EngineError::NoColonyShip(fleet))?;
                self.ships.remove(&ship);
                self.fleets
                    .get_mut(&fleet)
                    .expect("checked above")
                    .ships
                    .remove(&ship);
                self.planets.get_mut(&target).expect("brought above").owner = Some(owner);
                events.push(DomainEvent::PlanetColonized {
                    planet: target,
                    owner,
                    fleet,
                    ship,
                });
                true
            }
            Mission::Colonize => {
                events.push(DomainEvent::ColonizationFailed {
                    planet: target,
                    fleet,
                });
                false
            }
            Mission::Transport => true,
            Mission::Move => false,
        };
        if unloads {
            let cargo = self.unload(fleet, target)?;
            if !cargo.is_empty() {
                events.push(DomainEvent::CargoUnloaded {
                    planet: target,
                    fleet,
                    cargo,
                });
            }
        }

        let f = self.fleets.get_mut(&fleet).expect("checked above");
        f.state = FleetState::Stationed { at: target };
        if f.ships.is_empty() {
            if !f.cargo.is_empty() {
                return Err(EngineError::CargoWithoutShips(fleet));
            }
            self.fleets.remove(&fleet);
            events.push(DomainEvent::FleetRemoved {
                fleet,
                planet: target,
            });
        }
        events.extend(self.solve_planet(target, rules)?);
        Ok(events)
    }

    /// A recalled fleet's return at now: stationed at its origin, cargo and ships intact. The
    /// origin does not change, so it is not re-solved.
    pub(crate) fn return_home(&mut self, fleet: FleetId) -> Result<Vec<DomainEvent>, EngineError> {
        let f = self
            .fleets
            .get_mut(&fleet)
            .ok_or_else(|| link(format!("fleet {} does not exist", fleet.0)))?;
        let FleetState::Returning { origin, .. } = f.state else {
            return Err(link(format!("fleet {} returned but is not returning", fleet.0)).into());
        };
        f.state = FleetState::Stationed { at: origin };
        Ok(vec![DomainEvent::FleetReturned {
            fleet,
            planet: origin,
        }])
    }

    /// Unloads each resource up to the planet's free storage, now. The planet has been brought
    /// to now, so its stocks are checkpointed here; a stock that gains mass keeps its carried
    /// remainder and is left at rate 0 for the re-solve to set (D-027). Returns what unloaded.
    pub(crate) fn unload(
        &mut self,
        fleet: FleetId,
        planet: PlanetId,
    ) -> Result<Cargo, EngineError> {
        let aboard = self.fleets[&fleet].cargo.clone();
        let p = &self.planets[&planet];
        let mut stocks = Vec::new();
        let mut unloaded = Vec::new();
        let mut left = Vec::new();
        for (r, grams) in aboard.iter() {
            // Cargo of a resource the planet has no stock for stays aboard.
            let (Some(&stock), Some(&cap)) = (p.stocks.get(&r), p.caps.get(&r)) else {
                left.push((r, grams));
                continue;
            };
            let (stock, taken) = filled(stock, cap, grams, planet)?;
            stocks.push((r, stock));
            unloaded.push((r, taken));
            // taken is at most what is aboard, so the difference is not negative (D-032).
            left.push((r, grams.strict_sub(taken)));
        }
        let p = self.planets.get_mut(&planet).expect("read above");
        for (r, stock) in stocks {
            p.stocks.insert(r, stock);
        }
        self.fleets.get_mut(&fleet).expect("read above").cargo = Cargo::new(left);
        Ok(Cargo::new(unloaded))
    }

    /// Loads `cargo` out of a planet's storage, now (Assemble fleet, D-029). The planet has been
    /// brought to now and holds at least `cargo`; each stock that loses mass keeps its carried
    /// remainder and is left at rate 0 for the re-solve to set, as an unload does.
    pub(crate) fn load(&mut self, planet: PlanetId, cargo: &Cargo) -> Result<(), EngineError> {
        let p = self
            .planets
            .get_mut(&planet)
            .ok_or_else(|| StateError::Link(format!("load: planet {} does not exist", planet.0)))?;
        let take = |stock: Quantity, grams: i64| {
            if grams == 0 {
                return Ok(stock);
            }
            Quantity::from_parts(
                // Validation loaded at most the stock, and both are not negative (D-032).
                stock.value_g().strict_sub(grams),
                0,
                stock.remainder(),
                stock.checkpoint_ms(),
            )
            .map_err(|error| EngineError::Quantity {
                planet,
                entity: planet.0,
                error,
            })
        };
        for (r, grams) in cargo.iter() {
            let stock = p.stocks.get(&r).copied().ok_or_else(|| {
                StateError::Link(format!("load: planet {} has no stock of {r}", planet.0))
            })?;
            let taken = take(stock, grams)?;
            p.stocks.insert(r, taken);
        }
        Ok(())
    }

    fn fleet(&self, fleet: FleetId) -> Result<&crate::state::Fleet, StateError> {
        self.fleets
            .get(&fleet)
            .ok_or_else(|| link(format!("fleet {} does not exist", fleet.0)))
    }

    fn ship_kind(&self, ship: ShipId) -> Result<ShipKind, StateError> {
        self.ships
            .get(&ship)
            .map(|s| s.kind)
            .ok_or_else(|| link(format!("ship {} does not exist", ship.0)))
    }

    fn planet_at(&self, planet: PlanetId) -> Result<Position, StateError> {
        self.planets
            .get(&planet)
            .map(|p| p.position)
            .ok_or_else(|| link(format!("planet {} does not exist", planet.0)))
    }

    fn not_poisoned(&self) -> Result<(), EngineError> {
        if self.is_poisoned() {
            Err(EngineError::Poisoned)
        } else {
            Ok(())
        }
    }
}

/// A stock checkpointed now, after taking up to `aboard` grams into its free storage: the new
/// stock and the grams taken. An unchanged stock is returned as it is.
fn filled(
    stock: Quantity,
    cap_g: i64,
    aboard: i64,
    planet: PlanetId,
) -> Result<(Quantity, i64), EngineError> {
    let free = cap_g.saturating_sub(stock.value_g()).max(0);
    let taken = aboard.min(free);
    if taken <= 0 {
        return Ok((stock, 0));
    }
    // value + taken is at most the cap, so it fits.
    let stock = Quantity::from_parts(
        // taken is at most the free storage, so the sum is at most the cap (D-032).
        stock.value_g().strict_add(taken),
        0,
        stock.remainder(),
        stock.checkpoint_ms(),
    )
    .map_err(|error| EngineError::Quantity {
        planet,
        entity: planet.0,
        error,
    })?;
    Ok((stock, taken))
}

fn link(message: String) -> StateError {
    StateError::Link(message)
}

#[cfg(test)]
mod tests;
