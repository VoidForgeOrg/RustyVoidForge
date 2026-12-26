//! The routes: Home, the login, its callback and the logout (P4.1, D-057), and the game's pages
//! (P4.3, D-060).
//!
//! - Every logged-in page starts the same way ([`begin`]): the login, or the logged-out Home at
//!   that URL with Log in returning there (§4.6, E4), or the expired notice. Then it makes all
//!   its reads **at once** (T1): the public `GET /rules` for the fast-rules line, `GET
//!   /players/me` (the read that joins, D-047) and the page's own, each within its bound. A
//!   hung API holds a page for one bound, since `/players/me` decides first; a slow one holds
//!   each page for the bounds D-060's amendment states: one for most, two for the Universe's
//!   `?around=`, three for its default (the homeworld, then the search).
//! - The first failing read decides the page ([`failed`]), `/players/me` first: an expired login
//!   or a 401 ends the session and shows the expired notice; a full universe is its own page;
//!   any other failure is the retry page with the API's status (§5.5). A failed `/rules` only
//!   drops its line (§5.7).
//! - `GET /` is Home (§4.1); `/planets/{id}` (§4.2), `/fleets` (§4.3), `/universe` (§4.4) and
//!   `/leaderboard` (§4.5) are the game's pages. A planet number or a search the web can't use
//!   is refused before any call (T5). Any other path is §6.2's Not found.
//! - `GET /login?next=<local path>` starts an attempt and sends the browser to dex.
//! - `GET /callback` takes the attempt matching `state` out of the session (once), exchanges the
//!   code, checks the ID token, then gives the session a **new id** (against fixation) and
//!   returns to `next`. Every refusal is a page and leaves no login.
//! - HEAD is 404 on every path, before any handler runs.
//! - `POST /logout` ends the session and returns to `/?logged_out`, whose logged-out Home says
//!   so (§4.1, E9). It's a POST, and the cookie is SameSite=Lax, so another site can't log a user
//!   out with a link or a form.
//!
//! - `POST /act` is every form's target (P4.4, D-061; phase4-ux §5.1): the session's form-key
//!   check (Q3, also the CSRF check), the web's own input check (§6.3), then exactly one `POST
//!   /commands` with the form key as its `Idempotency-Key`, and a 303 back with the outcome in the
//!   one-shot banner; a retryable failure is §5.5's retry page, re-posting the same key. Nothing
//!   is ever sent twice by the web, and a 401 or an expired login sends nothing again by itself.
//! - `GET /planets/{p}/cancel-construction/{b}`, `/planets/{p}/demolish/{b}`,
//!   `/planets/{p}/cancel-build/{n}` and `/fleets/{f}/turn-back` are §5.4's confirm pages: they
//!   only read and render the real form with their own key; the link to them carries none.
//!
//! - `GET /register` and `POST /register` are the registration page (P6.4, D-074;
//!   phase6-ux §1, §2, §4): the form, prefilled from `?invite=`, and one `POST /register` to the
//!   API per submit. A good one is a 303 to `/` with a one-shot line in the session; a refusal is
//!   the form again at the API's status, with §4.3's fields kept. A logged-in visitor gets a 303
//!   to `/` with a banner and sends nothing. Neither the invite nor the password reaches a log,
//!   a span, a URL or the session: they live only in the request and, for the invite, the
//!   field's value.
//!
//! Every response says `Cache-Control: no-store` and `Referrer-Policy: no-referrer`: pages
//! show the viewer's email, and the callback's URL holds a code.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::{CACHE_CONTROL, LOCATION, REFERRER_POLICY, RETRY_AFTER};
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use maud::Markup;
use serde::Deserialize;
use tower_sessions::cookie::SameSite;
use tower_sessions::cookie::time::{Duration as CookieDuration, OffsetDateTime};
use tower_sessions::{Expiry, Session, SessionManagerLayer};

use voidforge_api_types::command::IdempotencyKey;
use voidforge_api_types::error::ErrorCode;
use voidforge_api_types::register::RegisterRequest;
use voidforge_api_types::view::{FleetView, PlanetView, PlanetsNearView};
use voidforge_api_types::wire::{PlanetId, Position};

use crate::api::{Api, ApiError};
use crate::catalog::Catalog;
use crate::format;
use crate::forms::{self, Posted};
use crate::messages::{self, Context, Fill, Kind, Message};
use crate::oidc::{self, LoginError, Provider};
use crate::pages::{self, Found, Frame, Nav, Notice, Refusal, RegisterForm, SearchForm};
use crate::session::{
    self, Banner, KeyState, LOGIN_KEY, LoggedIn, NOTICE_KEY, PENDING_KEY, PENDING_LIFETIME_SECS,
    REGISTERED_KEY, RENEWING_KEY,
};
use crate::store::BoundedStore;

/// The session cookie's name.
pub const COOKIE_NAME: &str = "voidforge_session";
/// The longest `next` path kept.
pub const MAX_NEXT_BYTES: usize = 512;
/// How long a session outlives its token. Within it, the next page sees the expired login and
/// says so (P4.1 A4); a session ending exactly at `exp` would vanish first, cookie and all, and
/// the user would only see a plain logged-out page. The token itself is never used past `exp`.
pub const EXPIRED_GRACE_SECS: u64 = 24 * 60 * 60;

/// The largest registration form taken: far above four fields at the API's bounds (20, 254
/// and 72 bytes, percent-encoded at most three times over) and the invite, far below axum's 2
/// MiB default. A larger body is axum's 413 and calls nothing.
pub const MAX_REGISTER_FORM_BYTES: usize = 16 * 1024;

/// What the handlers share.
#[derive(Clone)]
pub struct AppState {
    /// The issuer and its keys.
    pub provider: Arc<Provider>,
    /// The API's client.
    pub api: Api,
    /// The bounded session store (R1-1).
    pub sessions: BoundedStore,
    /// `GET /version`'s answer (P7.1, D-076): the web's own identity, built once by
    /// [`version_body`].
    pub version: Bytes,
}

/// `GET /version`'s body for `v`: the same shape as the server's (P7.1, D-076).
#[must_use]
pub fn version_body(v: &voidforge_telemetry::Version) -> Bytes {
    let view = voidforge_api_types::version::VersionView {
        service: v.service.to_owned(),
        build: v.build.build.to_owned(),
        commit: v.build.commit.to_owned(),
        release: v.release.clone(),
    };
    serde_json::to_vec(&view)
        .expect("a VersionView always serializes")
        .into()
}

/// `GET /version`: public, JSON, never cached (the `headers` layer's no-store), and it reads no
/// session and calls nothing.
async fn version(State(s): State<AppState>) -> Response {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        s.version,
    )
        .into_response()
}

