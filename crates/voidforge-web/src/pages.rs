//! The pages: plain HTML from maud, browser default styles, no script. P4.1 (D-057) brought the
//! login's pages; P4.2 (D-059) the frame every page shares (phase4-ux §2), Home's data (§4.1),
//! and the pages for a failed read: the retry page (§5.5) and the full universe (§4.1). P4.3
//! (D-060) brings the game's pages: Planet (§4.2), Fleets (§4.3), Universe (§4.4) and
//! Leaderboard (§4.5), with the navigation and the freshness line (§2) and the edge states of
//! §4.6. Every value is formatted by [`crate::format`]; nothing here formats a number.
//!
//! P4.4 (D-061) brings the forms that act (§5.3): each posts to `/act` with the page's form key,
//! its `return_to` and its `action`. The four irreversible actions are links to their confirm
//! pages (§5.4), which carry the real form. §4.3's lines that explain why an action isn't offered
//! stay where it's hidden, and §5.7's cost lines show when `/rules` answered.
//!
//! Slice 72 PR 3 (D-092; phase4-ux §10): every kind and resource is named from `/rules`, through
//! [`Catalog`]. The pages that name one take it; when `/rules` fails they answer the page retry
//! instead, and Home and the landing leave out what needs it.

use maud::{DOCTYPE, Markup, html};
use voidforge_api_types::error::ErrorCode;
use voidforge_api_types::rules::RoleRules;
use voidforge_api_types::view::{
    BuildingView, FleetShip, FleetView, FleetsView, FlowStatus, Leaderboard, PlanetView,
    PlanetsNearView, PlayerView, ShipBuildState, ShipBuildView,
};
use voidforge_api_types::wire::{
    BuildingId, BuildingType, Cargo, Mission, PlayerId, Position, ResourceId, Timestamp,
};

use crate::catalog::{Catalog, Flow, and_list, raised};
use crate::format;
use crate::forms::{self, Posted};
use crate::messages::{self, Context, Fill, Message};
use crate::session::{Banner, LoggedIn};

/// A line shown above the logged-out Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The login expired, or the API stopped accepting it.
    Expired,
    /// The viewer just logged out (§4.1; P4.3's E9).
    LoggedOut,
    /// A form was submitted on an expired login, so it wasn't sent (D-057, carried to P4.4).
    ActionExpired,
    /// A form was submitted without a login, so it wasn't sent (P4.4).
    NotLoggedIn,
    /// A registration just created a login (phase6-ux §1.3; P6.4). Set in the session, once.
    Registered,
}

/// The advisor's sentence for an expired login (P4.1 A4; kept for P4.2 by its A1).
pub const EXPIRED: &str = "Your login has expired. Log in again.";
/// §5.6's one-shot line after logging in again from an ended session (carried by D-059).
pub const RENEWED: &str = "Your session had ended; you're logged in again.";
/// An operational Shipyard that no build names (P4.3 QA's F1): the server calls it `halted`
/// (D-025: no active builds), which isn't a shortage of ingots.
pub const IDLE_SHIPYARD: &str = "idle: no ships building";
/// phase6-ux §7: the one-shot line on `/` after a registration.
pub const REGISTERED: &str = "Your account is ready. Log in with your email address and password.";
/// phase6-ux §7: the one-shot banner when a logged-in visitor opens or posts `/register`.
pub const ALREADY_LOGGED_IN: &str =
    "You're already logged in. To register another account, log out first.";
/// §4.1's line after a logout.
pub const LOGGED_OUT: &str = "You're logged out.";
/// §4.6 (E8): a planet path that isn't a number, shown with `invalid_query`.
pub const NOT_A_PLANET_NUMBER: &str = "That isn't a planet number. Planet numbers look like 12.";
/// §6.3: a Universe search the web can't convert.
pub const UNIVERSE_INPUT: &str = "Enter numbers like 150 or −20.5; the radius must be 0 or more.";
/// §4.4: `invalid_query` from a search the web already checked means too many planets.
pub const TOO_MANY_PLANETS: &str =
    "Too many planets in that area (more than 1,000). Use a smaller radius.";
/// §6.1's note: `unavailable` on the leaderboard, before its first build.
pub const LEADERBOARD_NOT_READY: &str = "The leaderboard isn't ready yet. Try again in a moment.";

/// A page the navigation names (§2; P4.3's D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    /// `/`.
    Home,
    /// `/fleets`.
    Fleets,
    /// `/universe`.
    Universe,
    /// `/leaderboard`.
    Leaderboard,
    /// `/catalog` (slice 73 PR 3).
    Catalog,
}

const NAV: [(Nav, &str, &str); 5] = [
    (Nav::Home, "/", "Home"),
    (Nav::Fleets, "/fleets", "Fleets"),
    (Nav::Universe, "/universe", "Universe"),
    (Nav::Leaderboard, "/leaderboard", "Leaderboard"),
    (Nav::Catalog, "/catalog", "Catalog"),
];

/// What every page's frame shows: the fast-rules line, and for a logged-in viewer who they are
/// and the navigation.
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame<'a> {
    /// The rules are `v0-fast` (§2). False when `/rules` failed: the line is left out.
    pub fast: bool,
    /// The viewer, when logged in. The navigation shows only then (D3).
    pub login: Option<&'a LoggedIn>,
    /// The viewer's player, when `/players/me` answered.
    pub me: Option<&'a PlayerView>,
    /// The page the viewer is on, shown as plain text in the navigation; None links all four
    /// (a planet page, D3).
    pub nav: Option<Nav>,
    /// The one-shot banner at the top of the page (§2).
    pub banner: Option<&'a Banner>,
}

fn layout(title: &str, frame: Frame<'_>, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) " – Voidforge" }
            }
            body {
                @if let Some(login) = frame.login {
                    nav {
                        p {
                            strong { "Voidforge" } " "
                            @for (i, (page, href, label)) in NAV.iter().enumerate() {
                                @if i > 0 { " · " }
                                @if frame.nav == Some(*page) {
                                    (label)
                                } @else {
                                    a href=(href) { (label) }
                                }
                            }
                            @if let Some(me) = frame.me {
                                " · You: " (named(&me.player_id)) " · score " (format::thousands(me.score))
                            }
                        }
                    }
                    p { "Logged in as " strong { (who(login)) } "." }
                    form method="post" action="/logout" {
                        button type="submit" { "Log out" }
                    }
                    hr;
                    @if let Some(banner) = frame.banner {
                        p {
                            strong { (banner.text) }
                            @if let Some(c) = &banner.code { " (" code { (c) } ")" }
                        }
                        @for line in &banner.more {
                            p { (line) }
                        }
                    }
                }
                @if frame.fast {
                    p { strong { "Fast test rules:" } " an hour of play takes a second. These timings aren't the real game's." }
                }
                (body)
            }
        }
    }
}

/// The frame's name for the viewer (phase6-ux §5): the `name` claim (the username, shown only to
/// its owner), then the email, then `you`.
fn who(login: &LoggedIn) -> &str {
    login
        .name
        .as_deref()
        .or(login.email.as_deref())
        .unwrap_or("you")
}

/// A player's short name, with the full ID in a hover (§3).
fn named(id: &PlayerId) -> Markup {
    html! { span title=(id.as_str()) { (format::short_name(id.as_str())) } }
}

/// A player as the viewer reads them: `you`, or the short name with the hover (§3).
fn player(id: &PlayerId, me: &PlayerId) -> Markup {
    html! {
        @if id == me { "you" } @else { (named(id)) }
    }
}

/// A planet's owner: `you`, a player, or `unowned` (§3).
fn owner(owner: Option<&PlayerId>, me: &PlayerId) -> Markup {
    html! {
        @match owner {
            Some(o) => (player(o, me)),
            None => "unowned",
        }
    }
}

fn planet_link(id: u64) -> Markup {
    html! { a href={ "/planets/" (id) } { "Planet #" (id) } }
}

/// The earliest of the times given, or None when every one is null (§2: several views).
fn earliest<'a>(times: impl IntoIterator<Item = Option<&'a Timestamp>>) -> Option<&'a Timestamp> {
    times
        .into_iter()
        .flatten()
        .min_by_key(|t| format::unix_ms(t).unwrap_or(i64::MIN))
}

/// §2's freshness line (copy, exact) and Refresh, a plain link to the same URL. `others` keeps
/// the clause about another player's fleet, with or without a `valid_until` (P4.3's design review
/// R2); the Fleets page drops it.
fn freshness(
    as_of: &Timestamp,
    valid_until: Option<&Timestamp>,
    others: bool,
    here: &str,
) -> Markup {
    html! {
        p {
            "As of " (format::clock(as_of, as_of)) ". "
            @match valid_until {
                Some(until) => {
                    "These values hold until " (format::clock(until, as_of))
                    @if others { ", unless another player's fleet arrives" }
                    "."
                }
                None => {
                    "Nothing is scheduled to change these values"
                    @if others { ", unless another player's fleet arrives" }
                    "."
                }
            }
            " " a href=(here) { "Refresh" }
        }
    }
}

