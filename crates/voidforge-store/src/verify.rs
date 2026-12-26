//! Verifying a log offline (Technical Plan P2.7; decision log D-041): a start snapshot decoded
//! strictly, every later record replayed through [`replay::replay_record`] (the one record→core
//! path the host's recovery uses), and the state hash checked wherever the source records one.
//! [`verify_log`] reads any [`LogStore`], whose later snapshots are its hash checkpoints;
//! [`crate::golden::verify_golden`] reads a golden, which records a hash after every record.
//!
//! A failure is one of three kinds, which the replay tool maps to its exit codes:
//! - [`VerifyError::Diverged`]: the source and a replay disagree, at the first divergent record;
//! - [`VerifyError::Refused`]: the source is pinned to another build or rules version (replays
//!   never cross either);
//! - [`VerifyError::Input`]: the source cannot be read.

use voidforge_core::rules::Rules;
use voidforge_core::state::World;

use crate::log::{LogError, LogRecord, LogStore, SnapshotRow};
use crate::replay::{self, ReplayError};
use crate::snapshot::{self, EngineBuild, Expected, SnapshotError};

/// Where and how a source failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The record (or snapshot seq) it is at, if any. For a gap, the seq that was expected: the
    /// first position that is not as it should be.
    pub seq: Option<i64>,
    /// What differed: `events`, `outcome`, `state_hash`, `gap`, `engine`, `malformed`,
    /// `snapshot`, `checkpoints`, `end_events`, `end_hash`, `scores`; for a refusal, `build`,
    /// `rules_version` or `kind`.
    pub what: &'static str,
    /// For a divergence, what the source holds. For a refusal, what this reader requires: its
    /// build, the loaded rules' version and hash, the format it reads.
    pub expected: String,
    /// For a divergence, what replay produced. For a refusal, what the source holds.
    pub found: String,
}

/// Why a source does not verify.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    /// The source and a replay disagree.
    #[error("diverged at {}: {} (expected {}, found {})", seq_text(.0.seq), .0.what, .0.expected, .0.found)]
    Diverged(Finding),
    /// The source is pinned to another build or rules version.
    #[error("refused at {}: {} (expected {}, found {})", seq_text(.0.seq), .0.what, .0.expected, .0.found)]
    Refused(Finding),
    /// The source cannot be read.
    #[error("input error: {0}")]
    Input(String),
}

fn seq_text(seq: Option<i64>) -> String {
    seq.map_or_else(|| "the start".to_owned(), |s| format!("seq {s}"))
}

impl VerifyError {
    /// The finding, unless the source could not be read.
    #[must_use]
    pub fn finding(&self) -> Option<&Finding> {
        match self {
            Self::Diverged(f) | Self::Refused(f) => Some(f),
            Self::Input(_) => None,
        }
    }

    pub(crate) fn diverged(
        seq: Option<i64>,
        what: &'static str,
        expected: impl Into<String>,
        found: impl Into<String>,
    ) -> Self {
        Self::Diverged(Finding {
            seq,
            what,
            expected: expected.into(),
            found: found.into(),
        })
    }

    pub(crate) fn refused(
        seq: Option<i64>,
        what: &'static str,
        expected: impl Into<String>,
        found: impl Into<String>,
    ) -> Self {
        Self::Refused(Finding {
            seq,
            what,
            expected: expected.into(),
            found: found.into(),
        })
    }
}

