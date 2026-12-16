//! `POST /register` (iteration 2, P6.3; decision log D-073): an invited person creates a dex
//! login. Public: no token and no per-player limit.
//!
//! **The order** (Decision 6, the lead's ruling on the proposal). The first refusal answers:
//! 1. the body: at most [`MAX_BODY_BYTES`], JSON, exactly the four string fields
//!    (`malformed_body`, with a fixed message: serde's text can quote the password or invite);
//! 2. whether registration is open: no invite configured is `registration_closed`;
//! 3. **the invite**, compared in constant time as SHA-256 digests (so the secret's length
//!    doesn't leak), before any database read, hashing or dex call (`invalid_invite`);
//! 4. validation: username, email, password ([`validate`]);
//! 5. **the global cap**: one slot taken atomically, never refunded ([`Cap`], `rate_limited`).
//!    Everything after it (the database, bcrypt, dex) is counted; nothing before it is;
//! 6. the username's row, written *pending* with a dex user ID chosen here, so the row always has
//!    its subject ([`Usernames`]); a collision is resolved by asking dex ([`Registrar`]);
//! 7. bcrypt and dex's `CreatePassword`, under one overall bound ([`CREATE_BOUND`]);
//! 8. the row confirmed, and 201.
//!
//! **The half-done states.** The row is deleted only when dex certainly didn't create the login
//! (it said taken). Every other failure keeps it pending: a later registration that collides with
//! it asks dex whether the user exists, confirms it (the same person, by email and password,
//! gets 201), or reclaims a row older than [`GRACE`] that dex doesn't have. [`CREATE_BOUND`] is
//! well inside [`GRACE`], so a row whose registration is still in flight is never reclaimed.
//!
//! **No secrets.** Neither the password nor the invite reaches a log, a span, an error or a
//! response; nor do the email, username, subject or dex user ID reach a log (personal data,
//! D-047): the user ID is the subject's content, so log lines carry outcome labels only (R1-1).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use voidforge_api_types::error::ErrorCode;
use voidforge_api_types::register::{RegisterAccepted, RegisterRequest};
use voidforge_store::usernames::{
    Holder, Login, PgUsernames, Reserve, UsernameError, UsernameStore,
};
use zeroize::Zeroizing;

use crate::api::error::ApiError;
use crate::dex::{CreateLoginError, DexClient, LOCAL_CONNECTOR, Password, subject_for};
use crate::limit::Now;
use voidforge_telemetry::tally::Tally;

/// The largest `/register` body; a valid one is under 1 KiB.
pub const MAX_BODY_BYTES: usize = 4 * 1024;

/// The fewest bytes an invite secret may have (R1's C1): a shorter one refuses startup.
pub const MIN_INVITE_BYTES: usize = 32;

/// The most bytes an invite secret may have.
pub const MAX_INVITE_BYTES: usize = 1024;

/// How long a pending row is protected: younger, it may belong to a registration still in
/// flight; older, and dex has no such user, it is abandoned and may be reclaimed.
pub const GRACE: Duration = Duration::from_secs(60);

/// The longest the bcrypt hash plus dex's `CreatePassword` may take together, the wait for a
/// blocking thread and the connect included. Past it the outcome is unknown (`internal`, row kept).
/// Well inside [`GRACE`] (R1's probe; D-073).
pub const CREATE_BOUND: Duration = Duration::from_secs(20);

/// The longest a resolution call to dex (list or verify) may take.
pub const LOOKUP_BOUND: Duration = Duration::from_secs(10);

/// Seconds a client waits after `unavailable` when dex was down during a collision's resolution.
/// Nothing of this request's is held then. When dex is down for the request's own
/// `CreatePassword`, its row stays pending, and Retry-After is the rest of [`GRACE`] instead
/// (QA's F2; D-073).
pub const UNAVAILABLE_RETRY_AFTER_SECS: u64 = 5;

/// The default cap: registrations a minute, steady.
pub const DEFAULT_PER_MINUTE: u32 = 6;

/// The default cap's burst.
pub const DEFAULT_BURST: u32 = 3;

/// The highest `--register-per-minute`.
pub const MAX_PER_MINUTE: u32 = 60;

/// The highest `--register-burst`.
pub const MAX_BURST: u32 = 20;

/// Usernames that the pages already use as owner labels (phase4-ux §3).
pub const RESERVED_USERNAMES: [&str; 2] = ["you", "unowned"];

