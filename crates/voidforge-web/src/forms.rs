//! The command forms (P4.4, D-061): a submitted form read into the api-types [`CommandRequest`],
//! with the web's own checks first (phase4-ux §6.3), and the words of its outcome (§5.3, §6.4).
//!
//! - Every form posts `action` (the API's command `type`), `key` (the form key the page was
//!   rendered with) and `return_to` (the page it's on), beside the command's own fields. IDs are
//!   hidden fields, types and missions are radios, Assemble's ships are repeated `ship` fields,
//!   and cargo is typed in tonnes, one `cargo_{resource id}` field per resource, and converted
//!   exactly to grams (slice 72 PR 3: kinds and resources are the catalog's ids, D-092).
//! - A form also carries the names its success banner reads (a building's type, a fleet's
//!   origin or planet): the 200 carries only the command's own events (D-045), and a tampered
//!   name only changes what the player reads about their own action (§5.3).
//! - Nothing here calls the API: a [`Check`] is refused before any call.

use std::collections::{BTreeMap, BTreeSet};

use voidforge_api_types::command::{
    AssembleFleet, BuildBuilding, BuildingRef, CancelShipBuild, CommandAccepted, CommandRequest,
    FleetRef, QueueShip, SendFleet,
};
use voidforge_api_types::error::ErrorCode;
use voidforge_api_types::event::Event;
use voidforge_api_types::wire::{
    BuildingId, BuildingType, Cargo, FleetId, Mission, PlanetId, ResourceId, ShipBuildId, ShipId,
    ShipType,
};

use crate::catalog::{Catalog, raised, with_article};
use crate::format;
use crate::messages::Fill;
use crate::routes::local_path;

/// §6.3: a form key this session didn't issue (Q3): an old tab, a dropped key, or another site.
pub const EXPIRED_FORM: &str =
    "That form has expired. The page has fresh forms now: submit it again.";
/// §5.2: the host had already answered this form's key; its first answer follows.
pub const ALREADY_SUBMITTED: &str =
    "This form was already submitted; this is its result. Nothing was done twice.";
/// §5.1: after a 401 on a submit and the login that follows it.
pub const ORDER_NOT_SENT: &str = "Your session ended, so that order wasn't sent. Submit it again.";
/// A submit on an expired login: D-057's carried line, worded with "order" as the rest of the
/// copy is (dev-design's U9).
pub const ACTION_EXPIRED: &str =
    "Your login expired, so that order wasn't sent. Log in again, then submit it again.";
/// A submit without a login: the session ended or was never there, so there's nothing to send
/// with (P4.4's dev-design question U1, built as recommended).
pub const NOT_LOGGED_IN: &str =
    "You're not logged in, so that order wasn't sent. Log in, then submit it again.";

/// A form as it was posted: every field, in order, so the retry page can post it again exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Posted {
    /// The fields, decoded, as sent.
    pub pairs: Vec<(String, String)>,
}

impl Posted {
    /// Reads an `application/x-www-form-urlencoded` body. Anything undecodable reads as empty
    /// fields, which the checks then refuse.
    #[must_use]
    pub fn parse(body: &[u8]) -> Self {
        let pairs = reqwest::Url::parse("http://x/")
            .map(|mut u| {
                u.set_query(Some(&String::from_utf8_lossy(body)));
                u.query_pairs().into_owned().collect()
            })
            .unwrap_or_default();
        Self { pairs }
    }

    /// The first value of `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.pairs
            .iter()
            .filter(move |(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The form key, if it sent one.
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        self.get("key").filter(|k| !k.is_empty())
    }

    /// Where the outcome is shown: `return_to` when it's a local path, otherwise `/` (§5.1.5).
    #[must_use]
    pub fn return_to(&self) -> &str {
        self.get("return_to").and_then(local_path).unwrap_or("/")
    }
}

/// §5.5 (P4.4's D1): the retry page's back link, labelled from `return_to`'s path.
#[must_use]
pub fn back_label(return_to: &str) -> String {
    let path = return_to.split('?').next().unwrap_or("");
    if let Some(n) = path.strip_prefix("/planets/").and_then(number) {
        return format!("Back to Planet #{n}");
    }
    match path {
        "/fleets" => "Back to your fleets",
        "/universe" => "Back to the Universe",
        "/" => "Back to Home",
        _ => "Back",
    }
    .to_owned()
}

/// Why the web refused a form without calling (§6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// No building type chosen.
    BuildingType,
    /// No ship type chosen.
    ShipType,
    /// No mission chosen.
    Mission,
    /// No fleet chosen (the planet page's Send a fleet here).
    Fleet,
    /// No ship ticked.
    Ships,
    /// A cargo field that isn't tonnes.
    Cargo,
    /// A typed target that isn't a planet number.
    PlanetNumber,
    /// A ship twice: the API's `duplicate_ship_ids`, caught first.
    DuplicateShips,
    /// A field the web's own forms always send well is missing or wrong: a bug or a tampered
    /// form (P4.4's dev-design question U2, built as recommended).
    Malformed,
}

