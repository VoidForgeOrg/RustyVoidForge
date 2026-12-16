//! The append-only log: typed records, the store interface, an in-memory store for tests and the
//! Postgres store (Architectural Design, Persistence; decision log D-034, D-036).
//!
//! Records are typed, never `serde_json::Value`: a `PlayerId` is a `u128`, which a `Value`
//! cannot hold exactly. The Postgres store writes the JSON columns as text and reads them back
//! as text into the types, and jsonb keeps big integers exactly.
//!
//! The JSON forms (D-034: JSON values, never SQL NULL):
//! - `payload`: the command's serde JSON, or `null` for a record without one;
//! - `outcome`: `{"result":"accepted","own_events":n}` (the record's last n events are the
//!   command's own; D-037), `{"result":"rejected","reason":"<code>"}` (the reason
//!   is [`Rejection::code`], D-029), or `null`;
//! - `events`: a JSON array of domain events.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tracing::Instrument as _;
use voidforge_core::command::{Command, Rejection};
use voidforge_core::state::{DomainEvent, PlayerId};

use crate::fence::{WriteFence, Writing};
use crate::pool::{self, AsDatabaseError, Pool, PoolName, statement, traced};
use crate::snapshot::EngineBuild;
use crate::timing::{Observe, Operation, Wait};

/// What a record is (the `kind` column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    /// A player's command, applied at the record's time.
    Command,
    /// Events that came due with no command.
    Advance,
    /// A rules table switch (not written yet).
    RulesChange,
    /// A system record (not written yet).
    System,
}

impl RecordKind {
    /// The `kind` column's value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Advance => "advance",
            Self::RulesChange => "rules_change",
            Self::System => "system",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "command" => Self::Command,
            "advance" => Self::Advance,
            "rules_change" => Self::RulesChange,
            "system" => Self::System,
            _ => return None,
        })
    }
}

/// The `payload` column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    /// JSON `null`: an advance.
    Empty,
    /// The command.
    Command(Command),
}

/// The `outcome` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// JSON `null`: an advance.
    Empty,
    /// The command was accepted. The record's last `own_events` events are the command's own;
    /// the ones before them came due in the apply's advance (D-036, D-037).
    Accepted {
        /// How many of the record's events, at its end, the command produced.
        own_events: u32,
    },
    /// The command was rejected with this reason.
    Rejected(Rejection),
}

/// The outcome's JSON object.
#[derive(Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
enum OutcomeJson {
    Accepted { own_events: u32 },
    Rejected { reason: Rejection },
}

/// A client's idempotency key: 1 to 128 bytes of printable ASCII without spaces (D-037). Keys
/// are per player: two players may use the same key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdempotencyKey(String);

/// The longest idempotency key, in bytes.
pub const IDEMPOTENCY_KEY_MAX: usize = 128;

/// A key that is empty, too long, or not printable ASCII without spaces.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an idempotency key is 1 to {IDEMPOTENCY_KEY_MAX} bytes of printable ASCII without spaces")]
pub struct InvalidKey;

impl IdempotencyKey {
    /// A key.
    ///
    /// # Errors
    /// [`InvalidKey`] if it is empty, longer than [`IDEMPOTENCY_KEY_MAX`] bytes, or holds
    /// anything but printable ASCII without spaces.
    pub fn new(key: impl Into<String>) -> Result<Self, InvalidKey> {
        let key = key.into();
        let valid = !key.is_empty()
            && key.len() <= IDEMPOTENCY_KEY_MAX
            && key.bytes().all(|b| b.is_ascii_graphic());
        if valid {
            Ok(Self(key))
        } else {
            Err(InvalidKey)
        }
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One `log_records` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    /// Gap-free order, from 1.
    pub seq: i64,
    /// What it is.
    pub kind: RecordKind,
    /// The stamped time t, in game milliseconds.
    pub game_time: i64,
    /// When it was written, Unix milliseconds; audit only.
    pub wall_time_ms: i64,
    /// The issuing player.
    pub player: Option<PlayerId>,
    /// The client's key, unique per player.
    pub idempotency_key: Option<IdempotencyKey>,
    /// The command, if any.
    pub payload: Payload,
    /// Its outcome, if any.
    pub outcome: Outcome,
    /// The domain events the step produced, in order.
    pub events: Vec<DomainEvent>,
    /// The rules in force at t.
    pub rules_version: u32,
    /// The build that wrote it.
    pub engine_build: EngineBuild,
}

/// One `snapshots` row (D-035's column mapping): `payload` is the whole snapshot envelope, and
/// the other columns repeat its header, which recovery cross-checks (D-038).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRow {
    /// The last log record included; 0 before any.
    pub seq: i64,
    /// The header's game time.
    pub game_time: i64,
    /// The header's rules version.
    pub rules_version: u32,
    /// The header's engine build.
    pub engine_build: String,
    /// The header's state hash.
    pub state_hash: Vec<u8>,
    /// The whole snapshot: magic, header and World.
    pub payload: Vec<u8>,
}

impl SnapshotRow {
    /// The row for `snapshot`, taken after record `seq`.
    #[must_use]
    pub fn new(seq: i64, snapshot: &crate::snapshot::Snapshot) -> Self {
        Self {
            seq,
            game_time: snapshot.header.game_time_ms,
            rules_version: snapshot.header.rules_version,
            engine_build: snapshot.header.engine_build.clone(),
            state_hash: snapshot.header.state_hash.to_vec(),
            payload: snapshot.bytes.clone(),
        }
    }
}

/// A snapshot row without its payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotMeta {
    /// The last log record included; 0 before any.
    pub seq: i64,
    /// The header's game time.
    pub game_time: i64,
    /// The header's rules version.
    pub rules_version: u32,
    /// The header's engine build.
    pub engine_build: String,
    /// The header's state hash.
    pub state_hash: Vec<u8>,
}

impl SnapshotRow {
    /// The row's columns without the payload.
    #[must_use]
    pub fn meta(&self) -> SnapshotMeta {
        SnapshotMeta {
            seq: self.seq,
            game_time: self.game_time,
            rules_version: self.rules_version,
            engine_build: self.engine_build.clone(),
            state_hash: self.state_hash.clone(),
        }
    }
}