/// The web app: the routes, the session layer and the headers.
pub fn app(state: AppState, secure_cookie: bool) -> Router {
    // A session nobody logged in lives 10 minutes after its last change, as its login attempts
    // do; a login sets its own expiry (`login_expiry`), and every handler that changes a
    // logged-in session sets it again, since a save recomputes the expiry from this default.
    let sessions = SessionManagerLayer::new(state.sessions.clone())
        .with_expiry(anonymous_expiry())
        .with_name(COOKIE_NAME)
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_secure(secure_cookie)
        .with_path("/");
    Router::new()
        .route("/", get(home))
        .route("/login", get(login))
        .route("/callback", get(callback))
        .route("/logout", post(logout))
        .route("/planets/{id}", get(planet))
        .route("/fleets", get(fleets))
        .route("/universe", get(universe))
        .route("/leaderboard", get(leaderboard))
        .route("/catalog", get(catalog_page))
        .route("/act", post(act))
        .route("/version", get(version))
        .route(
            "/register",
            get(register_form)
                .post(register)
                .layer(DefaultBodyLimit::max(MAX_REGISTER_FORM_BYTES)),
        )
        .route(
            "/planets/{id}/cancel-construction/{building}",
            get(confirm_cancel_construction),
        )
        .route("/planets/{id}/demolish/{building}", get(confirm_demolish))
        .route(
            "/planets/{id}/cancel-build/{build}",
            get(confirm_cancel_build),
        )
        .route("/fleets/{id}/turn-back", get(confirm_turn_back))
        .route_layer(axum::middleware::from_fn(
            voidforge_telemetry::http::fill_route,
        ))
        .fallback(not_found)
        .layer(sessions)
        .layer(axum::middleware::from_fn(refuse_head))
        .layer(axum::middleware::map_response(headers))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(voidforge_telemetry::http::HttpMetrics::new(
                &voidforge_telemetry::meter("voidforge-web"),
                false,
            )),
            voidforge_telemetry::http::metered,
        ))
        .with_state(state)
}

/// HEAD is refused before the session layer or any handler runs (QA's I1): axum answers HEAD
/// with the GET handler, which would call the API, spend the player's read and could join them
/// (D-047), for a body nobody reads. 404, as the API answers HEAD (D-055).
async fn refuse_head(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if request.method() == axum::http::Method::HEAD {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

async fn headers(mut response: Response) -> Response {
    let h = response.headers_mut();
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

fn see_other(to: &str) -> Response {
    match HeaderValue::from_str(to) {
        Ok(location) => (StatusCode::SEE_OTHER, [(LOCATION, location)]).into_response(),
        Err(_) => internal(),
    }
}

fn page(status: StatusCode, markup: Markup) -> Response {
    (status, markup).into_response()
}

fn internal() -> Response {
    coded(
        page(StatusCode::INTERNAL_SERVER_ERROR, pages::internal()),
        "internal",
    )
}

/// The web app's error pages say what they were, for the HTTP metrics' `error.type` (P7.6a,
/// D-081). A closed code; the page's words are for people.
fn coded(mut response: Response, code: &'static str) -> Response {
    response
        .extensions_mut()
        .insert(voidforge_telemetry::http::Coded { code, cause: None });
    response
}

/// A local path to return to after logging in, or None: it must start with one `/`, and hold
/// no backslash or control character, so it can't name another site.
#[must_use]
pub fn local_path(next: &str) -> Option<&str> {
    let ok = next.starts_with('/')
        && !next.starts_with("//")
        && !next.contains('\\')
        && !next.chars().any(char::is_control)
        && next.len() <= MAX_NEXT_BYTES;
    ok.then_some(next)
}

fn login_href(next: &str) -> String {
    if next == "/" {
        "/login".to_owned()
    } else {
        reqwest::Url::parse_with_params("http://x/login", [("next", next)]).map_or_else(
            |_| "/login".to_owned(),
            |u| format!("/login?{}", u.query().unwrap_or("")),
        )
    }
}

fn anonymous_expiry() -> Expiry {
    Expiry::OnInactivity(CookieDuration::seconds(
        i64::try_from(PENDING_LIFETIME_SECS).unwrap_or(i64::MAX),
    ))
}

/// A logged-in session's expiry: the token's `exp` plus the grace, or None past the calendar.
fn login_expiry(exp: u64) -> Option<Expiry> {
    let until = exp.saturating_add(EXPIRED_GRACE_SECS);
    OffsetDateTime::from_unix_timestamp(i64::try_from(until).ok()?)
        .ok()
        .map(Expiry::AtDateTime)
}

/// Sets the expiry a changed session must keep: a logged-in one its login's, any other the
/// anonymous one. A save recomputes the expiry from the layer's default otherwise, which would
/// cut a logged-in session to 10 minutes.
async fn keep_expiry(session: &Session) -> Result<(), session::SessionError> {
    let expiry = match session.get::<LoggedIn>(LOGIN_KEY).await? {
        Some(l) => login_expiry(l.exp).unwrap_or_else(anonymous_expiry),
        None => anonymous_expiry(),
    };
    session.set_expiry(Some(expiry));
    Ok(())
}

/// The 503 page for a new session past the store's cap, logged without a flood (QA's D2).
fn busy(s: &AppState) -> Response {
    s.sessions.refused();
    coded(page(StatusCode::SERVICE_UNAVAILABLE, pages::busy()), "busy")
}

/// The rules' name for the fast test rules: the frame says so (phase4-ux §2).
pub const FAST_RULES: &str = "v0-fast";

/// The public rules as the catalog the pages name kinds from (D-092), or the read's failure: a
/// page that names a kind answers the page retry then (phase4-ux §10.3), and any other page only
/// drops what it would have shown from them (§5.7).
async fn rules(s: &AppState) -> Result<Catalog, ApiError> {
    s.api.rules().await.map(Catalog::new)
}

/// The catalog, or None when the read failed.
async fn catalog(s: &AppState) -> Option<Catalog> {
    rules(s).await.ok()
}

/// Whether these rules are the fast test rules (§2).
fn is_fast(rules: Option<&Catalog>) -> bool {
    rules.is_some_and(|r| r.rules().name == FAST_RULES)
}

/// Whether the universe runs the fast test rules. A failed read only drops the line (§5.7).
async fn fast_rules(s: &AppState) -> bool {
    is_fast(catalog(s).await.as_ref())
}

/// The catalog when the read answered, or the page retry for a page that names kinds.
async fn names_or_failed(
    s: &AppState,
    session: &Session,
    frame: Frame<'_>,
    rules: Result<Catalog, ApiError>,
    fill: &Fill,
    here: &str,
) -> Result<Catalog, Box<Response>> {
    match rules {
        Ok(c) => Ok(c),
        Err(e) => {
            tracing::warn!(error = ?e, "GET /rules failed: a page that names kinds can't be shown");
            Err(Box::new(
                failed(s, session, frame, &e, fill.clone(), here).await,
            ))
        }
    }
}

/// The Universe page's default radius: 100 u around the homeworld, a UI default (Q5).
pub const DEFAULT_RADIUS_DU: i64 = 100_000;

/// Ends the session. The fresh session it leaves is marked [`RENEWING_KEY`] with `renewing`, the
/// banner the first page after logging in again shows once (§5.6, §5.1); it lives as long as a
/// login attempt. With the store full, it's left unmarked: the line is a courtesy, never a reason
/// to fail the page. Err is the page for a store that failed.
async fn end_login(s: &AppState, session: &Session, renewing: Banner) -> Result<(), Box<Response>> {
    if let Err(e) = session.flush().await {
        tracing::error!(error = %e, "ending an expired session failed");
        return Err(Box::new(internal()));
    }
    if s.sessions.has_room() {
        let marked = async {
            session.insert(RENEWING_KEY, renewing).await?;
            session.set_expiry(Some(anonymous_expiry()));
            session.save().await
        };
        if marked.await.is_ok() {
            s.sessions.admitted();
        } else if let Err(e) = session.flush().await {
            tracing::error!(error = %e, "ending an expired session failed");
            return Err(Box::new(internal()));
        }
    }
    Ok(())
}

/// Ends the session and shows `notice` on the logged-out Home, offering to return to `next`;
/// logging in again from there says so once (§5.6).
async fn expired_with(
    s: &AppState,
    session: &Session,
    next: &str,
    names: Option<&Catalog>,
    notice: Notice,
) -> Response {
    if let Err(r) = end_login(s, session, Banner::line(pages::RENEWED)).await {
        return *r;
    }
    let next = local_path(next).unwrap_or("/");
    page(
        StatusCode::OK,
        pages::home_logged_out(Some(notice), &login_href(next), is_fast(names), names),
    )
}

/// Ends an expired login and says so (P4.1 A4).
async fn expired(s: &AppState, session: &Session, next: &str, names: Option<&Catalog>) -> Response {
    expired_with(s, session, next, names, Notice::Expired).await
}

/// The page a request is on, path and query: Refresh and Try again link to it, and a login
/// returns to it.
fn here(uri: &Uri) -> String {
    uri.path_and_query().map_or("/", |p| p.as_str()).to_owned()
}

/// A logged-in viewer: the login, and the one-shot banner this page shows.
struct Viewer {
    login: LoggedIn,
    banner: Option<Banner>,
}

/// A logged-in page's start: the viewer, or the response for one without a usable login. A
/// logged-out viewer gets the logged-out Home at this URL, with `notice` and Log in returning
/// here (§4.6, E4); an expired login ends the session and says so. Logged in, it calls nothing,
/// and takes the session's one-shot notice (§5.6), changing the session only when there is one.
async fn begin(
    s: &AppState,
    session: &Session,
    here: &str,
    notice: Option<Notice>,
) -> Result<Viewer, Box<Response>> {
    let login = match session.get::<LoggedIn>(LOGIN_KEY).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, "reading the session failed");
            return Err(Box::new(internal()));
        }
    };
    // `/rules` for the logged-out pages too, so they keep the fast-rules line (D3).
    let Some(login) = login else {
        let names = catalog(s).await;
        let next = local_path(here).unwrap_or("/");
        return Err(Box::new(page(
            StatusCode::OK,
            pages::home_logged_out(
                notice,
                &login_href(next),
                is_fast(names.as_ref()),
                names.as_ref(),
            ),
        )));
    };
    let Some(now) = oidc::unix_now() else {
        return Err(Box::new(internal()));
    };
    if now >= login.exp {
        tracing::info!(outcome = "expired", "the login expired");
        count_login("page", LoginOutcome::SessionExpired);
        let names = catalog(s).await;
        return Err(Box::new(expired(s, session, here, names.as_ref()).await));
    }
    let banner = match session.get::<Banner>(NOTICE_KEY).await {
        Ok(b) => b,
        Err(e) => {
            tracing::error!(error = %e, "reading the session failed");
            return Err(Box::new(internal()));
        }
    };
    if banner.is_some() {
        let taken = async {
            session.remove::<Banner>(NOTICE_KEY).await?;
            keep_expiry(session).await
        };
        if let Err(e) = taken.await {
            tracing::error!(error = %e, "taking the notice failed");
            return Err(Box::new(internal()));
        }
    }
    Ok(Viewer { login, banner })
}