// --- The invite ---

/// The configured invite: only its SHA-256 digest is kept.
pub struct Invite(Zeroizing<[u8; 32]>);

/// Why a configured invite was refused at startup.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InviteError {
    /// Shorter than [`MIN_INVITE_BYTES`], empty included.
    #[error(
        "the invite secret has {0} bytes; it needs at least {MIN_INVITE_BYTES} (unset it to close registration)"
    )]
    TooShort(usize),
    /// Longer than [`MAX_INVITE_BYTES`].
    #[error("the invite secret has {0} bytes; at most {MAX_INVITE_BYTES} are accepted")]
    TooLong(usize),
    /// A byte outside printable ASCII without spaces.
    #[error("the invite secret must be printable ASCII without spaces")]
    Unprintable,
}

impl Invite {
    /// Take the configured secret.
    ///
    /// # Errors
    /// [`InviteError`] for a secret that is too short, too long or not printable ASCII.
    pub fn new(secret: &str) -> Result<Self, InviteError> {
        let n = secret.len();
        if n < MIN_INVITE_BYTES {
            return Err(InviteError::TooShort(n));
        }
        if n > MAX_INVITE_BYTES {
            return Err(InviteError::TooLong(n));
        }
        if !secret.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(InviteError::Unprintable);
        }
        Ok(Self(digest(secret)))
    }

    /// Whether `candidate` is the invite: digests compared in constant time, so neither the
    /// secret's bytes nor its length show in the timing.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        bool::from(digest(candidate).ct_eq(&*self.0))
    }
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Invite(..)")
    }
}

fn digest(s: &str) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(Sha256::digest(s.as_bytes()).into())
}

// --- Validation ---

/// A registration that passed validation. `Debug` prints none of it.
pub struct Valid {
    /// The username, trimmed.
    pub username: String,
    /// The email, trimmed.
    pub email: String,
    /// The password, as given.
    pub password: Password,
}

impl std::fmt::Debug for Valid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Valid(..)")
    }
}

/// The username, email and password, in that order; the first failure answers.
///
/// # Errors
/// `invalid_username`, `invalid_email` or `invalid_password`.
pub fn validate(username: &str, email: &str, password: String) -> Result<Valid, ErrorCode> {
    let password = Zeroizing::new(password);
    let username = username.trim_matches(|c: char| c.is_ascii_whitespace());
    if !username_ok(username) {
        return Err(ErrorCode::InvalidUsername);
    }
    let email = email.trim_matches(|c: char| c.is_ascii_whitespace());
    if !email_ok(email) {
        return Err(ErrorCode::InvalidEmail);
    }
    if !password_ok(&password) {
        return Err(ErrorCode::InvalidPassword);
    }
    let password =
        Password::new(password.as_str().to_owned()).map_err(|_| ErrorCode::InvalidPassword)?;
    Ok(Valid {
        username: username.to_owned(),
        email: email.to_owned(),
        password,
    })
}

/// 3 to 20 ASCII letters, digits, `-` and `_`, starting with a letter; not reserved (case
/// ignored).
#[must_use]
pub fn username_ok(u: &str) -> bool {
    let b = u.as_bytes();
    (3..=20).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
        && !RESERVED_USERNAMES.iter().any(|r| u.eq_ignore_ascii_case(r))
}

/// A plausible address: at most 254 bytes of printable ASCII without spaces; exactly one `@`; a
/// local part of 1 to 64 bytes; a domain of 1 to 253 bytes with at least two labels, none empty,
/// none starting or ending with `-`, and none starting with `xn--` in any case. That last one is
/// an internationalized label in punycode: a browser submits `a@exämple.com` as
/// `a@xn--exmple-cua.com`, and dex then refuses the address as the person types it at login, so
/// it is refused here like any non-ASCII address (P6.4 QA's F1; D-073).
#[must_use]
pub fn email_ok(e: &str) -> bool {
    if e.len() > 254 || !e.bytes().all(|b| b.is_ascii_graphic()) {
        return false;
    }
    let mut parts = e.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let labels: Vec<&str> = domain.split('.').collect();
    (1..=64).contains(&local.len())
        && (1..=253).contains(&domain.len())
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && !l.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
        })
}