/// Why the log could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The database refused or failed.
    #[error("database: {}", crate::checked::Checked(.0))]
    Database(#[from] sqlx::Error),
    /// A value does not fit its column (for example a rules version above `i32::MAX`).
    #[error("record {seq}: {what}")]
    Unrepresentable {
        /// The record.
        seq: i64,
        /// What does not fit.
        what: String,
    },
    /// A stored row is not a valid record. Its text names the record and the field, never what
    /// the row holds: a damaged or planted row can hold any text, an email or a secret included,
    /// and this error reaches serve's exit line and telemetry (the Phase 7 gate, R2's HIGH;
    /// D-086). What the value said is in `detail`, for a local terminal only.
    #[error("stored record {seq} is invalid: {field}")]
    Corrupt {
        /// The record (0 for a line that is not a record at all).
        seq: i64,
        /// Which part of it.
        field: CorruptField,
        /// What was wrong, quoting the stored value: [`CorruptDetail::reveal`] only.
        detail: CorruptDetail,
    },
    /// A write through a read-only source ([`ReadSnapshot`], P7.6e): never attempted on purpose.
    #[error("read-only log: {0} refused")]
    ReadOnly(&'static str),
    /// The in-memory store refused, as a database would (a duplicate seq), or a test injected a
    /// failure.
    #[error("in-memory log: {0}")]
    Memory(String),
    /// The write fence is closed: the universe's lock was lost, so this write was refused or
    /// rolled back (P7.3, D-078). Not a database fault.
    #[error(transparent)]
    Fenced(#[from] crate::fence::Fenced),
}

/// The part of a stored record, or of a snapshot row, that did not decode: a closed set, so it is
/// safe for any telemetry (D-086).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorruptField {
    /// The line itself (a record line that is not JSON of a record).
    Line,
    /// `kind`.
    Kind,
    /// `player_id`.
    Player,
    /// `idempotency_key`.
    IdempotencyKey,
    /// `payload`.
    Payload,
    /// `outcome`.
    Outcome,
    /// `events`.
    Events,
    /// `rules_version`.
    RulesVersion,
    /// `engine_build`.
    EngineBuild,
    /// A snapshot row's `rules_version`.
    SnapshotRulesVersion,
    /// A keyed record without the player or command a key needs (the host's key index).
    KeyedRecord,
}

impl CorruptField {
    /// The field's fixed name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Line => "the record line",
            Self::Kind => "kind",
            Self::Player => "player_id",
            Self::IdempotencyKey => "idempotency_key",
            Self::Payload => "payload",
            Self::Outcome => "outcome",
            Self::Events => "events",
            Self::RulesVersion => "rules_version",
            Self::EngineBuild => "engine_build",
            Self::SnapshotRulesVersion => "the snapshot's rules_version",
            Self::KeyedRecord => "a keyed record without its player or command",
        }
    }
}

impl std::fmt::Display for CorruptField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a corrupt row's value was, in the words of its parser: it quotes stored text. It has no
/// `Display`, and its `Debug` withholds it, so neither `{e}` nor `{e:?}` of a [`LogError`] can
/// carry it into a log line. Only an offline, local surface reads it, through
/// [`CorruptDetail::reveal`]: `voidforge-replay`'s own output (D-086).
#[derive(Clone, PartialEq, Eq)]
pub struct CorruptDetail(String);

impl CorruptDetail {
    /// Wraps a parser's message.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The message, quoting the stored value. For a local terminal only, never telemetry.
    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for CorruptDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CorruptDetail(withheld)")
    }
}

impl LogError {
    /// A corrupt row: `field` of record `seq`, with the parser's message kept apart.
    #[must_use]
    pub fn corrupt(seq: i64, field: CorruptField, detail: impl Into<String>) -> Self {
        Self::Corrupt {
            seq,
            field,
            detail: CorruptDetail::new(detail),
        }
    }

    /// The error's text with a corrupt row's detail: for `voidforge-replay`'s own output only,
    /// never telemetry. Any other error's text, unchanged.
    #[must_use]
    pub fn local_text(&self) -> String {
        match self {
            Self::Corrupt { detail, .. } => format!("{self} ({})", detail.reveal()),
            other => other.to_string(),
        }
    }
}

impl AsDatabaseError for LogError {
    fn database_error(&self) -> Option<&sqlx::Error> {
        match self {
            Self::Database(e) => Some(e),
            _ => None,
        }
    }
}

/// A durable, append-only log. `append` returns only once every record is durable, and appends
/// all of them or none.
pub trait LogStore: Send + 'static {
    /// The last record's seq and game time, or `None` for an empty log.
    fn last(&mut self) -> impl Future<Output = Result<Option<(i64, i64)>, LogError>> + Send;
    /// Appends `records` durably, all or none.
    fn append(
        &mut self,
        records: &[LogRecord],
    ) -> impl Future<Output = Result<(), LogError>> + Send;
    /// Every record, in seq order.
    fn records(&mut self) -> impl Future<Output = Result<Vec<LogRecord>, LogError>> + Send;
    /// The records holding any of these (player, key) pairs, in seq order.
    fn find_keys(
        &mut self,
        keys: &[(PlayerId, IdempotencyKey)],
    ) -> impl Future<Output = Result<Vec<LogRecord>, LogError>> + Send;
    /// The records with a key at or after game time `since`, in seq order.
    fn keyed_since(
        &mut self,
        since: i64,
    ) -> impl Future<Output = Result<Vec<LogRecord>, LogError>> + Send;
    /// The records after `seq`, in seq order.
    fn records_after(
        &mut self,
        seq: i64,
    ) -> impl Future<Output = Result<Vec<LogRecord>, LogError>> + Send;
    /// The records after `after` up to and including `upto`, in seq order (P7.6e, D-085): a
    /// verification of one interval reads only it. The default filters [`LogStore::records_after`];
    /// the Postgres stores bound it in SQL.
    fn records_between(
        &mut self,
        after: i64,
        upto: i64,
    ) -> impl Future<Output = Result<Vec<LogRecord>, LogError>> + Send {
        async move {
            Ok(self
                .records_after(after)
                .await?
                .into_iter()
                .filter(|r| r.seq <= upto)
                .collect())
        }
    }
    /// Writes a snapshot row durably.
    fn write_snapshot(
        &mut self,
        row: &SnapshotRow,
    ) -> impl Future<Output = Result<(), LogError>> + Send;
    /// The newest snapshot (highest seq), of `build` if given, of any build otherwise.
    fn latest_snapshot(
        &mut self,
        build: Option<&str>,
    ) -> impl Future<Output = Result<Option<SnapshotRow>, LogError>> + Send;
    /// Every snapshot's columns except the payload, in seq order: the replay tool's checkpoints
    /// and inventory (D-041).
    fn snapshot_index(
        &mut self,
    ) -> impl Future<Output = Result<Vec<SnapshotMeta>, LogError>> + Send;
    /// The snapshot taken after record `seq`, if there is one.
    fn snapshot_at(
        &mut self,
        seq: i64,
    ) -> impl Future<Output = Result<Option<SnapshotRow>, LogError>> + Send;
}