/// A failed read, as its page (§5.5, §6): the expired notice for a refused login, the full
/// universe, or the retry page with the API's status. `fill` names the page's planet.
async fn failed(
    s: &AppState,
    session: &Session,
    frame: Frame<'_>,
    error: &ApiError,
    fill: Fill,
    here: &str,
) -> Response {
    let m = messages::for_error(error, Context::Page, &fill);
    match m.kind {
        Kind::Login => {
            tracing::info!(outcome = "api_unauthorized", "the API refused the token");
            // The landing names the starting economy, so it reads the catalog (§10.5).
            let names = catalog(s).await;
            expired(s, session, here, names.as_ref()).await
        }
        Kind::UniverseFull => page(StatusCode::OK, pages::universe_full(frame.fast, &m)),
        Kind::Retry {
            status,
            retry_after,
        } => retry(status, retry_after, &pages::retry_page(frame, &m, here)),
        // A read the API refused for a reason a page can't act on: the page can't be shown.
        Kind::Banner => retry(
            StatusCode::BAD_GATEWAY.as_u16(),
            None,
            &pages::retry_page(frame, &m, here),
        ),
    }
}

fn frame(fast: bool, viewer: &Viewer, nav: Option<Nav>) -> Frame<'_> {
    Frame {
        fast,
        login: Some(&viewer.login),
        me: None,
        nav,
        banner: viewer.banner.as_ref(),
    }
}

/// A fresh form key for the page being rendered (P4.4's T1), kept in the session (§5.1.1); Err
/// is the page for a store or CSPRNG that failed.
async fn form_key(session: &Session) -> Result<String, Box<Response>> {
    let issued = async {
        let key = session::issue_form_key(session).await?;
        keep_expiry(session).await?;
        Ok::<_, session::SessionError>(key)
    };
    match issued.await {
        Ok(Some(key)) => Ok(key),
        Ok(None) => {
            tracing::error!("the CSPRNG failed to make a form key");
            Err(Box::new(internal()))
        }
        Err(e) => {
            tracing::error!(error = %e, "keeping a form key failed");
            Err(Box::new(internal()))
        }
    }
}

/// A planet number as the web takes it: digits only, within u64 (T5).
fn planet_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Takes the registration's one-shot mark (phase6-ux §1.3) when the visitor is logged out, and
/// says whether it was there. A logged-in session keeps it untouched.
async fn take_registered(session: &Session) -> Result<bool, session::SessionError> {
    if session.get::<LoggedIn>(LOGIN_KEY).await?.is_some() {
        return Ok(false);
    }
    if session.remove::<bool>(REGISTERED_KEY).await?.is_none() {
        return Ok(false);
    }
    keep_expiry(session).await?;
    Ok(true)
}

#[tracing::instrument(name = "web.home", skip_all)]
async fn home(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let notice = if uri.query() == Some("logged_out") {
        Some(Notice::LoggedOut)
    } else {
        match take_registered(&session).await {
            Ok(true) => Some(Notice::Registered),
            Ok(false) => None,
            Err(e) => {
                tracing::error!(error = %e, "reading the session failed");
                return internal();
            }
        }
    };
    let viewer = match begin(&s, &session, "/", notice).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (names, me) = tokio::join!(catalog(&s), s.api.me(&viewer.login.id_token));
    let fast = is_fast(names.as_ref());
    match me {
        Ok(me) => page(
            StatusCode::OK,
            pages::home_logged_in(
                &viewer.login,
                &me,
                fast,
                viewer.banner.as_ref(),
                names.as_ref(),
            ),
        ),
        Err(e) => {
            let frame = frame(fast, &viewer, Some(Nav::Home));
            failed(&s, &session, frame, &e, Fill::default(), "/").await
        }
    }
}

/// The catalog (slice 73 PR 3, D-096; DESIGN.md §2): `/rules` alone, for anyone. A current
/// login gets the logged-in frame; none, or an expired one, the landing's frame with Log in
/// returning here. It takes no one-shot notice and changes no session. A failed `/rules` is the
/// page retry (§5.5), as for every page that names kinds (§10.3).
#[tracing::instrument(name = "web.catalog", skip_all)]
async fn catalog_page(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let here = here(&uri);
    let login = match session.get::<LoggedIn>(LOGIN_KEY).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, "reading the session failed");
            return internal();
        }
    };
    let Some(now) = oidc::unix_now() else {
        return internal();
    };
    let login = login.filter(|l| now < l.exp);
    let rules = rules(&s).await;
    let fast = is_fast(rules.as_ref().ok());
    let frame = Frame {
        fast,
        login: login.as_ref(),
        me: None,
        nav: login.as_ref().map(|_| Nav::Catalog),
        banner: None,
    };
    match rules {
        Ok(c) => {
            let href = login.is_none().then(|| login_href(&here));
            page(StatusCode::OK, pages::catalog(frame, &c, href.as_deref()))
        }
        Err(e) => {
            tracing::warn!(error = ?e, "GET /rules failed: the catalog can't be shown");
            failed(&s, &session, frame, &e, Fill::default(), &here).await
        }
    }
}