/// phase6-ux §7: the landing page's paragraphs, in order (P6.5).
pub const LANDING_WHAT: &str =
    "A persistent space strategy game: build an empire across a universe of free-floating planets.";
/// phase6-ux §7: the landing page's second paragraph.
pub const LANDING_START: &str = "You start with a homeworld whose Drill mines iron ore and whose Refinery turns it into ingots. Spend the ingots on more buildings and a Shipyard, then send Colony Ships to claim new planets, with Cargo Vessels to supply them, because a new colony starts empty.";
/// phase6-ux §7: the landing page's third paragraph.
pub const LANDING_AWAY: &str = "The game keeps running while you're away: mines keep mining and fleets keep flying. Your score counts everything you own, and the leaderboard shows where you stand.";
/// phase6-ux §7: the landing page's `<h2>`.
pub const LANDING_HOW: &str = "How to start";
/// phase6-ux §7: the landing page's fourth paragraph, under the `<h2>`.
pub const LANDING_REGISTER: &str = "Voidforge is in a closed pre-alpha, so you need an invite to register. Register with your invite, a username, your email address and a password, then log in with the email address and password.";

/// Home, logged out: the landing page (phase6-ux §3; P6.5). A one-shot notice, if any, is above
/// the `<h1>`.
#[must_use]
pub fn home_logged_out(
    notice: Option<Notice>,
    login_href: &str,
    fast: bool,
    names: Option<&Catalog>,
) -> Markup {
    layout(
        "Home",
        Frame {
            fast,
            ..Frame::default()
        },
        html! {
            @match notice {
                Some(Notice::Expired) => p { strong { (EXPIRED) } },
                Some(Notice::LoggedOut) => p { strong { (LOGGED_OUT) } },
                Some(Notice::ActionExpired) => p { strong { (forms::ACTION_EXPIRED) } },
                Some(Notice::NotLoggedIn) => p { strong { (forms::NOT_LOGGED_IN) } },
                Some(Notice::Registered) => p { strong { (REGISTERED) } },
                None => {}
            }
            h1 { "Voidforge" }
            p { (LANDING_WHAT) }
            // phase4-ux §10.5: from the catalog, and left out without it.
            @if let Some(n) = names { p { (n.landing_start()) } }
            p { (LANDING_AWAY) }
            // Slice 73's DESIGN.md §2.1: no number, so phase6-ux §3's rule holds.
            p { "See every resource, building and ship in the " a href="/catalog" { "catalog" } "." }
            h2 { (LANDING_HOW) }
            p { (LANDING_REGISTER) }
            p {
                a href="/register" { "Register" }
                " · Already registered? "
                a href=(login_href) { "Log in" }
            }
        },
    )
}

/// What the registration form shows in its fields: what was typed, as §4.3 keeps it. There's
/// no password: it's never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterForm {
    /// The invite code.
    pub invite: String,
    /// The username.
    pub username: String,
    /// The email address.
    pub email: String,
}

/// The refusal line (phase6-ux §4.1): `<strong>{copy}</strong> ({code})`, the copy alone for the
/// web's own states. `email_taken`'s "log in" links to `/login` (§4.2).
fn register_refusal(m: &messages::RegisterMessage) -> Markup {
    let link = (m.code == Some(ErrorCode::EmailTaken.as_str()))
        .then(|| m.copy.split_once("log in"))
        .flatten();
    html! {
        p {
            strong {
                @if let Some((before, after)) = link {
                    (before) a href="/login" { "log in" } (after)
                } @else {
                    (m.copy)
                }
            }
            @if let Some(c) = m.code { " (" code { (c) } ")" }
        }
    }
}

/// The registration page (phase6-ux §2.1): the logged-out frame, the form with §2.2's fields
/// in §2.2's order, and after a refusal its line above the form. The password field never has a
/// value.
#[must_use]
pub fn register(
    fast: bool,
    form: &RegisterForm,
    refusal: Option<&messages::RegisterMessage>,
) -> Markup {
    layout(
        "Register",
        Frame {
            fast,
            ..Frame::default()
        },
        html! {
            h1 { "Register" }
            p { "Voidforge is in a closed pre-alpha, so you need an invite to register." }
            @if let Some(m) = refusal {
                (register_refusal(m))
            }
            form method="post" action="/register" {
                p {
                    label for="invite" { "Invite code" } br;
                    input id="invite" name="invite" type="text" required autocomplete="off" spellcheck="false" value=(form.invite);
                    br; "From your invite. An invite link fills it in."
                }
                p {
                    label for="username" { "Username" } br;
                    input id="username" name="username" type="text" required autocomplete="nickname" spellcheck="false" maxlength="20" value=(form.username);
                    br; "Your name in Voidforge: 3 to 20 letters, digits, - or _, starting with a letter. It can't be changed later."
                }
                p {
                    label for="email" { "Email address" } br;
                    input id="email" name="email" type="email" required autocomplete="username" value=(form.email);
                    br; "You'll log in with it. Voidforge doesn't send email, so nothing is checked: type it carefully."
                }
                p {
                    label for="password" { "Password" } br;
                    input id="password" name="password" type="password" required autocomplete="new-password";
                    br; "At least 8 characters. There's no password reset yet, so keep it somewhere safe."
                }
                p { button type="submit" { "Register" } }
            }
            p { "Already registered? " a href="/login" { "Log in" } "." }
            p { a href="/" { "Back to Voidforge" } }
        },
    )
}

/// Home, logged in, with the player (§4.1).
#[must_use]
pub fn home_logged_in(
    login: &LoggedIn,
    me: &PlayerView,
    fast: bool,
    banner: Option<&Banner>,
    names: Option<&Catalog>,
) -> Markup {
    let home = me.homeworld_id.0;
    let mut others: Vec<u64> = me
        .planet_ids
        .iter()
        .map(|p| p.0)
        .filter(|p| *p != home)
        .collect();
    others.sort_unstable();
    let owns_home = me.planet_ids.iter().any(|p| p.0 == home);
    let count = others.len() + usize::from(owns_home);
    layout(
        "Home",
        Frame {
            fast,
            login: Some(login),
            me: Some(me),
            nav: Some(Nav::Home),
            banner,
        },
        html! {
            h1 { "Your empire" }
            @if owns_home && others.is_empty() {
                // §10.5; without `/rules`, the note without its names (§10.3).
                p {
                    @match names {
                        Some(n) => (n.welcome(home)),
                        None => { "Welcome. Planet #" (home) " is your homeworld." }
                    }
                }
            }
            p { "Score: " (format::thousands(me.score)) " (current)" }
            p { "Score as of " (format::clock(&me.as_of, &me.as_of)) "." }
            p { "Homeworld: " (planet_link(home)) }
            p {
                "Your planets (" (count) "): "
                @if owns_home {
                    (planet_link(home)) " (homeworld)"
                }
                @for (i, p) in others.iter().enumerate() {
                    @if owns_home || i > 0 { " · " }
                    (planet_link(*p))
                }
            }
            p { "Next: open a planet to build, or Fleets to send ships." }
            p { a href="/" { "Refresh" } }
        },
    )
}

/// The resources of a build's parts still owed, in the view's map: a status names what it waits
/// on, never a part already delivered ("halted: no steel" beside "ingots, done", QA's copy note
/// on #105). Every part, should none be owed.
fn part_ids(parts: &voidforge_api_types::view::Parts) -> Vec<ResourceId> {
    let owed: Vec<ResourceId> = parts
        .iter()
        .filter(|(_, p)| p.delivered_g < p.cost_g)
        .map(|(r, _)| r.clone())
        .collect();
    if owed.is_empty() {
        parts.keys().cloned().collect()
    } else {
        owed
    }
}

/// A construction's or a build's status after its progress, only when it isn't running: the
/// rate already says that (§4.6, E2). It names the item's own cost resources (§10.3).
fn receiving(status: Option<FlowStatus>, of: Vec<ResourceId>, names: &Catalog) -> String {
    match status {
        Some(s @ (FlowStatus::Throttled | FlowStatus::Halted)) => {
            format!("; {}", names.flow(s, &Flow::Receiving(of)))
        }
        Some(FlowStatus::Running) | None => String::new(),
    }
}

/// The resources a Shipyard's active builds draw, in order (§10.3).
fn yard_draws(p: &PlanetView, yard: BuildingId, names: &Catalog) -> Vec<ResourceId> {
    let ids: std::collections::BTreeSet<ResourceId> = p
        .ship_builds
        .iter()
        .filter(|s| s.shipyard_id == yard && s.state == ShipBuildState::Active)
        .flat_map(|s| part_ids(&s.parts))
        .collect();
    names.in_order(&ids).into_iter().cloned().collect()
}

