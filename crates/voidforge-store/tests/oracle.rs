//! The pre-catalog preservation oracle (slice 72 PR 0, decision log D-089).
//!
//! Before slice 72 moves the engine onto the data-driven catalog, today's engine records what it
//! does, step by step, on the six golden scenarios and on 64 seeds of the determinism suite's
//! command economies. The recording lives in `tests/oracle/pre-catalog/`, checked in and never
//! re-blessed: later PRs replay the same inputs on the new engine and must reproduce every step.
//!
//! A step is one input (an advance to `t`, a command at `t`, or a planned recall) and what it
//! produced: the outcome, every domain event, the format-1 state hash (BLAKE3 over the World's
//! postcard bytes), and the BLAKE3 of the World's lossless JSON dump (serde_json of `World`,
//! which serializes every field: quantities with their remainders, the event queue, `next_id`,
//! the homeworld candidate order). The dump itself is stored at the start, every
//! [`CHECKPOINT`]th step and the end, for diagnosis; every step's dump is checked by its hash.
//! Advances stop at every live due event, so crossing times and completion order are covered,
//! not only the instants commands land on.
//!
//! `just oracle-record` writes the recording once, into an empty directory, at the commit the
//! README names; the tests here replay it on the engine they are built with.
//!
//! Since slice 72 PR 2b (D-091) that engine is the catalog's. The recording is read through
//! frozen copies of the pre-catalog types (`voidforge_testkit::pre_catalog`) and mapped onto it
//! by a strict, test-only table; every step's World is mapped back and must re-serialize to the
//! recorded dump bytes and the recorded format-1 hash. The rules are the oracle's own catalog,
//! `tests/oracle/pre-catalog-rules/`, pinned by [`ORACLE_RULES_HASH`].

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use voidforge_core::rules::Rules;
use voidforge_core::state::{EntryStatus, FleetId, FleetState, World};
use voidforge_store::canonical;
use voidforge_store::golden::{FILES, Files, fixture};
use voidforge_store::log::{LogRecord, Payload, RecordKind};
use voidforge_store::replay::{Step, step};
use voidforge_store::snapshot::{self, Expected};
use voidforge_testkit::determinism::{Economy, mix};
use voidforge_testkit::pre_catalog::{self as pre, Command};
use voidforge_testkit::{golden, v0_rules};

/// Economy seeds recorded.
const SEEDS: u64 = 64;
/// The determinism suite's lengths: its command economies apply 165 commands over 100 hours.
const COMMANDS: u64 = 165;
const SPAN_MS: i64 = 100 * voidforge_core::quantity::MS_PER_HOUR;
/// Even advances besides the due events, so flows are also observed between events.
const EVEN_ADVANCES: i64 = 100;
/// A full dump is kept every this many steps (and at the start and the end).
const CHECKPOINT: usize = 100;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn oracle_dir() -> PathBuf {
    repo().join("tests/oracle/pre-catalog")
}

/// What a step ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    /// `advance_to(t)`.
    Advance,
    /// `apply(command, t)`.
    Command(Command),
    /// `recall_fleet(fleet)` at the current time, as the determinism suite plans it.
    Recall(FleetId),
}

/// One recorded step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recorded {
    /// The step's index in its run.
    i: usize,
    /// The game time it ran at.
    t: i64,
    input: Input,
    /// `advance`, `accepted`, `recalled`, or the rejection as JSON.
    outcome: String,
    /// Every domain event the step produced, in order, as JSON text.
    events: String,
    /// The format-1 state hash after the step.
    state_hash: String,
    /// BLAKE3 of the World's JSON dump after the step.
    dump_blake3: String,
    /// For a golden's step that runs one of its records: the record's seq.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<i64>,
    /// The dump itself (JSON text), at checkpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dump: Option<String>,
}

/// A run's header line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    /// The scenario: a golden's name, or `economy-<n>`.
    run: String,
    /// The rules version the run used (v0).
    rules_version: u32,
    /// The start World's state hash.
    start_hash: String,
    /// The start World's full dump (JSON text).
    start: String,
    /// For an economy: its parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    economy: Option<(u64, u64, bool, u64)>,
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