#[tracing::instrument(name = "web.planet", skip_all)]
async fn planet(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    // Checked before any game call (T5); the public `/rules` still keeps the frame whole (R3).
    let raw = uri.path().strip_prefix("/planets/").unwrap_or("");
    let Some(id) = planet_number(raw) else {
        let fast = fast_rules(&s).await;
        let m = Message {
            copy: pages::NOT_A_PLANET_NUMBER.to_owned(),
            code: Some(ErrorCode::InvalidQuery.as_str()),
            kind: Kind::Banner,
        };
        return page(
            StatusCode::BAD_REQUEST,
            pages::no_such_planet(frame(fast, &viewer, None), &m),
        );
    };
    let token = &viewer.login.id_token;
    let (rules, me, planet, fleets) = tokio::join!(
        rules(&s),
        s.api.me(token),
        s.api.planet(token, PlanetId(id)),
        s.api.my_fleets(token)
    );
    let fast = is_fast(rules.as_ref().ok());
    let mut fill = Fill {
        planet: Some(id),
        target: None,
        names: None,
    };
    if let Ok(c) = &rules {
        fill.names = Some(Arc::new(messages::Phrases::of(c, None)));
    }
    let frame = frame(fast, &viewer, None);
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, fill.clone(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    let planet = match planet {
        Ok(p) => p,
        Err(
            e @ ApiError::Refused {
                code: ErrorCode::UnknownPlanet,
                ..
            },
        ) => {
            let m = messages::for_error(&e, Context::Page, &fill);
            return page(StatusCode::NOT_FOUND, pages::no_such_planet(frame, &m));
        }
        Err(e) => return failed(&s, &session, frame, &e, fill.clone(), &here).await,
    };
    let fleets = match fleets {
        Ok(f) => f,
        Err(e) => return failed(&s, &session, frame, &e, fill.clone(), &here).await,
    };
    let names = match names_or_failed(&s, &session, frame, rules, &fill, &here).await {
        Ok(n) => n,
        Err(r) => return *r,
    };
    let key = match form_key(&session).await {
        Ok(k) => k,
        Err(r) => return *r,
    };
    page(
        StatusCode::OK,
        pages::planet(frame, &here, &me, &planet, &fleets, &names, &key),
    )
}

#[tracing::instrument(name = "web.fleets", skip_all)]
async fn fleets(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let token = &viewer.login.id_token;
    let (rules, me, fleets) = tokio::join!(rules(&s), s.api.me(token), s.api.my_fleets(token));
    let frame = frame(is_fast(rules.as_ref().ok()), &viewer, Some(Nav::Fleets));
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    let fleets = match fleets {
        Ok(f) => f,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let key = match form_key(&session).await {
        Ok(k) => k,
        Err(r) => return *r,
    };
    let names = match names_or_failed(&s, &session, frame, rules, &Fill::default(), &here).await {
        Ok(n) => n,
        Err(r) => return *r,
    };
    // §4.3: `?target=` pre-fills every Send form; anything but a planet number is ignored.
    let target = query_pairs(uri.query())
        .get("target")
        .and_then(|t| planet_number(t));
    page(
        StatusCode::OK,
        pages::fleets(frame, &here, &me, &fleets, &names, &key, target),
    )
}

#[tracing::instrument(name = "web.leaderboard", skip_all)]
async fn leaderboard(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let token = &viewer.login.id_token;
    let (fast, me, board) = tokio::join!(fast_rules(&s), s.api.me(token), s.api.leaderboard(token));
    let frame = frame(fast, &viewer, Some(Nav::Leaderboard));
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    match board {
        Ok(board) => page(
            StatusCode::OK,
            pages::leaderboard(frame, &here, &me, &board),
        ),
        // Before the board's first build: §6.1's leaderboard line, as the retry page.
        Err(ApiError::Refused {
            code: ErrorCode::Unavailable,
            status,
            retry_after,
        }) => {
            let m = Message {
                copy: messages::with_wait(pages::LEADERBOARD_NOT_READY.to_owned(), retry_after),
                code: Some(ErrorCode::Unavailable.as_str()),
                kind: Kind::Retry {
                    status,
                    retry_after,
                },
            };
            retry(status, retry_after, &pages::retry_page(frame, &m, &here))
        }
        Err(e) => failed(&s, &session, frame, &e, Fill::default(), &here).await,
    }
}

/// A query string's fields, decoded; the last of a repeated one wins.
fn query_pairs(query: Option<&str>) -> std::collections::HashMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{}", query.unwrap_or("")))
        .map(|u| u.query_pairs().into_owned().collect())
        .unwrap_or_default()
}

/// The Universe's read made beside `/players/me`, by what the query names.
enum Early {
    /// The explicit search's answer.
    Near(Result<PlanetsNearView, ApiError>),
    /// The `?around=` planet's.
    Centre(Result<PlanetView, ApiError>),
    /// None: the default centre needs `/players/me` first.
    Nothing,
}

/// Where a Universe search is centred.
enum Centre {
    /// The viewer's homeworld, at the default radius (Q5).
    Home,
    /// A planet, at the default radius (`?around=`).
    Around(u64),
    /// A point and a radius, in distance units (`?x=&y=&z=&radius=`).
    At(Position, i64),
}

/// The search a Universe query asks for, and the form as typed; Err when the web can't use it
/// (§4.4, §6.3). Any of x, y, z or radius makes it an explicit search, which needs all four.
fn search(query: Option<&str>) -> (Result<Centre, ()>, SearchForm) {
    let pairs = query_pairs(query);
    let field = |k: &str| pairs.get(k).cloned().unwrap_or_default();
    let typed = SearchForm {
        x: field("x"),
        y: field("y"),
        z: field("z"),
        radius: field("radius"),
    };
    let explicit = ["x", "y", "z", "radius"]
        .iter()
        .any(|k| pairs.contains_key(*k));
    let centre = if explicit {
        let radius = format::parse_units(&typed.radius).filter(|r| *r >= 0);
        match (
            format::parse_units(&typed.x),
            format::parse_units(&typed.y),
            format::parse_units(&typed.z),
            radius,
        ) {
            (Some(x), Some(y), Some(z), Some(r)) => Ok(Centre::At(Position { x, y, z }, r)),
            _ => Err(()),
        }
    } else if let Some(around) = pairs.get("around") {
        planet_number(around).map(Centre::Around).ok_or(())
    } else {
        Ok(Centre::Home)
    };
    (centre, typed)
}

#[tracing::instrument(name = "web.universe", skip_all)]
async fn universe(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (centre, typed) = search(uri.query());
    // Checked before any game call (T5); the public `/rules` still keeps the frame whole (R3).
    let Ok(centre) = centre else {
        let fast = fast_rules(&s).await;
        let found = Found::Refused(pages::UNIVERSE_INPUT, None);
        return page(
            StatusCode::BAD_REQUEST,
            pages::universe(
                frame(fast, &viewer, Some(Nav::Universe)),
                &here,
                &typed,
                found,
            ),
        );
    };
    let token = &viewer.login.id_token;
    // Whatever the query names goes beside `/players/me` (D-060 T1): the explicit search itself
    // (the Phase 4 gate's R2-G2: one API bound), or the `?around=` centre's read. Only the
    // default needs `/players/me` first, for the homeworld.
    let first = async {
        match &centre {
            Centre::At(position, radius) => Early::Near(
                s.api
                    .planets_near(token, *position, u64::try_from(*radius).unwrap_or(0))
                    .await,
            ),
            Centre::Around(id) => Early::Centre(s.api.planet(token, PlanetId(*id)).await),
            Centre::Home => Early::Nothing,
        }
    };
    let (fast, me, first) = tokio::join!(fast_rules(&s), s.api.me(token), first);
    let frame = frame(fast, &viewer, Some(Nav::Universe));
    // `/players/me`'s failure decides the page before the search's (the first failing read).
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    let around = match centre {
        Centre::Around(id) => Some(id),
        Centre::Home | Centre::At(..) => None,
    };
    let (centre_view, near) = match (centre, first) {
        (Centre::At(position, radius), Early::Near(near)) => {
            (Ok((position, radius, None)), Some(near))
        }
        (Centre::Around(id), Early::Centre(view)) => (
            view.map(|p| (p.position, DEFAULT_RADIUS_DU, Some(id))),
            None,
        ),
        _ => {
            let id = me.homeworld_id.0;
            let view = s
                .api
                .planet(token, me.homeworld_id)
                .await
                .map(|p| (p.position, DEFAULT_RADIUS_DU, Some(id)));
            (view, None)
        }
    };
    let (position, radius, around) = match centre_view {
        Ok(c) => c,
        Err(e) => {
            let fill = Fill {
                planet: around,
                target: None,
                names: None,
            };
            if let ApiError::Refused {
                code: ErrorCode::UnknownPlanet,
                ..
            } = e
            {
                let m = messages::for_error(&e, Context::Page, &fill);
                return page(StatusCode::NOT_FOUND, pages::no_such_planet(frame, &m));
            }
            return failed(&s, &session, frame, &e, fill, &here).await;
        }
    };
    let form = SearchForm::filled(&position, radius);
    let near = match near {
        Some(near) => near,
        None => {
            let radius_du = u64::try_from(radius).unwrap_or(0);
            s.api.planets_near(token, position, radius_du).await
        }
    };
    match near {
        Ok(near) => {
            let found = Found::Planets {
                centre: &position,
                around,
                radius_du: radius,
                near: &near,
                me: &me,
            };
            page(StatusCode::OK, pages::universe(frame, &here, &form, found))
        }
        // The numbers were checked, so `invalid_query` here means too many planets (§4.4).
        Err(ApiError::Refused {
            code: ErrorCode::InvalidQuery,
            ..
        }) => {
            let found = Found::Refused(
                pages::TOO_MANY_PLANETS,
                Some(ErrorCode::InvalidQuery.as_str()),
            );
            page(
                StatusCode::BAD_REQUEST,
                pages::universe(frame, &here, &form, found),
            )
        }
        Err(e) => failed(&s, &session, frame, &e, Fill::default(), &here).await,
    }
}

/// Puts `banner` in the session for the next page, and sends the browser there (§5.1's 303).
async fn banner_back(session: &Session, to: &str, banner: Banner) -> Response {
    let stored = async {
        session.insert(NOTICE_KEY, banner).await?;
        keep_expiry(session).await
    };
    if let Err(e) = stored.await {
        tracing::error!(error = %e, "keeping the banner failed");
        return internal();
    }
    see_other(to)
}

/// Records that the host answered `key` (a 200 or a 422) and keeps the session's expiry.
async fn answered(session: &Session, key: &str) -> Result<(), session::SessionError> {
    session::mark_answered(session, key).await?;
    keep_expiry(session).await
}

/// `POST /act`: every form's target (§5.1). In order: the login (none, or expired: nothing is
/// sent, and the player is told so); the form key, which this session must have issued (Q3: an
/// old tab's or another site's form is "expired", with no call); the web's own checks (§6.3);
/// then one `POST /commands` with that key. The outcome:
/// - 200: 303 to the page (Fleets after Assemble and Send) with `Done: …` and the events;
/// - a refusal: 303 back with `Not done: {copy} ({code})`; the next render has a new key;
/// - 429, 503, 500, unreachable or unexpected: §5.5's retry page, re-posting the same key;
/// - 401: the session ends, and the login returns to the page with §5.1's line. Never resent.
///
/// Only a 200 or a 422 marks the key answered: those are the outcomes the host recorded
/// (D-037). A key answered before gets its first outcome again with §5.2's line.
#[tracing::instrument(name = "web.act", skip_all)]
async fn act(State(s): State<AppState>, session: Session, body: Bytes) -> Response {
    let posted = Posted::parse(&body);
    let return_to = posted.return_to().to_owned();
    let login = match session.get::<LoggedIn>(LOGIN_KEY).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, "reading the session failed");
            return internal();
        }
    };
    let Some(login) = login else {
        tracing::info!(outcome = "not_logged_in", "a form without a login");
        let names = catalog(&s).await;
        return page(
            StatusCode::OK,
            pages::home_logged_out(
                Some(Notice::NotLoggedIn),
                &login_href(&return_to),
                is_fast(names.as_ref()),
                names.as_ref(),
            ),
        );
    };
    let Some(now) = oidc::unix_now() else {
        return internal();
    };
    if now >= login.exp {
        tracing::info!(outcome = "expired", "a form on an expired login");
        let names = catalog(&s).await;
        return expired_with(
            &s,
            &session,
            &return_to,
            names.as_ref(),
            Notice::ActionExpired,
        )
        .await;
    }
    let state = match posted.key() {
        Some(k) => match session::form_key_state(&session, k).await {
            Ok(state) => state,
            Err(e) => {
                tracing::error!(error = %e, "reading the session failed");
                return internal();
            }
        },
        None => KeyState::Unknown,
    };
    let (Some(key), KeyState::Issued | KeyState::Answered) = (posted.key(), state) else {
        tracing::info!(
            outcome = "expired_form",
            "a form key this session didn't issue"
        );
        return banner_back(&session, &return_to, Banner::line(forms::EXPIRED_FORM)).await;
    };
    let order = match forms::order(&posted) {
        Ok(o) => o,
        Err(check) => {
            tracing::info!(outcome = "checked", check = ?check, "the web refused a form");
            let (copy, code) = check.copy();
            let banner = Banner {
                text: copy.to_owned(),
                code: code.map(str::to_owned),
                more: Vec::new(),
            };
            return banner_back(&session, &return_to, banner).await;
        }
    };
    // Issued keys are 22 base64url characters, always a valid key.
    let Ok(idempotency) = IdempotencyKey::parse(Some(key)) else {
        return internal();
    };
    let again = state == KeyState::Answered;
    let already = || {
        if again {
            vec![forms::ALREADY_SUBMITTED.to_owned()]
        } else {
            Vec::new()
        }
    };
    let error = match s
        .api
        .command(&login.id_token, &idempotency, &order.command)
        .await
    {
        Ok(accepted) => {
            tracing::info!(outcome = "done", "a command was accepted");
            if let Err(e) = answered(&session, key).await {
                tracing::error!(error = %e, "keeping the answer failed");
                return internal();
            }
            // Trigger unload emits no event (only an arrival does), so what moved is read from the
            // fleet after it (the lead's T9); any failure here only makes the words neutral. A
            // replayed key's answer is the first unload's, which the fleet now can't describe:
            // no read, so the neutral line (review-r2's delta on 241e42a).
            let aboard_now = match &order.done {
                forms::Done::Unloaded { fleet, .. } if !again => {
                    let fleet = *fleet;
                    s.api.my_fleets(&login.id_token).await.ok().and_then(|v| {
                        v.fleets.into_iter().find_map(|f| match f {
                            FleetView::Stationed {
                                fleet_id, cargo, ..
                            } if fleet_id.0 == fleet => Some(cargo),
                            _ => None,
                        })
                    })
                }
                _ => None,
            };
            // The words name kinds from the catalog; a failed read names them by id (§10.1).
            let names = catalog(&s).await.unwrap_or_else(Catalog::empty);
            let after = order.after_success(&return_to).to_owned();
            let (text, mut more) =
                forms::done_lines_after(order.done, &accepted, aboard_now.as_ref(), &names);
            more.extend(already());
            let banner = Banner {
                text,
                code: None,
                more,
            };
            return banner_back(&session, &after, banner).await;
        }
        Err(e) => e,
    };
    let mut fill = order.fill.clone();
    if let Some(c) = catalog(&s).await {
        let yard = match &order.done {
            forms::Done::Queued(_, _, kind) => kind.clone(),
            forms::Done::Demolishing(t, _) => Some(t.clone()),
            _ => None,
        };
        fill.names = Some(Arc::new(messages::Phrases::of(&c, yard.as_ref())));
    }
    let m = messages::for_error(&error, Context::Command, &fill);
    match m.kind {
        Kind::Login => {
            tracing::info!(
                outcome = "api_unauthorized",
                "the API refused the token on a command"
            );
            if let Err(r) = end_login(&s, &session, Banner::line(forms::ORDER_NOT_SENT)).await {
                return *r;
            }
            see_other(&login_href(&return_to))
        }
        Kind::Retry {
            status,
            retry_after,
        } => {
            tracing::info!(outcome = "retry", status, "a command wasn't answered");
            let fast = fast_rules(&s).await;
            let frame = Frame {
                fast,
                login: Some(&login),
                me: None,
                nav: None,
                banner: None,
            };
            retry(
                status,
                retry_after,
                &pages::command_retry(
                    frame,
                    messages::order_retry_heading(&error),
                    &m,
                    &posted,
                    &return_to,
                ),
            )
        }
        Kind::Banner | Kind::UniverseFull => {
            tracing::info!(outcome = "refused", code = m.code, "a command was refused");
            if matches!(error, ApiError::Refused { status: 422, .. })
                && let Err(e) = answered(&session, key).await
            {
                tracing::error!(error = %e, "keeping the answer failed");
                return internal();
            }
            let banner = Banner {
                text: format!("Not done: {}", m.copy),
                code: m.code.map(str::to_owned),
                // The conflict's copy already says the form was used for another order; "this
                // is its result" would contradict it (QA's F2).
                more: if m.code == Some(ErrorCode::IdempotencyKeyConflict.as_str()) {
                    Vec::new()
                } else {
                    already()
                },
            };
            banner_back(&session, &return_to, banner).await
        }
    }
}

