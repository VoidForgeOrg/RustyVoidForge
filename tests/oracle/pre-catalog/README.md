# The pre-catalog preservation oracle

Recorded by today's engine before slice 72 moves the engine onto the data-driven catalog. Decision log D-089; the design is in slice 72's PROPOSAL.md, §2.7.

- **Recorded at:** main 537781c, by `just oracle-record` (`crates/voidforge-store/tests/oracle.rs`, the ignored `record` test).
- **Rules:** Rules v0. `rules-v0.toml` is a frozen copy of that commit's `rules/v0.toml`, and the test pins its BLAKE3.
- **Never re-blessed.** The recorder writes only into an empty directory. These files are a regression suite, not a snapshot. A later engine must reproduce them, or say exactly why not.

## What's here

70 runs, one JSON Lines file each:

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

- `todays_engine_reproduces_the_oracle` replays every run on the engine it's built with and compares every step: input, outcome, events, state hash, dump hash, and the checkpoint dumps. In PR 0 this proves the recording is faithful. From slice 72 PR 2 on, it is the preservation proof, through a strict mapping into frozen copies of today's types.
- `the_golden_runs_match_their_blessed_manifests` checks that the state hash after each golden record, and at the end, equals the golden's own blessed manifest.
- `the_oracle_is_complete` checks that all 70 runs are present, each economy has all its commands with both accepted and rejected outcomes, and every event kind and every action occurs.
- `the_oracles_rules_are_frozen` checks the rules copy's pin.
- `a_changed_recording_fails_at_its_step` is a negative test: a tampered step fails, naming that step.
