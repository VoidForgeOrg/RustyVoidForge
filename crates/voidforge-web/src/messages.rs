//! What the player reads when an API call fails (P4.2, D-059): phase4-ux §6.1's copy for every
//! `ErrorCode`, §6.2's for the web's own states, and what the page does with each.
//!
//! [`copy`] matches every code with no wildcard arm, so a new code fails to compile until it
//! has its sentence. The code is shown beside the copy (`Not done: … (no_free_slot)`); the
//! API's `message` never is (D-045).

use voidforge_api_types::error::ErrorCode;

use crate::api::{ApiError, Unreachable};

/// Where the failure happened: a page's read, or a submitted order. The retry-class copy
/// differs: an order's says whether it was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// A page's read.
    Page,
    /// `POST /commands`.
    Command,
}

/// The numbers and names some copy names, when the page or form has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fill {
    /// The planet acted on: `{p}`.
    pub planet: Option<u64>,
    /// The fleet's target: `{t}`.
    pub target: Option<u64>,
    /// The kinds' phrases (phase4-ux §10.3), from `/rules`; §10.3's generic ones without.
    pub names: Option<std::sync::Arc<Phrases>>,
}

/// The phrases §6.1's copy takes from the catalog (phase4-ux §10.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrases {
    /// `{a colonizer}`: `a Colony Ship`.
    pub a_colonizer: String,
    /// `{a carrier}`: `a Cargo Vessel`.
    pub a_carrier: String,
    /// `{carriers}` as an "or" list: `Cargo Vessels`.
    pub carriers: String,
    /// `{a shipyard}`: `a Shipyard`.
    pub a_shipyard: String,
    /// `{Name}` of the Shipyard acted on: `Shipyard`.
    pub shipyard: String,
}

impl Phrases {
    /// The phrases of a catalog; `yard` is the Shipyard's kind when the form named it.
    #[must_use]
    pub fn of(
        names: &crate::catalog::Catalog,
        yard: Option<&voidforge_api_types::wire::BuildingType>,
    ) -> Self {
        Self {
            a_colonizer: names.a_colonizer(),
            a_carrier: names.a_carrier(),
            carriers: names.carriers_list("or"),
            a_shipyard: names.a_shipyard(),
            shipyard: yard.map_or_else(
                || names.sole_shipyard().unwrap_or("Shipyard").to_owned(),
                |y| names.building_name(y),
            ),
        }
    }

    /// §10.3's words when `/rules` failed.
    #[must_use]
    pub fn generic() -> Self {
        Self {
            a_colonizer: crate::catalog::A_COLONIZER.to_owned(),
            a_carrier: crate::catalog::A_CARRIER.to_owned(),
            carriers: crate::catalog::CARRIERS.to_owned(),
            a_shipyard: crate::catalog::A_SHIPYARD.to_owned(),
            shipyard: "Shipyard".to_owned(),
        }
    }
}

/// What the page does with a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The copy and the code at the top of the page.
    Banner,
    /// §5.5's retry page, answered with this status (and Retry-After when there is one).
    Retry {
        /// The web's status: the API's for 429, 500 and 503; 502 when it gave no usable answer.
        status: u16,
        /// Whole seconds, passed on.
        retry_after: Option<u64>,
    },
    /// The login is over: the session ends and the expired notice shows (D-057, A4).
    Login,
    /// §4.1's page: the universe is full, so this account can't join; Log out only.
    UniverseFull,
}

/// A failure, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The sentence.
    pub copy: String,
    /// The API's code, shown beside it; None for the web's own states (§6.2).
    pub code: Option<&'static str>,
    /// What the page does.
    pub kind: Kind,
}

/// §6.2: the API can't be reached.
pub const UNREACHABLE_PAGE: &str = "Can't reach the game server. Try again in a moment.";
/// §6.2: the API can't be reached, after an order.
pub const UNREACHABLE_COMMAND: &str = "Can't reach the game server. Your order may or may not have gone through. Trying again is safe: it won't run twice.";
/// §6.2 (P4.2's D2): an unexpected status or an unreadable body.
pub const UNEXPECTED_PAGE: &str =
    "The game server answered something unexpected. This is a bug; please report it.";
/// §6.2 (P4.2's D2): the same after an order, which may have been applied.
pub const UNEXPECTED_COMMAND: &str = "The game server answered something unexpected, so your order may or may not have gone through. Trying again is safe: it won't run twice. This is a bug; please report it.";