impl From<ReplayError> for VerifyError {
    fn from(e: ReplayError) -> Self {
        match e {
            ReplayError::CrossBuildRecord {
                seq,
                expected,
                found,
            } => Self::refused(Some(seq), "build", expected, found),
            ReplayError::RulesMismatch {
                seq,
                expected,
                found,
            } => Self::refused(
                Some(seq),
                "rules_version",
                expected.to_string(),
                found.to_string(),
            ),
            ReplayError::Unsupported { seq, kind } => {
                Self::refused(Some(seq), "kind", "command or advance", kind)
            }
            ReplayError::Gap { expected, found } => Self::diverged(
                Some(expected),
                "gap",
                expected.to_string(),
                found.to_string(),
            ),
            ReplayError::Malformed { seq, what } => {
                Self::diverged(Some(seq), "malformed", "a well-formed record", what)
            }
            ReplayError::Diverged {
                seq,
                what,
                recorded,
                replayed,
            } => Self::diverged(Some(seq), what, recorded, replayed),
            ReplayError::Engine { seq, error } => {
                Self::diverged(Some(seq), "engine", "no engine error", error.to_string())
            }
        }
    }
}

/// A store error as an input error. A corrupt row names its record and field only, never what it
/// holds (D-086): serve renders these.
impl From<LogError> for VerifyError {
    fn from(e: LogError) -> Self {
        Self::Input(e.to_string())
    }
}

/// A store error as an input error, a corrupt row's detail included: `voidforge-replay`'s reading,
/// for its own output only (D-086, the owner's offline debugging surface). Never serve's.
#[must_use]
pub fn local_log_error(e: LogError) -> VerifyError {
    VerifyError::Input(e.local_text())
}

/// A snapshot decoding failure at `seq`: a pin mismatch is a refusal, anything else a
/// divergence of the snapshot from its own header.
pub(crate) fn snapshot_error(seq: Option<i64>, e: SnapshotError) -> VerifyError {
    match e {
        SnapshotError::BuildMismatch { expected, found } => {
            VerifyError::refused(seq, "build", expected, found)
        }
        SnapshotError::RulesMismatch { expected, found } => VerifyError::refused(
            seq,
            "rules_version",
            expected.to_string(),
            found.to_string(),
        ),
        // Like the others, expected is the reader's (the loaded rules) and found the stored
        // value; RulesChanged names them the other way round, as the universe's pin (QA's LOW on
        // #103, RULING-13).
        SnapshotError::RulesChanged {
            expected: pinned,
            found: loaded,
            ..
        } => VerifyError::refused(
            seq,
            "rules_hash",
            snapshot::hex(&loaded),
            snapshot::hex(&pinned),
        ),
        SnapshotError::PredatesCatalog { format } => VerifyError::refused(
            seq,
            "format",
            snapshot::FORMAT.to_string(),
            format.to_string(),
        ),
        other => VerifyError::diverged(seq, "snapshot", "a valid snapshot", other.to_string()),
    }
}

/// A World's state hash as lowercase hex.
///
/// # Errors
/// [`VerifyError::Diverged`] (`state_hash`) if the World cannot be hashed (it is poisoned).
pub fn hash_hex(world: &World, seq: Option<i64>) -> Result<String, VerifyError> {
    snapshot::state_hash(world)
        .map(|h| hex(&h))
        .map_err(|e| VerifyError::diverged(seq, "state_hash", "a hashable World", e.to_string()))
}

/// Bytes as lowercase hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The `kind` label's closed list (P7.6e, D-085): every [`Finding::what`] a verifier emits. A
/// value outside it reads `other`; a test pins it against the constructors' literals.
pub const KINDS: &[&str] = &[
    "events",
    "outcome",
    "state_hash",
    "gap",
    "engine",
    "malformed",
    "snapshot",
    "checkpoints",
    "end_events",
    "end_hash",
    "scores",
    "build",
    "rules_version",
    "kind",
    // The rules pin and a pre-catalog source (D-091).
    "rules_hash",
    "format",
];

/// `what` as a label from [`KINDS`], or `other`.
#[must_use]
pub fn kind_label(what: &str) -> &'static str {
    KINDS
        .iter()
        .find(|k| **k == what)
        .copied()
        .unwrap_or("other")
}