impl Check {
    /// The sentence (§6.3), and the API's code where the check stands in for one.
    #[must_use]
    pub fn copy(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::BuildingType => ("Choose a building type.", None),
            Self::ShipType => ("Choose a ship type.", None),
            Self::Mission => ("Choose a mission.", None),
            Self::Fleet => ("Choose a fleet.", None),
            Self::Ships => ("Pick at least one ship.", None),
            Self::Cargo => ("Enter cargo in tonnes, like 250 or 12.5.", None),
            Self::PlanetNumber => ("Enter a planet number, like 12.", None),
            Self::DuplicateShips => (
                "A ship was picked twice. Reload the page and pick each ship once.",
                Some(ErrorCode::DuplicateShipIds.as_str()),
            ),
            Self::Malformed => (
                "That form couldn't be read, so nothing was sent. This is a bug in the web client; reload the page and try again.",
                None,
            ),
        }
    }
}

/// The prefix of a cargo field: `cargo_iron_ore` is the iron ore to load, in tonnes.
pub const CARGO_FIELD: &str = "cargo_";
/// The prefix of an unload form's aboard field: `aboard_iron_ore_g`, in grams; `_g` ends it.
pub const ABOARD_FIELD: &str = "aboard_";

/// What a success's first line says, from the form's own fields (§5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// `build_building`.
    Built(BuildingType, u64),
    /// `cancel_construction`: the type and the building.
    ConstructionCancelled(BuildingType, u64),
    /// `demolish_building`.
    Demolishing(BuildingType, u64),
    /// `queue_ship`: the ship type, the Shipyard, and the Shipyard's kind when the form names
    /// it (only when the rules have more than one).
    Queued(ShipType, u64, Option<BuildingType>),
    /// `cancel_ship_build`: the build, and its ship type when the form names it (only when
    /// costs are in more than one resource).
    BuildCancelled(u64, Option<ShipType>),
    /// `assemble_fleet`: how many ships, and the planet.
    Assembled(usize, u64),
    /// `send_fleet`: the fleet, the target and the mission.
    Sent(u64, u64, Mission),
    /// `recall_fleet`: the fleet and where it returns to.
    TurnedBack(u64, u64),
    /// `disband_fleet`: the fleet and the planet its ships stay on.
    Disbanded(u64, u64),
    /// `trigger_unload`: the fleet, the planet it's at, and the cargo its page showed aboard.
    /// The core's Trigger unload emits no event (only an arrival does), so the words come from
    /// what's aboard after it: P4.4 round 1, QA's F1.
    Unloaded {
        /// The fleet.
        fleet: u64,
        /// The planet it unloads into.
        planet: u64,
        /// What the page showed aboard.
        shown: Cargo,
    },
}

/// A checked form: the command, its success words, and the numbers its refusals name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// What `POST /commands` sends.
    pub command: CommandRequest,
    /// The success line's facts.
    pub done: Done,
    /// The planet and target a refusal's copy names (§6.1).
    pub fill: Fill,
}

impl Order {
    /// Where the browser goes after a 200: Fleets after Assemble and Send, where the fleet is
    /// managed and `arrives_at` shows (§5.3); otherwise the form's page.
    #[must_use]
    pub fn after_success<'a>(&self, return_to: &'a str) -> &'a str {
        match &self.done {
            Done::Assembled(..) | Done::Sent(..) => "/fleets",
            _ => return_to,
        }
    }
}

/// A number the web takes: digits only, within u64.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A kind as a form sends it: the catalog's id. Whether the rules have it is the API's check (a
/// 400 naming it, D-092); the web only refuses text that isn't of the id form.
fn building_type(text: &str) -> Option<BuildingType> {
    BuildingType::try_from(text.to_owned()).ok()
}

fn ship_type(text: &str) -> Option<ShipType> {
    ShipType::try_from(text.to_owned()).ok()
}

/// The amounts of the fields named `{prefix}{resource id}{suffix}`, read by `read`, zeros left
/// out (a zero is none). Err for a field whose id or amount doesn't read.
fn amounts(
    p: &Posted,
    prefix: &str,
    suffix: &str,
    read: impl Fn(&str) -> Option<i64>,
) -> Option<Cargo> {
    let mut out = BTreeMap::new();
    for (k, v) in &p.pairs {
        let Some(id) = k.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix)) else {
            continue;
        };
        let id = ResourceId::try_from(id.to_owned()).ok()?;
        let g = read(v)?;
        if g != 0 && out.insert(id, g).is_some() {
            return None;
        }
    }
    Some(Cargo(out))
}

fn mission(text: &str) -> Option<Mission> {
    match text {
        "colonize" => Some(Mission::Colonize),
        "transport" => Some(Mission::Transport),
        "move" => Some(Mission::Move),
        _ => None,
    }
}

/// A choice the player makes (a radio or the fleet select): absent or empty is `missing`; a
/// value no form offers is [`Check::Malformed`].
fn chosen<T>(
    p: &Posted,
    name: &str,
    missing: Check,
    read: fn(&str) -> Option<T>,
) -> Result<T, Check> {
    match p.get(name).filter(|v| !v.is_empty()) {
        None => Err(missing),
        Some(v) => read(v).ok_or(Check::Malformed),
    }
}

