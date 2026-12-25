//! The per-planet solver, part 1: flows (Architectural Design, Per-planet solver, Flows, Halted
//! and throttled; decision log D-025), on the forest solver since slice 72 PR 2b (D-090, D-091).
//!
//! [`planet_network`] turns a planet into a [`forest::Network`]: one stock per resource, classed
//! empty, normal or full; an extractor for each operational building with that role, a converter
//! for each with that role, and a draw for every resource still owed to a construction or an
//! active ship build. [`planet_flows`] solves it and labels every building and build. Operational
//! buildings take their rates from the rules; builds use the start terms they store (D-022).
//! Labels are derived here and never stored.
//!
//! [`World::solve_planet`] is the solve itself (steps 1 to 5): bring every quantity to now,
//! snapping crossings due now; apply the transitions due now; solve the flows; set net rates;
//! schedule the earliest crossing or timer. [`Solver`] is the production steps: it runs the solve
//! for each `PlanetChange` (D-025) and the fleet arrivals and returns of [`crate::fleet`] (D-027).

use std::collections::{BTreeMap, BTreeSet};

use crate::forest::{self, Class, Converter, Draw, Extractor, ForestError, Network, StockFlow};
use crate::key::Key;
use crate::quantity::Quantity;
use crate::rules::{Role, Rules};
use crate::state::{
    Building, BuildingId, BuildingState, Deliveries, DomainEvent, EngineError, FleetId, Planet,
    PlanetId, Ship, ShipBuild, ShipBuildId, ShipBuildStatus, ShipId, ShipLocation, StateError,
    Steps, World,
};

/// A building's or build's state of work, for the read side. Labels change nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowLabel {
    /// Working at its rated rate.
    Running,
    /// Working, but below its rated rate.
    Throttled,
    /// Not working: zero flow.
    Halted,
}

/// One building's or build's flow against its rated rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flow {
    /// Its flow, in grams per hour.
    pub rate_g_per_h: i64,
    /// Its rated rate, in grams per hour.
    pub rated_g_per_h: i64,
    /// Halted at zero, throttled below the rated rate, otherwise running.
    pub label: FlowLabel,
}

impl Flow {
    fn new(rate_g_per_h: i64, rated_g_per_h: i64) -> Self {
        let label = if rate_g_per_h <= 0 {
            FlowLabel::Halted
        } else if rate_g_per_h < rated_g_per_h {
            FlowLabel::Throttled
        } else {
            FlowLabel::Running
        };
        Self {
            rate_g_per_h,
            rated_g_per_h,
            label,
        }
    }
}

/// A planet's flows at one instant, all in grams per hour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanetFlows {
    /// Each stock's demand, claim, grant, production, outflow, discard and net rate.
    pub stocks: BTreeMap<Key, StockFlow>,
    /// Operational extractors (what they extract), converters (what they take in) and
    /// shipyards (what their active builds are delivered), and constructions (what they are
    /// delivered, over every resource still owed).
    pub buildings: BTreeMap<BuildingId, Flow>,
    /// Active ship builds: what each is delivered, over every resource still owed.
    pub ship_builds: BTreeMap<ShipBuildId, Flow>,
    /// What each construction or active build is delivered of each resource still owed.
    pub deliveries: BTreeMap<(u64, Key), i64>,
}

impl PlanetFlows {
    /// The net rate of `resource`'s stock, 0 if the planet has none.
    #[must_use]
    pub fn net(&self, resource: Key) -> i64 {
        self.stocks.get(&resource).map_or(0, |s| s.net)
    }
}