/// A pre-catalog World's lossless JSON dump and its BLAKE3.
fn pre_dump(w: &pre::World) -> (String, String) {
    let text = serde_json::to_string(w).expect("a pre-catalog world serializes");
    let hash = hex(blake3::hash(text.as_bytes()).as_bytes());
    (text, hash)
}

/// The format-1 state hash: BLAKE3 over the pre-catalog World's postcard bytes.
fn pre_state_hash(w: &pre::World) -> String {
    hex(blake3::hash(&canonical::to_bytes(w).expect("a pre-catalog world encodes")).as_bytes())
}

/// The engine's World as the pre-catalog engine wrote it. A value the frozen types can't hold
/// fails the run loudly: the oracle covers only what v0 had.
fn back(w: &World) -> pre::World {
    pre::world_back(w).unwrap_or_else(|e| panic!("the World leaves the pre-catalog types: {e}"))
}

/// The World's dump and its BLAKE3, in the recording's terms.
fn dump(w: &World) -> (String, String) {
    pre_dump(&back(w))
}

fn state_hash(w: &World) -> String {
    pre_state_hash(&back(w))
}

/// Events in the recording's terms.
fn events_json(events: &[voidforge_core::state::DomainEvent]) -> Result<String, String> {
    let back: Vec<pre::DomainEvent> = events
        .iter()
        .map(pre::event_back)
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_string(&back).unwrap())
}

/// Runs and records (or checks) one run's steps.
struct Run<'a> {
    rules: &'a Rules,
    steps: Vec<Recorded>,
}

impl Run<'_> {
    fn push(&mut self, w: &World, t: i64, input: Input, outcome: String, events: String) {
        let (value, dump_blake3) = dump(w);
        let i = self.steps.len();
        self.steps.push(Recorded {
            i,
            t,
            input,
            outcome,
            events,
            state_hash: state_hash(w),
            record: None,
            dump_blake3,
            dump: i.is_multiple_of(CHECKPOINT).then_some(value),
        });
    }

    /// Advances to each live due event before `t`, one step each.
    fn due_events_before(&mut self, w: &mut World, t: i64) {
        loop {
            let next = w
                .queue()
                .iter()
                .find(|e| w.entry_status(e) == Ok(EntryStatus::Live))
                .map(|e| e.at_ms);
            match next {
                Some(at) if at < t && at > w.time_ms => self.record(w, at, Input::Advance),
                _ => break,
            }
        }
    }

    /// Runs one input at `t` and records it, or says why the engine refused it.
    fn run(&mut self, w: &mut World, t: i64, input: Input) -> Result<(), String> {
        match &input {
            Input::Advance => {
                let s = step(w, &Step::Advance, t, self.rules).map_err(|e| e.to_string())?;
                let events = events_json(&s.events)?;
                self.push(w, t, input, "advance".to_owned(), events);
            }
            Input::Command(c) => {
                let command = pre::command(c);
                let s =
                    step(w, &Step::Command(&command), t, self.rules).map_err(|e| e.to_string())?;
                let outcome = match &s.result {
                    Ok(_) => "accepted".to_owned(),
                    Err(r) => {
                        serde_json::to_string(&pre::rejection_back(*r).map_err(|e| e.to_string())?)
                            .unwrap()
                    }
                };
                let events = events_json(&s.events)?;
                self.push(w, t, input, outcome, events);
            }
            Input::Recall(f) => {
                // A recall is made at the World's time; it must be the step's.
                if w.time_ms != t {
                    return Err(format!(
                        "a recall at t={t}, but the World is at {}",
                        w.time_ms
                    ));
                }
                w.recall_fleet(*f).map_err(|e| e.to_string())?;
                self.push(w, t, input, "recalled".to_owned(), "[]".to_owned());
            }
        }
        Ok(())
    }

    /// Records one input at `t`; the recorder's inputs always run.
    fn record(&mut self, w: &mut World, t: i64, input: Input) {
        self.run(w, t, input).expect("the recorded input runs");
    }
}

fn read_golden(name: &str) -> Files {
    let dir = repo().join("tests/golden").join(name);
    let read = |f: &str| std::fs::read(dir.join(f)).unwrap();
    Files {
        start: read(FILES[0]),
        records: read(FILES[1]),
        manifest: read(FILES[2]),
    }
}