/// A hidden field the form always sends.
fn hidden<T>(p: &Posted, name: &str, read: fn(&str) -> Option<T>) -> Result<T, Check> {
    p.get(name).and_then(read).ok_or(Check::Malformed)
}

/// Reads and checks a form (§6.3), before any call.
///
/// # Errors
/// The first [`Check`] it fails.
pub fn order(p: &Posted) -> Result<Order, Check> {
    let action = p.get("action").unwrap_or("");
    let mut fill = Fill::default();
    let (command, done) = match action {
        "build_building" => {
            let planet = hidden(p, "planet_id", number)?;
            fill.planet = Some(planet);
            let t = chosen(p, "building_type", Check::BuildingType, building_type)?;
            (
                CommandRequest::BuildBuilding(BuildBuilding {
                    planet_id: PlanetId(planet),
                    building_type: t.clone(),
                }),
                Done::Built(t, planet),
            )
        }
        "cancel_construction" | "demolish_building" => {
            let b = hidden(p, "building_id", number)?;
            let t = hidden(p, "building_type", building_type)?;
            let r = BuildingRef {
                building_id: BuildingId(b),
            };
            if action == "cancel_construction" {
                (
                    CommandRequest::CancelConstruction(r),
                    Done::ConstructionCancelled(t, b),
                )
            } else {
                (CommandRequest::DemolishBuilding(r), Done::Demolishing(t, b))
            }
        }
        "queue_ship" => {
            let yard = hidden(p, "shipyard_id", number)?;
            let t = chosen(p, "ship_type", Check::ShipType, ship_type)?;
            let kind = p.get("shipyard_type").map(building_type);
            let kind = kind.map(|k| k.ok_or(Check::Malformed)).transpose()?;
            (
                CommandRequest::QueueShip(QueueShip {
                    shipyard_id: BuildingId(yard),
                    ship_type: t.clone(),
                }),
                Done::Queued(t, yard, kind),
            )
        }
        "cancel_ship_build" => {
            let n = hidden(p, "ship_build_id", number)?;
            let t = p.get("ship_type").map(ship_type);
            let t = t.map(|t| t.ok_or(Check::Malformed)).transpose()?;
            (
                CommandRequest::CancelShipBuild(CancelShipBuild {
                    ship_build_id: ShipBuildId(n),
                }),
                Done::BuildCancelled(n, t),
            )
        }
        "assemble_fleet" => {
            let planet = hidden(p, "planet_id", number)?;
            fill.planet = Some(planet);
            let ids = p
                .all("ship")
                .map(|s| number(s).map(ShipId))
                .collect::<Option<Vec<_>>>()
                .ok_or(Check::Malformed)?;
            if ids.is_empty() {
                return Err(Check::Ships);
            }
            let mut seen = BTreeSet::new();
            if !ids.iter().all(|id| seen.insert(*id)) {
                return Err(Check::DuplicateShips);
            }
            // A form without cargo fields (not your planet) sends none.
            let cargo = amounts(p, CARGO_FIELD, "", format::parse_tonnes).ok_or(Check::Cargo)?;
            let n = ids.len();
            (
                CommandRequest::AssembleFleet(AssembleFleet {
                    planet_id: PlanetId(planet),
                    ship_ids: ids,
                    cargo,
                }),
                Done::Assembled(n, planet),
            )
        }
        "send_fleet" => {
            let fleet = chosen(p, "fleet_id", Check::Fleet, number)?;
            let target = number(p.get("target_planet_id").unwrap_or("").trim())
                .ok_or(Check::PlanetNumber)?;
            fill.target = Some(target);
            let m = chosen(p, "mission", Check::Mission, mission)?;
            (
                CommandRequest::SendFleet(SendFleet {
                    fleet_id: FleetId(fleet),
                    target_planet_id: PlanetId(target),
                    mission: m,
                }),
                Done::Sent(fleet, target, m),
            )
        }
        "recall_fleet" => {
            let fleet = hidden(p, "fleet_id", number)?;
            let origin = hidden(p, "origin", number)?;
            (
                CommandRequest::RecallFleet(FleetRef {
                    fleet_id: FleetId(fleet),
                }),
                Done::TurnedBack(fleet, origin),
            )
        }
        "disband_fleet" => {
            let fleet = hidden(p, "fleet_id", number)?;
            let planet = hidden(p, "planet_id", number)?;
            (
                CommandRequest::DisbandFleet(FleetRef {
                    fleet_id: FleetId(fleet),
                }),
                Done::Disbanded(fleet, planet),
            )
        }
        "trigger_unload" => {
            let fleet = hidden(p, "fleet_id", number)?;
            let planet = hidden(p, "planet_id", number)?;
            let shown = amounts(p, ABOARD_FIELD, "_g", |v| {
                v.parse::<i64>().ok().filter(|g| *g >= 0)
            })
            .ok_or(Check::Malformed)?;
            (
                CommandRequest::TriggerUnload(FleetRef {
                    fleet_id: FleetId(fleet),
                }),
                Done::Unloaded {
                    fleet,
                    planet,
                    shown,
                },
            )
        }
        _ => return Err(Check::Malformed),
    };
    Ok(Order {
        command,
        done,
        fill,
    })
}