/// Which planet confirm page (§5.4).
#[derive(Clone, Copy)]
enum PlanetConfirm {
    CancelConstruction,
    Demolish,
    CancelBuild,
}

async fn confirm_cancel_construction(
    State(s): State<AppState>,
    session: Session,
    uri: Uri,
    Path((p, b)): Path<(String, String)>,
) -> Response {
    planet_confirm(s, session, uri, &p, &b, PlanetConfirm::CancelConstruction).await
}

async fn confirm_demolish(
    State(s): State<AppState>,
    session: Session,
    uri: Uri,
    Path((p, b)): Path<(String, String)>,
) -> Response {
    planet_confirm(s, session, uri, &p, &b, PlanetConfirm::Demolish).await
}

async fn confirm_cancel_build(
    State(s): State<AppState>,
    session: Session,
    uri: Uri,
    Path((p, n)): Path<(String, String)>,
) -> Response {
    planet_confirm(s, session, uri, &p, &n, PlanetConfirm::CancelBuild).await
}

/// A planet's confirm page: the login, then `/rules`, `/players/me` and the planet at once, so
/// the amounts are current (§5.4), then the page with its own key. A path that isn't two numbers
/// is §6.2's Not found, with no call.
#[tracing::instrument(name = "web.confirm", skip_all)]
async fn planet_confirm(
    s: AppState,
    session: Session,
    uri: Uri,
    p: &str,
    thing: &str,
    which: PlanetConfirm,
) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (Some(id), Some(thing)) = (planet_number(p), planet_number(thing)) else {
        return not_found().await;
    };
    let token = &viewer.login.id_token;
    let (rules, me, planet) = tokio::join!(
        rules(&s),
        s.api.me(token),
        s.api.planet(token, PlanetId(id))
    );
    let fill = Fill {
        planet: Some(id),
        target: None,
        names: rules
            .as_ref()
            .ok()
            .map(|c| Arc::new(messages::Phrases::of(c, None))),
    };
    let frame = frame(is_fast(rules.as_ref().ok()), &viewer, None);
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, fill.clone(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    let planet = match planet {
        Ok(p) => p,
        Err(
            e @ ApiError::Refused {
                code: ErrorCode::UnknownPlanet,
                ..
            },
        ) => {
            let m = messages::for_error(&e, Context::Page, &fill);
            return page(StatusCode::NOT_FOUND, pages::no_such_planet(frame, &m));
        }
        Err(e) => return failed(&s, &session, frame, &e, fill, &here).await,
    };
    let names = match names_or_failed(&s, &session, frame, rules, &fill, &here).await {
        Ok(n) => n,
        Err(r) => return *r,
    };
    let key = match form_key(&session).await {
        Ok(k) => k,
        Err(r) => return *r,
    };
    let markup = match which {
        PlanetConfirm::CancelConstruction => {
            pages::confirm_cancel_construction(frame, &me, &planet, &names, thing, &key)
        }
        PlanetConfirm::Demolish => {
            pages::confirm_demolish(frame, &me, &planet, &names, thing, &key)
        }
        PlanetConfirm::CancelBuild => {
            pages::confirm_cancel_build(frame, &me, &planet, &names, thing, &key)
        }
    };
    page(StatusCode::OK, markup)
}