/// A golden's run: its start World, each record (preceded by the due events before it), then
/// the advance to its end.
fn golden_run(name: &str, rules: &Rules) -> (Header, Vec<Recorded>) {
    let files = read_golden(name);
    let manifest = files.manifest().unwrap();
    let build = fixture();
    let mut w = snapshot::decode(
        &files.start,
        &Expected {
            rules_version: rules.version,
            rules_hash: &rules.hash,
            engine_build: &build,
        },
    )
    .unwrap()
    .world;
    let header = Header {
        run: name.to_owned(),
        rules_version: rules.version,
        start_hash: state_hash(&w),
        start: dump(&w).0,
        economy: None,
    };
    let mut run = Run {
        rules,
        steps: Vec::new(),
    };
    let records: Vec<LogRecord> = files.records().unwrap();
    for r in &records {
        run.due_events_before(&mut w, r.game_time);
        let input = match (r.kind, &r.payload) {
            (RecordKind::Command, Payload::Command(c)) => {
                Input::Command(pre::command_back(c).unwrap())
            }
            (RecordKind::Advance, Payload::Empty) => Input::Advance,
            other => panic!("golden {name} record {}: unexpected {other:?}", r.seq),
        };
        run.record(&mut w, r.game_time, input);
        run.steps.last_mut().unwrap().record = Some(r.seq);
    }
    run.due_events_before(&mut w, manifest.end_ms);
    run.record(&mut w, manifest.end_ms, Input::Advance);
    let last = run.steps.len() - 1;
    run.steps[last].dump = Some(dump(&w).0);
    (header, run.steps)
}

/// Economy `n`: the determinism suite's command economy, run as `run_economy` runs it (an advance
/// to each stop, its planned recalls, then its commands), with an even stop every hour and every
/// due event between.
fn economy(n: u64) -> Economy {
    Economy {
        seed: mix(0x0ac1_e000 ^ n),
        planets: 2 + n % 5,
        fleets: n % 2 == 1,
        commands: COMMANDS,
    }
}

fn economy_run(n: u64, rules: &Rules) -> (Header, Vec<Recorded>) {
    let e = economy(n);
    let (mut w, recalls) = e.start(rules);
    let header = Header {
        run: format!("economy-{n:02}"),
        rules_version: rules.version,
        start_hash: state_hash(&w),
        start: dump(&w).0,
        economy: Some((e.seed, e.planets, e.fleets, e.commands)),
    };
    let mut run = Run {
        rules,
        steps: Vec::new(),
    };
    let script = e.script();
    let stops =
        voidforge_testkit::determinism::stops(SPAN_MS, EVEN_ADVANCES, &e.instants(&recalls));
    for t in stops {
        run.due_events_before(&mut w, t);
        run.record(&mut w, t, Input::Advance);
        // The recalls planned for this instant, as `recall_due` makes them, one step each.
        for r in recalls.iter().filter(|r| r.at_ms == t) {
            let moving = w
                .fleets
                .get(&r.fleet)
                .is_some_and(|f| matches!(f.state, FleetState::InTransit { .. }));
            if moving {
                run.record(&mut w, t, Input::Recall(r.fleet));
            }
        }
        for &(_, k) in script.iter().filter(|(at, _)| *at == t) {
            let command = pre::command_back(&e.command(k, &w, rules)).unwrap();
            run.record(&mut w, t, Input::Command(command));
        }
    }
    let last = run.steps.len() - 1;
    run.steps[last].dump = Some(dump(&w).0);
    (header, run.steps)
}

fn runs(rules: &Rules) -> Vec<(Header, Vec<Recorded>)> {
    let mut all: Vec<_> = golden::scenarios()
        .iter()
        .map(|s| golden_run(s.name, rules))
        .collect();
    all.extend((0..SEEDS).map(|n| economy_run(n, rules)));
    all
}

fn file_for(run: &str) -> PathBuf {
    oracle_dir().join(format!("{run}.jsonl"))
}

fn lines(header: &Header, steps: &[Recorded]) -> String {
    let mut out = serde_json::to_string(header).unwrap();
    out.push('\n');
    for s in steps {
        out.push_str(&serde_json::to_string(s).unwrap());
        out.push('\n');
    }
    out
}