/// Cargo as §6.4 reads it: `{ore} of ore and {ingots} of ingots`, leaving out a zero
/// resource; every resource at 0 t when all are 0.
fn cargo_words(c: &Cargo, names: &Catalog) -> String {
    names.amounts_and(&c.0).unwrap_or_else(|| {
        let zeros: Vec<String> = names
            .resources()
            .map(|r| format!("{} of {}", format::mass(0), r.names.short))
            .collect();
        crate::catalog::and_list(&zeros)
    })
}

/// §6.4: one line per event the command returned.
#[must_use]
pub fn event_line(e: &Event, names: &Catalog) -> String {
    match e {
        Event::BuildingCompleted {
            planet_id,
            building_id,
            building_type,
        } => format!(
            "{} #{} on Planet #{} is complete.",
            names.building_name(building_type),
            building_id.0,
            planet_id.0
        ),
        Event::ShipCompleted {
            planet_id,
            ship_id,
            ship_type,
            ..
        } => format!(
            "{} (#{}) is ready on Planet #{}'s roster.",
            raised(&with_article(&names.ship_name(ship_type))),
            ship_id.0,
            planet_id.0
        ),
        Event::DemolitionCompleted {
            planet_id,
            building_id,
            building_type,
        } => format!(
            "{} #{} on Planet #{} is demolished; its slot is free.",
            names.building_name(building_type),
            building_id.0,
            planet_id.0
        ),
        Event::FleetArrived {
            fleet_id,
            planet_id,
            mission,
        } => format!(
            "Fleet #{} arrived at Planet #{} ({}).",
            fleet_id.0,
            planet_id.0,
            format::mission(*mission)
        ),
        Event::PlanetColonized { planet_id, .. } => {
            format!("Planet #{} is now yours.", planet_id.0)
        }
        Event::ColonizationFailed {
            planet_id,
            fleet_id,
        } => format!(
            "Planet #{} was taken first. Fleet #{} is stationed there with its cargo.",
            planet_id.0, fleet_id.0
        ),
        Event::CargoUnloaded {
            planet_id, cargo, ..
        } => format!(
            "Unloaded {} into Planet #{}.",
            cargo_words(cargo, names),
            planet_id.0
        ),
        Event::FleetRemoved { fleet_id, .. } => {
            format!("Fleet #{} used its last ship and is gone.", fleet_id.0)
        }
        Event::FleetReturned {
            fleet_id,
            planet_id,
        } => format!("Fleet #{} is back at Planet #{}.", fleet_id.0, planet_id.0),
    }
}

/// A success, in words: the first line (§5.3), from the form's own fields and never from an
/// event (D-028: a command emits none; the events in a 200 are the re-solve's, possibly another
/// fleet's), then one line per event (§6.4). An unload without a read of the fleet after it
/// gets the neutral line.
#[must_use]
pub fn done_lines(
    done: Done,
    accepted: &CommandAccepted,
    names: &Catalog,
) -> (String, Vec<String>) {
    done_lines_after(done, accepted, None, names)
}

/// The resources a kind's cost names, in order, as a sentence's "and" list (§10.2); the one
/// resource, or every building cost resource, when the kind is unknown.
fn cost_shorts(names: &Catalog, cost: Option<&BTreeMap<ResourceId, i64>>) -> String {
    match cost {
        Some(c) => names.shorts_and(&names.in_order(c.keys())),
        None => match names.one_resource() {
            Some(r) => names.short(r),
            None => names.shorts_and(&names.building_cost_resources()),
        },
    }
}

/// [`done_lines`], knowing what an unloaded fleet has aboard now (read after the 200: D-055's
/// read-your-writes), so an unload can say what moved without an event.
#[must_use]
pub fn done_lines_after(
    done: Done,
    accepted: &CommandAccepted,
    aboard_now: Option<&Cargo>,
    names: &Catalog,
) -> (String, Vec<String>) {
    let building_cost = |t: &BuildingType| cost_shorts(names, names.building(t).map(|b| &b.cost));
    let first = match done {
        Done::Built(t, p) => format!(
            "Done: construction of {} started on Planet #{p}. It draws {} until it's complete.",
            with_article(&names.building_name(&t)),
            building_cost(&t)
        ),
        Done::ConstructionCancelled(t, b) => format!(
            "Done: construction of {} #{b} cancelled. Its slot is free; the {} delivered are lost.",
            names.building_name(&t),
            building_cost(&t)
        ),
        Done::Demolishing(t, b) => format!(
            "Done: {} #{b} is being demolished. It has stopped working; its slot frees when demolition ends.",
            names.building_name(&t)
        ),
        Done::Queued(t, s, kind) => format!(
            "Done: {} was queued at {} #{s}.",
            with_article(&names.ship_name(&t)),
            kind.map_or_else(
                || names.sole_shipyard().unwrap_or("Shipyard").to_owned(),
                |k| names.building_name(&k)
            )
        ),
        Done::BuildCancelled(n, t) => format!(
            "Done: build #{n} cancelled. The {} delivered are lost.",
            cost_shorts(
                names,
                t.as_ref().and_then(|t| names.ship(t)).map(|s| &s.cost)
            )
        ),
        Done::Assembled(n, p) => format!(
            "Done: a fleet of {n} {} was assembled at Planet #{p}.",
            if n == 1 { "ship" } else { "ships" }
        ),
        Done::Sent(f, t, m) => format!(
            "Done: Fleet #{f} left for Planet #{t} ({}).",
            format::mission(m)
        ),
        Done::TurnedBack(f, o) => format!("Done: Fleet #{f} turned back to Planet #{o}."),
        Done::Disbanded(f, p) => {
            format!("Done: Fleet #{f} disbanded. Its ships are on Planet #{p}'s roster.")
        }
        Done::Unloaded {
            fleet,
            planet,
            shown,
        } => unload_line(fleet, planet, &shown, aboard_now, names),
    };
    let more = accepted
        .events
        .iter()
        .map(|e| event_line(e, names))
        .collect();
    (first, more)
}