// --- JSON and UUID forms ---

fn payload_json(p: &Payload) -> Result<String, serde_json::Error> {
    match p {
        Payload::Empty => Ok("null".to_owned()),
        Payload::Command(c) => serde_json::to_string(c),
    }
}

fn outcome_json(o: Outcome) -> Result<String, serde_json::Error> {
    match o {
        Outcome::Empty => Ok("null".to_owned()),
        Outcome::Accepted { own_events } => {
            serde_json::to_string(&OutcomeJson::Accepted { own_events })
        }
        Outcome::Rejected(reason) => serde_json::to_string(&OutcomeJson::Rejected { reason }),
    }
}

/// Events in their log JSON form, for reports (never fails: an unrepresentable value is shown
/// as an error string).
pub(crate) fn events_json(events: &[DomainEvent]) -> String {
    serde_json::to_string(events).unwrap_or_else(|e| format!("<{e}>"))
}

/// An outcome in its log JSON form, for reports.
pub(crate) fn outcome_text(o: Outcome) -> String {
    outcome_json(o).unwrap_or_else(|e| format!("<{e}>"))
}

fn parse_payload(s: &str) -> Result<Payload, serde_json::Error> {
    Ok(match serde_json::from_str::<Option<Command>>(s)? {
        None => Payload::Empty,
        Some(c) => Payload::Command(c),
    })
}

fn parse_outcome(s: &str) -> Result<Outcome, serde_json::Error> {
    Ok(match serde_json::from_str::<Option<OutcomeJson>>(s)? {
        None => Outcome::Empty,
        Some(OutcomeJson::Accepted { own_events }) => Outcome::Accepted { own_events },
        Some(OutcomeJson::Rejected { reason }) => Outcome::Rejected(reason),
    })
}

/// A player ID as a UUID string, hyphenated lowercase hex.
#[must_use]
pub fn player_uuid(p: PlayerId) -> String {
    let h = format!("{:032x}", p.0);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub(crate) fn parse_player_uuid(s: &str) -> Option<PlayerId> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    (hex.len() == 32)
        .then(|| u128::from_str_radix(&hex, 16).ok())
        .flatten()
        .map(PlayerId)
}

/// The JSON text of a record's columns, as the Postgres store writes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordJson {
    /// `payload`.
    pub payload: String,
    /// `outcome`.
    pub outcome: String,
    /// `events`.
    pub events: String,
}

impl LogRecord {
    /// The record's JSON columns.
    ///
    /// # Errors
    /// [`LogError::Unrepresentable`] if serde_json refuses a value (not expected).
    pub fn json(&self) -> Result<RecordJson, LogError> {
        let bad = |e: serde_json::Error| LogError::Unrepresentable {
            seq: self.seq,
            what: e.to_string(),
        };
        Ok(RecordJson {
            payload: payload_json(&self.payload).map_err(bad)?,
            outcome: outcome_json(self.outcome).map_err(bad)?,
            events: serde_json::to_string(&self.events).map_err(bad)?,
        })
    }
}

/// A record as one line of JSON, the golden files' form (P2.6; decision log D-040): the columns
/// by name, with `payload`, `outcome` and `events` as JSON values in their documented forms, not
/// as strings.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LineJson {
    seq: i64,
    kind: String,
    game_time: i64,
    wall_time_ms: i64,
    player_id: Option<String>,
    idempotency_key: Option<String>,
    payload: Option<Command>,
    outcome: Option<OutcomeJson>,
    events: Vec<DomainEvent>,
    rules_version: u32,
    engine_build: String,
}

impl LogRecord {
    /// The record as one line of JSON (no newline): every column by name, the JSON columns as
    /// values in their documented forms. [`LogRecord::from_line`] reads it back exactly.
    ///
    /// # Errors
    /// [`LogError::Unrepresentable`] if serde_json refuses a value (not expected).
    pub fn to_line(&self) -> Result<String, LogError> {
        let line = LineJson {
            seq: self.seq,
            kind: self.kind.as_str().to_owned(),
            game_time: self.game_time,
            wall_time_ms: self.wall_time_ms,
            player_id: self.player.map(player_uuid),
            idempotency_key: self.idempotency_key.as_ref().map(|k| k.as_str().to_owned()),
            payload: match &self.payload {
                Payload::Empty => None,
                Payload::Command(c) => Some(c.clone()),
            },
            outcome: match self.outcome {
                Outcome::Empty => None,
                Outcome::Accepted { own_events } => Some(OutcomeJson::Accepted { own_events }),
                Outcome::Rejected(reason) => Some(OutcomeJson::Rejected { reason }),
            },
            events: self.events.clone(),
            rules_version: self.rules_version,
            engine_build: self.engine_build.as_str().to_owned(),
        };
        serde_json::to_string(&line).map_err(|e| LogError::Unrepresentable {
            seq: self.seq,
            what: e.to_string(),
        })
    }

    /// Reads a record written by [`LogRecord::to_line`], with the same checks as a Postgres row.
    ///
    /// # Errors
    /// [`LogError::Corrupt`] if the line is not a valid record (seq 0 when unreadable).
    pub fn from_line(line: &str) -> Result<Self, LogError> {
        let l: LineJson = serde_json::from_str(line)
            .map_err(|e| LogError::corrupt(0, CorruptField::Line, e.to_string()))?;
        let seq = l.seq;
        let corrupt = |field, detail: String| LogError::corrupt(seq, field, detail);
        Ok(Self {
            seq,
            kind: RecordKind::parse(&l.kind)
                .ok_or_else(|| corrupt(CorruptField::Kind, format!("kind {:?}", l.kind)))?,
            game_time: l.game_time,
            wall_time_ms: l.wall_time_ms,
            player: match l.player_id {
                None => None,
                Some(p) => Some(
                    parse_player_uuid(&p)
                        .ok_or_else(|| corrupt(CorruptField::Player, format!("player id {p:?}")))?,
                ),
            },
            idempotency_key: match l.idempotency_key {
                None => None,
                Some(k) => Some(IdempotencyKey::new(k).map_err(|e| {
                    corrupt(
                        CorruptField::IdempotencyKey,
                        format!("idempotency key: {e}"),
                    )
                })?),
            },
            payload: l.payload.map_or(Payload::Empty, Payload::Command),
            outcome: match l.outcome {
                None => Outcome::Empty,
                Some(OutcomeJson::Accepted { own_events }) => Outcome::Accepted { own_events },
                Some(OutcomeJson::Rejected { reason }) => Outcome::Rejected(reason),
            },
            events: l.events,
            rules_version: l.rules_version,
            engine_build: EngineBuild::new(l.engine_build)
                .map_err(|e| corrupt(CorruptField::EngineBuild, format!("engine build: {e}")))?,
        })
    }
}