/// Writes the recording. Run only at the commit the oracle's README names, by `just
/// oracle-record`; never to re-bless (the files are a regression suite, not a snapshot).
#[test]
#[ignore = "writes tests/oracle/pre-catalog/: just oracle-record"]
fn record() {
    assert_eq!(
        std::env::var("VOIDFORGE_ORACLE_RECORD").as_deref(),
        Ok("1"),
        "set VOIDFORGE_ORACLE_RECORD=1 to write the oracle"
    );
    std::fs::create_dir_all(oracle_dir()).unwrap();
    let recorded = std::fs::read_dir(oracle_dir())
        .unwrap()
        .any(|e| e.unwrap().path().extension().is_some_and(|x| x == "jsonl"));
    assert!(
        !recorded,
        "the oracle is already recorded and is never re-blessed; it is written once, into an empty directory"
    );
    let rules = v0_rules();
    for (header, steps) in runs(&rules) {
        std::fs::write(file_for(&header.run), lines(&header, &steps)).unwrap();
    }
}

fn read(run: &str) -> (Header, Vec<Recorded>) {
    let path = file_for(run);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (the oracle is checked in)", path.display()));
    let mut it = text.lines();
    let header: Header = serde_json::from_str(it.next().expect("a header line")).unwrap();
    let steps = it
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{run}: {e}")))
        .collect();
    (header, steps)
}

/// Compares a run with its recording: every field of every step, the step count, and that full
/// dumps sit exactly at the checkpoints. Names the first difference.
fn compare(
    run: &str,
    got: &(Header, Vec<Recorded>),
    want: &(Header, Vec<Recorded>),
    last: usize,
) -> Result<(), String> {
    fn same<T: PartialEq + std::fmt::Debug>(
        at: &str,
        what: &str,
        g: &T,
        w: &T,
    ) -> Result<(), String> {
        if g == w {
            Ok(())
        } else {
            Err(format!("{at}: {what} differs: got {g:?}, recorded {w:?}"))
        }
    }
    same(run, "the header", &got.0, &want.0)?;
    for (k, (g, w)) in got.1.iter().zip(&want.1).enumerate() {
        let at = format!("{run} step {k}");
        same(&at, "the index", &k, &w.i)?;
        same(&at, "the index", &g.i, &w.i)?;
        same(&at, "the time", &g.t, &w.t)?;
        same(&at, "the input", &g.input, &w.input)?;
        same(&at, "the record it runs", &g.record, &w.record)?;
        same(&at, "the outcome", &g.outcome, &w.outcome)?;
        same(&at, "the events", &g.events, &w.events)?;
        same(&at, "the state hash", &g.state_hash, &w.state_hash)?;
        same(&at, "the World dump hash", &g.dump_blake3, &w.dump_blake3)?;
        let checkpoint = k % CHECKPOINT == 0 || k == last;
        same(
            &at,
            "whether a dump is kept",
            &checkpoint,
            &w.dump.is_some(),
        )?;
        if let (Some(d), Some(g)) = (&w.dump, &g.dump) {
            same(&at, "the checkpoint dump", g, d)?;
        }
    }
    same(run, "the number of steps", &got.1.len(), &want.1.len())
}

/// Drives the engine from a recording alone: the start World from its header's dump, then each
/// recorded input at its recorded time. This is the replay later engines run (PR 2 maps the same
/// stream onto the catalog engine). Every step's dump is kept, for the comparison.
fn replay(
    header: &Header,
    steps: &[Recorded],
    rules: &Rules,
) -> Result<Vec<Recorded>, (Vec<Recorded>, String)> {
    replay_with(header, steps, rules, |_, _| {})
}

/// [`replay`], with `tamper` changing the engine's World before each step runs: the negative
/// tests' hook.
fn replay_with(
    header: &Header,
    steps: &[Recorded],
    rules: &Rules,
    mut tamper: impl FnMut(usize, &mut World),
) -> Result<Vec<Recorded>, (Vec<Recorded>, String)> {
    let fail = |what: String| (vec![], format!("{}: {what}", header.run));
    let start: pre::World = serde_json::from_str(&header.start)
        .map_err(|e| fail(format!("the start World does not load: {e}")))?;
    if pre_state_hash(&start) != header.start_hash || pre_dump(&start).0 != header.start {
        return Err(fail("the start World is not its recorded hash".to_owned()));
    }
    let mut w = pre::world(&start)
        .map_err(|e| fail(format!("the catalog engine refuses the start World: {e}")))?;
    if pre::world_back(&w).as_ref() != Ok(&start) {
        return Err(fail(
            "the start World does not map back to itself".to_owned(),
        ));
    }
    let mut run = Run {
        rules,
        steps: Vec::new(),
    };
    for (k, s) in steps.iter().enumerate() {
        tamper(k, &mut w);
        if let Err(e) = run.run(&mut w, s.t, s.input.clone()) {
            let message = format!(
                "{} step {}: the engine refused it: {e}",
                header.run,
                run.steps.len()
            );
            return Err((run.steps, message));
        }
        let got = run.steps.last_mut().unwrap();
        got.record = s.record;
        got.dump = Some(dump(&w).0);
    }
    Ok(run.steps)
}