/// At least 8 characters (Unicode scalar values), at most 72 bytes, no control characters.
#[must_use]
pub fn password_ok(p: &str) -> bool {
    p.chars().count() >= 8
        && p.len() <= crate::dex::MAX_PASSWORD_BYTES
        && !p.chars().any(char::is_control)
}

// --- The cap ---

/// One global GCRA (D-054's form, with a period in milliseconds): `per_minute` steady, `burst`
/// back to back. A refusal changes nothing.
pub struct Cap {
    period: Duration,
    tau: Duration,
    now: Now,
    state: Mutex<CapState>,
    /// The WARN when over the cap: once a minute, the last minute's count always said (P7.4,
    /// D-079).
    over: Arc<Tally>,
}

struct CapState {
    tat: Option<Instant>,
}

impl Cap {
    /// A cap of `per_minute` (at least 1) with `burst` (at least 1), on the clock `now`.
    #[must_use]
    pub fn new(per_minute: u32, burst: u32, now: Now) -> Self {
        let period = Duration::from_secs(60) / per_minute.max(1);
        Self {
            period,
            tau: period * (burst.max(1) - 1),
            now,
            state: Mutex::new(CapState { tat: None }),
            over: Tally::new(|_, count| {
                tracing::warn!(count, "registration over the global cap");
            }),
        }
    }

    /// Take one slot, or the whole seconds (at least 1) until one conforms.
    ///
    /// # Errors
    /// The Retry-After, in seconds.
    pub fn take(&self) -> Result<(), u64> {
        let now = (self.now)();
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let tat = s.tat.map_or(now, |t| t.max(now));
        let ahead = tat - now;
        if ahead <= self.tau {
            s.tat = Some(tat + self.period);
            return Ok(());
        }
        let wait = ahead - self.tau;
        let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        drop(s);
        tracing::debug!("registration over the global cap");
        Err(secs.max(1))
    }

    /// One registration refused by the cap, for its once-a-minute WARN: called by
    /// [`Registrar::count`], from the same code as the metric (P7.6a, D-081; R1's bar 5).
    pub fn refused(&self) {
        self.over.record_at("over_cap", (self.now)());
    }
}

// --- Where logins and usernames live ---

/// A boxed future, so the registrar can hold its stores as trait objects.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// dex's password users, as the registrar needs them. [`DexClient`] in `serve`; a fake in tests.
pub trait Logins: Send + Sync + 'static {
    /// Hash the password and create the user with this ID.
    fn create<'a>(
        &'a self,
        user_id: Uuid,
        email: &'a str,
        username: &'a str,
        password: &'a Password,
    ) -> BoxFuture<'a, Result<(), CreateLoginError>>;

    /// The email of the user with this ID, if dex has one.
    fn email_of(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<String>, CreateLoginError>>;

    /// Whether `password` is the password of the user with `email`.
    fn verify<'a>(
        &'a self,
        email: &'a str,
        password: &'a Password,
    ) -> BoxFuture<'a, Result<bool, CreateLoginError>>;
}

impl Logins for DexClient {
    fn create<'a>(
        &'a self,
        user_id: Uuid,
        email: &'a str,
        username: &'a str,
        password: &'a Password,
    ) -> BoxFuture<'a, Result<(), CreateLoginError>> {
        Box::pin(async move {
            self.create_login_as(user_id, email, username, password)
                .await
                .map(drop)
        })
    }

    fn email_of(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<String>, CreateLoginError>> {
        Box::pin(DexClient::email_of(self, user_id))
    }

    fn verify<'a>(
        &'a self,
        email: &'a str,
        password: &'a Password,
    ) -> BoxFuture<'a, Result<bool, CreateLoginError>> {
        Box::pin(DexClient::verify(self, email, password))
    }
}

/// The username rows, as the registrar needs them: voidforge-store's [`UsernameStore`] as a
/// trait object.
pub trait Usernames: Send + Sync + 'static {
    /// [`UsernameStore::reserve`].
    fn reserve<'a>(
        &'a self,
        login: &'a Login,
        username: &'a str,
    ) -> BoxFuture<'a, Result<Reserve, UsernameError>>;
    /// [`UsernameStore::confirm`].
    fn confirm<'a>(&'a self, login: &'a Login) -> BoxFuture<'a, Result<bool, UsernameError>>;
    /// [`UsernameStore::release`].
    fn release<'a>(
        &'a self,
        login: &'a Login,
        min_age_ms: u64,
    ) -> BoxFuture<'a, Result<bool, UsernameError>>;
}