/// Turn back's confirm page (§5.4): `/players/me/fleets` for the time flown, beside `/rules` and
/// `/players/me`, then the page with its own key.
#[tracing::instrument(name = "web.confirm", skip_all)]
async fn confirm_turn_back(
    State(s): State<AppState>,
    session: Session,
    uri: Uri,
    Path(f): Path<String>,
) -> Response {
    let here = here(&uri);
    let viewer = match begin(&s, &session, &here, None).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(f) = planet_number(&f) else {
        return not_found().await;
    };
    let token = &viewer.login.id_token;
    let (fast, me, fleets) = tokio::join!(fast_rules(&s), s.api.me(token), s.api.my_fleets(token));
    let frame = frame(fast, &viewer, None);
    let me = match me {
        Ok(me) => me,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let frame = Frame {
        me: Some(&me),
        ..frame
    };
    let fleets = match fleets {
        Ok(f) => f,
        Err(e) => return failed(&s, &session, frame, &e, Fill::default(), &here).await,
    };
    let key = match form_key(&session).await {
        Ok(k) => k,
        Err(r) => return *r,
    };
    page(
        StatusCode::OK,
        pages::confirm_turn_back(frame, &fleets, f, &key),
    )
}

/// §6.2: any other path. It reads nothing, so it has no frame.
async fn not_found() -> Response {
    page(StatusCode::NOT_FOUND, pages::not_found())
}

/// The retry page with the API's status, and its Retry-After passed on (§5.5).
fn retry(status: u16, retry_after: Option<u64>, markup: &Markup) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = page(status, markup.clone());
    if let Some(secs) = retry_after {
        response
            .headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from(secs));
    }
    response
}

