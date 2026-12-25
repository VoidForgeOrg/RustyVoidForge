# The pre-catalog preservation oracle

Recorded by today's engine before slice 72 moves the engine onto the data-driven catalog. Decision log D-089; the design is in slice 72's PROPOSAL.md, §2.7.

- **Recorded at:** main 537781c, by `just oracle-record` (`crates/voidforge-store/tests/oracle.rs`, the ignored `record` test).
- **Rules:** Rules v0. `rules-v0.toml` is a frozen copy of that commit's `rules/v0.toml`, and the test pins its BLAKE3.
- **Never re-blessed.** The recorder writes only into an empty directory. These files are a regression suite, not a snapshot. A later engine must reproduce them, or say exactly why not.

## What's here

70 runs, one JSON Lines file each: 17,546 steps, plus one header line per run.

- **Six golden runs** (`start-and-build.jsonl` and the rest). Each is the golden's start World and its records in order, with every live due event between them as its own advance, then the advance to the golden's end.
- **64 economy runs** (`economy-00.jsonl` to `economy-63.jsonl`). Each is the determinism suite's command economy: 165 commands over 100 hours.
  - The seeds are `mix(0x0ac1e000 ^ n)`, with 2 to 6 planets, and fleets on odd n.
  - Each stop runs as `run_economy` runs it: the advance, the planned recalls, then the commands.
  - There's a stop every hour, and every live due event between stops is its own advance.

The first line of a file is its header: the run, the rules version, the start World's state hash and its full JSON dump, and the economy's parameters. Each later line is one step:

- `i` and `t`: the step's index, and the game time it ran at;
- `input`: `advance`, a command, or a recall;
- `outcome`: `advance`, `accepted`, `recalled`, or the rejection;
- `events`: every domain event, as JSON text;
- `state_hash`: the format-1 state hash, BLAKE3 over the World's postcard bytes;
- `dump_blake3`: the BLAKE3 of the World's lossless JSON dump (serde_json of `World`: every field, including quantity remainders, the event queue, `next_id` and the homeworld candidate order);
- `dump`: the dump itself, at step 0, every 100th step and the last step;
- `record`: on a golden's steps that run one of its records, the record's seq.

Every step's dump is checked through its hash. Storing every dump in full would take over 100 MB.

## What checks it

- `the_engine_driven_from_the_recording_reproduces_it` is the preservation check. It drives the engine from the recording alone:
  - It loads the start World from the header's dump (serde_json, through `World`'s validating `Deserialize`), and checks it against the header's hashes.
  - It runs each recorded input at its recorded time under the frozen `rules-v0.toml`, never today's `rules/`, and never a regenerated scenario.
  - It compares every field of every step: index, time, input, outcome, events, state hash, dump hash, and which steps keep a dump. A step the engine refuses is reported after the steps before it are compared.
- `todays_scenarios_are_the_recording` regenerates today's golden and economy runs and compares them to the recording. This shows the recording is of the right runs. It belongs to PR 0, and PR 2 may drop it.
- `a_change_to_any_recorded_field_fails_at_its_step` is the mutation test. On a golden run and an economy, changing a step's time (first, middle, last, a recall), index, input, outcome, events, either hash or a dump fails at that step. Changing the start World, the start hash or the step count fails too. A record seq is checked by the golden's manifest.
- `the_oracle_is_unchanged` pins the BLAKE3 over every file's name and bytes. A re-record or a hand edit needs that one source line changed, in review.
- `the_golden_runs_match_their_blessed_manifests` checks that the state hash after each golden record, and at the end, equals the golden's own blessed manifest.
- `the_oracle_is_complete` checks that all 70 runs are present, each economy has all its commands with both accepted and rejected outcomes, and every event kind and every action occurs.
- `the_oracles_rules_are_frozen` checks the rules copy's pin, and that the copy parses to the same rules as testkit's v0, which the recorder ran on.

## What PR 2 must do

Here the replay runs on today's engine, with today's `World` and `Command` types, and the frozen rules read by today's single-file parser. PR 2 changes the engine's types and its rules. It must therefore:
- **Keep frozen copies of today's types,** for reading these files: the World, commands, events and rejections.
- **Map them by a strict, test-only id mapping** onto the catalog engine, with that mapping's negative tests.
- **Load the frozen rules** through the oracle's own catalog in the new format, pinned in rules/LOCK.
- **Run the same stream:** the same inputs at the same times, comparing every field.

The comparison and the mutation test carry over unchanged.