impl<T: UsernameStore> Usernames for T {
    fn reserve<'a>(
        &'a self,
        login: &'a Login,
        username: &'a str,
    ) -> BoxFuture<'a, Result<Reserve, UsernameError>> {
        Box::pin(UsernameStore::reserve(self, login, username))
    }
    fn confirm<'a>(&'a self, login: &'a Login) -> BoxFuture<'a, Result<bool, UsernameError>> {
        Box::pin(UsernameStore::confirm(self, login))
    }
    fn release<'a>(
        &'a self,
        login: &'a Login,
        min_age_ms: u64,
    ) -> BoxFuture<'a, Result<bool, UsernameError>> {
        Box::pin(UsernameStore::release(self, login, min_age_ms))
    }
}

// --- The registrar ---

/// Everything `/register` needs.
pub struct Registrar {
    /// `None`: registration is closed.
    pub invite: Option<Invite>,
    /// The global cap.
    pub cap: Cap,
    /// dex's issuer, the first half of every row's key.
    pub issuer: String,
    /// The username rows.
    pub usernames: Arc<dyn Usernames>,
    /// dex's users.
    pub logins: Arc<dyn Logins>,
    /// [`CREATE_BOUND`] in `serve`; shorter in tests.
    pub create_bound: Duration,
    /// [`GRACE`] in `serve`; shorter in tests.
    pub grace: Duration,
    /// The WARN for wrong invites ([`refusals`]).
    pub refusals: Arc<Tally>,
}

/// The invite flood's WARN (P7.4's N1′, D-079): wrong invites only, once a minute with the count,
/// the last minute's always said. Never the invite. A user's own mistakes (a taken name, a bad
/// form) stay at debug.
#[must_use]
pub fn refusals() -> Arc<Tally> {
    Tally::new(|code, count| tracing::warn!(code, count, "registrations were refused"))
}

/// The `serve` registrar: Postgres rows and the real dex.
#[must_use]
pub fn for_serve(
    invite: Option<Invite>,
    cap: Cap,
    issuer: String,
    usernames: PgUsernames,
    dex: DexClient,
) -> Registrar {
    Registrar {
        invite,
        cap,
        issuer,
        usernames: Arc::new(usernames),
        logins: Arc::new(dex),
        create_bound: CREATE_BOUND,
        grace: GRACE,
        refusals: refusals(),
    }
}

/// The closed code a refused registration is counted under (P7.6a, D-081; R1's bar 5): its cause
/// when there is one finer than the wire's code (`dex_timeout`, `in_flight`, …), else the wire's
/// code. Every exit of `parse`, `register`, `create` and `resolve` sets one or the other.
#[must_use]
pub fn registration_code(refusal: &ApiError) -> &'static str {
    refusal.cause.unwrap_or_else(|| refusal.code.as_str())
}

/// `voidforge.register.refusals`, by `code` (N2, G5.1). Built on first use, after telemetry has
/// started.
fn refusals_counter() -> &'static voidforge_telemetry::metrics::Counter<u64> {
    static COUNTER: std::sync::OnceLock<voidforge_telemetry::metrics::Counter<u64>> =
        std::sync::OnceLock::new();
    COUNTER.get_or_init(|| {
        voidforge_telemetry::meter("voidforge-server")
            .u64_counter("voidforge.register.refusals")
            .with_unit("{registration}")
            .with_description("Registrations refused, by closed code (the cause when finer)")
            .build()
    })
}

impl Registrar {
    /// Counts one refused registration, once per request: the metric, and the WARNs that count
    /// the same events (the invite flood's and the cap's), from the one code, so they can't
    /// drift.
    pub fn count(&self, code: &'static str) {
        refusals_counter().add(1, &[voidforge_telemetry::KeyValue::new("code", code)]);
        match code {
            "invalid_invite" => self.refusals.record(code),
            "rate_limited" => self.cap.refused(),
            _ => {}
        }
    }
}

fn refuse(code: ErrorCode, message: &'static str) -> ApiError {
    tracing::debug!(code = code.as_str(), "registration refused");
    ApiError::new(code, message)
}