// --- The in-memory store ---

#[derive(Debug, Default)]
struct MemoryInner {
    records: Vec<LogRecord>,
    fail_appends: bool,
    appends: u64,
    lookups: u64,
    snapshots: Vec<SnapshotRow>,
    fail_snapshots: bool,
}

/// An in-memory log for tests. Clones share one log, so a test keeps a clone to read records and
/// inject failures while the host owns another.
#[derive(Debug, Clone, Default)]
pub struct MemoryLog(Arc<Mutex<MemoryInner>>);

impl MemoryLog {
    /// An empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes every later snapshot write fail (true) or succeed again (false).
    pub fn fail_snapshots(&self, fail: bool) {
        self.lock().fail_snapshots = fail;
    }

    /// The snapshot rows written so far, in write order.
    #[must_use]
    pub fn snapshot_rows(&self) -> Vec<SnapshotRow> {
        self.lock().snapshots.clone()
    }

    /// Replaces a stored record (tests: a tampered log).
    pub fn tamper(&self, record: LogRecord) {
        let mut inner = self.lock();
        if let Some(r) = inner.records.iter_mut().find(|r| r.seq == record.seq) {
            *r = record;
        }
    }

    /// Makes every later append fail (true) or succeed again (false).
    pub fn fail_appends(&self, fail: bool) {
        self.lock().fail_appends = fail;
    }

    /// The records so far.
    #[must_use]
    pub fn snapshot(&self) -> Vec<LogRecord> {
        self.lock().records.clone()
    }

    /// How many key lookups (`find_keys`) were made.
    #[must_use]
    pub fn lookups(&self) -> u64 {
        self.lock().lookups
    }

    /// How many appends succeeded (one per durable write: group commit puts several records in
    /// one).
    #[must_use]
    pub fn appends(&self) -> u64 {
        self.lock().appends
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryInner> {
        // A poisoned lock means a test panicked while holding it; keep the data readable.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl LogStore for MemoryLog {
    async fn last(&mut self) -> Result<Option<(i64, i64)>, LogError> {
        Ok(self.lock().records.last().map(|r| (r.seq, r.game_time)))
    }

    async fn append(&mut self, records: &[LogRecord]) -> Result<(), LogError> {
        let mut inner = self.lock();
        if inner.fail_appends {
            return Err(LogError::Memory("injected append failure".to_owned()));
        }
        // The same refusals the table's constraints make, all or none.
        for (i, r) in records.iter().enumerate() {
            let duplicate = inner
                .records
                .iter()
                .chain(&records[..i])
                .any(|o| o.seq == r.seq);
            if duplicate || r.seq < 1 {
                return Err(LogError::Memory(format!("seq {} refused", r.seq)));
            }
            // UNIQUE (player_id, idempotency_key), as the table refuses it (D-034).
            if let (Some(player), Some(key)) = (r.player, &r.idempotency_key) {
                let reused =
                    inner.records.iter().chain(&records[..i]).any(|o| {
                        o.player == Some(player) && o.idempotency_key.as_ref() == Some(key)
                    });
                if reused {
                    return Err(LogError::Memory(format!(
                        "seq {}: the player's key {:?} is already logged",
                        r.seq,
                        key.as_str()
                    )));
                }
            }
            i32::try_from(r.rules_version).map_err(|_| LogError::Unrepresentable {
                seq: r.seq,
                what: format!("rules version {} exceeds i32", r.rules_version),
            })?;
        }
        inner.records.extend_from_slice(records);
        inner.records.sort_by_key(|r| r.seq);
        inner.appends += 1;
        Ok(())
    }

    async fn records(&mut self) -> Result<Vec<LogRecord>, LogError> {
        Ok(self.lock().records.clone())
    }

    async fn find_keys(
        &mut self,
        keys: &[(PlayerId, IdempotencyKey)],
    ) -> Result<Vec<LogRecord>, LogError> {
        self.lock().lookups += 1;
        Ok(self
            .lock()
            .records
            .iter()
            .filter(|r| match (r.player, &r.idempotency_key) {
                (Some(p), Some(k)) => keys.iter().any(|(kp, kk)| *kp == p && kk == k),
                _ => false,
            })
            .cloned()
            .collect())
    }

    async fn keyed_since(&mut self, since: i64) -> Result<Vec<LogRecord>, LogError> {
        Ok(self
            .lock()
            .records
            .iter()
            .filter(|r| r.idempotency_key.is_some() && r.game_time >= since)
            .cloned()
            .collect())
    }

    async fn records_after(&mut self, seq: i64) -> Result<Vec<LogRecord>, LogError> {
        Ok(self
            .lock()
            .records
            .iter()
            .filter(|r| r.seq > seq)
            .cloned()
            .collect())
    }

    async fn write_snapshot(&mut self, row: &SnapshotRow) -> Result<(), LogError> {
        let mut inner = self.lock();
        if inner.fail_snapshots {
            return Err(LogError::Memory("injected snapshot failure".to_owned()));
        }
        // The table's constraints: seq is the key and not negative; a 32-byte hash.
        if row.seq < 0
            || row.state_hash.len() != 32
            || inner.snapshots.iter().any(|s| s.seq == row.seq)
        {
            return Err(LogError::Memory(format!(
                "snapshot at seq {} refused",
                row.seq
            )));
        }
        inner.snapshots.push(row.clone());
        Ok(())
    }

    async fn latest_snapshot(
        &mut self,
        build: Option<&str>,
    ) -> Result<Option<SnapshotRow>, LogError> {
        Ok(self
            .lock()
            .snapshots
            .iter()
            .filter(|s| build.is_none_or(|b| s.engine_build == b))
            .max_by_key(|s| s.seq)
            .cloned())
    }

    async fn snapshot_index(&mut self) -> Result<Vec<SnapshotMeta>, LogError> {
        let mut index: Vec<SnapshotMeta> = self
            .lock()
            .snapshots
            .iter()
            .map(SnapshotRow::meta)
            .collect();
        index.sort_by_key(|s| s.seq);
        Ok(index)
    }

    async fn snapshot_at(&mut self, seq: i64) -> Result<Option<SnapshotRow>, LogError> {
        Ok(self.lock().snapshots.iter().find(|s| s.seq == seq).cloned())
    }
}

// --- The Postgres store ---

/// A `log_records` row as the Postgres store reads it: the JSON columns as text.
struct Row {
    seq: i64,
    kind: String,
    game_time: i64,
    wall_time_ms: i64,
    player_id: Option<String>,
    idempotency_key: Option<String>,
    payload: String,
    outcome: String,
    events: String,
    rules_version: i32,
    engine_build: String,
}

impl Row {
    fn into_record(self) -> Result<LogRecord, LogError> {
        let seq = self.seq;
        let corrupt = |field, detail: String| LogError::corrupt(seq, field, detail);
        Ok(LogRecord {
            seq,
            kind: RecordKind::parse(&self.kind)
                .ok_or_else(|| corrupt(CorruptField::Kind, format!("kind {:?}", self.kind)))?,
            game_time: self.game_time,
            wall_time_ms: self.wall_time_ms,
            player: match self.player_id {
                None => None,
                Some(p) => Some(
                    parse_player_uuid(&p)
                        .ok_or_else(|| corrupt(CorruptField::Player, format!("player id {p:?}")))?,
                ),
            },
            idempotency_key: match self.idempotency_key {
                None => None,
                Some(k) => Some(IdempotencyKey::new(k).map_err(|e| {
                    corrupt(
                        CorruptField::IdempotencyKey,
                        format!("idempotency key: {e}"),
                    )
                })?),
            },
            payload: parse_payload(&self.payload)
                .map_err(|e| corrupt(CorruptField::Payload, format!("payload: {e}")))?,
            outcome: parse_outcome(&self.outcome)
                .map_err(|e| corrupt(CorruptField::Outcome, format!("outcome: {e}")))?,
            events: serde_json::from_str(&self.events)
                .map_err(|e| corrupt(CorruptField::Events, format!("events: {e}")))?,
            rules_version: u32::try_from(self.rules_version).map_err(|_| {
                corrupt(
                    CorruptField::RulesVersion,
                    format!("rules version {}", self.rules_version),
                )
            })?,
            engine_build: EngineBuild::new(self.engine_build)
                .map_err(|e| corrupt(CorruptField::EngineBuild, format!("engine build: {e}")))?,
        })
    }
}

/// The Postgres log, on the P2.1 schema. One `append` is one transaction, so a group of records
/// shares one durable commit.
#[derive(Debug, Clone)]
pub struct PgLog {
    pool: Pool,
    /// When set, every write passes it (P7.3, D-078): `serve`'s host log.
    fence: Option<Arc<WriteFence>>,
    /// When set, the timings of the host's calls go to it (P7.4, D-079).
    observe: Option<Observe>,
}

impl PgLog {
    /// A log on `pool`, whose database has the migrations applied. A connection belongs to the
    /// tokio runtime that opened it, so use the log on that runtime; for the engine host, create
    /// it with [`PgLog::lazy`] inside the host's store constructor.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool: Pool::new(pool),
            fence: None,
            observe: None,
        }
    }