/// Splits `supply` among consumers given as (entity ID, demand): equal shares capped at
/// demand, any unused share split evenly among the rest, and leftover grams per hour one at a
/// time to the lowest IDs (max-min fairness). The result is in input order and never exceeds a
/// demand; the supply is used up unless every demand is met.
pub fn even_split(supply: i64, demands: &[(u64, i64)]) -> Vec<i64> {
    let mut given = vec![0; demands.len()];
    let mut open: Vec<usize> = (0..demands.len()).filter(|&i| demands[i].1 > 0).collect();
    open.sort_by_key(|&i| demands[i].0);
    let mut left = supply.max(0);
    while !open.is_empty() && left > 0 {
        let n = open.len() as i64;
        // n ≥ 1 while consumers remain; left ≥ 0 (D-032).
        let share = left.strict_div(n);
        let (met, short): (Vec<usize>, Vec<usize>) =
            open.iter().partition(|&&i| demands[i].1 <= share);
        if met.is_empty() {
            // Everyone wants more than the share; each demand is at least share + 1.
            for &i in &open {
                given[i] = share;
            }
            // share × n ≤ left by the division above (D-032).
            left = left.strict_sub(share.strict_mul(n));
            for &i in open.iter().take(left as usize) {
                // given[i] = share < demand here, so one more fits (D-032).
                given[i] = given[i].strict_add(1);
            }
            break;
        }
        for &i in &met {
            given[i] = demands[i].1;
            // A met demand is at most the share, which is at most left (D-032).
            left = left.strict_sub(demands[i].1);
        }
        open = short;
    }
    given
}

/// The flows of `planet` at world time, from its stored state and `rules`. Fails if the planet
/// does not exist, a stock cannot be read at world time, a kind is not in the rules, or a total
/// rate leaves 64 bits ([`EngineError::RateOutOfRange`], never a panic or a wrapped value).
pub fn planet_flows(
    world: &World,
    planet: PlanetId,
    rules: &Rules,
) -> Result<PlanetFlows, EngineError> {
    let amounts = stock_amounts(world, planet, world.time_ms)?;
    flows_with(world, planet, rules, &amounts)
}

/// The planet's stocks read at `time_ms`.
fn stock_amounts(
    world: &World,
    planet: PlanetId,
    time_ms: i64,
) -> Result<BTreeMap<Key, i64>, EngineError> {
    let p = world
        .planets
        .get(&planet)
        .ok_or_else(|| StateError::Link(format!("flows: planet {} does not exist", planet.0)))?;
    p.stocks
        .iter()
        .map(|(r, q)| {
            q.value_at(time_ms).map(|v| (*r, v)).map_err(|e| {
                StateError::Link(format!("flows: planet {} {r}: {e}", planet.0)).into()
            })
        })
        .collect()
}

/// The planet as a forest network at world time: its stocks classed by their amounts, its
/// operational extractors and converters, and a draw for each resource still owed to a
/// construction or an active build at an operational shipyard (D-091). Ids are the buildings'
/// and builds' entity IDs. The engine solves exactly this network.
///
/// # Errors
/// A stock that can't be read now, or a building whose kind the rules don't have.
pub fn planet_network(
    world: &World,
    planet: PlanetId,
    rules: &Rules,
) -> Result<Network<Key>, EngineError> {
    let amounts = stock_amounts(world, planet, world.time_ms)?;
    network_with(world, planet, rules, &amounts).map(|(n, _)| n)
}

/// A draw for each resource of `parts` not yet delivered in full.
fn owed(id: u64, parts: &Deliveries, draws: &mut Vec<Draw<Key>>) {
    for (r, part) in parts {
        if !part.done() {
            draws.push(Draw {
                id,
                resource: *r,
                rated_g_per_h: part.rated_g_per_h,
            });
        }
    }
}

/// The network of an existing planet whose stocks hold `amounts`, and its operational
/// shipyards.
fn network_with(
    world: &World,
    planet: PlanetId,
    rules: &Rules,
    amounts: &BTreeMap<Key, i64>,
) -> Result<(Network<Key>, Vec<BuildingId>), EngineError> {
    let p = &world.planets[&planet];
    let stocks = amounts
        .iter()
        .map(|(r, &v)| (*r, Class::of(v, p.caps.get(r).copied().unwrap_or(0))))
        .collect();
    let mut n = Network {
        stocks,
        extractors: Vec::new(),
        converters: Vec::new(),
        draws: Vec::new(),
    };
    let mut shipyards = Vec::new();
    for id in &p.buildings {
        let b = &world.buildings[id];
        match &b.state {
            BuildingState::Operational => {
                let spec = rules
                    .buildings
                    .get(&b.kind)
                    .ok_or(EngineError::UnknownKind {
                        entity: id.0,
                        kind: b.kind.0,
                    })?;
                match spec.role {
                    Role::Extractor {
                        resource,
                        rate_g_per_h,
                    } => n.extractors.push(Extractor {
                        id: id.0,
                        resource,
                        rated_g_per_h: rate_g_per_h,
                    }),
                    Role::Converter {
                        input,
                        a,
                        output,
                        b,
                        intake_g_per_h,
                    } => n.converters.push(Converter {
                        id: id.0,
                        input,
                        a,
                        output,
                        b,
                        rated_intake_g_per_h: intake_g_per_h,
                    }),
                    Role::Shipyard { .. } => shipyards.push(*id),
                }
            }
            BuildingState::UnderConstruction { parts } => owed(id.0, parts, &mut n.draws),
            BuildingState::Demolishing { .. } => {}
        }
    }
    for s in world.ship_builds.values() {
        if s.status == ShipBuildStatus::Active && shipyards.contains(&s.shipyard) {
            owed(s.id.0, &s.parts, &mut n.draws);
        }
    }
    Ok((n, shipyards))
}