/// A building's State cell (§4.2; §4.6's E1 and E2). An operational Shipyard with no builds is
/// idle, whatever its status: D-025 reports it `halted`, and §3's "halted: no ingots" would
/// blame its ingots (P4.3 QA's F1).
fn building_state(b: &BuildingView, p: &PlanetView, names: &Catalog) -> String {
    let as_of = &p.as_of;
    match b {
        BuildingView::Operational {
            id, building_type, ..
        } if names.is_shipyard(building_type)
            && !p.ship_builds.iter().any(|s| s.shipyard_id == *id) =>
        {
            IDLE_SHIPYARD.to_owned()
        }
        BuildingView::Operational {
            id,
            building_type,
            status,
        } => status.map_or_else(
            || "operational".to_owned(),
            |s| {
                let of = if names.is_shipyard(building_type) {
                    Flow::Shipyard(yard_draws(p, *id, names))
                } else {
                    Flow::Building(building_type.clone())
                };
                names.flow(s, &of)
            },
        ),
        BuildingView::UnderConstruction {
            status, parts, eta, ..
        } => format!(
            "under construction: {}{}",
            names.progress(parts, eta.as_ref(), as_of),
            receiving(*status, part_ids(parts), names)
        ),
        BuildingView::Demolishing {
            demolition_ends_at, ..
        } => format!(
            "being demolished; the slot frees at {}",
            format::at(demolition_ends_at, as_of)
        ),
    }
}

fn building_parts(b: &BuildingView) -> (BuildingId, BuildingType) {
    match b {
        BuildingView::Operational {
            id, building_type, ..
        }
        | BuildingView::UnderConstruction {
            id, building_type, ..
        }
        | BuildingView::Demolishing {
            id, building_type, ..
        } => (*id, building_type.clone()),
    }
}

/// The Shipyards that get a block (§4.2): each one operational or with builds, in view order,
/// then any build's Shipyard the buildings don't list, so no build is ever hidden.
fn shipyards(p: &PlanetView, names: &Catalog) -> Vec<BuildingId> {
    let mut ids: Vec<BuildingId> = p
        .buildings
        .iter()
        .filter(|b| {
            let (id, t) = building_parts(b);
            names.is_shipyard(&t)
                && (matches!(b, BuildingView::Operational { .. })
                    || p.ship_builds.iter().any(|s| s.shipyard_id == id))
        })
        .map(|b| building_parts(b).0)
        .collect();
    for s in &p.ship_builds {
        if !ids.contains(&s.shipyard_id) {
            ids.push(s.shipyard_id);
        }
    }
    ids
}

/// One Shipyard's builds in view order, each with its State cell: `building: …` with progress,
/// or `waiting (Nth in line)`, numbering the waiting ones from 1 (§4.2).
fn yard_rows<'a>(
    p: &'a PlanetView,
    yard: BuildingId,
    names: &Catalog,
) -> Vec<(&'a ShipBuildView, String)> {
    let mut waiting = 0;
    p.ship_builds
        .iter()
        .filter(|s| s.shipyard_id == yard)
        .map(|s| {
            let state = match s.state {
                ShipBuildState::Active => format!(
                    "building: {}{}",
                    names.progress(&s.parts, s.eta.as_ref(), &p.as_of),
                    receiving(s.status, part_ids(&s.parts), names)
                ),
                ShipBuildState::Waiting => {
                    waiting += 1;
                    format!("waiting ({} in line)", format::ordinal(waiting))
                }
            };
            (s, state)
        })
        .collect()
}