    /// This log with its pool's metrics reported under `name` (P7.6c, D-083): `serve`'s host
    /// log, [`PoolName::Log`].
    #[must_use]
    pub fn metered(self, name: PoolName) -> Self {
        Self {
            pool: self.pool.with_name(name),
            ..self
        }
    }

    /// This log, with every write passing `fence` (P7.3, D-078): `append` and `write_snapshot`
    /// are refused once it is closed, and roll back if it closed before their `COMMIT`.
    #[must_use]
    pub fn fenced(self, fence: Arc<WriteFence>) -> Self {
        Self {
            fence: Some(fence),
            ..self
        }
    }

    /// This log, reporting its acquires and its host calls (`keys`, `append`, `snapshot`) to
    /// `observe` (P7.4's D5 and D6, D-079).
    #[must_use]
    pub fn observed(self, observe: Observe) -> Self {
        Self {
            observe: Some(observe),
            ..self
        }
    }

    fn report(&self, wait: Wait, operation: Operation, started: Instant) {
        crate::timing::report(self.observe.as_ref(), wait, operation, started.elapsed());
    }

    /// Starts a write: a guard when fenced, refused once the fence is closed.
    fn writing(&self) -> Result<Option<Writing>, LogError> {
        Ok(self.fence.as_ref().map(WriteFence::enter).transpose()?)
    }

    /// Commits `tx` unless the fence closed while it was being written; then it rolls back. In a
    /// `store.commit` span: `COMMIT` and `outcome=committed`, or `ROLLBACK` and `outcome=fenced`,
    /// which is not an error (D-078, D-083).
    async fn commit(
        tx: sqlx::Transaction<'_, sqlx::Postgres>,
        writing: Option<&Writing>,
        operation: Operation,
    ) -> Result<(), LogError> {
        let span = pool::commit_span(operation);
        let committing = async {
            let span = tracing::Span::current();
            if let Some(Err(fenced)) = writing.map(Writing::check) {
                span.record("db.operation.name", "ROLLBACK");
                span.record("outcome", "fenced");
                tx.rollback().await?;
                return Err(fenced.into());
            }
            span.record("db.operation.name", "COMMIT");
            tx.commit().await?;
            span.record("outcome", "committed");
            Ok(())
        };
        let done = committing.instrument(span.clone()).await;
        if let Err(LogError::Database(e)) = &done {
            pool::failed_on(&span, e);
        }
        done
    }

    /// A log whose single connection opens on first use, on the runtime that uses it. Call it
    /// inside a tokio runtime (the engine host calls its store constructor inside its own).
    #[must_use]
    pub fn lazy(options: sqlx::postgres::PgConnectOptions) -> Self {
        let pool = crate::timing::pool_options()
            .max_connections(1)
            .connect_lazy_with(crate::timing::quiet_slow_logs(options));
        Self {
            pool: Pool::new(pool),
            fence: None,
            observe: None,
        }
    }
    /// [`PgLog::lazy`] from a database URL (the replay tool's `--database-url`).
    ///
    /// # Errors
    /// [`LogError::Database`] if the URL is not a Postgres URL.
    pub fn lazy_url(url: &str) -> Result<Self, LogError> {
        let options: sqlx::postgres::PgConnectOptions = url.parse()?;
        Ok(Self::lazy(options))
    }
}

