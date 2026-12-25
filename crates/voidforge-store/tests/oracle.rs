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

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use voidforge_core::command::Command;
use voidforge_core::rules::Rules;
use voidforge_core::state::{EntryStatus, FleetId, FleetState, World};
use voidforge_store::golden::{FILES, Files, fixture};
use voidforge_store::log::{LogRecord, Payload, RecordKind};
use voidforge_store::replay::{Step, step};
use voidforge_store::snapshot::{self, Expected};
use voidforge_testkit::determinism::{Economy, mix};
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

/// The World's lossless JSON dump and its BLAKE3.
fn dump(w: &World) -> (String, String) {
    let text = serde_json::to_string(w).expect("a live world serializes");
    let hash = hex(blake3::hash(text.as_bytes()).as_bytes());
    (text, hash)
}

fn state_hash(w: &World) -> String {
    hex(&snapshot::state_hash(w).expect("a live world hashes"))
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
                Some(at) if at < t && at > w.time_ms => self.run(w, at, Input::Advance),
                _ => break,
            }
        }
    }

    /// Runs one input at `t` and records it.
    fn run(&mut self, w: &mut World, t: i64, input: Input) {
        match &input {
            Input::Advance => {
                let s = step(w, &Step::Advance, t, self.rules).expect("the advance runs");
                let events = serde_json::to_string(&s.events).unwrap();
                self.push(w, t, input, "advance".to_owned(), events);
            }
            Input::Command(c) => {
                let s = step(w, &Step::Command(c), t, self.rules).expect("the command runs");
                let outcome = match &s.result {
                    Ok(_) => "accepted".to_owned(),
                    Err(r) => serde_json::to_string(r).unwrap(),
                };
                let events = serde_json::to_string(&s.events).unwrap();
                self.push(w, t, input, outcome, events);
            }
            Input::Recall(f) => {
                w.recall_fleet(*f).expect("the recall runs");
                self.push(w, t, input, "recalled".to_owned(), "[]".to_owned());
            }
        }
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
            (RecordKind::Command, Payload::Command(c)) => Input::Command(c.clone()),
            (RecordKind::Advance, Payload::Empty) => Input::Advance,
            other => panic!("golden {name} record {}: unexpected {other:?}", r.seq),
        };
        run.run(&mut w, r.game_time, input);
        run.steps.last_mut().unwrap().record = Some(r.seq);
    }
    run.due_events_before(&mut w, manifest.end_ms);
    run.run(&mut w, manifest.end_ms, Input::Advance);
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
        run.run(&mut w, t, Input::Advance);
        // The recalls planned for this instant, as `recall_due` makes them, one step each.
        for r in recalls.iter().filter(|r| r.at_ms == t) {
            let moving = w
                .fleets
                .get(&r.fleet)
                .is_some_and(|f| matches!(f.state, FleetState::InTransit { .. }));
            if moving {
                run.run(&mut w, t, Input::Recall(r.fleet));
            }
        }
        for &(_, k) in script.iter().filter(|(at, _)| *at == t) {
            let command = e.command(k, &w);
            run.run(&mut w, t, Input::Command(command));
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

/// Compares a run with its recording, naming the first step that differs and how.
fn compare(run: &str, got: &(Header, Vec<Recorded>), want: &(Header, Vec<Recorded>)) {
    assert_eq!(got.0, want.0, "{run}: the header (start world) differs");
    for (g, w) in got.1.iter().zip(&want.1) {
        let at = format!("{run} step {} at t={}", w.i, w.t);
        assert_eq!(g.input, w.input, "{at}: the input");
        assert_eq!(g.record, w.record, "{at}: the record it runs");
        assert_eq!(g.outcome, w.outcome, "{at}: the outcome");
        assert_eq!(g.events, w.events, "{at}: the events");
        assert_eq!(g.state_hash, w.state_hash, "{at}: the state hash");
        assert_eq!(g.dump_blake3, w.dump_blake3, "{at}: the World dump");
        if let Some(d) = &w.dump {
            assert_eq!(g.dump.as_ref(), Some(d), "{at}: the checkpoint dump");
        }
    }
    assert_eq!(got.1.len(), want.1.len(), "{run}: the number of steps");
}

/// Today's engine reproduces its own recording: the recording is faithful (PR 0's proof).
#[test]
fn todays_engine_reproduces_the_oracle() {
    let rules = v0_rules();
    for (header, steps) in runs(&rules) {
        let name = header.run.clone();
        let want = read(&name);
        compare(&name, &(header, steps), &want);
    }
}

/// The rules the oracle was recorded under: a frozen copy of today's `rules/v0.toml`, pinned by
/// its BLAKE3, so later changes to `rules/` never move the proof.
const RULES_COPY_BLAKE3: &str = "a20ced879a60a906e665c1211ee499fc89e992e8c9cdd3ec826bdac2683e3007";

#[test]
fn the_oracles_rules_are_frozen() {
    let copy = std::fs::read(oracle_dir().join("rules-v0.toml")).unwrap();
    assert_eq!(hex(blake3::hash(&copy).as_bytes()), RULES_COPY_BLAKE3);
    // Today, the copy is rules/v0.toml byte for byte, so the recording's rules (testkit's v0)
    // are the copy's.
    assert_eq!(copy, std::fs::read(repo().join("rules/v0.toml")).unwrap());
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

/// A recording that has been tampered with fails, at the step that was changed.
#[test]
fn a_changed_recording_fails_at_its_step() {
    let rules = v0_rules();
    let (header, steps) = golden_run("start-and-build", &rules);
    let mut want = read("start-and-build");
    let k = want.1.len() / 2;
    want.1[k].dump_blake3 = "0".repeat(64);
    let message = std::panic::catch_unwind(|| compare("start-and-build", &(header, steps), &want))
        .expect_err("a changed dump hash must fail");
    let message = message
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(
        message.contains(&format!("step {k} ")) && message.contains("the World dump"),
        "{message}"
    );
}

/// The goldens' own manifests, blessed by the host, agree with the oracle: after each record the
/// state hash is the manifest's checkpoint, and the end is its end hash. So the recording is
/// tied to the goldens, not only to itself.
#[test]
fn the_golden_runs_match_their_blessed_manifests() {
    for s in golden::scenarios() {
        let manifest = read_golden(s.name).manifest().unwrap();
        let (header, steps) = read(s.name);
        assert_eq!(
            header.start_hash, manifest.start_hash,
            "{}: the start",
            s.name
        );
        let at_records: Vec<(i64, &str)> = steps
            .iter()
            .filter_map(|st| st.record.map(|seq| (seq, st.state_hash.as_str())))
            .collect();
        let blessed: Vec<(i64, &str)> = manifest
            .records
            .iter()
            .map(|c| (c.seq, c.state_hash.as_str()))
            .collect();
        assert_eq!(at_records, blessed, "{}: the record checkpoints", s.name);
        let last = steps.last().unwrap();
        assert_eq!(
            (last.t, last.state_hash.as_str()),
            (manifest.end_ms, manifest.end_hash.as_str()),
            "{}: the end",
            s.name
        );
    }
}