/// dex was down while resolving someone else's row: nothing is held for this request.
fn unavailable() -> ApiError {
    tracing::info!("registration refused: dex is unavailable");
    ApiError::new(
        ErrorCode::Unavailable,
        "the login service can't be reached to check this username's earlier registration, which may or may not have created an account; retry shortly",
    )
    .retry_after(UNAVAILABLE_RETRY_AFTER_SECS)
    .with_cause("dex_unavailable")
}

/// dex answered UNAVAILABLE to this request's own `CreatePassword`. That doesn't prove nothing was
/// committed (a keepalive timeout or a reply lost after dex's commit is UNAVAILABLE too; Phase 6
/// gate, R2), so the message says the outcome is uncertain. Its pending row holds the name until
/// the grace has passed and only then can be reclaimed, so the honest wait is the rest of it; a
/// retry with the same details resolves the row (201 if dex has the login).
fn unavailable_held(left: Duration) -> ApiError {
    tracing::info!("registration refused: dex is unavailable; the username stays held");
    ApiError::new(
        ErrorCode::Unavailable,
        "the login service didn't confirm the login, so it may or may not have been created; the username stays held until Retry-After has passed, and a retry with the same details answers 201 if it was created",
    )
    .retry_after(whole_secs(left))
    .with_cause("dex_unavailable")
}

/// Seconds, rounded up, at least 1.
fn whole_secs(d: Duration) -> u64 {
    (d.as_secs() + u64::from(d.subsec_nanos() > 0)).max(1)
}

/// 500 with the failure logged once (P7.4's D9, D-079): a closed `outcome`, and an `error` that
/// never holds a secret, personal data or dex's own text.
fn internal(outcome: &'static str, error: &'static str) -> ApiError {
    tracing::error!(outcome, error, "registration failed");
    ApiError::new(
        ErrorCode::Internal,
        "something failed, possibly after the login was created; try logging in first",
    )
    .with_cause(outcome)
}

fn store_failed(e: &UsernameError) -> ApiError {
    tracing::error!(outcome = "usernames_database", error = %e, "registration failed");
    ApiError::new(
        ErrorCode::Internal,
        "something failed, possibly after the login was created; try logging in first",
    )
    .with_cause("usernames_database")
}

/// How a collision with an existing row ended.
enum Resolved {
    /// The row was reclaimed: reserve again.
    Retry,
    /// The answer.
    Answer(Result<RegisterAccepted, ApiError>),
}

impl Registrar {
    /// Steps 2 to 8 of the module's order, for a parsed request.
    ///
    /// # Errors
    /// The refusal to answer.
    pub async fn register(&self, request: RegisterRequest) -> Result<RegisterAccepted, ApiError> {
        let RegisterRequest {
            invite,
            username,
            email,
            password,
        } = request;
        let invite = Zeroizing::new(invite);
        let password = Zeroizing::new(password);
        let Some(configured) = &self.invite else {
            return Err(refuse(
                ErrorCode::RegistrationClosed,
                "registration is closed on this server",
            ));
        };
        if !configured.matches(&invite) {
            return Err(refuse(ErrorCode::InvalidInvite, "the invite doesn't match"));
        }
        let valid = validate(&username, &email, password.as_str().to_owned()).map_err(|code| {
            refuse(
                code,
                match code {
                    ErrorCode::InvalidUsername => {
                        "the username must be 3 to 20 ASCII letters, digits, - or _, starting with a letter, and not reserved"
                    }
                    ErrorCode::InvalidEmail => "the email address isn't one the API accepts",
                    _ => {
                        "the password must have at least 8 characters, at most 72 bytes, and no control characters"
                    }
                },
            )
        })?;
        drop(password);
        if let Err(secs) = self.cap.take() {
            return Err(ApiError::new(
                ErrorCode::RateLimited,
                "too many registrations right now; nothing was created",
            )
            .retry_after(secs));
        }
        let user_id = Uuid::now_v7();
        let login = Login {
            issuer: self.issuer.clone(),
            subject: subject_for(&user_id.to_string(), LOCAL_CONNECTOR),
            dex_user_id: user_id.to_string(),
        };
        // At most two reservations: a reclaimed row is retried once.
        for attempt in 0..2 {
            match self.usernames.reserve(&login, &valid.username).await {
                Err(e) => return Err(store_failed(&e)),
                Ok(Reserve::Reserved) => {
                    // Taken after the database wrote reserved_at, so the grace measured from
                    // here never ends before the database's (F2).
                    let reserved = tokio::time::Instant::now();
                    return self.create(&login, user_id, &valid, reserved).await;
                }
                Ok(Reserve::Held(holder)) => {
                    if attempt == 1 {
                        break;
                    }
                    match self.resolve(holder, &valid).await {
                        Resolved::Retry => {}
                        Resolved::Answer(a) => return a,
                    }
                }
            }
        }
        Err(refuse(ErrorCode::UsernameTaken, "that username is taken"))
    }