/// A checked total of rates, so valid but extreme rules give an error rather than a panic in
/// debug builds and a wrapped value in release builds.
fn total(
    planet: PlanetId,
    what: &'static str,
    rates: impl IntoIterator<Item = i64>,
) -> Result<i64, EngineError> {
    rates
        .into_iter()
        .try_fold(0i64, |sum, rate| sum.checked_add(rate))
        .ok_or(EngineError::RateOutOfRange { planet, what })
}

/// The flows of an existing planet whose stocks hold `amounts`: its network solved, and every
/// building and build labelled.
fn flows_with(
    world: &World,
    planet: PlanetId,
    rules: &Rules,
    amounts: &BTreeMap<Key, i64>,
) -> Result<PlanetFlows, EngineError> {
    let (network, shipyards) = network_with(world, planet, rules, amounts)?;
    let solved = forest::solve(&network).map_err(|e| match e {
        ForestError::Overflow(what) => EngineError::RateOutOfRange { planet, what },
        other => EngineError::Network {
            planet,
            problem: other.to_string(),
        },
    })?;
    let mut buildings = BTreeMap::new();
    for e in &network.extractors {
        let rate = solved.extractors.get(&e.id).copied().unwrap_or(0);
        buildings.insert(BuildingId(e.id), Flow::new(rate, e.rated_g_per_h));
    }
    for c in &network.converters {
        let rate = solved.converters.get(&c.id).map_or(0, |f| f.intake);
        buildings.insert(BuildingId(c.id), Flow::new(rate, c.rated_intake_g_per_h));
    }
    let deliveries = solved.draws;
    // A build's flow is over every resource it is still owed: delivered against rated.
    let mut owed: BTreeMap<u64, (i64, i64)> = BTreeMap::new();
    for d in &network.draws {
        let got = deliveries.get(&(d.id, d.resource)).copied().unwrap_or(0);
        let entry = owed.entry(d.id).or_default();
        entry.0 = total(planet, "build delivery", [entry.0, got])?;
        entry.1 = total(planet, "build rated rate", [entry.1, d.rated_g_per_h])?;
    }
    let p = &world.planets[&planet];
    let mut ship_builds = BTreeMap::new();
    for s in world.ship_builds.values() {
        if s.status == ShipBuildStatus::Active && shipyards.contains(&s.shipyard) {
            let (got, rated) = owed.get(&s.id.0).copied().unwrap_or_default();
            ship_builds.insert(s.id, Flow::new(got, rated));
        }
    }
    for &yard in &shipyards {
        let builds: Vec<&Flow> = world
            .ship_builds
            .values()
            .filter(|s| s.shipyard == yard)
            .filter_map(|s| ship_builds.get(&s.id))
            .collect();
        let rate = total(
            planet,
            "Shipyard delivery",
            builds.iter().map(|f| f.rate_g_per_h),
        )?;
        let rated = total(
            planet,
            "Shipyard rated rate",
            builds.iter().map(|f| f.rated_g_per_h),
        )?;
        buildings.insert(yard, Flow::new(rate, rated));
    }
    for id in &p.buildings {
        if let BuildingState::UnderConstruction { .. } = world.buildings[id].state {
            let (got, rated) = owed.get(&id.0).copied().unwrap_or_default();
            buildings.insert(*id, Flow::new(got, rated));
        }
    }
    Ok(PlanetFlows {
        stocks: solved.stocks,
        buildings,
        ship_builds,
        deliveries,
    })
}