impl LogStore for PgLog {
    async fn last(&mut self) -> Result<Option<(i64, i64)>, LogError> {
        let mut connection = self.pool.acquire("records", None).await?;
        reads::last(&mut connection).await
    }

    async fn append(&mut self, records: &[LogRecord]) -> Result<(), LogError> {
        let started = Instant::now();
        let appended = self.append_timed(records).await;
        self.report(Wait::Call, "append", started);
        appended
    }

    async fn records(&mut self) -> Result<Vec<LogRecord>, LogError> {
        self.all_records().await
    }

    async fn find_keys(
        &mut self,
        keys: &[(PlayerId, IdempotencyKey)],
    ) -> Result<Vec<LogRecord>, LogError> {
        let started = Instant::now();
        let found = self.find_keys_timed(keys).await;
        self.report(Wait::Call, "keys", started);
        found
    }
    async fn keyed_since(&mut self, since: i64) -> Result<Vec<LogRecord>, LogError> {
        let mut connection = self.pool.acquire("keys", None).await?;
        traced(
            statement!("store.select", "keys", "SELECT", "log_records"),
            sqlx::query_as!(
                Row,
                r#"SELECT seq, kind, game_time,
                      (extract(epoch FROM wall_time) * 1000)::bigint AS "wall_time_ms!",
                      player_id::text AS player_id, idempotency_key,
                      payload::text AS "payload!", outcome::text AS "outcome!",
                      events::text AS "events!", rules_version, engine_build
               FROM log_records
               WHERE idempotency_key IS NOT NULL AND game_time >= $1
               ORDER BY seq"#,
                since,
            )
            .fetch_all(&mut *connection),
        )
        .await?
        .into_iter()
        .map(Row::into_record)
        .collect()
    }

    async fn records_after(&mut self, seq: i64) -> Result<Vec<LogRecord>, LogError> {
        let mut connection = self.pool.acquire("records", None).await?;
        reads::records_between(&mut connection, seq, i64::MAX).await
    }

    async fn records_between(&mut self, after: i64, upto: i64) -> Result<Vec<LogRecord>, LogError> {
        let mut connection = self.pool.acquire("records", None).await?;
        reads::records_between(&mut connection, after, upto).await
    }

    async fn write_snapshot(&mut self, row: &SnapshotRow) -> Result<(), LogError> {
        let started = Instant::now();
        let written = self.write_snapshot_timed(row).await;
        self.report(Wait::Call, "snapshot", started);
        written
    }
    async fn latest_snapshot(
        &mut self,
        build: Option<&str>,
    ) -> Result<Option<SnapshotRow>, LogError> {
        let mut connection = self.pool.acquire("snapshot", None).await?;
        let row = traced(
            statement!("store.select", "snapshot", "SELECT", "snapshots"),
            sqlx::query!(
                r#"SELECT seq, game_time, rules_version, engine_build, state_hash, payload
               FROM snapshots WHERE ($1::text IS NULL OR engine_build = $1)
               ORDER BY seq DESC LIMIT 1"#,
                build,
            )
            .fetch_optional(&mut *connection),
        )
        .await?;
        row.map(|r| {
            Ok(SnapshotRow {
                seq: r.seq,
                game_time: r.game_time,
                rules_version: u32::try_from(r.rules_version).map_err(|_| {
                    LogError::corrupt(
                        r.seq,
                        CorruptField::SnapshotRulesVersion,
                        format!("snapshot rules version {}", r.rules_version),
                    )
                })?,
                engine_build: r.engine_build,
                state_hash: r.state_hash,
                payload: r.payload,
            })
        })
        .transpose()
    }

    async fn snapshot_index(&mut self) -> Result<Vec<SnapshotMeta>, LogError> {
        let mut connection = self.pool.acquire("snapshot", None).await?;
        reads::snapshot_index(&mut connection).await
    }

    async fn snapshot_at(&mut self, seq: i64) -> Result<Option<SnapshotRow>, LogError> {
        let mut connection = self.pool.acquire("snapshot", None).await?;
        reads::snapshot_at(&mut connection, seq).await
    }
}

impl PgLog {
    async fn append_timed(&self, records: &[LogRecord]) -> Result<(), LogError> {
        let writing = self.writing()?;
        // The acquire, then BEGIN on that connection: sqlx's `Pool::begin`, in two spans.
        let mut connection = self.pool.acquire("append", self.observe.as_ref()).await?;
        let mut tx = pool::begin(&mut connection, "append").await?;
        let inserts = async {
            for r in records {
                let json = r.json()?;
                let rules_version =
                    i32::try_from(r.rules_version).map_err(|_| LogError::Unrepresentable {
                        seq: r.seq,
                        what: format!("rules version {} exceeds i32", r.rules_version),
                    })?;
                let player = r.player.map(player_uuid);
                sqlx::query!(
                    r#"INSERT INTO log_records
                       (seq, kind, game_time, wall_time, player_id, idempotency_key, payload,
                        outcome, events, rules_version, engine_build)
                   VALUES ($1, $2, $3, 'epoch'::timestamptz + $4::bigint * interval '1 millisecond',
                           $5::text::uuid, $6, $7::text::jsonb, $8::text::jsonb, $9::text::jsonb,
                           $10, $11)"#,
                    r.seq,
                    r.kind.as_str(),
                    r.game_time,
                    r.wall_time_ms,
                    player,
                    r.idempotency_key.as_ref().map(IdempotencyKey::as_str),
                    json.payload,
                    json.outcome,
                    json.events,
                    rules_version,
                    r.engine_build.as_str(),
                )
                .execute(&mut *tx)
                .await?;
            }
            Ok::<(), LogError>(())
        };
        traced(
            statement!(
                "store.insert",
                "append",
                "INSERT",
                "log_records",
                statements = i64::try_from(records.len()).unwrap_or(i64::MAX)
            ),
            inserts,
        )
        .await?;
        Self::commit(tx, writing.as_ref(), "append").await
    }

    async fn all_records(&self) -> Result<Vec<LogRecord>, LogError> {
        let mut connection = self.pool.acquire("records", None).await?;
        traced(
            statement!("store.select", "records", "SELECT", "log_records"),
            sqlx::query_as!(
                Row,
                r#"SELECT seq, kind, game_time,
                      (extract(epoch FROM wall_time) * 1000)::bigint AS "wall_time_ms!",
                      player_id::text AS player_id, idempotency_key,
                      payload::text AS "payload!", outcome::text AS "outcome!",
                      events::text AS "events!", rules_version, engine_build
               FROM log_records ORDER BY seq"#
            )
            .fetch_all(&mut *connection),
        )
        .await?
        .into_iter()
        .map(Row::into_record)
        .collect()
    }

