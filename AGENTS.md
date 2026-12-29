# Voidforge: agent guide

Voidforge is a persistent space strategy MMO built as a headless, deterministic discrete-event engine behind an open API. This repository is the Rust implementation of the MVP. The repository root is the cargo workspace.

## Sources of truth

The documents decide; code follows them. If code and documents disagree, stop and raise the question rather than guess, and land the document change before the code.

- [Voidforge MVP Game Design](docs/Voidforge%20MVP%20Game%20Design.md): the rules of the game, including Rules v0.
- [Voidforge Architectural Design](docs/Voidforge%20Architectural%20Design.md): engine behavior, determinism rules, persistence and the API.
- [Voidforge Technical Plan](docs/Voidforge%20Technical%20Plan.md): stack, crate layering, phases, work packages and the [Agent factory rules](docs/Voidforge%20Technical%20Plan.md#agent-factory-rules).
- [Voidforge Technical Plan: Iteration 2](docs/Voidforge%20Technical%20Plan%20Iteration%202.md): Phases 6 and 7, registration and telemetry, under the same Agent factory rules.
- [Decision log](docs/decision-log.md): every team decision, including each new dependency.
- [Version table](docs/versions.md): pinned toolchain, tools and dependency versions.

## How work lands

- One work package from the Technical Plan is one pull request, and its title starts with the package ID (for example `P1.4: ...`). Packages run one at a time, in ID order.
- Each package is one increment on a working main: existing checks stay green and the package's "Done when" row is proven.
- Contracts land first: a package that adds public types or traits merges before the packages that use them.
- A new dependency, a change to a row of the Technical Plan's Decisions table, or a clarification of a document needs an entry in the [decision log](docs/decision-log.md). A new or changed version also goes in the [version table](docs/versions.md).
- Use the [pull request template](.github/pull_request_template.md).

## Workspace layering

Twelve crates in three layers; dependencies only point down. Each crate's `AGENTS.md` gives its purpose, allowed dependencies, invariants and test commands. The table in [Project layering](docs/Voidforge%20Technical%20Plan.md#project-layering) is the authority.

| Crate | Kind | May depend on (workspace) |
| --- | --- | --- |
| [voidforge-core](crates/voidforge-core/AGENTS.md) | library | none; runtime crates serde and thiserror only, test-only dev-dependencies allowed |
| [voidforge-rules](crates/voidforge-rules/AGENTS.md) | library | core |
| [voidforge-testkit](crates/voidforge-testkit/AGENTS.md) | library, dev only | core, rules |
| [voidforge-worldgen](crates/voidforge-worldgen/AGENTS.md) | library | core, rules |
| [voidforge-store](crates/voidforge-store/AGENTS.md) | library | core |
| [voidforge-host](crates/voidforge-host/AGENTS.md) | library | core, store, telemetry |
| [voidforge-api-types](crates/voidforge-api-types/AGENTS.md) | library | none |
| [voidforge-telemetry](crates/voidforge-telemetry/AGENTS.md) | library | none |
| [voidforge-server](crates/voidforge-server/AGENTS.md) | binary | host, store, rules, worldgen, api-types, telemetry |
| [voidforge-web](crates/voidforge-web/AGENTS.md) | binary | api-types, telemetry only |
| [voidforge-bots](crates/voidforge-bots/AGENTS.md) | binary | api-types, telemetry |
| [voidforge-replay](crates/voidforge-replay/AGENTS.md) | binary | core, rules, store, telemetry |

Only `voidforge-host` changes the live `World`. `voidforge-replay` and tests also drive the core's state-changing entry points, offline and never against live state, and host recovery and replay share one function for turning a log record into a core call (P2.5). Only the binaries talk to the outside world, and each starts by calling `voidforge_telemetry::init` ([D-016](docs/decision-log.md#d-016-telemetry-bootstrap)). `voidforge-web` and `voidforge-bots` reach the server over HTTP alone.

`members = ["crates/*"]` makes every folder under `crates/` a workspace member, so anything placed there is built with the workspace.

## Commands

Run from the repository root. `rust-toolchain.toml` selects the pinned toolchain, and the [version table](docs/versions.md) has the tool versions CI uses. These are the commands CI runs ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)), so a red check reproduces locally.