    /// Steps 7 and 8, with the row written.
    async fn create(
        &self,
        login: &Login,
        user_id: Uuid,
        valid: &Valid,
        reserved: tokio::time::Instant,
    ) -> Result<RegisterAccepted, ApiError> {
        let created = tokio::time::timeout(
            self.create_bound,
            self.logins
                .create(user_id, &valid.email, &valid.username, &valid.password),
        )
        .await;
        match created {
            Ok(Ok(())) => match self.usernames.confirm(login).await {
                Ok(true) => {
                    tracing::info!(outcome = "created", "registration created a login");
                    Ok(RegisterAccepted {
                        username: valid.username.clone(),
                    })
                }
                // Confirm is idempotent for the row's own login, so a collider that confirmed it
                // first is fine (QA's F1). False means the row is gone, and only a reclaim deletes
                // a pending row, only after GRACE, well past CREATE_BOUND: unreachable unless the
                // bounds are broken.
                Ok(false) => Err(internal(
                    "pending_row_gone",
                    "the pending row was gone when dex confirmed",
                )),
                Err(e) => Err(store_failed(&e)),
            },
            Ok(Err(CreateLoginError::Taken)) => {
                // dex certainly didn't create this user ID: the row goes. If the delete fails,
                // the row is reclaimed after GRACE (dex has no such user).
                if let Err(e) = self.usernames.release(login, 0).await {
                    tracing::warn!(error = %e, "a refused registration's row stays pending");
                }
                Err(refuse(
                    ErrorCode::EmailTaken,
                    "that email address already has a login",
                ))
            }
            Ok(Err(CreateLoginError::Unavailable)) => Err(unavailable_held(
                self.grace.saturating_sub(reserved.elapsed()),
            )),
            Ok(Err(CreateLoginError::NoAnswer)) => {
                Err(internal("dex_timeout", "dex did not answer in time"))
            }
            // serve's own hashing counts against this bound too, so it isn't blamed on dex (R1's
            // item 5).
            Err(_) => Err(internal(
                "create_timeout",
                "hashing and dex took longer than the bound",
            )),
            Ok(Err(CreateLoginError::TooLong)) => Err(internal(
                "dex_refused_valid",
                "dex refused a password validation passed",
            )),
            // tonic's fixed text for the gRPC code ("Unknown error"), never dex's message.
            Ok(Err(CreateLoginError::Other(code))) => Err(internal("dex_unknown", code)),
        }
    }

    /// A row already holds the username (case ignored).
    async fn resolve(&self, holder: Holder, valid: &Valid) -> Resolved {
        if holder.confirmed {
            return Resolved::Answer(Err(refuse(
                ErrorCode::UsernameTaken,
                "that username is taken",
            )));
        }
        let Ok(user_id) = Uuid::parse_str(&holder.login.dex_user_id) else {
            return Resolved::Answer(Err(internal(
                "bad_dex_id",
                "a stored dex user ID isn't a UUID",
            )));
        };
        let found = match tokio::time::timeout(LOOKUP_BOUND, self.logins.email_of(user_id)).await {
            Ok(Ok(found)) => found,
            Ok(Err(_)) | Err(_) => return Resolved::Answer(Err(unavailable())),
        };
        match found {
            Some(email) => {
                // dex has the login: the row is real. Is it this person's own half-done one?
                let mine = email == valid.email.to_ascii_lowercase()
                    && match tokio::time::timeout(
                        LOOKUP_BOUND,
                        self.logins.verify(&email, &valid.password),
                    )
                    .await
                    {
                        Ok(Ok(verified)) => verified,
                        Ok(Err(_)) | Err(_) => return Resolved::Answer(Err(unavailable())),
                    };
                if let Err(e) = self.usernames.confirm(&holder.login).await {
                    return Resolved::Answer(Err(store_failed(&e)));
                }
                Resolved::Answer(if mine {
                    tracing::info!("registration resumed a half-done login");
                    Ok(RegisterAccepted {
                        username: holder.username,
                    })
                } else {
                    Err(refuse(ErrorCode::UsernameTaken, "that username is taken"))
                })
            }
            None if Duration::from_millis(holder.age_ms) >= self.grace => {
                let grace_ms = u64::try_from(self.grace.as_millis()).unwrap_or(u64::MAX);
                match self.usernames.release(&holder.login, grace_ms).await {
                    Ok(released) => {
                        if released {
                            tracing::info!("reclaimed an abandoned username");
                        }
                        Resolved::Retry
                    }
                    Err(e) => Resolved::Answer(Err(store_failed(&e))),
                }
            }
            None => {
                let left = self
                    .grace
                    .saturating_sub(Duration::from_millis(holder.age_ms));
                tracing::info!(
                    "registration refused: the username's registration may be in flight"
                );
                Resolved::Answer(Err(ApiError::new(
                    ErrorCode::Unavailable,
                    "that username's registration may still be in progress; retry after Retry-After",
                )
                .retry_after(whole_secs(left))
                .with_cause("in_flight")))
            }
        }
    }
}