/// An unload's words for what moved (§5.3): what went into storage, or that nothing did.
fn moved_line(moved: &Cargo, planet: u64, names: &Catalog) -> String {
    if moved.0.values().all(|g| *g == 0) {
        NOTHING_UNLOADED.to_owned()
    } else {
        format!(
            "Done: unloaded {} into Planet #{planet}.",
            cargo_words(moved, names)
        )
    }
}

/// §5.3: an accepted unload that moved nothing (D-029).
const NOTHING_UNLOADED: &str =
    "Done, but nothing was unloaded: the planet's storage is full. The cargo stays aboard.";

/// An unload's words without an event (the lead's T9): what moved is what the page showed
/// aboard minus what the fleet has now. "Nothing was unloaded" only when something was shown
/// and exactly that is still aboard; when part moved, what stays aboard too (dev-design, round
/// 1); the neutral line when the read failed, the fleet is gone from it, or the numbers don't fit
/// (more aboard now than shown, or a resource aboard now the page didn't show).
fn unload_line(
    fleet: u64,
    planet: u64,
    shown: &Cargo,
    now: Option<&Cargo>,
    names: &Catalog,
) -> String {
    let neutral =
        || format!("Done: Fleet #{fleet} unloaded what fit into Planet #{planet}'s storage.");
    let Some(now) = now else {
        return neutral();
    };
    if now.0.iter().any(|(r, g)| *g > shown.get(r.as_str())) {
        return neutral();
    }
    let moved = Cargo(
        shown
            .0
            .iter()
            .map(|(r, g)| (r.clone(), g - now.get(r.as_str())))
            .filter(|(_, g)| *g != 0)
            .collect(),
    );
    let anything_shown = shown.0.values().any(|g| *g > 0);
    match (moved.0.is_empty(), anything_shown) {
        (true, true) => NOTHING_UNLOADED.to_owned(),
        (true, false) => neutral(),
        (false, _) if now.0.values().any(|g| *g > 0) => format!(
            "{} {} stays aboard: the storage is full.",
            moved_line(&moved, planet, names),
            cargo_words(now, names)
        ),
        (false, _) => moved_line(&moved, planet, names),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rules v0's catalog, as `/rules` answers it.
    fn v0() -> Catalog {
        Catalog::new(serde_json::from_str(include_str!("../tests/fixtures/rules_v0.json")).unwrap())
    }

    fn bt(id: &str) -> BuildingType {
        BuildingType::try_from(id.to_owned()).unwrap()
    }

    fn st(id: &str) -> ShipType {
        ShipType::try_from(id.to_owned()).unwrap()
    }

    /// A cargo of ore and ingots, the zeros left out as a view lists it.
    fn ore_ingots(ore: i64, ingots: i64) -> Cargo {
        let mut c = BTreeMap::new();
        for (id, g) in [("iron_ore", ore), ("iron_ingot", ingots)] {
            if g != 0 {
                c.insert(ResourceId::try_from(id.to_owned()).unwrap(), g);
            }
        }
        Cargo(c)
    }

    fn posted(pairs: &[(&str, &str)]) -> Posted {
        Posted {
            pairs: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_body_decodes_in_order_with_repeats() {
        let p = Posted::parse(
            b"action=assemble_fleet&ship=3&ship=1&ore=1.5&return_to=%2Fplanets%2F4&x=a+b%26c",
        );
        assert_eq!(p.get("ship"), Some("3"));
        assert_eq!(p.all("ship").collect::<Vec<_>>(), ["3", "1"]);
        assert_eq!(p.return_to(), "/planets/4");
        assert_eq!(p.get("x"), Some("a b&c"));
    }

    #[test]
    fn return_to_is_a_local_path_or_home() {
        for (sent, used) in [
            (Some("/fleets"), "/fleets"),
            (Some("/universe?around=4"), "/universe?around=4"),
            (Some("//evil.example"), "/"),
            (Some("https://evil.example/"), "/"),
            (Some("/\\evil.example"), "/"),
            (Some("evil"), "/"),
            (Some(""), "/"),
            (None, "/"),
        ] {
            let p = posted(&sent.map(|s| vec![("return_to", s)]).unwrap_or_default());
            assert_eq!(p.return_to(), used, "{sent:?}");
        }
    }

    #[test]
    fn the_back_link_names_the_page_it_returns_to() {
        for (to, label) in [
            ("/planets/4", "Back to Planet #4"),
            ("/fleets", "Back to your fleets"),
            ("/fleets?target=9", "Back to your fleets"),
            ("/universe", "Back to the Universe"),
            ("/universe?x=1&y=2&z=3&radius=4", "Back to the Universe"),
            ("/", "Back to Home"),
            ("/planets/x", "Back"),
            ("/planets/4/demolish/2", "Back"),
            ("/leaderboard", "Back"),
        ] {
            assert_eq!(back_label(to), label, "{to}");
        }
    }

    #[test]
    fn each_action_reads_into_its_command() {
        let cases: Vec<(Vec<(&str, &str)>, CommandRequest)> = vec![
            (
                vec![
                    ("action", "build_building"),
                    ("planet_id", "4"),
                    ("building_type", "shipyard"),
                ],
                CommandRequest::BuildBuilding(BuildBuilding {
                    planet_id: PlanetId(4),
                    building_type: bt("shipyard"),
                }),
            ),
            (
                vec![
                    ("action", "cancel_construction"),
                    ("building_id", "15"),
                    ("building_type", "drill"),
                ],
                CommandRequest::CancelConstruction(BuildingRef {
                    building_id: BuildingId(15),
                }),
            ),
            (
                vec![
                    ("action", "demolish_building"),
                    ("building_id", "12"),
                    ("building_type", "refinery"),
                ],
                CommandRequest::DemolishBuilding(BuildingRef {
                    building_id: BuildingId(12),
                }),
            ),
            (
                vec![
                    ("action", "queue_ship"),
                    ("shipyard_id", "15"),
                    ("ship_type", "cargo_vessel"),
                ],
                CommandRequest::QueueShip(QueueShip {
                    shipyard_id: BuildingId(15),
                    ship_type: st("cargo_vessel"),
                }),
            ),
            (
                vec![("action", "cancel_ship_build"), ("ship_build_id", "20")],
                CommandRequest::CancelShipBuild(CancelShipBuild {
                    ship_build_id: ShipBuildId(20),
                }),
            ),
            (
                vec![
                    ("action", "assemble_fleet"),
                    ("planet_id", "4"),
                    ("ship", "31"),
                    ("ship", "30"),
                    ("cargo_iron_ore", ""),
                    ("cargo_iron_ingot", "500.000001"),
                ],
                CommandRequest::AssembleFleet(AssembleFleet {
                    planet_id: PlanetId(4),
                    ship_ids: vec![ShipId(31), ShipId(30)],
                    cargo: ore_ingots(0, 500_000_001),
                }),
            ),
            (
                vec![
                    ("action", "send_fleet"),
                    ("fleet_id", "7"),
                    ("target_planet_id", " 12 "),
                    ("mission", "colonize"),
                ],
                CommandRequest::SendFleet(SendFleet {
                    fleet_id: FleetId(7),
                    target_planet_id: PlanetId(12),
                    mission: Mission::Colonize,
                }),
            ),
            (
                vec![
                    ("action", "recall_fleet"),
                    ("fleet_id", "8"),
                    ("origin", "4"),
                ],
                CommandRequest::RecallFleet(FleetRef {
                    fleet_id: FleetId(8),
                }),
            ),
            (
                vec![
                    ("action", "disband_fleet"),
                    ("fleet_id", "8"),
                    ("planet_id", "9"),
                ],
                CommandRequest::DisbandFleet(FleetRef {
                    fleet_id: FleetId(8),
                }),
            ),
            (
                vec![
                    ("action", "trigger_unload"),
                    ("fleet_id", "8"),
                    ("planet_id", "4"),
                    ("aboard_iron_ore_g", "0"),
                    ("aboard_iron_ingot_g", "5"),
                ],
                CommandRequest::TriggerUnload(FleetRef {
                    fleet_id: FleetId(8),
                }),
            ),
        ];
        for (pairs, want) in cases {
            assert_eq!(
                order(&posted(&pairs)).map(|o| o.command),
                Ok(want),
                "{pairs:?}"
            );
        }
    }

    #[test]
    fn the_web_s_own_checks_refuse_before_any_call() {
        for (pairs, check) in [
            (
                vec![("action", "build_building"), ("planet_id", "4")],
                Check::BuildingType,
            ),
            (
                vec![
                    ("action", "build_building"),
                    ("planet_id", "4"),
                    ("building_type", ""),
                ],
                Check::BuildingType,
            ),
            (
                vec![
                    ("action", "build_building"),
                    ("planet_id", "4"),
                    // Not an id at all; an id `/rules` lacks is the API's 400 (D-092).
                    ("building_type", "Castle!"),
                ],
                Check::Malformed,
            ),
            (
                vec![("action", "build_building"), ("building_type", "drill")],
                Check::Malformed,
            ),
            (
                vec![("action", "queue_ship"), ("shipyard_id", "15")],
                Check::ShipType,
            ),
            (
                vec![
                    ("action", "send_fleet"),
                    ("fleet_id", ""),
                    ("target_planet_id", "12"),
                    ("mission", "move"),
                ],
                Check::Fleet,
            ),
            (
                vec![
                    ("action", "send_fleet"),
                    ("fleet_id", "7"),
                    ("target_planet_id", "twelve"),
                    ("mission", "move"),
                ],
                Check::PlanetNumber,
            ),
            (
                vec![
                    ("action", "send_fleet"),
                    ("fleet_id", "7"),
                    ("target_planet_id", "-1"),
                    ("mission", "move"),
                ],
                Check::PlanetNumber,
            ),
            (
                vec![
                    ("action", "send_fleet"),
                    ("fleet_id", "7"),
                    ("target_planet_id", "12"),
                ],
                Check::Mission,
            ),
            (
                vec![("action", "assemble_fleet"), ("planet_id", "4")],
                Check::Ships,
            ),
            (
                vec![
                    ("action", "assemble_fleet"),
                    ("planet_id", "4"),
                    ("ship", "3"),
                    ("ship", "3"),
                ],
                Check::DuplicateShips,
            ),
            (
                vec![
                    ("action", "assemble_fleet"),
                    ("planet_id", "4"),
                    ("ship", "3"),
                    ("cargo_iron_ore", "12.5t"),
                ],
                Check::Cargo,
            ),
            (
                vec![
                    ("action", "assemble_fleet"),
                    ("planet_id", "4"),
                    ("ship", "3"),
                    ("cargo_iron_ingot", "-1"),
                ],
                Check::Cargo,
            ),
            (
                vec![
                    ("action", "assemble_fleet"),
                    ("planet_id", "4"),
                    ("ship", "x"),
                ],
                Check::Malformed,
            ),
            (
                vec![("action", "recall_fleet"), ("fleet_id", "8")],
                Check::Malformed,
            ),
            (vec![("action", "launch_missiles")], Check::Malformed),
            (vec![], Check::Malformed),
        ] {
            assert_eq!(order(&posted(&pairs)), Err(check), "{pairs:?}");
        }
    }

    #[test]
    fn a_refusal_names_the_form_s_planet_and_target() {
        let o = order(&posted(&[
            ("action", "build_building"),
            ("planet_id", "4"),
            ("building_type", "drill"),
        ]))
        .unwrap();
        assert_eq!(
            o.fill,
            Fill {
                planet: Some(4),
                target: None,
                names: None,
            }
        );
        let o = order(&posted(&[
            ("action", "send_fleet"),
            ("fleet_id", "7"),
            ("target_planet_id", "12"),
            ("mission", "move"),
        ]))
        .unwrap();
        assert_eq!(
            o.fill,
            Fill {
                planet: None,
                target: Some(12),
                names: None,
            }
        );
        assert_eq!(o.after_success("/planets/4"), "/fleets");
    }

    fn accepted(events: serde_json::Value) -> CommandAccepted {
        serde_json::from_value(serde_json::json!({
            "seq": 5, "game_time": "2026-10-20T18:04:12.000Z", "events": events,
        }))
        .unwrap()
    }

    fn unloaded(ore: i64, ingots: i64) -> Done {
        Done::Unloaded {
            fleet: 8,
            planet: 4,
            shown: ore_ingots(ore, ingots),
        }
    }

    fn aboard(ore: i64, ingots: i64) -> Option<Cargo> {
        Some(ore_ingots(ore, ingots))
    }

    /// The lead's T9 with dev-design's three outcomes: what moved is shown minus now aboard.
    #[test]
    fn an_unload_says_what_moved_from_the_fleet_after_it() {
        let none = accepted(serde_json::json!([]));
        let neutral = "Done: Fleet #8 unloaded what fit into Planet #4's storage.";
        for (done, now, line) in [
            (
                unloaded(0, 500_000_000),
                aboard(0, 0),
                "Done: unloaded 500.0 t of ingots into Planet #4.",
            ),
            (
                unloaded(250_000_000, 500_000_000),
                aboard(0, 0),
                "Done: unloaded 250.0 t of ore and 500.0 t of ingots into Planet #4.",
            ),
            (
                unloaded(0, 500_000_000),
                aboard(0, 20_000_000),
                "Done: unloaded 480.0 t of ingots into Planet #4. 20.0 t of ingots stays aboard: the storage is full.",
            ),
            (
                unloaded(250_000_000, 500_000_000),
                aboard(250_000_000, 0),
                "Done: unloaded 500.0 t of ingots into Planet #4. 250.0 t of ore stays aboard: the storage is full.",
            ),
            (
                unloaded(0, 500_000_000),
                aboard(0, 500_000_000),
                "Done, but nothing was unloaded: the planet's storage is full. The cargo stays aboard.",
            ),
            // The guards: no read, more aboard than shown, nothing shown.
            (unloaded(0, 500_000_000), None, neutral),
            (unloaded(0, 500_000_000), aboard(1, 500_000_000), neutral),
            (unloaded(0, 500_000_000), aboard(0, 500_000_001), neutral),
            (unloaded(0, 0), aboard(0, 0), neutral),
        ] {
            assert_eq!(
                done_lines_after(done.clone(), &none, now.as_ref(), &v0()),
                (line.to_owned(), vec![]),
                "{done:?} {now:?}"
            );
        }
    }

    /// Point 6 of dev-design's round-1 note: a re-solve's `cargo_unloaded` (another fleet arriving)
    /// is an event line, never this unload's result.
    #[test]
    fn an_event_in_the_answer_never_decides_a_success_line() {
        let other = accepted(serde_json::json!([{
            "type": "cargo_unloaded", "planet_id": 4, "fleet_id": 9,
            "cargo": {"iron_ingot": 100_000_000},
        }]));
        assert_eq!(
            done_lines_after(unloaded(0, 500_000_000), &other, aboard(0, 500_000_000).as_ref(), &v0()),
            (
                "Done, but nothing was unloaded: the planet's storage is full. The cargo stays aboard.".to_owned(),
                vec!["Unloaded 100.0 t of ingots into Planet #4.".to_owned()]
            )
        );
        assert_eq!(
            done_lines(Done::Disbanded(8, 4), &other, &v0()).1,
            ["Unloaded 100.0 t of ingots into Planet #4."]
        );
    }

    #[test]
    fn every_event_has_its_line() {
        let all = accepted(serde_json::json!([
            {"type": "building_completed", "planet_id": 4, "building_id": 15, "building_type": "shipyard"},
            {"type": "ship_completed", "planet_id": 4, "shipyard_id": 15, "ship_id": 30, "ship_type": "colony_ship"},
            {"type": "demolition_completed", "planet_id": 4, "building_id": 12, "building_type": "drill"},
            {"type": "fleet_arrived", "fleet_id": 8, "planet_id": 12, "mission": "colonize"},
            {"type": "planet_colonized", "planet_id": 12, "owner": "01890a5d-ac96-774b-bcce-b302099a8057", "fleet_id": 8, "ship_id": 30},
            {"type": "colonization_failed", "planet_id": 12, "fleet_id": 8},
            {"type": "cargo_unloaded", "planet_id": 12, "fleet_id": 8, "cargo": {"iron_ore": 250_000_000, "iron_ingot": 500_000_000}},
            {"type": "fleet_removed", "fleet_id": 8, "planet_id": 12},
            {"type": "fleet_returned", "fleet_id": 9, "planet_id": 4},
        ]));
        let (first, more) = done_lines(Done::Queued(st("cargo_vessel"), 15, None), &all, &v0());
        assert_eq!(first, "Done: a Cargo Vessel was queued at Shipyard #15.");
        assert_eq!(
            more,
            [
                "Shipyard #15 on Planet #4 is complete.",
                "A Colony Ship (#30) is ready on Planet #4's roster.",
                "Drill #12 on Planet #4 is demolished; its slot is free.",
                "Fleet #8 arrived at Planet #12 (Colonize).",
                "Planet #12 is now yours.",
                "Planet #12 was taken first. Fleet #8 is stationed there with its cargo.",
                "Unloaded 250.0 t of ore and 500.0 t of ingots into Planet #12.",
                "Fleet #8 used its last ship and is gone.",
                "Fleet #9 is back at Planet #4.",
            ]
        );
    }

    #[test]
    fn each_success_line_is_section_5_3_s() {
        let none = accepted(serde_json::json!([]));
        for (done, line) in [
            (
                Done::Built(bt("shipyard"), 4),
                "Done: construction of a Shipyard started on Planet #4. It draws ingots until it's complete.",
            ),
            (
                Done::ConstructionCancelled(bt("shipyard"), 15),
                "Done: construction of Shipyard #15 cancelled. Its slot is free; the ingots delivered are lost.",
            ),
            (
                Done::Demolishing(bt("drill"), 12),
                "Done: Drill #12 is being demolished. It has stopped working; its slot frees when demolition ends.",
            ),
            (
                Done::Queued(st("colony_ship"), 15, None),
                "Done: a Colony Ship was queued at Shipyard #15.",
            ),
            (
                Done::BuildCancelled(20, None),
                "Done: build #20 cancelled. The ingots delivered are lost.",
            ),
            (
                Done::Assembled(2, 4),
                "Done: a fleet of 2 ships was assembled at Planet #4.",
            ),
            (
                Done::Assembled(1, 4),
                "Done: a fleet of 1 ship was assembled at Planet #4.",
            ),
            (
                Done::Sent(7, 12, Mission::Transport),
                "Done: Fleet #7 left for Planet #12 (Transport).",
            ),
            (
                Done::TurnedBack(8, 4),
                "Done: Fleet #8 turned back to Planet #4.",
            ),
            (
                Done::Disbanded(8, 9),
                "Done: Fleet #8 disbanded. Its ships are on Planet #9's roster.",
            ),
        ] {
            assert_eq!(
                done_lines(done.clone(), &none, &v0()),
                (line.to_owned(), vec![]),
                "{done:?}"
            );
        }
    }
}