/// §5.5's heading (and title) for an order's retry page when the order surely didn't run.
pub const RETRY_NOT_SENT: &str = "Not sent yet";
/// §5.5's heading when the order may have run (slice 52; the P4.4 forms review's finding 1).
pub const RETRY_NOT_CONFIRMED: &str = "Not confirmed yet";

/// §5.5's heading for an order's retry page, by the split the copy makes: a 429 or 503 refusal
/// never reached the host, so the order wasn't sent; a 500, an unreachable API or an unexpected
/// answer may have run it. By the code's own status, as the kind is (R1-G3).
#[must_use]
pub fn order_retry_heading(e: &ApiError) -> &'static str {
    match *e {
        ApiError::Refused { code, .. } if matches!(code.status(), 429 | 503) => RETRY_NOT_SENT,
        _ => RETRY_NOT_CONFIRMED,
    }
}

/// The message for a failed call.
#[must_use]
pub fn for_error(e: &ApiError, ctx: Context, fill: &Fill) -> Message {
    match *e {
        ApiError::Refused {
            code,
            status,
            retry_after,
        } => {
            // By the code's own status, not a list of codes (the Phase 4 gate's R1-G3): a new
            // 401 code ends the login, and a new 429, 500 or 503 code is a retry, never a
            // banner that would give a command a fresh key.
            let kind = match (code, code.status()) {
                (ErrorCode::NoFreeHomeworld, _) if ctx == Context::Page => Kind::UniverseFull,
                (_, 401) => Kind::Login,
                (_, 429 | 500 | 503) => Kind::Retry {
                    status,
                    retry_after,
                },
                _ => Kind::Banner,
            };
            Message {
                copy: with_wait(copy(code, ctx, fill), retry_after),
                code: Some(code.as_str()),
                kind,
            }
        }
        ApiError::Unreachable(_) => Message {
            copy: match ctx {
                Context::Page => UNREACHABLE_PAGE,
                Context::Command => UNREACHABLE_COMMAND,
            }
            .to_owned(),
            code: None,
            kind: Kind::Retry {
                status: 502,
                retry_after: None,
            },
        },
        ApiError::UnexpectedStatus(_) | ApiError::Undecodable { .. } => Message {
            copy: match ctx {
                Context::Page => UNEXPECTED_PAGE,
                Context::Command => UNEXPECTED_COMMAND,
            }
            .to_owned(),
            code: None,
            kind: Kind::Retry {
                status: 502,
                retry_after: None,
            },
        },
    }
}

/// A registration's refusal, in words (phase6-ux §4): what `POST /register` shows above the
/// form, at which status, and whether the invite field keeps what was typed (§4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterMessage {
    /// The sentence: §4.2's for an API code, §4.4's for the web's own states.
    pub copy: String,
    /// The API's code, shown beside it; None for the web's own states.
    pub code: Option<&'static str>,
    /// The page's status: the API's, or 502 when it gave no usable answer (§4.1).
    pub status: u16,
    /// Retry-After's whole seconds, passed on.
    pub retry_after: Option<u64>,
    /// Whether the invite field keeps its value: every time except after `invalid_invite`.
    pub keep_invite: bool,
}

/// §4.4: the API can't be reached on `/register`. A connect error never reached it.
pub const REGISTER_UNREACHABLE: &str =
    "Can't reach the game server, so your account wasn't created. Try again in a moment.";
/// §4.4: a timeout, or a failure after connecting: the request may have reached the API.
pub const REGISTER_NO_ANSWER: &str = "The game server didn't answer in time, so your account may or may not have been created. Try logging in first; if that doesn't work, register again.";
/// §4.4: an unexpected status or an unreadable answer from `/register`.
pub const REGISTER_UNEXPECTED: &str = "The game server answered something unexpected, so your account may or may not have been created. Try logging in first; if that doesn't work, register again. This is a bug; please report it.";