/// The oracle's own catalog: today's v0 in the new format, never today's `rules/`.
fn oracle_rules_dir() -> PathBuf {
    repo().join("tests/oracle/pre-catalog-rules")
}

/// The oracle's rules: its own catalog, loaded as serve loads a set.
fn frozen_rules() -> Rules {
    voidforge_rules::load(&oracle_rules_dir())
        .expect("the oracle's catalog loads")
        .rules
}

/// Checks a recording on the engine this is built with. A step the engine refuses is reported
/// after the steps before it are compared, so the first step that differs is the one named.
fn check(want: &(Header, Vec<Recorded>), rules: &Rules) -> Result<(), String> {
    let last = want.1.len().saturating_sub(1);
    match replay(&want.0, &want.1, rules) {
        Ok(got) => compare(&want.0.run, &(want.0.clone(), got), want, last),
        Err((got, refused)) => {
            let n = got.len();
            compare(
                &want.0.run,
                &(want.0.clone(), got),
                &(want.0.clone(), want.1[..n].to_vec()),
                last,
            )
            .and(Err(refused))
        }
    }
}

/// The engine, driven from each recorded stream, reproduces every recorded step: the
/// preservation check later engines must pass.
#[test]
fn the_engine_driven_from_the_recording_reproduces_it() {
    let rules = frozen_rules();
    for (header, _) in runs(&rules) {
        let want = read(&header.run);
        check(&want, &rules).unwrap();
    }
}

/// Today's scenarios, run again, are the recording: the recording is faithful to what they do
/// (PR 0's proof that it recorded the right runs).
#[test]
fn todays_scenarios_are_the_recording() {
    let rules = v0_rules();
    // The recorder runs on today's v0, the replay on the oracle's catalog: here, and only here,
    // are they the same rules. A later legitimate change to rules/v0/ fails this test, not the
    // replay (QA's PR 0 note).
    assert_eq!(frozen_rules(), rules, "today's v0 is the oracle's rules");
    for (header, steps) in runs(&rules) {
        let name = header.run.clone();
        let want = read(&name);
        let last = want.1.len().saturating_sub(1);
        compare(&name, &(header, steps), &want, last).unwrap();
    }
}

/// The rules the oracle was recorded under: a frozen copy of today's `rules/v0.toml`, pinned by
/// its BLAKE3, so later changes to `rules/` never move the proof.
const RULES_COPY_BLAKE3: &str = "a20ced879a60a906e665c1211ee499fc89e992e8c9cdd3ec826bdac2683e3007";

/// The oracle's catalog's `vf-rules-hash/1` (D-091).
const ORACLE_RULES_HASH: &str = "abe40f51465150c6b42b1d1c6b41f7f61e81ebd4423d2871bcb6fbb6ad31dec8";

#[test]
fn the_oracles_rules_are_frozen() {
    let copy = std::fs::read(oracle_dir().join("rules-v0.toml")).unwrap();
    assert_eq!(hex(blake3::hash(&copy).as_bytes()), RULES_COPY_BLAKE3);
    // The catalog the replay runs on is pinned, and is the recording's rules value for value:
    // the frozen file, read by the legacy test parser (which has no pin).
    let loaded = voidforge_rules::load(&oracle_rules_dir()).unwrap();
    assert_eq!(hex(&loaded.hash), ORACLE_RULES_HASH);
    let legacy = voidforge_rules::parse(&String::from_utf8(copy).unwrap()).unwrap();
    assert_eq!(
        Rules {
            hash: [0; 32],
            ..loaded.rules
        },
        legacy
    );
}