/// The production steps: a planet change re-solves its planet; a fleet arrival runs its mission
/// and re-solves its target; a return stations the fleet at its origin (D-027).
#[derive(Debug, Clone, Copy)]
pub struct Solver<'a> {
    /// The rules in force; their version matches the world's.
    pub rules: &'a Rules,
}

impl Steps for Solver<'_> {
    type Event = DomainEvent;

    fn planet_change(
        &mut self,
        world: &mut World,
        planet: PlanetId,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        world.solve_planet(planet, self.rules)
    }

    fn fleet_arrival(
        &mut self,
        world: &mut World,
        fleet: FleetId,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        world.arrive(fleet, self.rules)
    }

    fn fleet_return(
        &mut self,
        world: &mut World,
        fleet: FleetId,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        world.return_home(fleet)
    }
}

/// A quantity brought to `now`: if it crosses `boundary` (0 or a cap for a stock, the cost for a
/// build) exactly now, it snaps there with remainder 0; a crossing before now was missed.
fn bring(
    q: Quantity,
    now: i64,
    floor: Option<i64>,
    ceiling: Option<i64>,
    planet: PlanetId,
    entity: u64,
) -> Result<Quantity, EngineError> {
    let quantity = |error| EngineError::Quantity {
        planet,
        entity,
        error,
    };
    let rate = q.rate_g_per_h();
    let crossing = match (rate.signum(), floor, ceiling) {
        (1, _, Some(top)) => q
            .rising_crossing(top)
            .map_err(quantity)?
            .map(|at| (at, top)),
        (-1, Some(bottom), _) => q
            .falling_crossing(bottom)
            .map_err(quantity)?
            .map(|at| (at, bottom)),
        _ => None,
    };
    match crossing {
        Some((at, _)) if at < now => Err(EngineError::MissedCrossing {
            planet,
            entity,
            at_ms: at,
            now,
        }),
        Some((at, boundary)) if at == now => q.snapped(boundary, now).map_err(quantity),
        _ => q.advanced_to(now).map_err(quantity),
    }
}

/// When a quantity moving at its rate first reaches `boundary`, if it moves toward it.
fn crossing(
    q: Quantity,
    floor: Option<i64>,
    ceiling: Option<i64>,
) -> Result<Option<i64>, crate::quantity::QuantityError> {
    match (q.rate_g_per_h().signum(), floor, ceiling) {
        (1, _, Some(top)) => q.rising_crossing(top),
        (-1, Some(bottom), _) => q.falling_crossing(bottom),
        _ => Ok(None),
    }
}

impl World {
    /// Re-solves `planet` at world time (Per-planet solver, steps 1 to 5; D-025, D-026): brings
    /// every quantity to now and snaps those crossing now; applies the transitions due now,
    /// round after round in ID order, until none remain; solves the flows; sets every net rate;
    /// and schedules the earliest crossing or timer, bumping the planet's version. Returns the
    /// domain events of the transitions, in the order applied.
    ///
    /// On error, the planet, its buildings and builds, the ships and the ID counter are
    /// restored, so a failed standalone solve changes nothing. Inside an advance the error
    /// poisons the world as usual (D-023).
    pub fn solve_planet(
        &mut self,
        planet: PlanetId,
        rules: &Rules,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        if self.is_poisoned() {
            return Err(EngineError::Poisoned);
        }
        self.count_solve(planet)?;
        let saved = Saved::take(self, planet)?;
        let bound = self.transition_bound(planet);
        let result = self.solve(planet, rules, bound);
        if result.is_err() {
            saved.restore(self);
        }
        result
    }

    /// The loop guard's bound (Next event): the planet's buildings plus its ship builds.
    pub(crate) fn transition_bound(&self, planet: PlanetId) -> usize {
        let p = &self.planets[&planet];
        let builds = self
            .ship_builds
            .values()
            .filter(|b| p.buildings.contains(&b.shipyard))
            .count();
        // Two counts of entities held in memory (D-032).
        p.buildings.len().strict_add(builds)
    }

    fn solve(
        &mut self,
        planet: PlanetId,
        rules: &Rules,
        bound: usize,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        self.bring_planet(planet)?;
        let events = self.settle_transitions(planet, rules, bound)?;
        self.set_rates_and_schedule(planet, rules)?;
        Ok(events)
    }