/// phase6-ux §4.2's sentence for a code `POST /register` sends, or None for one it doesn't
/// (the client already answers those as unexpected). `rate_limited` and `unavailable` say "in
/// a moment", which [`with_wait`] names.
#[must_use]
pub fn register_copy(code: ErrorCode) -> Option<&'static str> {
    Some(match code {
        ErrorCode::InvalidInvite => {
            "That invite code isn't right. Check it against your invite, or open the invite link again."
        }
        ErrorCode::UsernameTaken => "That username is taken. Choose another.",
        ErrorCode::EmailTaken => {
            "That email address already has an account. If it's yours, log in instead."
        }
        ErrorCode::InvalidUsername => {
            "Choose a username of 3 to 20 letters, digits, - or _, starting with a letter."
        }
        ErrorCode::InvalidEmail => {
            "Enter an email address, like name@example.com. Addresses with accented letters or other non-ASCII characters aren't accepted yet."
        }
        ErrorCode::InvalidPassword => {
            "Choose a password of at least 8 characters and at most 72 bytes. Most letters and digits are 1 byte each; accented letters, symbols and emoji are 2 to 4."
        }
        ErrorCode::RateLimited => {
            "Too many people are registering right now. Try again in a moment; your account wasn't created."
        }
        ErrorCode::MalformedBody => {
            "The game didn't understand that registration. This is a bug in the web client, not something you did; please report it."
        }
        ErrorCode::RegistrationClosed => {
            "Registration is closed, so your account wasn't created. Trying again won't change that."
        }
        ErrorCode::Unavailable => {
            "Registration couldn't be confirmed, so your account may or may not exist. Try logging in first; if that doesn't work, try again in a moment with the same details."
        }
        ErrorCode::Internal => {
            "Something went wrong, so your account may or may not have been created. Try logging in first; if that doesn't work, register again."
        }
        _ => return None,
    })
}

/// The message for a failed registration (phase6-ux §4).
#[must_use]
pub fn for_register(e: &ApiError) -> RegisterMessage {
    let web = |copy: &str| RegisterMessage {
        copy: copy.to_owned(),
        code: None,
        status: 502,
        retry_after: None,
        keep_invite: true,
    };
    match *e {
        ApiError::Refused {
            code,
            status,
            retry_after,
        } => match register_copy(code) {
            Some(copy) => RegisterMessage {
                copy: with_wait(copy.to_owned(), retry_after),
                code: Some(code.as_str()),
                status,
                retry_after,
                keep_invite: code != ErrorCode::InvalidInvite,
            },
            None => web(REGISTER_UNEXPECTED),
        },
        ApiError::Unreachable(Unreachable::Connect) => web(REGISTER_UNREACHABLE),
        ApiError::Unreachable(Unreachable::Timeout | Unreachable::Other) => web(REGISTER_NO_ANSWER),
        ApiError::UnexpectedStatus(_) | ApiError::Undecodable { .. } => web(REGISTER_UNEXPECTED),
    }
}

/// §5.5: "in a moment" when Retry-After is at most 2 s or absent, "in N seconds" otherwise.
#[must_use]
pub fn with_wait(copy: String, retry_after: Option<u64>) -> String {
    match retry_after {
        Some(n) if n > 2 => copy.replace("in a moment", &format!("in {n} seconds")),
        _ => copy,
    }
}

fn planet(n: Option<u64>, known: impl FnOnce(u64) -> String, unknown: &str) -> String {
    n.map_or_else(|| unknown.to_owned(), known)
}