/// The recording's bytes: BLAKE3 over every file's name and bytes, sorted by name, each as a
/// length-prefixed name then a length-prefixed body. A re-record or a hand edit changes it, and
/// so needs this line changed in review (review-r1's R1-1 on fdc2953).
const ORACLE_BLAKE3: &str = "55ba6a53a4d8e26e13747526264e9fa29fdf05f95ae54f9b27137b92c568564d";

fn oracle_content_hash() -> String {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(oracle_dir())
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    let mut h = blake3::Hasher::new();
    for (name, bytes) in &files {
        h.update(&(name.len() as u64).to_le_bytes());
        h.update(name.as_bytes());
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    hex(h.finalize().as_bytes())
}

#[test]
fn the_oracle_is_unchanged() {
    assert_eq!(oracle_content_hash(), ORACLE_BLAKE3);
}

/// The oracle holds exactly the runs it should, and every run is substantial.
#[test]
fn the_oracle_is_complete() {
    let mut names: Vec<String> = std::fs::read_dir(oracle_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".jsonl"))
        .collect();
    names.sort();
    let mut want: Vec<String> = golden::scenarios()
        .iter()
        .map(|s| format!("{}.jsonl", s.name))
        .chain((0..SEEDS).map(|n| format!("economy-{n:02}.jsonl")))
        .collect();
    want.sort();
    assert_eq!(names, want);
    // Across the economies, every event kind and every action occurs.
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..SEEDS {
        let (_, steps) = read(&format!("economy-{n:02}"));
        for st in &steps {
            for kind in [
                "BuildingCompleted",
                "ShipCompleted",
                "DemolitionCompleted",
                "FleetArrived",
                "PlanetColonized",
                "ColonizationFailed",
                "CargoUnloaded",
                "FleetRemoved",
                "FleetReturned",
            ] {
                if st.events.contains(&format!("\"{kind}\"")) {
                    seen.insert(kind.to_owned());
                }
            }
            if let Input::Command(c) = &st.input {
                let action = serde_json::to_string(&c.action).unwrap();
                seen.insert(action.split('"').nth(1).unwrap_or("").to_owned());
            }
        }
        let commands = steps
            .iter()
            .filter(|s| matches!(s.input, Input::Command(_)))
            .count();
        assert_eq!(commands, COMMANDS as usize, "economy-{n:02}'s commands");
        assert!(
            steps.iter().any(|s| s.outcome == "accepted")
                && steps
                    .iter()
                    .any(|s| { matches!(s.input, Input::Command(_)) && s.outcome != "accepted" }),
            "economy-{n:02} has accepted and rejected commands"
        );
    }
    assert_eq!(
        seen.len(),
        9 + 11,
        "every event kind and action occurs: {seen:?}"
    );
}