    /// Step 1: every quantity on the planet to now, snapping those crossing now. A demolition
    /// whose end lies before now was missed (D-026).
    pub(crate) fn bring_planet(&mut self, planet: PlanetId) -> Result<(), EngineError> {
        let now = self.time_ms;
        let p = &self.planets[&planet];
        let mut stocks = BTreeMap::new();
        for (r, q) in &p.stocks {
            let cap = p.caps.get(r).copied().unwrap_or(0);
            stocks.insert(*r, bring(*q, now, Some(0), Some(cap), planet, planet.0)?);
        }
        let bring_parts = |entity: u64, parts: &Deliveries| -> Result<Deliveries, EngineError> {
            let mut out = parts.clone();
            for part in out.values_mut() {
                part.delivered =
                    bring(part.delivered, now, None, Some(part.cost_g), planet, entity)?;
            }
            Ok(out)
        };
        let mut brought = Vec::new();
        for id in &p.buildings {
            match &self.buildings[id].state {
                BuildingState::UnderConstruction { parts } => {
                    brought.push((id.0, bring_parts(id.0, parts)?));
                }
                &BuildingState::Demolishing { ends_at_ms } if ends_at_ms < now => {
                    return Err(EngineError::MissedCrossing {
                        planet,
                        entity: id.0,
                        at_ms: ends_at_ms,
                        now,
                    });
                }
                _ => {}
            }
        }
        for b in self.ship_builds.values() {
            if p.buildings.contains(&b.shipyard) && b.status == ShipBuildStatus::Active {
                brought.push((b.id.0, bring_parts(b.id.0, &b.parts)?));
            }
        }
        let p = self
            .planets
            .get_mut(&planet)
            .expect("checked by the caller");
        p.stocks = stocks;
        for (entity, parts) in brought {
            self.set_parts(entity, parts);
        }
        Ok(())
    }

    fn set_parts(&mut self, entity: u64, new: Deliveries) {
        if let Some(b) = self.buildings.get_mut(&BuildingId(entity))
            && let BuildingState::UnderConstruction { parts } = &mut b.state
        {
            *parts = new;
        } else if let Some(b) = self.ship_builds.get_mut(&ShipBuildId(entity)) {
            b.parts = new;
        }
    }

    /// Step 2 and its repeat: every transition due now, in ascending entity ID, round after
    /// round until a round finds none. More rounds than `bound` is [`EngineError::TransitionLoop`].
    pub(crate) fn settle_transitions(
        &mut self,
        planet: PlanetId,
        rules: &Rules,
        bound: usize,
    ) -> Result<Vec<DomainEvent>, EngineError> {
        let now = self.time_ms;
        let mut events = Vec::new();
        let mut rounds: usize = 0;
        loop {
            let due = self.due_transitions(planet, now);
            if due.is_empty() {
                return Ok(events);
            }
            // At most bound + 1 before the guard returns (D-032).
            rounds = rounds.strict_add(1);
            if rounds > bound {
                return Err(EngineError::TransitionLoop { planet, rounds });
            }
            let mut completed_at = BTreeSet::new();
            for transition in due {
                match transition {
                    Due::Construction(id) => {
                        let b = self.buildings.get_mut(&id).expect("due on this planet");
                        b.state = BuildingState::Operational;
                        events.push(DomainEvent::BuildingCompleted {
                            planet,
                            building: id,
                            kind: b.kind,
                        });
                    }
                    Due::Build(id) => {
                        let build = self.ship_builds.remove(&id).expect("due on this planet");
                        let owner =
                            self.planets[&planet]
                                .owner
                                .ok_or(EngineError::UnownedShipyard {
                                    planet,
                                    shipyard: build.shipyard,
                                })?;
                        let ship = ShipId(self.allocate_id()?);
                        self.ships.insert(
                            ship,
                            Ship {
                                id: ship,
                                kind: build.kind,
                                owner,
                                location: ShipLocation::Roster(planet),
                            },
                        );
                        let p = self
                            .planets
                            .get_mut(&planet)
                            .expect("checked by the caller");
                        p.roster.insert(ship);
                        completed_at.insert(build.shipyard);
                        events.push(DomainEvent::ShipCompleted {
                            planet,
                            shipyard: build.shipyard,
                            ship,
                            kind: build.kind,
                        });
                    }
                    Due::Demolition(id) => {
                        let kind = self.buildings[&id].kind;
                        if self.ship_builds.values().any(|b| b.shipyard == id) {
                            return Err(EngineError::DemolishedShipyardHasBuilds {
                                planet,
                                shipyard: id,
                            });
                        }
                        self.buildings.remove(&id);
                        let p = self
                            .planets
                            .get_mut(&planet)
                            .expect("checked by the caller");
                        p.buildings.remove(&id);
                        events.push(DomainEvent::DemolitionCompleted {
                            planet,
                            building: id,
                            kind,
                        });
                    }
                }
            }
            for yard in completed_at {
                let limit = parallel_builds(rules, self.buildings[&yard].kind);
                self.start_waiting_builds(yard, limit, now)?;
            }
        }
    }