| CI job | Command |
| --- | --- |
| changes | `.github/scripts/check-no-managed-blocks.sh`, `.github/scripts/test-docs-only.sh`, then `.github/scripts/docs-only.sh`: the docs-only fast path. Every other job runs unless `changes` succeeded and found only docs (`*.md`, or anything under `docs/`), and then they all skip, which counts as passed for a required check ([D-068](docs/decision-log.md#d-068-the-docs-only-ci-fast-path)) |
| lint | `.github/scripts/check-no-managed-blocks.sh` |
| lint | `.github/scripts/test-check-no-managed-blocks.sh` |
| lint | `.github/scripts/check-dex-parity.sh` and its cases, `.github/scripts/test-check-dex-parity.sh`: the CI dex config is the local one plus exactly the password grant ([D-052](docs/decision-log.md#d-052-the-end-to-end-scenario-the-bots-and-the-e2e-job)) |
| lint | `cargo fmt --all --check` |
| lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| lint | `python3 tests/guardrails/check_no_floats.py` |
| lint | `python3 tests/guardrails/check_web_deps.py` |
| lint | `python3 tests/guardrails/run_fixtures.py`, which proves the determinism bans and the web check with fixtures ([tests/guardrails](tests/guardrails/README.md)) |
| supply-chain | `cargo deny check`, which needs [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) |
| test | `cargo nextest run --workspace --locked`, which needs [cargo-nextest](https://nexte.st) |
| determinism | `.github/scripts/determinism.sh`: the determinism suite, then the two-process double run ([D-024](docs/decision-log.md#d-024-determinism-suite-canonical-bytes-and-the-two-process-run)) |
| database | `.github/scripts/check-migrations-only-add.sh <base>` and its cases, `.github/scripts/test-check-migrations-only-add.sh` ([D-034](docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)) |
| database | `.github/scripts/test-database-lock.sh` against a Postgres service: the database stage's lock refuses a stale holder and keeps out a second run ([D-044](docs/decision-log.md#d-044-phase-2-gate-repair-verification-failures-the-record-pin-the-database-stage-lock-and-the-epoch)) |
| database | `.github/scripts/database.sh` against a Postgres service: the migrations on an empty database twice, `cargo sqlx prepare --check`, then the Postgres tests of store and host; needs [sqlx-cli](docs/versions.md) |
| e2e | `.github/scripts/e2e.sh` against compose's Postgres and dex with the CI config: bots play the scenario through the API against a fresh universe and the real `serve` ([D-052](docs/decision-log.md#d-052-the-end-to-end-scenario-the-bots-and-the-e2e-job)), then `.github/scripts/device-login.py`: the terminal login through dex's device code flow, approved through dex's own pages ([D-053](docs/decision-log.md#d-053-terminal-login-the-device-code-flow-and-the-saved-login)) |
| e2e | `cargo nextest run -p voidforge-server --test it --locked --run-ignored only -E 'test(/^dex::/)'`: the token checks against the real dex ([D-046](docs/decision-log.md#d-046-token-checks)) |

`cargo build` builds everything. The [`justfile`](justfile) has the same commands as `just lint`, `just supply-chain`, `just test`, `just determinism` and `just db-test`. `just db-test` needs the local stack (`just up`). It uses only a dedicated `voidforge_test` database, the `_sqlx_test_*` databases it creates and drops, its lock database `voidforge_test_lock` and the lock self-test's per-run `voidforge_test_lock_selftest_<pid>`, and never touches `voidforge`. One run at a time uses a server (a second run waits; a lock left by a killed run is refused with the command that clears it), and its cleanup never ends another session. A direct `cargo nextest` against `voidforge_test` doesn't take the lock; `just db-test` refuses to start while one is using a test database ([D-034](docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)). The store's Postgres tests are `#[ignore]`d, so `just test` compiles them but only `just db-test` runs them. `just migrate` applies the migrations to an explicit `DATABASE_URL`, and has no default. The nightly runs locally too ([D-066](docs/decision-log.md#d-066-the-nightly-runs)): `just nightly-sim` (eight bots for 30 minutes in a `voidforge_nightly_*` database, then the replays, the invariants and the latency read; it needs a password-grant dex named by `E2E_ISSUER`: locally a [second stack of your own](deploy/README.md#a-second-stack-of-your-own)), `just nightly-crash` (crash-and-retry seeds on the file store, then on Postgres through the database stage) and `just nightly-golden` (the golden checks in a release build). `just backup-drill` rehearses a backup and restore on two scratch Postgres stacks of its own, never the stack's: a live `pg_dump`, a restore into a fresh stack, the state hash compared at the restored head, and a truncated and a tampered backup that must fail ([D-067](docs/decision-log.md#d-067-the-backup-and-restore-drill); the steps for a person are in [deploy/RUNBOOK.md](deploy/RUNBOOK.md)). `just images-up` and the drill check the database URLs they're given with `.github/scripts/scratch-db.sh`, which refuses a query, fragment or escape (sqlx reads those too).

One heavy run at a time per machine ([D-098](docs/decision-log.md#d-098-one-heavy-run-at-a-time-on-a-machine-slice-74)): every recipe that builds the workspace or runs a suite (`lint`, `test`, `db-test`, `determinism`, `e2e`, the smokes, `images`, the nightlies, `backup-drill`, `dex-test`, `bless`, `oracle-record`, `openapi`) runs through `.github/scripts/build-lock.sh`, which holds `~/.cache/voidforge/build.lock`. A second run prints `waiting for the build lock`, naming the holder's recipe, folder and seat, and starts when the first ends; after `VOIDFORGE_BUILD_LOCK_WAIT` seconds (3600) it fails without running, again naming the holder. `serve`, `catalog`, `seed` and the one-crate tools don't take it. The justfile also caps `CARGO_BUILD_JOBS` and `NEXTEST_TEST_THREADS` at 6 (fewer on a smaller machine; a value you set wins), and `.config/nextest.toml` runs voidforge-host's crash tests at most two at a time. A bare `cargo` command bypasses the lock, so on a shared host prefer the recipe. CI doesn't use the justfile and never waits on it. Each worktree keeps its own target directory; never point two checkouts at one `CARGO_TARGET_DIR`. Cargo names a workspace crate's artifacts the same whatever the checkout, so one checkout can silently build and test another's newer code ([D-100](docs/decision-log.md#d-100-line-tables-only-debug-info-and-a-target-per-worktree-slice-74)). A worktree's target grows to tens of GB, so remove the worktree (`git worktree remove`) once its PR has merged.

Each crate's integration tests are one binary, `tests/it.rs`, which declares every file in `tests/` as a module ([D-101](docs/decision-log.md#d-101-one-integration-test-binary-per-crate-slice-74)). A new test file needs its `mod <file>;` line there; lint's `check-test-modules.py` fails without it. A file that installs process-wide state (a global subscriber, the metrics recorder, a log sink) is a `[[test]]` of its own instead, so plain `cargo test` still passes. A test in `it` is named `<file>::<test>`, so select it with `--test it -E 'test(=<file>::<test>)'`, or a whole file with `test(/^<file>::/)`.

`just e2e` runs the e2e job's scenario. It needs the local stack with the CI dex config (`DEX_CONFIG=config.ci.yaml just up`; `E2E_ISSUER` names another dex with that config instead), and refuses with that hint when dex lacks the password grant; it never reconfigures dex. It uses only its own per-run database `voidforge_e2e_<time>_<pid>`, dropped on exit, and never touches `voidforge`. At start it drops leftovers whose creating pid is gone and lists the rest with the command that drops them ([D-052](docs/decision-log.md#d-052-the-end-to-end-scenario-the-bots-and-the-e2e-job)). `just smoke` is the same script with `--smoke`: only the web walk (the cookie-jar login and the MVP loop through voidforge-web's forms), with the same needs and owner safety ([D-062](docs/decision-log.md#d-062-the-smoke-test-is-the-e2e-jobs-web-walk-by-name)). `just smoke-extra` (`--extra`) is the smoke walk on `rules/test_extra_fast/`, plus a step that builds, loads, flies and finds the kinds that set adds; the e2e job runs it after the scenario ([D-093](docs/decision-log.md#d-093-the-recipe-and-its-proof-slice-72-pr-4)).

### Local stack

`just up` starts Postgres, dex and otel-lgtm ([`deploy/`](deploy/README.md)), waits until each is healthy, then verifies them by effect: Postgres answers a query; dex serves discovery and keys, accepts and refuses the right flows, and completes a device code login; a host-network container sees the same issuer; and otel-lgtm accepts OTLP. It fails loudly if anything is wrong. `just status` re-runs the verification and `just down` stops the stack, keeping Postgres data. Everything is published on `localhost` only:

| Service | Address |
| --- | --- |
| Postgres | `postgres://voidforge:voidforge-local-test-password@localhost:5432/voidforge_dev` (`just seed` and `just serve`'s database; the server's `voidforge` database is the owner's, and nothing defaults to it, D-055) |
| dex | issuer `http://localhost:5556/dex` |
| dex gRPC API | `127.0.0.1:5557`, plaintext and unauthenticated; users persist in Postgres, database `dex` ([D-071](docs/decision-log.md#d-071-dex-as-the-user-store-postgres-storage-and-the-grpc-api)) |
| Grafana | `http://localhost:3000` |
| OTLP | gRPC `localhost:4317`, HTTP `localhost:4318` |

Binaries export traces when `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318` is set, and log locally without it. `just trace-check` runs every binary against the stack and finds each one's span through Grafana's trace backend.

The credentials and the static dex users and clients are test-only values ([deploy/README.md](deploy/README.md)). Recipes are added by the packages that implement them, not stubbed ([D-014](docs/decision-log.md#d-014-local-stack)).

Never add a repository-wide nextest override such as `NEXTEST_NO_TESTS`, and never add placeholder tests to satisfy the runner. The command-local `--no-tests=warn` used while the workspace had no tests ended in P0.6, with the first real tests ([D-004](docs/decision-log.md#d-004-zero-test-runs-before-the-first-real-test)). A crate with no tests yet makes `cargo nextest run -p <crate>` exit 4, so use the workspace command for it.

## Guardrails

- `unsafe` is forbidden in every crate through the workspace lints. A crate cannot re-allow it.
- Every crate's `Cargo.toml` keeps `[lints] workspace = true`.
- The determinism rules in the [Architectural Design](docs/Voidforge%20Architectural%20Design.md#determinism-rules) apply to `voidforge-core`, and the Technical Plan extends the same bans to `voidforge-rules` and `voidforge-worldgen`. Clippy enforces the bans through identical `clippy.toml` files in those three crates and a `#![forbid(...)]` in each `lib.rs`, so there are no exceptions. Fixtures in `tests/guardrails/` prove every ban ([D-010](docs/decision-log.md#d-010-determinism-bans-in-core-rules-and-worldgen)). A `clippy.toml` anywhere else is a deliberate choice that needs its own decision-log entry. Clippy cannot see a float that is never named, so `tests/guardrails/check_no_floats.py` also rejects any `f32` or `f64` in those crates' compiled MIR ([D-013](docs/decision-log.md#d-013-type-aware-float-check)).
- CI runs the `lint`, `guardrails`, `stack-checks`, `supply-chain`, `test`, `determinism` and `database` jobs on every pull request and on main. `guardrails` (the fixtures) and `stack-checks` (the collector, Postgres-health and dex-log checks, and the nightly's) were lint's long parts and now run beside it ([D-102](docs/decision-log.md#d-102-lint-split-into-three-parallel-jobs-slice-74)). A docs-only change skips them all after the `changes` job, and any doubt runs them ([D-068](docs/decision-log.md#d-068-the-docs-only-ci-fast-path)). These seven and `e2e` are the required checks on main ([D-007](docs/decision-log.md#d-007-ci-baseline-and-required-checks), [D-024](docs/decision-log.md#d-024-determinism-suite-canonical-bytes-and-the-two-process-run), [D-034](docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)); `images` and `drill` run on every pull request but aren't required yet. From P1.5, every package keeps the determinism suite green.
- Migrations only ever add: a migration that exists on main is never edited, renamed or deleted, and a new one sorts after the last. The `database` job enforces this ([D-034](docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)). sqlx queries are checked at compile time against the committed `.sqlx/` metadata; regenerate it with `cargo sqlx prepare --workspace -- --all-targets` against a migrated database whenever a query changes.
- `deny.toml` holds the dependency allowlist. A crate outside it fails `supply-chain`, so a new dependency means a new allowlist entry, its license and a decision-log entry ([D-008](docs/decision-log.md#d-008-cargo-deny-policy-and-dependency-allowlist)).
- Agent-harness managed blocks never enter tracked files. The `lint` job rejects their markers ([D-009](docs/decision-log.md#d-009-managed-block-markers-rejected-in-tracked-files)).
- `voidforge-web` may depend only on `voidforge-api-types` and `voidforge-telemetry` among workspace crates, directly or transitively, in any dependency kind. `tests/guardrails/check_web_deps.py` enforces this in CI ([D-011](docs/decision-log.md#d-011-web-dependency-isolation-check)).
- `rules/` holds the rule sets, one directory each ([D-088](docs/decision-log.md#d-088-rule-sets-as-a-data-driven-catalog-the-format-and-loader)): `main/` (Tom's, the default), `v0/` (Rules v0), `v0-fast/` (derived from v0, an hour per second), and the test-only `test_extra/` and `test_extra_fast/` (v0 plus Steel, a Foundry and a Hauler: [docs/adding-content.md](docs/adding-content.md)'s proof, [D-093](docs/decision-log.md#d-093-the-recipe-and-its-proof-slice-72-pr-4)), plus the two legacy single files kept as fixtures. `voidforge-rules` loads a set into a catalog and maps it onto `voidforge_core::rules::Rules`, which is catalog-shaped ([D-020](docs/decision-log.md#d-020-rules-data-files-and-ids), [D-091](docs/decision-log.md#d-091-the-engine-on-the-catalog-slice-72-pr-2b)); a universe is pinned to its rules hash, so editing a set's gameplay values refuses an existing universe until it is reset. `just rules-check` checks the sets; `just rules-show` prints a set's balance sheet; `just catalog` shows a set in the web's `/catalog` without a universe. A new ship, building or resource is one table, by [docs/adding-content.md](docs/adding-content.md). Every mass is in grams, every duration in milliseconds, and every distance in distance units: a thousandth of a world unit ([D-021](docs/decision-log.md#d-021-fixed-point-distance-units)).
- `tests/golden/` holds the golden logs (P2.6): one directory per scenario, changed only through `just bless`, and a reviewer checks every change ([D-040](docs/decision-log.md#d-040-golden-logs-scenarios-recording-the-fixture-build-and-bless)).
- Not in the repository yet; it arrives with its package: `dockerfiles/` (P5.2).