/// §6.1's sentence for `code`. Codes with `{p}` or `{t}` read without the number when the page
/// doesn't have it (P4.2's D1).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one arm per code, with no wildcard, is the point"
)]
pub fn copy(code: ErrorCode, ctx: Context, fill: &Fill) -> String {
    let command = ctx == Context::Command;
    let generic;
    let names = match fill.names.as_deref() {
        Some(n) => n,
        None => {
            generic = Phrases::generic();
            &generic
        }
    };
    let s = match code {
        // 400.
        ErrorCode::MalformedBody => {
            "The game didn't understand that order. This is a bug in the web client, not something you did; please report it."
        }
        ErrorCode::MissingIdempotencyKey => {
            "The form was missing its submission key. This is a bug in the web client; reload the page and try again."
        }
        ErrorCode::InvalidIdempotencyKey => {
            "The form's submission key wasn't valid. This is a bug in the web client; reload the page and try again."
        }
        ErrorCode::DuplicateShipIds => {
            "A ship was picked twice. Reload the page and pick each ship once."
        }
        ErrorCode::InvalidQuery => {
            "Those numbers couldn't be used for a search. Check them, or use a smaller radius (at most 1,000 planets per search)."
        }
        // 401.
        ErrorCode::MissingToken => "You're not logged in. Log in to continue.",
        ErrorCode::InvalidToken => "Your session ended. Log in again to continue.",
        // 404.
        ErrorCode::NotFound => {
            "That page doesn't exist on the game server. This is a bug in the web client; please report it."
        }
        // 422, the game's rules.
        ErrorCode::AlreadyJoined => "You've already joined this universe.",
        ErrorCode::NoFreeHomeworld => {
            "There's no free homeworld for a new player, so your account can't join this universe. Trying again won't change that."
        }
        ErrorCode::NotJoined => "Your account hasn't joined the game yet. Reload the page to join.",
        ErrorCode::UnknownPlanet => {
            return planet(
                fill.planet,
                |p| format!("There's no planet #{p}. Check the number on the Universe page."),
                "There's no such planet. Check the number on the Universe page.",
            );
        }
        ErrorCode::UnknownBuilding => {
            "That building no longer exists. It may have just been demolished or cancelled."
        }
        ErrorCode::UnknownShipBuild => {
            "That ship build no longer exists. It may have just finished or been cancelled."
        }
        ErrorCode::NotOwner => {
            return planet(
                fill.planet,
                |p| {
                    format!(
                        "Planet #{p} isn't yours. You can build, and load cargo, only on your own planets."
                    )
                },
                "That planet isn't yours. You can build, and load cargo, only on your own planets.",
            );
        }
        ErrorCode::NoFreeSlot => {
            "Every building slot on this planet is taken. Demolish or cancel a building to free one."
        }
        ErrorCode::NotUnderConstruction => {
            "That building isn't under construction any more. It may have just been completed."
        }
        ErrorCode::NotOperational => {
            "That building isn't working: it's under construction or being demolished."
        }
        ErrorCode::ShipyardHasBuilds => {
            return format!(
                "That {} still has ships building or waiting. Cancel them before demolishing it.",
                names.shipyard
            );
        }
        ErrorCode::NotAShipyard => {
            return format!("That building isn't {}.", names.a_shipyard);
        }
        ErrorCode::UnknownKind => {
            "The game doesn't have that kind of building or ship. This is a bug in the web client, not something you did; please report it."
        }
        ErrorCode::ShipyardNotOperational => {
            return format!(
                "That {} isn't working: it's under construction or being demolished.",
                names.shipyard
            );
        }
        ErrorCode::UnknownFleet => {
            "That fleet no longer exists. It may have been disbanded, or used its last ship to colonize."
        }
        ErrorCode::UnknownShip => {
            "One of those ships isn't available any more. Reload the page and pick again."
        }
        ErrorCode::NoShips => "Pick at least one ship.",
        ErrorCode::InvalidCargo => "Cargo can't be negative.",
        ErrorCode::ShipNotOnRoster => {
            "One of those ships isn't on this planet's roster any more. Reload the page and pick again."
        }
        ErrorCode::InsufficientStock => "This planet doesn't have that much in storage. Load less.",
        ErrorCode::InsufficientCapacity => {
            return format!(
                "Those ships can't carry that much. Load less, or add {}.",
                names.carriers
            );
        }
        ErrorCode::FleetNotStationed => {
            "That fleet is flying, so it can't do that now. Wait until it's stationed."
        }
        ErrorCode::FleetNotInTransit => {
            "That fleet isn't flying a mission, so there's nothing to turn back. It may have just arrived."
        }
        ErrorCode::AlreadyRecalled => {
            "That fleet has already turned back once, and it can't again."
        }
        ErrorCode::SamePlanet => {
            return planet(
                fill.target,
                |t| format!("The fleet is already at Planet #{t}. Choose another target."),
                "The fleet is already at that planet. Choose another target.",
            );
        }
        ErrorCode::NoColonyShip => {
            return format!("Colonizing needs {} in the fleet.", names.a_colonizer);
        }
        ErrorCode::TargetOwned => {
            return planet(
                fill.target,
                |t| {
                    format!(
                        "Planet #{t} is already owned. Colonize needs an unowned planet; Move goes anywhere."
                    )
                },
                "That planet is already owned. Colonize needs an unowned planet; Move goes anywhere.",
            );
        }
        ErrorCode::NoCargoVessel => {
            return format!("Transport needs {} in the fleet.", names.a_carrier);
        }
        ErrorCode::TargetNotOwned => {
            "Transport goes only to your own planets. To go elsewhere, use Move."
        }
        ErrorCode::UnreachableTarget => {
            return planet(
                fill.target,
                |t| format!("Planet #{t} is too far: the trip would take more than 1,000 years."),
                "That planet is too far: the trip would take more than 1,000 years.",
            );
        }
        ErrorCode::CargoAboard => {
            "The fleet still carries cargo. Unload it at one of your planets before disbanding."
        }
        ErrorCode::PlanetNotOwned => {
            "The fleet isn't at one of your planets, so it can't unload there. Move it to one of your planets first."
        }
        // The registration codes (P6.3): §6.1 gives both contexts the register page's copy.
        ErrorCode::InvalidUsername => {
            "Choose a username of 3 to 20 letters, digits, - or _, starting with a letter."
        }
        ErrorCode::InvalidEmail => {
            "Enter an email address, like name@example.com. Addresses with accented letters or other non-ASCII characters aren't accepted yet."
        }
        ErrorCode::InvalidPassword => {
            "Choose a password of at least 8 characters and at most 72 bytes. Most letters and digits are 1 byte each; accented letters, symbols and emoji are 2 to 4."
        }
        ErrorCode::InvalidInvite => {
            "That invite code isn't right. Check it against your invite, or open the invite link again."
        }
        ErrorCode::UsernameTaken => "That username is taken. Choose another.",
        ErrorCode::EmailTaken => {
            "That email address already has an account. If it's yours, log in instead."
        }
        ErrorCode::RegistrationClosed => {
            "Registration is closed, so your account wasn't created. Trying again won't change that."
        }
        // 422, the protocol.
        ErrorCode::IdempotencyKeyConflict => {
            "That form was already used for a different order, so this one wasn't sent. The page has fresh forms now: submit it again."
        }
        // 429, 500, 503: an order's copy says whether it was sent.
        ErrorCode::RateLimited if command => {
            "Too many requests at once. Try again in a moment; your order wasn't sent."
        }
        ErrorCode::RateLimited => "Too many requests at once. Try again in a moment.",
        ErrorCode::Internal if command => {
            "Something went wrong on the game server. Your order may or may not have gone through. Trying again is safe: it won't run twice."
        }
        ErrorCode::Internal => "Something went wrong on the game server. Try again.",
        ErrorCode::Busy if command => {
            "The game is busy. Try again in a moment; your order wasn't sent."
        }
        ErrorCode::Busy => "The game is busy. Try again in a moment.",
        ErrorCode::Unavailable if command => {
            "The game is starting up or catching up. Try again in a moment; your order wasn't sent."
        }
        ErrorCode::Unavailable => "The game is starting up or catching up. Try again in a moment.",
    };
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(code: ErrorCode, retry_after: Option<u64>) -> ApiError {
        ApiError::Refused {
            code,
            status: code.status(),
            retry_after,
        }
    }

    #[test]
    fn each_failure_has_its_kind() {
        let page = |e: &ApiError| for_error(e, Context::Page, &Fill::default()).kind;
        assert_eq!(page(&refused(ErrorCode::InvalidToken, None)), Kind::Login);
        assert_eq!(page(&refused(ErrorCode::MissingToken, None)), Kind::Login);
        assert_eq!(
            page(&refused(ErrorCode::NoFreeHomeworld, None)),
            Kind::UniverseFull
        );
        assert_eq!(
            for_error(
                &refused(ErrorCode::NoFreeHomeworld, None),
                Context::Command,
                &Fill::default()
            )
            .kind,
            Kind::Banner
        );
        for (code, status) in [
            (ErrorCode::RateLimited, 429),
            (ErrorCode::Internal, 500),
            (ErrorCode::Busy, 503),
            (ErrorCode::Unavailable, 503),
        ] {
            assert_eq!(
                page(&refused(code, Some(4))),
                Kind::Retry {
                    status,
                    retry_after: Some(4)
                },
                "{code:?}"
            );
        }
        assert_eq!(page(&refused(ErrorCode::NoFreeSlot, None)), Kind::Banner);
        let gone = Kind::Retry {
            status: 502,
            retry_after: None,
        };
        assert_eq!(page(&ApiError::Unreachable(Unreachable::Timeout)), gone);
        assert_eq!(page(&ApiError::UnexpectedStatus(302)), gone);
        assert_eq!(page(&ApiError::Undecodable { status: 200 }), gone);
    }

    /// R1-G3: every code's kind follows its status, in both contexts, so a code added later
    /// can't land on the wrong one.
    #[test]
    fn every_code_s_kind_follows_its_status() {
        for code in ErrorCode::ALL {
            let status = code.status();
            for ctx in [Context::Page, Context::Command] {
                let e = ApiError::Refused {
                    code,
                    status,
                    retry_after: None,
                };
                let want = match status {
                    _ if code == ErrorCode::NoFreeHomeworld && ctx == Context::Page => {
                        Kind::UniverseFull
                    }
                    401 => Kind::Login,
                    429 | 500 | 503 => Kind::Retry {
                        status,
                        retry_after: None,
                    },
                    _ => Kind::Banner,
                };
                assert_eq!(
                    for_error(&e, ctx, &Fill::default()).kind,
                    want,
                    "{code:?} {ctx:?}"
                );
            }
        }
    }

    #[test]
    fn the_web_s_own_states_have_no_code_and_differ_for_an_order() {
        for e in [
            ApiError::Unreachable(Unreachable::Connect),
            ApiError::UnexpectedStatus(418),
            ApiError::Undecodable { status: 200 },
        ] {
            let page = for_error(&e, Context::Page, &Fill::default());
            let order = for_error(&e, Context::Command, &Fill::default());
            assert_eq!((page.code, order.code), (None, None));
            assert!(
                order.copy.contains("may or may not have gone through"),
                "{e:?}"
            );
            assert!(!page.copy.contains("order"), "{e:?}");
        }
    }

    /// Slice 52: an order's retry heading says what its copy says. "Not sent yet" only where the
    /// copy says the order wasn't sent; "Not confirmed yet" where it may have gone through. For
    /// every retry-class code, so a code added later can't get a heading its copy contradicts.
    #[test]
    fn an_order_s_retry_heading_agrees_with_its_copy() {
        let mut retried = Vec::new();
        for code in ErrorCode::ALL {
            let e = refused(code, None);
            let m = for_error(&e, Context::Command, &Fill::default());
            if !matches!(m.kind, Kind::Retry { .. }) {
                continue;
            }
            let heading = order_retry_heading(&e);
            // registration_closed (P6.3) is the register page's copy: nothing was created.
            if m.copy.contains("your order wasn't sent")
                || m.copy.contains("your account wasn't created")
            {
                assert_eq!(heading, "Not sent yet", "{code:?}");
            } else {
                assert!(
                    m.copy.contains("may or may not have gone through"),
                    "{code:?}"
                );
                assert_eq!(heading, "Not confirmed yet", "{code:?}");
            }
            retried.push((code, heading));
        }
        assert_eq!(
            retried,
            [
                (ErrorCode::RateLimited, "Not sent yet"),
                (ErrorCode::Internal, "Not confirmed yet"),
                (ErrorCode::Busy, "Not sent yet"),
                (ErrorCode::Unavailable, "Not sent yet"),
                (ErrorCode::RegistrationClosed, "Not sent yet"),
            ]
        );
        for e in [
            ApiError::Unreachable(Unreachable::Connect),
            ApiError::Unreachable(Unreachable::Timeout),
            ApiError::UnexpectedStatus(418),
            ApiError::Undecodable { status: 200 },
        ] {
            assert_eq!(order_retry_heading(&e), "Not confirmed yet", "{e:?}");
        }
    }

    #[test]
    fn a_wait_over_two_seconds_is_named() {
        let copy = |n| {
            for_error(
                &refused(ErrorCode::Busy, n),
                Context::Page,
                &Fill::default(),
            )
            .copy
        };
        assert_eq!(copy(None), "The game is busy. Try again in a moment.");
        assert_eq!(copy(Some(2)), "The game is busy. Try again in a moment.");
        assert_eq!(copy(Some(3)), "The game is busy. Try again in 3 seconds.");
    }

    #[test]
    fn numbers_are_filled_when_known() {
        let fill = &Fill {
            planet: Some(4),
            target: Some(9),
            names: None,
        };
        assert_eq!(
            copy(ErrorCode::NotOwner, Context::Command, fill),
            "Planet #4 isn't yours. You can build, and load cargo, only on your own planets."
        );
        assert_eq!(
            copy(ErrorCode::TargetOwned, Context::Command, fill),
            "Planet #9 is already owned. Colonize needs an unowned planet; Move goes anywhere."
        );
    }
}