/// A verification's outcome as telemetry carries it (G7.2, P7.6e, D-085): closed lists and
/// integers only. Never the finding's expected or found text (event JSON with player ids), and
/// never an input error's message (it can quote a database error).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// `verified`, `diverged`, `refused` or `error`.
    pub result: &'static str,
    /// For a failure: `diverged`, `refused`, `input`, or the caller's `unreachable` or `timeout`.
    pub error_type: Option<&'static str>,
    /// The finding's seq.
    pub seq: Option<i64>,
    /// The finding's [`kind_label`].
    pub kind: Option<&'static str>,
}

impl Outcome {
    /// A verified source.
    pub const VERIFIED: Self = Self {
        result: "verified",
        error_type: None,
        seq: None,
        kind: None,
    };

    /// The outcome of `result`.
    #[must_use]
    pub fn of<T>(result: &Result<T, VerifyError>) -> Self {
        match result {
            Ok(_) => Self::VERIFIED,
            Err(VerifyError::Diverged(f)) => Self::finding("diverged", f),
            Err(VerifyError::Refused(f)) => Self::finding("refused", f),
            Err(VerifyError::Input(_)) => Self::error("input"),
        }
    }

    /// A run that couldn't verify, for `error_type`: `input`, `unreachable` or `timeout`.
    #[must_use]
    pub fn error(error_type: &'static str) -> Self {
        Self {
            result: "error",
            error_type: Some(error_type),
            seq: None,
            kind: None,
        }
    }

    fn finding(result: &'static str, f: &Finding) -> Self {
        Self {
            result,
            error_type: Some(result),
            seq: f.seq,
            kind: Some(kind_label(f.what)),
        }
    }

    /// Records this on `span`, which declares `result`, `error.type`, `seq`, `kind` and
    /// `otel.status_code` (empty): its status is error for anything but verified.
    pub fn record(&self, span: &tracing::Span) {
        span.record("result", self.result);
        if let Some(error_type) = self.error_type {
            span.record("otel.status_code", "ERROR");
            span.record("error.type", error_type);
        }
        if let Some(seq) = self.seq {
            span.record("seq", seq);
        }
        if let Some(kind) = self.kind {
            span.record("kind", kind);
        }
    }
}

/// What a verified source holds.
#[derive(Debug, Clone)]
pub struct Report {
    /// The build replayed under.
    pub build: String,
    /// The rules version replayed under.
    pub rules_version: u32,
    /// The start snapshot's seq (0 for a golden).
    pub start_seq: i64,
    /// How many records were replayed.
    pub records: usize,
    /// The first record replayed, if any.
    pub first_seq: Option<i64>,
    /// The last record replayed (the start's seq when none).
    pub last_seq: i64,
    /// How many recorded state hashes were checked, the start's included.
    pub checkpoints: usize,
    /// The state hash at the end.
    pub end_hash: String,
    /// The World at the end.
    pub world: World,
}

/// Replays `records` on `world` from `after`, each through [`replay::replay`] (gap-free), and
/// checks the state hash after every record that `checkpoint` names one for. Returns the last
/// seq and the number of hashes checked.
pub(crate) fn replay_checked(
    world: &mut World,
    after: i64,
    records: &[LogRecord],
    rules: &Rules,
    build: &EngineBuild,
    mut checkpoint: impl FnMut(&LogRecord) -> Result<Option<String>, VerifyError>,
) -> Result<(i64, usize), VerifyError> {
    let (mut last, mut checked) = (after, 0_usize);
    for r in records {
        replay::replay(world, last, std::slice::from_ref(r), rules, build)?;
        last = r.seq;
        if let Some(expected) = checkpoint(r)? {
            let found = hash_hex(world, Some(r.seq))?;
            if found != expected {
                return Err(VerifyError::diverged(
                    Some(r.seq),
                    "state_hash",
                    expected,
                    found,
                ));
            }
            checked = checked.saturating_add(1);
        }
    }
    Ok((last, checked))
}