/// Whether the session holds a login, expired or not; Err is the page for a store that failed.
async fn has_login(session: &Session) -> Result<bool, Box<Response>> {
    match session.get::<LoggedIn>(LOGIN_KEY).await {
        Ok(l) => Ok(l.is_some()),
        Err(e) => {
            tracing::error!(error = %e, "reading the session failed");
            Err(Box::new(internal()))
        }
    }
}

/// A logged-in visitor at `/register`, either method: a 303 to `/` with the banner, and no form
/// (phase6-ux §1.6), so a logged-in session can't half-register someone else.
async fn already_logged_in(session: &Session) -> Response {
    tracing::info!(outcome = "logged_in", "the registration page, logged in");
    banner_back(session, "/", Banner::line(pages::ALREADY_LOGGED_IN)).await
}

/// `GET /register` (phase6-ux §2): the empty form, or with `?invite=X` the invite field holding
/// X. Nothing checks the invite here (§2.3), and nothing but the field's value gets it: the
/// query string isn't logged, and the handler's span records no field. A logged-out GET leaves
/// the session as it found it.
#[tracing::instrument(name = "web.register_form", skip_all)]
async fn register_form(State(s): State<AppState>, session: Session, uri: Uri) -> Response {
    match has_login(&session).await {
        Ok(true) => return already_logged_in(&session).await,
        Ok(false) => {}
        Err(r) => return *r,
    }
    let invite = query_pairs(uri.query())
        .remove("invite")
        .unwrap_or_default();
    let fast = fast_rules(&s).await;
    let form = RegisterForm {
        invite,
        ..RegisterForm::default()
    };
    page(StatusCode::OK, pages::register(fast, &form, None))
}

/// `POST /register` (phase6-ux §1, §4): the four fields as typed (a missing one is empty; the
/// web adds no rules and trims nothing, §2.2), then one `POST /register` to the API.
/// - 201: the session's one-shot mark, and a 303 to `/`, which says the account is ready. With
///   the session store full, the mark is skipped: it's a courtesy, and the login exists.
/// - A refusal or the web's own states: the form again at §4's status, with the line, the
///   username and email kept, the invite kept except after `invalid_invite`, and never the
///   password (§4.3).
/// - Logged in: the same 303 as the GET, and nothing is sent.
///
/// No form key: see D-074. Only the outcome and the code are logged, never a field.
#[tracing::instrument(name = "web.register", skip_all)]
async fn register(State(s): State<AppState>, session: Session, body: Bytes) -> Response {
    match has_login(&session).await {
        Ok(true) => return already_logged_in(&session).await,
        Ok(false) => {}
        Err(r) => return *r,
    }
    let posted = Posted::parse(&body);
    let field = |name: &str| posted.get(name).unwrap_or_default().to_owned();
    let request = RegisterRequest {
        invite: field("invite"),
        username: field("username"),
        email: field("email"),
        password: field("password"),
    };
    let (fast, answer) = tokio::join!(fast_rules(&s), s.api.register(&request));
    match answer {
        Ok(_) => {
            tracing::info!(outcome = "registered", "a registration");
            registered(&s, &session).await;
            see_other("/")
        }
        Err(e) => {
            let m = messages::for_register(&e);
            tracing::info!(
                outcome = "refused",
                status = m.status,
                code = m.code.unwrap_or(""),
                "a registration"
            );
            let RegisterRequest {
                invite,
                username,
                email,
                ..
            } = request;
            let form = RegisterForm {
                invite: if m.keep_invite { invite } else { String::new() },
                username,
                email,
            };
            retry(
                m.status,
                m.retry_after,
                &pages::register(fast, &form, Some(&m)),
            )
        }
    }
}

/// Marks the session for `/`'s one-shot line after a registration, within the store's cap (as a
/// login attempt is): a courtesy, so a full store or a failed save only skips it.
async fn registered(s: &AppState, session: &Session) {
    let new = session.id().is_none();
    if new && !s.sessions.has_room() {
        s.sessions.refused();
        return;
    }
    let marked = async {
        session.insert(REGISTERED_KEY, true).await?;
        session.set_expiry(Some(anonymous_expiry()));
        if new {
            session.save().await?;
        }
        Ok::<_, session::SessionError>(())
    };
    match marked.await {
        Ok(()) => {
            if new {
                s.sessions.admitted();
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "keeping the registration's line failed");
            // A new session the store refused (the cap, raced): dropped, so the layer doesn't
            // save it again after the handler. An existing one keeps its other contents.
            if new && let Err(e) = session.flush().await {
                tracing::error!(error = %e, "dropping the registration's line failed");
            }
        }
    }
}

#[derive(Deserialize)]
struct LoginQuery {
    next: Option<String>,
}

/// How a login step ended, for `voidforge.web.logins` (P7.6a, D-081; R1's bar 9). Each exit of
/// [`login`] and [`callback`] names one, so the compiler holds the set closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginOutcome {
    /// `/login` sent the browser to the login provider.
    Started,
    /// `/callback` logged the browser in.
    Completed,
    /// `/callback` refused the answer, for a closed reason.
    Refused(Refusal),
    /// One of the web app's own failures (the 500 page).
    Failed,
    /// The session store was full (the 503 busy page).
    Busy,
    /// A page load found the session's login past its expiry (not an abandoned login: G5.2's
    /// expired is `started` minus `completed`).
    SessionExpired,
}

impl LoginOutcome {
    /// The `outcome` label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Completed => "completed",
            Self::Refused(_) => "refused",
            Self::Failed => "failed",
            Self::Busy => "busy",
            Self::SessionExpired => "session_expired",
        }
    }

    /// The `reason` label, for a refusal only: the closed [`Refusal`], never the provider's text.
    #[must_use]
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Refused(why) => Some(match why {
                Refusal::UnknownAttempt => "unknown_attempt",
                Refusal::Provider => "provider",
                Refusal::NoCode => "no_code",
                Refusal::Rejected => "rejected",
                Refusal::Unavailable => "unavailable",
            }),
            _ => None,
        }
    }
}

/// `voidforge.web.logins`, by `step`, `outcome` and (refused) `reason`. Abandoned logins have no
/// event of their own (a wrong password or a stopped dex never comes back): they are `started`
/// minus `completed` (G5.2).
fn count_login(step: &'static str, outcome: LoginOutcome) {
    static COUNTER: std::sync::OnceLock<voidforge_telemetry::metrics::Counter<u64>> =
        std::sync::OnceLock::new();
    let counter = COUNTER.get_or_init(|| {
        voidforge_telemetry::meter("voidforge-web")
            .u64_counter("voidforge.web.logins")
            .with_unit("{login}")
            .with_description("Login steps, by step, outcome and (refused) closed reason")
            .build()
    });
    let mut attrs = vec![
        voidforge_telemetry::KeyValue::new("step", step),
        voidforge_telemetry::KeyValue::new("outcome", outcome.label()),
    ];
    if let Some(reason) = outcome.reason() {
        attrs.push(voidforge_telemetry::KeyValue::new("reason", reason));
    }
    counter.add(1, &attrs);
}

#[tracing::instrument(name = "web.login", skip_all)]
async fn login(
    State(s): State<AppState>,
    session: Session,
    Query(q): Query<LoginQuery>,
) -> Response {
    let (outcome, response) = start_login(&s, &session, q).await;
    count_login("login", outcome);
    response
}