    /// The transitions due now on `planet`, in ascending entity ID.
    fn due_transitions(&self, planet: PlanetId, now: i64) -> Vec<Due> {
        let p = &self.planets[&planet];
        let mut due = Vec::new();
        for id in &p.buildings {
            match &self.buildings[id].state {
                BuildingState::UnderConstruction { parts } if all_done(parts) => {
                    due.push((id.0, Due::Construction(*id)));
                }
                &BuildingState::Demolishing { ends_at_ms } if ends_at_ms <= now => {
                    due.push((id.0, Due::Demolition(*id)));
                }
                _ => {}
            }
        }
        for b in self.ship_builds.values() {
            if p.buildings.contains(&b.shipyard)
                && b.status == ShipBuildStatus::Active
                && all_done(&b.parts)
            {
                due.push((b.id.0, Due::Build(b.id)));
            }
        }
        due.sort_unstable_by_key(|d| d.0);
        due.into_iter().map(|d| d.1).collect()
    }

    /// Starts a Shipyard's waiting builds in ascending ID order until `limit` are active, each
    /// on the terms it was queued with (D-026), checkpointed at now.
    pub(crate) fn start_waiting_builds(
        &mut self,
        yard: BuildingId,
        limit: u32,
        now: i64,
    ) -> Result<(), EngineError> {
        let active = self
            .ship_builds
            .values()
            .filter(|b| b.shipyard == yard && b.status == ShipBuildStatus::Active)
            .count();
        let waiting: Vec<ShipBuildId> = self
            .ship_builds
            .values()
            .filter(|b| b.shipyard == yard && b.status == ShipBuildStatus::Waiting)
            .map(|b| b.id)
            .collect();
        let free = (limit as usize).saturating_sub(active);
        for id in waiting.into_iter().take(free) {
            let b = self.ship_builds.get_mut(&id).expect("listed above");
            b.status = ShipBuildStatus::Active;
            for part in b.parts.values_mut() {
                part.delivered =
                    part.delivered
                        .advanced_to(now)
                        .map_err(|error| EngineError::Quantity {
                            planet: self.buildings[&yard].planet,
                            entity: id.0,
                            error,
                        })?;
            }
        }
        Ok(())
    }