/// Verifies a store's log offline under `build` and `rules`: the snapshot at `from` (the
/// earliest when `None`) decoded strictly and cross-checked against its row, then every later
/// record up to `to` (the head when `None`) replayed through the shared function, with the state
/// hash checked at every later snapshot row.
///
/// The pin is on the records, as in recovery (D-038): every replayed record must be `build`'s,
/// while a snapshot row, the start's included, decodes under the build its row names. So the
/// records an upgraded build wrote on an earlier build's snapshot verify, and no replay crosses
/// builds (phase 2 gate, R1 LOW). The rules version is pinned everywhere.
///
/// # Errors
/// [`VerifyError`]: the first divergence, a refusal (another build's record, or another rules
/// version), or an unreadable source (no snapshot at `from`, or none at all).
pub async fn verify_log<S: LogStore>(
    store: &mut S,
    rules: &Rules,
    build: &EngineBuild,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Report, VerifyError> {
    verify_log_with(store, rules, build, from, to, VerifyError::from).await
}

/// [`verify_log`], with the caller's reading of a store error (`log_error`), as [`load_with`].
///
/// # Errors
/// As [`verify_log`].
pub async fn verify_log_with<S: LogStore>(
    store: &mut S,
    rules: &Rules,
    build: &EngineBuild,
    from: Option<i64>,
    to: Option<i64>,
    log_error: fn(LogError) -> VerifyError,
) -> Result<Report, VerifyError> {
    let loaded = load_with(store, from, to, log_error).await?;
    check(loaded, rules, build)
}

/// Everything one verification reads (P7.6e, D-085): read by [`load`], then checked by [`check`]
/// with no further I/O. serve's verifier reads it inside one read snapshot and checks it on a
/// blocking thread; [`verify_log`] does both in turn. One path, so a person's run and serve's
/// agree.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The start snapshot.
    pub start: SnapshotRow,
    /// Every record after it, up to `to` when given.
    pub records: Vec<LogRecord>,
    /// The later snapshots at or before the last of those records: the hash checkpoints.
    pub later: Vec<SnapshotRow>,
}