/// The route's method router, its body limit included: the API's route table and the tests
/// mount exactly this.
pub fn method_router<S>() -> axum::routing::MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<Registrar>: axum::extract::FromRef<S>,
{
    axum::routing::post(handler).layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES))
}

/// `POST /register`: step 1 here, the rest in [`Registrar::register`]. 201 on success.
pub async fn handler(
    State(registrar): State<Arc<Registrar>>,
    headers: HeaderMap,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let result = match parse(&headers, body) {
        Err(e) => Err(e),
        Ok(request) => registrar.register(request).await,
    };
    match result {
        Ok(accepted) => (StatusCode::CREATED, axum::Json(accepted)).into_response(),
        Err(e) => {
            registrar.count(registration_code(&e));
            e.into_response()
        }
    }
}

/// The body, or 400 `malformed_body` with a fixed message: neither serde's nor axum's text,
/// which can quote what was sent.
fn parse(
    headers: &HeaderMap,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<RegisterRequest, ApiError> {
    let malformed = || {
        refuse(
            ErrorCode::MalformedBody,
            "the body isn't a registration: a JSON object of invite, username, email and password, as strings",
        )
    };
    let json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(malformed());
    }
    let body = body.map_err(|_| malformed())?;
    serde_json::from_slice(&body).map_err(|_| malformed())
}

#[cfg(test)]
mod code_tests {
    use super::*;

    /// P7.6a (D-081; R1's bar 5): the exits the integration test can't stage map to their own
    /// codes, and the wire's code is unchanged.
    #[test]
    fn the_unstaged_exits_map_to_their_codes() {
        for (refusal, code) in [
            (internal("dex_refused_valid", "x"), "dex_refused_valid"),
            (internal("pending_row_gone", "x"), "pending_row_gone"),
            (internal("bad_dex_id", "x"), "bad_dex_id"),
            (store_failed(&UsernameError::Vanished), "usernames_database"),
            (unavailable_held(Duration::from_secs(3)), "dex_unavailable"),
            (refuse(ErrorCode::UsernameTaken, "x"), "username_taken"),
        ] {
            assert_eq!(registration_code(&refusal), code);
            if refusal.code == ErrorCode::Internal {
                assert_eq!(refusal.code.as_str(), "internal", "the wire is unchanged");
            }
        }
    }
}

#[cfg(test)]
mod email_tests {
    use super::email_ok;

    /// P6.4 QA's F1: a punycode label anywhere in the domain, in any case, is refused; `xn--`
    /// elsewhere, or a label merely containing it, is not.
    #[test]
    fn a_punycode_label_anywhere_in_the_domain_is_refused() {
        for refused in [
            "qa@xn--exmple-cua.com",
            "qa@XN--exmple-cua.com",
            "qa@Xn--exmple-cua.com",
            "qa@mail.xn--exmple-cua.com",
            "qa@example.xn--p1ai",
            "qa@a.b.xn--c.d",
        ] {
            assert!(!email_ok(refused), "{refused}");
        }
        for accepted in [
            "xn--qa@example.com",
            "qa@axn--b.com",
            "qa@xn-a.com",
            "qa@xn.com",
            "qa@example.com",
        ] {
            assert!(email_ok(accepted), "{accepted}");
        }
    }
}