    /// Steps 3 to 5 on the planet as transitions left it: flows, net rates with remainders
    /// carried, and the earliest crossing or timer scheduled. Everything is computed, and the
    /// next event and version checked, before anything is written.
    fn set_rates_and_schedule(
        &mut self,
        planet: PlanetId,
        rules: &Rules,
    ) -> Result<(), EngineError> {
        let now = self.time_ms;
        let p = &self.planets[&planet];
        let amounts: BTreeMap<Key, i64> = p.stocks.iter().map(|(r, q)| (*r, q.value_g())).collect();
        let flows = flows_with(self, planet, rules, &amounts)?;
        let quantity = |entity| {
            move |error| EngineError::Quantity {
                planet,
                entity,
                error,
            }
        };
        let mut next = None;
        let mut stocks = BTreeMap::new();
        for (r, q) in &p.stocks {
            let q = q
                .with_rate(now, flows.net(*r))
                .map_err(quantity(planet.0))?;
            let cap = p.caps.get(r).copied().unwrap_or(0);
            next = earliest(
                next,
                crossing(q, Some(0), Some(cap)).map_err(quantity(planet.0))?,
            );
            stocks.insert(*r, q);
        }
        let rate_parts = |entity: u64, parts: &Deliveries, next: &mut Option<i64>| {
            let mut out = parts.clone();
            for (r, part) in &mut out {
                let rate = flows.deliveries.get(&(entity, *r)).copied().unwrap_or(0);
                part.delivered = part
                    .delivered
                    .with_rate(now, rate)
                    .map_err(quantity(entity))?;
                *next = earliest(
                    *next,
                    crossing(part.delivered, None, Some(part.cost_g)).map_err(quantity(entity))?,
                );
            }
            Ok::<_, EngineError>(out)
        };
        let mut rated = Vec::new();
        for id in &p.buildings {
            match &self.buildings[id].state {
                BuildingState::UnderConstruction { parts } => {
                    rated.push((id.0, rate_parts(id.0, parts, &mut next)?));
                }
                &BuildingState::Demolishing { ends_at_ms } => {
                    next = earliest(next, Some(ends_at_ms))
                }
                BuildingState::Operational => {}
            }
        }
        for &id in flows.ship_builds.keys() {
            let b = &self.ship_builds[&id];
            rated.push((id.0, rate_parts(id.0, &b.parts, &mut next)?));
        }
        after_now(next, now)?;
        // Scheduling bumps the version; check it here, so a failure changes nothing.
        if p.version == u64::MAX {
            return Err(EngineError::VersionExhausted(planet.0));
        }

        let p = self
            .planets
            .get_mut(&planet)
            .expect("checked by the caller");
        p.stocks = stocks;
        for (entity, parts) in rated {
            self.set_parts(entity, parts);
        }
        self.schedule_planet(planet, next)
    }
}

/// A transition due now.
#[derive(Debug, Clone, Copy)]
enum Due {
    Construction(BuildingId),
    Build(ShipBuildId),
    Demolition(BuildingId),
}

/// The scheduler's guard on the solver's candidate (Next event): it must be strictly after now.
pub(crate) fn after_now(next: Option<i64>, now: i64) -> Result<(), EngineError> {
    match next {
        Some(at_ms) if at_ms <= now => Err(EngineError::NotAfterNow { at_ms, now }),
        _ => Ok(()),
    }
}

/// What a solve may change, kept so a failed standalone solve can be undone.
struct Saved {
    planet: Planet,
    buildings: Vec<Building>,
    builds: Vec<ShipBuild>,
    next_id: u64,
}

impl Saved {
    fn take(world: &World, planet: PlanetId) -> Result<Self, EngineError> {
        let p = world.planets.get(&planet).ok_or_else(|| {
            StateError::Link(format!("solve: planet {} does not exist", planet.0))
        })?;
        Ok(Self {
            planet: p.clone(),
            buildings: p
                .buildings
                .iter()
                .map(|id| world.buildings[id].clone())
                .collect(),
            builds: world
                .ship_builds
                .values()
                .filter(|b| p.buildings.contains(&b.shipyard))
                .cloned()
                .collect(),
            next_id: world.next_id,
        })
    }

    fn restore(self, world: &mut World) {
        let ids: BTreeSet<BuildingId> = self.buildings.iter().map(|b| b.id).collect();
        world.ship_builds.retain(|_, b| !ids.contains(&b.shipyard));
        for b in self.builds {
            world.ship_builds.insert(b.id, b);
        }
        for b in self.buildings {
            world.buildings.insert(b.id, b);
        }
        let next_id = self.next_id;
        world.ships.retain(|id, _| id.0 < next_id);
        world.next_id = next_id;
        world.planets.insert(self.planet.id, self.planet);
    }
}

/// Whether every resource of a build's cost is delivered.
fn all_done(parts: &Deliveries) -> bool {
    parts.values().all(|p| p.done())
}

/// How many builds a shipyard of `kind` runs at once; 0 for a kind without the role.
pub(crate) fn parallel_builds(rules: &Rules, kind: crate::state::BuildingKind) -> u32 {
    match rules.buildings.get(&kind).map(|b| b.role) {
        Some(Role::Shipyard { parallel_builds }) => parallel_builds,
        _ => 0,
    }
}

fn earliest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests;