async fn start_login(s: &AppState, session: &Session, q: LoginQuery) -> (LoginOutcome, Response) {
    let next = q
        .next
        .as_deref()
        .and_then(local_path)
        .unwrap_or("/")
        .to_owned();
    // Read first: until tower-sessions loads the record, `id()` is the cookie's, and the load is
    // what drops an id the store doesn't hold (expired, forged). Decided before it, a stale
    // cookie past the cap skipped both checks below, and the layer's save was a bare 500 (the
    // Phase 4 gate's R1-G1).
    if let Err(e) = session.get_value(PENDING_KEY).await {
        tracing::error!(error = %e, "reading the session failed");
        return (LoginOutcome::Failed, internal());
    }
    // A new session past the store's cap is refused (R1-1), never evicting another. This check
    // is the fast path; the save below decides a race at the boundary (QA's D1).
    let new = session.id().is_none();
    if new && !s.sessions.has_room() {
        return (LoginOutcome::Busy, busy(s));
    }
    let Some(now) = oidc::unix_now() else {
        return (LoginOutcome::Failed, internal());
    };
    let (url, pending) = match s.provider.begin(next, now) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "starting a login failed");
            return (LoginOutcome::Failed, internal());
        }
    };
    if let Err(e) = session::add_pending(session, pending, now).await {
        tracing::error!(error = %e, "storing the login attempt failed");
        return (LoginOutcome::Failed, internal());
    }
    if let Err(e) = keep_expiry(session).await {
        tracing::error!(error = %e, "reading the session failed");
        return (LoginOutcome::Failed, internal());
    }
    // Saved here rather than by the layer after the handler, so a store refused at the cap
    // (another login took the last place since the check) is the busy page, not a bare 500.
    // The store checks and inserts under one lock. A 503 makes the layer skip its own save.
    if new {
        if session.save().await.is_err() {
            return (LoginOutcome::Busy, busy(s));
        }
        s.sessions.admitted();
    }
    tracing::info!(outcome = "redirected", "a login started");
    (LoginOutcome::Started, see_other(&url))
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// A refused callback, counted under its reason.
async fn refused(session: &Session, status: StatusCode, why: Refusal) -> (LoginOutcome, Response) {
    (
        LoginOutcome::Refused(why),
        refusal(session, status, why).await,
    )
}

/// A refused callback's page. It never logs anyone in, and it says whether the browser is still
/// logged in from before: a replayed callback keeps the session it found (QA's F1).
async fn refusal(session: &Session, status: StatusCode, why: Refusal) -> Response {
    tracing::warn!(outcome = "refused", reason = ?why, "a login callback was refused");
    let logged_in = matches!(session.get::<LoggedIn>(LOGIN_KEY).await, Ok(Some(_)));
    page(status, pages::refused(why, logged_in))
}

#[tracing::instrument(name = "web.callback", skip_all)]
async fn callback(
    State(s): State<AppState>,
    session: Session,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let (outcome, response) = finish_login(&s, &session, q).await;
    count_login("callback", outcome);
    response
}

async fn finish_login(
    s: &AppState,
    session: &Session,
    q: CallbackQuery,
) -> (LoginOutcome, Response) {
    let Some(now) = oidc::unix_now() else {
        return (LoginOutcome::Failed, internal());
    };
    // The attempt is taken out first, whatever else the callback says, so it can't be used
    // twice.
    let pending = match q.state.as_deref() {
        Some(state) => match session::take_pending(session, state, now).await {
            // Taking it changed the session: keep a login it already had.
            Ok(p) => match keep_expiry(session).await {
                Ok(()) => p,
                Err(e) => {
                    tracing::error!(error = %e, "reading the session failed");
                    return (LoginOutcome::Failed, internal());
                }
            },
            Err(e) => {
                tracing::error!(error = %e, "reading the session failed");
                return (LoginOutcome::Failed, internal());
            }
        },
        None => None,
    };
    if q.error.is_some() {
        return refused(session, StatusCode::BAD_REQUEST, Refusal::Provider).await;
    }
    let Some(pending) = pending else {
        return refused(session, StatusCode::BAD_REQUEST, Refusal::UnknownAttempt).await;
    };
    let Some(code) = q.code.as_deref().filter(|c| !c.is_empty()) else {
        return refused(session, StatusCode::BAD_REQUEST, Refusal::NoCode).await;
    };
    let identity = match s.provider.finish(code, &pending).await {
        Ok(i) => i,
        Err(LoginError::KeysUnavailable) => {
            return refused(
                session,
                StatusCode::SERVICE_UNAVAILABLE,
                Refusal::Unavailable,
            )
            .await;
        }
        Err(LoginError::Random) => return (LoginOutcome::Failed, internal()),
        Err(e) => {
            tracing::warn!(error = %e, "the login's answer failed a check");
            return refused(session, StatusCode::BAD_REQUEST, Refusal::Rejected).await;
        }
    };
    let Some(expiry) = login_expiry(identity.exp) else {
        return refused(session, StatusCode::BAD_REQUEST, Refusal::Rejected).await;
    };
    // A new session id at login, so an id planted before it is worthless (fixation), and a clean
    // start: `cycle_id` keeps the data, so the old form keys and login attempts are cleared
    // (P4.4, review-r2's MEDIUM: a new login starts with no form keys). Only the deliberate
    // one-shot carries over: a renewing login's banner (§5.6, §5.1), else a pending one.
    let stored = async {
        session.cycle_id().await?;
        let renewing = session.remove::<Banner>(RENEWING_KEY).await?;
        let notice = session.remove::<Banner>(NOTICE_KEY).await?;
        session.clear().await;
        if let Some(banner) = renewing.or(notice) {
            session.insert(NOTICE_KEY, banner).await?;
        }
        session.insert(LOGIN_KEY, LoggedIn::from(identity)).await
    };
    if let Err(e) = stored.await {
        tracing::error!(error = %e, "storing the login failed");
        return (LoginOutcome::Failed, internal());
    }
    session.set_expiry(Some(expiry));
    // `cycle_id` freed the old record's place, and the new id is created by this save: saved
    // here, as at `/login`, so a store that filled up in between is the busy page, not the
    // layer's bare 500 (the Phase 4 gate, R1's first inferred race). The old session is gone
    // either way: the browser is logged out, and can log in again.
    if session.save().await.is_err() {
        return (LoginOutcome::Busy, busy(s));
    }
    tracing::info!(outcome = "logged_in", "a login completed");
    (LoginOutcome::Completed, see_other(&pending.next))
}

#[tracing::instrument(name = "web.logout", skip_all)]
async fn logout(session: Session) -> Response {
    if let Err(e) = session.flush().await {
        tracing::error!(error = %e, "ending the session failed");
        return internal();
    }
    tracing::info!(outcome = "logged_out", "a logout");
    see_other("/?logged_out")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_paths_are_returned_to() {
        for good in ["/", "/planets/3", "/fleets?x=1"] {
            assert_eq!(local_path(good), Some(good));
        }
        let long = format!("/{}", "a".repeat(MAX_NEXT_BYTES));
        for bad in [
            "",
            "//evil.example",
            "/\\evil.example",
            "https://evil.example",
            "evil",
            "/a\nb",
            long.as_str(),
        ] {
            assert_eq!(local_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_login_link_carries_next() {
        assert_eq!(login_href("/"), "/login");
        assert_eq!(login_href("/fleets?x=1"), "/login?next=%2Ffleets%3Fx%3D1");
    }
}