    async fn find_keys_timed(
        &self,
        keys: &[(PlayerId, IdempotencyKey)],
    ) -> Result<Vec<LogRecord>, LogError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let players: Vec<String> = keys.iter().map(|(p, _)| player_uuid(*p)).collect();
        let names: Vec<String> = keys.iter().map(|(_, k)| k.as_str().to_owned()).collect();
        // One indexed lookup on UNIQUE (player_id, idempotency_key) for the whole turn.
        let mut connection = self.pool.acquire("keys", self.observe.as_ref()).await?;
        traced(
            statement!("store.select", "keys", "SELECT", "log_records"),
            sqlx::query_as!(
                Row,
                r#"SELECT seq, kind, game_time,
                      (extract(epoch FROM wall_time) * 1000)::bigint AS "wall_time_ms!",
                      player_id::text AS player_id, idempotency_key,
                      payload::text AS "payload!", outcome::text AS "outcome!",
                      events::text AS "events!", rules_version, engine_build
               FROM log_records
               WHERE (player_id, idempotency_key) IN
                     (SELECT p::uuid, k FROM unnest($1::text[], $2::text[]) AS u(p, k))
               ORDER BY seq"#,
                &players,
                &names,
            )
            .fetch_all(&mut *connection),
        )
        .await?
        .into_iter()
        .map(Row::into_record)
        .collect()
    }

    async fn write_snapshot_timed(&self, row: &SnapshotRow) -> Result<(), LogError> {
        let rules_version =
            i32::try_from(row.rules_version).map_err(|_| LogError::Unrepresentable {
                seq: row.seq,
                what: format!("rules version {} exceeds i32", row.rules_version),
            })?;
        // A transaction, so the fence's pre-commit check covers the snapshot too (D-078).
        let writing = self.writing()?;
        let mut connection = self.pool.acquire("snapshot", self.observe.as_ref()).await?;
        let mut tx = pool::begin(&mut connection, "snapshot").await?;
        let insert = sqlx::query!(
            r#"INSERT INTO snapshots (seq, game_time, rules_version, engine_build, state_hash, payload)
               VALUES ($1, $2, $3, $4, $5, $6)"#,
            row.seq,
            row.game_time,
            rules_version,
            row.engine_build,
            row.state_hash,
            row.payload,
        )
        .execute(&mut *tx);
        traced(
            statement!(
                "store.insert",
                "snapshot",
                "INSERT",
                "snapshots",
                statements = 1_i64
            ),
            insert,
        )
        .await?;
        Self::commit(tx, writing.as_ref(), "snapshot").await
    }
}

// --- Reads on a given connection: PgLog's, and a read snapshot's (P7.6e, D-085) ---

mod reads {
    use sqlx::PgConnection;

    use super::{CorruptField, LogError, LogRecord, Row, SnapshotMeta, SnapshotRow};
    use crate::pool::{statement, traced};

    fn rules_version(seq: i64, v: i32) -> Result<u32, LogError> {
        u32::try_from(v).map_err(|_| {
            LogError::corrupt(
                seq,
                CorruptField::SnapshotRulesVersion,
                format!("snapshot rules version {v}"),
            )
        })
    }

    pub(super) async fn last(c: &mut PgConnection) -> Result<Option<(i64, i64)>, LogError> {
        let row = traced(
            statement!("store.select", "records", "SELECT", "log_records"),
            sqlx::query!("SELECT seq, game_time FROM log_records ORDER BY seq DESC LIMIT 1")
                .fetch_optional(&mut *c),
        )
        .await?;
        Ok(row.map(|r| (r.seq, r.game_time)))
    }

    /// The records in `(after, upto]`, in seq order; `upto = i64::MAX` is every record after.
    pub(super) async fn records_between(
        c: &mut PgConnection,
        after: i64,
        upto: i64,
    ) -> Result<Vec<LogRecord>, LogError> {
        traced(
            statement!("store.select", "records", "SELECT", "log_records"),
            sqlx::query_as!(
                Row,
                r#"SELECT seq, kind, game_time,
                      (extract(epoch FROM wall_time) * 1000)::bigint AS "wall_time_ms!",
                      player_id::text AS player_id, idempotency_key,
                      payload::text AS "payload!", outcome::text AS "outcome!",
                      events::text AS "events!", rules_version, engine_build
               FROM log_records WHERE seq > $1 AND seq <= $2 ORDER BY seq"#,
                after,
                upto,
            )
            .fetch_all(&mut *c),
        )
        .await?
        .into_iter()
        .map(Row::into_record)
        .collect()
    }

    pub(super) async fn snapshot_index(
        c: &mut PgConnection,
    ) -> Result<Vec<SnapshotMeta>, LogError> {
        let rows = traced(
            statement!("store.select", "snapshot", "SELECT", "snapshots"),
            sqlx::query!(
                r#"SELECT seq, game_time, rules_version, engine_build, state_hash
               FROM snapshots ORDER BY seq"#
            )
            .fetch_all(&mut *c),
        )
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(SnapshotMeta {
                    seq: r.seq,
                    game_time: r.game_time,
                    rules_version: rules_version(r.seq, r.rules_version)?,
                    engine_build: r.engine_build,
                    state_hash: r.state_hash,
                })
            })
            .collect()
    }

    pub(super) async fn snapshot_at(
        c: &mut PgConnection,
        seq: i64,
    ) -> Result<Option<SnapshotRow>, LogError> {
        let row = traced(
            statement!("store.select", "snapshot", "SELECT", "snapshots"),
            sqlx::query!(
                r#"SELECT seq, game_time, rules_version, engine_build, state_hash, payload
               FROM snapshots WHERE seq = $1"#,
                seq,
            )
            .fetch_optional(&mut *c),
        )
        .await?;
        row.map(|r| {
            Ok(SnapshotRow {
                seq: r.seq,
                game_time: r.game_time,
                rules_version: rules_version(r.seq, r.rules_version)?,
                engine_build: r.engine_build,
                state_hash: r.state_hash,
                payload: r.payload,
            })
        })
        .transpose()
    }

    /// The closed intervals `(seq, next]` between consecutive snapshots that start at or after
    /// `from`, each with how many of its records another build than `build` wrote: the
    /// verifier's classification (A3), read in the same read snapshot as the interval it then
    /// verifies. Each count is a range scan of its own interval on the primary key.
    pub(super) async fn intervals(
        c: &mut PgConnection,
        build: &str,
        from: i64,
    ) -> Result<Vec<(i64, i64, i64)>, LogError> {
        let rows = traced(
            statement!("store.select", "snapshot", "SELECT", "snapshots"),
            sqlx::query!(
                r#"WITH s AS (SELECT seq, lead(seq) OVER (ORDER BY seq) AS next FROM snapshots)
               SELECT s.seq AS "seq!", s.next AS "next!",
                      (SELECT count(*) FROM log_records r
                        WHERE r.seq > s.seq AND r.seq <= s.next AND r.engine_build <> $1)
                        AS "other!"
               FROM s WHERE s.next IS NOT NULL AND s.seq >= $2 ORDER BY s.seq"#,
                build,
                from,
            )
            .fetch_all(&mut *c),
        )
        .await?;
        Ok(rows.into_iter().map(|r| (r.seq, r.next, r.other)).collect())
    }
}

