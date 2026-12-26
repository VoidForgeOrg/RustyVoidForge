# voidforge-store

Postgres access, migrations and the snapshot codec: the append-only `log_records` table, `snapshots`, `accounts` and the one-row `universe` (the epoch), plus postcard encoding with a BLAKE3 state hash.

Library. Slice 72 PR 2b made the snapshot format 2: the header carries the rules hash, a reader loading other rules is refused with `RulesChanged`, and a format-1 snapshot is `PredatesCatalog` (the universe must be reset); `tests/oracle.rs` replays PR 0's pre-catalog recording on the catalog engine ([D-091](../../docs/decision-log.md#d-091-the-engine-on-the-catalog-slice-72-pr-2b)). P5.2 added `UniverseLock::watch` (one bounded-by-the-caller `pg_sleep` on the lock's connection, so serve sees a lost lock at once) and set `client_connection_check_interval` (10 ms) on that connection, so a dead serve's lock goes at once ([D-065](../../docs/decision-log.md#d-065-container-images-serve-as-pid-1-and-the-watched-lock)). P3.4s added migration 0004, the one-row `universe` table that holds the epoch; `bootstrap` now takes the epoch and writes it in the seq-0 snapshot's transaction; `open_universe` (for `serve`: refuses a database without a universe before migrating it, then reads the epoch); `epoch_in_window`; `lock_universe` and `SERVE_LOCK_KEY` (one serving process per universe, a session advisory lock held on its own connection); and `PgAccounts::lazy_url` ([D-050](../../docs/decision-log.md#d-050-serve-the-durable-epoch-and-the-travel-horizon)). P3.3 added `accounts`: the `AccountStore` trait, `PgAccounts` and `AccountError`, and made `bootstrap` refuse an accounts-only database ([D-047](../../docs/decision-log.md#d-047-accounts-principal-to-player-and-join-game-exactly-once)). P2.1 added the schema: three migrations in `migrations/`, `MIGRATOR` and `migrate` ([D-034](../../docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)). P2.5 added `replay` (the shared record→core function), snapshot storage on `LogStore`, and the header canonicality check (D-038). P2.6 added a record's one-line JSON form, `LogRecord::{to_line, from_line}`, which the golden files use ([D-040](../../docs/decision-log.md#d-040-golden-logs-scenarios-recording-the-fixture-build-and-bless)). P2.7 added offline verification, the one path the host's tests and the replay tool share: `golden` (the golden format and `verify_golden`) and `verify` (`verify_log` over any `LogStore`, `VerifyError`), plus `LogStore::{snapshot_index, snapshot_at}` and `PgLog::lazy_url` ([D-041](../../docs/decision-log.md#d-041-the-replay-cli-one-verification-path-the-build-pin-and-exit-codes)). P2.3 added the log: typed `log::LogRecord`, the `LogStore` interface, `MemoryLog` and `PgLog` ([D-036](../../docs/decision-log.md#d-036-the-engine-host-loop-its-log-store-and-the-record-format)). P2.2 added the snapshot codec: `snapshot::{encode, decode, decode_any, state_hash}`, `EngineBuild` and `ENGINE_BUILD`, and the canonical encoding `canonical::to_bytes` ([D-035](../../docs/decision-log.md#d-035-snapshot-codec-header-hash-and-engine-build)). The layering in [Project layering](../../docs/Voidforge%20Technical%20Plan.md#project-layering) is the authority, and the [root AGENTS.md](../../AGENTS.md) covers repository-wide rules.

## Allowed dependencies

- Workspace: `voidforge-core`.
- External, per the [Tech stack](../../docs/Voidforge%20Technical%20Plan.md#tech-stack): sqlx with its migrations, postcard and blake3.
- Never: Any workspace crate other than core. Dev-dependencies (tests only): testkit and worldgen, for harness worlds (D-035).
- Every new dependency needs a [decision log](../../docs/decision-log.md) entry, and its version goes in the [version table](../../docs/versions.md).

## Invariants

- The log is append-only with gap-free `seq`. On disk the log is the source of truth, and Postgres is never queried for live game state.
- sqlx queries are checked at compile time, and their offline query metadata is committed so CI builds without a database.
- Snapshot bytes are deterministic: encode, decode and re-encode give identical bytes. The header names the rules version, the rules hash and the engine build (D-091).
- A snapshot is `MAGIC ‖ header ‖ payload`. The payload is the World's canonical bytes, and `state_hash` is BLAKE3-256 over the payload alone, never the header (D-024, D-035). The `snapshots.payload` column holds the whole envelope.
- Decoding goes through the World's serde boundary (`check_links` always runs) and accepts only canonical bytes. Corrupt input is a typed `SnapshotError`, never a panic.
- The codec takes the engine build as an input. `ENGINE_BUILD` (from `build.rs`: `VOIDFORGE_GIT_SHA`, else git, else `unknown`) is for the binaries, and tests pass fixed values.
- `canonical::to_bytes` and testkit's `canonical_bytes` must stay the same call. The `determinism` tests guard it.
- Log records are typed and never `serde_json::Value` (a `PlayerId` is a `u128`). `PgLog` writes and reads the JSON columns as text, in the forms D-036 documents. One `append` is one transaction, all or none. An accepted outcome records `own_events` (D-037), and `MemoryLog` refuses a duplicate (player, key) as the table does.
- Migrations only ever add. No destructive change ships in the same release as the code that stops using it ([CI/CD](../../docs/Voidforge%20Technical%20Plan.md#cicd)). CI's `database` job refuses an edited, renamed or deleted migration ([D-034](../../docs/decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)).
- No foreign key from the log to `accounts`: the log must replay into a database without accounts (D-034).
- An account is looked up before it's inserted, and the insert yields on `(issuer, subject)`, so concurrent first calls end with one row and one player ID. An issuer or subject the table can't hold is `AccountError::Unstorable`, never a database error to retry. No accounts error carries the subject (D-047).
- `bootstrap` holds `snapshots`, `log_records`, `accounts` and `universe` locked, and refuses unless all four are empty: an accounts-only database is `HasAccounts`, never seeded over (D-047). An epoch outside the window is refused before connecting (D-050).
- `open_universe` never creates a schema: a database without a populated `snapshots` table is `NoUniverse` before any migration runs, so a mistyped URL leaves an empty database untouched (D-050).

## Tests

```sh
cargo build -p voidforge-store
cargo clippy -p voidforge-store --all-targets -- -D warnings
cargo nextest run --workspace --locked   # compiles the Postgres tests; they are #[ignore]d here
just db-test                             # needs `just up`: runs them, like the CI database job
```

- `tests/snapshot.rs` holds the codec's contract: round trips, the layout and hash, each refusal by variant, and truncation at every length and every single-byte flip. No Postgres is needed.
- `tests/determinism.rs` joins the determinism suite: the encoding guard, property round trips over testkit's scenarios and economies, generated worlds, and the in-process and two-process double runs (`just determinism`).
- `tests/database.rs` holds the Postgres tests. Each is `#[sqlx::test]` with `#[ignore = "needs Postgres: just db-test"]`, so it gets its own fresh database. They cover: migrations on an empty database, a no-op re-run, a refused changed migration, every column and constraint introspected against the Architectural Design, and each constraint probed by effect.
- `.github/scripts/database.sh` is the Database tests stage ([CI/CD](../../docs/Voidforge%20Technical%20Plan.md#cicd)). It's the CI `database` job, and `just db-test` locally. It runs only against the `voidforge_test` database, and drops only `_sqlx_test_*` databases.
- A new or changed `sqlx::query!` needs fresh metadata. Run `cargo sqlx prepare --workspace -- --all-targets` with `DATABASE_URL` pointing at a migrated database, and commit `.sqlx/`. The CI check fails on stale metadata.
- A schema change is a new migration that sorts after the last. Never edit one that exists on main; CI refuses it.

## Specs

- [MVP Game Design](../../docs/Voidforge%20MVP%20Game%20Design.md), [Architectural Design](../../docs/Voidforge%20Architectural%20Design.md), [Technical Plan](../../docs/Voidforge%20Technical%20Plan.md)
- Most relevant: [Persistence](../../docs/Voidforge%20Architectural%20Design.md#persistence), [Phase 2](../../docs/Voidforge%20Technical%20Plan.md#phase-2-host-and-persistence), [Decisions 3 and 4](../../docs/Voidforge%20Technical%20Plan.md#decisions)