/// Reads what [`check`] verifies: the snapshot at `from` (the earliest when `None`), the records
/// after it up to `to` (the head when `None`; bounded in the store's own read, D-085), and the
/// later snapshots among them.
///
/// # Errors
/// [`VerifyError::Diverged`] for a snapshot past the log head; [`VerifyError::Input`] for an
/// unreadable source (no snapshot at `from`, or none at all).
pub async fn load<S: LogStore>(
    store: &mut S,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Loaded, VerifyError> {
    load_with(store, from, to, VerifyError::from).await
}

/// A stored record that doesn't decode, as a finding: `diverged`, kind `malformed`, at its seq.
/// serve's verifier reads a record of its own build's interval this way (P7.6e, RULING-2):
/// damage to the history, which it must report. `voidforge-replay` keeps [`load`]'s mapping, an
/// input error (exit 4). The finding's found value names no stored content.
#[must_use]
pub fn corrupt_is_malformed(e: LogError) -> VerifyError {
    match e {
        LogError::Corrupt { seq, .. } => VerifyError::diverged(
            Some(seq),
            "malformed",
            "a well-formed record",
            "a stored record that doesn't decode",
        ),
        other => VerifyError::from(other),
    }
}

/// [`load`], with the caller's reading of a store error (`log_error`): [`VerifyError::from`]
/// for an input error, or [`corrupt_is_malformed`].
///
/// # Errors
/// As [`load`], each store error read through `log_error`.
pub async fn load_with<S: LogStore>(
    store: &mut S,
    from: Option<i64>,
    to: Option<i64>,
    log_error: fn(LogError) -> VerifyError,
) -> Result<Loaded, VerifyError> {
    let index = store.snapshot_index().await.map_err(log_error)?;
    // A snapshot past the log head claims records the log does not hold (as recovery refuses,
    // D-038), wherever it is in the index.
    let head = store
        .last()
        .await
        .map_err(log_error)?
        .map_or(0, |(seq, _)| seq);
    if let Some(past) = index.iter().find(|s| s.seq > head) {
        return Err(VerifyError::diverged(
            Some(past.seq),
            "snapshot",
            format!("a snapshot at or before the log head (seq {head})"),
            format!("a snapshot at seq {}", past.seq),
        ));
    }
    let start = match from {
        Some(seq) => index
            .iter()
            .find(|s| s.seq == seq)
            .ok_or_else(|| VerifyError::Input(format!("no snapshot at seq {seq}")))?,
        None => index
            .first()
            .ok_or_else(|| VerifyError::Input("the store holds no snapshot".to_owned()))?,
    };
    let row = store
        .snapshot_at(start.seq)
        .await
        .map_err(log_error)?
        .ok_or_else(|| VerifyError::Input(format!("the snapshot at seq {} vanished", start.seq)))?;
    let records = match to {
        Some(upto) => store.records_between(row.seq, upto).await,
        None => store.records_after(row.seq).await,
    }
    .map_err(log_error)?;
    // Every later snapshot among the records is a checkpoint, read here and checked by `check`.
    let mut later = Vec::new();
    for meta in index.iter().filter(|s| s.seq > row.seq) {
        if records.last().is_some_and(|r| meta.seq <= r.seq) {
            later.push(
                store
                    .snapshot_at(meta.seq)
                    .await
                    .map_err(log_error)?
                    .ok_or_else(|| {
                        VerifyError::Input(format!("the snapshot at seq {} vanished", meta.seq))
                    })?,
            );
        }
    }
    Ok(Loaded {
        start: row,
        records,
        later,
    })
}

/// Verifies what [`load`] read, under `build` and `rules`, with no I/O: the start snapshot
/// decoded strictly and cross-checked against its row, every record replayed through the shared
/// function, and the state hash checked at every later snapshot.
///
/// # Errors
/// [`VerifyError`]: the first divergence, or a refusal (another build's record, or another rules
/// version).
pub fn check(loaded: Loaded, rules: &Rules, build: &EngineBuild) -> Result<Report, VerifyError> {
    check_until(loaded, rules, build, || false)
        .map(|report| report.expect("a check that is never stopped finishes"))
}

/// [`check`], asking `stop` before each record (P7.6e, D-085): serve's verifier, on a blocking
/// thread, ends within one record of being cancelled, so it never holds serve's exit. `Ok(None)`
/// when stopped: no verdict.
///
/// # Errors
/// As [`check`].
pub fn check_until(
    loaded: Loaded,
    rules: &Rules,
    build: &EngineBuild,
    stop: impl Fn() -> bool,
) -> Result<Option<Report>, VerifyError> {
    let Loaded {
        start,
        records,
        later,
    } = loaded;
    let seq = start.seq;
    let mut world = decode_row(&start, rules)?;
    // Every later snapshot is a checkpoint: decoded strictly and cross-checked like the start,
    // then compared with the replayed World brought to the snapshot's own game time. A snapshot
    // may follow unlogged eventless advances (D-036), which bringing the World there reproduces;
    // events in between would have been logged, so any is a divergence.
    for row in &later {
        // Strict decoding refuses a corrupt payload; the columns must match its header.
        decode_row(row, rules)?;
    }
    let (mut last, mut checked) = (seq, 0_usize);
    for r in &records {
        if stop() {
            return Ok(None);
        }
        replay::replay(&mut world, last, std::slice::from_ref(r), rules, build)?;
        last = r.seq;
        for row in later.iter().filter(|row| row.seq == r.seq) {
            let at = Some(row.seq);
            let mut brought = world.clone();
            let events = brought.advance_to(row.game_time, rules).map_err(|e| {
                VerifyError::diverged(at, "snapshot", "no engine error", e.to_string())
            })?;
            if !events.is_empty() {
                return Err(VerifyError::diverged(
                    at,
                    "snapshot",
                    format!("no events before the snapshot's time {}", row.game_time),
                    crate::log::events_json(&events),
                ));
            }
            let (expected, found) = (hex(&row.state_hash), hash_hex(&brought, at)?);
            if found != expected {
                return Err(VerifyError::diverged(at, "state_hash", expected, found));
            }
            checked = checked.saturating_add(1);
        }
    }
    Ok(Some(Report {
        build: build.as_str().to_owned(),
        rules_version: rules.version,
        start_seq: seq,
        records: records.len(),
        first_seq: records.first().map(|r| r.seq),
        last_seq: last,
        checkpoints: checked.saturating_add(1),
        end_hash: hash_hex(&world, Some(last))?,
        world,
    }))
}

/// Decodes a snapshot row strictly, under the rules pin and the build its row names (as
/// recovery does), and checks its columns against its header.
fn decode_row(row: &SnapshotRow, rules: &Rules) -> Result<World, VerifyError> {
    let seq = Some(row.seq);
    let row_build =
        EngineBuild::new(row.engine_build.clone()).map_err(|e| snapshot_error(seq, e))?;
    let decoded = snapshot::decode(
        &row.payload,
        &Expected {
            rules_version: rules.version,
            rules_hash: &rules.hash,
            engine_build: &row_build,
        },
    )
    .map_err(|e| match e {
        // The expected build is the row's own, so a mismatch is the row disagreeing with its
        // header, like any other column: a divergence, not a refusal.
        SnapshotError::BuildMismatch { found, .. } => VerifyError::diverged(
            seq,
            "snapshot",
            format!("engine_build {found}"),
            row.engine_build.clone(),
        ),
        other => snapshot_error(seq, other),
    })?;
    let h = &decoded.header;
    let columns = [
        (
            "game_time",
            h.game_time_ms.to_string(),
            row.game_time.to_string(),
        ),
        (
            "rules_version",
            h.rules_version.to_string(),
            row.rules_version.to_string(),
        ),
        (
            "engine_build",
            h.engine_build.clone(),
            row.engine_build.clone(),
        ),
        ("state_hash", hex(&h.state_hash), hex(&row.state_hash)),
    ];
    for (column, header, found) in columns {
        if header != found {
            return Err(VerifyError::diverged(
                seq,
                "snapshot",
                format!("{column} {header}"),
                found,
            ));
        }
    }
    Ok(decoded.world)
}

#[cfg(test)]
mod kinds {
    use super::{KINDS, kind_label};

    /// The single-word string literals right after `marker` in `source`, up to the next comma or
    /// parenthesis: every `what` a constructor is given.
    fn literals_after(source: &str, marker: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (at, _) in source.match_indices(marker) {
            let rest = &source[at + marker.len()..];
            // `diverged(seq, "what", …)`: the literal after the first comma; `what: "events"`.
            let rest = if marker.ends_with('(') {
                match rest.split_once(',') {
                    Some((_, after)) => after,
                    None => continue,
                }
            } else {
                rest
            };
            let rest = rest.trim_start();
            if let Some(body) = rest.strip_prefix('"')
                && let Some((word, _)) = body.split_once('"')
                && !word.is_empty()
                && word.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            {
                out.push(word.to_owned());
            }
        }
        out
    }

    /// R1's §4 (P7.6e, D-085): every `what` the verifiers emit is in the closed list, so a new one
    /// can't reach the `kind` label unlisted (it would read `other`).
    #[test]
    fn every_finding_kind_is_listed() {
        let sources = [
            include_str!("verify.rs"),
            include_str!("replay.rs"),
            include_str!("golden.rs"),
        ];
        let mut found = Vec::new();
        for source in sources {
            // Code only: a comment may quote a constructor (this test's own does).
            let code: String = source
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            for marker in ["diverged(", "refused(", "what: "] {
                found.extend(literals_after(&code, marker));
            }
        }
        assert!(
            found.len() >= 10,
            "the scan finds the constructors: {found:?}"
        );
        for what in &found {
            assert!(KINDS.contains(&what.as_str()), "{what:?} is not in KINDS");
        }
        assert_eq!(kind_label("events"), "events");
        assert_eq!(kind_label("something new"), "other");
    }
}