/// Every recorded field is checked: changing any one of them, in any step, fails the check at
/// that step (review-r2's HIGH on fdc2953: a step's time had been ignored).
#[test]
fn a_change_to_any_recorded_field_fails_at_its_step() {
    let rules = frozen_rules();
    for run in ["start-and-build", "economy-01"] {
        let want = read(run);
        check(&want, &rules).unwrap();
        let n = want.1.len();
        let recall = want
            .1
            .iter()
            .position(|s| matches!(s.input, Input::Recall(_)));
        let command = want
            .1
            .iter()
            .position(|s| matches!(s.input, Input::Command(_)))
            .unwrap();
        type Mutation = (&'static str, usize, fn(&mut Recorded));
        let mut mutations: Vec<Mutation> = vec![
            ("t", 0, |s| s.t += 1),
            ("t", n / 2, |s| s.t += 1),
            ("t", n - 1, |s| s.t -= 1),
            ("i", n / 2, |s| s.i += 1),
            ("input", n / 2, |s| s.input = Input::Advance),
            ("input", command, |s| s.input = Input::Advance),
            ("outcome", command, |s| s.outcome.push('x')),
            ("events", n / 2, |s| s.events = "[\"x\"]".to_owned()),
            ("state_hash", n / 2, |s| s.state_hash = "0".repeat(64)),
            ("dump_blake3", n / 2, |s| s.dump_blake3 = "0".repeat(64)),
            ("record", command, |s| {
                s.record = Some(s.record.unwrap_or(0) + 1)
            }),
            ("dump", 0, |s| s.dump.as_mut().unwrap().push(' ')),
            ("dump", n / 2, |s| s.dump = Some("{}".to_owned())),
            ("dump", n - 1, |s| s.dump = None),
        ];
        if let Some(k) = recall {
            mutations.push(("t", k, |s| s.t += 1));
        }
        for (field, k, mutate) in mutations {
            let mut changed = want.clone();
            mutate(&mut changed.1[k]);
            if changed == want {
                continue;
            }
            if field == "record" {
                // A record's seq is metadata, not an engine input: the golden's blessed manifest
                // checks it (and an economy has none).
                if !run.starts_with("economy-") {
                    assert!(
                        manifest_check(run, &changed).is_err(),
                        "{run}: record at step {k}"
                    );
                }
                continue;
            }
            let message =
                check(&changed, &rules).expect_err(&format!("{run}: {field} at step {k}"));
            assert!(
                message.contains(&format!("{run} step {k}")),
                "{run}: {field} at step {k}: {message}"
            );
        }
        // The header: its start World, and its hash.
        let mut changed = want.clone();
        changed.0.start_hash = "0".repeat(64);
        assert!(check(&changed, &rules).is_err(), "{run}: the start hash");
        let mut changed = want.clone();
        changed.0.start = changed
            .0
            .start
            .replacen("\"time_ms\":0", "\"time_ms\":1", 1);
        assert!(check(&changed, &rules).is_err(), "{run}: the start World");
        // A step removed, or one added, at the end.
        let mut changed = want.clone();
        changed.1.pop();
        assert!(check(&changed, &rules).is_err(), "{run}: a step removed");
    }
}

/// A golden run's recording against its golden's blessed manifest: the same records, at the same
/// times, and the same end. Since format 2 (D-091) the manifest's hashes are the catalog World's,
/// and the recording's are format 1, so the hashes are tied through today's engine instead:
/// `todays_scenarios_are_the_recording` (format 1, every step) and
/// [`the_golden_runs_match_their_blessed_manifests`] (format 2, through `verify_golden`).
fn manifest_check(name: &str, recording: &(Header, Vec<Recorded>)) -> Result<(), String> {
    let manifest = read_golden(name).manifest().unwrap();
    let (_, steps) = recording;
    let fail = |what: &str| Err(format!("{name}: {what} differs from the golden's manifest"));
    let at_records: Vec<(i64, i64)> = steps
        .iter()
        .filter_map(|st| st.record.map(|seq| (seq, st.t)))
        .collect();
    let blessed: Vec<(i64, i64)> = manifest
        .records
        .iter()
        .map(|c| (c.seq, c.game_time))
        .collect();
    if at_records != blessed {
        return fail("the record checkpoints");
    }
    if steps.last().unwrap().t != manifest.end_ms {
        return fail("the end");
    }
    Ok(())
}

/// The goldens' own manifests, blessed by the host, agree with the oracle: the recording runs
/// the manifest's records at its times, and the engine that reproduces the recording reproduces
/// every hash the manifest blessed. So the recording is tied to the goldens, not only to itself.
#[test]
fn the_golden_runs_match_their_blessed_manifests() {
    let rules = v0_rules();
    for s in golden::scenarios() {
        manifest_check(s.name, &read(s.name)).unwrap();
        voidforge_store::golden::verify_golden(&read_golden(s.name), &rules)
            .unwrap_or_else(|e| panic!("{}: {e}", s.name));
    }
}

/// The step check (§2.7's negative tests): one field of each kind changed in the engine's World
/// just before a step (a stock's remainder, a timer, a counter, an id order) fails the check at
/// that step. A dropped field would fail the frozen types; an altered one fails the bytes.
#[test]
fn a_change_to_the_engines_world_fails_at_its_step() {
    let rules = frozen_rules();
    let want = read("economy-03");
    let k = want.1.len() / 2;
    type Tamper = (&'static str, fn(&mut World));
    let tampers: [Tamper; 4] = [
        ("a remainder", |w| {
            let p = w.planets.values_mut().next().unwrap();
            let q = p.stocks[&voidforge_testkit::v0::ORE];
            let r = (q.remainder() + 1) % voidforge_core::quantity::MS_PER_HOUR;
            let q = voidforge_core::quantity::Quantity::from_parts(
                q.value_g(),
                q.rate_g_per_h(),
                r,
                q.checkpoint_ms(),
            )
            .unwrap();
            p.stocks.insert(voidforge_testkit::v0::ORE, q);
        }),
        ("a timer", |w| {
            let f = w.fleets.values_mut().find_map(|f| match &mut f.state {
                FleetState::InTransit { arrives_at_ms, .. } => Some(arrives_at_ms),
                _ => None,
            });
            *f.expect("economy-03 has a fleet flying at its middle step") += 1;
        }),
        ("a counter", |w| w.next_id += 1),
        ("an id order", |w| w.homeworld_candidates.reverse()),
    ];
    for (what, tamper) in tampers {
        let got = replay_with(&want.0, &want.1, &rules, |i, w| {
            if i == k {
                tamper(w);
            }
        });
        let message = match got {
            Ok(got) => compare(&want.0.run, &(want.0.clone(), got), &want, want.1.len() - 1)
                .expect_err(&format!("{what} must be caught")),
            Err((_, refused)) => refused,
        };
        assert!(
            message.contains(&format!("economy-03 step {k}")),
            "{what}: {message}"
        );
    }
}

/// A truncated file, or one whose dumps are not the recorded bytes, fails: never read as a
/// shorter or an equal recording.
#[test]
fn a_truncated_or_noncanonical_oracle_file_fails() {
    let rules = frozen_rules();
    let text = std::fs::read_to_string(file_for("start-and-build")).unwrap();
    // Cut inside the last line: that line is not a step.
    let cut = &text[..text.len() - 20];
    let last = cut.lines().last().unwrap();
    assert!(serde_json::from_str::<Recorded>(last).is_err());
    // The start dump re-serialized with other whitespace: the same World, other bytes.
    let mut want = read("start-and-build");
    let value: serde_json::Value = serde_json::from_str(&want.0.start).unwrap();
    want.0.start = serde_json::to_string_pretty(&value).unwrap();
    assert!(
        check(&want, &rules)
            .unwrap_err()
            .contains("not its recorded hash")
    );
    // A checkpoint dump with its keys in another order.
    let mut want = read("start-and-build");
    let d = want.1[0].dump.clone().unwrap();
    let mut value: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&d).unwrap();
    let first = value.keys().next().unwrap().clone();
    let moved = value.remove(&first).unwrap();
    value.insert(first, moved);
    want.1[0].dump = Some(serde_json::to_string(&value).unwrap());
    assert!(check(&want, &rules).unwrap_err().contains("step 0"));
}

/// Every building state and fleet state passes through the mapping in the recording's own
/// checkpoint dumps, each compared byte for byte.
#[test]
fn the_dumps_hold_every_building_and_fleet_state() {
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..SEEDS {
        let (header, steps) = read(&format!("economy-{n:02}"));
        for d in std::iter::once(&header.start).chain(steps.iter().filter_map(|s| s.dump.as_ref()))
        {
            for state in [
                "\"UnderConstruction\"",
                "\"Operational\"",
                "\"Demolishing\"",
                "\"Stationed\"",
                "\"InTransit\"",
                "\"Returning\"",
            ] {
                if d.contains(state) {
                    seen.insert(state);
                }
            }
        }
    }
    assert_eq!(seen.len(), 6, "{seen:?}");
}

/// D-091: the dev universe's seed (`just seed`'s defaults on Rules v0, D-043) is the same World
/// as before the catalog. Its state hash changed only because the World's bytes did (string ids,
/// maps): mapped back through the frozen types, it hashes to the pre-catalog pin, and the new
/// pin is its format-2 hash.
#[test]
fn the_dev_seed_is_the_pre_catalog_world() {
    const SEED: u64 = 20_261_018;
    const PRE_CATALOG: &str = "63185376ae382891972632b6f15eb52cf87816dbce27a20a48c2efa23ea487f5";
    const CATALOG: &str = "33b0063ef1052cbe9797cde66bdca5ceb12761f3b78f53c5eb7c453037adda4e";
    let world = voidforge_worldgen::generate(SEED, 100, &frozen_rules()).unwrap();
    assert_eq!(pre_state_hash(&back(&world)), PRE_CATALOG);
    assert_eq!(hex(&snapshot::state_hash(&world).unwrap()), CATALOG);
}