/// Ships summarized by kind in catalog order: `1 Colony Ship, 2 Cargo Vessels` (§10.6).
fn ship_summary(ships: &[FleetShip], names: &Catalog) -> String {
    let mut kinds: Vec<_> = ships.iter().map(|s| &s.ship_type).collect();
    kinds.sort_by_key(|t| (names.ship_rank(t), (*t).clone()));
    kinds.dedup();
    kinds
        .into_iter()
        .map(|t| {
            let n = ships.iter().filter(|s| &s.ship_type == t).count();
            names.ship_count(n, t)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A fleet's cargo, by resource in order, leaving out an empty one; None when there's none.
fn cargo_parts(c: &Cargo, names: &Catalog) -> Option<String> {
    names.amounts_summary(&c.0)
}

fn has_cargo(c: &Cargo) -> bool {
    c.0.values().any(|g| *g != 0)
}

/// The missions in the order forms offer them, with the API's names.
const MISSIONS: [(Mission, &str); 3] = [
    (Mission::Colonize, "colonize"),
    (Mission::Transport, "transport"),
    (Mission::Move, "move"),
];

/// A form that posts an order (§5.1): the page's key, where to return, the action, its hidden
/// fields, then what the player sets.
fn act_form<S: AsRef<str>>(
    key: &str,
    return_to: &str,
    action: &str,
    hidden: &[(S, String)],
    body: &Markup,
) -> Markup {
    html! {
        form method="post" action="/act" {
            input type="hidden" name="action" value=(action);
            input type="hidden" name="key" value=(key);
            input type="hidden" name="return_to" value=(return_to);
            @for (name, value) in hidden {
                input type="hidden" name=(name.as_ref()) value=(value);
            }
            (body)
        }
    }
}

/// What a ship carries: `carries 500.0 t`, or `carries nothing` (§5.7).
fn carries(capacity_g: i64) -> String {
    if capacity_g == 0 {
        "carries nothing".to_owned()
    } else {
        format!("carries {}", format::mass(capacity_g))
    }
}

/// A Build radio's words (§5.7, §10.2, §10.3): `Drill: 150.0 t of ingots over 3 h (50.0 t/h) ·
/// mines 10.0 t of ore per hour`. In one-resource mode only the first radio names the resource.
fn build_choice(
    b: &voidforge_api_types::rules::BuildingRules,
    first: bool,
    names: &Catalog,
) -> String {
    format!(
        "{}: {} · {}{}",
        b.names.name,
        names.cost_over(&b.cost, b.build_time_ms, first, true),
        names.role_words(&b.role),
        description(&b.names.description)
    )
}

/// A description after a radio's line, as its own sentence, when there is one (§10.1).
fn description(d: &str) -> String {
    if d.is_empty() {
        String::new()
    } else {
        format!(". {d}")
    }
}

/// A Queue radio's words: `Cargo Vessel: 300.0 t over 4 h · 15.0 u/h · carries 500.0 t` (§5.7).
fn ship_choice(s: &voidforge_api_types::rules::ShipRules, names: &Catalog) -> String {
    format!(
        "{}: {} · {} · {}{}",
        s.names.name,
        names.cost_over(&s.cost, s.build_time_ms, false, false),
        format::speed(s.speed_du_per_h),
        carries(s.cargo_capacity_g),
        description(&s.names.description)
    )
}

/// A Buildings row's Action cell on your planet (§4.2): a link to the confirm page, the reason
/// Demolish isn't offered on a Shipyard with builds, or nothing while demolishing.
fn building_action(b: &BuildingView, p: &PlanetView, names: &Catalog) -> Markup {
    let planet = p.planet_id.0;
    html! {
        @match b {
            BuildingView::UnderConstruction { id, .. } => {
                a href={ "/planets/" (planet) "/cancel-construction/" (id.0) } { "Cancel construction…" }
            }
            BuildingView::Operational { id, building_type, .. }
                if names.is_shipyard(building_type) && p.ship_builds.iter().any(|s| s.shipyard_id == *id) => { "Cancel its ship builds first" }
            BuildingView::Operational { id, .. } => {
                a href={ "/planets/" (planet) "/demolish/" (id.0) } { "Demolish…" }
            }
            BuildingView::Demolishing { .. } => {}
        }
    }
}

/// Planet (§4.2). Owned by the viewer when the planet's owner is their player. The forms carry
/// `key` (§5.1); the names and cost lines come from the catalog (§5.7, §10).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one page in §4.2's order reads best as one template"
)]
pub fn planet(
    frame: Frame<'_>,
    here: &str,
    me: &PlayerView,
    p: &PlanetView,
    fleets: &FleetsView,
    names: &Catalog,
    key: &str,
) -> Markup {
    let id = p.planet_id.0;
    let you = &me.player_id;
    let mine = p.owner.as_ref() == Some(you);
    let as_of = &p.as_of;
    let blocks = shipyards(p, names);
    let full = p.buildings.len() >= usize::try_from(p.slots).unwrap_or(usize::MAX);
    // The server lists only the viewer's ships (D-049); "your ships" keeps to them regardless.
    let mut roster: Vec<_> = p.roster.iter().filter(|s| &s.owner == you).collect();
    roster.sort_by_key(|s| (names.ship_rank(&s.ship_type), s.ship_id));
    let mut here_fleets: Vec<_> = fleets
        .fleets
        .iter()
        .filter_map(|f| match f {
            FleetView::Stationed {
                fleet_id,
                ships,
                cargo,
                at_planet_id,
                ..
            } if at_planet_id.0 == id => Some((fleet_id.0, ships, cargo)),
            _ => None,
        })
        .collect();
    here_fleets.sort_by_key(|f| f.0);
    let mut elsewhere: Vec<_> = fleets
        .fleets
        .iter()
        .filter_map(|f| match f {
            FleetView::Stationed {
                fleet_id,
                ships,
                at_planet_id,
                ..
            } if at_planet_id.0 != id => Some((fleet_id.0, at_planet_id.0, ships)),
            _ => None,
        })
        .collect();
    elsewhere.sort_by_key(|f| f.0);
    let operational = |yard: &BuildingId| {
        p.buildings
            .iter()
            .any(|b| matches!(b, BuildingView::Operational { id, .. } if id == yard))
    };
    let stocks = &p.stocks;
    layout(
        &format!("Planet #{id}"),
        frame,
        html! {
            h1 { "Planet #" (id) }
            p {
                "Owner: " (owner(p.owner.as_ref(), you))
                @if mine && id == me.homeworld_id.0 { " (homeworld)" }
                " · Position " (format::position(&p.position))
                " · Slots: " (p.buildings.len()) " of " (p.slots) " used"
            }
            p { a href={ "/universe?around=" (id) } { "Look around this planet" } }
            (freshness(as_of, earliest([p.valid_until.as_ref(), fleets.valid_until.as_ref()]), true, here))

            h2 { "Storage" }
            table {
                thead { tr { th scope="col" { "Resource" } th scope="col" { "Stored" } th scope="col" { "Rate" } } }
                tbody {
                    @for r in names.in_order(stocks.0.keys()) {
                        @let s = &stocks.0[r];
                        tr { th scope="row" { (names.resource_name(r)) } td { (format::stock(s)) } td { (format::rate(s.rate_g_per_h)) } }
                    }
                }
            }

            h2 { "Buildings" }
            @if p.buildings.is_empty() {
                p { "No buildings." }
            } @else {
                table {
                    thead {
                        tr {
                            th scope="col" { "Building" } th scope="col" { "State" }
                            @if mine { th scope="col" { "Action" } }
                        }
                    }
                    tbody {
                        @for b in &p.buildings {
                            @let (bid, t) = building_parts(b);
                            tr {
                                th scope="row" { (names.building_name(&t)) " #" (bid.0) }
                                td { (building_state(b, p, names)) }
                                @if mine { td { (building_action(b, p, names)) } }
                            }
                        }
                    }
                }
            }
            @if mine {
                h3 { "Build" }
                (act_form(key, here, "build_building", &[("planet_id", id.to_string())], &html! {
                    @for (i, b) in names.buildings().enumerate() {
                        p { label { input type="radio" name="building_type" value=(b.id.as_str()); " " (build_choice(b, i == 0, names)) } }
                    }
                    @if full {
                        p { "Every slot is taken: demolish or cancel a building to free one." }
                        p { button type="submit" disabled { "Build" } }
                    } @else {
                        p { button type="submit" { "Build" } }
                    }
                }))
                p { (in_storage(stocks, names)) }
                p { "A building takes a slot at once and draws " (names.shorts_and(&names.building_cost_resources())) " from storage until it's complete." }
            }

            @if !blocks.is_empty() {
                h2 { "Shipyards" }
                @for yard in &blocks {
                    @let rows = yard_rows(p, *yard, names);
                    @let yard_kind = p.buildings.iter().map(building_parts).find(|(b, _)| b == yard).map(|(_, t)| t);
                    h3 { (yard_kind.as_ref().map_or_else(|| "Shipyard".to_owned(), |t| names.building_name(t))) " #" (yard.0) }
                    @if rows.is_empty() {
                        p { "No ships building." }
                    } @else {
                        table {
                            thead {
                                tr {
                                    th scope="col" { "Build" } th scope="col" { "Ship" } th scope="col" { "State" }
                                    @if mine { th scope="col" { "Action" } }
                                }
                            }
                            tbody {
                                @for (s, state) in &rows {
                                    tr {
                                        th scope="row" { "build #" (s.id.0) }
                                        td { (names.ship_name(&s.ship_type)) }
                                        td { (state) }
                                        @if mine {
                                            td { a href={ "/planets/" (id) "/cancel-build/" (s.id.0) } { "Cancel…" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    @if mine && operational(yard) {
                        (act_form(key, here, "queue_ship", &queue_hidden(*yard, yard_kind.as_ref(), names), &html! {
                            p { "Queue a ship:" }
                            @for s in names.ships() {
                                p { label { input type="radio" name="ship_type" value=(s.id.as_str()); " " (ship_choice(s, names)) } }
                            }
                            p { button type="submit" { "Queue" } }
                        }))
                        @if let Some(RoleRules::Shipyard { parallel_builds }) = yard_kind.as_ref().and_then(|t| names.building(t)).map(|b| &b.role) {
                            p { "Up to " (parallel_builds) " ships build at once; the rest wait their turn." }
                        }
                    }
                }
            }

            @if !roster.is_empty() {
                h2 { "Your ships here" }
                (act_form(key, here, "assemble_fleet", &[("planet_id", id.to_string())], &html! {
                    @for s in &roster {
                        p {
                            label {
                                input type="checkbox" name="ship" value=(s.ship_id.0);
                                " " (names.ship_name(&s.ship_type)) " #" (s.ship_id.0)
                                @if let Some(k) = names.ship(&s.ship_type) {
                                    " (" (carries(k.cargo_capacity_g)) ", " (format::speed(k.speed_du_per_h)) ")"
                                }
                            }
                        }
                    }
                    p { "A fleet carries the total of its " (names.carriers_list("and")) " and flies at its slowest ship's speed." }
                    @if mine {
                        (cargo_inputs(stocks, names))
                    } @else {
                        p { "You can load cargo only at your own planets." }
                    }
                    p { button type="submit" { "Assemble fleet" } }
                }))
            }

            @if !here_fleets.is_empty() {
                h2 { "Your fleets here" }
                ul {
                    @for (fid, ships, cargo) in &here_fleets {
                        li {
                            "Fleet #" (fid) ": " (ship_summary(ships, names)) ", "
                            @match cargo_parts(cargo, names) {
                                Some(c) => { "carrying " (c) "." }
                                None => "carrying no cargo.",
                            }
                            " " a href={ "/fleets#fleet-" (fid) } { "Manage on the Fleets page" }
                        }
                    }
                }
            }

            @if !elsewhere.is_empty() {
                h2 { "Send a fleet here" }
                (act_form(key, here, "send_fleet", &[("target_planet_id", id.to_string())], &html! {
                    p {
                        label {
                            "Fleet: "
                            select name="fleet_id" {
                                option value="" { "Choose a fleet" }
                                @for (fid, at, ships) in &elsewhere {
                                    option value=(fid) { "Fleet #" (fid) " at Planet #" (at) " (" (ship_summary(ships, names)) ")" }
                                }
                            }
                        }
                    }
                    (mission_radios())
                    p { button type="submit" { "Send" } }
                }))
                p { (names.mission_hint()) }
            }
        },
    )
}

/// The Queue form's hidden fields: the Shipyard, and its kind when the rules have more than one
/// shipyard kind (so a refusal can name it, §10.3).
fn queue_hidden(
    yard: BuildingId,
    kind: Option<&BuildingType>,
    names: &Catalog,
) -> Vec<(&'static str, String)> {
    let mut v = vec![("shipyard_id", yard.0.to_string())];
    if let Some(k) = kind.filter(|_| names.sole_shipyard().is_none()) {
        v.push(("shipyard_type", k.as_str().to_owned()));
    }
    v
}

/// The line under the Build form (§10.2): `Ingots in storage: 1,234.5 t (+16.0 t/h).` in
/// one-resource mode, else `In storage: 1,234.5 t of ingots (+16.0 t/h), 50.0 t of steel
/// (−2.0 t/h).`, every resource some building cost uses.
fn in_storage(stocks: &voidforge_api_types::view::Stocks, names: &Catalog) -> String {
    let amount = |r: &ResourceId| {
        stocks
            .0
            .get(r)
            .map_or((0, 0), |s| (s.amount_g, s.rate_g_per_h))
    };
    if let Some(r) = names.one_resource() {
        let (g, rate) = amount(r);
        format!(
            "{} in storage: {} ({}).",
            raised(&names.short(r)),
            format::mass(g),
            format::rate(rate)
        )
    } else {
        let each: Vec<String> = names
            .building_cost_resources()
            .into_iter()
            .map(|r| {
                let (g, rate) = amount(r);
                format!(
                    "{} of {} ({})",
                    format::mass(g),
                    names.short(r),
                    format::rate(rate)
                )
            })
            .collect();
        format!("In storage: {}.", each.join(", "))
    }
}

/// The Assemble form's cargo inputs (§10.6): one per resource in the catalog, on one line up to
/// two, one line each from three.
fn cargo_inputs(stocks: &voidforge_api_types::view::Stocks, names: &Catalog) -> Markup {
    let rows: Vec<(String, String, String)> = names
        .resources()
        .map(|r| {
            let have = stocks.0.get(&r.id).map_or(0, |s| s.amount_g);
            (
                r.names.name.clone(),
                format!("{}{}", forms::CARGO_FIELD, r.id.as_str()),
                format::mass(have),
            )
        })
        .collect();
    html! {
        @if rows.len() <= 2 {
            p {
                "Cargo to load: "
                @for (i, (name, field, have)) in rows.iter().enumerate() {
                    label { (name) " " input type="text" name=(field) size="10"; " t" }
                    " (" (have) " in storage)"
                    @if i + 1 < rows.len() { " " }
                }
            }
        } @else {
            p { "Cargo to load:" }
            @for (name, field, have) in &rows {
                p { label { (name) " " input type="text" name=(field) size="10"; " t" } " (" (have) " in storage)" }
            }
        }
    }
}

/// The three missions as radios, none preselected (§5.3).
fn mission_radios() -> Markup {
    html! {
        p {
            "Mission: "
            @for (m, wire) in MISSIONS {
                label { input type="radio" name="mission" value=(wire); " " (format::mission(m)) } " "
            }
        }
    }
}

/// The order §4.3 lists fleets in: stationed, in transit, returning; then by ID.
fn fleet_order(f: &FleetView) -> (u8, u64) {
    match f {
        FleetView::Stationed { fleet_id, .. } => (0, fleet_id.0),
        FleetView::InTransit { fleet_id, .. } => (1, fleet_id.0),
        FleetView::Returning { fleet_id, .. } => (2, fleet_id.0),
    }
}

/// Fleets (§4.3): the viewer's own, only ever (D-030). The forms carry `key`; `target`
/// pre-fills every Send form's target (§4.3's `?target=`).
#[must_use]
pub fn fleets(
    frame: Frame<'_>,
    here: &str,
    me: &PlayerView,
    view: &FleetsView,
    names: &Catalog,
    key: &str,
    target: Option<u64>,
) -> Markup {
    let acts = Acts { key, here, target };
    let as_of = &view.as_of;
    let mut list: Vec<&FleetView> = view.fleets.iter().collect();
    list.sort_by_key(|f| fleet_order(f));
    layout(
        "Your fleets",
        frame,
        html! {
            h1 { "Your fleets" }
            (freshness(as_of, view.valid_until.as_ref(), false, here))
            @if list.is_empty() {
                p { "You have no fleets. Assemble one from ships on a planet's roster." }
            }
            @for f in list {
                (fleet(f, me, as_of, &acts, names))
            }
        },
    )
}

/// What a Fleets page's forms share.
struct Acts<'a> {
    key: &'a str,
    here: &'a str,
    target: Option<u64>,
}

fn fleet(
    f: &FleetView,
    me: &PlayerView,
    as_of: &Timestamp,
    acts: &Acts<'_>,
    names: &Catalog,
) -> Markup {
    let (FleetView::Stationed {
        fleet_id,
        ships,
        cargo,
        capacity_g,
        speed_du_per_h,
        ..
    }
    | FleetView::InTransit {
        fleet_id,
        ships,
        cargo,
        capacity_g,
        speed_du_per_h,
        ..
    }
    | FleetView::Returning {
        fleet_id,
        ships,
        cargo,
        capacity_g,
        speed_du_per_h,
        ..
    }) = f;
    let fid = fleet_id.0;
    let mut ids: Vec<u64> = ships.iter().map(|s| s.ship_id.0).collect();
    ids.sort_unstable();
    let ids = ids
        .iter()
        .map(|i| format!("#{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    // §8 allows a sum of a view's own amounts.
    let total = cargo
        .0
        .values()
        .try_fold(0i64, |sum, g| sum.checked_add(*g));
    html! {
        section {
            h2 id={ "fleet-" (fid) } {
                "Fleet #" (fid) ": "
                @match f {
                    FleetView::Stationed { at_planet_id, .. } => { "stationed at " (planet_link(at_planet_id.0)) }
                    FleetView::InTransit { target_planet_id, mission, .. } => {
                        "flying to " (planet_link(target_planet_id.0)) " (" (format::mission(*mission)) ")"
                    }
                    FleetView::Returning { origin_planet_id, .. } => { "returning to " (planet_link(origin_planet_id.0)) }
                }
            }
            @match f {
                FleetView::InTransit { origin_planet_id, departed_at, arrives_at, .. } => {
                    p { "Left " (planet_link(origin_planet_id.0)) " at " (format::clock(departed_at, as_of)) "; arrives " (format::at(arrives_at, as_of)) }
                }
                FleetView::Returning { arrives_at, .. } => {
                    p { "Arrives back " (format::at(arrives_at, as_of)) }
                }
                FleetView::Stationed { .. } => {}
            }
            p { "Ships: " (ship_summary(ships, names)) " (" (ids) ")" }
            p {
                "Cargo: "
                @match (cargo_parts(cargo, names), total) {
                    (Some(c), Some(total)) => { (c) " (" (format::mass(total)) " of " (format::mass(*capacity_g)) " capacity)" }
                    (Some(c), None) => { (c) " (" (format::mass(*capacity_g)) " capacity)" }
                    (None, _) if *capacity_g > 0 => { "none (" (format::mass(*capacity_g)) " capacity)" }
                    (None, _) => "none",
                }
                " · Speed " (format::speed(*speed_du_per_h))
            }
            @let fid_field = [("fleet_id", fid.to_string())];
            @match f {
                FleetView::Stationed { at_planet_id, .. } => {
                    (act_form(acts.key, acts.here, "send_fleet", &fid_field, &html! {
                        p {
                            label {
                                "Send: Target planet # "
                                input type="text" name="target_planet_id" size="8" value=(acts.target.map(|t| t.to_string()).unwrap_or_default());
                            }
                        }
                        (mission_radios())
                        p { button type="submit" { "Send" } }
                    }))
                    p { (names.mission_hint()) }
                    @if has_cargo(cargo) {
                        @if me.planet_ids.contains(at_planet_id) {
                            (act_form(acts.key, acts.here, "trigger_unload", &unload_hidden(fid, at_planet_id.0, cargo, names), &html! {
                                p { button type="submit" { "Unload cargo" } }
                            }))
                        } @else {
                            p { "Move this fleet to one of your planets to unload its cargo." }
                        }
                        p { "Unload the cargo before disbanding." }
                    } @else {
                        (act_form(acts.key, acts.here, "disband_fleet", &[("fleet_id", fid.to_string()), ("planet_id", at_planet_id.0.to_string())], &html! {
                            p { button type="submit" { "Disband" } }
                        }))
                    }
                }
                FleetView::InTransit { .. } => {
                    p { a href={ "/fleets/" (fid) "/turn-back" } { "Turn back…" } }
                    p { "A fleet can turn back once; it takes as long to return as it has flown." }
                }
                FleetView::Returning { .. } => {
                    p { "Already turned back; it can't be recalled again." }
                }
            }
        }
    }
}

/// The Unload form's hidden fields: the fleet, the planet, and what the page shows aboard, one
/// `aboard_{resource id}_g` per resource in order, in grams.
fn unload_hidden(fleet: u64, planet: u64, cargo: &Cargo, names: &Catalog) -> Vec<(String, String)> {
    let mut v = vec![
        ("fleet_id".to_owned(), fleet.to_string()),
        ("planet_id".to_owned(), planet.to_string()),
    ];
    for r in names.in_order(cargo.0.keys()) {
        v.push((
            format!("{}{}_g", forms::ABOARD_FIELD, r.as_str()),
            cargo.0[r].to_string(),
        ));
    }
    v
}

/// A Universe search as its form shows it: the fields' text, as typed or pre-filled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchForm {
    /// The centre's x, in world units.
    pub x: String,
    /// The centre's y.
    pub y: String,
    /// The centre's z.
    pub z: String,
    /// The radius.
    pub radius: String,
}

impl SearchForm {
    /// The form pre-filled from a centre and radius in distance units, with the ASCII `-` (D1).
    #[must_use]
    pub fn filled(centre: &Position, radius_du: i64) -> Self {
        Self {
            x: format::field_units(centre.x),
            y: format::field_units(centre.y),
            z: format::field_units(centre.z),
            radius: format::field_units(radius_du),
        }
    }
}

/// What a Universe page shows above its form.
#[derive(Debug, Clone, Copy)]
pub enum Found<'a> {
    /// The planets near a centre.
    Planets {
        /// The centre.
        centre: &'a Position,
        /// The planet it's around: the default's homeworld, or `?around=`.
        around: Option<u64>,
        /// The radius, in distance units.
        radius_du: i64,
        /// The view.
        near: &'a PlanetsNearView,
        /// The viewer.
        me: &'a PlayerView,
    },
    /// The search couldn't be made or answered: the copy, and the code when the API gave one.
    Refused(&'a str, Option<&'a str>),
}

/// Universe (§4.4): the search form, and the planets near its centre by distance, then ID.
#[must_use]
pub fn universe(frame: Frame<'_>, here: &str, form: &SearchForm, found: Found<'_>) -> Markup {
    layout(
        "Universe",
        frame,
        html! {
            h1 { "Universe" }
            @match found {
                Found::Planets { centre, around, radius_du, near, .. } => {
                    p {
                        "Planets within " (format::distance(radius_du)) " of " (format::position(centre))
                        @if let Some(a) = around { ", around " (planet_link(a)) }
                        "."
                    }
                    (freshness(&near.as_of, near.valid_until.as_ref(), true, here))
                }
                Found::Refused(copy, code) => {
                    p { strong { (copy) } @if let Some(c) = code { " (" code { (c) } ")" } }
                }
            }
            form method="get" action="/universe" {
                p {
                    "Centre: "
                    label { "x " input type="text" name="x" value=(form.x) size="10"; } " "
                    label { "y " input type="text" name="y" value=(form.y) size="10"; } " "
                    label { "z " input type="text" name="z" value=(form.z) size="10"; } " "
                    label { "Radius " input type="text" name="radius" value=(form.radius) size="8"; " u" } " "
                    button type="submit" { "Search" }
                }
            }
            @if let Found::Planets { radius_du, near, me, .. } = found {
                (near_table(me, near, radius_du))
            }
        },
    )
}

fn near_table(me: &PlayerView, near: &PlanetsNearView, radius_du: i64) -> Markup {
    let mut planets: Vec<_> = near.planets.iter().collect();
    planets.sort_by_key(|p| (p.distance, p.planet_id));
    html! {
        @if planets.is_empty() {
            p { "No planets within " (format::distance(radius_du)) " of that point." }
        } @else {
            table {
                thead { tr { th scope="col" { "Planet" } th scope="col" { "Owner" } th scope="col" { "Distance" } th scope="col" { "Position" } } }
                tbody {
                    @for p in planets {
                        tr {
                            th scope="row" { (planet_link(p.planet_id.0)) }
                            td {
                                (owner(p.owner.as_ref(), &me.player_id))
                                @if p.owner.as_ref() == Some(&me.player_id) && p.planet_id == me.homeworld_id { " (homeworld)" }
                            }
                            td { (format::distance(p.distance)) }
                            td { (format::position(&p.position)) }
                        }
                    }
                }
            }
        }
    }
}

/// Leaderboard (§4.5): ranks as given (ties share one, D-051), the viewer's row in `strong`.
#[must_use]
pub fn leaderboard(frame: Frame<'_>, here: &str, me: &PlayerView, board: &Leaderboard) -> Markup {
    let you = &me.player_id;
    let mine = board.entries.iter().find(|e| &e.player_id == you);
    layout(
        "Leaderboard",
        frame,
        html! {
            h1 { "Leaderboard" }
            p {
                "Ranked as of " (format::clock(&board.as_of, &board.as_of))
                ". The board is rebuilt every minute; your score in the header is current. "
                a href=(here) { "Refresh" }
            }
            p {
                @match mine {
                    Some(e) => { "You're ranked " (e.rank) " of " (board.entries.len()) "." }
                    None => "You're not on the board yet; it's rebuilt every minute.",
                }
            }
            table {
                thead { tr { th scope="col" { "Rank" } th scope="col" { "Player" } th scope="col" { "Score" } } }
                tbody {
                    @for e in &board.entries {
                        tr {
                            @if &e.player_id == you {
                                td { strong { (e.rank) } } td { strong { "you" } } td { strong { (format::thousands(e.score)) } }
                            } @else {
                                td { (e.rank) } td { (named(&e.player_id)) } td { (format::thousands(e.score)) }
                            }
                        }
                    }
                }
            }
        },
    )
}

/// §4.2: no such planet, from the API's `unknown_planet` or the web's own check of the path
/// (E8), with a link to the Universe page.
#[must_use]
pub fn no_such_planet(frame: Frame<'_>, m: &Message) -> Markup {
    layout(
        "No such planet",
        frame,
        html! {
            h1 { "No such planet" }
            p { (m.copy) (code(m)) }
            p { a href="/universe" { "Find a planet on the Universe page" } }
        },
    )
}

/// §6.2: a web page that doesn't exist.
#[must_use]
pub fn not_found() -> Markup {
    layout(
        "Not found",
        Frame::default(),
        html! {
            h1 { "Not found" }
            p { "There's no page here. " a href="/" { "Home" } }
        },
    )
}

/// The code beside a copy: ` (busy)`, or nothing for the web's own states.
fn code(m: &Message) -> Markup {
    html! {
        @if let Some(c) = m.code {
            " (" code { (c) } ")"
        }
    }
}

/// §5.5 for a page's read: the copy and code, and Try again as a link to the same page.
#[must_use]
pub fn retry_page(frame: Frame<'_>, m: &Message, again: &str) -> Markup {
    layout(
        "Couldn't load this page",
        frame,
        html! {
            h1 { "Couldn't load this page" }
            p { (m.copy) (code(m)) }
            p { a href=(again) { "Try again" } }
        },
    )
}

/// §5.5 for a submitted order: the heading (`messages::order_retry_heading`: whether the order
/// could have run), the copy and code, **Try again** posting the identical fields with the same
/// key, and a link back to `return_to` that sends nothing (P4.4's D1 labels it).
#[must_use]
pub fn command_retry(
    frame: Frame<'_>,
    heading: &str,
    m: &Message,
    posted: &Posted,
    return_to: &str,
) -> Markup {
    layout(
        heading,
        frame,
        html! {
            h1 { (heading) }
            p { (m.copy) (code(m)) }
            form method="post" action="/act" {
                @for (name, value) in &posted.pairs {
                    input type="hidden" name=(name) value=(value);
                }
                button type="submit" { "Try again" }
            }
            p { a href=(return_to) { (forms::back_label(return_to)) } }
        },
    )
}

/// What a confirm page offers (§5.4): the real form, or why there's nothing left to confirm.
enum Offer {
    /// The consequence line, the action, its hidden fields and the button's words.
    Form {
        line: String,
        action: &'static str,
        hidden: Vec<(&'static str, String)>,
        button: String,
    },
    /// The thing is gone or changed since the page it came from: the matching code's copy.
    Gone(ErrorCode),
}

/// A confirm page (§5.4): the question, then the consequence line and the real form with this
/// page's own key, and `keep` (`Keep it`, or Turn back's `Keep flying`: dev-design's U3) back to
/// the page it came from; or the code's copy and a link back, with no form.
fn confirm(
    frame: Frame<'_>,
    question: &str,
    offer: Offer,
    key: &str,
    (back, keep): (&str, &str),
    fill: Fill,
) -> Markup {
    layout(
        question,
        frame,
        html! {
            h1 { (question) }
            @match offer {
                Offer::Form { line, action, hidden, button } => {
                    p { (line) }
                    (act_form(key, back, action, &hidden, &html! {
                        p { button type="submit" { (button) } }
                    }))
                    p { a href=(back) { (keep) } }
                }
                Offer::Gone(code) => {
                    @let m = Message {
                        copy: messages::copy(code, Context::Command, &fill),
                        code: Some(code.as_str()),
                        kind: messages::Kind::Banner,
                    };
                    p { (m.copy) (self::code(&m)) }
                    p { a href=(back) { (forms::back_label(back)) } }
                }
            }
        },
    )
}

/// The building `id` on `p`, if the view lists it.
fn find_building(p: &PlanetView, id: u64) -> Option<&BuildingView> {
    p.buildings.iter().find(|b| building_parts(b).0.0 == id)
}

/// Whether the viewer owns `p`.
fn owns(p: &PlanetView, me: &PlayerView) -> bool {
    p.owner.as_ref() == Some(&me.player_id)
}

/// §5.4: cancel construction of building `b` on `p`, losing the ingots delivered so far (as of
/// this page's own read).
#[must_use]
pub fn confirm_cancel_construction(
    frame: Frame<'_>,
    me: &PlayerView,
    p: &PlanetView,
    names: &Catalog,
    b: u64,
    key: &str,
) -> Markup {
    let planet = p.planet_id.0;
    let back = format!("/planets/{planet}");
    let fill = fill_for(planet, names, None);
    let found = find_building(p, b);
    let name = found.map_or_else(
        || format!("building #{b}"),
        |x| format!("{} #{b}", names.building_name(&building_parts(x).1)),
    );
    let offer = match found {
        None => Offer::Gone(ErrorCode::UnknownBuilding),
        Some(_) if !owns(p, me) => Offer::Gone(ErrorCode::NotOwner),
        Some(BuildingView::UnderConstruction {
            building_type,
            parts,
            ..
        }) => Offer::Form {
            line: format!(
                "Planet #{planet}. {}, and the slot frees now.",
                lost(parts, names)
            ),
            action: "cancel_construction",
            hidden: vec![
                ("building_id", b.to_string()),
                ("building_type", building_type.as_str().to_owned()),
            ],
            button: format!("Cancel construction of {name}"),
        },
        Some(_) => Offer::Gone(ErrorCode::NotUnderConstruction),
    };
    confirm(
        frame,
        &format!("Cancel construction of {name}?"),
        offer,
        key,
        (&back, "Keep it"),
        fill,
    )
}

/// What a cancel loses (§10.2): `The 504.0 t of ingots delivered so far are lost`, a resource
/// with nothing delivered left out; `Nothing has been delivered yet, so nothing is lost` when
/// none was.
fn lost(parts: &voidforge_api_types::view::Parts, names: &Catalog) -> String {
    let delivered = parts
        .iter()
        .map(|(r, p)| (r.clone(), p.delivered_g))
        .collect();
    match names.amounts_and(&delivered) {
        Some(d) => format!("The {d} delivered so far are lost"),
        None if names.one_resource().is_some() => format!(
            "The {} delivered so far are lost",
            and_list(
                &names
                    .in_order(parts.keys())
                    .into_iter()
                    .map(|r| format!("{} of {}", format::mass(0), names.short(r)))
                    .collect::<Vec<_>>()
            )
        ),
        None => "Nothing has been delivered yet, so nothing is lost".to_owned(),
    }
}

/// A confirm page's fill: the planet, and the catalog's phrases (§10.3).
fn fill_for(planet: u64, names: &Catalog, yard: Option<&BuildingType>) -> Fill {
    Fill {
        planet: Some(planet),
        target: None,
        names: Some(std::sync::Arc::new(messages::Phrases::of(names, yard))),
    }
}

/// §5.4: demolish building `b` on `p`, with nothing refunded; the time the slot frees comes from
/// `/rules` when it answered (§5.7).
#[must_use]
pub fn confirm_demolish(
    frame: Frame<'_>,
    me: &PlayerView,
    p: &PlanetView,
    names: &Catalog,
    b: u64,
    key: &str,
) -> Markup {
    let planet = p.planet_id.0;
    let back = format!("/planets/{planet}");
    let found = find_building(p, b);
    let fill = fill_for(planet, names, found.map(|x| building_parts(x).1).as_ref());
    let name = found.map_or_else(
        || format!("building #{b}"),
        |x| format!("{} #{b}", names.building_name(&building_parts(x).1)),
    );
    let offer = match found {
        None => Offer::Gone(ErrorCode::UnknownBuilding),
        Some(_) if !owns(p, me) => Offer::Gone(ErrorCode::NotOwner),
        Some(BuildingView::Operational {
            id, building_type, ..
        }) if names.is_shipyard(building_type)
            && p.ship_builds.iter().any(|s| s.shipyard_id == *id) =>
        {
            Offer::Gone(ErrorCode::ShipyardHasBuilds)
        }
        Some(BuildingView::Operational { building_type, .. }) => Offer::Form {
            line: match names.building(building_type) {
                Some(k) => format!(
                    "Planet #{planet}. It stops working now, and nothing is refunded. The slot frees in {}, when demolition ends.",
                    format::duration(k.demolition_time_ms)
                ),
                None => format!(
                    "Planet #{planet}. It stops working now, and nothing is refunded. The slot frees when demolition ends."
                ),
            },
            action: "demolish_building",
            hidden: vec![
                ("building_id", b.to_string()),
                ("building_type", building_type.as_str().to_owned()),
            ],
            button: format!("Demolish {name}"),
        },
        Some(_) => Offer::Gone(ErrorCode::NotOperational),
    };
    confirm(
        frame,
        &format!("Demolish {name}?"),
        offer,
        key,
        (&back, "Keep it"),
        fill,
    )
}

/// §5.4: cancel ship build `n` on `p`, losing the ingots delivered so far.
#[must_use]
pub fn confirm_cancel_build(
    frame: Frame<'_>,
    me: &PlayerView,
    p: &PlanetView,
    names: &Catalog,
    n: u64,
    key: &str,
) -> Markup {
    let planet = p.planet_id.0;
    let back = format!("/planets/{planet}");
    let fill = fill_for(planet, names, None);
    let found = p.ship_builds.iter().find(|s| s.id.0 == n);
    let question = found.map_or_else(
        || format!("Cancel build #{n}?"),
        |s| {
            format!(
                "Cancel build #{n} ({}) at {} #{}?",
                names.ship_name(&s.ship_type),
                p.buildings
                    .iter()
                    .map(building_parts)
                    .find(|(b, _)| *b == s.shipyard_id)
                    .map_or_else(|| "Shipyard".to_owned(), |(_, t)| names.building_name(&t)),
                s.shipyard_id.0
            )
        },
    );
    let offer = match found {
        None => Offer::Gone(ErrorCode::UnknownShipBuild),
        Some(_) if !owns(p, me) => Offer::Gone(ErrorCode::NotOwner),
        Some(s) => Offer::Form {
            line: format!("Planet #{planet}. {}.", lost(&s.parts, names)),
            action: "cancel_ship_build",
            // The ship's kind only when costs are in more than one resource, for the banner's
            // "the … delivered are lost" (§10.2).
            hidden: if names.one_resource().is_some() {
                vec![("ship_build_id", n.to_string())]
            } else {
                vec![
                    ("ship_build_id", n.to_string()),
                    ("ship_type", s.ship_type.as_str().to_owned()),
                ]
            },
            button: format!("Cancel build #{n}"),
        },
    };
    confirm(frame, &question, offer, key, (&back, "Keep it"), fill)
}

/// How long a fleet has flown as the page shows it: `as_of` and `departed_at` each as their
/// clocks show them (both at or before `as_of`, so cut to the second), then the difference
/// (dev-design's R1 rule: a derived value comes from the shown ones).
fn flown(departed_at: &Timestamp, as_of: &Timestamp) -> String {
    let secs = match format::unix_ms(departed_at).zip(format::unix_ms(as_of)) {
        Some((d, a)) => (a.div_euclid(1_000) - d.div_euclid(1_000)).max(0),
        None => 0,
    };
    format::duration(secs.saturating_mul(1_000))
}

/// A mission and its target as Turn back's line names them (dev-design, P4.4 round 1):
/// `Colonize Planet #12`, `Transport to Planet #12`, `Move to Planet #12`.
fn mission_to(m: Mission, target: u64) -> String {
    match m {
        Mission::Colonize => format!("Colonize Planet #{target}"),
        Mission::Transport => format!("Transport to Planet #{target}"),
        Mission::Move => format!("Move to Planet #{target}"),
    }
}

/// §5.4: turn fleet `f` back, once, abandoning its mission. The time flown is from this page's
/// own read of the fleets.
#[must_use]
pub fn confirm_turn_back(frame: Frame<'_>, view: &FleetsView, f: u64, key: &str) -> Markup {
    let back = "/fleets";
    let found = view.fleets.iter().find(|x| fleet_order(x).1 == f);
    let offer = match found {
        None => Offer::Gone(ErrorCode::UnknownFleet),
        Some(FleetView::Stationed { .. }) => Offer::Gone(ErrorCode::FleetNotInTransit),
        Some(FleetView::Returning { .. }) => Offer::Gone(ErrorCode::AlreadyRecalled),
        Some(FleetView::InTransit {
            origin_planet_id,
            target_planet_id,
            mission,
            departed_at,
            ..
        }) => Offer::Form {
            line: format!(
                "It has flown {}, so it returns to Planet #{} in about that long, and can't be turned again. Its mission ({}) is abandoned.",
                flown(departed_at, &view.as_of),
                origin_planet_id.0,
                mission_to(*mission, target_planet_id.0)
            ),
            action: "recall_fleet",
            hidden: vec![
                ("fleet_id", f.to_string()),
                ("origin", origin_planet_id.0.to_string()),
            ],
            button: format!("Turn Fleet #{f} back"),
        },
    };
    confirm(
        frame,
        &format!("Turn Fleet #{f} back?"),
        offer,
        key,
        (back, "Keep flying"),
        Fill::default(),
    )
}

/// §4.1: the universe is full, so this account can't join: the heading, §6.1's copy with its
/// code (it doesn't repeat the heading: QA's F2), and Log out as the only action.
#[must_use]
pub fn universe_full(fast: bool, m: &Message) -> Markup {
    layout(
        "The universe is full",
        Frame {
            fast,
            ..Frame::default()
        },
        html! {
            h1 { "The universe is full" }
            p { (m.copy) (code(m)) }
            form method="post" action="/logout" {
                button type="submit" { "Log out" }
            }
        },
    )
}

/// Why a login was refused, in words for the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The callback has no state, or one this browser didn't start, or one already used.
    UnknownAttempt,
    /// dex sent the browser back with an error.
    Provider,
    /// The callback has no code.
    NoCode,
    /// The code couldn't be exchanged, or the answer failed a check.
    Rejected,
    /// The login provider can't be reached to check the answer.
    Unavailable,
}

/// The page for a refused login: always 400 or 503, never a new login. `logged_in` says whether
/// the browser still has the login it had before.
#[must_use]
pub fn refused(why: Refusal, logged_in: bool) -> Markup {
    let text = match why {
        Refusal::UnknownAttempt => {
            "This login link isn't one this browser started, or it was already used."
        }
        Refusal::Provider => "The login provider didn't complete the login.",
        Refusal::NoCode => "The login provider's answer is incomplete.",
        Refusal::Rejected => "The login provider's answer couldn't be verified.",
        Refusal::Unavailable => "The login provider can't be reached right now.",
    };
    layout(
        "Login failed",
        Frame::default(),
        html! {
            h1 { "Login failed" }
            @if logged_in {
                p { (text) " You are still logged in from before." }
                p { a href="/" { "Home" } }
            } @else {
                p { (text) " You are not logged in." }
                p { a href="/login" { "Log in again" } }
            }
        },
    )
}

/// The page when the session store is full (R1-1): try again later.
#[must_use]
pub fn busy() -> Markup {
    layout(
        "Busy",
        Frame::default(),
        html! {
            h1 { "Too many logins at once" }
            p { "The web app is holding as many login attempts as it can. Try again in a few minutes. " a href="/" { "Home" } }
        },
    )
}

/// A page for a failure of the web app itself.
#[must_use]
pub fn internal() -> Markup {
    layout(
        "Error",
        Frame::default(),
        html! {
            h1 { "Something went wrong" }
            p { "The web app couldn't complete this request. " a href="/" { "Home" } }
        },
    )
}

/// The catalog page (slice 73 PR 3, D-096; the slice's DESIGN.md §2): every resource, building
/// and ship of the rules, read from `/rules` alone. Logged in, the frame shows the navigation
/// (no `You:` part: the page calls nothing else); logged out, the landing's frame, with Register
/// and Log in under the tables (`login_href`).
#[must_use]
pub fn catalog(frame: Frame<'_>, c: &Catalog, login_href: Option<&str>) -> Markup {
    let none = |what: &str| html! { p { "No " (what) " in these rules." } };
    layout(
        "Catalog",
        frame,
        html! {
            h1 { "Catalog" }
            p { (c.catalog_intro()) }
            h2 { "How a new player starts" }
            p { (c.catalog_start()) " " (c.catalog_planet_points()) }
            h2 { "Resources" }
            @if c.resources().next().is_none() {
                (none("resources"))
            } @else {
                table {
                    thead { tr { th { "Resource" } th { "Storage on each planet" } th { "Points" } th { "Made by" } th { "Used for" } } }
                    tbody {
                        @for r in c.resources() {
                            tr id={ "resource-" (r.id.as_str()) } {
                                td { (r.names.name) }
                                td { (format::mass(r.cap_g)) }
                                td { (c.catalog_resource_points(r)) }
                                td { (c.catalog_made_by(r)) }
                                td { (c.catalog_used_for(r)) }
                            }
                        }
                    }
                }
            }
            h2 { "Buildings" }
            @if c.buildings().next().is_none() {
                (none("buildings"))
            } @else {
                p { (c.catalog_buildings_intro()) }
                table {
                    thead { tr { th { "Building" } th { "What it does" } th { "Cost" } th { "Demolition" } th { "Points" } } }
                    tbody {
                        @for b in c.buildings() {
                            tr id={ "building-" (b.id.as_str()) } {
                                td { (b.names.name) }
                                td { (c.catalog_building_does(b)) }
                                td { (c.cost_over(&b.cost, b.build_time_ms, true, true)) }
                                td { (format::duration(b.demolition_time_ms)) }
                                td { (format::thousands(b.score)) }
                            }
                        }
                    }
                }
            }
            h2 { "Ships" }
            @if c.ships().next().is_none() {
                (none("ships"))
            } @else {
                p { (c.catalog_ships_intro()) }
                table {
                    thead { tr { th { "Ship" } th { "What it does" } th { "Cost" } th { "Speed" } th { "Points" } } }
                    tbody {
                        @for s in c.ships() {
                            tr id={ "ship-" (s.id.as_str()) } {
                                td { (s.names.name) }
                                td { (c.catalog_ship_does(s)) }
                                td { (c.cost_over(&s.cost, s.build_time_ms, true, true)) }
                                td { (format::speed(s.speed_du_per_h)) }
                                td { (format::thousands(s.score)) }
                            }
                        }
                    }
                }
            }
            @if let Some(href) = login_href {
                p {
                    a href="/register" { "Register" }
                    " · Already registered? "
                    a href=(href) { "Log in" }
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(name: Option<&str>) -> LoggedIn {
        LoggedIn {
            id_token: crate::config::Secret::new("t".to_owned()),
            email: name.is_none().then(|| "alice@voidforge.test".to_owned()),
            name: name.map(str::to_owned),
            exp: 1,
        }
    }

    fn me(planets: &[u64]) -> PlayerView {
        serde_json::from_value(serde_json::json!({
            "player_id": "01890a5d-ac96-774b-bcce-b302099a8057", "homeworld_id": 7,
            "planet_ids": planets, "score": 3450,
            "as_of": "2026-10-20T18:04:12.000Z", "valid_until": null,
        }))
        .unwrap()
    }

    #[test]
    fn logout_is_a_post_form() {
        let page = home_logged_in(&login(None), &me(&[7]), false, None, None).into_string();
        assert!(
            page.contains(r#"<form method="post" action="/logout">"#),
            "{page}"
        );
        assert!(!page.contains(r#"href="/logout""#), "{page}");
    }

    /// phase6-ux §5: the username (`name`) first, then the email, then `you`.
    #[test]
    fn the_frame_prefers_the_username() {
        let mut l = login(Some("Carol_9"));
        l.email = Some("carol@example.com".to_owned());
        assert_eq!(who(&l), "Carol_9");
        l.name = None;
        assert_eq!(who(&l), "carol@example.com");
        l.email = None;
        assert_eq!(who(&l), "you");
    }

    #[test]
    fn a_name_is_escaped() {
        let page = home_logged_in(
            &login(Some("<script>x</script>")),
            &me(&[7]),
            false,
            None,
            None,
        )
        .into_string();
        assert!(!page.contains("<script>"), "{page}");
    }

    #[test]
    fn the_planets_list_the_homeworld_first_then_ascending() {
        let page = home_logged_in(&login(None), &me(&[12, 7, 9]), false, None, None).into_string();
        let at = |s: &str| page.find(s).unwrap_or_else(|| panic!("{s}: {page}"));
        assert!(page.contains("Your planets (3)"), "{page}");
        assert!(at(r#"Planet #7</a> (homeworld)"#) < at(r#"Planet #9</a>"#));
        assert!(at(r#"Planet #9</a>"#) < at(r#"Planet #12</a>"#));
        assert!(!page.contains("Welcome."), "{page}");
        let first = home_logged_in(&login(None), &me(&[7]), false, None, None).into_string();
        assert!(
            first.contains("Welcome. Planet #7 is your homeworld"),
            "{first}"
        );
        assert!(first.contains("Your planets (1)"), "{first}");
    }

    /// D3: the current page is plain text, the others links; no navigation logged out.
    #[test]
    fn the_navigation_marks_the_current_page() {
        let page = home_logged_in(&login(None), &me(&[7]), false, None, None).into_string();
        assert!(
            page.contains(r#"<strong>Voidforge</strong> Home · <a href="/fleets">Fleets</a> · <a href="/universe">Universe</a> · <a href="/leaderboard">Leaderboard</a> · <a href="/catalog">Catalog</a> · You:"#),
            "{page}"
        );
        let out = home_logged_out(None, "/login", false, None).into_string();
        assert!(
            !out.contains("<nav>") && !out.contains(r#"href="/fleets""#),
            "{out}"
        );
    }

    /// dev-design's round-1 phrases for Turn back's abandoned mission.
    #[test]
    fn each_mission_names_its_target_its_own_way() {
        assert_eq!(mission_to(Mission::Colonize, 12), "Colonize Planet #12");
        assert_eq!(
            mission_to(Mission::Transport, 12),
            "Transport to Planet #12"
        );
        assert_eq!(mission_to(Mission::Move, 19), "Move to Planet #19");
    }
}