/// serve's verifier's pool (P7.6e, D-085): one connection, opened when a run reads and closed when
/// it ends (never idle between runs), read-only for the whole session, each statement bounded,
/// and named [`PoolName::Replay`] in the pool metrics. Never the host's log pool.
///
/// # Errors
/// [`LogError::Database`] if `url` isn't a Postgres URL.
pub fn replay_pool(url: &str, statement_timeout: std::time::Duration) -> Result<Pool, LogError> {
    let options: sqlx::postgres::PgConnectOptions = url.parse()?;
    let options = options.options([
        ("default_transaction_read_only", "on".to_owned()),
        (
            "statement_timeout",
            format!("{}ms", statement_timeout.as_millis()),
        ),
    ]);
    let pool = crate::timing::pool_options()
        .max_connections(1)
        .min_connections(0)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect_lazy_with(crate::timing::quiet_slow_logs(options));
    Ok(Pool::named(pool, PoolName::Replay))
}

/// One consistent, read-only view of a Postgres log (P7.6e, D-085): a connection of its own in a
/// `REPEATABLE READ, READ ONLY` transaction, so every read sees one MVCC snapshot while serve
/// appends and snapshots, takes no lock, and blocks no writer. The connection is closed, never
/// returned to its pool, when this is dropped: a half-finished read can't hand a connection that
/// is still in a transaction to the next caller. Its writes are refused ([`LogError::ReadOnly`]),
/// and the session is read-only besides (the pool's `default_transaction_read_only`).
#[derive(Debug)]
pub struct ReadSnapshot {
    connection: sqlx::pool::PoolConnection<sqlx::Postgres>,
}

impl ReadSnapshot {
    /// Takes a connection from `pool` and begins the read.
    ///
    /// # Errors
    /// [`LogError::Database`]: the acquire or `BEGIN` failed.
    pub async fn begin(pool: &Pool) -> Result<Self, LogError> {
        let mut connection = pool.acquire("replay", None).await?;
        connection.close_on_drop();
        traced(
            statement!("store.begin", "replay", "BEGIN", "log_records"),
            sqlx::query("BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *connection),
        )
        .await?;
        Ok(Self { connection })
    }

    /// Ends the read now (so the vacuum horizon isn't held while the replay runs) by closing the
    /// connection, which ends the transaction.
    pub async fn finish(self) {
        let _ = self.connection.close().await;
    }

    /// Whether this read is read-only at both layers, as Postgres says: the transaction
    /// (`transaction_read_only`) and the session's default (`default_transaction_read_only`), so
    /// no bug in the verifier can write into the universe (§3).
    ///
    /// # Errors
    /// [`LogError::Database`].
    pub async fn is_read_only(&mut self) -> Result<(bool, bool), LogError> {
        let mut on = [false; 2];
        for (i, setting) in [
            "SHOW transaction_read_only",
            "SHOW default_transaction_read_only",
        ]
        .into_iter()
        .enumerate()
        {
            let value: String = sqlx::query_scalar(setting)
                .fetch_one(&mut *self.connection)
                .await?;
            on[i] = value == "on";
        }
        Ok((on[0], on[1]))
    }

    /// The closed intervals between consecutive snapshots starting at or after `from`, as
    /// (start seq, end seq, records another build than `build` wrote), in seq order.
    ///
    /// # Errors
    /// [`LogError::Database`].
    pub async fn intervals(
        &mut self,
        build: &str,
        from: i64,
    ) -> Result<Vec<(i64, i64, i64)>, LogError> {
        reads::intervals(&mut self.connection, build, from).await
    }
}

impl LogStore for ReadSnapshot {
    async fn last(&mut self) -> Result<Option<(i64, i64)>, LogError> {
        reads::last(&mut self.connection).await
    }
    async fn append(&mut self, _: &[LogRecord]) -> Result<(), LogError> {
        Err(LogError::ReadOnly("append"))
    }
    async fn records(&mut self) -> Result<Vec<LogRecord>, LogError> {
        reads::records_between(&mut self.connection, 0, i64::MAX).await
    }
    async fn find_keys(
        &mut self,
        _: &[(PlayerId, IdempotencyKey)],
    ) -> Result<Vec<LogRecord>, LogError> {
        Err(LogError::ReadOnly("find_keys"))
    }
    async fn keyed_since(&mut self, _: i64) -> Result<Vec<LogRecord>, LogError> {
        Err(LogError::ReadOnly("keyed_since"))
    }
    async fn records_after(&mut self, seq: i64) -> Result<Vec<LogRecord>, LogError> {
        reads::records_between(&mut self.connection, seq, i64::MAX).await
    }
    async fn records_between(&mut self, after: i64, upto: i64) -> Result<Vec<LogRecord>, LogError> {
        reads::records_between(&mut self.connection, after, upto).await
    }
    async fn write_snapshot(&mut self, _: &SnapshotRow) -> Result<(), LogError> {
        Err(LogError::ReadOnly("write_snapshot"))
    }
    async fn latest_snapshot(&mut self, _: Option<&str>) -> Result<Option<SnapshotRow>, LogError> {
        Err(LogError::ReadOnly("latest_snapshot"))
    }
    async fn snapshot_index(&mut self) -> Result<Vec<SnapshotMeta>, LogError> {
        reads::snapshot_index(&mut self.connection).await
    }
    async fn snapshot_at(&mut self, seq: i64) -> Result<Option<SnapshotRow>, LogError> {
        reads::snapshot_at(&mut self.connection, seq).await
    }
}
