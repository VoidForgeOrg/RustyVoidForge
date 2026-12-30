# Decision log

The team's technical decisions, newest last. The fourteen baseline choices live in the [Technical Plan's Decisions table](Voidforge%20Technical%20Plan.md#decisions). Changing one sets its row to Changed there and adds an entry here.

Add an entry for every new dependency, every Decisions-table change and every clarification of a document ([Agent factory rules](Voidforge%20Technical%20Plan.md#agent-factory-rules)). Versions themselves live in the [version table](versions.md).

Each entry records its date, the package that made it, the decision, the reasons, and where it is recorded or enforced.

### D-001: Rust toolchain 1.99.1, edition 2024

- Date and package: 2026-10-16, P0.1 (PR #1).
- Decision: `rust-toolchain.toml` pins channel `1.99.1` with the minimal profile plus `clippy` and `rustfmt`. Every crate uses edition 2024 and `rust-version = "1.99.1"` from `[workspace.package]`, and the workspace uses `resolver = "3"`.
- Why: 1.99.1 was the newest stable release when pinned. It was released 2026-10-13, and the upstream stable channel manifest dated 2026-10-15 lists it. Pinning the patch release gives local runs, CI and images the same compiler ([Tech stack](Voidforge%20Technical%20Plan.md#tech-stack)). Resolver 3 is the edition 2024 default, and a virtual manifest must state it.
- Changing it: an upgrade is its own pull request that updates `rust-toolchain.toml`, `rust-version`, the [version table](versions.md) and this log.

### D-002: Shared workspace lints, unsafe forbidden

- Date and package: 2026-10-16, P0.1 (PR #1).
- Decision: `[workspace.lints]` sets `unsafe_code = "forbid"`. It warns on `unused_lifetimes`, `unused_qualifications`, `clippy::all`, `clippy::dbg_macro`, `clippy::todo` and `clippy::unimplemented`. Every crate inherits these with `[lints] workspace = true`.
- Why: P0.1 requires workspace lints with `unsafe` forbidden. `forbid` cannot be re-allowed inside a crate (rustc E0453), which was checked in all twelve crates. Warnings become errors in CI through clippy `-D warnings` from P0.3 ([CI/CD](Voidforge%20Technical%20Plan.md#cicd)).

### D-003: Crate shapes and workspace registration

- Date and package: 2026-10-16, P0.1 (PR #1).
- Decision: `voidforge-server`, `voidforge-web`, `voidforge-bots` and `voidforge-replay` are binary crates; the other eight are libraries. All twelve were registered in `[workspace.dependencies]` by path; since P0.4 only the eight libraries are. No crate declares a workspace or external dependency yet. `members = ["crates/*"]`.
- Why: the binaries are the processes the plan runs or ships, and the libraries are what they link ([Project layering](Voidforge%20Technical%20Plan.md#project-layering)). Edges are added by the packages that first need them.
- Resolved in P0.4, from the P0.1 review:
  - The four binary crates are no longer in `[workspace.dependencies]`. Before, such an entry was inert: cargo ignores a dependency on a crate with no library target and only warns. Now `<binary>.workspace = true` fails cargo outright. A path dependency on a binary crate is still only a warning to cargo, so the web check reads declared dependencies as well as the resolved graph (D-011).
  - `members = ["crates/*"]` makes every folder under `crates/` a workspace member, so the guardrail fixtures live in `tests/guardrails/` and run against a temporary copy of the workspace (D-012).

### D-004: Zero-test runs before the first real test

- Date and package: 2026-10-16, P0.1. The rule is in the Technical Plan on main (aeee630, wording reconciled in ff0681c, PR #1).
- Decision: nextest fails a run that finds no tests (exit 4). While the workspace has no real test, `cargo nextest run --no-tests=warn` is used on the command line. P0.1 proved the runner that way. P0.3's `test` job does the same, with a `TODO(P1.1)` comment naming the package that removes it. The exception ends with the first package that adds a real test, P1.1 at the latest. After that the plain `cargo nextest run` must pass.
- Ruled out: repository-wide overrides such as `NEXTEST_NO_TESTS` in config or the environment, and placeholder tests written only to satisfy the runner. Either would let a run that finds no tests pass silently, for example after a filter typo.
- Ended in P0.6: `voidforge-telemetry` added the first real tests, so CI, the justfile and every guide now run plain `cargo nextest run --workspace --locked`. A crate without tests still makes `-p <crate>` exit 4; its guide says to use the workspace command.
- Recorded in: the P0.1 and P0.3 rows of [Phase 0](Voidforge%20Technical%20Plan.md#phase-0-foundations), and the zero-test rule in [Agent factory rules](Voidforge%20Technical%20Plan.md#agent-factory-rules).

### D-005: Where conventions live

- Date and package: 2026-10-16, P0.2.
- Decision: the decision log is `docs/decision-log.md`, the version table is `docs/versions.md`, and the pull request template is `.github/pull_request_template.md`. The root `AGENTS.md` holds project guidance, and each crate has its own `AGENTS.md`. The README links all of them.
- Why: P0.2 asks for these artifacts and the plan does not name their paths. Keeping the log and versions beside the specs in `docs/` means one folder holds everything agents must follow.
- Local note: an agent harness may add its own blocks to a local copy of the root `AGENTS.md` or `CLAUDE.md`. Those blocks are local to that checkout and are never committed. The tracked root `AGENTS.md` holds project guidance only.

### D-006: Offline callers of the core

- Date and package: 2026-10-16, a clarification of the Technical Plan on main (98341c2), recorded in P0.2.
- Decision: only `voidforge-host` changes the live `World`. `voidforge-replay`, which rebuilds a world from a snapshot and the log, and tests also drive the core's state-changing entry points, offline and never against live state. Host recovery and replay map a log record to `advance_to` or `apply` through one shared function: P2.5 adds it to a crate both may depend on, and P2.7 reuses it.
- Why: the earlier sentence ("only `voidforge-host` calls the core's state-changing entry points") contradicted replay's role and allowed dependencies. The rule exists to protect live state, not to grant exclusive call rights. One shared function keeps recovery and replay from drifting apart.
- Recorded in: [Project layering](Voidforge%20Technical%20Plan.md#project-layering).

### D-007: CI baseline and required checks

- Date and package: 2026-10-16, P0.3.
- Decision: one GitHub Actions workflow, `.github/workflows/ci.yml`, runs on pull requests to main and on pushes to main. It has three jobs, each a required status check on main from the GitHub Actions app:
  - `lint`: the managed-block check and its regression cases, `cargo fmt --all --check`, and clippy with warnings as errors.
  - `supply-chain`: `cargo deny check`.
  - `test`: `cargo nextest run --workspace --locked`. It carried `--no-tests=warn` until P0.6 (D-004).
- Pins:
  - The runner is `ubuntu-24.04`, not `ubuntu-latest`.
  - Third-party actions are pinned to full commit SHAs, with the release tag in a comment.
  - cargo-deny and cargo-nextest are installed at exact versions.
  - The toolchain comes from `rust-toolchain.toml`.
  - Versions are listed in the [version table](versions.md).
- Caching: Swatinem/rust-cache on the jobs that compile (`lint` and `test`). `supply-chain` compiles nothing.
- Required checks: the repository ruleset "main: required CI checks" (id 25258005) targets the default branch. It requires `lint`, `supply-chain` and `test` from the GitHub Actions app (integration 15368), requires branches to be up to date before merging, and has no bypass actors.
  - Consequence: a commit can reach main only through a pull request whose three checks passed on its up-to-date head. Direct pushes to main are refused, documentation changes included.
- Why: these are the lint, supply-chain, and unit and property test stages of [CI/CD](Voidforge%20Technical%20Plan.md#cicd) that P0.3 delivers. The determinism, database and end-to-end stages, and image builds, arrive with their packages. They are not stubbed here. Pinning by SHA keeps the workflow's inputs immutable. Requiring the checks from the GitHub Actions app means a status posted by anything else cannot satisfy them.

### D-008: cargo-deny policy and dependency allowlist

- Date and package: 2026-10-16, P0.3. Licenses, targets, the allowlist and the duplicate skip were extended by [D-017](#d-017-telemetry-dependencies-licenses-and-duplicates) in P0.6; the policy and the procedure for adding a dependency below still hold. The licenses and allowlist described here are the state at P0.3.
- Decision: `deny.toml` contains:
  - Advisories: deny vulnerabilities and yanked crates.
  - Licenses: none allowed yet, because no external crate exists. Unpublished workspace crates are ignored.
  - Bans: duplicate versions and wildcard requirements are denied, apart from workspace path dependencies.
  - Allowlist: `[bans].allow` names the twelve workspace crates. Once that list is non-empty, cargo-deny rejects any crate not on it, workspace crates included.
  - Sources: only crates.io.
- Adding a dependency: add it to `[bans].allow` and its license to `[licenses].allow` in the same pull request, with a decision-log entry and a [version table](versions.md) row ([Agent factory rules](Voidforge%20Technical%20Plan.md#agent-factory-rules)).
- Why: the [Tech stack](Voidforge%20Technical%20Plan.md#tech-stack) makes cargo-deny responsible for licenses, advisories and a dependency allowlist, and the allowlist makes "a new dependency needs a decision" mechanical.

### D-009: Managed-block markers rejected in tracked files

- Date and package: 2026-10-16, P0.3.
- Decision: the `lint` job runs `.github/scripts/check-no-managed-blocks.sh`. It fails if any tracked file contains the agent-harness managed-block marker. The script builds the marker from two halves so its own source never matches. It exits 0 when clean, 1 when markers are found, and 2 when it cannot check, such as a missing directory, a non-repository or a Git error. An error therefore fails the job instead of passing it (fixed after the P0.3 review found the first version failed open). `.github/scripts/test-check-no-managed-blocks.sh` runs regression cases in throwaway repositories on every CI run: clean, committed marker, staged marker, markers only in untracked or skip-worktree files, non-repository, Git failure and missing directory.
- Why: the root `AGENTS.md` and `CLAUDE.md` may carry local managed blocks in an owner checkout (D-005), protected there by `skip-worktree` and a local exclude. This check is the mechanical backstop if either protection is lost.

### D-010: Determinism bans in core, rules and worldgen

- Date and package: 2026-10-16, P0.4. Agreed with orch-advisor.
- Decision: `crates/voidforge-{core,rules,worldgen}/clippy.toml` are identical and list the banned paths. Each of those crates' `lib.rs` has `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, clippy::float_arithmetic)]`, so an `#[allow]` or `#[expect]` is a hard error (E0453): there are no exceptions. The categories are:
  - Clocks: `Instant` and `SystemTime` (the types, `now` and `elapsed`), and uuid's `Timestamp::now`.
  - Hash-ordered collections: `HashMap` and `HashSet`.
  - Threads: `spawn`, `scope`, `sleep`, `Builder`, `JoinHandle`, `Scope` and `ScopedJoinHandle`.
  - Locks and concurrency primitives: `Mutex`, `RwLock`, `Condvar`, `Barrier`, `Once`, `OnceLock`, `LazyLock`, mpsc channels and their ends, and every `std::sync::atomic` type.
  - System randomness: `std::hash::RandomState`, and getrandom's `fill`, `fill_uninit`, `u32`, `u64` and `SysRng`.
  - UUID generation: uuid's `new_v1`, `now_v1`, `new_v3`, `new_v4`, `new_v5`, `new_v6`, `now_v6`, `new_v7`, `now_v7` and `new_v8`.
  - Floats: the `f32` and `f64` types, plus `clippy::float_arithmetic`. Clippy cannot see a float that is never named, so D-013 adds a type-aware check.
- Placement: clippy reads the nearest `clippy.toml` walking up from each crate, so a root file would also ban clocks and threads in host and server, which legitimately use them. The Technical Plan's layout was updated to match. A `clippy.toml` in any other crate, or at the root, is a deliberate choice that needs its own decision-log entry. The fixture run fails on any other `clippy.toml`, so adding one means updating that check in the same pull request as the entry.
- Paths in crates that are not dependencies yet (uuid, getrandom) use `allow-invalid`. Clippy cannot report a typo in those, so the fixture run requires every banned path to be expected by a fixture that adds the real crate and triggers it (D-012). Std paths have no `allow-invalid`, so a typo produces a clippy warning, and the clean baseline fails on it.
- Not banned, deliberately:
  - `Arc`: shared ownership is not concurrency by itself.
  - `Duration`: a value, not a clock.
  - External hash-map crates. A new crate must first pass the `deny.toml` allowlist and its decision entry, where this rule applies (D-008).
- Why: these are the Technical Plan P0.4 bans and the lint-enforced rows of the Architectural Design's [Determinism rules](Voidforge%20Architectural%20Design.md#determinism-rules).

### D-011: Web dependency isolation check

- Date and package: 2026-10-16, P0.4.
- Decision: `tests/guardrails/check_web_deps.py` runs in the `lint` job. It reads `cargo metadata`. It has two passes, over every dependency kind (normal, dev and build), and prints the offending path. Exit codes: 0 isolated, 1 violation, 2 could not check.
  - Resolved: any workspace crate other than `voidforge-api-types` and `voidforge-telemetry` anywhere in the graph cargo resolves from `voidforge-web` fails.
  - Declared: a manifest declaration of such a crate, by name, path or rename, fails. This covers `voidforge-web` and every workspace crate it reaches.
- Scope, stated honestly: for a declaration cargo drops from the graph, such as a path dependency on a binary-only crate, this enforces the declaration. Cargo links no library from a binary crate. Crates `voidforge-web` does not reach are not checked here.
- Fixed in P0.4 review: QA found that the first version read only web's own declarations, so web → telemetry → server by path passed. Reachable crates' declarations are now checked, with a regression case and allowed controls. Since P0.6 every binary depends on telemetry, so telemetry declaring a binary would be a cycle; the regression case uses api-types as the reachable crate instead.
- Why: [Project layering](Voidforge%20Technical%20Plan.md#project-layering) allows web only those two workspace crates, so it never links core, host, store or server, even transitively. The declared pass catches a path dependency on a binary crate, which cargo ignores with only a warning (D-003).

### D-012: Guardrail fixtures

- Date and package: 2026-10-16, P0.4.
- Decision: `tests/guardrails/run_fixtures.py` (Python 3 standard library only) runs in the `lint` job. It copies the workspace to a temporary directory and injects each fixture into the real crates, so their own `clippy.toml` and lint attributes are what gets tested. Then it runs the CI clippy command and compares diagnostics. The cases:
  - Each `determinism/<category>.rs` must be rejected in core, rules and worldgen with exactly the diagnostics its `expect:` lines name, all inside the fixture, and nothing else. It must pass in `voidforge-host`, which shows the bans are scoped.
  - Each `<category>.ok.rs` control must pass in all three.
  - `meta/` traps prove the harness reports a ban that does not fire as MISSING, and an unrelated compile or dependency error as ERROR, never as a rejection.
  - Web cases edit manifests and check the checker's exit code and exact violation lines.
  - It also checks that the three `clippy.toml` files are identical, that no other `clippy.toml` exists, and that every banned path has a fixture.
  - Each `float_values/<name>.rs` must be rejected by the float check (D-013) in all three crates, naming exactly its `expect-float-fn:` items; `.ok.rs` must pass and `.err.rs` must exit 2.
- Fixture-only crates: uuid 1.28.0, getrandom 0.4.3, rand_chacha 0.10.0 and toml 1.1.8 are added only inside the temporary copy. They never enter the workspace's `Cargo.lock` or the `deny.toml` allowlist. See the [version table](versions.md).
- Why: the P0.4 done-when needs a failing fixture for each banned call and forbidden dependency. Matching exact diagnostics keeps a missing import, a resolution failure or a different lint from counting as a rejection. Python is preinstalled on the CI runner and avoids adding a crate to the workspace.

### D-013: Type-aware float check

- Date and package: 2026-10-16, P0.4, from QA's review of the first candidate.
- Decision: `tests/guardrails/check_no_floats.py` runs in the `lint` job. It compiles the libraries of `voidforge-core`, `voidforge-rules` and `voidforge-worldgen` to MIR with stable `rustc --emit=mir`. It fails on `f32` or `f64` there, naming the function, closure, const or static: as a type or path word (`f64`, `core::f64::...`), right after a digit (a float literal such as `const 0.5f64`) or right after an underscore (a float API such as `from_secs_f64`). String literals and the MIR allocation blocks that dump constant data as bytes are skipped. A float constant still shows up through its typed item or local. Exit codes: 0 none, 1 floats found, 2 could not check (build failure or no MIR).
- Why: QA showed `1.25f64.sqrt().to_bits()` passes clippy in all three crates. It names no float type and uses no float operator, so neither `disallowed_types` nor `float_arithmetic` sees it, and clippy has no type-aware float lint. MIR records the type of every local, constant and call, so a float computed by a method, a cast literal, a trait call, a closure, a const or a value returned by std or a dependency all show up. The clippy bans stay, because they point at the source line.
- Scope: library code of the three crates. Their test code is covered by the clippy bans, which run with `--all-targets`, but not by this check.
- Proof: the `float_values/` fixtures in D-012 must be rejected in all three crates, naming exactly the expected items; that includes a promoted constant array, whose bytes sit in a skipped allocation. Integer code and "f64" in long, short and byte-string constants must pass, and a crate that does not compile must make the check exit 2.
- Fixed after the Phase 0 gate review: review-r1 found that `Duration::from_secs_f64(0.5)` passed both float guards. A literal passed straight into a call creates no float-typed local, and the pattern needed a word boundary before `f64`, which `0.5f64` and `from_secs_f64` lack. The pattern now also matches after a digit or underscore. Regression fixtures:
  - float literal arguments, and other literal spellings;
  - a constant passed by name, caught only through the underscore case;
  - a literal given to `toml::Value::Float`, caught only through the digit case. Controls: integer suffixes, hex digits spelling `f64`, and identifiers with `f64` inside. They fail on the old pattern and pass on the new one.
- Remaining limit: the check reads MIR text, so a float that appears nowhere in a function's MIR goes unseen. An example is an external crate's float constant passed straight to that crate's function, if the function name doesn't end in `_f32` or `_f64`. No dependency these crates may use today has such an API. Reviewers of the first dependency added to them should check it. The MIR text format is not a stable interface, so a toolchain upgrade must re-run these fixtures ([version table](versions.md#pinned-in-the-repository)).
- Fixed in P0.4 review: QA found that a short string such as "f32 f64" was rejected, because MIR dumps it on one line without an address. Whole allocation blocks are now skipped, and skipping also stops at the next item header, so an unexpected format can never hide later code.

### D-014: Local stack

- Date and package: 2026-10-16, P0.5.
- Decision: `deploy/compose.yaml` (Compose project `voidforge`) runs Postgres 18.6, dex v2.46.0 and otel-lgtm 0.36.0. Images are pinned by tag and digest, and each service has a real healthcheck:
  - Postgres: `pg_isready`.
  - dex: its discovery document answers.
  - otel-lgtm: the ready file plus every component, collector included. This is stricter than the image's own check, which skips components that are not listening.

  Every port is published on 127.0.0.1 only, and Postgres data lives in the `voidforge_postgres-data` volume.
- dex configuration: `deploy/dex/config.yaml` (local) and `config.ci.yaml` (CI) are identical except that CI adds the password grant. The local config allows authorization code, refresh and device code. Client credentials are never allowed (Technical Plan, Decisions 8). Storage is in memory, there are two static test users, the confidential `voidforge-web` client redirects to `http://localhost:8081/callback`, and the public `voidforge-cli` client uses the device flow. All credentials are test-only.
- Config injection: the dex config is baked into a small local image (`deploy/dex/Dockerfile`, selected by `DEX_CONFIG`) instead of bind-mounted. On the owner's machine the colima VM cannot read `~/Documents`, so bind mounts and Compose file `configs` both fail with "operation not permitted". A build context is sent through the Docker API, so this works on any host without changing machine settings.
- `just up` runs `docker compose up --build --wait` and then `deploy/verify_stack.py`. The verifier checks every service by effect and exits 0 healthy, 1 a check failed, or 2 could not check (Docker or Compose missing). Its checks:
  - Postgres: a TCP connection and `select 1`.
  - dex from the host: discovery with exactly the expected grant types, PKCE S256 and JWKS keys. A device code is issued to the CLI client. The web client's PKCE request reaches the login page, and an unregistered redirect gets 400. Client credentials are refused. The password grant is refused locally, and with the CI config it issues an ID token with the right `iss` and `aud`.
  - dex from a host-network container: the same issuer and key IDs (D-015).
  - otel-lgtm: Grafana health, an OTLP/HTTP export accepted, and OTLP/gRPC listening.
- The `justfile` has `up`, `status`, `down`, `logs`, and `lint`, `supply-chain` and `test`, which run the same commands as the CI jobs of those names. The plan's other recipes, `e2e` (P3.6), `replay` (P2.7), `seed` (P2.9) and `bless` (P2.6), are added by the packages that implement them rather than stubbed, so no recipe pretends to work.

### D-015: One dex issuer for the browser, the host and containers

- Date and package: 2026-10-16, P0.5. Agreed with orch-advisor; the Technical Plan's Local development paragraph was updated in the same pull request.
- Decision: the issuer stays `http://localhost:5556/dex`. dex is published on `localhost:5556`, and containers that need the issuer use host networking. Today that is the discovery probe in `just up`; later the server and web images. A host-network container cannot use compose service names, so it reaches Postgres and the other services through their published `localhost` ports, as a binary run with cargo does. `just up` fails loudly with a hint if the host-network probe cannot reach dex. Verified with colima (Docker 29.5.2 in its Linux VM). Docker on a Linux host supports host networking by design, but this stack has not run there yet; the first such run is the CI end-to-end stage (P3.6). Docker Desktop needs its host-networking setting enabled.
- Evidence (dex v2.46.0, Docker 29.5.2 with colima):
  - The plan's "matching host alias" cannot redirect `localhost`. With `--add-host localhost:203.0.113.7`, `localhost` still resolves to loopback in the container.
  - An issuer such as `http://dex.localhost:5556/dex` with a compose network alias works for glibc and musl resolvers, but curl in a container resolves `*.localhost` to loopback regardless of DNS, so it depends on the client.
  - With host networking, curl and busybox in a container got the same discovery and issuer as the host, and a bridge-network container could not connect.
- Fallback for the Phase 5 images, if host networking becomes painful: keep the issuer string `http://localhost:5556/dex`, and have the containers fetch discovery and keys from an internal URL such as `http://dex:5556/dex/...`. That is a configuration split, not an issuer change. It is not built now.

### D-016: Telemetry bootstrap

- Date and package: 2026-10-16, P0.6. The layering change was agreed with orch-advisor and recorded in the Technical Plan in the same pull request.
- Decision: `voidforge_telemetry::init(service_name)` is the one telemetry setup. Every binary calls it first and calls `Telemetry::shutdown` before exit. It:
  - installs a global `tracing` subscriber that logs INFO and above to stderr;
  - when `OTEL_EXPORTER_OTLP_ENDPOINT` is set, adds an OpenTelemetry layer whose batch exporter sends OTLP/HTTP protobuf to `<endpoint>/v1/traces`, with `service.name` set to the binary's name and a 5-second export timeout;
  - when the variable is unset, logs locally and exports nothing, so a hand or offline run never waits on a collector.

  `shutdown` flushes and then always shuts the exporter down, even when the flush failed, and returns an error for spans it could not deliver. The stub binaries exit 1 on that error. (**Amended by D-064, T6:** undelivered telemetry is now a loud ERROR that never changes a binary's exit code; only the hidden `telemetry-check` fails on it.) In the first candidate a failed flush skipped the shutdown, so the exporter kept sending spans recorded later; review-r2 found it, and a regression test now covers it. A second `init` in one process is an error. `trace_id(&span)` exposes a span's trace ID, so a run's trace can be found.
- Layering: Project layering now lets `voidforge-bots` and `voidforge-replay` depend on `voidforge-telemetry`. P0.6 says every binary uses the init function, and telemetry depends on no workspace crate, so this adds no path to the core. The web check (D-011) still allows web only api-types and telemetry, and the core stays uninstrumented.
- Stub binaries: each binary's `main` records one `stub_startup` span with attribute `binary` and prints `trace_id=<hex>` when exporting. `just trace-check` (`deploy/verify_trace.py`) runs all four against the local stack and finds each trace's span through Grafana's Tempo datasource. It also checks that an offline run exits 0 without exporting, and that an unreachable endpoint makes the binary exit 1 with the delivery error. The verifier waits for the span itself, because Tempo can answer 200 with an empty trace before ingestion completes.
- Out of scope: command-path spans and metrics belong to P5.1. Configuration through clap structs arrives with each binary's features. Until then the standard OpenTelemetry variable is the only setting.
- Tests: five unit tests in `voidforge-telemetry` against an in-process OTLP/HTTP listener: delivery, the delivery error, a rejected flush still stopping the exporter, offline, and second init. They are the workspace's first real tests, which ended the D-004 exception.

### D-017: Telemetry dependencies, licenses and duplicates

- Date and package: 2026-10-16, P0.6.
- Direct dependencies of `voidforge-telemetry`, pinned exactly in `[workspace.dependencies]`:
  - tracing 0.1.44;
  - tracing-subscriber 0.3.23, with features std, fmt and registry, and no env-filter or ANSI;
  - opentelemetry 0.33.1 and opentelemetry_sdk 0.33.1, trace feature only;
  - opentelemetry-otlp 0.33.1: http-proto, reqwest-blocking-client and trace. No gRPC and no TLS, because the collector is local;
  - tracing-opentelemetry 0.34.0, no default features. It is the release built against opentelemetry 0.33;
  - thiserror 2.0.21.

  Binaries add `tracing` for their spans.
- Why these: the latest releases that work together, according to each crate's published dependency requirements on crates.io. The blocking HTTP client needs no async runtime in the binaries, and without TLS no OpenSSL or ring enters the tree.
- `deny.toml`:
  - Licenses: Apache-2.0, MIT and Unicode-3.0. Unicode-3.0 is required by the ICU crates under `url`; other licenses in the tree are only alternatives in dual-licensed crates.
  - Targets: cargo-deny checks only the targets we build (x86_64 and aarch64, Linux and macOS), so wasm and Windows-only crates are not allowlisted.
  - Allowlist: the 98 crates the telemetry stack brings in, listed by name.
  - Duplicates: one skip, `syn@2.0.119`. Proc-macro crates are mid-way from syn 2 to syn 3 (prost-derive and tracing-attributes use 2; async-trait and displaydoc use 3). Both are compile-time only. `multiple-versions = "deny"` otherwise stays.

### D-018: Quantities and crossing times

- Date and package: 2026-10-17, P1.1. Agreed with orch-advisor; the Architectural Design's Rounding formulas and Determinism rules were corrected in the same pull request.
- Decision: `voidforge_core::quantity::Quantity` holds:
  - a value in grams;
  - a rate in grams per hour;
  - a remainder in `0..3_600_000` (units of 1/3,600,000 g);
  - a checkpoint time in milliseconds.

  The API:
  - `value_at(t)` reads purely: `value + floor((rate·Δt + remainder) / 3,600,000)`, with Euclidean division and a non-negative remainder, in 128-bit intermediates.
  - `advanced_to(t)` checkpoints, carrying the remainder; `with_rate(t, rate)` checkpoints and then changes the rate.
  - `rising_crossing(B)` and `falling_crossing(B)` return the first millisecond at or after the checkpoint at which that read reaches B, or `None` when the rate never gets there.
  - `snapped(B, t)` sets the value to B and the remainder to 0.

  `MS_PER_HOUR` is fixed at 3,600,000 and never scaled by rules.
- Crossing formulas: rising Δ = ⌈((B − v)·H − ρ) / r⌉; falling Δ = ⌊((v − B − 1)·H + ρ) / s⌋ + 1 with s = −r; Δ = 0 if already there. The architecture's "mirrored form" would be ⌈((v − B)·H + ρ) / s⌉. It disagreed with millisecond stepping in about half of generated falling cases: 1 g at −1 g/h reads 0 at 1 ms, while the mirror says one hour. So the architecture now states the falling form and the crossing definition, and a crossing discards less than one millisecond of flow plus one gram, which bounds the conservation-test tolerance.
- Errors (`QuantityError`):
  - a remainder outside its range;
  - a time before the checkpoint;
  - a value outside `i64`;
  - a crossing time outside `i64`.

  Nothing wraps or saturates.
- Proof: proptest with a fixed seed and 512 cases per property compares reads, checkpoints, rising and falling crossings, partitioned checkpointing and snapping against a reference that steps one millisecond at a time through a gram accumulator, with no division or crossing formula. A coverage test asserts that every class of generated case is sampled. There are named cases for the game design's hour-500 example, falling debit, remainders, exact and one-short boundaries, overshoot and snap, zero rate, already-past, rate changes, and each error. Six deliberately planted arithmetic defects each fail at least one generated oracle property.

### D-019: Test-only dev-dependencies in the core

- Date and package: 2026-10-17, P1.1. Agreed with orch-advisor.
- Decision: Project layering's "serde and thiserror only" for `voidforge-core` means runtime dependencies. Test tooling from the Tech stack may be a `[dev-dependencies]` entry, which never links into the library. The first is proptest 1.12.0 (std only: no fork or timeout features), with a fixed seed and no failure-persistence files, so every run explores the same cases. The determinism clippy bans still apply to test code (`--all-targets`). The MIR float check covers library code only (D-013). `deny.toml` allowlists proptest and its eight dependencies.

### D-020: Rules data, files and IDs

- Date and package: 2026-10-17, P1.2. The IDs and the validation split were agreed with orch-advisor.
- Typed specs in `voidforge_core::rules`: `Rules` holds `version`, `name`, `planet`, `homeworld`, `buildings` (drill, refinery, shipyard), `ships` (colony_ship, cargo_vessel), `scoring` and `worldgen` (the P1.12 defaults). Fields are fixed per kind, with no maps. Masses are grams, durations milliseconds, rates grams per hour, distances distance units (D-021). Counts are `u32`; everything else is `i64`.
- Validation in core, `Rules::validate`, on the first broken invariant, naming the field:
  - positive slots, caps, costs, times, rates, speeds, parallel builds and worldgen sizes;
  - homeworld buildings fit the slots, and stocks fit within the caps;
  - every build's cost over its time is an exact whole number of grams per hour within 64 bits (`BuildCost::rate_g_per_h` is `Some`), so a build fed at that rate takes exactly its build time;
  - refinery output = intake × `ingots_per_ore`;
  - Cargo Vessel capacity is positive, while other ships may carry nothing;
  - score points are not negative and `per_g` is positive;
  - planet spacing is less than the cube.

  It lives in core so every source of rules gets the same checks.
- Parsing in `voidforge-rules`: `parse(text)` reads TOML with serde into raw structs that reject unknown fields, require every field, and accept integers only. It converts them into the core types and validates. It does no I/O. Schema errors carry the field and line, invariant errors the field path.
- Files: `rules/v0.toml` is the game design's Rules v0 plus the P1.12 world generation defaults, in base units with the source values as comments. `rules/v0-fast.toml` is v0 with rates and speeds ×3,600 and durations ÷3,600. Masses, capacities, slots, starting stocks, scoring and distances are unchanged, and so is the clock. A test proves the fast file equals that transform of v0, and every v0 duration divides exactly.
- IDs: each file has an integer `version` (the `rules_version` in log records and snapshots) and a `name`: v0 is 0 "v0", v0-fast is 1 "v0-fast". An ID identifies a rule set and doesn't order balancing generations. An ID is assigned once and never reused or edited; a changed rule set gets a new ID.

### D-021: Fixed-point distance units

- Date and package: 2026-10-17, P1.2. Chosen by orch-advisor; the Architectural Design's State model row now states the scale.
- Decision: 1 world unit = 1,000 distance units (`DISTANCE_UNITS_PER_WORLD_UNIT`). Coordinates, distances and speeds are integer distance units (speeds per hour). Rules v0 speeds are 10,000 and 15,000 distance units per hour; fast speeds are 36,000,000 and 54,000,000. World generation still places planets on whole world units (P1.12) and stores them ×1,000. Rules worldgen distances are in distance units.
- Why: the architecture calls these fixed-point. With whole world units, the integer square root in the distance formula would lose up to one world unit, about six minutes of Colony Ship travel, on every trip. Post-MVP interception needs positions mid-flight. The values stay small: coordinates up to 1e6, summed squares about 3e12, distance × 3,600,000 about 6e12, all within `i64`.

### D-022: State model, IDs and test builders

- Date and package: 2026-10-17, P1.3. Representation agreed with orch-advisor, including two changes the advisor asked for: builds keep their start terms, and the planet's next event is stored on the planet.
- Decision: `voidforge_core::state::World` holds `time_ms`, `rules_version`, `seed`, `next_id`, BTreeMaps of players, planets, buildings, ship builds, ships and fleets, the ordered `homeworld_candidates`, and the event queue's data. Every collection iterates in ID order.
  - **IDs**: one global `u64` counter shared by planets, buildings, ship builds, ships and fleets, wrapped in typed newtypes. `World::allocate_id` fails with `IdsExhausted` at `u64::MAX` and never wraps. `PlayerId` is the external UUID's 128 bits; the core never generates it.
  - **Links**: the child holds the truth (`Building.planet`, `ShipBuild.shipyard`, `Ship.location` = roster or fleet). Parents keep ordered ID sets for lookup (`Planet.buildings`, `Planet.roster`, `Fleet.ships`). A Shipyard's queue is its ship builds in ID order, because IDs only grow.
  - **Builds keep their start terms**: a building under construction and a ship build store their `cost_g` and `rated_g_per_h` from when they started, plus a delivered `Quantity`. A later `rules_change` therefore does not alter a build in progress, for both cost and pace.
  - **Next event**: a planet stores `next_event` (time and version), so a restored snapshot needs no re-solve and `view` can give `valid_until` directly. The queue entry is its index. `QueueEntry` is ordered by time, kind rank (planet changes before fleet entries), entity ID, then version. Fleet arrivals and returns share rank 1 and go by fleet ID; for one fleet an arrival sorts before a return. Pushing and popping are P1.4's (D-023).
  - **Serde boundary**: `Quantity` deserializes through `from_parts`, so an out-of-range remainder is rejected. `World` deserializes through `check_links`. That checks IDs are unique and below `next_id`, map keys match, references resolve and are mirrored, homeworlds belong to their players, ship builds sit on operational Shipyards, fleets are non-empty and owned like their ships, stock checkpoints are not after world time, and every planet's next event matches its live queue entry. Each in-transit or returning fleet has exactly one live entry of the matching kind at its `arrives_at_ms`, a stationed fleet has none, no entry is newer than its entity's version, and every live entry (a planet's next event, a moving fleet's arrival) is after world time. Removing a fleet does not purge its queue entries, because the queue is never searched. So an entry for a fleet ID below `next_id` that no entity holds is stale and allowed. That happens when a fleet is recalled early, returns and is disbanded before its original arrival. An ID at or above `next_id`, or one held by another entity, is rejected. Unknown fields are rejected. It is not a gameplay validator.
  - **Testkit**: `WorldBuilder` creates every entity with rules defaults, keeps links in step and checks them in `build()`. `busy_world()` holds every variant. testkit depends on core and rules; core does not depend on testkit.
  - **Dependencies**: core takes serde at runtime (allowed by Project layering). serde_json is a dev-dependency of core and testkit for round-trip tests.

### D-023: Event queue, advance_to and the step seam

- Date and package: 2026-10-17, P1.4. Shape proposed by dev-build and agreed with orch-advisor, with three amendments from the advisor: the queue is private, a poisoned flag enforces discard-on-error, and the seam stays the production dispatch path.
- Decision:
  - **Time**: `advance_to(t)` sets `World.time_ms` to each instant as it reaches it, then to `t`. Every World method a step calls sees the instant being processed as now. A world between instants is a valid snapshot; a world mid-instant is not. Advancing to `t1` and then `t2` equals advancing to `t2`. `t` before world time is `TimeBeforeNow`, and `advance_to(World.time)` is valid.
  - **Seam**: the `Steps` trait has one method per queue kind (`planet_change`, `fleet_arrival`, `fleet_return`) and its own event type. `World::advance_with(t, steps)` is the one loop. `World::advance_to(t)` runs it with `Pending` steps, which return `StepNotBuilt` for any live entry rather than skipping it. `DomainEvent` is empty until the packages that produce events add variants. P1.6/P1.7 (the planet re-solve) and P1.8 (fleets) supply real steps, and `advance_to` then runs `advance_with` with them. The seam is the production dispatch path, not a test-only side door, so the tested loop is the production loop.
  - **Live or stale**: one predicate, `World::entry_status`, serves both the loop and `check_links`.
    - An entry older than its entity's version is stale.
    - An entry for a fleet ID that was allocated but that no entity holds is stale (D-022).
    - An entry at its entity's version is live.
    - An entry newer than its entity, for an unallocated ID, or for an ID held by a different kind of entity is an error. The loop stops on such an entry; it never skips it.
  - **Scheduling**: the queue is private to the state module, and `World::queue()` reads it. `schedule_planet(planet, Some(at) | None)` and `schedule_fleet(fleet)` are the only way to add entries.
    - Both bump the entity's version first, so any earlier entry goes stale. That includes a fleet's send, not only its recall.
    - `schedule_planet` sets or clears `next_event`.
    - `schedule_fleet` takes the kind and time from the fleet's state: in transit gives an arrival, returning gives a return. A stationed fleet is `FleetNotMoving`.
    - An `at` not strictly after world time is `NotAfterNow`. During an advance that is the architecture's loop guard ("a step never schedules work at its own instant").
    - A scheduling error is raised before anything changes. Inside an advance, the engine also latches the first one, and the loop stops with it after the step returns, even if the step ignored the error and returned success. The guard therefore does not depend on every step propagating it (review-r2 repair).
  - **No nested advance**: a step that calls `advance_to` or `advance_with` gets `NestedAdvance` before anything changes. The refusal is latched like a scheduling error, so the running advance stops and poisons even if the step ignores it. There is one loop, never a loop inside a step (review-r2 repair).
  - **Processing**: the loop pops entries in queue order up to `t`. A stale entry is dropped. A live entry before the reached instant is `LiveEntryBehind`. Before the planet step runs, a live planet entry clears the planet's `next_event`; the step reschedules if a next event exists.
  - **Post-step check**: after each step, the loop checks the processed entity's schedule, always and not only in debug builds. A planet's `next_event` must be in the queue and after now. A moving fleet's expected entry must be in the queue and after now. A failure is the architecture's stop-on-bug. Only the processed entity is checked. A fleet arrival re-solves its destination planet (Fleets), so P1.8 must extend the check to that planet; until then, a broken cross-entity schedule would surface only when a snapshot is loaded.
  - **Errors and poison**:
    - `TimeBeforeNow` is checked first and leaves the world unchanged.
    - Any other error from an advance can leave the world mid-instant. It sets a poisoned flag, after which advancing, scheduling and serializing return `Poisoned`. The caller discards the world; the engine host restores from the last snapshot and log (Persistence).
    - A scheduling error outside an advance changes nothing and does not poison.
    - The flag is not serialized: a deserialized world is never poisoned. `allocate_id` is not guarded, because a poisoned world can neither advance nor be saved.
  - **Out of scope**: the solver and the "step 2 repeats" guard (P1.6/P1.7), fleet missions (P1.8), commands, which are step 3 at an instant (P1.9+), and views (P1.11).

### D-024: Determinism suite, canonical bytes and the two-process run

- Date and package: 2026-10-17, P1.5. The comparison form and dependencies were agreed with orch-advisor. The advisor amended the slice SPEC to add a light two-process run, and orch-lead confirmed it.
- Decision:
  - **Where it lives**: the suite is testkit's `determinism` test binary. What its harnesses share lives in `voidforge_testkit::determinism`: `canonical_bytes`, `Scenario` and the `Churn` test steps, the run helpers, and `settle_stock`. `just determinism` and the blocking CI job `determinism` both run `.github/scripts/determinism.sh`, so they cannot drift. `test` runs the same binary as part of the workspace, except the two-process test.
  - **Harnesses and rules**:
    - Observation invariance enforces "One rounding rule" and "Pure reads": 100 hours in one advance against 1,000 advances with reads, over the event loop and over stocks.
    - Property tests check the invariants that apply before the solver: insertion-order-independent queue order, stale entries never run and live ones always run, new entries strictly after now, `check_links` after every advance, and quantities within their ranges.
    - The double run enforces "Total order": in one process, and in two.
  - **Engine steps**: production `advance_to` refuses live events until P1.6–P1.8, so the event-loop harnesses drive `advance_with` with `Churn`. `Churn` is deterministic test steps that reschedule planets and send, recall, station and return fleets, with every choice a function of seed, entity, version and instant. It invents no gameplay.
  - **Canonical bytes, no hash**: runs are compared on postcard bytes of the World and the event sequence. There is no state hash or BLAKE3 yet. P2.2's state hash MUST be BLAKE3 over exactly these postcard World bytes, header excluded, and P2.2 adds a test asserting store's World bytes equal `canonical_bytes`. That gives one byte format end to end and no migration of golden values.
  - **Two processes, lightly**: the script runs the ignored `two_process_double_run` twice as separate processes. The first writes the bytes of fixed scenarios under `target/determinism/`; the second recomputes them and requires identical bytes. A missing file, or a filter that matches no test, fails. The log-based two-process replay stays Phase 2's.
  - **Reproducibility**: every property has a fixed case count and a fixed seed, and no failure files, so a failure reproduces by rerunning (the P1.1 choice). Scenario gaps are at least 10 minutes, so runtime stays small and bounded.
  - **Dependencies**: postcard =1.1.3 (alloc, default features off) is a normal dependency of testkit, with cobs pulled in. Every consumer takes testkit as a dev-dependency only, so postcard is reachable only through dev-dependencies, and no non-test crate's `cargo tree -e normal` shows it. proptest stays a dev-dependency (core, and now testkit): as a normal testkit dependency it would put its rand 0.10 next to OpenTelemetry's rand 0.9 in cargo-deny's duplicate check. Both are allowlisted. insta is not added until its first use.
  - **Extension**: P1.6+ add their cases to these harnesses rather than writing parallel ones (testkit guide, "Extending the determinism suite").


### D-025: Per-planet solver part 1, its seam and the rules it reads

- Date and package: 2026-10-17, P1.6. Proposed by dev-build and agreed with orch-advisor, with one amendment: make the odd ingot demand unreachable.
- Decision:
  - **Rules at the call**: `World::advance_to(t, &Rules)`. A rules version other than `World.rules_version` is `RulesMismatch`, checked before anything changes and without poisoning ("Pinned rules and build").
  - **Production steps**: `advance_to` runs `advance_with` with `Solver`. `Solver::planet_change` re-solves the planet. Fleet arrivals and returns stay `StepNotBuilt` until P1.8. `Pending` is removed; tests have their own steps.
  - **Re-solving outside the loop**: `World::solve_planet(planet, &Rules)` re-solves at world time. It is the same function the step calls, and later Join game and planet commands use it. Building a world does not solve it. A deserialized world is taken as already solved, since rates and the next event are stored (D-022).
  - **The solve**, architecture steps 1 to 5:
    1. Bring every quantity to t: the stocks, and the delivered ingots of constructions and active ship builds. A quantity whose crossing is exactly t snaps to its boundary with remainder 0. A crossing before t is a missed event, a bug, and an error.
    2. Transitions are P1.7's. A build at its cost, or a demolition at or past its end, is `TransitionNotBuilt`, which stops and poisons the advance. Nothing is skipped or faked.
    3. Solve the flows (`solver::planet_flows`).
    4. Set the net rates with `with_rate` at t, carrying remainders.
    5. Schedule the earliest crossing or timer through `schedule_planet`, or clear it.
  - **Empty and full**: a stock is empty when `value_g <= 0` and full when `value_g >= cap`, whatever its remainder. Counting a stock at value 0 with a positive remainder as "not empty" would give it a negative net rate at value 0. Its falling crossing would then be now, which trips the "not strictly after t" guard.
  - **Ratios from the rules**: O = `ingots_per_ore` × A, and the ingot limit is floor(ingot demand / `ingots_per_ore`). The architecture's "2" and "half" are Rules v0's value.
    - With an ingot demand that is not a multiple of the ratio, a full ingot stock would get net 2·floor(D/2) − D = −1 g/h and drain away from its cap. Using ceiling division would overfill instead.
    - The floor stays, and `Rules::validate` now requires every build's rated ingot rate to be a multiple of `ingots_per_ore`, so every demand divides exactly. Rules v0 and v0-fast already satisfy this (Drill 50e6, Refinery 62.5e6, Shipyard 100e6, Colony Ship 80e6, Cargo Vessel 75e6 g/h, and ×3600 for fast).
  - **Even split**: water-filling. Each round gives an equal share, floor(S/n), to every remaining consumer; consumers at or below the share take their demand and leave. Once all remaining consumers want more than the share, the leftover S mod n goes 1 g/h at a time to the lowest IDs. Constructions and ship builds share one ID order (D-022). A is split across operational Refineries, and Drill actual across operational Drills, for the labels; the stocks use the totals.
  - **Labels** (`PlanetFlows`, derived, never stored): Running, Throttled or Halted for:
    - each operational Drill and Refinery (its share against its rated rate);
    - each construction and active ship build (its delivery against its rated rate);
    - each operational Shipyard (its active builds' deliveries against their rated sum; Halted with no active builds or no delivery).

    Demolishing buildings and waiting builds do no work and get no label.
  - **Next event**: the earliest of every stock with a nonzero rate reaching 0 or its cap, every build with a positive delivery rate reaching its cost, and every demolition end. Nothing is scheduled when nothing moves. A candidate not strictly after t is `NotAfterNow`.
  - **Determinism**:
    - Solved-planet scenarios join the D-024 harnesses through production `advance_to`, with real stock crossings, and with build costs out of reach so no transition fires.
    - New properties: no negative or over-cap stock; the next event strictly after t; mass accounted for within the allowance P1.1 already states (D-018), with no new tolerance. Each quantity is exact up to its carried remainder and read flooring. Each crossing snap moves it by less than one millisecond of flow plus one gram.

### D-026: Per-planet solver part 2: transitions, their order, events and the loop guard

- Date and package: 2026-10-17, P1.7. Proposed by dev-build and agreed with orch-advisor.
- Decision:
  - **Step 2** replaces P1.6's `TransitionNotBuilt`. It collects every transition due at t on the planet, applies them in ascending entity ID (one global counter, D-022), and repeats until a round finds none.
    - The transitions are a construction whose delivered ingots reach its cost, an active ship build that reaches its cost, and a demolition at its end time.
    - The source gives no order between them, and none affects another within a round, so ID order exists for determinism only.
    - Step 3's flows include whatever the transitions changed (cascade within the solve).
  - **Construction complete**: the building becomes `Operational`; its delivered ingots and start terms are dropped. Event `BuildingCompleted { planet, building, kind }`.
  - **Ship build complete**:
    - The build is removed. A new `Ship` takes the next ID from `World.next_id`, with the build's kind, owned by the Shipyard planet's owner, and joins that planet's roster. A Shipyard on an unowned planet is a typed error, since only owners build.
    - After the round, each Shipyard that completed a build starts its waiting builds in ascending ID order until `parallel_builds` are active. Each starts from its delivered ingots, normally 0, checkpointed at t.
    - Event `ShipCompleted { planet, shipyard, ship, kind }`. It is not named in the architecture, whose event list says "such as".
  - **Start terms are the order's terms**: a waiting build keeps the cost and rated rate stored when it was queued. Starting it does not re-read the rules: what a player queued is what they get, and a start needs no rules access. This is how D-022's "builds keep their start terms" is read.
  - **Demolition end**:
    - At its end time exactly, the building is removed from `buildings` and from its planet, which frees the slot.
    - An end time strictly before t is a missed event, `MissedCrossing`, under the same rule as stock crossings, because the planet always schedules its earliest demolition end.
    - A Shipyard being demolished with builds is a typed error.
    - Event `DemolitionCompleted { planet, building, kind }`.
  - **Loop guard**: step-2 rounds that apply transitions may not exceed the planet's buildings plus its ship builds, counted at the start of the solve. Exceeding it is `TransitionLoop`, which poisons inside an advance (D-023).
    - Every transition consumes an item, so consistent state never reaches the guard; it guards against bugs.
    - It is proven by an internal call with a lowered bound on a state that needs two rounds, and by a test pinning the production bound.
    - A next event not strictly after t remains `NotAfterNow`, proven through the internal seam that hands the scheduler its candidate.
  - **Events**: `solve_planet` returns its events in application order (round, then ID); `advance_to` concatenates them in queue order.
  - **Atomic solve**: a standalone solve that fails leaves the planet, its buildings and builds, the ship map and the ID counter as they were (restored from a copy taken at the start). Inside an advance, a failure poisons as before.
  - **Determinism**: `Economy` worlds run real completions, ship creation and demolitions. New properties: slots respected; each ship in exactly one place; active builds per Shipyard within `parallel_builds`; mass accounted for, with each completion moving its cost out of the delivered ingots.

### D-027: Fleets: derived values, send and recall, arrivals, the tie and their events

- Date and package: 2026-10-17, P1.8. Proposed by dev-build and agreed with orch-advisor, who ruled on four open questions (recall at the departure instant, the emptied fleet, a Colonize arrival without a Colony Ship, the event set).
- Decision:
  - **Colony Ship cargo = 0** (orch-advisor's ruling): `Rules::validate` rejects any other `ships.colony_ship.cargo_capacity_g`. Fleet capacity is the checked sum of every ship's spec capacity, with no ship-type special case; the architecture's "sum of Cargo Vessel capacities" is the same number.
  - **Derived values** (`voidforge_core::fleet`): speed is the slowest ship's; distance is the integer square root (rounding down) of the summed squared coordinate differences, in i128 (D-021 units); travel time is ceil(distance × 3,600,000 / speed) ms. All are checked: a value outside 64 bits is `FleetOutOfRange { fleet, what }`, never a panic or a wrapped value.
  - **Engine-side send and recall**, the entry points P1.10's commands call. They do no command validation (ownership, mission requirements, another planet are P1.10's reason codes), are atomic, refuse a poisoned world, and return no events.
    - `World::send_fleet(fleet, target, mission, &Rules)`: a stationed fleet only (`FleetNotStationed`). It departs now, and its arrival, now plus the travel time, is fixed here and queued through `schedule_fleet`. A zero distance gives a zero travel time, which the scheduler refuses as `NotAfterNow`.
    - `World::recall_fleet(fleet)`: a fleet in transit only (`FleetNotInTransit`), which makes it once only. It returns at now + (now − departure), and the version bump makes the old arrival stale. At the departure instant it has traveled 0 ms, so it is stationed at its origin at once with no entry and its version bumped (no `RecallAtDeparture` error).
  - **Arrival** (`Solver::fleet_arrival`): bring the target to t (solver step 1), run the mission, station the fleet at the target, then re-solve the target (`solve_planet`).
    - Colonize, target unowned: the lowest-ID Colony Ship in the fleet is consumed (it leaves `ships`), the fleet's owner owns the planet, cargo unloads as for Transport, and extra Colony Ships stay.
    - Colonize, target owned by anyone, including the sender (say, by their own lower-ID fleet at the same ms): it fails. Nothing is consumed and cargo stays aboard, for a later Trigger unload.
    - Transport: each resource unloads min(aboard, cap − stock at t); the rest stays aboard. No owner check: P1.10 refuses a Transport to another's planet, and ownership is permanent.
    - Move: nothing unloads.
    - An unloaded stock gains whole grams and keeps its carried remainder, at rate 0 until the re-solve sets it. A stock filled exactly to its cap may keep a remainder under 1 g; D-025 counts it as full. Destroying mass would be worse.
    - A Colonize that uses the fleet's last ship removes the emptied fleet in the same step (its entry was just popped, so nothing stale remains). Cargo left aboard a fleet with no ships is `CargoWithoutShips`, unreachable while a Colony Ship carries nothing, and never resolved by destroying it.
    - A Colonize arrival on an unowned planet with no Colony Ship aboard is `NoColonyShip`, a bug that poisons, not a failed colonization.
  - **Return** (`Solver::fleet_return`): the fleet is stationed at its origin, cargo and ships intact. The origin does not change, so it is not re-solved.
  - **Post-step check** (D-023's obligation): for a fleet arrival, the loop reads the fleet's target before the step and afterwards checks the target planet's schedule as well as the fleet's, even if the step removed the fleet. It is in the loop, so it holds for any `Steps`.
  - **Same-moment order**: two colony fleets reaching one planet at the same ms run by fleet ID (rank 1), so the lower ID claims it and the other fails as an owned target. IDs increase, so lower = assembled first. A planet change at the same ms runs before the arrival (rank 0). No extra rule.
  - **Events**, in this order within an arrival: `FleetArrived { fleet, planet, mission }` at every arrival; then `PlanetColonized { planet, owner, fleet, ship }` (the consumed Colony Ship) or `ColonizationFailed { planet, fleet }`; then `CargoUnloaded { planet, fleet, cargo }` with the grams unloaded, only when something unloaded; then `FleetRemoved { fleet, planet }` for an emptied fleet; then the target's re-solve events. A return gives `FleetReturned { fleet, planet }`. `StepNotBuilt` is removed: every queue kind has its production step.
  - **Determinism**: `Economy { fleets: true }` adds Bob, three unowned planets and seven fleets sent at time 0 through `send_fleet`: a same-ms colonization race decided by fleet ID, a Transport, a lone Colony Ship, a refused Colonize, a Move with cargo, and a Colonize recalled halfway. The recall is an intervention at a fixed time, at which both the straight and the observed runs stop. New properties: ships conserved (start + `ShipCompleted` − `PlanetColonized`), fleet cargo within 0 and capacity, and mass accounted for with cargo aboard (each arrival's target gains exactly what its fleet unloaded, as `CargoUnloaded` reports, and the cargo aboard closes exactly).

### D-028: Commands, part 1: `apply`, Join game, the planet and Shipyard commands, and their reason codes

- Date and package: 2026-10-17, P1.9. Proposed by dev-build and agreed with orch-advisor, who ruled on six questions (the idempotency key, the Cancel ship build payload, errors after validation, events from commands, Join game on an occupied candidate, the reason codes).
- Decision:
  - **What the core takes**: `voidforge_core::command::Command { player, action }`, where `Action` is `JoinGame`, `BuildBuilding { planet, kind }`, `CancelConstruction { building }`, `DemolishBuilding { building }`, `QueueShip { shipyard, kind }` or `CancelShipBuild { build }`. It serializes snake_case and externally tagged (`{"build_building": {...}}`), so a log payload is this value; the API's JSON mapping is Phase 3's.
    - The idempotency key stays with the host, which looks it up before `apply` and logs it; the core never reads it.
    - `game_time` is `apply`'s `t`, and `seq` is the order of calls.
    - Cancel ship build names the build alone, which determines its Shipyard.
  - **`World::apply(&Command, t, &Rules) -> Result<Applied, EngineError>`**, where `Applied { advanced, outcome: Result<Vec<DomainEvent>, Rejection> }`:
    1. `advance_to(t)`, so events at t run first. Its errors pass through unchanged.
    2. Validate against the state at t. A rejection returns `Ok` with `Err(rejection)`, and the world is byte-identical to one that only advanced.
    3. Apply the effect, then re-solve the touched planet; the command's events are that re-solve's.
    - After validation, the effect can fail only through `IdsExhausted` or an engine error in the re-solve (`RateOutOfRange`, the new `CommandOutOfRange`). Those poison the world, like errors inside an advance (D-023). A rejection never poisons.
  - **No events for commands**: the log record (command and outcome) is the record, as with P1.8's send and recall. `advanced` and the command's own events are kept apart.
  - **The six commands** (accepted when → effect; then re-solve):
    - Join game: a new player, and the first homeworld candidate in list order that nobody owns → a `Player`; the planet's owner; the rules' Drills then Refineries, operational, on fresh IDs; ore and ingot stocks set to the rules' amounts at t with remainder 0. A candidate's stocks are 0 in the MVP, so "fills" sets them. Other players' ships and fleets on the candidate (reachable by Move) stay where they are; there is no combat.
    - Build building: the player owns the planet, and its buildings, counting construction and demolition, are fewer than its slots → a construction with delivered 0 at t on the rules' current cost and rate (D-022 start terms).
    - Cancel construction: under construction on the player's planet → removed; delivered ingots lost; the slot frees at once.
    - Demolish building: operational on the player's planet; a Shipyard with no builds, active or waiting → `Demolishing { ends_at_ms: t + demolition time }`, with checked addition.
    - Queue ship: an operational Shipyard on the player's planet → a build on the rules' current terms, active below `parallel_builds`, otherwise waiting; delivered 0 at t.
    - Cancel ship build: the build's Shipyard is on the player's planet → removed with no refund. If it was active, waiting builds start in ID order up to the limit (P1.7's rule).
  - **Reason codes** (`Rejection`; `code()` equals the serialized name), checked in a fixed order, who → what → whose → state, with the first failure the code:
    - `already_joined`, `no_free_homeworld`, `not_joined`;
    - `unknown_planet`, `unknown_building`, `unknown_ship_build`;
    - `not_owner`;
    - `no_free_slot`, `not_under_construction`, `not_operational`, `shipyard_has_builds`, `not_a_shipyard`, `shipyard_not_operational`.
  - **Amended by D-049 (S1, the advisor; the lead's Addendum 3):** fleets and ships are visible only to their owner, so **another player's fleet or ship is unknown**. It fails the existence check itself, as `unknown_fleet` or `unknown_ship`, and **at every check a foreign one is indistinguishable from one that doesn't exist**. `not_owner` is now only ever about a planet.

    An entity that existed and is gone is `unknown_*`, since IDs are never reused. These codes are the API contract. P1.10 keeps the architecture's examples verbatim (`insufficient_stock`, `cargo_aboard`) and adds `unknown_fleet` to the `unknown_*` family, so the list reads as one vocabulary.
  - **Determinism**: `Economy { commands: n }` adds two unowned homeworld candidates and a script of n commands at whole hours, often the instant a build completes. Each is chosen against the state at its instant, half the time a fitting target issued mostly by its owner, otherwise a mix that is rejected. Both runs stop at every command instant (`determinism::stops`).
    - New properties: equal events and outcomes in 1 against 1,000 advances; a rejected command leaves the world's bytes unchanged; every invariant holds after every command; each action type is both accepted and rejected in every case.
    - The mass audit through commands: a cancelled construction or build takes exactly its delivered ingots out of the ledger; Join game sets exactly the starting stocks on an empty candidate; nothing else moves mass.

### D-029: Commands, part 2: the five fleet commands and their reason codes

- Date and package: 2026-10-17, P1.10. Proposed by dev-build. Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. orch-advisor was held at a hook prompt, and orch-lead ruled on the six API-shape questions as proposed (slice 16, `ruling-lead-overnight.md`). Any amendment from the advisor's review lands as a follow-up before Phase 3.
- Decision:
  - **Payloads** (new `Action` variants): `AssembleFleet { planet, ships: BTreeSet<ShipId>, cargo: Cargo }`, `SendFleet { fleet, target, mission }`, `RecallFleet { fleet }`, `DisbandFleet { fleet }`, `TriggerUnload { fleet }`.
    - Cargo is grams per resource; zero is "no cargo". The design's "spread across Cargo Vessels by tonnage" needs nothing more, since cargo is a fleet total (D-022).
    - `ships` is a set, so `Action` and `Command` are `Clone`, no longer `Copy`.
    - **Phase 3 obligation**: the API rejects duplicate ship IDs at its edge, so a client's duplicate never collapses silently.
  - **The rules**, checked in D-028's order (who → what → whose → state), with the first failure as the code:
    - **Assemble fleet**: `not_joined`; `unknown_planet`, `unknown_ship`, `no_ships`, `invalid_cargo` (a negative amount); `not_owner` (a ship not the player's, then cargo at a planet not the player's); `ship_not_on_roster`, `insufficient_stock` (either resource above its stock at t), `insufficient_capacity` (ore + ingots above the summed ship capacities, D-027).
      - Effect: a new fleet stationed there; its ships leave the roster. Cargo leaves storage exactly, each stock keeping its remainder at rate 0 (the mirror of D-027's unload), and the planet is re-solved only when cargo was loaded.
      - Without cargo, any planet's roster works, owned or not.
    - **Send fleet**: `not_joined`; `unknown_fleet`, `unknown_planet`; `not_owner`; `fleet_not_stationed`, `same_planet`; then by mission:
      - Colonize: `no_colony_ship`, `target_owned`;
      - Transport: `no_cargo_vessel`, `target_not_owned`;
      - Move: nothing further.

      Then `unreachable_target` (zero travel time, or an arrival outside 64 bits; **amended by D-050:** or a trip longer than the 1,000-year travel horizon), so a player's command never poisons the world. Of the five fleet commands, only Send and Recall compute a time from player input; Assemble and Trigger unload bound every amount by stock, capacity or free storage, and Disband moves only IDs (review-r2's audit, confirmed). Effect: D-027's `send_fleet`.
    - **Recall fleet**: `not_joined`; `unknown_fleet`; `not_owner`; `fleet_not_in_transit` (stationed), `already_recalled` (returning), then `unreachable_target` (the return, now plus the time traveled, past the end of time; review-r2's repair, so a recall too can never poison; **amended by D-050:** or a time traveled longer than the travel horizon). Effect: D-027's `recall_fleet`, including its departure-instant rule; its own checked error stays as the engine's defense.
      - The Commands table's recall row omits "the player's"; it is read as brevity, not permission, because fleets are visible only to their owner and every other fleet row says so.
      - A recall at the arrival instant is `fleet_not_in_transit`, because events at t run first.
    - **Disband fleet**: `not_joined`; `unknown_fleet`; `not_owner`; `fleet_not_stationed`, `cargo_aboard`. Effect: the ships join the station planet's roster and the fleet is removed (any stale entry stays stale, D-022). It works at any planet. The design's "Move to an owned planet and unload first" follows from `cargo_aboard` and Trigger unload's rule.
    - **Trigger unload**: `not_joined`; `unknown_fleet`; `not_owner`; `fleet_not_stationed`, `planet_not_owned`. Effect: D-027's unload (each resource up to free storage, the rest aboard, remainder kept), then re-solve. Nothing aboard, or no room, is accepted and moves nothing.
    - `planet_not_owned` and `target_not_owned` are state codes, not `not_owner`, because which planet matters is known only from the fleet's state. That keeps D-028's rule that `not_owner` always precedes state codes.
  - **The vocabulary** grows by 18 codes, all API contract: `unknown_fleet`, `unknown_ship`, `no_ships`, `invalid_cargo`, `ship_not_on_roster`, `insufficient_stock`, `insufficient_capacity`, `fleet_not_stationed`, `fleet_not_in_transit`, `already_recalled`, `same_planet`, `no_colony_ship`, `target_owned`, `no_cargo_vessel`, `target_not_owned`, `unreachable_target`, `cargo_aboard`, `planet_not_owned`. The architecture's `insufficient_stock` and `cargo_aboard` are kept verbatim.
  - **Ownership before state** (review-r1's carry from P1.9): another player's building or fleet in any state is `not_owner`. It is pinned for Cancel construction, Demolish, Queue ship and the fleet commands.
  - **Determinism**:
    - Command scripts cycle all eleven actions, 165 per script, on spread-out planets so trips take hours.
    - The mass audit's command step covers Assemble (the planet loses exactly the cargo, and the cargo aboard gains it) and Trigger unload (the reverse). The cargo aboard closes as start − unloaded + loaded.
    - Coverage (each action type accepted and rejected) is asserted over eight fixed economies rather than per generated case.
    - Ship conservation now allows a consumed Colony Ship that was completed during the run.
    - A planned recall leaves alone a fleet that a generated command already moved out of transit.

### D-030: Views and score

- Date and package: 2026-10-18, P1.11. Proposed by dev-build. Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. (Slice 17, `ruling-lead-overnight.md`.) Q4 was provisional; **Tom resolved it on 2026-10-18 ([D-039](#d-039-a-building-being-demolished-stops-scoring-when-demolition-begins)).**
- Decision:
  - **Entry point**: `World::view(&self, &Query, t, &Rules) -> Result<View, ViewError>`.
    - It takes `&World`, so "Pure reads" holds by type, and the determinism suite also checks the bytes are unchanged.
    - It needs the rules for D-025's labels and for `ScoringSpecs`, so it checks the version (`RulesMismatch`).
    - Errors: `BeforeNow`; `Stale { valid_until }` (the caller must advance; a view never projects across an event); `Unknown`; `ScoreOutOfRange`; `Engine`.
  - **Queries and typed results** (JSON and ISO formatting are Phase 3's):
    - `Planet` → stocks (`amount_g`, `rate_g_per_h`, `cap_g`), buildings (status, label, construction progress), ship builds (status, label, progress) and roster;
    - `PlanetsNear { center, radius }` → summaries (id, position, owner, distance ≤ radius, inclusive);
    - `Player` → homeworld, owned planets, score;
    - `Fleets { viewer }` → the viewer's own fleets (ships, cargo, capacity, speed, state).

    Every view carries `as_of` and `valid_until`. Progress carries `delivered_g`, `cost_g`, `rate_g_per_h` and `eta_ms`: the exact rising crossing under current rates (D-018), or `None` while nothing flows.
  - **Validity** (`valid_until`; `None` when nothing is scheduled). A view is defined for t with world time ≤ t < `valid_until`.
    - A planet: the minimum of its `next_event` and the earliest arrival of a fleet in transit to it, since an arrival re-solves its target (D-027). This takes a scan of the fleets, O(fleets), because D-022's stored `next_event` alone would make the done-when false. A per-planet index of incoming fleets is a Phase 2 option if profiling asks for it.
    - Multi-entity queries take the minimum:
      - a player: their planets, as above, and their moving fleets;
      - `PlanetsNear`: the earliest Colonize arrival at a listed planet, the only event that changes a summary;
      - `Fleets`: the first arrival or return among them.
    - Commands are inputs, not events; the host republishes after each one.
  - **Score** (never stored; computed from the projection at t, in checked i128):
    - planets owned × `planet`;
    - operational buildings by kind;
    - buildings under construction and ship builds (active or waiting) at points × delivered ÷ cost, rounded down per build;
    - each ship the player owns counted once, by ID, wherever it is;
    - ore and ingots in the player's storage and aboard their fleets (stationed or moving): grams summed per resource, then `floor(total × points ÷ per_g)` once. That keeps score unchanged when cargo moves between storage and fleets.
  - **Q4, resolved by Tom on 2026-10-18 (reading B; [D-039](#d-039-a-building-being-demolished-stops-scoring-when-demolition-begins)):** a building being demolished does not count. It was provisional here as reading A (counting until demolition ended).
  - **Visibility**: planets, `PlanetsNear` and players are public. Fleets are visible only to their owner: the query names the viewer, and no query returns another player's fleets. **Phase 3 obligation**: the host takes the viewer from the auth token, never from the request body.
  - **Determinism**: every observation in the invariance runs takes every view and checks the bytes are unchanged. The done-when (a view at any t before `valid_until` equals the same view after `advance_to(t)`, field for field, and is `Stale` at `valid_until`) is a named test and a property over `Economy` worlds with fleets and commands.

### D-031: World generation

- Date and package: 2026-10-18, P1.12. Proposed by dev-build. Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. (Slice 18, `ruling-lead-overnight.md`.) **Placement: Tom chose option A on 2026-10-18** (slice 25), replacing the provisional option B.
- Decision:
  - **Entry point**: `voidforge_worldgen::generate(seed, players, &Rules) -> Result<World, WorldgenError>`.
    - It produces the universe's first `World`: at time 0, under the rules' version, with the seed recorded. The epoch isn't in the World: it's the host's configuration. **Amended at the Phase 2 gate** (D-044): this once said the host sets the epoch in P2.9, which P2.9 didn't do. Phase 3 owns a stable epoch source. **Amended by D-048 and D-050:** `seed` records the epoch durably, and `serve` reads it.
    - It holds `players × planets_per_expected_player` unowned planets with the rules' slots and caps and empty stocks, plus `players` homeworld candidates.
    - Every planet is solved (D-025), and the links hold.
  - **Placement, option A** (Tom's decision, 2026-10-18; the brief is `missions/voidforge-mvp/tom-decision-worldgen.md`):
    1. `players` homeworld candidates, uniform in the cube on whole world units (D-021), pairwise at least `homeworld_min_spacing_du`.
    2. Around each candidate in turn, planets uniform within `homeworld_neighbor_radius_du` (inclusive, the bounding box clipped to the cube, points outside the ball rejected) until it has `homeworld_min_neighbors`, counting planets already there.
    3. The rest uniform in the cube, up to `players × planets_per_expected_player`. Every planet is at least `min_planet_spacing_du` from every other.
    4. The candidate order is a seeded Fisher–Yates shuffle.
    - Planet IDs are allocated in coordinate order, so an ID doesn't reveal which planets are candidates.
    - **The player limit** in the default cube is where random placement runs out of room for candidates: 241 to 254 players over seeds 0 to 11 (the packing bound allows 901). Past it, generation stops with `Exhausted { what: "homeworld candidate", .. }`.
    - **Why A:** Tom: "I don't want to grow the cube with players, as worldgen will definitely be rewritten at some point. You may increase the size of the cube or fix the generation." So option C (scaling the cube with players) is out. A bigger fixed cube only makes small worlds sparser. A guarantees every homeworld its neighborhood by construction, at any player count. It's deliberately minimal, since worldgen is temporary.
    - **Superseded, option B** (P1.12, provisional): planets uniform in the cube, candidates chosen among the planets that happened to have enough neighbors. Under the default rules it refused small worlds (`Infeasible("too few planets qualify as homeworld candidates")`, below roughly 31 to 40 players), so it is removed, along with the denser test rules that worked around it.
  - **Randomness**: `ChaCha8Rng::seed_from_u64(seed)` is the only source, from `rand_chacha =0.9.0` (default features off).
    - That version is already in the tree through opentelemetry_sdk's rand 0.9, so the graph gains no crate or duplicate. The guardrail fixture's 0.10.0 is a lint control only.
    - A unit test pins the first outputs for seed 42, so an upgrade that changed the stream fails before it changes worlds.
    - If telemetry moves to rand 0.10, the pin is revisited (it would then become a duplicate).
  - **Integer-exact sampling**:
    - `below(n)` by rejection of the top partial range: unbiased, with expected draws under 2.
    - Spacing is checked on exact squared distances in i128 against a `BTreeMap` grid (cell = spacing, 27 cells per check).
    - A candidate's neighbors are counted with the same inclusive `within` the neighborhood placement uses, by a scan of the planets placed so far.
    - The shuffle is Fisher–Yates with `below`.
    - Termination: each candidate and each planet tries at most `MAX_ATTEMPTS` (10,000) draws, then `Exhausted { what, placed }`, never a loop.
  - **Feasibility** (the P1.2 QA LOW carry; repaired after review-r2's M1 and M2 on 1325f22):
    - **`Rules::validate`** (independent of player count):
      - every worldgen distance is at most `MAX_WORLDGEN_DU` (10^12 distance units, a billion world units), the supported range that keeps every feasibility product exact in i128;
      - cube and spacings are whole world units;
      - homeworld spacing ≥ planet spacing, and ≤ the cube's diagonal;
      - with neighbors required, the neighbor radius ≥ planet spacing;
      - the neighborhood bound `(n + 1) × s³ ≤ (2r + s)³`: balls of radius s/2 around the candidate and its neighbors are disjoint inside the ball of radius r + s/2;
      - `planets_per_expected_player ≥ 1 + homeworld_min_neighbors`.
    - **`generate`** (count-dependent):
      - `NoPlayers`;
      - the packing bounds `n × s³ ≤ 2 × (L + s)³` for the planets and for the candidates (`Infeasible`). Balls of radius s/2 around points pairwise s apart are disjoint inside the cube widened by s/2, so n × (π/6) × s³ ≤ (L + s)³, and with π > 3 the stated bound is still necessary and integer-only. The first version used `n × s³ ≤ (L + s)³`, which is not necessary: separation does not imply disjoint s-cubes. review-r2's lattice of 4,000 points in a 160-unit cube at spacing 11 refutes it;
      - anything subtler is caught by `Exhausted`, an honest result even for feasible but dense parameters.
    - Every left-hand product is checked, and an overflow counts as larger than the exact right side, so decisions are the same in debug and release.
  - **Determinism**:
    - The same seed gives identical canonical postcard bytes, the bytes P2.2's state hash covers (D-024).
    - worldgen's own `tests/determinism.rs` joins `just determinism`: an in-process double run over generation, a generated world with three players joined and played for 100 hours, and a two-process run (`double-run-worldgen.bin`).
    - Timing: the 100-player default (2,000 planets) generates in about 0.1 s in a debug build and 0.02 s in release.

### D-032: Checked arithmetic in the core, rules and worldgen

- Date and package: 2026-10-18, the Phase 1 gate repair. Proposed by dev-build and approved by orch-lead. It extends [D-010](#d-010-determinism-bans-in-core-rules-and-worldgen)'s determinism bans.
- Why: the same class reached review three times (P1.6 solver aggregates, P1.12 feasibility, P1.11 score). Rules that validate drove an integer operation past its range, which panicked in debug and wrapped silently in release, so the two profiles decided differently. That breaks "Integer arithmetic" and the typed-error contract.
- Decision:
  - **The ban**: `clippy::arithmetic_side_effects` is forbidden at crate level in voidforge-core, voidforge-rules and voidforge-worldgen. It is applied with `cfg_attr(not(test), ...)`, so in-crate unit tests are exempt. No library item can allow or expect it (the gate's "no lint exceptions"), exactly like the D-010 bans.
  - **The two allowed forms**:
    - `checked_*` with a typed error, wherever rules-valid input or reachable state can drive the operation (the score: `ScoreOutOfRange`; Recall's return time: `unreachable_target` and `FleetOutOfRange`);
    - `strict_*`, which panics in every profile, only where a bound is proven. Each proof is in a code comment tagged D-032 and in the gate repair's arithmetic audit, which reviewers check.
  - **The audit**: all 74 flagged operations at ab984fd are classified in `missions/voidforge-mvp/proof/phase1-gate-repair/arithmetic-audit.md`: 3 sites fixed with regressions, the rest strict with proofs.
  - **The guardrail fixtures** (D-012's harness):
    - `arithmetic.rs` must fail with the lint in each crate; `arithmetic.ok.rs` (checked and strict) must pass;
    - `exceptions.rs` refuses an `allow` of it (E0453);
    - the `floats.ok.rs` and `clocks.ok.rs` controls use checked operations.

    The harness covers 133 cases with these (136 with the addendum's `dependency_sections.ok.rs` harness control).
  - **Release overflow checks**: `overflow-checks = true` in the workspace's `[profile.release]`, so code outside the ban (the host and the binaries from Phase 2) panics on overflow instead of wrapping.
  - **New code** in these crates writes `checked_*` or `strict_*`; the lint enforces it. A strict site needs its bound argued in the review.

### D-033: Carried obligations from Phase 1

- Date and package: 2026-10-18, the Phase 1 gate repair (review-r1's gate verdict). These obligations lived only in mission files; they are recorded here with their target packages.
- Decision:
  - **P2.5** (snapshots and restore): restore must not rely on `World::check_links` for gameplay fields. It is a structural check only (D-022: "not a gameplay validator"; P1.3 LOW).
  - **P2.9** (the universe bootstrap):
    - It caps the total world size an operator can ask for (players × planets per player; P1.12 QA LOW). **Done in D-043** (`MAX_PLANETS = 100_000`).
    - **Superseded on 2026-10-18** by D-031 option A (Tom's decision): any player count up to about 240 generates under the default rules, so the bootstrap and P3.6 need no minimum player count or denser rules. (It read: under option B, worlds below roughly 31 to 40 expected players were refused, so P2.9 and P3.6 had to use at least about 40 players or denser rules.)
  - **P3.6** (the end-to-end scenario): dex configuration parity between local and CI becomes a mechanical check (a Phase 0 carry).

### D-034: Schema and migrations, sqlx, and the Database tests stage

- Date and package: 2026-10-18, P2.1. Proposed by dev-design, acting as builder (`slices/19-p2-1-schema/proposal-schema.md`). Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. None of it is game intent.
- Decision:
  - **Tables**: `log_records` and `snapshots` match the [Persistence](Voidforge%20Architectural%20Design.md#persistence) tables column for column. `accounts` follows [Decision 9](Voidforge%20Technical%20Plan.md#decisions). They're created by three up-only sqlx migrations in `crates/voidforge-store/migrations/` (`0001_log_records`, `0002_snapshots`, `0003_accounts`), and `voidforge_store::migrate` applies them from Rust.
  - **Nullability is read literally**: only `log_records.player_id` and `log_records.idempotency_key` are nullable. An `advance` record writes JSON values in `payload` and `outcome` (for example JSON `null`), never SQL NULL. `wall_time` and both `created_at` columns default to `now()`.
  - **Constraints** (each one encodes a documented invariant):
    - `log_records`:
      - `kind` is one of `command`, `advance`, `rules_change` and `system`;
      - `UNIQUE (player_id, idempotency_key)` ("unique per player"; NULLs stay distinct, so keyless records never collide);
      - a key needs a player;
      - `seq >= 1`;
      - `rules_version >= 0`, since core's version is `u32` and P2.3 converts with `try_from`;
      - `events` is a JSON array.
    - `snapshots`:
      - `seq >= 0`, where 0 is a snapshot before any record (the P2.9 bootstrap);
      - `rules_version >= 0`;
      - `state_hash` is exactly 32 bytes (BLAKE3-256, D-024).
    - `accounts`:
      - `player_id` is the primary key and must be UUID version 7. The check is `coalesce(uuid_extract_version(player_id), 0) = 7`: the function returns NULL outside the RFC 9562 variant, and a NULL check would pass. A test found this.
      - issuer and subject are non-empty, and `UNIQUE (issuer, subject)`.
    - `game_time` is unconstrained, because core's `i64` time refuses no sign, and the table is never stricter than the engine.
    - Gap-free `seq` is the single writer's job (P2.3); there's no trigger.
  - **No foreign keys.** The log must replay into a database without accounts (P2.6 golden logs, P2.7 replay). A bootstrap snapshot has no record, and old records may be pruned.
  - **Migrations only add**:
    - in CI, `.github/scripts/check-migrations-only-add.sh` fails if a migration on the base revision is modified, renamed or deleted, or if a new one doesn't sort after the base's highest version. It has 15 regression cases, five of which also check the reason it gives;
    - at run time, sqlx refuses an applied migration whose checksum changed (a named test).
    - A destructive statement in a new migration is a review matter: no regex can judge SQL soundly.
  - **sqlx `=0.9.0`**, with no default features plus `postgres`, `runtime-tokio`, `macros` and `migrate`. It's a normal dependency of voidforge-store only.
    - No TLS, because Postgres is on localhost and a CI service. No `json` or `uuid`, which P2.3 and P3.3 add with their own entries.
    - `cargo tree -e normal,build` shows every new crate reachable from voidforge-store and nothing else. Core's, rules' and worldgen's trees are byte-identical to main's (`proof/dependency-reach.txt`).
    - New license: Zlib (foldhash).
    - The duplicates, each a `deny.toml` skip with its reason:
      - sqlx-core is still on the RustCrypto 0.10 generation, while sqlx-postgres moved to 0.11: sha2, digest, block-buffer, crypto-common and cpufeatures;
      - base64 0.22 (the telemetry stack uses 0.23);
      - hashbrown 0.16 (indexmap uses 0.17);
      - rand, rand_core and getrandom 0.10/0.4, used by sqlx-postgres for SCRAM nonces. Until now these were in the tree only through proptest as a dev-dependency (D-024), and cargo-deny leaves dev-only duplicates out by default. Now they're normal dependencies, reached only from voidforge-store.
    - 0.8.6 was compared: it brings 6 duplicates (including rand_chacha 0.3 beside worldgen's pinned 0.9) and two unlisted licenses, so 0.9.0 is kept.
  - **Offline query metadata**: `.sqlx/` at the workspace root, written by `cargo sqlx prepare --workspace -- --all-targets` against a migrated database. With `DATABASE_URL` unset, the macros read it, so `lint` and `test` build without Postgres.
  - **sqlx-cli `=0.9.0`**, a tool, built with `cargo install sqlx-cli@0.9.0 --locked --no-default-features --features postgres`. taiki-e/install-action has no manifest for it; rust-cache keeps `~/.cargo/bin`.
  - **Where the Postgres tests run**:
    - The store's tests are `#[sqlx::test]` with `#[ignore = "needs Postgres: just db-test"]`, so `lint` and `test` compile and lint them but don't run them.
    - `.github/scripts/database.sh` runs them with `--run-ignored only`, after applying the migrations to an empty database twice (the second run must apply nothing) and running `cargo sqlx prepare --check`.
    - A cargo feature would have hidden the tests from clippy. Skipping when `DATABASE_URL` is unset would have been a silent pass.
  - **The `database` CI job** uses a Postgres service with the compose file's image digest and database `voidforge_test`. It runs the guardrail, its cases and `database.sh` on every pull request and on main. **Making it a required check needs a ruleset change that agents can't make.** The prepared body is in the P2.1 proof, parked for the owner, as in P1.5.
  - **Local runs and the owner's data**: `just db-test` runs the same commands against the `just up` stack.
    - `database.sh` refuses any `DATABASE_URL` whose database isn't `voidforge_test`.
    - It only ever creates `voidforge_test`, and only ever drops databases named `_sqlx_test_*` (before and after each run, so nothing accumulates).
    - **Amended at the Phase 2 gate** (D-044, QA O1): it also creates and drops its lock database `voidforge_test_lock`, so one run at a time uses a server, and its cleanup never terminates a session.
    - It never connects to `voidforge`.
    - `just migrate` has no default target: it requires an explicit `DATABASE_URL`. Applying the schema to the owner's `voidforge` database stays with the owner.
- Carried obligations:
  - **P2.4: a key is unique per player forever, but the host remembers keys only for a window.** A key reused after the window would look new to the host, then fail the append on the unique constraint, and a failed append is fatal. So one client could stop the host. P2.4 must refuse an expired key before the append, or keep the window covering the whole log.
  - **P2.3**: write `rules_version` with `i32::try_from`, and write JSON values (not SQL NULL) in an advance record's `payload` and `outcome`.
- Where it's enforced: the migrations; `crates/voidforge-store/tests/database.rs` (19 Postgres tests); `.github/scripts/{check-migrations-only-add.sh, test-check-migrations-only-add.sh, database.sh}`; the CI job `database`; `deny.toml`; and the [version table](versions.md).

### D-035: Snapshot codec, header, hash and engine build

- Date and package: 2026-10-18, P2.2. Proposed by dev-design, acting as builder (`slices/20-p2-2-snapshot-codec/proposal-codec.md`). Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. None of it is game intent.
- Decision:
  - **One encoding, two calls, one guard.** The canonical encoding is postcard with its default configuration (D-024).
    - `voidforge_store::canonical::to_bytes` and testkit's `determinism::canonical_bytes` both call `postcard::to_allocvec`.
    - Store's `determinism` tests assert that they give identical bytes on every harness world, event sequence and command list (`canonical_encoding_is_the_determinism_suites`).
    - Any non-default postcard configuration (a flavor, a different integer form) must change both places, and the guard fails if one is missed.
    - **Declined: making store the one definition and testkit depend on it.** That would pull sqlx and tokio into the test builds of every crate that uses testkit, and change the Project layering table, all for a one-line function. testkit keeps depending on core and rules only.
  - **Snapshot bytes are a self-describing envelope**, `MAGIC ‖ header ‖ payload`:
    - `MAGIC` is `b"VFSNAP"`;
    - the header is the canonical encoding of `Header { format, rules_version, engine_build, game_time_ms, state_hash }`, and this build writes and reads format 1;
    - the payload is the World's canonical bytes, to the end of the input.
    - The Architectural Design's `snapshots.payload` ("Serialized World") is read as **this whole envelope**, so the format version and the hash travel with the World, also outside Postgres (P2.6, P2.7).
    - The other columns repeat the header (`state_hash`, `rules_version`, `engine_build`, `game_time`); P2.5 checks they agree, and the writer supplies `seq`.
  - **The hash covers the World payload only**: `state_hash = BLAKE3-256(payload)`, header excluded. The same World has the same hash under any build or format. That's D-024's promise, held as `state_hash_is_blake3_of_the_determinism_canonical_bytes`.
  - **Decoding goes through core's serde boundary, and only canonical bytes are accepted.** `decode(bytes, Expected { rules_version, engine_build })` checks, in order, each a typed `SnapshotError` and never a panic:
    1. the magic;
    2. the header (`Truncated`, `BadHeader`);
    3. the format (`UnknownFormat`);
    4. the expected rules version and build (`RulesMismatch`, `BuildMismatch`);
    5. the hash (`HashMismatch`), before any byte reaches serde;
    6. the World through `try_from` and `check_links` (`BadPayload`; `Rejected` when the World refuses);
    7. no trailing bytes (`TrailingBytes`);
    8. the header against the World (`HeaderWorldMismatch`);
    9. re-encoding gives the payload back (`NonCanonical`).
    - So encode, decode and re-encode is identical by construction.
    - `decode_any` skips only step 4, for tools.
    - `encode` refuses a poisoned World (`Poisoned`, D-023).
  - **Engine build identity**: `EngineBuild` is 1 to 64 bytes of printable ASCII without spaces, and the codec takes it as an input.
    - `ENGINE_BUILD` is `"<workspace version>+<git commit>"`, set by store's `build.rs` from `VOIDFORGE_GIT_SHA` when set (CI and images), else `git rev-parse --short=12 HEAD`, else `unknown`.
    - Local builds are identified by their HEAD commit, not by uncommitted edits.
    - The core never sees it. The tests and the determinism suite pass fixed builds, so neither depends on git state.
  - **Dependencies:**
    - **blake3 `=1.8.7`** with `default-features = false, features = ["pure"]`: portable Rust, no assembly or C compiled, and the same hash in every mode. Its tree adds arrayvec, constant_time_eq, and cc, find-msvc-tools and shlex as build-time only. No new license (Apache-2.0 is taken from its OR expression) and no duplicate.
    - **postcard `=1.1.3`** and serde become normal dependencies of store. D-024's "reachable only through dev-dependencies" no longer holds for postcard, which store now uses at run time.
    - Store's dev-dependencies are testkit, worldgen and proptest, for harness worlds; none reaches the library.
    - Core's, rules', worldgen's and testkit's `cargo tree -e normal,build` are identical to main's (`slices/20-p2-2-snapshot-codec/proof/dependency-proof.txt`).
  - **Tests**:
    - `crates/voidforge-store/tests/snapshot.rs`: round trips on the busy world, an economy mid-advance with fleets and commands, and a generated world before and after Join game; the layout and hash; each refusal by variant; truncation at every length and every single-byte flip;
    - `crates/voidforge-store/tests/determinism.rs` joins the determinism suite (as worldgen's binary does): the guard, property round trips over testkit's `Scenario` and `Economy`, generated worlds, and in-process and two-process double runs over snapshot bytes. `.github/scripts/determinism.sh` runs it.
- Where it's enforced: `crates/voidforge-store/src/{snapshot.rs, canonical.rs}`, `build.rs`, the two test binaries, the determinism job, `deny.toml`, and the [version table](versions.md).

### D-036: The engine host loop, its log store and the record format

- Date and package: 2026-10-18, P2.3. Proposed by dev-design, acting as builder (`slices/21-p2-3-host-loop/proposal-host.md`). Lead ruling overnight 2026-10-17/18, endorsed by the advisor 2026-10-18. None of it is game intent.
- Decision:
  - **One thread owns the World.** `voidforge_host::spawn` starts a dedicated OS thread running a current-thread tokio runtime with every driver enabled, and the host loop is its only task.
    - Callers hold a `HostHandle`: `submit` through a bounded inbox, gets a `Receipt` (seq, t, outcome), `Busy` when the inbox is full (the API's 503), or `Stopped`. They also read the `ReadModel` and the counters.
    - `HostTask::join` returns why the host stopped. It stops by itself once every handle is gone.
  - **The store is built on the host's thread.** `spawn` takes a store constructor, because a database connection belongs to the tokio runtime that opened it. `PgLog::lazy` opens its connection on first use, on the host's runtime. The Postgres round trip found this: the memory store can't show it.
  - **The write path**, in order:
    1. wait for a command or the next queue entry (`select!`, biased to the inbox, against a sleep until `epoch + at_ms`), never polling; an idle host doesn't wake (`HostStats::wakes`);
    2. idempotency is P2.4;
    3. stamp t = max(wall clock − epoch, last t), where the clock is injected (`SystemClock`, or `ManualClock` for tests) and the epoch is configuration (`HostConfig::epoch_unix_ms`; **amended at the Phase 2 gate**: this once said "until P2.9", but the bootstrap records no epoch, and Phase 3 owns a stable source, D-044; **amended by D-048 and D-050:** `seed` records it and `serve` reads it); take the next seq, gap-free from 1 and after existing records, and refuse a World behind the log's last record;
    4. `apply(command, t)`, or `advance_to(t)` when only time has passed;
    5. one durable `append` for the whole turn: commands already waiting join it, up to `max_batch` (64), with no added delay;
    6. publish, then reply. **Corrected at the Phase 3 gate (D-055):** this once said "reply, then publish", but the code has always published first, and the API relies on it: when a command's reply arrives, the read model already shows its effect. A host test now pins the order.
  - **One record per step.**
    - A command record's `events` are `Applied.advanced` followed by the command's own events.
    - An advance record's `events` are what `advance_to` returned.
    - Replay calls the same core function, flattens the result the same way, and compares.
    - Rejected commands are logged with their reason.
  - **An advance that fires no events is not logged.** Why that's sound: D-024's observation invariance (one advance or many give identical bytes) guarantees that the next logged step, which advances from the last logged state through this instant, reaches the same state. The log is a complete history of events, not of wake-ups.
  - **The read model** (`seq`, `Arc<World>`, `Arc<Rules>`) is immutable, published through `watch` after every durable write **and after every step that changes the World without a record**. An eventless advance still changes rates and `valid_until` (for example a storage crossing), and without a publish, views would be `Stale` until the next command.
  - **Fatal errors:**
    - a failed append stops the host: nothing in the turn is acknowledged (its callers get `Stopped`), the queue is refused, and memory is dropped;
    - an engine error that poisons the World (D-023) stops it too, after the turn's earlier steps are appended and acknowledged; the poisoning command isn't logged.
  - **Typed records** (`voidforge_store::log::LogRecord`) behind the `LogStore` trait. `MemoryLog` (with injected append failures) and `PgLog` (one transaction per append) implement it.
    - Records are typed, never `serde_json::Value`, because a `PlayerId` is a `u128` that a `Value` can't hold exactly. `PgLog` writes the JSON columns as text and reads them back as text, and jsonb keeps big integers exactly.
    - The JSON forms (D-034: values, never SQL NULL):
      - `payload` is the command's serde JSON, or `null`;
      - `outcome` is `{"result":"accepted"}`, `{"result":"rejected","reason":"<code>"}`, or `null`;
      - `events` is a JSON array.
    - Columns: `player_id` is the UUID form, `wall_time` is the injected clock's milliseconds (exact both ways), and `rules_version` goes through `i32::try_from` (both stores refuse a larger value).
  - **Dependencies:**
    - tokio `=1.53.3` (rt, sync, time, macros), already in the tree. tokio-macros is newly allowlisted.
    - serde_json becomes a normal dependency of store.
    - No new sqlx features: UUIDs, JSON and timestamps bind as text or integers with SQL casts. The uuid crate stays with P3.3.
    - The host's dev-dependencies are testkit and sqlx (for `#[sqlx::test]`).
  - **Tests:**
    - `crates/voidforge-host/tests/host.rs`: one per write-path step and crash row, on the memory store with a manual clock;
    - `tests/postgres.rs`: the done-when, the same economy script through both stores giving identical records, receipts and World; extreme values; all-or-none appends; the documented JSON forms. It runs in the database stage, which now runs the `database` and `postgres` binaries by filter;
    - `tests/determinism.rs`: in-process and two-process double runs over the records, run by `determinism.sh`.
- Carried obligations:
  - **P2.5 and P2.7: replay must reproduce unlogged eventless advances implicitly.** A test must show that a snapshot taken after one, then replay of the later records, equals the uninterrupted run.
  - **P2.4: the key-reuse obligation (D-034) still stands.** Records carry `idempotency_key: None` until then.
- Where it's enforced: `crates/voidforge-host/src/{lib.rs, clock.rs}`, `crates/voidforge-store/src/log.rs`, the three host test binaries, `.github/scripts/{database.sh, determinism.sh}`, `deny.toml`, and the [version table](versions.md).

### D-037: Idempotency: keys at any age, the cache window, and key conflicts

- Date and package: 2026-10-18, P2.4. Proposed by dev-design, acting as builder (`slices/22-p2-4-idempotency/proposal-idempotency.md`). **Lead ruling; advisor review pending.** None of it is game intent. Q3 is API contract.
- Decision:
  - **A repeated (player, key) always gets its first receipt, at any age.** That's the original seq, t and outcome, with nothing applied or appended. This closes D-034's obligation by construction: no duplicate (player, key) can reach the append, where the table's unique constraint would make it fatal, so no client can stop the host with an old key.
  - **The window bounds only the cache.** `HostConfig::key_window_ms` (default 24 h of game time) is how long keys stay in memory. Each turn, the keyed submissions that miss the cache are looked up in the log in **one query** (`LogStore::find_keys`, on the unique `(player_id, idempotency_key)` index). At start, the cache is rebuilt from the window's keyed records (`LogStore::keyed_since`). The Architectural Design's sentence ("keys stay known for a configurable window") is amended in this PR.
  - **The cost:** a new key always misses the cache. So once the API sends a key with every command (Phase 3), every turn with new commands does one batched, indexed log read before applying. That's acceptable at MVP scale, and a **P5 load-test watch item**: if it shows, add a Bloom filter or a durable key index.
  - **A key conflict (API contract):** the same (player, key) with a different `Command` is **`HostError::KeyConflict { seq }`**, where seq is the key's first record. Nothing is applied or appended, and it's not a core `Rejection` (D-029's codes are game rules; this is a protocol error). **Phase 3 maps it to 422 Unprocessable Content with the code `idempotency_key_conflict`.**
  - **The key:** `IdempotencyKey` is 1 to 128 bytes of printable ASCII without spaces, per player. It's submitted with `HostHandle::submit_with_key`. `submit` stays keyless, and a keyless command is never deduplicated. The record stores the key with the player.
  - **Within one turn,** the cache is updated as each step is applied, so a repeat later in the same turn gets the first's receipt, and a conflicting reuse gets `KeyConflict`. Both are replied to only after the turn's append is durable. A replay or conflict isn't a step: it changes nothing and publishes nothing.
  - **A failed key lookup is fatal** (`Fatal::Lookup`): the host can't tell a new key from a used one, so it stops rather than guess.
  - **`own_events` amends D-036's outcome form.** An accepted command's outcome is `{"result":"accepted","own_events":n}`: the record's last n events are the command's own, and the ones before them came due in the apply's advance. A receipt rebuilt from the log (after a restart, or past the window) is then exact. Replay is unaffected; it still compares the flattened list.
  - **`MemoryLog` refuses a duplicate (player, key)** as the table does, so a duplicate reaching the append stops the host on the memory store too, and the tests see it.
- Where it's enforced: `crates/voidforge-host/src/lib.rs` (the lookup and cache in each turn); `crates/voidforge-store/src/log.rs` (`IdempotencyKey`, `find_keys`, `keyed_since`, `Outcome::Accepted { own_events }`); `crates/voidforge-host/tests/idempotency.rs` and `postgres.rs`; and the shared test driver, which retries every third command in the round trip and the determinism runs.

### D-038: Snapshots, recovery and the shared record→core function

- Date and package: 2026-10-18, P2.5. Proposed by dev-design, acting as builder (`slices/23-p2-5-snapshots-recovery/proposal-recovery.md`). **Lead ruling; advisor review pending.** None of it is game intent.
- Decision:
  - **The shared function lives in `voidforge_store::replay`.** Store is a crate both host and replay may depend on (Project layering), and it defines the record; core can't hold it, because it's pure and the record isn't a core type.
    - `step(world, Step::Command | Step::Advance, t, rules)` returns the flattened events, the record's outcome and the receipt's result.
    - `replay_record` runs `step` on a logged record and compares its events and outcome (`Diverged`). It refuses another build's record (`CrossBuildRecord`), an unsupported kind, and a malformed record.
    - `replay` runs a gap-free tail (`Gap`).
    - **The host's live path builds every record from `step`.** It never calls `apply` or `advance_to` itself, and a source-level test enforces that. So recovery and replay can't drift from the live path.
  - **Snapshots** are taken between turns, never mid-turn:
    - after a durable turn once `snapshot_every_records` (default 1,000) records were appended since the last one;
    - and at clean shutdown, unless the newest snapshot is already at the head.
    - The row follows D-035's mapping, with seq = the last record included. A snapshot after an eventless advance includes it.
    - **The read model names the log head from the start** (carry e, from dev-qa): a host spawned on a non-empty log publishes `seq` = the head, not 0.
    - **A failed write isn't fatal but is loud:** an error event and `HostStats::snapshot_failures`, and the next schedule point retries.
  - **Recovery** (`voidforge_host::recover`):
    1. **the newest snapshot, of any build, and the whole tail after it must be the running build's records** (replay refuses another build's record: `CrossBuildRecord`). This single rule covers:
       - a normal restart;
       - an engine upgrade (the old build's shutdown snapshot at the head);
       - a crash after an upgrade (the old build's snapshot plus the new build's tail);
       - a rollback from a clean shutdown (the newer build's snapshot at the head).

       It refuses any replay across builds, and a snapshot format this build can't read is a typed error. **Carry (f), from dev-qa.** Two earlier rules were rejected:
       - "a matching build first, else another build only at the log head" can't recover a crash after an upgrade;
       - "a matching build first" fails a rollback after a clean shutdown and can never do better than the newest of any build.

       No snapshot at all is `NoSnapshot`
    2. a strict `decode` (rules version in force, the row's build), with the row's columns cross-checked against the header (`ColumnMismatch`);
    3. the later records replayed with verification;
    4. `spawn`. The host catches up to now on its first wake and rebuilds the idempotency keys from the log (D-037).
  - **Verification is event replay plus the state hash** (D-033): every replayed record must reproduce its events and outcome, and byte identity is checked by canonical bytes and the state hash. `check_links`, which runs inside decoding, is structural only and doesn't validate gameplay fields.
  - **Unlogged eventless advances** (D-036's obligation) are reproduced implicitly: the next replayed step advances through the same instant to the same state (observation invariance, D-024). A snapshot taken after one includes it.
  - **The P2.2 review's LOWs:** the header must be its own canonical encoding (`NonCanonicalHeader`); `decode_any` is documented as inspection only, with build metadata unverified, and recovery never uses it.
- **Bounded repair 1** (dev-qa's findings, confirmed by review-r1):
  - **M1:** `recover` refuses a snapshot whose seq is past the log head (`SnapshotPastHead { snapshot_seq, head }`). Recovering from one would make the next acknowledged commands vanish at the following recovery. Tested through both stores.
  - **L1:** `replay_record` refuses a record whose `rules_version` isn't the supplied rules' (`RulesMismatch`), per Determinism rules.
  - **L2:** it refuses a command record whose `player` column isn't the command's player (`Malformed`).
  - **L3:** QA's two cases are in the suite: a record whose events were emptied diverges, and another build's *advance* record is refused.
- Where it's enforced:
  - `crates/voidforge-store/src/{replay.rs, log.rs, snapshot.rs}`;
  - `crates/voidforge-host/src/lib.rs` (`recover`, the schedule, the shutdown snapshot);
  - `crates/voidforge-host/tests/recovery.rs`: the crash table, byte identity (a named test and a property test), the carries, the snapshot choice, a tampered tail, another build's record, and the shared function;
  - `postgres.rs` (recovery through Postgres);
  - `determinism.rs` (a run through snapshot, restore and continue, in two processes).

### D-039: A building being demolished stops scoring when demolition begins

- Date and package: 2026-10-18, a follow-up after P2.5 (slice 24). **Tom's decision** (game intent), resolving D-030's provisional Q4; the brief is `missions/voidforge-mvp/tom-decision-score-demolition.md`.
- Decision:
  - A building counts in the score from the moment it is operational until its demolition begins. Buildings being demolished, demolished or cancelled count nothing; a building under construction still counts in proportion to the ingots delivered.
  - So a building's points leave the score at the exact instant `DemolishBuilding` is applied, not when the demolition ends.
- Why: demolition can't be cancelled, the building stops working at once, and nothing is refunded, so it is already lost to the player. D-030's reading A (counting until the demolition ended) kept points for a building that does no work.
- The [Game Design's Scoring table](Voidforge%20MVP%20Game%20Design.md#scoring) and the Architectural Design's score bullet now say this explicitly.
- Where it's enforced: `World::score` in `crates/voidforge-core/src/view.rs` (one match arm); `crates/voidforge-testkit/tests/views.rs` (`score_a_building_being_demolished_counts_nothing` and `score_drops_at_the_instant_demolition_begins`).

### D-040: Golden logs: scenarios, recording, the fixture build and bless

- Date and package: 2026-10-18, P2.6. Proposed by dev-build (`slices/26-p2-6-golden-logs/proposal-golden.md`). **Lead ruling; advisor review pending** (`ruling-lead.md`). None of it is game intent.
- Decision:
  - **Where the code lives (the plan's "testkit, host").** The scenarios are in testkit (`voidforge_testkit::golden`); the recording and the replay are in the host's tests (`tests/golden.rs`, `tests/common/golden.rs`). testkit stays below the host, with no new crate edge (D-035's reason). Store gains `LogRecord::{to_line, from_line}`, a record's one-line JSON form, which P2.7 can read too.
  - **The fixture build.** Goldens are recorded and replayed under `0.1.0+golden`, a fixed, test-only build identity, as every test passes a fixed build (D-035). A golden must replay on every commit, so the git-commit build can't be in it. Production recovery keeps D-038's real-build rule, and nothing relaxes the pin. `the_fixture_build_is_never_a_real_build` asserts `ENGINE_BUILD` is never the fixture. The rules version stays pinned, so a rules change fails the goldens until they are blessed again ("refreshed on rules changes").
  - **A golden** is `tests/golden/<scenario>/`:
    - `start.vfsnap`: the start World as a snapshot envelope (D-035);
    - `records.jsonl`: the host's log records, one per line. The JSON columns are values in D-036's forms, so a reviewer reads commands, outcomes and events directly;
    - `manifest.json`: the scenario and its description, the rules version, the build, the start hash, **the state hash after every record**, the end time and hash, and every player's score at the end.
  - **Recording**: the real host (`spawn`, `MemoryLog`, a `ManualClock`). The clock moves through each due event's own time, so advance records are stamped when their events came due, as with the system clock. At each cue the action is computed from the published World. Each cue states the outcome it must get (accepted, or rejected with a reason code), so a scenario can't quietly stop doing what it says. A keyed cue can be retried at once: it must get its first receipt and append nothing (D-037). The recording is then replayed, and it must equal the host's own World at the end, byte for byte.
  - **Replay** (`verify`):
    - the start is decoded strictly under the fixture build and the rules;
    - each record goes through `store::replay` (events, outcome, gap, build and rules checked), then its state hash is checked;
    - then the end hash and the scores.
    - The first failure names its record: a tampered event is `Diverged` at its seq, a tampered hash is `Hash { seq }`, and a dropped record is a gap at the next seq. That's the groundwork for P2.7.
  - **Only through `just bless`.** The freshness check, `the_goldens_are_what_a_fresh_recording_gives`, records every scenario again and compares each file byte for byte, and also checks one golden per scenario. A hand edit, or a behavior change that wasn't blessed, fails it and names the file and line. `just bless` runs the ignored `bless` test with `VOIDFORGE_BLESS=1`, prints new, unchanged or CHANGED per golden, and refuses goldens with no scenario. A PR that blesses calls out the output for review.
  - **Where they run**:
    - the golden binary in `.github/scripts/determinism.sh` (the CI table's golden replays) and in `test`;
    - `every_golden_recovers_through_postgres` in the database stage: each golden's start and records go into Postgres, read back exactly through jsonb, and `recover` reaches the last checkpoint and then the end hash (the Phase 2 gate).
  - **The first goldens**, all on Rules v0:
    - `start-and-build`: joins, builds, a cancellation, a demolition to its end;
    - `starve-and-resume`: starved constructions with an even split, full storage halting and resuming;
    - `ships-and-colonize`: three ships at once and a cancelled waiting build, and a same-millisecond colonization race with a removed fleet and a failure;
    - `transport-and-recall`: Transport, Move with Trigger unload, a recall, a return and a disband;
    - `rejections-and-retries`: a rejection per command family, and keyed retries;
    - `whole-loop`: the Phase 1 gate's hand-derived loop. Its recorded score, 3,239, is asserted against QA's hand derivation.
    - A coverage guard (exhaustive matches) fails unless the goldens accept every command, produce every event, and hold a rejection and an advance.
- Where it's enforced: `crates/voidforge-testkit/src/golden.rs`; `crates/voidforge-host/tests/{golden.rs, common/golden.rs, postgres.rs}`; `crates/voidforge-store/src/log.rs` (`to_line`, `from_line`) and `tests/line.rs`; `tests/golden/`; `justfile` (`bless`); `.github/scripts/determinism.sh`.

### D-041: The replay CLI: one verification path, the build pin and exit codes

- Date and package: 2026-10-18, P2.7. Proposed by dev-build (`slices/27-p2-7-replay-cli/proposal-replay-cli.md`). **Lead ruling; advisor review pending** (`ruling-lead.md`). None of it is game intent.
- Decision:
  - **One verification path, in store.**
    - `voidforge_store::golden` now holds the golden format and `verify_golden`, moved from the host's tests. This amends D-040: the host's tests still record, and they verify through store.
    - `voidforge_store::verify` holds `verify_log`. It works over any `LogStore`: the start snapshot is decoded strictly and cross-checked against its row, every later record goes through `replay::replay_record`, and every later snapshot row is a checkpoint. A Postgres log carries no per-record hashes, so its snapshots are its checkpoints.
      - Each later snapshot is decoded strictly and cross-checked against its row, like the start.
      - The replayed World is brought to the snapshot's own game time, since a snapshot may follow unlogged eventless advances (D-036); any event on the way is a divergence. It must then have the snapshot's hash.
      - Any snapshot past the log head is refused, as recovery refuses it.
      - These rules come from dev-qa's QA repair of c29210c: F1, a shutdown snapshot after an eventless advance was reported diverged; F2, a corrupt, past-head or inconsistent later snapshot verified.
    - Both report a `VerifyError`: `Diverged`, `Refused` (another build or rules version) or `Input`.
    - `ReplayError::Diverged` now carries what the record holds and what replay produced, in the log's JSON form.
    - `LogStore` gains `snapshot_index` (snapshot rows without payloads) and `snapshot_at`. `PgLog` gains `lazy_url`.
  - **The command line** (`voidforge-replay`, clap):
    - `golden <PATH>...`: goldens under the fixture build, with `rules/v<N>.toml` from the nearest ancestor or `--rules`;
    - `postgres --rules <FILE> [--database-url] [--from] [--to] [--build]`;
    - `inspect golden|postgres`: metadata through `decode_any`, labeled unverified in text and JSON (D-035's caveat);
    - `--json` on all of them.
    - There's no interactive mode, and the database URL is never printed.
  - **The build pin.** **Amended at the Phase 2 gate** (D-044, R1 LOW): the pin is on the records, as in recovery (D-038). Every snapshot row, the start's included, decodes under the build its row names, so an upgraded build's records verify on an earlier build's snapshot. The rules version is pinned everywhere. The expected build is the binary's own `ENGINE_BUILD`. `--build <ID>` asserts another, such as a test build or an earlier deploy's. **A pass under `--build` means this binary's code reproduces that log, not that the named build's code was verified.** A production incident log is verified by its own build's binary. `--help`, the crate guide and the output say so, and the output names the build and whether the flag gave it. Goldens always use the fixture build (D-040).
  - **Exit codes (a stable contract):**
    - 0: verified;
    - 1: diverged;
    - 2: usage (clap);
    - 3: refused (build or rules pin);
    - 4: input error;
    - 5: telemetry failed to start, or failed to shut down after a pass (a failing verification keeps its own code; D-016).

    With several sources, the exit code is the first failing source's.
  - **Output.** Text by default, or one JSON document with `--json`. The first divergence gives its `seq`, `what`, `expected` and `found`. For a gap (a removed or reordered record) the seq is the one expected there; otherwise it's the record's own. Stdout holds no times, so the same input gives byte-identical output, and the trace ID goes to stderr.
  - **Dependencies:**
    - **clap `=4.6.7`**, with std, derive, help, usage, error-context and env, and default features off (so no color crates). New crates: clap, clap_builder, clap_derive, clap_lex and anstyle. The license is MIT OR Apache-2.0; there's no new license and no duplicate.
    - anyhow, also named in the Tech stack, isn't added: the errors are typed and nothing needs it.
    - The replay crate's normal dependencies are core, rules, store, telemetry, tracing, tokio, serde, serde_json and clap.
  - **Where it runs:**
    - `tests/cli.rs` (the binary as a process, on every golden and on tampered copies) runs in `test` and in `determinism.sh`;
    - `tests/postgres.rs` runs in the database stage.
    - `just replay` runs the tool.
- Where it's enforced: `crates/voidforge-store/src/{golden.rs, verify.rs, replay.rs, log.rs}`, `crates/voidforge-replay/`, `crates/voidforge-host/tests/{golden.rs, common/golden.rs}`, `.sqlx/`, `deny.toml`, the [version table](versions.md), `justfile`, `.github/scripts/determinism.sh`.

### D-042: The crash-and-retry harness

- Date and package: 2026-10-18, P2.8. Proposed by dev-build (`slices/28-p2-8-crash-retry/proposal-crash.md`). **Lead ruling; advisor review pending** (`ruling-lead.md`). None of it is game intent.
- Decision:
  - **A kill is a real process death at a seeded point.**
    - `crates/voidforge-host/tests/crash.rs` re-invokes its own test binary as a child (the ignored `crash_child`). The child recovers from the store (D-038), runs the real host with a `ManualClock`, and talks JSON lines over stdin and stdout, prefixed `@crash `.
    - The child calls `std::process::abort()` at the Nth hit of a named kill point, with the point and N chosen from the seed. So no destructors, flush, reply or snapshot happen after it.
    - The kill points live in the child's store wrapper and protocol loop, which are test code. **No production code has a hook.**
  - **The kill points and their crash-table rows:**

    | Point | Crash-table row |
    | --- | --- |
    | `append.before` | before the append |
    | `append.during` | before the append (atomicity) |
    | `append.after` | after the append, before the reply |
    | `reply.after` | after the reply |
    | `snapshot.before`, `snapshot.during` (file store only), `snapshot.after` | between the reply and the snapshot |
    | `recover.during` | during recovery |

    - A kill inside a multi-command turn is asserted as hit.
    - Per batch, the parent checks by effect that a batch killed before or during its append is absent after the death, and one killed after it is durable.
  - **Postgres's `append.during` dies inside PgLog's own open transaction.**
    - A test-only trigger on `log_records`, armed through a `crash_hold` table, holds PgLog's first INSERT in `pg_sleep`. The child aborts once it sees that backend sleeping.
    - The test database's `client_connection_check_interval` is 20 ms, set with `ALTER DATABASE` because it must be in place before a statement starts. The server notices the dead client and rolls the transaction back.
    - This is PgLog's exact statements, with no copied SQL and no hook. A Postgres snapshot is one autocommit INSERT, so Postgres has no separate `snapshot.during`.
    - The harness's control SQL (the trigger, the hold, `pg_stat_activity`) is test-only and uses `sqlx::raw_sql`, not checked queries.
  - **The memory variant is a file-backed test store,** `FileLog` (`tests/common/filelog.rs`): JSONL records, each append ending in a commit line and `sync_all`, with a torn tail discarded. That way a death keeps exactly what was durable.
  - **Clients retry every unacknowledged command with its key** in the next life. The last life has no kill, so it completes the script and shuts down cleanly.
  - **The checks, after every seed:**
    - exactly one record per (player, key), and none unplanned;
    - each client's final receipt equals its record (seq, t, outcome, own events);
    - `verify_log` from the seq-0 snapshot (D-041);
    - gap-free seqs;
    - the log and the World at the end equal a reference host that never died, given the logged commands at their logged times.
  - **Determinism:** each life's kill point and N are functions of the seed. How a turn's commands are batched depends on scheduling, so the records inside a multi-command turn may differ between runs of one seed. The checks don't depend on it, and a failure names its seed. **Amended (OPR.42, test only):** the mid-turn coverage assertion did depend on it, and it failed once in CI (a0a6e6b), when the host took each command alone. The child's store wrapper now holds the host's next append while the child fills the inbox, so every submit's turns are `[first]`, then `[the rest]`, on every run. The host forms a batch when it takes its first command, so only a group of three commands makes a multi-command turn, and the per-PR seeds run 60 commands. The per-PR file-store run is now the same on every run (200 of 200 under load, one mid-turn kill each).
  - **Bounds:**
    - per PR, 12 seeds of 40 commands on the file store in `test` (about 5 s; **60 commands, about 7 s, since OPR.42**), and 4 seeds of 30 commands on Postgres in the database stage (about 6 s; the filter gains the crash binary's Postgres test);
    - the nightly shape (P5.3 schedules it) is the ignored `crash_nightly`, with `VOIDFORGE_CRASH_SEED_BASE`, `VOIDFORGE_CRASH_SEEDS` and `VOIDFORGE_CRASH_COMMANDS`.
- Where it's enforced: `crates/voidforge-host/tests/{crash.rs, common/filelog.rs}`, `.github/scripts/database.sh`.

### D-043: The universe bootstrap, the world-size cap and `just seed`

- Date and package: 2026-10-18, P2.9. Proposed by dev-build (`slices/29-p2-9-bootstrap/proposal-seed.md`). **Lead ruling; advisor review pending** (`ruling-lead.md`). None of it is game intent.
- Decision:
  - **The world-size cap** (D-033's carry, the P1.12 QA LOW): `voidforge_worldgen::MAX_PLANETS = 100_000` on players × planets per expected player.
    - It's checked before anything is allocated, as a typed `WorldgenError::TooLarge { planets, max }`, and the error names the limit.
    - Measured in release (generation plus canonical bytes): 2,000 planets in 6 ms (74 KB); 20,000 in 47 ms (0.8 MB); 100,000 in 0.26 s (4.1 MB). Linear growth.
    - At Rules v0 the cap is 5,000 players, so it binds only for custom, larger cubes. Below it, the default cube refuses earlier, in two ways (**amended at the Phase 2 gate**, D-044; measured by dev-qa at P2.9):
      - from about 241 to 256 players, depending on the seed, homeworld candidates run out of room: `Exhausted`;
      - from 902 to 5,000 players, the packing pre-check refuses before any draw: `Infeasible`. The pre-check's bound (about 901) is a necessary condition, so the `Exhausted` limit binds first.
      - Both are world-generation errors: `voidforge-server seed` exits 4 for them (only `TooLarge` and no players are refusals, exit 3).
  - **`voidforge-server seed --seed --players --rules [--database-url] [--json]`:**
    1. generate (option A, D-031);
    2. encode the snapshot under this binary's `ENGINE_BUILD`;
    3. `voidforge_store::bootstrap`: connect, apply the migrations, then, in one transaction with both tables locked (`EXCLUSIVE`), refuse unless `snapshots` and `log_records` are empty, and write the snapshot at seq 0.
    - **A universe is never overwritten:** the refusal is `NotEmpty` and names the existing seq-0 state hash.
    - The output is the state hash (or one JSON document). The database URL is never printed.
    - Exit codes as D-041's: 0 seeded, 2 usage, 3 refused (not empty, too large, or no players), 4 input or database error, 5 telemetry.
    - The state hash covers the World only (D-035), so the same seed, players and rules give the same hash under any build.
  - **`just seed` and owner safety:**
    - `.github/scripts/seed.sh` targets only `voidforge_dev` on the local stack (created if missing). It never names or migrates the owner's `voidforge` database (D-034 stands).
    - `just seed` refuses (exit 3) when `voidforge_dev` holds a universe.
    - `just seed-reset`, the only reset, drops and recreates `voidforge_dev` (the name is fixed in the script), then seeds.
    - The defaults are `SEED=20261018` and `PLAYERS=100` on Rules v0; `RULES=fast` uses `rules/v0-fast.toml`. Its state hash under Rules v0 is `63185376ae382891972632b6f15eb52cf87816dbce27a20a48c2efa23ea487f5`, pinned in the database-stage test. (Since D-091 it is `33b0063e…`, the same World in the catalog's bytes.)
    - The script builds with `SQLX_OFFLINE=true`, so queries are checked against `.sqlx/`, never against the dev database.
    - Phase 3's local server runs against `voidforge_dev` too.
  - **Dependencies:** the server gains clap (D-041), serde, serde_json, tokio, rules, store and worldgen; its tests gain host, core, testkit and sqlx. There's no new crate in the tree.
  - **Tests:**
    - `crates/voidforge-server/tests/cli.rs` covers the cap and no players (exit 3, before any connection), a bad URL (exit 4, never echoed), and usage (exit 2);
    - `tests/postgres.rs` (database stage) covers the pinned hash on two fresh databases, equal to `generate` in-process; a second seed refused with the database unchanged; and the host recovering from seq 0 (D-038), serving a Join game, and recovering again with the player.
- Carried from P2.8 (R2 LOW): `CRASH_DEBUG` keeps the crash harness's child stderr piped and echoes it, so the kill marker is always parsed.
- Where it's enforced: `crates/voidforge-worldgen/src/lib.rs`, `crates/voidforge-store/src/lib.rs` (`bootstrap`), `crates/voidforge-server/`, `.github/scripts/seed.sh`, `justfile`, `.sqlx/`.

### D-044: Phase 2 gate repair: verification failures, the record pin, the database-stage lock and the epoch

- Date and package: 2026-10-18, the Phase 2 gate repair (the lead's gate brief on 145daee: QA PASS, review-r1 CLEAR, review-r2 REQUIRES REPAIR). Proposed by dev-build. None of it is game intent.
- Decision:
  - **A failure is never a value** (review-r2 L1). `verify_golden` once turned a core scoring error into `i64::MIN`, so a manifest naming that number verified while the core returned `ScoreOutOfRange`.
    - Now a scoring error is `VerifyError::Diverged` (`scores`), naming the player and the core's error. `voidforge-replay golden` exits 1.
    - The sweep of the verify paths (store's `golden`, `verify` and `replay`, and the replay CLI) found one more: the CLI's golden search skipped a directory entry it couldn't read, so a directory of goldens could pass on the readable rest. An unreadable entry is now an input error (exit 4).
    - Round 2 (dev-qa L1, confirmed by review-r2): a directory holding a golden's snapshot or records but no `manifest.json` was also passed over, and the sweep reported verified. It's now an incomplete golden: an input error naming it (exit 4), reported beside every other source found. A directory with none of a golden's files is still passed over.
    - The rest are display fallbacks for report text only (`events_json`, `outcome_text`, the CLI's text for a pass). Every comparison is typed.
  - **The build pin is on the records** (review-r1 LOW, the shared-path principle). `verify_log` once decoded every snapshot row under the pinned build, while recovery decodes the row under its own build (D-038). So after an engine upgrade, recovery accepted a tail that `voidforge-replay postgres` refused.
    - Now every snapshot row, the start's included, decodes under the build its row names, and the pin applies to records only. The rules version stays pinned everywhere.
    - A row naming another build than its payload's header is a divergence at that snapshot, like any other column mismatch.
    - The host's upgrade matrix (`upgrade_cases`, on memory and Postgres) now checks that `verify_log` agrees with recovery: from A's snapshot, B's records verify under B's pin, and A's pin refuses B's first record.
  - **The database stage holds a lock, and its cleanup never ends a session** (dev-qa O1). On the shared local stack, one seat's `just db-test` force-dropped every `_sqlx_test_*` database and killed another seat's live run.
    - `database.sh` takes `voidforge_test_lock` (CREATE DATABASE is atomic) before anything else, through `.github/scripts/database-lock.sh`. A second run waits up to `VOIDFORGE_DB_LOCK_WAIT` seconds (default 1,800), then fails naming the holder and the command that clears the lock.
    - The lock's comment names its holder's host and pid. **A lock whose holder is no longer running is refused, never taken over**, with the exact command that clears it. Round 1 took such a lock over, and review-r2 (M1) showed two waiters that both saw the dead holder could both enter, the second dropping the first's live lock. A run killed before its exit trap is the only way to leave one, so clearing it by hand is rare.
    - A release drops the lock only while its comment still names that run.
    - `.github/scripts/test-database-lock.sh` is the regression. It drives the same functions against the real server on a scratch lock of its own run, `voidforge_test_lock_selftest_<pid>`, dropped on exit, with review-r2's two-contender interleaving made deterministic: both runs refuse, neither enters, and the stale lock is untouched. It also covers a free lock, a live holder and a release of another holder's lock. Every worker runs under a hard timeout (`LOCK_TEST_TIMEOUT`, default 60 s), so a lock that deadlocks or loops fails its case instead of hanging the run. An earlier version used bare waits and hung under the takeover mutant. `just db-test` and the CI database job run it before `database.sh`.
    - Round 3 (dev-qa M1, confirmed by review-r2): the self-test once used one fixed scratch name. Two `just db-test` runs started together dropped each other's scratch lock and both failed before reaching the real lock. Now each run has its own, and a fifth case runs two copies of the self-test at once, which must both pass.
    - Cleanup drops only idle `_sqlx_test_*` databases, without `FORCE`. Before a run, a test database in use is an error (exit 2): another test run is using the server. After a run, one in use is left with a warning. sqlx's bookkeeping rows are cleared only for databases that are gone.
    - It doesn't help a direct `cargo nextest` against `voidforge_test`, which takes no lock, and sqlx's per-test database names are fixed, so two runs of the same test still collide (the later one fails, and nothing is killed).
    - Checked on the local stack: a live holder makes a run wait, then fail; an in-use test database stops a run and survives it; a stale lock is refused. Two `just db-test` runs started together (self-test, then `database.sh`) run one after the other, both green: the second waits for the real lock.
  - **The universe epoch** (review-r2 INFO). D-031 and D-036 said P2.9 would record or set the epoch. It doesn't: the bootstrap writes a time-0 World, and `HostConfig::epoch_unix_ms` is supplied by the caller. Those promises are amended.
    - **Obligation for Phase 3, P3.4** (the first package that starts the host in the server, projects views to now and returns UTC times): the server's startup takes a stable epoch, the same value on every start, from configuration or from a durable record written at seeding. A changed epoch would move game time for every player. **Amended by D-048 and D-050:** it moved to P3.4s, and the epoch is a durable record written by `seed`.
  - **D-043's wording**: the default cube's limits are `Exhausted` from about 241 to 256 players (seed-dependent) and `Infeasible` from 902 to 5,000, below the 5,000-player cap.
- Carried: `crash_nightly` shares the per-PR `file-{seed}` scratch prefix; it gets its own before P5.3 schedules it (review-r1 INFO).
- Where it's enforced: `crates/voidforge-store/src/{golden.rs, verify.rs}`, `crates/voidforge-replay/src/main.rs`, `crates/voidforge-store/tests/verify.rs`, `crates/voidforge-host/tests/{golden.rs, common/mod.rs}`, `crates/voidforge-replay/tests/{cli.rs, postgres.rs}`, `.github/scripts/{database.sh, database-lock.sh, test-database-lock.sh}`, `.github/workflows/ci.yml`, `justfile`.

### D-045: The public API wire contract

- Date and package: 2026-10-18, P3.1. Proposed by dev-build (`slices/31-p3-1-api-types/proposal-api-types.md`). Lead ruling, with an addendum on the dependency audit and the 401 codes (`ruling-lead.md`). None of it is game intent; all of it is API contract. The advisor may review it, and any amendment lands as a follow-up before Phase 4 consumes the contract.
- Decision:
  - **`voidforge-api-types` holds the contract** as plain serde types with no workspace dependency (`command`, `event`, `view`, `error`, `wire`), plus `openapi()` for the OpenAPI 3.1 document. The server maps between them and the core (P3.4).
  - **Wire values:**
    - entity IDs are JSON integers (`u64`). They come from one engine counter, so leaving JavaScript's safe range (2^53) would take about 9×10^15 entities;
    - player IDs are lowercase hyphenated UUID strings (`format uuid`, with a pattern);
    - game times are RFC 3339 UTC with milliseconds, always (`2026-10-01T21:00:00.000Z`, with a pattern): game time is in milliseconds, and an `eta` cut to seconds would be off by up to 999 ms;
    - amounts are integer grams (`_g`), rates grams per hour (`_g_per_h`), positions and distances distance units (D-021);
    - enums are snake_case strings, and the resources are `iron_ore` and `iron_ingot`, in stocks and in cargo (`iron_ore_g`, `iron_ingot_g`).
  - **Commands:**
    - The body is `{"type", "payload"}` with one of the **ten player actions**. **Join game isn't public**: the server issues it on a player's first call (Decision 9, P3.3), so `join_game` is 400 `malformed_body`. The Architectural Design's "eleven command types" sentence is amended.
    - Unknown fields are refused, at the envelope and in each payload, by serde and by the schema.
    - `assemble_fleet.ship_ids` is a list with `uniqueItems`. The API refuses a duplicate at its edge with 400 `duplicate_ship_ids` (`AssembleFleet::check_unique_ships`), which closes D-029 Q1's obligation for P3.4. An empty list and negative cargo are well-formed, so they reach the core's 422 `no_ships` and `invalid_cargo`.
    - `IdempotencyKey::parse` carries D-037's rule: missing is 400 `missing_idempotency_key`, invalid is 400 `invalid_idempotency_key`.
    - 200 is `{"seq", "game_time", "events"}`. A repeated key returns the first response, at any age (D-037).
  - **The response's events are the command's own events only. This is a privacy requirement, not tidiness.** The log record also holds the events of advancing to the command's time, and those can be other players' owner-only information (a fleet arrival, D-030). P3.4 must never add them back. The record's `own_events` count (D-037) rebuilds the same list for a repeated key.
  - **No answer tells a player that another player's fleet or ship exists** (D-049, S1): a foreign fleet or ship is refused exactly as an unknown one, byte for byte. The coarse creation volume visible through the shared sequential ID counter is accepted for the MVP.
  - **Events** are internally tagged by `type`: `building_completed`, `ship_completed`, `demolition_completed`, `fleet_arrived`, `planet_colonized`, `colonization_failed`, `cargo_unloaded`, `fleet_removed` and `fleet_returned`, with `_id` and `_type` names.
  - **Views:** every view has `as_of` and `valid_until` (always present, null when nothing is scheduled). **`valid_until` counts only the viewer's own fleets and the entity's own scheduled events** (D-049, the advisor's ruling): it means "valid until, unless another player's fleet arrives", so a view never tells one player when another's fleet lands. Every continuous value has its `rate_g_per_h`, every stock its `cap_g`, and every progress its exact `eta` (null while nothing flows).
    - The planet view is the architecture's example, extended:
      - `rate_g_per_h` on progress, which the every-continuous-value invariant requires;
      - `position`, `slots`, `ship_builds` and `roster`;
      - buildings tagged by `state` (`under_construction`, `operational`, `demolishing` with `demolition_ends_at`), with an optional flow `status` (`running`, `throttled`, `halted`). Each state is a closed variant listing every field it has (repair round 1).
    - The architecture's example is updated to the contract (milliseconds, the rate) and marked abridged.
    - Planets near, the player (`player_id`, `homeworld_id`, `planet_ids`, `score`) and the player's fleets (tagged by `state`: `stationed`, `in_transit`, `returning`).
    - **There's no display name**: the accounts table has none. Adding an optional one later is backward compatible.
    - The leaderboard (P3.5) is `{as_of, entries: [{rank, player_id, score}]}`, ordered by score descending, then player ID. `rank` is competition ranking, so ties share a rank.
  - **Errors:** one body for every non-2xx status, `{"code", "message"}`. `code` is a closed enum (`ErrorCode`, with `status()`); `message` is for people.

    | Status | Codes |
    | --- | --- |
    | 400 | `malformed_body`, `missing_idempotency_key`, `invalid_idempotency_key`, `duplicate_ship_ids`, `invalid_query` |
    | 401 | `missing_token` (no Authorization header; it reveals nothing); `invalid_token` for **every** verification failure (expired, foreign issuer or audience, bad signature), so the API never says which check failed |
    | 404 | `not_found`; `GET /planets/{id}` answers `unknown_planet` with 404 |
    | 422 | the core's **31 reason codes verbatim** (D-028, D-029), plus `idempotency_key_conflict` (D-037) |
    | 429 | `rate_limited` (P3.8) |
    | 500 | `internal` |
    | 503 | `busy` (a full inbox, with Retry-After), `unavailable` |

    The 422 codes are kept verbatim mechanically: `crates/voidforge-server/tests/api_codes.rs` (the server's tests may use the core, D-043) maps every `Rejection` to its `ErrorCode` in an exhaustive match. So a new core reason code fails to compile until the API names it, and every API game code must deserialize as a `Rejection` with the same `code()`. The API's codes and the command-line tools' exit codes (D-041) are separate contracts.
  - **`openapi.json` is checked in** beside the crate. A freshness test fails on any byte of difference from `openapi()`, and `just openapi` rewrites it, as `just bless` does for goldens (D-040). **A reviewer checks every change to it.** The document has the six paths (**amended by D-049 T2:** seven, with the public `GET /openapi.json`; **amended by D-058:** eight, with the public `GET /rules`; described in api-types on doc-only functions, so P3.4's handlers must match), the bearer scheme (P3.2) and the required `Idempotency-Key` header. A modifier closes each variant of the command and event unions, because utoipa leaves a tagged variant's object open while serde refuses unknown fields there.
  - **Dependencies:**
    - **utoipa `=6.0.0`** (macros only, default features off) adds 2 crates (utoipa, utoipa-gen), with no new license and no duplicate. It reaches the web client and the bots through api-types.
    - **jsonschema `=0.59.0`** (dev-only, default features off, so no HTTP or TLS) validates against draft 2020-12, the dialect of OpenAPI 3.1. It adds 33 crates and no duplicate. boon `=0.6.1` (10 crates) was used first; repair round 1 replaced it with the ruled fallback because boon compares every number as an f64, so it can't tell 2^63 - 1 from 2^63 or 2^64 - 1 from 2^64. jsonschema compares integers exactly (num-cmp).
    - jsonschema pulls in borrow-or-share, licensed **MIT-0** (MIT without the attribution clause, OSI-approved), which joins `deny.toml`'s license allow list (D-008).
- **Repair round 1** (review-r2 on 9775536: F1 MEDIUM, L1 LOW; QA PASS). Rule: **the schema and serde agree.** Every value one refuses, the other refuses too.
  - **F1:** a building and a fleet were an `allOf` of a flattened state and the common fields, so the schema accepted a misspelled field or another state's field, and so did serde (flatten defeats `deny_unknown_fields`). Each is now one internally tagged union whose variants list every field of that state, closed in serde (`deny_unknown_fields`) and in the schema (`additionalProperties: false`, the `Closed` modifier).
  - **L1:** every integer schema now carries its Rust type's exact bounds as JSON integers: i64 is -2^63 to 2^63 - 1, u32 is 0 to 2^32 - 1, and u64 (the IDs, keeping the full domain) is 0 to 2^64 - 1. This covers referenced IDs and the inline path and query parameter schemas.
    - `openapi()` now returns the document as JSON, after `bound_integers`, which panics on an integer kind it doesn't know, and the tests call it.
    - The checked-in file's keys are therefore sorted. The proof's `openapi-semantic-diff-r1.txt` lists the 54 real changes.
  - **The same sweep, beyond the findings:**
    - player IDs and timestamps are checked on deserialization exactly as the schema's patterns check them (the timestamp also against the calendar, with no leap second, and the pattern bounds hours, minutes and seconds);
    - the nullable fields that are always sent are required by serde too (`deserialize_with = "Option::deserialize"`), as the schema requires them;
    - the `Idempotency-Key` header carries `IdempotencyKey::parse`'s rule as a pattern;
    - `near` carries a pattern of three integers. A coordinate beyond i64 that fits the pattern is P3.4's `invalid_query`, the one remaining gap; a regular expression can't bound i64 exactly.
    - **Two deliberate differences, and only two:**
      - a duplicate ship ID is well-formed to serde (a list), so that `check_unique_ships` answers 400 `duplicate_ship_ids`;
      - an **integral float** (`1042.0` where an integer goes) is an integer in JSON Schema 2020-12, so the schema accepts it, but serde refuses it for an integer field. In a request, that's 400 `malformed_body`, which P3.4 confirms. The server never writes one. (Repair round 2, dev-qa's I1.)
  - **Tests:** each composed view refuses a typo and another state's field (schema and serde), while every legitimate state validates. Each integer kind is checked at its valid edge and one past it, through a component, a referenced ID, the path ID and the `radius` query parameter.
    - JSON past i64's minimum or u64's maximum parses as a float, so the first value past i64::MIN is the nearest float, -2^63 - 2048.
    - An agreement table checks UUID forms, times (leap days, month ends, 24:00, :60, no milliseconds, offsets), missing and null fields, idempotency keys and `near`.
- **Repair round 2** (QA's Q1 and I1 on 5571ab7; review-r2 PASS): tests and docs only, with no product change.
  - The agreement tests now hold dev-qa's cases:
    - century leap years;
    - every month's last day and the next, in a common and a leap year;
    - a wrong byte at each timestamp separator;
    - every always-sent nullable field missing, one by one;
    - every other state's field in every building and fleet state, directly and inside the whole view, against each state's field set pinned as contract (so a field added to a state fails even when serde and the schema agree on it).
  - dev-qa's 11 drift mutants, of which 4 were caught before, are now all caught.
  - The integral float is named as the second deliberate difference, above.
- Where it's enforced: `crates/voidforge-api-types/` (`src/`, `openapi.json`, `tests/contract.rs`, `tests/openapi_file.rs`), `crates/voidforge-server/tests/api_codes.rs`, `justfile` (`openapi`), `deny.toml`, the [version table](versions.md), the Architectural Design's Read side and API.

### D-046: Token checks

- Date and package: 2026-10-19, P3.2. Proposed by dev-build (`slices/32-p3-2-token-checks/proposal-token-checks.md`). Lead ruling with five amendments (`ruling-lead.md`). None of it is game intent.
- Decision:
  - **`voidforge_server::auth`.** The server crate gains a library target. It's still one of D-003's binary crates and still not in `[workspace.dependencies]`; only its own tests use the library.
    - Two web-isolation guardrail fixtures relied on the server having no library ("cargo ignores a path dependency on a binary-only crate"). They now use voidforge-replay, which is still binary-only, to keep testing that behaviour.
    - An api-types → server path dependency would now be a cycle, because the server depends on api-types.
    - Through `voidforge_server::auth`, a request's `Authorization: Bearer <dex ID token>` becomes a verified `Principal { issuer, subject }`, through an axum extractor over `Arc<TokenVerifier>`, or a refusal. P3.3 maps the principal to a player, and P3.4 puts it on every route. No placeholder route is added to the binary.
  - **The order, and nothing ever turns into an accept:**
    1. **The header, before any key state** (amendment 2):
       - no `Authorization` header is 401 `missing_token`;
       - anything but exactly one well-formed `Bearer <token>` of JWT characters, at most 8 KiB, is 401 `invalid_token`. That covers another scheme, an empty token, two headers, extra spaces and non-ASCII, and holds even while keys are unavailable. The scheme is case-insensitive.
    2. **The token's header:** `alg` must be **RS256**, before any key is touched, so never `none`, HS* (no confusion with a public key used as a secret), ES* or PS*. A `kid` of 1 to 128 printable ASCII bytes is required; we never try every key.
    3. **The key, by `kid`.** When no key set is usable, or an unknown `kid`'s refresh fails, the answer is **503 `unavailable` with `Retry-After`**: the token may be valid and can't be checked now.
       - `Retry-After` is the seconds until the next fetch may run, from 1 to 30 (amendment 3).
       - A fresh set without the `kid` is 401: it's unknown.
    4. **The signature**, then **the claims**, checked by us rather than by jsonwebtoken (its claim checks are off, so the edges are explicit):
       - `iss` equals the configured issuer exactly;
       - **every** `aud` value (a string or an array, never empty) is in the allowlist. A token minted for anyone else too is refused; jsonwebtoken's own check would accept any overlap;
       - `exp` is required, with the leeway;
       - `nbf`, if present, is checked with the leeway;
       - `iat` is required, and not past now plus the leeway;
       - `sub` is 1 to 255 bytes, the accounts table's `subject`.
       - Numeric claims are non-negative integers within u64. Negative, float, string and beyond-u64 values don't decode, so the token is invalid. The comparisons saturate, so `exp` at u64::MAX is a far-future token, not a wrap.
  - **The key cache:**
    - Discovery comes from the issuer alone: the document's `issuer` must equal the configured one exactly, or the fetch fails. A mismatch is never trusted.
    - Only JWKs with `kty` RSA, `alg` RS256 or absent, `use` sig or absent, a well-formed `kid`, and an `n` and `e` that make a key are loaded. A set with none is a failed fetch.
    - Each fetch has a 5 s timeout, a 64 KiB body cap, and no redirects.
    - Refresh runs single-flight, so concurrent requests share one fetch. On an unknown `kid` it runs **at most once per floor** (10 s), and a `kid` that isn't well-formed never triggers one.
    - It refreshes periodically, every 15 min (`refresh_forever`), which also drops keys dex no longer publishes.
    - A failed fetch keeps the last good keys. Keys older than 24 h without a successful fetch are dropped, which means 503.
    - At startup with dex down, the server starts, and the refresher retries from 1 s doubling to 30 s.
    - **The accepted cost:** a token signed with a key dex rotated in within the floor of a previous fetch gets 401 until the next allowed fetch, at most 10 s.
  - **Responses:**
    - The body is D-045's `ErrorBody`. The message never names the check, and the token's text never appears in a body or a log.
    - The failing check is logged at debug level.
    - `WWW-Authenticate: Bearer realm="voidforge"` comes with `missing_token`, plus `, error="invalid_token"` with `invalid_token` (RFC 6750).
    - The signature check is aws-lc's, and the early refusals depend only on public header bytes.
  - **Configuration** (`AuthArgs`, clap with env fallbacks; P3.4's `serve` flattens it):

    | Setting | Env | Default | Bound at startup (amendment 4) |
    | --- | --- | --- | --- |
    | `--issuer` | `VOIDFORGE_ISSUER` | `http://localhost:5556/dex` | an http(s) URL |
    | `--audience` | `VOIDFORGE_AUDIENCES` | `voidforge-web,voidforge-cli` | at least one, none empty |
    | `--token-leeway-secs` | `VOIDFORGE_TOKEN_LEEWAY_SECS` | 30 | at most 300 |
    | `--jwks-refresh-secs` | `VOIDFORGE_JWKS_REFRESH_SECS` | 900 | 60 to 86,400 |
    | `--jwks-min-refresh-secs` | `VOIDFORGE_JWKS_MIN_REFRESH_SECS` | 10 | 1 to 3,600, at most the refresh |
    | `--jwks-max-stale-secs` | `VOIDFORGE_JWKS_MAX_STALE_SECS` | 86,400 | from the refresh to 604,800 |

    A setting out of range is a `ConfigError`, and the server refuses to start.
  - **Dependencies** (measured before committing):
    - **jsonwebtoken `=11.1.0`** on **aws_lc_rs** (default features off, so no PEM), **axum `=0.8.9`** (http1, tokio, json) and **reqwest `=0.13.5`** (adds json; no TLS). Together they add 18 crates, with no duplicate in the graph, and `cargo deny` advisories are ok.
    - **The rust_crypto backend was rejected:** 44 crates, 6 duplicate families, and RUSTSEC-2023-0071 (the `rsa` crate's Marvin timing attack) would have needed an advisory ignore.
    - **aws-lc-rs `=1.18.2`** is also a dev-dependency: the tests generate their RSA keys at run time, so no private key is committed.
    - **ISC and BSD-3-Clause** join `deny.toml`'s license allow list (D-008): aws-lc-rs, aws-lc-sys and untrusted. reqwest joins the server's AGENTS.md allowlist (docs first).
    - **What aws-lc-sys needs to build** (amendment 1): a C compiler. It builds with the system compiler (clang on macOS), with no cmake installed: measured at 19 s on macOS. CI's Linux runners build it in the `lint`, `test` and `database` jobs.
  - **Tests:**
    - **`tests/auth.rs`** (in `test`, over real HTTP) runs a local dex stand-in (discovery and keys, a fetch counter, failure on demand) and a test app guarded by the extractor. It covers the cases in the slice's proof map, including:
      - rotation through an unknown `kid`;
      - the floor under a flood of random `kid`s;
      - single-flight under 20 concurrent requests;
      - the periodic refresh dropping a key;
      - dex down at start and later;
      - stale keys;
      - a discovery issuer mismatch;
      - unusable and oversized key sets;
      - the configuration bounds.

      Every 401 is checked for its code and `WWW-Authenticate`, for an echoed token, and for any check named in the body.
    - **`tests/dex.rs`** checks the real dex, `#[ignore]`d and run by **`just dex-test`**: discovery and keys load (any dex config), and a password-grant token for alice verifies while a tampered copy doesn't. The second test needs `DEX_CONFIG=config.ci.yaml just up`. **QA runs it** (amendment 5).
- **Repair round 1** (QA PASS and review-r1 CLEAR on 4427641, with no accept path found; the follow-ups were folded in):
  - **The floor counts from when a fetch finishes** (review-r1's R1-1). It was stamped when a fetch started, so with a dex slower than the floor, every queued unknown-`kid` request made its own fetch: review-r1 measured 53 fetches for 53 requests. Now the floor, and whether that fetch succeeded, are recorded when it ends.
    - A request that waited for the lock looks at the cache again before fetching.
    - Inside the floor, an unknown `kid` is 401 after a successful fetch and 503 after a failed one, so a down dex gets one fetch per floor too (dev-qa's Q9).
    - The second look matters (corrected in repair round 2: round 1 called it equivalent, and dev-qa showed otherwise). In dev-qa's schedule, a waiter that gets the lock just past the floor would fetch again for a key another request had just fetched: one extra fetch, still within one per floor, and seconds of delay. `a_waiter_finds_a_key_another_request_just_fetched` pins it.
  - **`crit` is refused** before any key is touched (RFC 7515 §4.1.11: a critical extension this verifier doesn't understand must be refused, and it understands none; dex never sets one).
  - **The clock is never a sentinel** (R1-2): a system clock before 1970 is a 503 `unavailable`, logged loudly, not a time of 0.
  - **The clock is read after the key lookup** (repair round 2, dev-qa's F1). Round 1 read it before, and the lookup can wait on the lock and on fetches (5 s each), so `exp`, `nbf` and `iat` were judged against the request's arrival. A token expiring during a 4 s wait was accepted. `expiry_is_judged_after_the_wait_for_keys` pins it.
  - **The configured issuer is taken verbatim** (R1-3), trailing slash and all, so a mismatch with discovery or with `iss` fails loudly at the exact match instead of being trimmed away.
  - **Decided, not missed** (dev-qa's I2): `iat` has no maximum age, because `exp` bounds a token's lifetime. `exp` at u64::MAX is a far-future token.
  - **Tests added:** dev-qa's Q8 to Q11 (a malformed `kid` never fetches; a down dex gets one fetch per floor; an audience in another case or with a trailing space is refused; discovery's issuer with a trailing slash is another issuer); review-r1's slow-dex case (20 waiting requests, one fetch); `crit`; and the clock conversion.
  - **A web → server guardrail fixture is restored** (dev-qa's Q2). With the server's library, cargo resolves the dependency, and the checker reports the declaration, the resolved path and every crate the server reaches. The fixture lists them exactly, so it changes when the server's dependencies do.
- **Carried obligations:**
  - **P5** (deployment):
    - add a TLS feature to reqwest for an `https` issuer (until then, an https issuer means 503, never an accept);
    - confirm aws-lc-sys builds in the cargo-chef image, and on musl if the image uses it.
  - **P3.6:** bring `tests/dex.rs` into CI with the e2e job's dex.
  - **P3.4:** put the extractor on every route, and run `refresh_forever` beside the server. **Amended by D-048:** `refresh_forever` and `AuthArgs` moved to P3.4s (`serve`); P3.4 kept the extractor.
- Where it's enforced: `crates/voidforge-server/src/{lib.rs, auth.rs}`, `crates/voidforge-server/tests/{auth.rs, dex.rs}`, `crates/voidforge-server/AGENTS.md`, `justfile` (`dex-test`), `deny.toml`, the [version table](versions.md).

### D-047: Accounts: principal to player, and Join game exactly once

- Date and package: 2026-10-19, P3.3. Proposed by dev-build (`slices/33-p3-3-accounts/proposal-accounts.md`). Lead ruling (`ruling-lead.md`): approved, with Q4, Q5 and one amendment (look up before inserting). Advisor rulings on Q1 to Q3: agreed, with the privacy rule widened. The answer to a refused join is game intent the advisor ruled on (Q1).
- Decision:
  - **Where the code lives:**
    - `voidforge_store::accounts`: the `AccountStore` trait (`lookup_or_create`), `PgAccounts`, and `AccountError`. All SQL stays in the crate that owns sqlx and the migrations. The trait exists so tests can wrap the store without a hook in production code (D-042's rule).
    - `voidforge_server::accounts`: `Players<A>` over an account store and a `HostHandle`, `Player { id }`, `PlayerError`, and a `Player` axum extractor built on `Principal`'s, over `Arc<Players<PgAccounts>>`. P3.4's routes take `Player` and never see a subject.
    - `voidforge_server::codes::game_code`: the core's reason code as the API's `ErrorCode`, exhaustive with no wildcard. It moved from `tests/api_codes.rs`, which now checks this mapping.
  - **The host names the core's types for the server** (Q5). `voidforge-host` re-exports `Command`, `Action`, `Rejection`, `DomainEvent`, `PlayerId` and `World`, the vocabulary `Receipt` and `ReadModel` already expose. The server still never depends on core, and the live World still changes only through the host; the read model's World is behind an `Arc`. Both AGENTS.md files say so.
  - **`World::free_homeworld` is public** (Q4): a read, and the one Join game's check calls, so the server's full-universe answer and the core can't drift.
  - **The account row.** Look up first: one indexed read, the common case on every request (the lead's amendment). Only on a miss, `INSERT … ON CONFLICT (issuer, subject) DO NOTHING RETURNING player_id`, then the read again if the insert yielded.
    - At READ COMMITTED a concurrent insert of the same pair waits for the first transaction, so N first calls end with one row and one ID.
    - The new ID is a UUIDv7 the server draws (`uuid`, below); it's used only if the insert wins.
    - The issuer is part of the key: one subject under two issuers is two players.
    - A read that finds nothing after the insert yielded is `AccountError::Vanished`, never a fresh ID. A primary-key collision is outside the `ON CONFLICT` target, so it's a database error, not a silent merge.
    - **An issuer or subject holding a NUL byte** can't be stored in Postgres `text`. It's `AccountError::Unstorable`, a 500 `internal` with no Retry-After, because a retry can never succeed. Without this check it would be a 503 forever. (Found while planning the tests; dex subjects never hold one.) **It stays a 500 at P3.3, not a 401 at P3.2** (lead, on dev-qa's argument). The token is valid, so a 401 would be false and invite a login loop. P3.2 shouldn't encode this table's storage limit. And Postgres stores every other control character, so nothing else is refused.
    - No in-process principal → player cache (the ruling left it optional): the indexed read is cheap, and a cache would be one more thing to keep honest.
  - **Join game, on every call, after the row:**
    1. If the read model shows the player, done. Both checks read **one** snapshot: a second read could see this player's own join land between them and answer a joined player `no_free_homeworld` (dev-qa's I1; no schedule reaches it today, because there's no await between the checks). The read model is published only after what it shows is durable, so a join that could still be lost is never reported.
    2. If the read model shows no free homeworld candidate, answer `no_free_homeworld` and append nothing.
    3. Otherwise submit Join game **without an idempotency key**, and read the receipt:
       - accepted is joined;
       - `already_joined` is also joined: another call joined this player first, at a durable record;
       - any other rejection is `PlayerError::Refused`, never joined;
       - `Busy` and `Stopped` are errors, never joined; a `KeyConflict` (impossible without a key) is 500.
  - **Why no key** (the departure from the slice's suggested shape, accepted by the lead and the advisor): D-037 returns a key's first receipt at any age, and a receipt can be a rejection. Under a fixed join key, the first `no_free_homeworld` would answer every later attempt for good, so a refused account could never join, against the slice's "a later call retries". A fixed key would also take one key value away from the player's own commands (`KeyConflict` after joining). The core already refuses a second join with `already_joined` (D-028), and the host applies commands one at a time, so the core is the deduplicator: two homeworlds for one player ID can't happen, whatever the server does.
  - **The row before the join, on purpose.** A crash between them leaves an account without a homeworld, which that user's next call repairs, so there is no startup sweep: the gap is visible only to its owner, and only through a call that repairs it. The reverse order could strand a homeworld under an ID no account names, and a retry would take a second homeworld for the same person.
  - **A refused join** (Q1, advisor): **422 `no_free_homeworld`**, through D-045's existing mapping, not 503. No production path frees a homeworld in the MVP (an owner is only ever set), so 503's promise that a retry may succeed would be false. The row stays, and each later call checks again, appending nothing. **Intent consequence:** in the MVP a refused account gets that 422 on every route that takes a `Player`, reads included. There is no spectator mode. **Owner-confirmed:** Tom confirmed this, through the advisor, on 2026-10-19.
  - **Answers:** `Refused(r)` is 422 with `r`'s code. `Busy` is 503 `busy` with `Retry-After: 1`. `Stopped`, and an accounts database that can't be reached, are 503 `unavailable` with `Retry-After: 5`. `Unstorable` and `Internal` are 500 `internal`. A database error's body says only that accounts can't be read; it never carries the database's text.
  - **The seed carry** (D-043; Q2, advisor): an accounts-only database is not empty. `voidforge_store::bootstrap` takes `accounts` into the same `EXCLUSIVE` lock as `snapshots` and `log_records`, and refuses with `BootstrapError::HasAccounts { count }`: exit 3, with the count and "clear them by hand before seeding". Accounts without a universe mean the universe was lost, and seeding over them would quietly give returning users a fresh start under their old identities. Nothing is deleted automatically.
  - **Privacy** (Q3, advisor, the stricter rule): the subject is personal data. It's never logged at any level, and never appears in an error body, a panic message or a `Debug` output that can reach a log. `Principal`'s `Debug` prints the issuer and the subject's length only. Spans and errors carry the player UUID and the issuer; `PlayerError` and `AccountError` never hold the subject. **A database refusal is redacted** (dev-qa's L1): Postgres's message and DETAIL can quote the row ("Failing row contains (…)"), so `AccountError::Database` holds a `DbFailure` with only the SQLSTATE and the constraint name. Other failures, such as a connection or a pool timeout, keep sqlx's text, which has no row data.
  - **Dependencies:**
    - **uuid `=1.28.0`** (std, v7; default features off) in the server: it draws UUIDv7s through getrandom 0.4.3, already in the graph under sqlx (its `deny.toml` skip reason is updated). The core, rules and worldgen bans on UUID generation (D-010) don't cover the server.
    - **voidforge-host** becomes a normal dependency of the server (it was a dev-dependency), as the layering table allows.
    - **log `=0.4.34`** and **tracing-subscriber** (D-017's pin) are server dev-dependencies: the privacy test captures every `tracing` and `log` event in the process, because sqlx emits through both.
  - **Tests** (`crates/voidforge-server/tests/accounts.rs`, in the database stage: `database.sh`'s filter gains the `accounts` binary). Each test drives the real host over Postgres on a seeded universe, and checks effects: `accounts` rows, accepted and refused `join_game` records, the total record count, and the World recovered from Postgres.
    - A new principal; the same principal again (nothing written, and no INSERT issued: sqlx's statement log is counted, which pins the lookup-first amendment); 32 concurrent first calls for each of 12 principals, racing freely; the same race made certain, with the first join held in its append until every call has submitted (exactly 31 `already_joined`, all counted as joined); a full universe (refused, the row kept, nothing appended); 16 principals racing for 4 homeworlds, held the same way (exactly 12 `no_free_homeworld` from the core's receipts); two issuers with one subject; subjects differing only in case (two players: the match is exact); a database refusal (an empty issuer breaks the check), whose error and body carry nothing of the row; an account without a homeworld; a stopped host and the next host; a busy host; a restart; an unstorable subject; each error's code, status and Retry-After; `Principal`'s `Debug`; and the subject never logged, at TRACE, sqlx included.
    - **Kill points**, as P2.8's harness: the binary re-runs itself as a child that recovers, serves one call and aborts at a named point in the test's own wrappers. Then a fresh child serves the call, and the test asserts one row, one accepted join, and the reported player in the World. The points are `account.before`, `account.after`, `append.before` and `append.after`. A death inside the insert statement reduces to before or after, since a statement commits whole or not at all, and P2.8 already proved Postgres rolls back an open transaction on a dead client.
    - `tests/postgres.rs`: `seed` on an accounts-only database refuses with exit 3 and writes nothing. An account inserted but not yet committed when `seed` starts makes it wait on the lock and then refuse, so the refusal holds under a race.
- Carried:
  - **P3.4:** take `Player` on every route that acts as a player, and build `Players<PgAccounts>` in `serve` with the host it starts (the epoch is D-044's). **Amended by D-048:** building `Players<PgAccounts>` in `serve` moved to P3.4s; P3.4 kept `Player` on every route.
  - **P3.8:** a refused account's calls append nothing, but each costs an indexed read; the rate limit bounds them.
- Where it's enforced: `crates/voidforge-store/src/{accounts.rs, lib.rs}`, `crates/voidforge-server/src/{accounts.rs, codes.rs, auth.rs, main.rs}`, `crates/voidforge-host/src/lib.rs`, `crates/voidforge-core/src/command.rs`, the core's, host's, server's and store's AGENTS.md, `crates/voidforge-server/tests/{accounts.rs, postgres.rs, api_codes.rs}`, `.github/scripts/database.sh`, `deny.toml`, and the [version table](versions.md).

### D-048: `serve` is its own package, P3.4s

- Date and package: 2026-10-19, planning (P3.4). Proposed by dev-build as T8 of `slices/34-p3-4-routes/proposal-routes.md`; approved by the lead (`ruling-lead.md`); the Technical Plan row added by the advisor.
- Decision: running the server for real (`voidforge-server serve`) becomes package P3.4s, after P3.4 and before P3.5. It covers host recovery from Postgres, a durable universe epoch that `seed` records through a new migration (D-044's carry, taking over the "Phase 3 owns a stable epoch source" amendments above), the bind address, and a clean shutdown with a final snapshot. It flattens D-046's `AuthArgs` for dex configuration and runs `TokenVerifier::refresh_forever` beside the server (D-046's carry). It builds `Players<PgAccounts>` with the host it starts (D-047's carry). P3.5's leaderboard job wires into it and P3.6 runs against it.
- Reasons: it is a separate design with its own failure modes, and folding it into P3.4 would double that package. Until it lands, P3.4's QA probes an in-process test server over a seeded `voidforge_dev` with real dex. The Phase 3 gate's "QA has tried the API by hand" uses `serve`.
- Carries moved: these earlier P3.4 carries now belong to P3.4s: D-044's stable epoch, D-046's `AuthArgs` and `refresh_forever`, and the `Players<PgAccounts>` half of D-047's. P3.4 keeps `Principal` and `Player` on every route.
- For the P3.4s SPEC: a universe seeded before the epoch migration (today's `voidforge_dev`) has no epoch record. `serve` must not invent one, since a changed epoch moves game time (D-044); the SPEC decides the refusal and its next step.
- Where it's recorded: the [Technical Plan's Phase 3 table](Voidforge%20Technical%20Plan.md#phase-3-api-and-auth).

### D-049: Routes

- Date and package: 2026-10-19, P3.4. Proposed by dev-build (`slices/34-p3-4-routes/proposal-routes.md`). The lead ruled on T1 to T8, approving all with additions (`ruling-lead.md`, and an addendum on the core viewer filter). The advisor ruled on S1 to S3, agreeing with all three: planet privacy is game intent.
- Decision:
  - **`voidforge_server::api`.** One route table, `routes()`, builds the router, and the parity tests read it. `AppState` holds the verifier, `Players`, the host, its clock and its epoch.
    - **Mapping:** `api::wire` maps the core and the wire both ways, exhaustively, with no wildcard arm.
    - **Times:** `api::time` formats them.
    - **Errors:** `api::error` holds `ApiError`, the one host-error mapping, the refusing extractors and the panic layer.
    - **Players:** every handler that acts as a player takes `Player`, never an ID from the body, query or path.
  - **The host re-exports the read vocabulary** (T1): `voidforge_core::view` and the read-only state names the mapping needs. These are names only; nothing mutates. Both AGENTS.md files say so.
  - **What a viewer may see** (S1 to S3, the advisor; Game Design amended):
    - every planet's properties are public, including stocks, buildings, construction, Shipyard queues and slots;
    - **roster ships are owner-only**: each caller sees only their own, on any planet;
    - **`valid_until` counts only the caller's own fleets and the entity's own events**, so it means "valid until, unless another player's fleet arrives". That applies to the planet, planets-near and player views. A null whenever something is hidden would still leak, so it's not that.
    - **In the core** (the lead's addendum): `World::view_for(query, viewer, t, rules)` projects through the unchanged `World::view`, so staleness is still judged by the true validity, which counts every fleet. It then filters the roster and replaces `valid_until` with the viewer's. `planet_public_valid_until` is public. `World::view` and its tests are unchanged, and no golden file or hash moves.
  - **`POST /commands`:**
    - the key comes through the store's `IdempotencyKey::new`: missing is 400 `missing_idempotency_key`; empty, too long, a space, non-ASCII or two headers is 400 `invalid_idempotency_key`;
    - the body comes through `ApiJson`, with a 64 KiB limit. `join_game`, an unknown type or field, broken JSON, a wrong or missing content type, an integral float, an ID out of range or negative, and an oversized body are all 400 `malformed_body`. A repeated ship is 400 `duplicate_ship_ids`;
    - accepted is 200 with **the receipt's own events only**. A repeated key is the first answer exactly, refusals included. Refused is 422 with the core's code, and `KeyConflict` is 422 `idempotency_key_conflict`;
    - **one host-error mapping**, `api::error::host_error`, shared with `PlayerError`: busy is 503 `busy` with Retry-After 1, stopped 503 `unavailable` with Retry-After 5.
  - **Views projected to now:**
    - `t = max(clock − epoch, world time)`, through `view_for` on the published `Arc<World>`. No mutation, no append, no inbox.
    - A `Stale` view waits up to 1 s for the host's next publish (`changed()`). Still stale is 503 `unavailable` with Retry-After 1; a projection never crosses an event.
    - `GET /planets/{id}`: an unknown planet is **404** `unknown_planet` (an explicit status; the code's own is 422), and an ID that isn't a u64 is 400 `invalid_query`.
    - `GET /planets?near&radius` (T4):
      - each coordinate must fit the pattern and i64, or it's 400 `invalid_query`, and so is any missing or extra part;
      - **a negative radius is 400 `invalid_query`**, and 0 is valid;
      - **more than `MAX_NEAR_RESULTS` = 1,000 matches is 400 `invalid_query`, never a truncated list.** The cap bounds the response, not the scan: the scan is bounded by `MAX_PLANETS`, and P3.8 bounds frequency.
      - **The extremes are safe:** the core's `distance` widens to i128 and returns `None` only past i64, which is beyond every radius, so excluding the planet is the right answer. A test pins radius i64::MAX, centres at i64::MIN and MAX, and a planet at exactly i64::MAX. No core change was needed.
    - `GET /players/me` and `GET /players/me/fleets`: the caller's own.
    - **`GET /leaderboard` until P3.5 (T5):** 503 `unavailable`, "the leaderboard isn't built yet", with **no** Retry-After so no client polls. The path and schema stay. **Amended by D-051:** the 503 now comes only before the first build, with `Retry-After: 1`.
  - **`GET /openapi.json` is public** (T2): no `Principal`, no `Player`, so reading it joins nobody. It's in the document as a path without security, and `openapi.json` is re-blessed.
  - **The document now declares 422 `no_free_homeworld` on every GET route** that takes a player (D-047, owner-confirmed). Without it, T7's status parity would fail.
  - **Every error is a D-045 body:**
    - an unknown route, **or a known route with another method, is 404 `not_found`** (T3: the code list stays closed, so there's no 405);
    - a panicking handler is 500 `internal` with a generic body. A small layer of our own runs each request as a task and answers a panic's `JoinError`, so no tower-http is needed.
  - **Game times** (T6) use a days-from-civil formatter. A year outside 0000 to 9999, or an epoch plus time that overflows, is a checked error, a 500 `internal`. The tests cover:
    - fixed vectors: 1970-01-01, 2000-02-29, 2100-03-01 and the day before it, and a time of day;
    - both year edges and the overflows;
    - every day from 1600 to 2400, each accepted by the contract's own `Timestamp` check and strictly increasing.
  - **An inconsistent view is a 500, never a made-up value:** a building under construction without its progress is `MapError::MissingProgress`.
  - **Parity** (T7):
    - the route table equals the document's methods and paths;
    - a route is public exactly when the document has no security;
    - every route is served, not `not_found`;
    - every test records each (route, status) it sees, and its harness checks the document declares them, so a handler can't answer a status the contract doesn't name.
  - **`serve` is its own package, P3.4s** (T8; the advisor's D-048). P3.4's QA runs an in-process server over a seeded `voidforge_dev` with real dex.
  - **Dependencies:**
    - **axum gains its `query` feature:** two new crates, `serde_urlencoded` and `ryu`, which it uses.
    - **insta `=1.46.1`** (dev; default features off, plus `json`) for the contract snapshots. It adds seven crates: insta, similar, tempfile, fastrand, rustix, errno and linux-raw-sys.
- **Repair round 1** (folded in after QA PASS on 4169425 and R1's verdict):
  - **S1, a core change** (the advisor ruled to change it; the lead's Addendum 3 took the core option over a server remap):
    - another player's fleet or ship fails the existence check itself, as `unknown_fleet` or `unknown_ship` (`command/fleet.rs`). D-028 is amended, and D-045's privacy text gains the line.
    - **Why not a server remap.** It couldn't be certain, and it wasn't byte-identical. Walking the core's order:
      - `send_fleet` checked the target planet between the fleet's existence and its ownership, so a foreign fleet sent to an unknown planet answered `unknown_planet` while an unknown fleet answered `unknown_fleet`;
      - `assemble_fleet` checked `no_ships` and `invalid_cargo` before ship ownership;
      - assemble's `not_owner` had two sources, a foreign ship or a foreign planet to load from.
    - Recall, disband and unload already checked existence, then ownership, then state.
    - **Planet `not_owner` is unchanged.** It's now only ever the planet: assemble loading from a planet that isn't the player's.
    - **Tests:**
      - eight `fleet_commands` expectations change from `NotOwner` to `UnknownFleet` or `UnknownShip`;
      - paired tests compare a foreign fleet or ship with an unknown one, with the same other inputs, for every fleet and ship action, stationed and in transit, including both cases from the walk;
      - the assemble split is pinned;
      - `another_players_fleet_or_ship_answers_byte_for_byte_as_an_unknown_one` compares the status, the headers and the body bytes over HTTP, fresh and for a repeated key.
    - **Goldens:** `just bless` moves nothing, and `voidforge-replay golden` verifies all six (the goldens' only `not_owner` records are planet refusals).
  - **L1** (dev-qa): the `radius` schema's minimum is 0, set in `openapi()` after the integer bounds, since utoipa's f64 bounds can't hold i64::MAX and bound_integers would read a minimum of 0 as a u64.
    - It's re-blessed, and a contract test pins 0 to i64::MAX.
    - This is a third deliberate place where the schema and serde disagree (−1 fits an i64), alongside D-045's two. It's a query parameter, and the server answers −1 as 400 `invalid_query`.
  - **dev-qa's test gaps:** a clock behind the World's time answers every view at the World's time, never 500 (Q1); a non-ASCII key byte is 400 (Q2); the body limit's exact boundary (Q3).
- Tests:
  - **`crates/voidforge-server/tests/routes.rs`**, in the database stage: `database.sh` gains the `routes` binary. It runs the real router over HTTP, a real host recovered from Postgres, `Players` and a dex stand-in (shared with `tests/auth.rs` through `tests/common/dex.rs`), on a universe from testkit's `WorldBuilder` with fixed UUIDv7 players.
  - **The privacy test** holds the host so that another player's event fires inside the caller's own command record, asserts that it's there, and asserts that it never reaches the answer, fresh or repeated.
  - **The contract snapshots** are in `tests/snapshots/`.
  - **The core:** `crates/voidforge-testkit/tests/views.rs` checks the roster and validity for an owner and a non-owner with a hidden inbound fleet, through the planet, near, player and fleets queries, and checks that staleness stays the true validity's.
- Carried:
  - **P3.4s:** `serve`, the durable epoch (D-044), recovery, bind, and clean shutdown. With it go D-046's serve-only carries (`serve` flattens `AuthArgs`, and `refresh_forever` runs beside the server) and D-047's (build `Players<PgAccounts>` in `serve`). P3.4 provides `api::router(AppState)` for it.
  - **P3.5:** the leaderboard replaces the 503.
  - **P3.8:** the rate limit, the 429 every path already declares.
- Where it's enforced: `crates/voidforge-server/src/{api/, accounts.rs, lib.rs}`, `crates/voidforge-core/src/view.rs` (`view_for`), `crates/voidforge-host/src/lib.rs`, `crates/voidforge-api-types/src/lib.rs` and `openapi.json`, `crates/voidforge-server/tests/{routes.rs, common/, snapshots/}`, `crates/voidforge-testkit/tests/views.rs`, `.github/scripts/database.sh`, the Game Design (Universe and planets), the Architectural Design (Read side), D-045, `deny.toml`, the [version table](versions.md), and the core's, host's and server's AGENTS.md.

### D-050: `serve`, the durable epoch and the travel horizon

- Date and package: 2026-10-19, P3.4s. Proposed by dev-build (`slices/35-p3-4s-serve/proposal-serve.md`). Lead ruling on T1 to T9, approved with four amendments (`ruling-lead.md`). Advisor rulings on S1 to S3 (`ruling-advisor.md`): the travel horizon and the missing-epoch refusal are game intent.
- Decision:
  - **The durable epoch** (D-044's carry, D-048):
    - Migration `0004_universe.sql` adds a one-row table, `universe (id boolean PRIMARY KEY DEFAULT true CHECK (id), epoch_unix_ms bigint NOT NULL, created_at)`. The constraint `universe_epoch_in_window` repeats the code's window, so the database holds nothing the code would refuse.
    - `voidforge_store::bootstrap(url, snapshot, epoch)` writes it in the seq-0 snapshot's transaction, with `universe` in the same `EXCLUSIVE` lock, so a universe never exists without its epoch. A `universe` row counts as "used".
    - `seed --epoch-unix-ms` is optional. The default is the wall clock, read once. The printed result and the JSON give the epoch in ms and in RFC 3339 form.
    - `serve` reads it through `voidforge_store::open_universe` and **never takes it from a flag or the clock**.
  - **The epoch window: [1970-01-01, 2100-01-01)**, that is [0, 4,102,444,800,000) ms (`EPOCH_MIN_UNIX_MS`, `EPOCH_END_UNIX_MS`, `epoch_in_window`).
    - `seed` refuses an epoch outside it before anything is read, generated or connected (exit 3).
    - `serve` refuses a recorded one (exit 3), separately from the CHECK.
    - **It closes the P3.4 QA's I2 completely.** A stamp is max(wall − epoch, last stamp), and every earlier stamp came from an earlier wall clock, so epoch + stamp ≤ max(wall now, epoch). A `game_time` can be formatted whenever the epoch and the system clock are within years 0000 to 9999. I2 needed an epoch within a second of 9999-12-31.
    - The QA's `wall_time` carry: that column takes the wall clock, never the epoch. A test pins the record path at the window's last millisecond: game time is held at 0, `wall_time` is the real clock, and `as_of` is the epoch, formatted.
  - **The travel horizon** (advisor S2, option A; **a core change**, amending D-029):
    - `voidforge_core::fleet::MAX_TRAVEL_MS` is 1,000 Julian years (31,557,600,000,000 ms). Send refuses a longer trip as `unreachable_target`.
    - Recall refuses a time traveled longer than the horizon with the same code. A sent trip can't reach that, but the invariant is checked locally.
    - It closes the P3.4 QA's I1 for every time a player chooses. Rules v0's longest trip is about 173 h (a 1,000-unit cube at 10 units/h), so it never constrains play.
    - Core tests pin both edges: exactly the horizon is accepted and one ms past it is refused (Send at a 1 ms-per-unit speed, and under Rules v0 at 240 ms per unit), and the same for Recall. `just bless` moves no golden.
    - The Game Design's Travel and recall section says so, in one sentence.
    - **Residue, accepted** (advisor): a solver `valid_until` past 9999 under extreme custom rules is still a 500 (D-049 T6). It can't be reached under Rules v0. If a rules change makes it reachable, it comes back as a contract question.
  - **`voidforge-server serve`** (`voidforge_server::serve`):
    - **Configuration:**
      - `--database-url` / `VOIDFORGE_DATABASE_URL`: required, never printed, and **deliberately not `DATABASE_URL`**, since a stray one set for sqlx's tooling could point `serve` at the owner's database;
      - `--rules` / `VOIDFORGE_RULES`, whose version must be the universe's;
      - `--bind` / `VOIDFORGE_BIND`, default `127.0.0.1:8080` (P3.6 sets `0.0.0.0:8080`);
      - `--drain-secs` / `VOIDFORGE_DRAIN_SECS`, from 0 to 60, default 5;
      - D-046's `AuthArgs`, flattened.
    - **`seed` stays on `DATABASE_URL`** (the lead, T7). Unlike `serve`, `seed` *can* write to an empty database. So the owner's empty `voidforge` is protected only by `just seed` naming `voidforge_dev`, not by `seed`'s refusal of a non-empty database. **Superseded by D-055:** `seed` takes only `--database-url` or `VOIDFORGE_DATABASE_URL`, like `serve`, and refuses a database that isn't empty before migrating it.
    - **Startup:**
      1. The settings and the rules file are checked.
      2. **A database without a universe is refused before anything is migrated** (the lead's T2 amendment): no `snapshots` table, or an empty one, is exit 3 ("seed it first") and the database is untouched. `serve` never creates a schema; `seed` does.
      3. Otherwise the migrations run (they only add, D-034) and the epoch is read.
      4. **No recorded epoch is exit 3 with the next step, "re-seed it (for voidforge_dev: just seed-reset)"** (advisor S1). There's no command to record an epoch by hand, because a hand-entered epoch is an invented one, and a changed epoch moves game time (D-044). Only dev and test databases predate the migration.
      5. `voidforge_host::recover` (D-038), then `spawn` on the system clock.
      6. `refresh_forever` runs beside the server. **With dex down at startup the server starts, and tokens get 503 `unavailable` with Retry-After until the keys load, never an accept** (D-046, confirmed). An info line says so.
      7. The bind, then one line on stdout: `ready: listening on <addr>, epoch <RFC 3339>, seq <head>`.
    - **Shutdown** on the first SIGINT or SIGTERM, or when the host stops on its own:
      1. Stop accepting, and drain in-flight requests for `--drain-secs`.
      2. Shut the runtime down. The router, its `AppState` and any connection the drain cut off go with it, and so does every `HostHandle`. `serve` keeps none past the drain (it watches the host through one handle until then). So the host stops and writes its clean-shutdown snapshot.
      3. Join the host, bounded at 10 s, so a surviving handle is exit 6, never a hang.
      4. **Read Postgres: exit 0 only if the newest snapshot is at the log head.** `HostTask::join` doesn't report a failed shutdown snapshot (it's only a counter), and the database is the truth anyway.
    - **Unclean stops are exit 6:**
      - a second signal, which exits at once;
      - a drain timeout (the host still stops and snapshots once the cut-off requests are gone);
      - the host stopping on its own, the host not stopping within its bound, or no snapshot at the head.
      - Recovery then replays the log from the last snapshot: every acknowledged command's record is durable (D-036).
    - **A departure from the P3.4 QA's I4, for the process only** (the lead, T5): a serving process whose host has died exits 6 rather than answer 503 to every write forever, so compose's restart runs recovery. The in-process router behaves as before.
    - **Exit codes**, in D-041's style and listed in `serve --help`:
      - 0: clean;
      - 2: usage, including `AuthArgs` out of range;
      - 3: refused (no universe, no recorded epoch, an epoch out of the window, or another rules version);
      - 4: input or database error (connecting, migrating, recovery, the bind);
      - 5: telemetry;
      - 6: unclean.

      `seed`'s 3 gains "the epoch is out of range".
    - **Readiness** (advisor S3): there's no new route. Compose checks the public `GET /openapi.json`, which answers only once the router serves, after recovery. Clients treat 503 `unavailable` as "not ready yet", as D-046 already gives while dex's keys load.
    - Logs at info: the build, the rules version, the epoch, the recovered seqs, the issuer, the bind address, the signal, the drain and the final snapshot. Never the database URL, a token or a subject.
  - **`just serve`** (`.github/scripts/serve.sh`) serves `voidforge_dev` only, and `exec`s the binary so Ctrl-C reaches it.
  - `PgAccounts::lazy_url` builds the accounts pool on the runtime that uses it.
  - **Dependencies:** tokio gains `net`, `rt-multi-thread` and `signal` on the server's own dependency only. `signal` adds one crate, **signal-hook-registry 1.4.8** (MIT OR Apache-2.0), which joins `deny.toml`'s crate allowlist. There's no other new crate.
- **Repair round 1** (QA PASS and review-r2 REPAIR REQUIRED on 6707d85, folded with the lead's addition; `repair-assignment.md`):
  - **M1 (review-r2, MEDIUM) and D1 (dev-qa): a second signal was lost after the join and between the phases.**
    - In 6707d85, the shutdown ran on two runtimes, each with its own signal stream. A signal between the first runtime's end and the second's start was swallowed: dev-qa measured exit 0 for a second signal 5 to 40 ms after the drain.
    - The final snapshot check was awaited after the join's select had chosen its branch, so neither the signal nor a bound applied. review-r2 held that SELECT behind a lock: the process lived 11 s past a second SIGTERM, then exited 0.
    - **The fix:** one **control** runtime (current-thread) owns the only signal stream, the universe's lock and every shutdown step. The **server** runtime (multi-thread) runs the API and its connections, and it shuts down in the background (`shutdown_background`, allowed from async code). Its connection tasks, and the host handles they hold, go with it. Every step from the first signal to the exit is selected against that one stream: the drain, the join (bounded at 10 s) and **the final check, now bounded at 5 s** (`CHECK_BOUND`). A second signal at any of them is exit 6 at once. **Amended by D-065** (the Phase 3 gate's R1-G4): startup is selected against the stream too. A signal while opening, locking or recovering exits 0 at once, before the host starts, so nothing was written; one after recovery takes the clean shutdown once serving.
    - My brief had called the transition window "microseconds" without measuring it. That was wrong.
  - **One serve per universe** (dev-qa's I4; the lead's addition): `voidforge_store::lock_universe` takes `pg_try_advisory_lock(SERVE_LOCK_KEY)` on a connection of its own, held for the process's life. Postgres frees it when the connection closes, on a clean stop or a crash. An advisory lock is scoped to its database, and a database holds one universe. A second `serve` refuses with exit 3 ("another serve already holds this universe") after the universe checks and before recovering or binding. **Amended by D-065** (the P3.4s QA's I6, R1-G4): the lock is released only once the host is joined, and otherwise held until the process ends; its connection is watched, and losing it exits 6 at once with no drain, snapshot or further append; the backend checks for a closed client every 10 ms, so a dead serve's lock goes at once.
  - **D2 (dev-qa; review-r2's L1):** `serve.sh` hard-coded `target/debug`, so with `CARGO_TARGET_DIR` set it failed with exit 127 (or ran a stale binary). It now runs `exec cargo run`. Cargo finds the binary wherever it builds, and on Unix it execs it in its own place: checked by effect, since with `CARGO_TARGET_DIR` set, the launcher's pid became the binary and a SIGINT to it stopped cleanly with exit 0.
  - **L1 (dev-qa; review-r2's L2):** `serve --help` now names every exit-6 cause (a join past 10 s, no snapshot at the head, a check past 5 s) and the new exit-3 cause.
  - **I5 (dev-qa), for P3.6:** compose execs the binary, never `just`. `just` exits 130 on Ctrl-C, forwards a group SIGTERM so serve sees it twice (an unclean stop), and doesn't forward a SIGINT sent to its own pid.
  - `voidforge_host` re-exports `Rules`, a name only, so `serve` can pass a parsed rules file between its runtimes without depending on the core.
  - **Tests added to `tests/serve.rs`:**
    - review-r2's probe as a regression: the final SELECT held behind a snapshots lock, then a second SIGTERM is exit 6 within 2 s;
    - the same hold with no second signal is exit 6 after 4 to 8 s;
    - dev-qa's D1 as a sweep: SIGINT, then SIGTERM after 0, 2, 5, 10, 20, 40, 80, 200 and 1,000 ms, with the shutdown snapshot slowed to 2 s and a new record each round so a snapshot is due. Every delay is exit 6 **within 1 s of the second signal**, inside the 2 s the snapshot holds the stop. (Without the timing, a join that ignored the signal survived the table: the stream kept the signal pending, and the next step's select exited 6 after the snapshot.);
    - dev-qa's Q2: the join bound, exit 6 between 9 and 13 s;
    - dev-qa's Q3: seed's default epoch lies between wall-clock reads taken before and after;
    - I4: two serves, where the second is exit 3 without recovering or binding, the first serves on and stops with exit 0, and a later serve starts.
    - dev-qa's Q1 (a second signal during the join) is inside the sweep, whose later delays land in the slowed snapshot.
- Tests:
  - **`crates/voidforge-server/tests/serve.rs`**, in the database stage (`database.sh` gains `binary(=serve)`). It runs the real binary over a seeded `_sqlx_test_*` database and a dex stand-in, both on threads of their own, with real signals (`kill -s`). Every wait is bounded, and a failing test kills its child.
    - **SIGINT and SIGTERM restarts:** exit 0, the snapshot at the head, the epoch row unchanged. The next start prints the same epoch and seq, with nothing left to replay; a repeated key gets its first answer; and game time continues.
    - **The refusals:**
      - an empty database: exit 3, and still 0 tables;
      - no recorded epoch: exit 3 with the next step, and nothing written;
      - epochs out of the window: at seed, exit 3 and 0 tables; at serve, past a dropped CHECK, exit 3.
      - The CHECK itself is probed by effect: SQLSTATE 23514 with the constraint's name, and 23505 for a second row.
    - **The window's last millisecond** serves, as above.
    - **dex down at startup:** 503 with Retry-After and `/openapi.json` 200, then 200 once the stand-in comes up on that port.
    - **A request in flight at shutdown**, made certain with no hook in the code: the test holds `LOCK TABLE log_records`, and `pg_stat_activity` shows the host's INSERT waiting on it. Released within the drain, the request is answered, its record is durable and the stop is clean. Held past `--drain-secs 1`, the connection is cut, the exit is 6, the host still snapshots once released, and a retry with the same key after a restart appends nothing.
    - **A second signal** during a 60 s drain: exit 6 within 5 s. The unacknowledged command is absent, and a restart applies the retry once.
    - **SIGKILL:** no shutdown snapshot; the restart replays to the head, and the acknowledged command is in the log.
    - **The host dying** (the lead's T8 correction): a `BEFORE INSERT` trigger that raises, because the local and CI role is a superuser and bypasses a revoked privilege. The command is 503, the process exits 6, and stderr carries the trigger's message, so the failure is proven to have fired. Without the trigger, a restart recovers.
  - **`tests/cli.rs`:**
    - `serve --help` lists the exit codes;
    - no `--database-url` is exit 2 even with `DATABASE_URL` set;
    - `--drain-secs 61` and a leeway of 301 are exit 2 before any connection;
    - a bad or unreachable URL is exit 4 and never printed;
    - `seed`'s out-of-range epoch is exit 3 even with a URL that isn't Postgres, so it's checked before connecting.
  - **The core:** `crates/voidforge-testkit/tests/fleet_commands.rs` pins the horizon's value and both edges for Send and Recall.
- Where it's enforced: `crates/voidforge-core/src/{fleet.rs, command.rs, command/fleet.rs}`, `crates/voidforge-store/{migrations/0004_universe.sql, src/lib.rs, src/accounts.rs}`, `crates/voidforge-server/src/{serve.rs, main.rs, lib.rs}`, `crates/voidforge-server/tests/{serve.rs, cli.rs, accounts.rs, routes.rs}`, `crates/voidforge-testkit/tests/fleet_commands.rs`, `.sqlx/`, `.github/scripts/{database.sh, serve.sh}`, `justfile`, `deny.toml`, `crates/voidforge-host/src/lib.rs` (the `Rules` re-export), the host's AGENTS.md, the Game Design (Travel and recall), the Architectural Design (Persistence, Operations), D-029, the [version table](versions.md), and the server's and store's AGENTS.md.

### D-051: The leaderboard

- Date and package: 2026-10-20, P3.5. Proposed by dev-build (`slices/36-p3-5-leaderboard/proposal-leaderboard.md`). Lead ruling on T1 to T6, approved with four conditions (`ruling-lead.md`). The advisor settled the intent beforehand (SPEC items 1 and 5).
- Decision:
  - **Who's on it** (advisor): every joined player, with no top N; the Game Design says the board is visible to all. A zero score can't occur, because a homeworld alone is 1,000 points. The ship value inside a total is public by design.
  - **`voidforge_server::leaderboard`:**
    - `build(read, t, epoch)` is a pure function;
    - `rank` gives D-045's order (score descending, then player ID ascending) and competition ranks (1, 2, 2, 4), with the rank a checked `u32`. The ID order is the `u128`'s, which is the wire's text order, because the hyphenated lowercase UUID has fixed-width hex;
    - `build_now` and `run`, the job;
    - `Built` (the game time `t` and the JSON bytes, serialized once per build), published on a `tokio::sync::watch`. `AppState` gains `leaderboard`.
  - **One computation with `/players/me`:** a build reads **one** published read model at **one** `t = max(clock − epoch, world time)`, the routes' projection. It takes each player's score through **the route's own call**, `view_for(&Query::Player { player }, player, t, rules)`. So the board and a player's own view at the same time are one function on one World.
  - **A stale read model** (behind a due event): the build waits up to 1 s for the host's next publish (`STALE_WAIT`, as the routes do), then fails as `Stale`. **A failed build keeps the previous board** and logs at error level. A half-built board is never published, because publishing is one `send` of a complete build.
  - **The job:** it waits, then builds and publishes. It waits `--leaderboard-secs` once a board exists, and 1 s until then. Each wait starts after a build ends, which is the effect of `MissedTickBehavior::Delay`: a slow build never bunches builds up.
  - **In `serve`:** the first build runs before `ready:`, so the board exists from the first request. If it fails, `serve` still starts, logs it, and **`GET /leaderboard` answers 503 `unavailable` with `Retry-After: 1`** until a build succeeds (D-049 T5 amended). The document already declared the 503, and `openapi.json` doesn't change.
    - `--leaderboard-secs` / `VOIDFORGE_LEADERBOARD_SECS`: default 60 (the Game Design's), from 1 to 3,600, exit 2 outside.
    - The job is a task on the **server runtime**, so D-050's shutdown drops it, and its host handle, with the connections. There's no new mechanism. The CPU part of a build holds only the `Arc<ReadModel>`.
  - **Logging** (repair round 1, the lead's option on dev-qa's I2): the first failure in a run logs at error level, later ones at debug with a count, and the next success at info with the count. A host stuck for minutes gives one ERROR, not about 30 a minute. No test pins the levels; they're log-only.
  - **The route** serves the latest build's bytes, with the build's own `as_of`: up to the interval old by design, while a player's own score is current through `/players/me`.
  - **Measured** (the lead's condition; release build, solved homeworlds, at `t` = 1 h):

    | Players | Build | Board |
    | --- | --- | --- |
    | 250 (the default cube's practical limit) | 0.25 ms | 18.8 KB |
    | 5,000 (the cap) | 113 ms | 375 KB |

    Under the ruling's 1 s threshold, so the build stays inline on the server runtime. **Scaling** (review-r1's R1-2): a build is O(players × (planets + fleets)), because each player's view walks the World. That gives 0.24 ms at 250 players, 113 to 132 ms at 5,000, and about 1 s near 14,000. **Rerun `build_time` before any rise in the player cap**, and move the build to `spawn_blocking` if it nears 1 s.
  - **Dependencies:** `jsonschema` (D-045's pin, already in the graph) becomes a server dev-dependency, for the schema check below. There's no new crate.
- Tests:
  - **`src/leaderboard.rs`:** the ranking table (ties in the middle and at the end; all tied; strictly ordered; empty), and a property test over 500 generated boards (each rank is 1 plus the count strictly ahead; the order; every player once). Also the ignored measurement, `build_time`.
  - **`tests/routes.rs`** (the database stage, the real router and host on a `ManualClock`):
    - **the board equals every player's own `/players/me` at the same time**: five players (three newcomers tied on identical homeworlds; Alice's drill under construction for partial credit; Bob's ships), at 1 minute and again at 5 hours, after the drill completes and Bob's fleet arrives. Each check covers the ranks, the order, the tie, the same `as_of`, and the `as_of` advancing;
    - **every board read is validated against the document's `Leaderboard` schema** (Draft 2020-12, formats on) and deserialized into `api::Leaderboard` (the lead's T1 condition);
    - **a failed build keeps the previous board:** the host's append held past Bob's arrival, the build `Stale` after its wait, the route serving the previous board unchanged, then a rebuild once released;
    - the job on a 50 ms interval rebuilding as the clock moves;
    - **the job's own error path keeps the board** (added for the mutation table's one survivor, "a failed build clears the board": the direct-build test never ran the job): on a 50 ms interval with the host held stale for 2.5 s, the route serves the previous board unchanged, and the job's next build advances it once released;
    - the build's `as_of` kept when read later (not the request's time), and the job retrying every second until its first board;
    - **the interval pinned** (repair round 1, dev-qa's Q1, in `tests/serve.rs`): with `--leaderboard-secs 1`, every gap between new `as_of`s over 6 s lies between 0.8 and 1.6 s;
    - before any build, 503 with `Retry-After: 1`.
  - **`tests/serve.rs`** (the real binary):
    - with `--leaderboard-secs 1`, the board is 200 at `ready:` and its `as_of` advances;
    - **the host joins with the job mid-wait** (the lead's T3 condition): with `--leaderboard-secs 3600` the job is asleep holding its handle, and SIGINT is exit 0 with the snapshot at the head in under 5 s, well inside the 10 s join bound.
    - **Honest scope:** this pins the job's sleep, its usual wait. The other wait, the up-to-1 s stale wait inside a build, is an await point of the same task, dropped the same way, but no test parks a real build in it.
  - **`tests/cli.rs`:** `--leaderboard-secs` 0 and 3,601 are exit 2.
- Where it's enforced: `crates/voidforge-server/src/{leaderboard.rs, api/mod.rs, serve.rs, lib.rs}`, `crates/voidforge-server/tests/{routes.rs, serve.rs, cli.rs}`, `crates/voidforge-server/Cargo.toml`, D-049, and the server's AGENTS.md.

### D-052: The end-to-end scenario, the bots and the e2e job

- Date and package: 2026-10-20, P3.6. Proposed by dev-build (`slices/37-p3-6-e2e/proposal-e2e.md`), from a measured prototype run. The lead approved T1 to T7 with notes (`ruling-lead.md`). The advisor ruled on the spec questions (S1 to S3), and SPEC item 56 was reworded to match.
- Decision:
  - **The shape:** one harness, `.github/scripts/e2e.sh`, run by the CI `e2e` job and by `just e2e`. It:
    - checks dex's password grant;
    - builds the server and the bots;
    - creates its own database and seeds it (seed 20261020, 2 players, `rules/v0-fast.toml`);
    - starts **the `serve` binary as a host process** (never `just` or `cargo run`, D-050 I5) on port 0, with `--leaderboard-secs 1`, and waits for its `ready:` line and `GET /openapi.json`;
    - runs `voidforge-bots e2e`;
    - stops serve with **one** SIGTERM and requires exit 0, so a run whose scenario passed but whose serve stopped uncleanly fails;
    - drops its database on every exit.
    - There's no server image until P5 (T1). The Technical Plan already says so: "CI runs the server and web app as cargo-built binaries beside" compose.
  - **The bots (`voidforge-bots e2e`):**
    - One process plays alice and bob, each with its own token and its own views.
    - Modules: `login` (the password grant; P3.7's device code goes beside it), `client` (a typed client over reqwest: every request and answer is a `voidforge-api-types` value, and every non-2xx reply is D-045's `ErrorBody` with its status), `wait` and `scenario`.
    - Exit codes: 0 passed, 1 a check failed, 2 usage, 3 not ready or a deadline passed, 4 login, transport or protocol error, 5 telemetry.
    - Idempotency keys are `e2e-<run>-<player>-<step>`: unique per run, and readable in the server's log.
  - **Login:** the password grant as the **public `voidforge-cli` client**, with no secret (measured: aud `voidforge-cli`; a wrong secret is `invalid_client`). It's the client the bots and the terminal use, and the grant exists only in `config.ci.yaml`. The static users' credentials are TEST-ONLY constants.
  - **Waiting:**
    - Every wait is bounded, and **the bots never read the rules file**.
    - A deadline is what a view says is left (`eta` or `arrives_at` minus its `as_of`) plus 10 s, measured from when the bot read it, so the two clocks never need to agree. Where a view has no fixed time (queued or throttled ship builds), the bound is fixed: 90 s for the ships, against a measured 37 s.
    - The next poll is at the view's `valid_until`, between 100 ms and 1 s away.
    - The whole scenario has a 5-minute deadline (`--deadline-secs`). A 503 `unavailable` (dex's keys not loaded yet, or no board yet) means "not ready", and is retried within its step's bound.
  - **The scenario, and what each check rests on:**
    1. **Login.**
    2. **Join** (D-047):
       - each homeworld is in its player's `planet_ids` and owned by that player;
       - a second `/players/me` is the same player;
       - the two players and their homeworlds differ;
       - the board lists both, once its `as_of` is after both joins.
    3. **Build:**
       - a Shipyard each (S2: that's the "builds something, and it completes" building);
       - **alice's command repeated under its key returns the first answer, and the homeworld then holds exactly one Shipyard** (checked by effect);
       - the same key with another command is 422 `idempotency_key_conflict`.
    4. **Ships:** a Colony Ship and a Cargo Vessel each. Both players build the same ships, so the transport below is one path whoever wins (repair round 1, F3).
    5. **The race** (S1, S3):
       - **The target:** a free planet near the homeworlds' midpoint, whose two predicted trips differ by at least 3 s.
       - **Setup checks:** both fleets are in transit to it, the planet is unowned, and the reported arrivals are at least 2 s apart.
       - **The winner is the earlier `arrives_at` in its owner's fleet view, never the send order.**
       - **The outcome is checked through state:** an event feed is post-MVP (the Game Design's "not in the MVP" list), and arrival events never reach a player through `CommandAccepted` (D-045). So:
         - the target's owner is the winner;
         - the target is in the winner's `planet_ids`, and not in the loser's;
         - the winner's colony fleet, whose only ship was the Colony Ship, is gone;
         - the loser's fleet is stationed at the target with its Colony Ship aboard.
       - A same-millisecond tie stays with the core's tests.
    6. **Transport:**
       - the winner assembles its Cargo Vessel with 400,000,000 g of ingots. The fleet shows that cargo, and **the homeworld is debited by exactly it** (repair round 1, F1; tightened in round 2). The winner then sends the fleet, `transport`, to its colony.
         - **The bound's derivation:** a stock reads `value + floor((rate·(t − checkpoint) + remainder) / 3,600,000)`, and loading subtracts whole grams without touching the remainder or the checkpoint. So between the two reads, `after − before + cargo` is within 1 g of `rate·elapsed / 3,600,000`. The check is the integer form, `|3,600,000·(after − before + cargo) − rate·elapsed| < 3,600,000`: under 1 g, with no tolerance to choose.
         - **A setup check first:** the flow must be constant across the window (the same rate in both views, and the first view's `valid_until` not before the second's `as_of`, so no completion or cap falls between them). Otherwise the step fails as "transport (setup)", loudly and never vacuously. With the fixed seed, nothing is scheduled in that window of about 12 ms.
       - on arrival the fleet carries nothing, and the colony's ingots rose by exactly that amount. The colony has no buildings: a setup check confirms its rate is 0, so the delta is exact.
    7. **Privacy** (D-030, D-049 S1), while alice's colony fleet is in flight:
       - a setup check: alice's own fleets list that fleet;
       - bob's fleets name none of alice's;
       - bob's `send_fleet` naming her fleet gets **the same status, code and message** as a fleet ID no one has (`unknown_fleet`).
    8. **The board at the end:**
       - **it lists exactly the two joined players, each once** (repair round 1, review-r2's L1: the rank checks hold for any subset of the board);
       - each rank is 1 plus the number of players strictly ahead;
       - the winner is first, by about 600 points: both built the same ships, and the winner traded its Colony Ship (400) for a planet (1,000).
  - **The CI `e2e` job:**
    - It runs on `pull_request` and on push to main, like the other jobs, with the name `e2e`, not a matrix, so a ruleset can require it (T3). Until Tom adds it to the main ruleset, it's must-pass by team discipline.
    - **Its steps:**
      1. compose's **Postgres and dex only**, with `DEX_CONFIG=config.ci.yaml`. There's no otel-lgtm and no `verify_stack.py` (T2): nothing exports spans, and dex is proven by effect through the login;
      2. the build;
      3. `e2e.sh`;
      4. **`tests/dex.rs` against the real dex** (the D-046 carry);
      5. on failure, serve's, the bots', seed's, dex's and Postgres's logs, in groups.
    - `timeout-minutes: 20`.
  - **No collector** (T2), confirmed by effect: with no `OTEL_EXPORTER_OTLP_ENDPOINT`, serve and the bots log only locally and exit 0. serve's log of a full run has no warning or error.
  - **`just e2e`, and owner safety** (T4, T7):
    - It needs the local stack with the CI dex config (`DEX_CONFIG=config.ci.yaml just up`), or `E2E_ISSUER` naming another dex with that config. If dex doesn't grant alice a token, it stops at once (exit 3) with that hint. **It never reconfigures dex:** dex's config is owner state.
    - **The database** is `voidforge_e2e_<UTC time>_<pid>`, the only name the script creates, drops or names. Two runs on one machine can't touch each other's universe.
    - At start it looks only at `voidforge_e2e_*` names. It drops a leftover whose creating pid is gone, and lists a live-pid leftover with the command that drops it.
    - serve binds port 0, so it never collides with `just serve` on 8080.
  - **dex config parity** (D-033's carry, T5):
    - `.github/scripts/check-dex-parity.sh`, in the lint job and `just lint`, requires `config.ci.yaml` to be `config.yaml` plus exactly `    - password` and `  passwordConnector: local`, once each, with comments and blank lines ignored.
    - `test-check-dex-parity.sh` proves it on 9 cases: an extra client, a changed hash, local drift, a missing or doubled grant line, the grant in the local config, a missing file, and comment-only changes, which pass.
  - **Dependencies** (T6): the bots gain `serde` (derive) for dex's token response and `serde_json` to decode a reply after reading its text, so a failure prints what came back. Both are pinned workspace crates already in the tree. tokio's `test-util` is a dev-only feature for paused time, and adds no crate. No anyhow. The bots' AGENTS.md allowlist is amended.
  - **Measured** (2026-10-20, a local debug build):
    - the scenario takes **119 s** of wall time: join 1 s, Shipyard 12 s, ships 37 s, race 44 s, transport 24 s, board 1 s;
    - the whole script takes 127 s with an incremental build.
    - Game time is the wall clock, so the scenario's length doesn't depend on the runner's speed; the build does.
    - **CI** (PR #43, 5dd6b37): the job took 4m25s. Compose up 15 s, build 68 s, the scenario PASSED in 119.0 s, and the real-dex tests passed 2 of 2. The 20-minute timeout is well above that.
  - **`e2e.sh`'s cleanup is honest** (repair round 1, dev-qa's F2):
    - a serve that doesn't stop within 20 s of its SIGTERM is SIGKILLed and reaped, so it's never orphaned;
    - "dropped" is printed only after a drop succeeds. A failed drop of the run's own database prints the reason and the command, and fails the run;
    - the leftover sweep reports a leftover it can't drop (its pid gone, but something still holds it) with the reason and the command, and carries on, never dying on a raw psql error under `set -e`.
  - **A serve that died during the scenario** is reported as such: `e2e.sh` sends its SIGTERM only to a live serve, and names what stopped it in the failure line. (Before, the `kill` of a dead pid ended the script under `set -e` with no message.)
  - **Carried drift, not fixed here** (the lead's ruling): `just trace-check` (`deploy/verify_trace.py`) runs each binary with no arguments and expects its `stub_startup` span.
    - `voidforge-server` exits 2 that way since P2.9, and `voidforge-replay` since P2.7 (confirmed on a fresh build: both exit 2 with no subcommand), because both gained subcommands. P3.6 extends that to `voidforge-bots`, whose stub was also the binary for the offline and unreachable cases. Only `voidforge-web` still runs its stub.
    - trace-check isn't in CI.
    - The lead carries a real per-binary telemetry check to P5's observability work.
  - **D-015's note**, that the CI end-to-end stage would be the first host-network container on Linux, no longer holds: serve runs on the host. The first such container comes with P5's images; `deploy/README.md` says so.
- Tests:
  - **The scenario is the test.** It passes locally (`e2e.sh`) and in CI on the exact head.
  - **The bots' unit tests:**
    - `unix_ms` on known instants, leap days included;
    - `between` never negative;
    - on paused time, a passed deadline names its step and the last view, and polls follow `valid_until` between 100 ms and 1 s;
    - the form encoding of the login.
  - **The CI negative control:** a throwaway draft PR (#44), whose one commit makes the bots expect the later arrival to win, failed red at the race with a readable log and every service's log printed. It was then closed and its branch deleted.
  - **The mutation table** (`slices/37-p3-6-e2e/proof/mutate.py`):
    - Each case is a full `e2e.sh` run in a fresh copy with one planted bug, and counts as caught only when it fails **at the step it names**. Compile errors are unproven and never counted.
    - **The control passed, and every mutant was caught at its named step:** 21 of 21 on repair round 2's head (20 of 20 on round 1's b14572f; 16 of 16 on 0e74bcb). That's 15 product bugs, the spec's 2 negative controls and 4 harness cases:
      - join: every call joins a new player; the board leaves a player off;
      - leaderboard: ranks from 0; the board keeps only the leader after a colonize (review-r2's L1);
      - build: a repeated key applies the command again;
      - race: an owned planet is colonized again; a colonization uses no Colony Ship; a failed colonization uses the Colony Ship; a player's planets are only its homeworld;
      - transport: Transport doesn't unload; a fleet is assembled without its cargo; the cargo isn't debited from the planet (dev-qa's M1); the planet is debited 99.5% of the cargo (review-r2, round 2);
      - privacy: everyone's fleets are listed; a foreign fleet is `not_owner`;
      - the spec's two negative controls: serve accepts only the web client's tokens (join, 401); the bots expect the later arrival to win (race);
      - the harness: serve killed instead of stopped, and serve dying during the scenario (both exit 137, named); serve ignoring SIGTERM (exit 124: killed, reaped, its database dropped); the run's database failing to drop (the run fails with the reason).
    - **Two harness lessons, both recorded in the proof:**
      - run 1 used `shutil.copy2`, which kept the old file times, so cargo reused the previous case's mutated core for the last three cases. The copy now gives fresh times, and the table was rerun in full;
      - a "SIGTERM twice" mutant didn't plant its bug: serve stopped in about 50 ms, before the second signal. It was replaced by SIGKILL.
- **Repair round 1** (folded after QA PASS and review-r2's functional PASS on 0e74bcb; `repair-assignment.md`):
  - **F1 (dev-qa, LOW):** the homeworld's debit for the cargo, as above. QA's mutant, cargo loaded without debiting the planet, survived before; it's caught now.
  - **F2 (dev-qa, LOW):** the cleanup, as above. The harness cases are a serve that ignores SIGTERM (SIGSTOP), a failed drop of the run's own database, and, by hand, an in-use leftover with a dead pid (reported, and the run passed).
  - **L1 (review-r2, LOW):** the final board's exact membership. R2's mutant, the board keeping only the leader once anyone has two planets, survived before; it's caught now.
  - **F3 (dev-qa, INFO), my call: correct by construction, not removed.** The fixed seed makes alice win every run, so the old bob-only path (queue a Cargo Vessel after the race) never ran. Now both players build the same ships before the race, and the winner's vessel is picked with its other data. The transport has one path, and nothing is left that only a bob win would run.
  - **F4 (dev-qa, INFO):** `SHIPS_WITHIN`'s comment names its measurement: the ships step takes 37 s. The prototype's 19 s came after about 20 s of extra refining.
- **Repair round 2** (review-r2 on 6b9f868; `repair-assignment-r2.md`): F1's 1% bound (4,000,000 g) let a 99.5% debit through (2 t duplicated). A clean run shows the exact debit, with no residual, at 16,000 g/ms. The bound is now under 1 g, derived above, with the constant-flow setup check. R2's partial-debit mutant joins the table: "the planet paid 398000000 g" is caught at transport, and so is QA's M1 ("paid 0 g").
- Where it's enforced:
  - `crates/voidforge-bots/` (src, Cargo.toml, AGENTS.md);
  - `.github/scripts/{e2e.sh, check-dex-parity.sh, test-check-dex-parity.sh}` and `.github/workflows/ci.yml` (the lint steps, the `e2e` job);
  - the `justfile` (`e2e`, lint);
  - the root AGENTS.md, `deploy/README.md` and `docs/versions.md`.

### D-053: Terminal login, the device code flow and the saved login

- Date and package: 2026-10-20, P3.7. Proposed by dev-build (`slices/38-p3-7-terminal-login/proposal-terminal-login.md`), from a measured prototype against a real dex. The lead approved Q1 to Q5 with notes (`ruling-lead.md`), and the advisor agreed with the spec questions with conditions.
- **A Phase 0 defect, fixed here:** the device flow could never complete.
  - dex builds its device callback from the issuer's path, `/dex/device/callback`, but both dex configs registered `voidforge-cli`'s redirect as `/device/callback`. After the user code was entered, dex answered 400 "Unregistered redirect_uri", logging `redirect_uri=/dex/device/callback`.
  - `verify_stack.py` only checked that the flow *starts*.
  - Both configs now register `/dex/device/callback`, and D-052's parity check keeps them equal. `verify_stack.py` now requires the flow to *complete*: it approves a code through dex's own pages as a static user and requires an ID token.
  - Run against the stack's own dex before the fix reaches it, that check fails with dex's reason. **The stack's dex keeps the old config until it's rebuilt** (`just up`). The lead approved that rebuild after the merge: test-only, memory storage, still `config.yaml` with no password grant.
- Decision:
  - **The device flow** (RFC 8628) is `login::device`, beside `login::password` (D-052), as a function with no trait.
    - It requests a device code as the public `voidforge-cli` client (no secret, scope `openid email`).
    - It shows the person, on stderr, `verification_uri_complete` when dex offers it, the plain URL with the user code, and one line saying it's waiting and when the code expires (the advisor's conditions).
    - It polls the token endpoint at dex's `interval`, adding 5 s after each `slow_down` (RFC 8628 3.5). `authorization_pending` continues.
    - The wait is bounded by the code's `expires_in`: a poll that would land past it isn't sent.
    - **dex's numbers are bounded** (repair round 1, review-r1's R1-1). Without this, an `interval` of 0 polled about 600 times a second, and `u64::MAX` panicked on `Instant` overflow.
      - An interval of 0 (or none) is RFC 8628's 5 s. Any other interval, `slow_down`s included, is clamped to 1 to 60 s.
      - The lifetime is capped at 30 minutes (dex's default is 5).
      - The deadline and each next poll use checked arithmetic, so an overflow is `Failure::Http` (exit 4), never a panic.
    - `access_denied` is exit 6 ("declined"); `expired_token` or the lifetime passing is exit 7 ("expired"); any other refusal shows dex's error and description (exit 4).
    - **Measured on dex v2.46.0:**
      - `expires_in` 300 and `interval` 5;
      - a poll inside the interval really gets `slow_down`;
      - the ID token lasts 86,400 s;
      - no refresh token without `offline_access`.
  - **The terminal surface** (the lead's Q2):
    - `login`, `logout`;
    - `me` (`GET /players/me`; the first call joins);
    - `get <path>`: **only API paths** (a leading `/`; no scheme, host, `//`, backslash or whitespace), never a general HTTP client;
    - `command '<json>' [--key]`: the JSON is parsed as an api-types `CommandRequest` locally first, so a typo is exit 2 before any call. The idempotency key is `--key`, or a fresh `cli-<ns>-<pid>-<n>`, and **the key used is printed** so the person can retry the exact command.
    - Answers are JSON on stdout; everything for the person goes to stderr. `e2e` is unchanged.
  - **The saved login** (Q3, the advisor's Q2):
    - **Where:** `$VOIDFORGE_TOKEN_FILE`, else `$XDG_CONFIG_HOME/voidforge/token.json`, else `~/.config/voidforge/token.json`.
    - **What:** `{issuer, id_token, expires_at}`, the expiry being now plus dex's `expires_in`.
    - **Permissions:** the directory is created 0700 and the file 0600 from the start, written to a temporary name beside it and renamed. The temporary file is opened `create_new` (`O_EXCL`), so a symlink planted at its predictable name in a shared directory is never followed; the save fails instead. review-r1's test pins it (R1-2). **A file with any group or other permission bit is refused** (exit 8), with `chmod 600 <path>` in the message. `logout` deletes it.
    - **No refresh token:** a login lasts dex's 24 h. Refresh tokens and longer sessions are post-MVP.
    - **When a login stops working** (exit 8, never a raw 401):
      - past the saved expiry, the message is "your login has expired; log in again: voidforge-bots login";
      - **a 401 `invalid_token` or `missing_token` within the saved lifetime** (repair round 1, dev-qa's F2) says "the API refused your saved login (it may be from another dex: you logged in at <saved issuer>); log in again". The likeliest cause is a login from a dex the server doesn't trust, so calling it "expired" would mislead. The saved issuer is the only file field it prints.
    - **Never printed or logged:** the token, its subject and the device code. The session's and the token's `Debug` forms hide the token.
  - **One exit-code table for the whole binary** (Q5: no collisions with D-052's), listed in every subcommand's `--help`:
    - 0 done;
    - 1 an e2e check failed;
    - 2 usage;
    - 3 not ready or a deadline passed;
    - 4 login, transport or protocol error;
    - 5 telemetry;
    - **6 declined, 7 the code expired, 8 log in again, 9 the API refused the request.**
  - **Dependencies:** none new. The stand-in tests use `std::net::TcpListener` and a thread; the script is stdlib Python.
- Tests:
  - **Unit tests** (`voidforge-bots`, 22 in all), **against a dex stand-in that's faithful to the measured dex:**
    - pending then approved: the token, the prompt (URL, complete link, code, expiry), no client secret in any request, and the device code only in the polls;
    - **the poll gaps:** 1 s, then 6 s after a `slow_down`, then 6 s again, measured;
    - **the server's own interval** (repair round 1, dev-qa's F1): at a 3 s interval, the first wait and the gap are both 3 to 4 s. A client hardcoded to 1 s passed the 1 s test above, and fails this;
    - **dex's numbers bounded** (R1-1, review-r1's probes as tests): an interval of 0 is 5 s, so a 2 s code expires with no poll, where it once took about 1,225 polls. A `u64::MAX` lifetime is capped and the login succeeds. A `u64::MAX` interval is capped at 60 s, outlives a 30 s code, and expires with no panic;
    - **a planted symlink at the temporary name is never followed** (R1-2): the save fails, and the other file stays empty;
    - `access_denied` is Declined; `expired_token` is CodeExpired;
    - an unknown error shows dex's description, never the device code;
    - **the code's lifetime bounds the wait:** 2 s of life at a 1 s interval allows exactly one poll.
    - The token file:
      - 0600 in 0700, replaced with no leftover temporary file;
      - modes 640, 604, 620 and 602 refused with the chmod fix;
      - expired and missing say "log in again";
      - delete;
      - Debug hides the token.
    - Also: `get` takes only API paths; fresh keys are valid and differ; a 401 is "log in again", and other refusals are the API's code; `utc` inverts `unix_ms`.
  - **Against a real dex, by effect: `.github/scripts/device-login.py`** (stdlib Python). It:
    - runs `voidforge-bots login`;
    - reads the link from stderr;
    - **approves the code by driving dex's own pages** (the verification page, `POST /device/auth/verify_code`, the local login form as bob, then "Login Successful");
    - then checks: **login prints exactly its five expected lines and nothing else** (the script never knows the device code, so a leak of it, or of anything, is caught this way); exit 0 with nothing on stdout; the file 0600 in 0700; the token's `aud` and `iss`; `me` (the API accepts the device-flow token); `get /leaderboard` and `/players/me/fleets`; `get` refusing a URL; `command` with its printed key, and a `--key` repeat answering the same, **then the drill undone** (cancelled, or demolished if it already finished), so a run leaves the player's slots as it found them; a typo refused locally; a tampered token, an expired login, a readable file and no login after `logout`, each exit 8 with its message; **and no output from any command containing the token or its subject**.
    - A refused approval is a failure with dex's own words, and kills the waiting `login`.
    - **Against a dex with the old config it fails** with "HTTP 400 at …/device/auth/verify_code: Unregistered redirect_uri", so it guards the Phase 0 defect.
  - **In CI:** `e2e.sh` runs the script after the scenario, against the same serve, at about 6 s. The job's dex is the CI config, the default plus only the password grant (D-052's parity check), so the device flow is the default config's. Its log is printed on failure.
  - **Measured:** locally and in CI (65fb961, run 39387846280), the scenario PASSED in 119.1 s, then the terminal login's checks passed, with serve stopping cleanly. 17 checks now, with the exact-output check and the undo.
  - **The mutation table** (`slices/38-p3-7-terminal-login/proof/mutate.py`, two layers: the unit tests, and the script against a real dex and serve):
    - **On repair round 1 (a9a0b45): the control passed, and 18 of 18 were caught** (`mutation-table-r1b.txt`). They add five mutants to 2eee48b's 13, which are listed below:
      - dev-qa's F1 mutant, a hardcoded 1 s interval (caught by the unit layer);
      - F2's always-"expired" message (caught by both layers);
      - review-r1's R1-1 pair, an interval of 0 not floored and a huge lifetime not capped (both unit);
      - R1's S3, the temporary file opened with create + truncate, so a planted symlink is followed (unit).
    - **The first round-1 run crashed at case 6** (`mutation-table-r1b-crashed.txt`). Under "the lifetime doesn't bound the wait", my new zero-interval test hung on 1,000 scripted pendings. Every stand-in run is now bounded at 30 s, that test scripts 3, and the harness records a timed-out layer as failed.
    - **The control passed, and 13 of 13 were caught, each by every layer it names:**
      - unit: slow_down not lengthening the interval; the code's lifetime not bounding the wait; a declined login reading as expired;
      - both layers: the file written 0644; a readable login used; an expired login used; logout deleting nothing; a 401 kept as the API's refusal; `get` taking any URL;
      - script: login printing the token; printing the device code; not saying it's waiting; `command` not printing its key.
    - **Run 1 was confounded:** each run's build used up the reused universe's homeworld slots, so the script's `command` failed with `no_free_slot` and "command doesn't print its key" was a void catch. The script now undoes its drill, and the table was rerun in full on a fresh universe.
    - **By hand:** the script against a dex with the old config fails with "Unregistered redirect_uri", and `verify_stack.py`'s completion check fails against the unfixed stack dex. The fixed probe passes both.
- Where it's enforced:
  - `crates/voidforge-bots/src/{login.rs, session.rs, terminal.rs, client.rs, wait.rs, main.rs}` and its AGENTS.md;
  - `deploy/dex/config.yaml` and `config.ci.yaml` (the callback), `deploy/verify_stack.py`, `deploy/README.md`;
  - `.github/scripts/{device-login.py, e2e.sh}` and `.github/workflows/ci.yml` (the failure logs);
  - the `justfile` and the root AGENTS.md.

### D-054: Rate limits: per-principal GCRA, read and write budgets

- Date and package: 2026-10-20, P3.8. Proposed by dev-build (`slices/39-p3-8-rate-limits/proposal-rate-limits.md`), from the P3.6 bots' measured request rates. The lead approved T1 to T6 with notes (`ruling-lead.md`); the advisor agreed A1 to A4 (`ruling-advisor.md`).
- **Measured first:** the e2e scenario and the terminal login, three runs through a counting proxy between the bots and the real `serve` (`proof/measure/`; identical counts, the seed fixes the scenario). A bot's checks after each action read back with no pause between requests, so the busier bot sends **12 reads and 3 commands back to back** (the other: 4 commands), 22 reads in 10 s and 79 in 60 s. At 10 reads a second, a burst of 12 refuses nothing; the commands need a burst of 4 at any rate.
- Decision:
  - **Our own limiter, not `tower_governor`** (T2). The Tech stack's line is amended. `tower_governor` would bring `governor`, `dashmap`, `quanta` and more; its key extractor is synchronous, so keying by identity would verify each token twice; and its keyed store grows until something calls `retain_recent()`. GCRA here is about 80 lines with no dependency (`voidforge_server::limit`).
  - **GCRA, two budgets per principal** (A2). A request's class is its method's: `POST` spends the write budget, everything else the read budget, never by path. With the emission interval T = 1 s / rate and the burst B, the allowance is τ = (B − 1)·T. A request conforms when `max(TAT, now) − now ≤ τ`, and then the TAT moves on by T. **A refusal changes nothing**, so a loop that ignores 429 is held to the steady rate, not shut out.
  - **The defaults** (the advisor's A1): **reads 10 a second, burst 40; writes 2 a second, burst 10**. That's more than 3 times the bots' read burst and 2.5 times their write burst, and about 7.6 and 17 times their busiest minute. A person on the Phase 4 web pages, a few pages a second at most, doesn't come near them. They're `serve` flags with env vars, so they can be tuned without a release: `--read-rate`/`VOIDFORGE_READ_RATE` and `--write-rate` (1 to 1,000 a second), `--read-burst` and `--write-burst` (1 to 10,000). Out of range is exit 2, and `serve` logs the effective limits at startup.
  - **The key is the principal, checked before the account** (T1, A3). The check runs inside the `Player` extractor, after the token is verified and before `Players::player`: (issuer, subject) is the same identity as the player (D-047's unique index). So a 429 never makes an account, never joins, never reaches the host, and never consumes an idempotency key: `Player` is every authenticated handler's first extractor that reads the request, so it runs before the path, the query, the body or the key are read. A refused account's 422 `no_free_homeworld` loop is limited too (D-047's carry).
  - **The subject is never held** (the lead's T1 note): the key is a SipHash of (issuer, subject) under a key drawn once per process (`RandomState`), and its Debug prints only the class. Two principals could share a budget only through a 64-bit collision. Nothing here logs an identity.
  - **Not counted** (A4): 401s and the 503 while dex's keys load have no principal; `/openapi.json` takes no `Player`. There's no per-IP limit, since every web player shares the web server's address. **Carry to P5 (deployment):** an edge proxy can limit by IP. **Amended by D-058:** the public `/rules` is likewise unlimited per player, and the P5 per-IP limit covers it with `/openapi.json` and the web app's `/login` and `/callback` (D-057).
  - **The answer:** 429 `rate_limited`, D-045's body with the message "too many requests; retry after N s", and **Retry-After N in whole seconds, rounded up, at least 1**. Waiting that long, then sending one request of that class, succeeds unless the same principal sent another meanwhile. An accepted request leaves the TAT at most τ + T ahead, so a refusal waits at most T, and every allowed rate is at least 1 a second: **Retry-After is always 1 today.** The rounding up stays for correctness should a rate below 1 a second ever be allowed.
  - **Memory:** an entry whose TAT is at or before now answers exactly as no entry, so removing it never changes an answer. A sweep removes those whenever the map has doubled since the last sweep (at least 1,024 entries), so the map holds at most twice the larger of 1,024 and the principals active within one budget's B·T (4 s for reads, 5 s for writes at the defaults) before the last sweep.
  - **Concurrency and time:** one `Mutex`, held for one map operation and never across an await; one `serve` per universe (D-050), so in-memory state is the whole truth. The clock is `Instant`, injected (`AppState::limiter` takes a `Now`), so the router tests step it exactly.
  - **The aggregate** (the advisor's note): per-principal limits don't bound the total. With about 250 players, the host's inbox, answering 503 `busy` when full, remains its guard against many players at once.
  - **Logging:** a limited client mustn't flood the log (P3.5's lesson). A refusal logs at WARN at most once a minute, counting the refusals since the last WARN, and at debug otherwise, with no identity.
  - **The contract** (T4): each authenticated route declares 429 "rate_limited, with Retry-After" with a `Retry-After` header (integer seconds). **`/openapi.json` no longer declares 429**: it's never limited. D-049's parity rule (observed statuses ⊆ declared) covers the new 429s.
  - **The bots and the terminal honour Retry-After** (the advisor's A4 note, SPEC item 6). Their client retries a 429 after its Retry-After, at most 3 times and only for a Retry-After of 60 s or less, logging each wait; a command keeps its idempotency key. Each 429 is counted, and **the e2e scenario fails if either bot met one**, since the defaults must leave the bots margin.
- Tests:
  - **The limiter's unit tests** (`limit.rs`, on a stepped clock):
    - a burst of exactly B, then one every T: a nanosecond early is refused;
    - waiting the Retry-After given succeeds;
    - a hundred refusals don't move the next slot (refused at 499 ms, accepted at 500);
    - principals, issuers and classes are independent;
    - after an idle spell, with the old entry still held, the burst is exactly B;
    - the map stays bounded under 65,536 principals, and a sweep keeps a live entry;
    - the subject appears in no Debug and no log line;
    - one WARN a minute, counting the refusals between.
  - **The router, on a stepped clock** (`tests/routes.rs`, database stage):
    - **every route in D-049's table answers 429 once its budget is spent, and `/openapi.json` never does** (the lead's T3 addition; a new route must be added to the test);
    - one player's burst doesn't limit another;
    - a limited command appends nothing, and its key, retried a Retry-After later, gets the real first outcome, which a repeat returns again;
    - a limited new principal makes no account and joins nothing;
    - a refused account's 422s are counted, and 401s are not;
    - **the budget is chosen by the method:** a probe `POST` on another path spends the write budget.
  - **serve:**
    - the flags parse to their own budgets, with inclusive bounds (unit);
    - out of range is exit 2 (`tests/cli.rs`);
    - **by effect on the real binary:** tight flags give 429 with Retry-After 1 per budget, success after the wait, and the logged limits (`tests/serve.rs`).
  - **The bots' client, against a scripted stand-in:**
    - it waits Retry-After, then retries;
    - at most 3 retries;
    - a missing, malformed or over-60 s Retry-After isn't waited;
    - a retried command keeps its key.
  - **By effect, `e2e.sh` through a counting proxy:**
    - under the defaults it PASSED, with 0 of 228 requests answered 429;
    - **under tight limits** (`VOIDFORGE_READ_RATE=5 VOIDFORGE_READ_BURST=8`), alice's one 429 was retried 1.004 s later and got 200, and the run **FAILED at the rate-limit step**, as designed;
    - serve logged one WARN, with the class and a count and no identity.
  - **CI:** 6 of 6 green on 3073cbf (run 39401932735) and 40b1820 (run 39405954414). The e2e job logs "neither bot met a 429".
  - **The mutation table** (`slices/39-p3-8-rate-limits/proof/mutate.py`; layers: the server's lib, routes, serve and cli against Postgres, and the bots' unit tests). **On 40b1820, both controls passed and 23 of 24 were caught:**
    - the lead's named mutants: a refusal advancing the TAT; the class taken from the path; eviction removing a live entry;
    - the burst one larger; no burst; an old TAT kept, banking idle time; never sweeping;
    - one budget for both classes; the issuer left out of the key; every method a read;
    - the limit after the account lookup; a 429 without Retry-After; a message that isn't an instruction; every refusal logged at WARN;
    - the flags ignored; the read and write flags swapped; `--read-rate` unbounded;
    - the bots: no retry, unbounded retries, no wait, any Retry-After waited, a 429 not counted;
    - and "Retry-After rounded down" without the floor of 1.
  - **One equivalent mutant, as predicted:** "Retry-After rounded down" with the floor of 1 kept. A refusal waits at most T ≤ 1 s, so both forms give 1 at every allowed rate.
  - **The first table, on 3073cbf, had a real survivor:** "the flags ignored". No test ran serve with limits it could reach; the leaderboard test's 20 polls a second sit right at the default, so it caught the mutant only in some runs. The by-effect serve test above closes it.
  - The first attempt at that table stopped at a stale anchor (rustfmt had reflowed a line); every anchor is now checked against the formatted file.
- Where it's enforced:
  - `crates/voidforge-server/src/{limit.rs, accounts.rs, api/mod.rs, serve.rs}` and its AGENTS.md;
  - `crates/voidforge-api-types/src/lib.rs` and `openapi.json`;
  - `crates/voidforge-bots/src/{client.rs, scenario.rs}` and its AGENTS.md;
  - the Technical Plan's Tech stack line, and `docs/versions.md`'s list of crates still to come.

### D-055: Phase 3 gate repair

- Date and package: 2026-10-20, the Phase 3 gate on 5099a08. The verdicts are in `missions/voidforge-mvp/phase3-gate.md`: QA PASS, review-r1 CLEAR with eight LOWs (`phase3-r1.md`), review-r2 one bounded repair (`phase3-r2.md`). The lead's brief (`phase3-gate-repair.md`) took seven items into one repair. G4 (startup signals and the lock's lifetime) goes to P5 with I6, and G5's carry and record hygiene is the lead's, in the mission SPEC.
- Decision:
  - **L1 / G7, the subject in CI's output:** `tests/dex.rs` printed the real-dex test user's subject, and CI runs it `--no-capture`, so it reached the public e2e log (R2's L1, R1's G7). D-047's rule has no test exception: it now prints the subject's length, and keeps the non-empty assertion.
  - **G1, the contract says what the server sends:**
    - every route's 503 is "busy or unavailable, with Retry-After": a first call's join can give `busy` on the GET routes too;
    - every 503 declares its `Retry-After` header, and every 401 its `WWW-Authenticate`. Every 503 path does send one (auth, the host, the account store, a stale projection, the unbuilt board), and both 401s send the other;
    - `/leaderboard`'s stale "(P3.5; until then 503)" text is corrected;
    - **the routes harness checks headers now:** a response carries `Retry-After` and `WWW-Authenticate` exactly when the document declares them for its status, extending D-049's status parity (T7).
  - **G2, HEAD:** axum's `get` also answered HEAD by running the GET handler, `Player` included, so a HEAD could join and spend read budget through a method the contract doesn't name. `api::layered` now refuses HEAD as 404 `not_found` before routing, as D-049 T3 says for any other method. A test sends HEAD to every route in the table, as a new principal and as Alice on a one-read budget: every answer is 404, no account is made, nothing is appended, and Alice's one read is still there.
  - **G3, seed's owner safety** (supersedes D-050 T7's acceptance):
    - `seed` takes its database only from `--database-url` or `VOIDFORGE_DATABASE_URL`, never `DATABASE_URL`, like `serve`. A stray `DATABASE_URL` alone is a usage error (exit 2). `seed.sh` and `e2e.sh` set the new variable.
    - **`bootstrap` refuses a database that isn't empty before migrating it**, so a refused seed writes no schema. It reads the catalogue first, since the database may be unmigrated or partly migrated: any table outside Voidforge's own (and sqlx's bookkeeping) is the new `Foreign` refusal; each of Voidforge's tables that exists is read for rows (`NotEmpty`, `HasAccounts`, as before). All are exit 3. The locked check after migrating stays and still decides a race between two seeds.
    - The docs' example URL is `voidforge_dev` (AGENTS.md, `deploy/README.md`): nothing defaults to the owner's `voidforge`.
  - **G5, publish, then reply:** D-036 and the host's module doc said "reply, then publish". The code has always published first, and Phase 3 relies on it (read-your-writes; a new player's first view finds it joined). The docs are corrected, and a host test pins the order with certainty: while the test holds a borrow of the read model, `watch` can't publish, so the reply mustn't arrive; released, it arrives with its effect visible.
  - **G6, record hygiene:** "Amended by" markers on D-045's six paths (D-049 T2), D-046's and D-047's P3.4 items (D-048), and D-044's epoch lines in D-031, D-036 and D-044 (D-048, D-050). The Architectural Design's endpoint table gains `GET /openapi.json`, and its privacy line says roster ships are owner-only, as the Game Design does. `HostConfig::epoch_unix_ms`'s stale comment is corrected.
  - **G8, layering by machine:** the dependency checker (`tests/guardrails/check_web_deps.py`) now also checks **voidforge-bots** like web (no workspace crate but api-types and telemetry, through any kind, transitively), and **voidforge-server never depending on voidforge-core directly** as a normal dependency (its tests may; a build-dependency links nothing in). The fixtures add failing cases for each, and the cases that inject into api-types or telemetry now report the bots' paths too. The "unreachable crate" case moved from server to replay, since the server is governed now.
- Tests:
  - New:
    - `head_is_not_found_and_runs_nothing` (routes);
    - `seed_never_reads_database_url` (cli);
    - `an_unmigrated_database_with_other_tables_is_refused_and_gets_no_schema` and `a_refused_seed_on_a_partly_migrated_database_changes_no_schema` (postgres);
    - `a_reply_never_arrives_before_its_read_model` (the host's first unit test);
    - the header parity in every routes test;
    - the new dependency fixtures.
  - Locally on 542f3bc: workspace tests 531 of 531, the database stage 130 of 130, and lint with all 143 guardrail cases. CI 6 of 6 (run 39414905982).
  - **Targeted mutations** (`missions/voidforge-mvp/proof/phase3-gate-repair/mutate.py`): on 542f3bc, all three controls passed (server, host and guard layers), and **11 of 11 were caught**:
    - G1: the GET routes' 503 declaring no Retry-After (the header parity);
    - G2: HEAD not refused, and the wrong method refused;
    - G3: seed reading `DATABASE_URL`, the emptiness check after migrating, other tables ignored, and existing accounts not read before migrating;
    - G5: reply, then publish;
    - G8: the server's rule dropped, the bots not isolated, and the server's rule counting dev-dependencies.
  - The first run's guard layer couldn't start (`run_fixtures.py` lists its workspace with git, and the copy had none): its control failed, and the harness reported HARNESS ERROR, never a catch. The copy is now a fresh repository, and the whole table was rerun.
- Where it's enforced:
  - `crates/voidforge-server/{src/main.rs, src/api/{mod.rs, error.rs}, tests/{dex.rs, routes.rs, cli.rs, postgres.rs, serve.rs}}` and its AGENTS.md;
  - `crates/voidforge-store/src/lib.rs` and `.sqlx/`;
  - `crates/voidforge-host/src/lib.rs`;
  - `crates/voidforge-api-types/src/lib.rs` and `openapi.json`;
  - `tests/guardrails/{check_web_deps.py, run_fixtures.py}`;
  - `.github/scripts/{seed.sh, e2e.sh}`, AGENTS.md, `deploy/README.md`, the Architectural Design.

### D-056: A public rules read, P4.1r

- Date and package: 2026-10-20, planning (Phase 4). Raised by dev-design (`phase4-ux.md`, section 9 Q2); advisor intent input; lead ruling (`phase4-ux-ruling-lead.md`, revised Q2). The Technical Plan row was added by the advisor.
- Decision: package P4.1r, between P4.1 and P4.2, adds `GET /rules` to the server and its types to `voidforge-api-types`. It returns building and ship costs and build times, ship capacities and speeds, slots and caps, and the rules version. It's a contract change through `just openapi`, with a reviewer. The builder proposes whether it is authenticated like every route or public like `/openapi.json`. P4.2's client and P4.3/P4.4's forms show cost, time and capacity from it.
- Reasons: the economy is the game, and forms that can't show what a choice costs or how long it takes leave it opaque (the API exposes `cost_g` only once a build exists, and no ship capacity). The rules are static per universe and public game data, so the read is cheap and has no privacy surface. The web still never reads the rules files itself (layering). It replaces the carry the lead first ruled (a rules surface after the Phase 4 gate).
- Where it's recorded: the [Technical Plan's Phase 4 table](Voidforge%20Technical%20Plan.md#phase-4-web-frontend).

### D-057: Web login: our own code flow with PKCE, and the session

- Date and package: 2026-10-20, P4.1. Proposed by dev-build (`slices/40-p4-1-web-login/proposal-web-login.md`), from a measurement of the dependencies. The lead approved T1 to T6, with security conditions on T1 (`ruling-lead.md`); the advisor ruled A1 to A4 (`ruling-advisor.md`).
- **Measured first** (`proof/measure/`): openidconnect 4.0.1, even with default features off, adds **90 crates**, **10 duplicate versions** (base64, getrandom, hkdf, hmac, itertools, rand, rand_core, rand_chacha, thiserror, thiserror-impl) and **RUSTSEC-2023-0071** (rsa 0.9.10, the Marvin attack). rsa has no patched release, and openidconnect depends on it whatever its features. Our own flow, on jsonwebtoken and aws-lc-rs, both already pinned for the server (D-046), adds 15 crates with no duplicate and no advisory. (**Checked at the Phase 4 gate, D-063:** at fe06b61 the web's tree has 14 crates no other workspace crate uses, maud's three from P4.3 among them: cookie, deranged, futures, maud, maud_macros, num-conv, powerfmt, proc-macro2-diagnostics, time, time-core, time-macros, tower-cookies, tower-sessions and tower-sessions-core. The 15 was P4.1's own measurement, and isn't comparable to a later tree.)
- Decision:
  - **Our own OIDC client, not openidconnect** (T1). The Tech stack's line is amended. The Marvin attack needs timing of private-key operations and the web app only verifies, so openidconnect wasn't exploitable here, but it would have meant an advisory ignore and ten skips for one client of one provider with one algorithm. `voidforge_web::oidc` is security code, so it follows the lead's conditions:
    - **Endpoints come only from discovery.** Its `issuer` must equal the configured one exactly, PKCE's S256 must be offered, and the authorization, token and key endpoints must all be on the issuer's origin; otherwise the web app refuses to start. Its HTTP client follows no redirect, so the token POST can't go anywhere else.
    - **state, nonce and the PKCE verifier** are 32 bytes each from aws-lc-rs's CSPRNG, base64url without padding. The challenge is S256 (RFC 7636's own test vector is a unit test). The verifier never leaves the web app except in the token POST.
    - **The code exchange** uses `client_secret_basic`. A status other than 200, a body over 64 KiB, a `token_type` other than Bearer (in any case) or a missing `id_token` is refused.
    - **The ID token check is at least as strict as the server's (D-046):** RS256 only, no `crit`, a well-formed `kid`; then `iss` exactly; our client ID in `aud`; `azp` equal to our client ID whenever `aud` has several values or `azp` is present (OIDC Core 3.1.3.7); `exp` required and `nbf` if present, with the server's 30 s leeway; `iat` required and not in the future; a `sub` of 1 to 255 bytes; and `nonce` equal to the attempt's own, compared in constant time.
    - **dex's keys** are fetched on first use and again on an unknown `kid`: one fetch at a time, at most once per 10 s counted from when the last finished (D-046's R1-1), so a burst of logins can't each fetch. The clock is read after the key lookup (P3.2's F1).
  - **The session** (T2): tower-sessions, behind a cookie named `voidforge_session` that is **HttpOnly, SameSite=Lax and Path=/**, and **Secure** when `--secure-cookie` is set (off by default, since the local stack is http). The browser holds only that cookie.
    - **A login attempt** (state, nonce, verifier, the return path) is kept in the session, keyed by state: at most 8 per session (the oldest goes), each for 10 minutes, and **taken out before anything else on the callback**, so it is used once. A missing, foreign, tampered or replayed state, an `error` from dex, a missing code, a failed exchange or a failed check is a 400 page that never logs anyone in. It says whether the browser is still logged in from before, since a replayed callback keeps the session it found (QA's F1). Keys that can't be loaded are a 503 page. So is an unknown `kid` within the floor after a failed fetch: dex can't be asked now, as the server's 503 says (D-046), rather than "rejected" (review-r1's INFO).
    - **At login the session gets a new id** (fixation), the other attempts are dropped, and the ID token, email, name and `exp` are stored.
    - **The session outlives the token by 24 hours.** Ending it at `exp` would remove it, cookie and all, before the next page could see that it had expired, and the user would see a plain logged-out page instead of A4's notice. The token is never used past `exp`.
    - **In memory only** (T5): a restart logs everyone out, and nothing else is lost. There is no lock and no durable state.
    - **The store is bounded** (repair round 1, review-r1's R1-1). tower-sessions' `MemoryStore` never removes an expired record, so every anonymous `GET /login` stayed for the process's life, a growth any unauthenticated client could drive. `voidforge_web::store::BoundedStore` replaces it:
      - a load that finds an expired record removes it;
      - whenever the map has doubled since the last sweep (and holds at least 1,024), a sweep removes every expired record, so the map holds at most about twice the live sessions;
      - at most **50,000 live sessions** (about 50 MB). A new session past that is refused, and `/login` answers a 503 page ("Too many logins at once") instead of growing. **Stored sessions are never evicted for room** (repair round 2, the lead's ruling): evicting anonymous sessions would let a flood silently break real users' logins in progress, whereas refusing is visible. **Carried to P5:** the per-IP limit must cover `/login` and `/callback`.
      - **The boundary is decided atomically** (round 2, QA's D1). `/login` checks for room as a fast path, then saves a new session itself through the store, which checks and inserts under one lock. A save refused because another login took the last place is the busy page, never the bare 500 that tower-sessions' own save after the handler would give (a 503 makes it skip that save).
      - **Refusals are logged without a flood** (round 2, QA's D2; D-054's pattern): the first refusal after a quiet spell is a WARN, later ones are debug with a running count, a WARN repeats at most once a minute while they go on, and the first session admitted after them is an INFO with the total.
    - **An anonymous session lives 10 minutes after its last change**, as its login attempts do: that's the layer's default expiry. **A logged-in session keeps its own** (the token's `exp` plus the grace), and every handler that changes it sets it again (`keep_expiry`), because tower-sessions recomputes a saved session's expiry from the default. Without that, a logged-in user who opened `/login`, or replayed a callback, would have been cut to 10 minutes. This was found while fixing R1-1.
  - **Nothing secret is shown or logged.** The ID token, the code, state, nonce, the verifier and the client secret have no `Debug` that prints them, never appear in a URL the web app builds besides dex's own request, and never reach a page or a log. The client secret is read from `VOIDFORGE_WEB_CLIENT_SECRET` only, never from a flag, so it can't show in a process listing. Every page says `Cache-Control: no-store` and `Referrer-Policy: no-referrer`.
  - **Home** (T3, A1, A3): logged out, a login link. Logged in, "Logged in as" the token's email (else its name; never the subject), shown to that viewer only; the public short name, "You appear to others as player" and the UUID's last 8 hex digits, with the full UUID in a hover (phase4-ux Q1); and the score. **Each render calls `GET /players/me` with the ID token**, which proves the API accepts it. A 401 ends the session and shows the expired notice. **Logging in joins the game** (A1, intended): under D-047 the first authenticated call creates the account and joins, as the terminal's does. A full universe shows "This universe is full: there's no free homeworld left, so you can't join it." and the user stays logged in. Other codes show one line; P4.2 brings the general mapping.
  - **Expiry** (A4): a page that finds the token past `exp` ends the session and shows "Your login has expired. Log in again.", with a login link that returns to the page (a local GET path; anything else returns to /). **Carried to P4.4:** a form POST on an expired login says "Your login expired, so that action wasn't sent. Log in again and retry."
  - **Logout** (A2): `POST /logout` deletes the session server-side and expires the cookie. A GET is 405, and because the cookie is SameSite=Lax, another site's form POST arrives without it, so logout needs no CSRF token. **It's local only:** dex 2.46 has no `end_session_endpoint`. **A second login** shows dex's password form again: dex sets no cookie of its own (verified on dex 2.46 with config.yaml, `proof/measure/dex_second_login.py`), so a user can switch accounts, and the web app sends no `prompt=login`. **Carried to P4.4:** the command forms rely on the same SameSite=Lax property, with their idempotency keys.
  - **Configuration** (D-050's style): `--issuer`, `--client-id` (default `voidforge-web`), `--redirect-url` (default `http://localhost:8081/callback`; its path must be /callback), `--bind` (default 127.0.0.1:8081), `--api-url` (default `http://localhost:8080`) and `--secure-cookie`, each with a `VOIDFORGE_WEB_*` variable; the secret has no default. A bad value, or a discovery that fails, stops the web app at startup with the reason.
  - **Shutdown** (T5): on SIGINT or SIGTERM, in-flight requests get 5 s, then it exits 0; a second signal or a drain that runs out exits 1.
  - **Errors are typed** (T6), with no anyhow, as the bots do.
  - **Dependencies:** **tower-sessions `=0.15.0`** (axum-core; not its memory-store, since our store replaces it) and **maud `=0.27.0`** (axum), with their crates in deny.toml's allowlist; **async-trait `=0.1.92`**, already in the tree, for the store's trait; the workspace's **base64 `=0.23.1`**, already in the tree under reqwest; and from the server's pins jsonwebtoken, aws-lc-rs (now a normal dependency of the web app, for the CSPRNG and SHA-256), axum, reqwest (with its `form` feature), tokio (net, rt-multi-thread, signal), clap, serde and serde_json. tracing-subscriber is a dev-dependency, for the leak test. The web isolation check still holds: every new crate is external.
- Tests:
  - **Against stand-ins** (`crates/voidforge-web/tests/login.rs`): a dex that checks the client's credentials and PKCE (a verifier must hash to its attempt's challenge) and signs what each test asks for, and an API that answers `/players/me`. They cover the whole flow and the new session id, the cookie's flags, the session's lifetime, expiry and the API's 401, a full universe, logout and the dead old cookie, GET logout, the return path, and the headers. **One test per check:** a replayed, tampered, missing or foreign state; dex's error; no code; a failed exchange; a redirect on the token POST; `token_type`; no `id_token`; the nonce wrong or missing; `iss`; `aud`; `azp` with several audiences and alone; `exp` missing or past; `iat` missing or future; `nbf`; `sub`; HS256 over the public key, a key dex never published, `crit` and no `kid`; the key refetch, single-flight and floored, under 8 concurrent logins; and discovery's issuer, origins and S256. **Repair round 1** added:
    - **W1 and W2** (review-r1's R1-2), on a slow key set:
      - a 1.5 s fetch with a 2 s floor: a login 1 s after the fetch ended doesn't fetch again, which a floor stamped at the start would;
      - a token one second from `exp` plus the leeway, behind a 2.2 s fetch, is refused, and the same claims are accepted when the keys are cached;
    - a failing key set gives the 503 page twice for one fetch;
    - the store's bound: unit tests for the sweep, the cap and eviction on load, and through the routes, the 503 past the cap, with stored sessions still working and a logout freeing a place;
    - the anonymous session's 10 minutes;
    - a logged-in session's lifetime unchanged after `/login` and after a refused replay;
    - QA's F1: the refusal page says whether the browser is still logged in.
    - **Repair round 2:** 20 rounds of 32 concurrent `/login`s at a cap of 4 give exactly 4 logins and 28 busy pages, never a 500. One round caught the old path about half the time; 20 caught it in 6 of 6 runs. And 40 refusals log one WARN, then one INFO with `refused=40` on recovery. **A leak test** captures every tracing event at TRACE through a whole login, a refused replay and a refused token, and finds no token, code, state, nonce, challenge or secret in the log or any page.
  - **Against real dex in CI:** `.github/scripts/web-login.py`, step 5c of `e2e.sh` (T4), after the terminal login and before serve stops. It starts `voidforge-web` on localhost:8081 and logs alice in and out over HTTP with two cookie jars (dex's and the web app's), checking the cookie, the S256 request, dex's password form, the new session id, Home's email, short name and score, the replayed and tampered refusals, logout, the second login's form, that nothing secret reaches a page or the web app's log, and a clean stop on one SIGTERM.
- Where it's recorded: the [Tech stack](Voidforge%20Technical%20Plan.md#tech-stack), `crates/voidforge-web/AGENTS.md` and the [version table](versions.md).

### D-058: The public rules read, `GET /rules`

- Date and package: 2026-10-20, P4.1r (D-056). Proposed by dev-build (`slices/41-p4-1r-rules-read/proposal-rules-read.md`). The lead approved T1 to T5 (`ruling-lead.md`); the advisor agreed A1 to A3 (`ruling-advisor.md`).
- Decision:
  - **The view** (`voidforge_api_types::rules::RulesView`): plain serde, `deny_unknown_fields`, the schemas closed. **Its sections and field names are the rules file's**, so a reader of either knows the other, and dev-design binds `phase4-ux.md` §5.7 to them. It holds:
    - `version` and `name`;
    - `planet` (slots, the ore and ingot caps);
    - `homeworld` (the start);
    - `buildings` (drill, refinery and shipyard: `cost_g`, `build_time_ms`, `demolition_time_ms` and their flows);
    - `ships` (colony ship and cargo vessel: `cost_g`, `build_time_ms`, `speed_du_per_h`, `cargo_capacity_g`);
    - `scoring` (the weights, and ore and ingots per mass).

    Units are D-045's. The core's nested `BuildCost` is flattened, as the file has it. **Kinds are struct fields, not a map.**
  - **What's in it** (the advisor's A1):
    - scoring is in, because the leaderboard means nothing without it (Game Design line 159 makes the point values public);
    - the homeworld start is in, because every player starts from it and Home can say so;
    - **worldgen is out**: it's a seed-time detail, and a radius or seed in the view would invite reverse-engineering the map.
  - **An exhaustive mapping** (T5): `voidforge_server::rules_view::view` destructures `Rules` and every spec **without `..`**, so a new kind or field doesn't compile until it's mapped; worldgen is dropped explicitly (`worldgen: _`). The server reaches the spec types through **re-exports of exactly the types the mapping names** in `voidforge-host` (QA's I1: not the whole `rules` module, so none of its constants, `RulesError` or `WorldgenSpec`); it still never depends on the core (D-055). A named type's methods come with it (`BuildCost::rate_g_per_h`); the server calls none.
  - **The source of truth, built once** (T2): `serve::start` maps the `Rules` it just verified against the universe's version (D-050) and serializes the view once into bytes held in `AppState`. The handler answers those bytes. No file is read per request, and nothing can go stale, since the rules are fixed for the process.
  - **Public** (T1, A2): no token, no `Principal`, no `Player`. **Reading the rules never joins anyone**: under D-047, an authenticated read would make "look at the costs" join the game. It's never rate limited per player. It costs no host or database work, and it's in the P5 per-IP carry (D-054, amended). The document has it without security; HEAD is 404 like every route (D-055).
  - **Caching** (T4): `Cache-Control: no-cache`, with no validator. A hash of the body would be the right validator if one is ever wanted; the version alone doesn't identify the content.
  - **name and version** (A3) identify the rules exactly. **Carried to dev-design:** when `name` is `v0-fast`, the web frame should say "fast test rules" visibly.
- Tests:
  - **Field by field, independent of the mapping** (T3, `crates/voidforge-server/tests/rules_view.rs`): for `rules/v0.toml` and `rules/v0-fast.toml`, the answer equals the file read as a plain TOML table without worldgen, key for key and value for value, with a walk that names the first differing path; and the two files' answers differ. **dev-qa's distinct-values fixture** (QA's F1) does the same for a rules text in which every number differs, since both shipped files repeat values (homeworld drills and refineries are both 1, for example), so a swap between such fields would be byte-identical.
  - **The route through the real router** (`tests/routes.rs`, database stage):
    - 200 with and without tokens, the exact view, `application/json` and `no-cache`;
    - no account and no record;
    - a contract snapshot (`rules_v0`);
    - in the per-route sweeps: 50 requests on a spent budget all 200, HEAD 404, POST 404.
  - **`serve` by effect** (`tests/serve.rs`): the real binary's `/rules` equals the rules file it was started with.
  - **The contract:** the endpoint list and the public paths (`tests/contract.rs`); `openapi.json` re-blessed.
- Where it's recorded: `crates/voidforge-api-types/src/rules.rs`, `crates/voidforge-server/src/rules_view.rs`, the [Architectural Design's endpoint table](Voidforge%20Architectural%20Design.md), and D-054's carry.

### D-059: The web's API client, and API errors as messages

- Date and package: 2026-10-20, P4.2. Proposed by dev-build (`slices/43-p4-2-api-client/proposal-api-client.md`). The lead approved T1 to T7 (`ruling-lead.md`); the advisor agreed A1 and A2; dev-design answered D1 to D3 and updated `phase4-ux.md` §6.1 and §6.2 to match.
- Decision:
  - **One typed client** (`voidforge_web::api::Api`): a method per route the web uses, returning api-types values: `me`, `my_fleets`, `planet`, `planets_near`, `leaderboard`, `command` (with the form's `Idempotency-Key`) and `rules`. Not `/openapi.json` (T1). `command` lands now, though P4.4 is its first user, so the error is proved total over the route with the most statuses (T7).
  - **The token by type:** the authenticated methods take the session's `Secret` and send it as Bearer; `rules` takes none, so a public call can't carry it. `Api`'s `Debug` shows only the base URL.
  - **One total error,** `ApiError`:
    - `Refused { code, status, retry_after }`: the contract's error body, at the status its code is sent with;
    - `Unreachable(Connect | Timeout | Other)`;
    - `UnexpectedStatus(status)`: a redirect (none is followed), a success other than 200, a status no code is sent with, or a code at a status it isn't sent with (**amended at the Phase 4 gate, D-063:** there's no per-route table; `sends()` checks a code against its own status, with the one exception below, so a 401 from `/rules` is `Refused`, not `UnexpectedStatus`) (T2: strict, so contract drift is loud). The one exception is `unknown_planet` at 404 from `GET /planets/{id}`;
    - `Undecodable { status }`: an expected status whose body isn't the contract's (an unknown code included), or a body over 4 MiB, refused without reading the rest.

    Retry-After is kept on 429 and 503 only, as whole seconds, capped at 30 (the server's maximum); a missing or malformed one is None. Nothing on the path panics.
  - **Time bounds** (T4): 10 s in all, 2 s to connect. A token signed with a new key makes the server fetch dex's keys (up to 5 s, `auth::FETCH_TIMEOUT`) before a stale view's wait (up to 1 s, D-049), so 1 s isn't the slowest legitimate call. A dead API is reported in about 2 s.
  - **Logging:** each failure once, a refusal at INFO and the rest at WARN, with the route, the status and the web span's trace ID; the API's `message` at DEBUG, never on a page (D-045). No token in any log, error or `Debug`.
  - **Messages** (`voidforge_web::messages`): `copy(code, context, fill)` is phase4-ux §6.1's sentence for every code, **matched with no wildcard arm**, so a new code doesn't compile until it has one. A page and an order differ for 429, 500 and 503 (an order's copy says whether it was sent). Codes with `{p}` or `{t}` read without the number when the page has none (D1). `for_error` adds the code (`ErrorCode::as_str`, T3) and what the page does:
    - 401 → the session ends and Home shows "Your login has expired. Log in again." (D-057, A4; kept by the advisor's A1);
    - 422 `no_free_homeworld` on a read → §4.1's page: the heading, §6.1's copy with the code ("There's no free homeworld for a new player, so your account can't join this universe. Trying again won't change that."), and Log out as the only action (the advisor's A2, replacing P4.1's sentence; dev-design's answer to QA's F2, so the page says it once);
    - 429, 500, 503 → §5.5's retry page with the API's status and its Retry-After passed on, "in N seconds" when N > 2;
    - unreachable → the retry page at 502 with §6.2's copy; an unexpected or unreadable answer → the retry page at 502 with §6.2's "answered something unexpected" and no code (D2). **After an order, both are retry-class** with the same-key Try again (D2's addition): an unreadable 200 may follow an applied order, and the same key runs it at most once (D-037);
    - any other refusal of a read → the retry page at 502 with the copy and code, since the page can't be shown.
  - **`ErrorCode::as_str`** in api-types (T3): the wire name, a non-wire addition; a test pins it to serde's name for every code.
  - **Home** (§4.1, §2): it reads the public `/rules` on every render (D3), so the expired and full-universe pages keep the fast-rules line, and logged in reads it **beside** `/players/me` (`tokio::join!`). **`/rules` has its own 2 s bound** (`RULES_TIMEOUT`, or the total when shorter), since its failure only drops a line, so a hung API holds a logged-out page 2 s and a logged-in one a single call's bound (QA's F1: it was 10 s and 20 s).
  - **HEAD is 404 on every path** (QA's I1), before the session layer or any handler: axum answers HEAD with the GET handler, which would call the API, spend the player's read and could join them, for a body nobody reads. The API answers HEAD the same way (D-055). The frame shows the short name and score, "Logged in as" and Log out; the fast-rules line when `name` is `v0-fast`, on every page logged in or out, and nothing when `/rules` fails. Home shows the score (current, with its `as_of`), the homeworld, the planet list (homeworld first, then ascending, linking to P4.3's planet pages), the "Next:" line, and the welcome note when the only planet is the homeworld.
  - **Carried:**
    - to P5's observability carry (T5): trace propagation from the web to the API, which needs a server-side per-request span and `traceparent` extraction; the web logs the trace ID with each failure meanwhile;
    - to P4.3 (A1): §5.6's "Your session had ended; you're logged in again." and `return_to` across a re-login, with the one-shot banner.
- Tests:
  - **The client by effect** (`crates/voidforge-web/tests/client.rs`, against the scripted stand-in in `tests/common`): every route decodes its view, with the token only on authenticated routes and the key and body on `POST /commands`; every code at its status is `Refused` with that code (from `me` and `command`); `unknown_planet` at 404 only from one planet; a code at another status; Retry-After on 429 and 503 only (1, 7, none, `abc`, `-3`, 99999 → 30); nothing listening (within 2 s); a timeout (and the same answer within the bound succeeding); a redirect not followed, whose target would have answered; statuses no route sends, whatever the body; bodies that aren't the contract; a body over the cap, with a declared length and chunked; no token in the log or any `Debug`.
  - **The copy table** (`tests/copy.rs`): every code's page and order copy equals `tests/fixtures/copy.json`, **extracted from `phase4-ux.md` §6.1 and §6.2**, not restated by hand; the D1 forms without a number; the code beside the copy, and none for the web's own states.
  - **Home by effect** (`tests/home.rs`, `tests/login.rs`): the player's data; the fast-rules line on, off, and dropped when `/rules` fails or is unreadable, read first and without a token; 429 and 503 with status, Retry-After, copy and code; 500 without Retry-After; an unreachable API at 502; unexpected answers at 502 without a code; a read's other refusal with its code; the 401 ending the session; the full universe's page.
  - **End to end** (`.github/scripts/web-login.py`, e2e step 5c): Home's score and homeworld from the real `serve`; then the web app started against a closed port shows the retry page at 502, logged in, with no trace.
  - **QA in a browser** (T6): 429 at low flags, an unreachable API (a stopped `serve`), and a real 401 from a token another dex signed or a tampered session; 503 `unavailable` stays stand-in-only.
  - **Round 1** (QA's F1, F2, I1, I2): a hung API holds Home for one bound (`tests/home.rs`: logged out within `RULES_TIMEOUT` plus 1 s at the standard bounds; logged in under 1.6 s at a 1 s total, where one after the other takes 2 s); HEAD on every path is 404 with no API call and no session; the full-universe page says it once. **The three log-capture tests are in `tests/logs.rs`**, with one global subscriber and a turn each, so they hold under plain `cargo test` as well as nextest (I2): per-thread subscribers lost events to tracing's process-wide callsite cache.
- Where it's recorded: `crates/voidforge-web/src/api.rs`, `src/messages.rs`, `src/pages.rs`, `crates/voidforge-web/AGENTS.md`, `crates/voidforge-api-types/src/error.rs`, and the mission SPEC's P5 carry.

### D-060: The game's pages, one formatting module, and concurrent reads

- Date and package: 2026-10-21, P4.3. Proposed by dev-build (`slices/44-p4-3-pages/proposal-pages.md`). The lead approved T1 to T7 (`ruling-lead.md`) and the renewed-session banner D-059 carried here; dev-design answered D1 to D3 and the build's E1 to E9, recorded in `phase4-ux.md` §3 and §4.6.
- Decision:
  - **The pages** (`voidforge_web::pages`): Planet `/planets/{id}` (§4.2), Fleets `/fleets` (§4.3), Universe `/universe` (§4.4) and Leaderboard `/leaderboard` (§4.5), with §2's navigation (Home · Fleets · Universe · Leaderboard on every logged-in page, the current one as plain text; all four links on a planet page; none logged out or on the full-universe page: D3) and §2's freshness line with Refresh, the earliest `valid_until` across the views a page shows (Planet and Universe keep "unless another player's fleet arrives" when nothing is scheduled too: R2). Any other path is §6.2's Not found, with no call. Home gains the navigation and §4.1's `You're logged out.` after a logout, which now returns to `/?logged_out` (E9: the line shows only logged out).
  - **One formatting module** (`voidforge_web::format`): every value a page shows goes through it, on integers only. Mass rounds down to 0.1 t (`< 0.1 t` above 0); rates toward zero, signed, with `0 t/h` only for exactly 0 (E3); distances, positions and speeds toward zero; times shown to the second, **a time after `as_of` rounded up and `as_of` or an earlier time cut, with "in N" the difference of the two times as shown**, so a countdown always agrees with the clocks beside it (dev-design's design review R1), against the view's `as_of`, never the web's clock, and absent at or before `as_of`; durations in their two largest units, the smaller cut. Shown negatives use `−` (U+2212); form values use the ASCII `-`, exact to the distance unit, and the web's number check accepts both (D1). Times are read by our own parser for api-types' fixed RFC 3339 shape (T3), not a date crate. `thousands`, `clock` and `short_name` move here from `pages.rs`.
  - **One shared start, concurrent reads** (T1, `routes.rs`): every logged-in page checks the login, then makes all its reads at once (`tokio::join!`): the public `/rules` (only its line drops on failure), `/players/me` (the read that joins, D-047) and the page's own. A hung API holds a page for one bound. The Universe's centre is the one read that can't go beside them: `?around=` reads the planet beside `/players/me`, the default needs `/players/me` first for the homeworld, and an explicit `?x=&y=&z=&radius=` searches at once. **Amended at the Phase 4 gate (D-063; R2-G2, R1-G4):** the explicit search now really starts beside `/players/me` and `/rules` (it waited for them). A hung API fails at the first bound, since `/players/me` decides first; a slow but answering API holds a page for the sum of its sequential reads, so the bound per page is: Home, Planet, Fleets, Leaderboard, the confirm pages and the explicit Universe search **one**; the Universe's `?around=` **two** (the centre beside `/players/me`, then the search); the default Universe **three** (`/players/me`, the homeworld, the search); `POST /act` the command, plus `/rules` (2 s) on a retry page or `/players/me/fleets` after an unload: **two**. There's no overall per-request timeout: it would cut legitimate slow key fetches, which have their own 10 s bound. The first failing read decides the page, `/players/me` first, through D-059's messages.
  - **Refused before any game call** (T5; the public `/rules` is still read, so the frame keeps its fast-rules line: R3): a planet path that isn't digits within u64 is §4.2's `No such planet` at 400 with `That isn't a planet number. Planet numbers look like 12. (invalid_query)` (E8); a Universe search the web can't convert exactly is the page at 400 with §6.3's copy and the form as typed. `unknown_planet` is `No such planet` at 404 with §6.1's copy. `invalid_query` from a checked search means too many planets (§4.4), at 400 with the form kept. The leaderboard's 503 `unavailable` reads `The leaderboard isn't ready yet.` as the retry page.
  - **No form controls and no placeholders** (T2, D2): P4.4 adds the forms. P4.3 keeps what informs: the links (`Look around this planet`, `Manage on the Fleets page`) and §4.3's lines that say why an action isn't offered. The Universe's search is a GET form, a read.
  - **Edge states** (§4.6, E1 to E7): `operational` for a building with no flow, and `idle: no ships building` for an operational Shipyard that no build names, whatever its status (QA's F1: the server reports it `halted`, D-025, which §3's copy would read as a shortage of ingots); a construction's or build's status after its progress only when not running; the logged-out Home at a page's URL with Log in returning there (no automatic redirect, so a stray link makes no session); `You're not on the board yet; it's rebuilt every minute.`; `Cargo: none (… capacity)`; `No ships building.` for an idle Shipyard.
  - **D-049 on the page:** a planet's storage, buildings and Shipyard queues show to anyone (public); "Your ships here" lists only the viewer's ships (the server sends only those, and the page keeps to them regardless); other players' fleets are never in a view.
  - **The one-shot banner** (§5.6, carried by D-059; the lead's ruling): when the web ends an expired login, it marks the fresh anonymous session (none if the store is full: the line is a courtesy); the callback turns the mark into a one-shot notice in the logged-in session, and the next page shows `Your session had ended; you're logged in again.` once and removes it, keeping the login's lifetime. Nothing in a URL can ask for it. P4.4's banners reuse the frame's slot.
  - **insta as a web dev-dependency** (T4), already pinned in the workspace; it adds no workspace edge, so the guardrail fixtures are unchanged.
- Tests:
  - **The formatting table** (`src/format.rs`): each row at its boundaries: 0, 1 g, 99,999 g, 100,000 g, negatives, `i64::MIN` and `MAX`; times at, 1 ms after and 999 ms after `as_of`, and before it; the parser at month ends, leap days (2000, 1900, 2024), the epoch and year 0 and 9999; durations at every unit's edge; D1's shown and field forms reading back exactly; the flow copy table.
  - **The pages by effect** (`tests/pages.rs`, against the stand-in): the server's own route snapshots (a homeworld, a fleet in transit) and hand-made fixtures (every building and build state, someone else's planet with the viewer's ship on its roster, an empty unowned planet, a stale view, fleets in every state, the universe default, around a planet and explicit, ties on the leaderboard). **Beside every HTML snapshot, by-effect assertions:** the reads each page makes (and that `/rules` carries no token), the status per error, no form control but Log out, the order of fleets and planets, the navigation. A page's four reads take one read's time, not four; the Universe's `around` read goes beside `/players/me`. Every refusal before a call makes none. The banner shows once and never again, a normal login and a URL can't show it, and the session keeps its login's lifetime.
  - **End to end** (`.github/scripts/web-login.py`, e2e step 5c): after the bots play, alice's homeworld page (her storage, Drill and Refinery), Fleets, the Universe centred on her homeworld with its neighbours, and the Leaderboard each answer 200 from the real `serve`; a bad planet number is 400; the logout says so.
- Where it's recorded: `crates/voidforge-web/src/format.rs`, `src/pages.rs`, `src/routes.rs`, `src/session.rs`, `crates/voidforge-web/AGENTS.md`, `phase4-ux.md` §3 and §4.6, `docs/versions.md`.

### D-061: The command forms, the session's form keys, and the confirm pages

- Date and package: 2026-10-21, P4.4. Proposed by dev-build (`slices/45-p4-4-command-forms/proposal-forms.md`). The lead approved T1 to T8 and, in round 1, T9 and review-r2's two session rulings (`ruling-lead.md`); dev-design answered D1 to D3 before the build, U1 to U9 during it, and the round-1 copy, recorded in `phase4-ux.md` §5.3 to §5.5 and §6.4.
- Decision:
  - **One target for every form** (T4): `POST /act`. Every form carries `action` (the API's command `type`), `key` and `return_to`, beside the command's fields: IDs as hidden fields, types and missions as radios with none preselected, Assemble's ships as repeated `ship` checkboxes, cargo typed in tonnes and converted exactly to grams (up to six decimals, never through a float; blank is 0, D3). A form also carries the names its success banner reads (a building's type, a fleet's origin or planet): the 200 carries only the command's own events (D-045), and a tampered name changes only what the player reads (§5.3). The body is read as raw urlencoded text, so every refusal is the web's own page, never an extractor's.
  - **The order of checks, before any call:** the login (none: the logged-out Home with `You're not logged in, so that order wasn't sent. …`, U1; expired: the logged-out Home with D-057's carried line, worded `Your login expired, so that order wasn't sent. Log in again, then submit it again.` (U9; only P4.4 used it), the session ended and Log in returning to the page); then the **form key**; then the web's own input checks (§6.3, shown without `Not done:`, U7; a form the web can't read: `That form couldn't be read, so nothing was sent. …`, U2). Then exactly one `POST /commands` with the key as `Idempotency-Key`. The web never retries on its own.
  - **Form keys, issued and checked by the web** (phase4-ux-ruling-lead Q3): one fresh key per rendered page, shared by its forms (T1), 16 bytes from `aws_lc_rs::rand::fill` as base64url (22 characters; T2: the CSPRNG the login already uses, so **no new dependency**: Q3's `getrandom` entry, versions row and deny change aren't needed). The session keeps the last **64** (T3; about 3 KB a session, so the 50,000-session cap bounds them near 150 MB), dropping the oldest; each is marked **answered** only for an outcome the host recorded, a 200 or a 422 (dev-design's note 2). A key this session didn't issue (an evicted one, another session's, a forger's) is §6.3's `That form has expired. …` with no call: with SameSite=Lax (D-057), that's the CSRF check. An answered key is still sent (T7): D-037's replay is the source of truth, and the banner adds §5.2's `This form was already submitted; this is its result. Nothing was done twice.` after the outcome (D2). Keys live in the session, so a new login drops them.
  - **Outcomes** (§5.1): a 200 is a 303 to `return_to` (Fleets after Assemble and Send) with `Done: …` from the form's own fields and one line per event in the answer (§6.4); a refusal is a 303 back with `Not done: {copy} ({code})`, and the page re-renders with a new key; 429, 503, 500, unreachable and unexpected answers are §5.5's retry page at the API's status (502 for the last two), whose **Try again** re-posts the identical fields and key, with a back link labelled from `return_to`'s path (D1); a 401 ends the session, marks the fresh one, and sends the browser to the login returning to the page, whose banner says `Your session ended, so that order wasn't sent. Submit it again.` (T5). Nothing on the expired or 401 path calls the API or re-sends after the login.
  - **No banner line rests on an event** (round 1: QA's F1, dev-design's point 6, the lead's audit). D-028: a command emits no event of its own, and the events in a 200 come from the re-solve, possibly another fleet's arrival. The build's one dependence was the unload's line, which took the answer's first `cargo_unloaded` (an event the core's Trigger unload never emits, `command/fleet.rs:231`; and one that could have been another fleet's). Audit: every other first line comes from the form's fields; events only add their own lines. **Unload (T9):** the form carries the cargo its page showed (`aboard_ore_g`, `aboard_ingots_g`, display fields like the names), and after the 200 the web reads `/players/me/fleets` (D-055's read-your-writes): what moved is shown minus now aboard. All moved: `Done: unloaded {ore} of ore and {ingots} of ingots into Planet #p.`; part: the same plus `{left} stays aboard: the storage is full.`; none (something shown, exactly that still aboard): `Done, but nothing was unloaded: …`; the read failed, the fleet is gone from it, more is aboard than shown, or nothing was shown: `Done: Fleet #f unloaded what fit into Planet #p's storage.` A zero resource is left out of each list. A replayed key (answered before) makes no read and gets the neutral line with "already submitted": its answer is the first unload's, which the fleet's cargo now can't describe (review-r2's delta on 241e42a). The conflict's banner gets no "already submitted" line (QA's F2: it would contradict the copy).
  - **A logout is final; a login starts clean** (round 1, review-r2's HIGH and MEDIUM). The bounded store's `save` updates a stored session and never recreates one: tower-sessions creates every new id through `create` (a new session, after `flush`, after `cycle_id`), so a save for a missing id is a request that loaded the session before a logout, a login's new id or its expiry, and writing it back logged the old cookie in again. This was already open before P4.4 (P4.1's `/login` and P4.3's banner take also write a session they loaded), so it amends D-057 and D-060 too. The callback clears the session's data after `cycle_id` (which keeps it) and carries over only the one-shot banner, so a new login starts with no form keys or login attempts. Review-r2's two probes are regression tests (`tests/session_races.rs`).
  - **The banner** (D-060's slot): the session's one-shot notice is now a `Banner` value (a line, an optional code, the lines after it), set only by the web (a submit, or a renewing login's callback) and taken by the next page; nothing in a URL sets it.
  - **The confirm pages** (§5.4, T4): `GET /planets/{p}/cancel-construction/{b}`, `/planets/{p}/demolish/{b}`, `/planets/{p}/cancel-build/{n}` and `/fleets/{f}/turn-back` read what they state (the planet with `/rules` and `/players/me`; the fleets for Turn back's time flown, `as_of − departed_at` from the two times as shown), issue their own key, and render the question, the consequence line, the real form and `Keep it` (Turn back: `Keep flying`, U3). The links to them carry no key. Something gone or changed since shows its code's copy and a back link, with no form (U4). A path that isn't numbers is §6.2's Not found with no call.
  - **The forms on the pages** (§4.2, §4.3, §5.3, §5.7): the Buildings Action column and the Shipyard rows' `Cancel…` (links to the confirm pages), Build (disabled with its line when every slot is taken), Queue per operational Shipyard, Your ships here (cargo fields only on your planet), Send a fleet here; on Fleets, Send (pre-filled by `?target=`), Unload cargo, Disband and `Turn back…`. The cost, time and capacity lines come from the `/rules` each page already reads (`format::per_hour` restates cost ÷ build time), and drop when it fails.
  - **Known limit, after round 1:** the store loads and saves a whole session per request, so two requests on one *live* session at the same moment can still overwrite each other's change (a key issued by one tab's render, an answered mark, a banner). The effect is an honest `That form has expired.`, a missing "already submitted" line or a lost banner; nothing is sent twice, and no write can bring back a session that was logged out, replaced at login or expired.
- Tests:
  - **Router tests** (`tests/forms.rs`, against the stand-in): every action's exact `POST /commands` body, key and Location, and its banner (one-shot); each outcome class (200 with events, a 422 game code, `idempotency_key_conflict`, 400, 401, 429 with Retry-After, 503 `busy` and `unavailable`, 500, unreachable, unexpected), with the retry page's re-posted fields and key; the key lifecycle (unissued, missing and cross-session keys refused with no call; answered marked only on 200 and 422; the same-key retry; a new key after a refusal; Back then the same form, and Back then a different one; the 65th render dropping the first; no two renders sharing a key); every §6.3 check with no call; `return_to` refused for every non-local shape; the confirm pages' lines, keys, reads, gone states and bad paths; the expired and 401 paths making no call and never re-sending.
  - **The pages** (`tests/pages.rs`): `forms_are` replaces P4.3's `no_controls`, asserting each page's forms in order, one key, `return_to`, and no key in any link; snapshots redact the key.
  - **Units:** the form parser and every success and event line (`src/forms.rs`), the key store (`src/session.rs`), `parse_tonnes` and `per_hour` (`src/format.rs`).
  - **End to end** (`web-login.py`, e2e step 5c): the MVP loop through the web's forms on v0-fast, paced under D-054 and each step checked against the API's JSON with alice's own token: build a Shipyard (a double submit says "already submitted" and a forged key is "expired", and neither builds twice), queue both ships, assemble with 1 t of ingots, colonize an unowned neighbour, disband there, assemble with 0.5 t and Transport it home.
- Where it's recorded: `crates/voidforge-web/src/forms.rs`, `src/routes.rs`, `src/pages.rs`, `src/session.rs`, `src/format.rs`, `crates/voidforge-web/AGENTS.md`, `phase4-ux.md` §5.
- Corrected on 2026-10-24 (slice 52, the P4.4 follow-up), from dev-design's review of P4.4's rendered forms (findings 1 and 2), with `phase4-ux.md` §5.5 and §4.3 corrected to match:
  - **The retry page's heading and title say whether the order could have run.** Before, both always said `Not sent yet`, even where the body says the order "may or may not have gone through". At the Phase 4 gate (capture 27) the order had applied. A player who trusted the heading and used a fresh form (a new key) could run it twice. Now `messages::order_retry_heading` gives:
    - `Not sent yet` for a 429 or 503 refusal (`rate_limited`, `busy`, `unavailable`), which never reaches the host;
    - `Not confirmed yet` for a 500, an unreachable API, or an unexpected status or body.
    It judges by the code's own status, as the kind is (R1-G3). A unit test checks every retry-class code's heading against its own copy ("wasn't sent" or "may or may not"). The router tests check each outcome's h1 and title. The body, Try again and the back link are unchanged.
  - **Fleets carries the mission hint under each fleet's Send form,** word for word the planet page's (`pages::MISSION_HINT`, shared).

### D-062: The smoke test is the e2e job's web walk, by name

- Date and package: 2026-10-21, P4.5. Proposed by dev-build (`slices/46-p4-5-smoke-tests/proposal-smoke.md`); the lead approved T1, T3 and T4 as recommended and amended T2 (`ruling-lead.md`).
- Decision:
  - **The smoke test exists already and stays one walk** (T1): `web-login.py`, run by `e2e.sh` against the compose stack's Postgres (its own `voidforge_e2e_<run>` database) and dex with the CI config, on `rules/v0-fast.toml`. alice logs in through dex's form with a cookie jar, the pages render from the live game, and step 5c plays the MVP loop through voidforge-web's forms (build a Shipyard, queue a Colony Ship and a Cargo Vessel, assemble with 1 t of ingots, colonize an unowned neighbour, disband, assemble 0.5 t at the colony, Transport home), each step checked against the API's JSON with alice's own token (D-061). **`just smoke`** runs `e2e.sh --smoke`: the same script with the bots' scenario and the terminal login skipped, the walk unchanged. CI is unchanged: the required `e2e` job runs the whole script, the smoke walk included. There's no second copy.
  - **The walk must have run** (the lead's addition): it prints `ok: the smoke walk took N s` only once steps 1 to 9 (login, pages, the forms' MVP loop, replay, logout) have all passed (the secrets check and the unreachable restart follow it), and `e2e.sh` fails any run, smoke or whole, whose walk log lacks that line, so a run that skipped or cut short the walk can't pass. The script removes any earlier `web-login.log` from its log directory first, so a reused `E2E_LOG_DIR` can't satisfy the check with an old run's line (QA's F1 on dfa9796).
  - **A failed step names itself, its request and what it expected** (T3): a form step prints `POST /act` with the fields it sent (the key as `[key]`), the status, the Location and the banner it got; every API read goes through one helper that names the method and path on any failure (`GET /planets/27 answered 404: …`); a step that can't go on ends the walk as a recorded failure naming its request, never as a bare exception, and the checks after the walk still run. Assemble and Send must land on Fleets (§5.3), checked by Location, since the one-shot banner would show on any page.
  - **"Within minutes" is a stated reading, not a threshold** (T2, amended): measured on PR #54's head (81980ed) in CI, the e2e job took **4 min 57 s**, its scenario step 240 s; locally the web step took about 108 s after the bots' 119 s, and `just smoke` takes about **1.5 min** (91 s, the walk itself 64 s, with a fresh alice). The row's "within minutes" is read as single-digit minutes for the e2e job; the measurements are recorded here rather than a margin to defend.
  - **The ruleset requires e2e**: `main: required CI checks` (25258005) names lint, supply-chain, test, determinism, database and e2e (read 2026-10-21). The workflow's header comment that said e2e was "must-pass by team discipline until the ruleset names it" was stale and now says so.
- Tests: the smoke mutation table (`slices/46-p4-5-smoke-tests/proof/smoke-mutate.py`): each planted break in the web app (a form posting the wrong action, cargo in kilograms, a mission or target ignored, Assemble landing on the planet, no key check, no "already submitted", the Universe not saying "unowned", Disband sending an unload, a building type refused, no session cycle at login), in the walk's own messages (an API read naming its path), and in `e2e.sh` (`--smoke` skipping the walk) must fail `e2e.sh --smoke` **with the words of its step**.
- **Running it locally (amended at the Phase 4 gate, D-063; R1's N5):** the stack's dex runs the local config, which has no password grant, and is owner state. Lead with a throwaway dex on its own port running `deploy/dex/config.ci.yaml` (its issuer changed to that port), and `E2E_ISSUER=http://localhost:<port>/dex just smoke`; `DEX_CONFIG=config.ci.yaml just up` only when the stack's dex is yours to reconfigure. `e2e.sh`'s refusal says so in that order. **Amended by D-071:** a dex can't run alone any more, since it needs a Postgres beside it, so the throwaway dex is a second stack of your own ([deploy/README.md](../deploy/README.md#a-second-stack-of-your-own)).
- Where it's recorded: `.github/scripts/e2e.sh`, `.github/scripts/web-login.py`, `justfile`, `.github/workflows/ci.yml` (the header comment), `AGENTS.md`, `crates/voidforge-web/AGENTS.md`.

### D-063: Phase 4 gate repair

- Date and package: 2026-10-21, the Phase 4 gate on fe06b61. The verdicts are `missions/voidforge-mvp/phase4-qa.md` (PASS), `phase4-r1.md` (one bounded repair: two MEDIUMs, LOWs and notes) and `phase4-r2.md` (REQUIRES REPAIR: one HIGH, one MEDIUM). The lead's brief is `phase4-gate-repair.md`; the proposal and its rulings (T1 to T4, all as recommended) are `slices/47-phase4-gate-repair/`.
- Decision:
  - **The web walk talks only to the web it started** (R2-G1, R1-G2; HIGH, owner safety). `web-login.py`'s `start_web`, used by both startups (the walk and the unreachable restart): before spawning, it connects to 127.0.0.1, ::1 and whatever else `localhost` resolves to on WEB's port, and refuses (exit 2) if anything accepts: `something already listens on localhost:8081 (…); the walk won't use another app`. It sends that app nothing and never stops or replaces it. Then it is ready only on the child's own receipt: voidforge-web's stdout line `voidforge-web: serving on http://127.0.0.1:8081`, printed after a successful bind, read from the child's own pipe while it's alive. No request is sent before it. A child that loses the port between the check and its bind fails its bind, exits, and is refused with its log's tail, so both halves are needed: the check alone misses that window, and the receipt alone misses an app on `::1` (the child binds 127.0.0.1, but `localhost` may resolve to ::1 first). The child's stdout still goes to its log, beside its stderr. **R2's delta on 96f71b7:** an app that binds `[::1]:8081` after the pre-check still got the walk's `localhost` requests, the child's receipt being genuine on 127.0.0.1. So the walk's HTTP client is pinned too: every request to `localhost` on WEB's port connects to 127.0.0.1, the address the child bound and its receipt names, through one handler used by every Browser and by bare `urlopen` (installed as the default opener). Redirects aren't followed, so each hop, dex's absolute callback URL included, is pinned on its own. The URL stays `localhost`, so the Host header, the cookies and dex's exact redirect are unchanged. Of the ruling's two options this keeps the web binary as it is (one bind address).
  - **Universe's explicit search is one bound** (R2-G2). With explicit coordinates, `/planets?near` starts in the first `tokio::join!`, beside `/rules` and `/players/me`; `/players/me`'s failure still decides the page first. `?around=` and the default keep their real dependency. D-060's per-page bounds are stated there (R1-G4, T2: no overall per-request timeout).
  - **A stale cookie past the cap is the busy page** (R1-G1). `/login` reads the session before deciding whether it's new: tower-sessions-core 0.15's `Session::id()` is the cookie's id until the record is loaded, and the load drops an id the store doesn't hold. Decided before it, an expired or forged cookie skipped the room check and the explicit save, and past the cap the layer's save was a bare 500 with an ERROR per request. Now it's 503 with the busy copy, logged through `refused()`, as for a cookieless request (D-057 round 2).
  - **The callback saves its new id itself** (R1's first inferred race, T4): `cycle_id` deletes the old record and the new id is created at the save; a session that takes the freed place in between left the layer's save to fail with a bare 500. The callback now saves explicitly, after setting the login's expiry, and answers the busy page if the store refuses, as `/login` does. The old session is gone either way: the browser is logged out and can log in again. The test reaches that exact moment through a doc-hidden `BoundedStore::after_delete` hook, never set by the app.
  - **A message's kind follows its code's status** (R1-G3): 401 ends the login, 429, 500 and 503 are the retry page, `no_free_homeworld` on a page is the full-universe page, anything else a banner. A new code at a retry status can no longer become a "Not done:" banner with a fresh key.
  - **The e2e leftover sweep** (R1's third inferred race, T4): `kill -0` fails with EPERM for another user's live process, which the sweep read as dead and tried to drop (without FORCE, so only a live connection stopped it). It uses `ps -p`, which sees every user's processes.
  - **Not taken** (T4): R1's second inferred race, a late response re-setting a dead session id. It's harmless by D-061's store rule: the id stays dead in the store (a save never recreates), so the next request with that cookie is anonymous.
  - **Carried, not taken here:** R1's N1 (same-site `POST /logout`), N2 (frame protection) and N3 (the web's https and TLS feature) go to the mission SPEC's "With deployment, after Phase 5" home, recorded by the lead, with G5's other deployment and telemetry carries (`deploy/verify_trace.py`'s web entry included, to P5.1).
  - **Records** (G6's repository part, G7, N4, N5): D-045's path count (eight, D-058); D-057's crate count checked; D-059's "on that route"; D-060's bounds; D-062's local run; the Technical Plan's session store, test tools and form keys; the web AGENTS.md's scraper line and its URL wording (dex's authorization URL carries state and nonce by design); api-types' "six endpoints"; the server's unlimited routes.
- Tests:
  - `.github/scripts/test-web-login-ready.py` (T1), run by `just lint` and CI's lint job: a stand-in child that delays its bind, as the issuer's discovery does, against R2's repro (another app on 127.0.0.1; on ::1 only), the port taken after the check, a receipt naming another address, a child that exits first, and the real path, and R2's delta (an app on ::1 after the check: a Browser's request, an absolute callback URL and a bare `urlopen` must each reach the walk's own child). **Each case requires the other app to have received zero requests.**
  - `an_explicit_search_starts_beside_players_me` (by arrival order: the search reaches the API before `/players/me` has answered, then under 1.1 s with each read 600 ms) and `an_explicit_search_still_lets_players_me_decide_first`; `past_the_cap_a_stale_cookie_is_the_busy_page_not_a_500`; `a_place_taken_during_the_callback_s_new_id_is_the_busy_page`; `every_code_s_kind_follows_its_status`.
- Where it's recorded: `.github/scripts/{web-login.py, test-web-login-ready.py, e2e.sh}`, `justfile`, `.github/workflows/ci.yml`, `crates/voidforge-web/src/{routes.rs, messages.rs, store.rs, api.rs}` and its AGENTS.md, the api-types and server AGENTS.md, the Technical Plan.

### D-064: Telemetry: a command's trace, the host's metrics, and trace context across HTTP

- Date and package: 2026-10-22, P5.1. Proposed by dev-build (`slices/48-p5-1-telemetry/proposal-telemetry.md`). The lead ruled T1 to T5 (`ruling-lead.md`); the advisor ruled A1 and A2.
- Decision:
  - **One command's trace** (M1). The server's `api.request` span (method, the route as declared, never the path or its query, and the status) is the parent of `host.inbox`, open from the submit until the host takes the command (the inbox wait), and of `host.command` (`command.type`, `player_id`, `seq`, `outcome`: accepted, a rejection's code, replayed or key_conflict). `host.step` and `host.append` are the command's children. The `Submission` carries the submitter's span across the inbox.
    - **A turn's one append** shows in every command's trace (T1): one `host.append` per command, all open around the single write, each with `batch.size`. `host.turn` stays a root, linked to the commands it carried. A time-only step is `host.advance`, and a snapshot is `host.snapshot` with its `seq` and state hash.
    - **No secret is an attribute:** no token, no idempotency key, whole or in part, and no query string.
    - **Round 1:**
      - spans carry no `code.*` location attributes: a dependency's span would carry the build host's absolute path, the user's home directory in it (QA's N1);
      - `player_id` is the API's UUID form (`Uuid::from_u128(..).hyphenated()`), so a trace can be found from an API response (QA's N2);
      - QA's N3, the pre-append key lookup with no span of its own, goes to P5.3's load measurement (D-037).
  - **The host's five metrics** (M2), over OTLP every 10 s, measured in the host (the shell, never the core), listed in `crates/voidforge-host/src/instruments.rs`:
    - `voidforge.host.inbox.depth` (gauge, commands);
    - `voidforge.host.event.lag` (gauge, game-time ms: now minus the oldest queue entry once it's due);
    - `voidforge.host.step.duration` (histogram, s, `kind` = command or advance);
    - `voidforge.host.append.duration` (histogram, s);
    - both histograms on second-scale buckets, 0.1 ms to 10 s (**round 1, QA's F1:** the SDK's default boundaries are millisecond-scale, so every sample fell below 5 and every p99 read 4.95 s);
    - `voidforge.host.snapshot.age` (gauge, game-time s since the newest snapshot's game time).

    Event lag and snapshot age are game time, the host's clock (A2): wall time in the MVP, since the game clock never pauses. **Carry:** if pausing game time during maintenance (Game Design, post-MVP) ever lands, revisit both. The gauges are read against the host's clock on the exporter's schedule, so a stuck host shows a growing lag. With no endpoint every instrument is a no-op.
  - **Trace context across HTTP** (M3; P4.2 T5's carry): `voidforge_telemetry::traceparent` puts the current span in an outgoing request's `traceparent` (the web's API client and the bots' client), and the API's `api.request` joins the caller's trace through `set_remote_parent`. **It reads only `traceparent`**, never `tracestate` or baggage (T3): an outside caller can choose which trace a request joins and nothing else. This needs no new dependency: the helpers carry the header as a string, so `opentelemetry-http` (T5) isn't added.
  - **`just trace-check` per binary** (M4; D-052's drift): each binary has a hidden `telemetry-check` (a subcommand; the web's `--telemetry-check` flag, since it has no subcommands). It records one `telemetry_check` span, prints `trace_id=<hex>` **on stdout** and exits, reading no other setting. `deploy/verify_trace.py` runs it for all four binaries, the web included, and restores the offline and unreachable cases (the latter now exit 5, the bots' telemetry code). It stays out of CI, which has no collector; CI runs the in-memory tests instead.
  - **The leaderboard's "still failing"** (M5; P3.5 QA's I3): after the first failure's ERROR, a WARN with the count at most once a minute while it keeps failing, and the counter `voidforge.leaderboard.failures`.
  - **QA's N3 at the Phase 4 gate** (M6, T4), settled by effect first (`tests/logs.rs`):
    - a stale cookie at the cap logs no ERROR: QA's lines were tower-sessions' "possibly suspicious" WARN and our own WARN;
    - the ERROR comes from `Session::save`'s `#[instrument(err)]` wherever we save and handle the refusal ourselves (the login and callback races, D-063).
    - The web drops exactly that event (target `tower_sessions_core`, level ERROR, "the session store is full"), through `voidforge_telemetry::Quiet`; every other tower-sessions error still logs, and our rate-limited WARN reports the refusal. A `tracing` filter can drop an event but not change its level, so this is the ruling's "suppress only that error's event".
  - **Telemetry off, or the collector down** (M7):
    - off, nothing is exported and nothing waits;
    - down, spans queue in a bounded batch (dropped when full) and both exporters run on their own threads, so recording never waits (10,000 spans against a collector that never answers: 83 ms).
    - Shutdown runs the span and metric exporters side by side, with a 1 s shutdown after a failed span flush: a collector that doesn't answer costs about 6 s at exit, where traces alone took about 10 s before.
    - **Amends D-016/D-017's exit rule (T2, widened by T6):** undelivered telemetry at exit is a loud stderr ERROR and **never changes an exit code**, in any binary. The code keeps reporting the command: seeded, a scenario passed, a golden verified, and for `serve` D-050's stop (0 only with the final snapshot at the log head). The one exception is `telemetry-check`, whose job is delivery: it exits 5 (the web's, 1). T6 came from the collector-down e2e run: `seed` seeded the universe and then exited 5 on telemetry alone, failing the run.
  - **Grafana shows it in Explore** (A1): Tempo for traces, Prometheus for metrics, with the queries in `deploy/README.md`. No dashboard is provisioned, and the running otel-lgtm is not changed (Tom's boundary).
  - **Dependencies (T5, measured):** the `metrics` feature on opentelemetry, opentelemetry_sdk and opentelemetry-otlp, `testing` on opentelemetry_sdk behind telemetry's own dev-only `testing` feature, and axum's `matched-path`. **Cargo.lock gains no crate**, and cargo-deny passes unchanged. The host now depends on telemetry, as the Technical Plan's layering always allowed; a guardrail fixture that planted telemetry → host (now a cycle) plants telemetry → store instead.
- Tests:
  - `voidforge-telemetry`: metrics delivered to `/v1/metrics`; a traceparent round trip, with only `traceparent` read; the filter dropping only the named event; a hung collector never slowing recording, with a bounded shutdown.
  - host `tests/trace.rs` (the tree, the attributes, no key, the turn's link, a shared append's `batch.size`, a replay with no step or append) and `tests/metrics.rs` (each metric moving: depth 2 while held, lag exactly 5,000 ms, snapshot age, both step kinds, the append).
  - server `tests/trace.rs` (a caller's traceparent joined, tracestate and baggage ignored, the route without the path, a malformed header a root).
  - web `tests/trace.rs` (a page's reads carry its trace) and `tests/logs.rs` (N3).
  - The leaderboard's reminder cadence.
  - All in memory through telemetry's `testing` capture, so CI needs no collector.
  - **By effect on the stack** (`slices/48-p5-1-telemetry/proof/`):
    - `just e2e` exporting to otel-lgtm; `query_trace.py` finds a web form's trace in Tempo through Grafana: `web.act` (voidforge-web) → `api.request POST /commands` → `host.inbox` and `host.command` (queue_ship, seq 30, accepted) → `host.step` and `host.append`, with no token or key. There is a screenshot of it in Explore.
    - All five metrics in Prometheus. Depth and lag are 0 in a healthy game, so `backlog.sh` holds the log table's lock for 25 s on a scratch database: depth reached 9 and lag 16,637 game-time ms, then both returned to 0.
    - `just e2e` and `just smoke` pass with the collector down; `just trace-check` passes for all four binaries.
- Where it's recorded: `crates/voidforge-telemetry/src/{lib.rs, testing.rs}` and its AGENTS.md, `crates/voidforge-host/src/{lib.rs, instruments.rs}` and its AGENTS.md, `crates/voidforge-server/src/{api/mod.rs, leaderboard.rs, main.rs}`, `crates/voidforge-web/src/{api.rs, main.rs, store.rs, config.rs}`, `crates/voidforge-bots/src/{client.rs, main.rs}`, `crates/voidforge-replay/src/main.rs`, `deploy/verify_trace.py`, `deploy/README.md`, `docs/versions.md`.

### D-065: Container images, serve as PID 1, and the watched lock

- Date and package: 2026-10-22, P5.2. Proposed by dev-build (`slices/49-p5-2-images/proposal-images.md`). The lead ruled T1 to T6 with notes and revised T6 to cargo-chef after the measurement below; an identity proof for the walk, ruled and built, was withdrawn by Tom (below; `ruling-lead.md`); the advisor ruled A1, with the condition that CI brings both images up under compose, and A2 (`ruling-advisor.md`).
- Decision:
  - **The images** (`dockerfiles/Dockerfile`): one build stage compiles `voidforge-server` and `voidforge-web` once, after a **cargo-chef** dependency layer (Technical Plan, Tech stack: images). The final targets `server` and `web` copy only their binary (and the server's `rules/`) onto distroless cc (Debian 13, glibc), running as `nonroot`, 65532:65532: no shell, no package manager, no compiler, no sources. Every base is pinned by its multi-platform digest. The entrypoint is in exec form, so the binary is PID 1 and gets `docker stop`'s SIGTERM itself (D-050 I5). Measured: 17.3 MB and 15.1 MB. **The size bound** (`check-images.py --built`: at most 64 MB each) counts the bytes of the image's own files, the regular files in `docker export` of a created, never started container, not Docker's `.Size`: that depends on the image store (overlay2 reports the unpacked layers; the containerd store adds the compressed ones, 68.1 MB against 46.6 MB for the same server image), so `just images` failed locally at the Phase 5 gate (QA-1). The files are the same on either store; on overlay2 the two numbers agree. The check prints both, and removes its container on every path.
    - **Not cache mounts** (T6, revised): the local Docker CLI has no buildx, so `docker build` and `docker compose build` use the legacy builder, which refuses `RUN --mount` (measured). cargo-chef's layer caches under both builders. Installing buildx would be a change to Tom's machine; it's listed as optional for him.
    - **glibc, not musl** (A2): aws-lc-sys builds in the glibc build stage with the base's C compiler. reqwest's TLS feature and the https issuer stay with deployment, per the mission SPEC (R1-G5).
    - `CARGO_BUILD_JOBS` (default 2) lowers the build's parallelism for a small Docker VM; the VM is never resized (the advisor's boundary note). A cold local build on colima's 2 CPUs and 4 GiB took 108 s, and a rebuild after a source change 109 s with the dependency layer reused.
  - **Under compose, beside the stack** (`deploy/compose.images.yaml`): its own project, `voidforge-images`, so compose never sees, recreates or orphans the stack's `voidforge` containers. It has no owner service, no volumes and no published ports, and both services use host networking: the issuer URL means the same in the browser, on the host and in the containers (Architectural Design). `VOIDFORGE_DATABASE_URL` is required with no default. `check-images.py --static`, in the lint job, holds all of this, plus the pins and a server `stop_grace_period` of at least 40 s, longer than every bounded step of a clean stop.
    - **Health** (T3): `voidforge-server health --url …/openapi.json` (exit 0 only on a 200 with a JSON body, within 2 s) and `voidforge-web --health-check …/` (a 200 within 2 s, redirects not followed). Neither starts telemetry. The web's check isn't in T3's wording: A1 needs both images healthy, and distroless has no client, so it mirrors the server's.
    - **A slow recovery reads "starting", never "unhealthy"** (P3.4s QA's I2): `start_period: 300s` with `start_interval: 1s`.
  - **Serve as PID 1** (the Phase 3 gate's R1-G4, the P3.4s QA's I6; D-050 amended):
    - **Startup is selected against signals.** A signal while opening, locking or recovering exits **0** at once: the host hasn't started, so the log and the snapshots hold exactly what they did (T4a). Migrations only add, each in its own transaction (D-034). Recovery only reads, so it is aborted. A signal after recovery, while the host starts and the listener binds, is taken at the select after `ready:`: the clean shutdown, with its snapshot at the head, or a non-zero exit.
    - **The lock outlives the host.** `serve` releases the universe's lock only once the host is joined. On every other path (a second signal, the join's bound, a start failure after the host spawned) the watched connection is forgotten, so it closes, and the lock goes, only when the process ends. **Amended by D-078:** the watch is a task on the control runtime, left running on those paths, to the same effect.
    - **A lost lock stops serve at once** (T4b). The lock's connection always has a `pg_sleep(2)` in flight, bounded at 5 s, so a terminated backend fails it at once and a silent network within the bound. Serve then exits **6** immediately (`std::process::exit`): no drain, no snapshot, no further append, and no telemetry flush, which could hold the host's thread alive for seconds. **Amended by D-078:** the exit is no longer the fence. The host's write fence is: it closes first, and the bounded flush runs only once no write is in flight; otherwise the exit is immediate, as here.
    - **The lock's backend checks for a closed client every 10 ms** (`client_connection_check_interval`, a startup parameter of that connection). Without it, the backend sleeping in the watch noticed a dead serve only when its sleep ended, and a restart within 2 s was refused (exit 3). The first database-stage run of this package caught it.
  - **The smoke test against the images** (`e2e.sh --images [--smoke]`, `just smoke-images`): seed runs from the server image, serve runs under compose as the run's own project (`voidforge-images-e2e-<pid>`), and the walk starts the web image as its own child. Step 6 is `docker compose stop`, which must end in exit 0. The serve container is checked to run the server image's ID, and the web runs by ID.
    - **The walk's child is `docker run --rm -i`** (T1). Measured: on SIGTERM, `docker compose run` exits 130 and leaves its container running, and `docker compose up` attached stops it but returns 130 too. Only `docker run` attached relays the signal and returns the container's own code. `web-login.py --web-cmd` takes the command prefix.
    - **The free-port wait** (T2): after stopping its own child, the walk waits up to 10 s for the port to be free, and then the unchanged pre-check runs. On colima the ssh forward of a stopped container's port outlives it by 0.4 to 2.8 s (measured). The first start never waits.
    - **A known limit of colima on macOS** (Tom's decision, recorded instead of an identity check): after the web container's receipt, colima's ssh forward for the Mac's 127.0.0.1:8081 appears 20 to 30 ms later (measured), so in that gap the receipt proves the bind inside the VM, not on the Mac. With `--web-cmd` the walk waits, only connecting, up to 5 s for the forward. The pre-check, the child's receipt and the pinned client stay on every machine. Linux (CI, and the build machine the team moves to after P5.2) has no forward and no gap. This Mac is a development machine and never hosts the game server. A per-run token check was built for this and then removed (the walk's random token, a header on every web response, a GET / before any login request).
  - **CI's `images` job** (T5): on every PR it builds both images, runs the built checks, then `images-compose.sh` (A1: both up as its own project, `voidforge-images-check-<pid>`, never `just images-up`'s `voidforge-images`, which its cleanup would otherwise take down (Phase 5 gate, R1-G2); with `--wait`, each healthy and running its image's ID, each `docker compose stop` exit 0, then down) and the image smoke, against compose's Postgres and the CI dex. It needs no Rust toolchain and pushes nothing. **It isn't required yet:** adding it to the ruleset is Tom's change; the PUT body is prepared (`slices/49-p5-2-images/proof/ruleset-put-images.json`). The Technical Plan's Images row moves from main-only to every PR.
- Proof: `slices/49-p5-2-images/PROOF.md`.
- Where it's recorded: `dockerfiles/Dockerfile`, `.dockerignore`, `deploy/compose.images.yaml`, `deploy/README.md`, `.github/workflows/ci.yml`, `.github/scripts/{check-images.py, images-compose.sh, e2e.sh, web-login.py, test-web-login-ready.py}`, `crates/voidforge-server/src/{main.rs, serve.rs}`, `crates/voidforge-store/src/lib.rs`, `crates/voidforge-web/src/{main.rs, config.rs, routes.rs}`, `justfile`, `docs/versions.md`, `docs/Voidforge Technical Plan.md`.

### D-066: The nightly runs

- Date and package: 2026-10-23, P5.3, in two PRs (the lead's T6): **PR A**, the workflow and its report path, crash-and-retry, the golden replays, the db-test self-test sweep and the `host.keys` span (this entry); **PR B** adds the bot simulation, its post-run checks, the latency read, the D-037 measurement and the `schedule`, and updates this entry. Proposed by dev-build (`slices/50-p5-3-nightly/proposal-nightly.md`). The lead ruled T1 to T6 (`ruling-lead.md`), and the advisor A1 and A2 (`ruling-advisor.md`).
- Decision:
  - **The workflow** (`.github/workflows/nightly.yml`): its own file, not a required check (Technical Plan, CI table). The jobs are `sim`, `crash` and `golden`, then `report`. Each job writes a job summary with its measured numbers and what it checked. The workflow's token reads only (`contents: read`). Only `report` may write, and only issues. `report` never runs for a pull request. `check-nightly.py`, in CI's lint job, holds these rules, with a self-test that plants each break.
    - **Triggers** (T1): `schedule` at 03:17 UTC (`17 3 * * *`, off the hour; from PR B), `workflow_dispatch` (inputs `sim_minutes`, `crash_seeds` and `force_fail`), and `pull_request` limited to the nightly's own files, so a PR that changes the nightly runs it on its head. GitHub dispatches and schedules only workflows already on the default branch, so PR A lands the file without a `schedule`. The dispatch and forced-failure proofs then run on main's file with `--ref` the PR B branch. PR B turns the `schedule` on, so the gate's week starts with the whole nightly. Done (PR B): a dispatch on main's file with `--ref p5-3b-sim` ran all four jobs green, and two forced crash failures on main opened one issue (#61) and then commented on it; #61 was closed by hand.
    - **One concurrency group for every run that reports** (R2-4): the schedule and dispatches share `nightly` on any ref, so two reports never race on one issue title (the issue script lists, then creates). A pull request's run never reports and has its own group, because GitHub cancels an older *pending* run in a group, and a PR run must not displace a queued night.
    - **The report step** (`nightly-report.sh`, R2-3): only the kind a dispatch forced is reported as a forced test. Every other kind in that dispatch reports to its real issue, failed or green again.
    - **A red night means a defect** (the lead's binding note). Each job's run step reports `passed`, `failed` (a check failed, exit 1) or `infra` (exit 3: a service or the database stage wasn't ready, no verdict on the code). `nightly-outcome.sh` reads what `report` can see. A run step that began and gave no verdict didn't finish (a timeout, a hang, a kill), so it's `failed`. A job that never reached its run step failed in setup, so it's `infra`. So a run cancelled after its run step began reads as failed too (QA's I2): a cancel is never a defect, and whoever cancels a night says so on its issue. The runner keeps a step's `started` output when the job's timeout ends it (QA's I3, settled in PR B): a dispatch from a throwaway branch with the crash job's timeout at 2 minutes gave `cancelled 1 -`, which `report` read as `failed`. So a hang reads as a defect, never as `infra`.
  - **The issue path** (`nightly-issue.sh`; T5): one open issue per run kind and outcome, labelled `nightly-failure`, titled "Nightly: <kind> failed" or "Nightly: <kind> infrastructure not ready". A failure comments on the open issue with that exact title, or opens it. A pass comments "green again" on any open issue of its kind. Issues are never closed automatically: people read the gate's week. A forced failure (`force_fail`) uses its own titles, "Nightly (forced test): …", so a real failure never lands on a test issue. `test-nightly-issue.sh` runs every case against a stub `gh`.
  - **Crash and retry** (D-042):
    - `crash_nightly` runs the file store's seeds in their own `nightly-file-<seed>` directories (the Phase 2 gate's R1 INFO; T4), never a per-PR `file-<seed>`.
    - New: `crash_nightly_postgres` runs Postgres seeds with the test-only hold trigger, through the database stage (`database.sh --nightly-crash`: voidforge_test and `_sqlx_test_*` only, under the stage's lock and cleanup).
    - **Coverage by construction** (R2-1, QA's F1): every night first runs each store's **core**, the per-PR test's fixed seeds (file 0..12 at 60 commands, Postgres 0..4 at 30). With the turn gate a seed's run is the same every time (OPR.42), so the core reaches every kill point, and on the file store a kill inside a multi-command turn, on every run. That's asserted, in one function the per-PR tests share. The night's own range then explores new seeds, and its coverage is **reported, not asserted**. Whether a range reaches a point depends on its seeds: R2's model shows no seed in Postgres's 2461000..2461100 (run 246) can reach `recover.during`, because with seven points that kill is possible only in a seed's seventh life. Before this, that night failed on coverage alone. A one-seed rerun and a small dispatch pass on coverage too, since the core always runs (about 8 s).
    - **A night's size, from measured rates** (neptune, debug build):
      - file store: 1,000 seeds × 60 commands at 0.6 s a seed (513 s on the runner);
      - Postgres: 100 seeds × 30 commands in about 90 s.
    - Each night starts at a new seed base (`1000 + run_number × 10000`). A failure names its seed, and `VOIDFORGE_CRASH_SEED_BASE=<seed> VOIDFORGE_CRASH_SEEDS=1 just nightly-crash` reruns it.
  - **The golden replays** (A1, the advisor's refinements): the three golden checks every PR runs in debug (`every_golden_replays_exactly`, `the_goldens_are_what_a_fresh_recording_gives`, `every_golden_verifies_through_the_binary`), in a **release build**: no overflow checks, other codegen. Then the release binary's own report for the summary: "Goldens: 6, blessed hashes, release build". The night's self-consistency replays (the crash runs' logs, and in PR B the simulation's) are reported apart from them. The nightly never blesses or writes a log: `tests/golden` must be unchanged after the run.
  - **The key lookup's span** (P5.1 QA's N3): the turn's one key lookup has its own span, `host.keys` (`misses`, `found`), the turn's child, around the store's `find_keys`. There's no sixth host metric.
  - **The bot simulation** (PR B; A2, the advisor's ruling): `voidforge-bots sim` (`crates/voidforge-bots/src/sim.rs`), run by `nightly-sim.sh` against the stack's Postgres, a password-grant dex and the collector. 30 wall minutes on the fast rules (about 10.7 v0 weeks), 8 players (alice, bob and bot1..bot6, in both dex configs; T2). It's for invariant coverage under concurrency, not a capacity test.
    - **Each bot, once a second:** it reads itself, up to three of its planets and its fleets (at most 6 reads and about 1 write a second, under D-054's per-player 10 and 2), and checks every view by pure, unit-tested rules: stocks in [0, cap], buildings within slots, every time at or after the view's `as_of`, a ship once per roster and once across fleets, cargo within capacity, no empty fleet, the homeworld among the player's planets. Then one command:
      - about 15% are **invalid by construction**, each for an exact status and code (unknown planet, building, ship build and fleet; a key with a space, 400; another player's planet; the same planet; a recall of a stationed fleet; a ship twice in one fleet, 400). Any other answer fails the run;
      - the rest are **valid** by weight, from what the bot's view allows. A game refusal (422) of one is counted by code, not failed: the view can be a moment stale, so a target can be colonized by another bot first. Such races are rare (0 to about 10 a night, by seed), so not every night exercises that path; `judge_valid`'s unit test always does. Anything else fails the run: a 400, 401, 404, 409 or 5xx, and a 422 whose code isn't a game rule, such as `idempotency_key_conflict` (R2-B3);
      - 10% of valid commands are **sent again with their key** and must get the stored answer exactly (D-037): the whole `CommandAccepted`, own events included, or the same refusal's status and code (R2-B3).
      - **Any 429 fails the run** (D-054).
    - **The mix** came from runs, not guesses. Constructions are one per planet, ship builds two per Shipyard, cancels and recalls rare (0.5% a tick), Transports only with a Cargo Vessel, and a planet's last working building of a type, or a Shipyard with builds, is never demolished. Without these the first runs queued 1,320 ships, recalled 70 of 71 fleets and lost every refinery, after which no ingots came and the bots idled with one planet each. Each bot's final homeworld goes to the log, so a thin night shows what held it back.
    - **After the bots:** one SIGTERM, which must exit 0 (D-050). Then `voidforge-replay postgres` from the earliest snapshot, checking every later one, and again from the last snapshot before serve's shutdown one (from that one, nothing replays), which must start there and replay records. Then `nightly_invariants` (`crates/voidforge-host/tests/nightly.rs`) replays the log from its first snapshot and checks testkit's transition and fleet invariants and the stocks' caps after every record; it reports how many states it checked, and the script requires one per record plus the snapshot. It reads only a `voidforge_nightly_<digits and _>` database, judged by the database sqlx's parsed options will connect to, never by the URL's text: a query can name another (`?dbname=`) or hide one behind a `/` (R2-B4). A test pins both.
    - **Its scratch database is claimed on the server** (R2-B1). Before CREATE, a run opens a session whose `application_name` is its database's name, held until it exits, so its connection-free phases (before serve, while the invariants build) are covered too. A run's startup sweep drops a `voidforge_nightly_*` leftover only when no session holds it or is connected to it. It never decides by `ps`: seats run in separate PID namespaces, as PR A's R2-2 found for the self-test sweep. A run killed outright keeps its leftover for at most `SIM_MINUTES` + 60 minutes. `test-nightly-sweep.sh`, in CI's database job, plants a held, an unheld and an odd leftover. It refuses a server that holds other nightly databases, because a broken sweep under test would reach them.
    - **Not checked:** mass accounting across the universe, and "the next event is strictly in the future". The proposal named both; no public helper exists for either, and P5.3 doesn't add one.
    - **A run's numbers** (local, seed 23, on 9f53a3b): 10,751 valid commands (9,590 accepted; refused: shipyard_has_builds 1,153, which the last change removes, target_owned 7, same_planet 1), 2,177 invalid ones with their codes, 1,086 retries; 7.79 commands a second; 20,442 records checked; up to 14 planets a bot.
  - **Step latency** (D-064's histograms, read through Grafana's Prometheus by `nightly-latency.py`, for the run's `service.instance.id` only). It waits, bounded, for raw counts first, then for finite p50 and p99 for every step kind with samples (always `command`) and the append. A run with no samples, or with a missing quantile series, fails rather than reading as fast or passing a bound by its absence (R2-B2). `test-nightly-latency.py` holds both against a stub Prometheus. The design names step latency as checked, not as an SLO (A2).
    - **Bounds** (T3, the lead's ruling from these measurements): p99 at most 0.05 s a step and 0.25 s an append, about ten times the measured p99 with a floor. Measured p99s: on neptune, steps 0.10 to 0.15 ms and appends 4.47 to 4.92 ms over three 30-minute runs; on the runner, steps 0.10 ms and appends 3.83 ms. **The step's 0.10 ms is the histograms' lowest bucket edge**, a floor rather than a measurement, so the step bound guards only large regressions.
  - **D-037 and N3, measured** (A2: at this load, not a capacity claim): **at 8 bots, about 7.5 commands a second**, on a log of about 19,000 records, `host.keys` took p50 0.63 ms and p99 2.16 ms in Tempo, about a third of its `host.turn` (p50 2.14 ms). `EXPLAIN (ANALYZE, BUFFERS)` of `find_keys`' query on the final log, which every night now records, uses the `(player_id, idempotency_key)` index and executes in 0.19 to 0.58 ms (neptune and the runner), so most of the span is the round trip. No problem shown, so no fix.
  - **A long manual sim** (QA's B2 on e82382e): **`sim_minutes` is capped** at 150 (`nightly-sim.sh` refuses anything else), and the `sim` job's timeout is a fixed 200 minutes. The build and the post-run checks measured about 4 minutes, so the longest run has about 50 to spare and can't time out into a real "sim failed" issue. The timeout can't be derived from the input: GitHub's expressions have no arithmetic, and the first attempt (`sim_minutes + 50`) made the file invalid, so nothing ran. `check-nightly.py` now requires whole-number timeouts. The cost: a hung night reads as failed after 200 minutes, not 80. **Known limits** (QA's B6 and B7 on 7b40c49; they need a mistyped manual input, so they aren't fixed):
    - A dispatch with an invalid `sim_minutes` exits 2 and reads as "sim failed", not as a usage error.
    - A value with a leading zero, such as `08`, passes the digit check, but bash's arithmetic then reads it as invalid octal. That night ends as infrastructure, with a stray FAILED block in the summary.
  - **Runner minutes:** about 45 a night on GitHub's free standard runners (the repository is public): sim 32.3, crash 11.1, golden 1, report under 1. The jobs run in parallel, so a night takes about 32.5 minutes.
  - **The db-test self-test sweep** (the Phase 3 gate's R1-G5): a SIGKILLed `test-database-lock.sh` never reaches its EXIT trap and leaves `voidforge_test_lock_selftest_<pid>` behind.
    - **Liveness is the server's, not `ps`'s** (R2-2): seats run in separate PID namespaces, so a pid absent from one seat's view proves nothing. Every run first opens a holder session whose `application_name` is its lock database's name, and ends it on exit.
    - The sweep drops a leftover only when no session holds it or is connected to it, and `DROP DATABASE` without FORCE refuses one that gains a connection meanwhile. It lists a held one with its drop command, and never touches a name of another shape.
    - A run killed outright can leave its holder sleeping in the server's container for up to 15 minutes. Until then its leftover is kept: late, never early.
    - The self-test plants a leftover named after a pid that's dead in its own namespace but is held (kept), an unheld one (dropped) and an odd name (kept). Then two sweeps run at once over fresh ones and must agree.
    - A residual, not new here: two runs in different namespaces with the same pid share a lock database name.
  - **Local recipes:** `just nightly-sim` (the stack's Postgres and collector, and a throwaway password-grant dex named by `E2E_ISSUER`), `just nightly-crash` (the stack's Postgres, through the database stage) and `just nightly-golden`. Each prints the same summary as CI.
  - **Logs** stay in the job log (each script tees them). No artifact upload, so no new action to pin.
  - **Supply chain** (R2-N1): RUSTSEC-2026-0385 (`ctutils` < 0.4.4: non-constant-time mask generation and `u128` comparisons) began failing `cargo deny check` on main during this package. `ctutils` comes in through digest and sqlx-postgres. `Cargo.lock` moves it from 0.4.3 to 0.4.5, in its own commit, with no new dependency edge (`docs/versions.md`).
  - **A known limit:** GitHub disables a public repository's scheduled workflows after 60 days without repository activity. A quiet repository stops its nightly silently. The workflow's page then shows it disabled.
  - **Readiness waits** (slice 53, 2026-10-30; night 7, issue #65): night 7 ended INFRASTRUCTURE because `nightly-sim.sh` probed Grafana's Prometheus proxy once, about 3 seconds after compose reported the collector healthy. The container's health check covers Grafana, not the proxy behind it.
    - Every readiness probe now waits, bounded, through one helper (`nightly-ready.sh`'s `ready_within`). In `nightly-sim.sh` those are Postgres, the run's holder session (30 s, as before), dex's grant to bot1, Prometheus, and serve's ready line and answer (60 s, as before). In `nightly-crash.sh` it is Postgres. The services get `NIGHTLY_READY_WAIT` seconds (120). Serve's exit ends its wait at once.
    - An infra message says how long it waited, and each wait's success says it too (QA's A2): the nights show how close they come to the bound. The Prometheus message gives the last HTTP code, as dex's does. Only readiness is retried: no check, bound or issue path changed. `nightly-golden.sh` has no probe.
    - **`nightly-latency.py`'s reads** (round 1, QA's A1 and R1-1): a failed query used to end the read at once. Only an `OSError` counted as unreachable (exit 3, infra), so a cut-off body, a bad status line or a non-JSON answer escaped as exit 1, and the sim reported "failed: step latency": a red night with no defect. Now every transport and parse failure of a query is unreachable, and it's retried within the read's existing deadline (`NIGHTLY_SAMPLES_WAIT`, 180 s). Past the deadline it's infra, as before. The bounds are compared once, on a complete read, so a p99 over its bound still fails.
    - **A cost:** a dex that answers but refuses the grant (a wrong config) now reads as infra after 120 s, not at once.
    - `test-nightly-ready.sh` (lint) runs both scripts against fake services that answer late or never.
    - The Phase 5 gate's seven nights restart after this merges (the lead and the advisor, `slices/53-nightly-ready-wait/ruling.md`).
  - **A known limit: commit stall** (the Phase 5 gate, slice 54; R1-G1, the lead's ruling). A Postgres commit stall of more than 1 s during the sim can make serve answer 503 'catching up' to a bot read; the sim reports that as INFRASTRUCTURE (exit 3) and skips the log checks for that night. Seen once (11-16, a 6.2 s COMMIT) in 39 nights.
    - The 503 is serve's designed refusal to project past an unprocessed event (D-049: a stale view waits up to 1 s, then 503 `unavailable`), not a readiness gap, and the host can't fix a runner's storage stall. So the bots don't wait or retry it: a retry would turn the only signal of a stall into a pass. Revisit if it recurs (two such nights in a month), and then with a counted, reported wait.
    - The wording says which it was (11-16's "the bots weren't let in" was misread as readiness): `nightly-sim.sh` keeps "the bots weren't let in" for an exit 3 before "N bots joined", and after it says "serve answered 503 'catching up' mid-play (a storage stall?)", with the bot and the request and "see D-066 known limit: commit stall". The infra issue's comment names both causes. Same exit, same no verdict; `test-nightly-ready.sh` holds both branches, the mid-play one with 11-16's lines verbatim.
- Proof: `slices/50-p5-3-nightly/PROOF.md`; the readiness waits: `slices/53-nightly-ready-wait/PROOF.md`.
- Where it's recorded: `.github/workflows/nightly.yml`, `.github/workflows/ci.yml` (lint), `docs/versions.md`, `.github/scripts/{nightly-sim.sh, nightly-ready.sh, test-nightly-ready.sh, test-nightly-sweep.sh, nightly-latency.py, test-nightly-latency.py, nightly-crash.sh, nightly-golden.sh, nightly-issue.sh, nightly-outcome.sh, nightly-report.sh, nightly-summary.py, check-nightly.py, test-nightly-issue.sh, database.sh, test-database-lock.sh}`, `crates/voidforge-bots/src/{sim.rs, sim/tests.rs}`, `crates/voidforge-testkit`, `deploy/dex/{config.yaml, config.ci.yaml}`, `crates/voidforge-host/{src/lib.rs, tests/crash.rs, tests/nightly.rs, tests/trace.rs, tests/common/mod.rs}`, `justfile`, `AGENTS.md`, `crates/voidforge-host/AGENTS.md`, Technical Plan (CI table).

### D-067: The backup and restore drill

- Date and package: 2026-10-24, P5.4. Proposed by dev-build (`slices/51-p5-4-backup-restore/proposal-backup-restore.md`). The lead ruled T1 to T3 (`ruling-lead.md`), and the advisor the runbook's home (`ruling-advisor.md`).
- Decision:
  - **The backup is `pg_dump --format=custom --no-owner`** of the universe's database, taken inside its own Postgres container (pg_dump is then the server's version, and the host needs no client), **while serve runs**. pg_dump reads every table in one REPEATABLE READ transaction, and serve writes each turn's records in one transaction (`PgLog::append`) and each snapshot in one INSERT. So a backup is always a committed prefix of the log: the records up to some seq B, the snapshots at or below it, the accounts and the epoch, never half a turn. Custom format has a table of contents, so a damaged file fails the restore.
  - **The restore is `pg_restore --exit-on-error --single-transaction --no-owner`** into an empty database of the same Postgres version: all of it or nothing.
  - **The check is the state hash at B, by the same tool on both sides:** `voidforge-replay postgres` on the restored log, from its earliest snapshot to its head B, and on the source's `--to B`. Both must be `verified` (every snapshot up to B checked on the way), stop at B and report the same `end_hash`.
    - The replay tool must be the server's own build: it refuses another build's log (exit 3) unless that build is named with `--build`.
    - It's a self-consistency check, not a blessed one (D-066's A1 wording): equal hashes show the restored world is the source's, not that either is a recorded truth.
  - **The tables, too:** the hash covers the log, not the accounts or the epoch. So the drill compares a fingerprint of every table, the md5 of its rows in key order: the records up to B, the snapshots at the seqs the backup holds, the accounts and the epoch. The snapshots are compared below B on both sides, plus at B when the restored copy has one. serve awaits each snapshot before the next turn's append (`voidforge-host` lib.rs), so every source snapshot below B committed before record B and is in the backup. Only one at B can have come just after it, and the source's later ones did (its shutdown snapshot at its head, which the first run of the drill counted by mistake). The bound comes from B, never from the restored copy's own list: on ed0e33d that list was the bound, and a restore that lost a snapshot row passed (QA's Q1, R1-1).
  - **The restored server must recover to B** (`ready: … seq B`). If it exits before `ready`, that is the restore's verdict: a failure (exit 1, with serve's exit code and log), not infrastructure (R1-2). Only serve still alive and not ready within the wait, or serve on the source, is exit 3. The bots then play a minute on it (all eight log in with their restored accounts; every view and answer is checked), and its log must verify again, past B (the lead's T3), with at least one command record past B. A head past B alone isn't enough: the host also logs time-only advances, and the mutation table on 606d3a6 found that check passing with the bots skipped. So the restored universe demonstrably takes commands, not just starts.
  - **The drill, `just backup-drill`** (`.github/scripts/backup-drill.sh`):
    - It uses two scratch stacks of its own from `deploy/compose.drill.yaml`, one Postgres each: projects `voidforge-drill-source` (port 5441) and `voidforge-drill-restore` (5442). Each is always named with `-p` and taken down with its volume on every exit. It refuses port 5432, refuses to take over a drill project already up, and checks its URLs with the shared guard (below).
    - The source is seeded for 8 players on the fast rules, with serve and the P5.3 bots playing on it.
    - The backup comes after serve's first periodic snapshot (every 1,000 records: about 4 minutes; the wait is bounded at 10 minutes, then exit 3, the lead's T1) and a 30-second tail. The bots then play 15 seconds more, and the source's head must end past B.
    - B must also lie between the source's heads read just before and just after the dump, so a restore that lost the log's tail fails (R1).
    - Exit codes: 0 / 1 / 2 (usage) / 3 (not ready), as the nightly's.
  - **Negatives, each through the check the clean run uses** (one shared function per comparison), so a broken check fails the drill. Each must fail:
    - the backup cut in half must fail `pg_restore`;
    - a restored copy with one record's events emptied must diverge in the replay and compare unequal on its tables;
    - a restored copy that lost its oldest snapshot must compare unequal on its tables, and with its epoch deleted too, serve on it must exit 3 before `ready`;
    - the source's hash halfway to B must differ from B's. Halfway, not one record back: a record can leave the world unchanged (a refused command), and on CI's first run seq B and B−1 hashed alike, which failed the drill with no defect;
    - the drill's URL check must refuse port 5432;
    - a backup taken right after the seed, before any periodic snapshot, must fail the snapshot check.
  - **The runbook is `deploy/RUNBOOK.md`** (the advisor's ruling: beside the compose files it names; `deploy/README.md` points to it). It has the same steps for a person, each with its command and what failure looks like.
  - **CI: a `drill` job** on every pull request and push to main, not a required check (the lead's T1; making it required would be a ruleset change for Tom). It runs the stack's dex (CI config), a debug build of server, bots and replay, and the drill. Measured on 606d3a6 (run 40060850944): **8 min 36 s a run**, about 9 runner minutes. Of the drill step's 8 min 7 s, about 1.9 min is the build, 4.4 min the wait for serve's first periodic snapshot (261 s), 30 s the tail and the backup, and about 1.3 min the stop, the restore, both hashes, the tables, the restored server's minute and the negatives. It runs in parallel with the other jobs, so a PR's wall time grows by about 1.6 minutes over lint's 7. That run's dump was taken while the source's head went from 1,136 to 1,140 and holds the prefix to 1,138: a committed prefix taken between commits, as reasoned above.
  - **The shared scratch-database guard** (`.github/scripts/scratch-db.sh`; P5.2 QA's F2). sqlx reads more than a URL's path: a query names another database (`?dbname=`), or hides one behind a `/` (P5.3's R2-B4), and the path is percent-decoded. So the guard refuses any URL with `?`, `#` or `%`; without them, the path's last segment is exactly the database sqlx connects to, and that is matched against the allowed names (the lead's T2). `just images-up` and the drill use it; `test-scratch-db.sh` (CI lint and `just lint`) tries every bypass.
- Known limits (the mutation table's survivors):
  - **Two checks no clean-run fault reaches:** the truncated backup's `pg_restore` verdict, and the restored server's `ready` seq against B. Ignoring either fails nothing, because only a broken Postgres or serve would trip them. They stay as reviewed lines rather than growing more negatives.
  - **One drill per Docker host.** Its projects have fixed names, and a second drill refuses (exit 3) while one runs. The already-up check and `up` aren't atomic, so two drills started in the same second could share a project. CI has one runner per job. A project prefix would lift it; it wasn't needed (R1's INFO).
  - **`--exit-on-error` is redundant** beside `--single-transaction`, which implies it (pg_restore's documentation); dropping it changes nothing. It stays for the reader.
- Proof: `slices/51-p5-4-backup-restore/PROOF.md`.
- Where it's recorded: `deploy/{compose.drill.yaml, RUNBOOK.md, README.md}`, `.github/scripts/{backup-drill.sh, scratch-db.sh, test-scratch-db.sh}`, `.github/workflows/ci.yml` (lint and the drill job), `justfile` (`backup-drill`, `images-up`, `lint`), `AGENTS.md`.

### D-068: The docs-only CI fast path

- Date and package: 2026-12-12, slice 55 (Tom's outcome, through the advisor; `slices/55-docs-fast-path/SPEC.md`). Built by dev-build; the lead added the gate's result check.
- Decision:
  - **A docs-only change skips the build and test jobs.** CI's first job, `changes`, classifies the diff. When every changed file is docs, every other job is skipped. A skipped job counts as passed for a required check, so the six required checks (lint, supply-chain, test, determinism, database, e2e) pass in about a minute, with no ruleset change. images and drill skip too. A change with any other file runs the full CI, unchanged. The Nightly is out of scope: it is already path-filtered.
  - **Docs means** a path ending in `.md` (case-sensitive: `README.MD` is code) or starting with `docs/` (the diagrams included). `docs.rs` and `src/docs/x.rs` are code.
  - **The diff:**
    - on a pull request, from the merge base of the event's base and head SHAs to the head;
    - on a push to main, `before..after`.
    - It is read with `git diff --name-only -z --no-renames`. A rename is its deletion plus its addition, so renaming or deleting code is code. NUL separators keep a name with spaces or newlines one path.
  - **Fail-closed** (`.github/scripts/docs-only.sh`). It prints `docs_only=true` only at the end of its success path. Each of these is undetermined, prints `docs_only=false`, and the full CI runs:
    - a zero or missing `before`;
    - a `before` that isn't an ancestor of `after` (a force-push);
    - a SHA that isn't in the clone (a shallow gap);
    - an empty diff.
    An error prints nothing and fails the job.
  - **The gate is fail-closed too** (the lead's hardening): every other job has `needs: changes` and `if: ${{ !cancelled() && !(needs.changes.result == 'success' && needs.changes.outputs.docs_only == 'true') }}`. A step's output survives a later step's failure. So a `changes` job that failed after setting `true` still runs everything, and so does a `changes` job that printed nothing.
  - **`changes` isn't a required check.** That is why both its own step order and the gate matter: the managed-block check runs first, on every change (it scans tracked `.md` files such as AGENTS.md), then the classifier's cases, then the classifier, last. lint still runs the managed-block check on code changes.
  - **Nothing builds from the docs** (re-verified, slice 55):
    - no `include_str!` or `#![doc]` of an `.md`, and no `readme =` in any Cargo.toml;
    - the scripts name docs/versions.md only in error strings;
    - the test fixtures write their own `.md` files;
    - `crates/voidforge-web/tests/fixtures/extract_copy.py` is a dev-time tool, and the tests read its committed output, `copy.json`.
    One lint check skips with the rest: `check-migrations-only-add.sh` would flag a new `.md` in the migrations directory. That is harmless, because sqlx's resolver ignores every file that isn't `.sql`.
  - **Merging is unchanged:** a factory docs PR keeps QA and review (Tom's ruling, slice 55). Direct pushes to main and ruleset bypass actors are out of scope.
- Proof: `slices/55-docs-fast-path/PROOF.md`.
- Where it's recorded: `.github/workflows/ci.yml` (the `changes` job and every job's gate), `.github/scripts/{docs-only.sh, test-docs-only.sh}`, `justfile` (`lint`), `AGENTS.md` (Commands; Conventions).

### D-069: The iteration 2 Technical Plan

- Date and package: 2026-12-12, no package (Tom's plan, prepared with Claude in a planning session and reviewed by three independent reviewers).
- Decision: [Voidforge Technical Plan: Iteration 2](Voidforge%20Technical%20Plan%20Iteration%202.md) is the plan for the next work, under the same [Agent factory rules](Voidforge%20Technical%20Plan.md#agent-factory-rules).
  - **Phase 6, registration and login, on the local stack:** dex's own password database in Postgres storage, `POST /register` gated by an invite secret and creating users through dex's gRPC API, a registration page and a landing page in `voidforge-web`.
  - **Phase 7, telemetry:** version info on every binary and trace, a written evaluation of today's signals against failure scenarios, logs over OTLP, log hygiene and dashboards for the local Grafana, then the gaps the evaluation finds.
  - **Out of this plan:** deployment and everything it needs (environments, CI/CD, image publishing, releases, Cloudflare, OpenTofu, Grafana Cloud, backups to R2). It gets its own later plan.
  - Its nine Decisions rows are all agreed with Tom. Iteration 1's Decisions table is unchanged until P6.0 marks its Decision 6 (dex) Changed.
- Where it's recorded: `docs/Voidforge Technical Plan Iteration 2.md`, linked from `README.md` and `AGENTS.md`.

### D-070: Registration's in-transit password, and Decision 6 Changed

- Date and package: 2026-12-12, P6.0 (iteration 2, Phase 6; docs only). Built by dev-build; the lead added the login routes' per-IP limit.
- Decision:
  - **A password passes through once, in transit.** Iteration 1's Auth section said "The API never sees a password". With `POST /register` ([iteration 2](Voidforge%20Technical%20Plan%20Iteration%202.md#decisions), Decision 4), the password passes through `voidforge-web` and the API once, to be bcrypt-hashed and handed to dex's gRPC API. Neither stores or logs it, nor the invite. P6.3's and P6.4's done-when tests enforce that for the API's and the web's logs and spans. No other route receives a password; the authenticated API routes check tokens as before (D-046).
  - **Iteration 1's Decision 6 (Identity provider) is Changed**: dex's own password database in Postgres storage, created through its gRPC API, with the static users kept in the local and CI configs only (iteration 2, Decisions 3 and 7). The row keeps its original Baseline beside the change, as the Decisions table's rule asks. P6.1 makes the change to `deploy/`; until then the Auth section's dex bullet describes today's config and says what P6.1 changes.
  - **`POST /register` is not a game write.** All game writes still go through `POST /commands`; `/register` creates a login in dex and writes no log record. The endpoint table lists it as public and invite-gated, with its 403, 409 and 429 and the 72-byte password limit (Decisions 4 to 6).
  - **Per-IP limits wait for the deployment plan**, all of them:
    - on `/register` (iteration 2, Decision 6): behind the web, the API sees one address for everyone, so only the deployment's edge knows the client's address. Until then the invite and the global cap bound it;
    - on the web's `GET /login` and `/callback`: review-r1's condition for accepting the web's 50,000-session cap (D-057), homed "with deployment, after Phase 5" at the Phase 4 gate (R1-G5), together with the API's per-IP limit (D-054) and the session cap's anonymous fill. Iteration 2 has no deployment, so these carries stay open and move to the deployment plan.
- Why: the docs are what the later packages and their reviewers check against, so they stop contradicting registration before any of its code lands (iteration 2, P6.0).
- Where it's recorded: the [Technical Plan](Voidforge%20Technical%20Plan.md)'s Decisions row 6 and Auth section (with a note on Auth.png: the login it shows is unchanged; registration isn't drawn), and the [Architectural Design](Voidforge%20Architectural%20Design.md)'s endpoint table and the paragraph under it.

### D-071: dex as the user store: Postgres storage and the gRPC API

- Date and package: 2026-12-12, P6.1 (iteration 2, Phase 6; slice 57). Built by dev-build; review-r1 ruled the meaning of "127.0.0.1 only" and the owner boundary before the build.
- Decision:
  - **dex stores everything in Postgres**: its users, signing keys and sessions, in its own `dex` database on the stack's Postgres, through its own `dex` role (TEST-ONLY password), never the `voidforge` superuser. A user created through gRPC survives a dex restart. dex's migrations create its tables; owning the database gives the role its `public` schema, so nothing is granted anywhere else. `ssl: mode: disable`: dex reaches Postgres on the compose network only. Both dex configs carry the same storage and gRPC blocks, so the parity check (D-052) is unchanged.
  - **`dex-db` creates the database, on every `up`.** Postgres's init scripts run only on an empty volume, and existing volumes (the owner's holds voidforge, voidforge_dev and voidforge_test) need it too. So a one-shot compose service on the stack's Postgres image (the same pin: no new image or dependency) runs psql after Postgres is healthy: `CREATE ROLE dex` and `CREATE DATABASE dex OWNER dex`, each only when absent (`\gexec`, since `CREATE DATABASE` can't run in a DO block). dex waits for it (`service_completed_successfully`). It is the same path on a fresh volume, an old one and in CI.
    - **The owner boundary** (review-r1): it creates only the dex role and database. No DROP, no ALTER, no reset, nothing in any other database. An existing `dex` role is left as it is: a role made by hand with another password fails visibly at dex's login rather than being changed. Likewise a leftover `dex` database owned by another role: dex fails with "permission denied for schema public" (dev-qa's E2b), and that owner is left as it is.
  - **The gRPC API** listens on `0.0.0.0:5557` in the container, plaintext, reflection off (P6.2 compiles the proto). Compose publishes it on `127.0.0.1:5557` only.
    - **"127.0.0.1 only" means the host publish** (review-r1): it answers on loopback and is refused on the host's other addresses. Inside the compose network any container reaches it, and so does this host through the container's own bridge address. The API has no authentication, and that is accepted on the local stack. Isolating it when hosted is the deployment plan's (iteration 2, Decision 7).
  - **`just up` verifies it by effect** (`deploy/verify_stack.py`): `dex-db` exited 0; the `dex` database is owned by `dex` and holds dex's tables; the signing key in dex's JWKS is the one stored in that database, so the running dex uses it (a dex on memory storage serves a key that isn't there); and `127.0.0.1:5557` answers HTTP/2: a SETTINGS frame for the client preface (review-r1's R1-2: a bare TCP connect passed with nothing listening, since Docker's proxy accepts on a published port).
  - **A dex no longer runs alone.** The local "throwaway CI-config dex" (D-062's local run, D-066's local recipes, the RUNBOOK, and the scripts' and justfile's hints, which now point at deploy/README.md) needs a Postgres beside it now. It becomes a second stack of your own: a copy of `deploy/` with its own project name and dex image tag (deploy/README.md).
  - **Also affected, unchanged:** CI's drill job brings up `dex` alone; compose now starts the stack's Postgres and `dex-db` with it. The drill's own Postgres projects use their own ports.
- Proof (slice 57, on a scratch project with its own volume and image tag; the owner's stack stopped and untouched):
  - On a volume with voidforge, voidforge_dev (seeded) and voidforge_test (migrated), made on the old compose, two `up` runs: the first created the role and database, the second printed nothing and exited 0, and the dex database kept its oid. The three databases' sizes and schema and data checksums, and the `voidforge` role, were unchanged.
  - A user created through `CreatePassword` on 127.0.0.1:5557 logged in through dex (a wrong password got 401), then again after `docker compose restart dex`, and was still there after dex was rebuilt with the other config.
  - 127.0.0.1:5557 answered; the host's LAN, VPN and bridge-gateway addresses refused it (Docker 29.9.2, Compose 5.6.1). A container on the compose network called `GetVersion` on `dex:5557`.
  - `just e2e` and `just smoke` passed against it, and `verify_stack.py` passed with both configs. Against the old memory-storage dex it fails on `dex-db`, the stored key and gRPC.
- Where it's recorded: `deploy/compose.yaml` (`dex-db`, dex's port and dependencies), `deploy/dex/config.yaml` and `config.ci.yaml`, `deploy/verify_stack.py`, `deploy/README.md`, `deploy/RUNBOOK.md`, the Technical Plan (Auth, Local development) and `AGENTS.md` (Local stack).

### D-072: the dex client in the server

- Date and package: 2026-12-12, P6.2 (iteration 2, Phase 6; slice 58). Built by dev-build; the lead approved the proposal (committed codegen) before the build.
- Decision:
  - **One module, `voidforge_server::dex`**, for P6.3's `POST /register`: `DexClient::create_login(email, username, &Password) -> Result<Created, CreateLoginError>`. It hashes the password with bcrypt and calls dex's `CreatePassword` with email and username as given and a fresh UUIDv7 as the user ID (uuid's existing `v7`, as for players). `Created` carries the user ID and the subject. `CreateLoginError` is `Taken`, `Unavailable`, `TooLong` or `Other(&'static str)`, so P6.3 maps it without matching strings. No route uses it yet.
  - **"Taken" has two shapes** (QA's I1 on P6.1). A normal duplicate is gRPC OK with `already_exists: true`, so the module reads the bool, not just the status. A static user's email is gRPC `Unknown`, "static passwords: read-only cannot create password". The second is the one match on dex's text, kept inside the module and pinned by a test against the real dex, so a dex upgrade that rewords it fails a test, not a registration. **Unavailable** is a transport failure or `Unavailable`, a timeout (`DeadlineExceeded`, or tonic's `Cancelled` "Timeout expired"): connect 2 s, request 5 s.
  - **Never truncated.** `Password::new` refuses more than 72 bytes (UTF-8 bytes, not characters) with `TooLong`. bcrypt 0.19.3's `non_truncating_hash` also refuses exactly 72 (`>= 72`, lib.rs:164), although a 72-byte password loses nothing, so the module checks `<= 72` itself and calls `hash`. Proven by effect: a 72-byte password logs in with its 72 bytes, not with its first 71, and not with its last byte changed. The full rule (at least 8 characters, at most 72 bytes) is P6.3's validation.
  - **bcrypt cost 12.** dex v2.46.0 accepts 10 to 16 and recommends 12, measured: costs 4 and 9 get "does not meet minimum cost requirement = 10", 17 "is above upper bound cost = 16, recommended cost = 12"; 10, 12 and 16 are accepted. 12 takes about 0.2 s (release build; 16 takes 3 s), bounded by P6.3's registration cap. Hashing runs in `spawn_blocking`.
  - **The subject:** dex's `sub` is base64url, no padding, of the protobuf message `{1: user_id, 2: connector_id}`, the connector `local`. The module computes it (`subject_for`), and a test proves it equals the `sub` of a real ID token for the new user. P6.3 keys its username table with it.
  - **The email's case:** dex stores the email lowercased and matches any case at login; the token's `email` is the lowercase form, and the lowercase form of a taken email is taken. So the module passes the email as given. **For P6.3:** dex accepts an empty email and an empty username (measured), so registration's validation must refuse them.
  - **No secret leaves:** the module logs neither the password, its hash nor the email, and no error can carry them. **dex's status text is never kept or logged** (review-r2 on c415a47: a backend message could echo the request): `Other` holds only a fixed `&'static str`, the gRPC code's description (tonic's `Code::description`) or the local step that failed ("bcrypt failed"), and the warning logs only that error. The static-user match reads the message and drops it. A unit test feeds statuses on six codes whose text holds an email and a hash-like marker through the refusal path and finds neither in the errors' Display and Debug nor in the captured warning; it fails if the text is kept or logged. `Password` is wiped on drop (zeroize) and its `Debug` is `Password(..)`; `Created`'s `Debug` hides the subject (personal data, D-047). A test captures every `tracing` and `log` event at TRACE, tonic's, h2's and hyper's included, across a login created, both shapes of taken, a refusal (`Other`) and dex down, and finds neither the password, the email nor any bcrypt hash (as text or as bytes), nor any in the errors' Display and Debug.
  - **The generated client is committed** (`crates/voidforge-server/src/dex/api.rs`, client only), from dex v2.46.0's `api.proto`, vendored byte for byte beside its README (source, sha256, Apache-2.0). Measured with `cargo deny check bans`: the runtime crates add 13 crates and no duplicate version, but tonic-prost-build in a build script (which also needs `protoc` in CI) adds duplicate hashbrown and foldhash through petgraph, and protox the same two. So `.github/scripts/gen-dex-proto.sh` regenerates it by hand in a temporary crate outside the workspace (tonic-prost-build 0.14.10 and protox 0.10.0, so no `protoc`); two runs give identical bytes. `check-dex-proto.sh`, in `just lint` and the CI lint job, fails when the vendored proto's sha256 differs from the one `api.rs` records.
  - **Dependencies,** in voidforge-server only: tonic 0.14.10 (`channel`, `codegen`; no server, no TLS: dex's gRPC is plaintext on loopback, D-071), tonic-prost 0.14.10, bcrypt 0.19.3, and prost 0.14.4 and zeroize 1.9.1, already in the tree. The 13 new crates are on `deny.toml`'s allowlist: bcrypt, blowfish, cipher, inout, subtle (BSD-3-Clause, already allowed), tonic, tonic-prost, h2, fnv, hyper-timeout, tokio-util, pin-project and pin-project-internal. tonic needs hyper 1.13, so hyper moves from 1.12.0 to 1.13.1. No new licence. The web's dependency check (D-011) and the core guardrails pass unchanged.
  - **Config:** `serve --dex-grpc` / `VOIDFORGE_DEX_GRPC`, default `http://127.0.0.1:5557`. Anything but an `http://` URL is a usage error (exit 2) before the database is opened. `serve` builds the client without connecting and holds it in the API state.
- Proof (slice 58, on a scratch project with the CI dex config; the owner's stack stopped and untouched): `tests/dex_grpc.rs`, nine tests: dex down and a silent dex (no dex needed, in the test job), and against the real dex a created login logs in with its subject, a duplicate, a static user's email, the 72-byte pair, the email's case, the cost bounds and the no-secret capture (the e2e job and `just dex-test`). Seven mutants of the module (the bool ignored, the static match removed, a wrong connector, the hash logged, the hash in `Other`, 71 bytes hashed, a timeout as `Other`) each failed at least one test, and so did two for review-r2's repair (dex's text kept in `Other`, dex's text logged).
- Where it's recorded: `crates/voidforge-server/src/dex/`, `crates/voidforge-server/proto/dex/`, `.github/scripts/gen-dex-proto.sh` and `check-dex-proto.sh`, `deny.toml`, `docs/versions.md`, the CI lint and e2e jobs and the justfile (`lint`, `dex-test`).

### D-073: `POST /register`: the invite, the cap, the username table and the half-done states

- Date and package: 2026-12-12, P6.3 (iteration 2, Phase 6; slice 59). Built by dev-build. The lead approved the proposal (slices/59-p6-3-register/PROPOSAL.md) at 14:39Z with four rulings, and review-r1's pre-build notes (C1 to C5) are folded in.
- Decision:
  - **The order.** The first refusal answers:
    1. The body: at most 4 KiB, `application/json`, exactly `invite`, `username`, `email` and `password` as strings. Otherwise 400 `malformed_body` with **one fixed message**: serde's and axum's text can quote a value, so neither is returned or logged (R1's C4).
    2. Whether registration is open.
    3. **The invite**, before any database read, hashing or dex call (Decision 6).
    4. Validation: username, then email, then password.
    5. **The cap.**
    6. The username's row.
    7. bcrypt and dex's `CreatePassword`.
    8. The row confirmed, then 201 `{"username": …}`.
  - **The invite** (Decision 5): `serve --register-invite` / `VOIDFORGE_REGISTER_INVITE`, never printed. Only its SHA-256 digest is kept, and a candidate's digest is compared with `subtle`'s constant-time equality. Comparing digests also hides the secret's length, which a slice compare would leak (R1's C1). **Unset, registration is closed**: 503 `registration_closed` with no Retry-After, and serve logs that at INFO. **Set but weak, serve refuses to start** (exit 2, before the database): fewer than 32 bytes, empty included, more than 1,024, or anything outside printable ASCII without spaces. The lead ruled this over R1's "treat as closed": an operator who set a secret meant registration to be open, so a quiet close would be graceful degradation. Wrong invites never count toward the cap, so only the secret's entropy bounds guessing. The check is length and charset, not entropy (`a` × 32 starts), so the secret must be generated, for example with `openssl rand -base64 32`; `deploy/RUNBOOK.md` says the same (QA's N1). The invite is read only from the body; the request span carries the route, never the URI (D-064). CI and local use the TEST-ONLY `test-only-invite-not-a-secret-0123456789ab`. `deploy/compose.images.yaml` passes the variable through only when it is set: unset stays closed, while an empty value would refuse to start.
  - **Validation.** Surrounding ASCII whitespace is trimmed from the username and the email; the password is never changed.
    - **username** (`invalid_username`): `^[A-Za-z][A-Za-z0-9_-]{2,19}$`. `you` and `unowned` are reserved in any case (phase6-ux §8). Stored as typed, unique ignoring case.
    - **email** (`invalid_email`): at most 254 bytes of printable ASCII without spaces, exactly one `@`, a local part of 1 to 64 bytes, and a domain of 1 to 253 bytes with at least two labels, none empty and none starting or ending with `-`. This refuses the empty and 5 MB values dex accepts (D-072). It goes to dex as given; dex lowercases it. **Known limit:** internationalized addresses are refused, which keeps one ASCII case rule on both sides. That includes their punycode form: a domain label starting with `xn--`, in any case and anywhere in the domain, is `invalid_email` (P6.4 QA's F1, the lead's ruling). Chrome submits `a@exämple.com` as `a@xn--exmple-cua.com`, which dex would store, but at login dex refuses the address as the person types it, and with no password reset the person would be stuck. The `invalid_email` copy already says non-ASCII addresses aren't accepted yet.
    - **password** (`invalid_password`): at least 8 characters (Unicode scalar values), at most 72 UTF-8 bytes, and **no control characters**, so no NUL either (R1's C5).
  - **The cap:** one global GCRA, in D-054's form with a period in milliseconds. `--register-per-minute` (1 to 60, default 6) and `--register-burst` (1 to 20, default 3). One slot is taken atomically under a mutex and never refunded. It is taken after validation and before the first database or dex work, so it counts every attempt that reaches the database, bcrypt or dex: username_taken, email_taken (hashed, then refused, QA's I2), the resolution calls and the successes. Wrong invites, closed answers, malformed bodies and validation failures do no expensive work and are not counted. Counting them would let one invite holder's typos spend everyone's slots and turn a useful 400 into a 429. The refusal is 429 `rate_limited`, with Retry-After set to the real time until a slot conforms (rounded up, at least 1). It logs at WARN at most once a minute.
  - **The username table** (`0005_usernames.sql`): `(issuer, subject)` primary key, the same key as `accounts` (the lead's ruling, which supersedes "subject alone"). It holds `dex_user_id` (a UUIDv7, unique), `username` (the rules as a CHECK, reserved names included), `reserved_at` and `confirmed_at`, with a unique index on `lower(username)`. That index closes the race Decision 4 accepted. **No email column**: dex holds it (data minimisation, ruled). The username is shown only to its owner this iteration (NOTES 12:48Z). `OWN_TABLES` gains it, so seeding a migrated database still treats it as Voidforge's own.
  - **The half-done states.** The dex user ID is chosen before dex is called (`DexClient::create_login_as`), so the row is written first, *pending*, with its subject. It is confirmed after dex creates the login.
    - **dex says taken** (either shape): the row is deleted, since dex certainly didn't create this ID. 409 `email_taken`.
    - **gRPC `Unavailable`**: 503 `unavailable`, row kept. The kept row holds the name until the grace has passed, so **Retry-After is the rest of the grace** (60 s less the time since the row was written, rounded up), and the message says the username stays held until then, never "retry shortly". If dex has no such login, a retry before then gets the in-flight 503 below; at Retry-After, the row is reclaimed and the retry succeeds (QA's F2). The lead ruled to keep the row and add no release-on-connect-refused path. **The outcome is uncertain** (corrected at the Phase 6 gate, R2's MEDIUM): a gRPC UNAVAILABLE isn't proof that dex didn't commit (tonic maps a keepalive timeout to it, and a reply can be lost after the commit), so the message says the login may or may not have been created and that a retry with the same details answers 201 if it was; it never says "nothing was created". The same person's retry resolves the kept row like any half-done one (201 via `VerifyPassword`; `tests/register.rs` `unavailable_after_dex_committed_is_honest_and_the_retry_is_201`, a fake dex that commits and then answers UNAVAILABLE, through the real route). No pre-send case is singled out.
    - **A timeout** (P6.2's `Unavailable` is split: `NoAnswer` is `DeadlineExceeded` or tonic's "Timeout expired"), the overall bound, or any other dex refusal: 500 `internal` ("may or may not; try logging in first"), row kept.
    - **The confirm failing after dex created the login**: 500, row kept.
    - **Confirm is idempotent for the row's own login.** It keeps the first confirmation's time and answers true whether this request or a collider's resolution (below) confirmed the row first. Without that, a collider that found the login in dex between dex's commit and the owner's confirm turned the owner's success into a 500 with a false ERROR (QA's F1, reproduced with a late-committing fake). Only a missing row is still a 500.
  - **Resolving a pending row** happens lazily, only when a reservation collides with it:
    - confirmed → 409 `username_taken`;
    - pending → dex's `ListPasswords` finds the row's user ID (no lookup by ID exists; at the pre-alpha's scale, listing is fine):
      - found, with the submitted email (lowercased) and `VerifyPassword` true → the same person's half-done registration: the row is confirmed, 201;
      - found otherwise → confirmed, 409;
      - not found and older than the grace → reclaimed (a conditional delete), then reserved again once;
      - not found and younger → 503 `unavailable` with Retry-After set to the rest of the grace, and a message that asks to retry after it;
      - dex down → 503 with Retry-After 5: nothing of this request's is held, and the message says the earlier registration it was checking may or may not have created an account (Phase 6 gate).
    - **The bounds:** the grace is **60 s**, and the whole of hashing plus `CreatePassword` sits under one overall bound of **20 s**: the wait for a blocking thread, bcrypt at cost 12, the 2 s connect and the 5 s request. That overall bound is well inside the grace, so a row whose registration is still in flight is never reclaimed (R1's probe). A row's age is measured by the database's clock.
    - **Known limits:** a dex that commits a timed-out `CreatePassword` more than 60 s late, after someone else has reclaimed the name, would leave two dex users with one username claim. `ListPasswords` lists every dex user, but only on a collision with a pending row. A pending row with a real login stays pending until a collision confirms it, which is harmless: it still holds the name.
  - **Codes** (the names dev-design's phase4-ux §6.1 rows carry, 51 codes in total):
    - new: `invalid_username`, `invalid_email` and `invalid_password` (400), `invalid_invite` (403), `username_taken` and `email_taken` (409), `registration_closed` (503);
    - reused: `malformed_body`, `rate_limited`, `unavailable`, `internal`.
    - Both of dex's taken shapes are `email_taken`. **`email_taken` tells an invite holder that an account exists for that email**; phase6-ux §4.2 accepts this disclosure, recorded here.
    - `/openapi.json` documents the path, its body (with bounds) and every answer. The route-parity check allows `/register`'s 503 without Retry-After, since only `unavailable` carries one.
  - **No secrets:** `RegisterRequest`'s `Debug` prints nothing. The invite and password are held in `Zeroizing`. Every `/register` message is fixed text. Logs carry outcome labels only: never the email, username, subject or dex user ID (D-047). The user ID is the subject's content (`sub` is base64url of the proto `{user_id, "local"}`), so logging it would log the subject. R1-1 on e0b3bda found it in the created, resumed and reclaimed lines and in dex's "created a login" line; the lead ruled to drop it from all of them, which keeps D-047 unamended. Whether operators need a correlator (a keyed hash, as D-054's limiter does) is for P7.2's evaluation to decide. The no-secret test drives all three registration lines and asserts that the log holds no created login's ID or subject and no hyphenated UUID at all. The resolution's `VerifyPasswordReq` (generated, with a `Debug` that would print the password) is never formatted.
  - **Dependencies:** sha2 0.11.1 and subtle 2.6.1, direct in voidforge-server. Both were already in the tree (sqlx-postgres, bcrypt), so there is no new crate or duplicate (`cargo deny check bans` passes).
  - D-054's per-player limits and the web's session cap are unchanged; `/register` takes no `Player`. Per-IP limits stay with the deployment plan (D-070).
- Proof (slice 59; scratch project vf-p63; the owner's stack stopped and untouched, and the dex image built under a scratch tag, never `voidforge-dex:local`): see PROOF.md.
  - `tests/register.rs`, through the real route and layers with a fake dex and an in-memory store, stages every answer and half-done state, R1's late-committing dex and the no-secret capture.
  - `tests/database.rs` covers the table's constraints by effect and concurrent reservations.
  - `tests/dex_grpc.rs` covers the resolution calls and multibyte passwords at both bounds against the real dex.
  - `tests/cli.rs` covers the weak invite and the cap's flags.
  - The e2e job's `register-check.py` registers through serve, logs in through dex and joins on the first `/players/me`. e2e.sh then greps serve's log for the invite and the password.
- Where it's recorded: `crates/voidforge-server/src/register.rs`, `src/dex/mod.rs` (`create_login_as`, `email_of`, `verify`, `NoAnswer`), `crates/voidforge-store/migrations/0005_usernames.sql` and `src/usernames.rs`, `crates/voidforge-api-types/src/{error,register,lib}.rs` and `openapi.json`, `crates/voidforge-web/src/messages.rs` (the copy from phase4-ux §6.1), `.github/scripts/e2e.sh` and `register-check.py`, `deploy/compose.images.yaml`, `docs/versions.md`.

### D-074: the registration page

- Date and package: 2026-12-12, P6.4 (iteration 2, Phase 6; slice 60). Built by dev-build to dev-design's phase6-ux §1, §2, §4, §5, §7 and §9, with dev-design's 17:08Z addendum. The lead approved the proposal (slices/60-p6-4-register-page/PROPOSAL.md) at 17:10Z with two rulings (Q1, Q2 below).
- Decision:
  - **`GET /register`** shows the form; `?invite=X` fills the invite field (decoded, every other parameter ignored, an empty value an empty field). The invite isn't checked on GET (§2.3: that would be a free oracle outside the cap). A logged-out GET reads the session and writes nothing, so it makes no session.
  - **`POST /register`** reads the four fields as typed (a missing one is empty) and makes exactly one `POST /register` to the API. The web adds no rules and trims nothing (§2.2). The form body is capped at 16 KiB (`MAX_REGISTER_FORM_BYTES`); past it, axum's 413 and no call.
    - **201**: a 303 to `/`, which shows "Your account is ready…" once. The line is a session mark (`REGISTERED_KEY`, holding `true`), never a URL (D-060), taken only by a logged-out `/`. A new session for it is admitted within the store's cap, as a login attempt is; with the store full the mark is skipped, since it's a courtesy and the login exists.
    - **A refusal**: the form again at **the API's status** (400, 403, 409, 429, 500, 503), the line `<strong>{copy}</strong> (code)` between the intro and the form, the username and email kept, the invite kept except after `invalid_invite`, and **never the password** (§4.3). `email_taken`'s "log in" links to `/login`.
    - **`unavailable`'s copy** (corrected at the Phase 6 gate, R2's MEDIUM; phase6-ux §4.2): "Registration couldn't be confirmed, so your account may or may not exist. Try logging in first; if that doesn't work, try again in {N} seconds with the same details." It no longer says this attempt didn't create an account. Retry-After (up to 60 s) and the kept row are unchanged.
    - **The web's own states** (§4.4), at 502, fields kept: a connect error says the account wasn't created; a timeout or a failure after connecting (D-059's `Unreachable::Timeout`/`Other`) says it may or may not have been, since the request may have reached the API; an unexpected status, a code `/register` doesn't send, a 200, or an unreadable body uses the unexpected copy.
    - **The web's 10 s bound sits inside the server's 20 s one** (Phase 6 gate, R1 G-N1): the web calls `/register` with `API_TIMEOUT` (10 s), while the server's create bound is 20 s and a collision can run two 10 s lookups. With a slow dex, the web shows its own no-answer copy ("may or may not have been created; try logging in first") while the server may still finish, leaving the row pending mid-create. That is P6.3's half-done state, so the copy stays true and no state is wrong: the owner's login or same-details retry resolves it (201), anyone else gets 409 or, after the grace, a reclaim.
    - **Logged in** (any login in the session, expired or not), either method: a 303 to `/` with "You're already logged in…" in the one-shot banner, and nothing is sent (§1.6).
  - **The client** (`Api::register`) sends no token. It has `/register`'s own table: success is **201**, and only the 11 codes its OpenAPI names, each at its own status, are refusals; anything else is `UnexpectedStatus`. Other routes are unchanged (200; any code at its status).
  - **Retry-After, per route** (the addendum; P6.3 QA's F2): `/register` keeps it up to **60 s** (`REGISTER_MAX_RETRY_AFTER_SECS`, P6.3's `GRACE`) on 429 and 503, because the server holds the username for that long after a dex failure and a retry before then fails. Every other route keeps D-059's 30, the game routes' server maximum. The page names the wait as given ("in 60 seconds"; "in a moment" at 2 or less or none) and passes the header on.
  - **Copy:** §4.2's column and §4.4's three lines are `messages::register_copy` and `for_register`, a function of their own rather than a third `Context`, since none of `for_error`'s page kinds (retry page, login, banner) applies to a form. `messages::copy` stays exhaustive. `tests/copy.rs` checks them against `fixtures/register_copy.json`, extracted from phase6-ux by `extract_register_copy.py` (as `extract_copy.py` does for phase4-ux; its 51 codes are unchanged).
  - **The frame's name** (§5): `Logged in as` the `name` claim (the username), then the email, then `you`. It shows only in the viewer's own frame; no view another player reads changes. The page snapshots change in that line only.
  - **No secrets** (R1 C1's carry): the handlers' spans record no field (`skip_all`), there's no request-URI span or trace layer, and the outcome lines log only the status and code. The invite lives in the request and the field's value; the password only in the request. `tests/logs.rs` sends a distinctive invite and password through the GET's query string, a 403, a 409, a 400 and a 201, and finds neither in the log at TRACE (reqwest and hyper included), in any `Location`, or in the session record the 201 made; the password in no page, and the invite only in its field and never after `invalid_invite`. Four mutants each fail it: a `trace!` of the GET's query, a `debug!` of the POST's body, the invite in the 303's URL, and the password echoed into a refusal's field.
  - **No form key and no CSRF token on this form.** The reasoning, for R2:
    - *What a cross-site POST can do.* Another site can make a visitor's browser post the form. `/register` uses no credential of the browser's: the web's call to the API carries no token or cookie, and the API sees the web's address, not the visitor's. So the post can only do what the attacker can do by posting to the web, or to the API, from their own machine. Without the invite it's a 403 that touches nothing; with it, the attacker could register directly anyway. It can't log the visitor into anyone's account (no login happens here; dex's login has its own state and nonce, D-057).
    - *Why SameSite=Lax doesn't matter for it.* The cookie protects what a session authorizes. A logged-out form's post authorizes nothing, so withholding the cookie changes nothing. For a logged-in visitor, Lax *does* withhold the cookie on a cross-site POST, so it arrives as logged out and is handled as above.
    - *The logged-in rule* (refused before any call, a 303 home) is §1.6's UX for a same-site visitor, not a security control.
    - *Why no form key:* a key needs a session for every logged-out visitor who opens the form, which `GET /register` deliberately doesn't make (the store is capped, D-057's R1-1), and it would protect no authority. A double submit is the API's case: the second answer is 503 `unavailable` (in flight) or 409, and both copies say to try logging in first (§4.2).
    - **Known limit:** because Lax withholds the cookie on a cross-site POST, a 201 there starts a *new* session for the one-shot mark, and its Set-Cookie replaces a logged-in visitor's cookie: a forced logout. It needs the invite, and spends a registration, a fresh username and email, and a cap slot each time; the visitor logs in again. Recorded, not designed around. If it's ever wanted, the fix is one line: skip the mark when the request says `Sec-Fetch-Site: cross-site`.
  - **Q1, ruled a known limit:** a field past the API's 4 KiB body (only a deliberate paste reaches it: the fields' own bounds are 20, 254 and 72 bytes) comes back as `malformed_body`, whose copy says it's a bug in the web client. A web-side length check would break §2.2's "the web adds no rules".
  - **The smoke walk** (D-062): `web-login.py` step R runs phase6-ux §9's steps 2 to 7 with `--invite` (e2e.sh passes its TEST-ONLY invite): the empty and invite-link forms; a wrong invite (403, the invite emptied, the rest kept, no password, the wrong invite nowhere in the page); the right one (303, then the ready line); the same again (**409 `username_taken`**: P6.3 reserves the username before dex is called); a dex login with the new email and password to "Your empire", "Logged in as {username}" and the welcome note, then **the forms' MVP loop as the new player**; and logged in, `/register` is a 303 with the already-logged-in line. Step 10 also checks the web's log for the invite, the password and the wrong invite. e2e.sh seeds **4** players' room (alice, bob, the walk's and register-check's). Step 1, the landing page, is P6.5's (D-075).
- Proof (slice 60; scratch project vf-p64 on the standard ports, granted by the lead; the dex image built as `vf-p64-dex:ci`, never `voidforge-dex:local`; the owner's stack stopped and untouched): see the slice's PROOF.md. `tests/register.rs` stages every answer of §4.2 and §4.4 through the API stand-in; `tests/client.rs` the 201, the per-route table and the Retry-After caps; `tests/copy.rs` the copy; `tests/logs.rs` the no-secret test; the e2e job the walk.
- Where it's recorded: `crates/voidforge-web/src/{api,messages,pages,routes,session}.rs`, `tests/{register,client,copy,logs,login}.rs`, `tests/fixtures/{extract_register_copy.py,register_copy.json}`, the page snapshots, `.github/scripts/web-login.py` and `e2e.sh`.

### D-075: the landing page

- Date and package: 2026-12-12, P6.5 (iteration 2, Phase 6, its last package; slice 61). Built by dev-build straight to dev-design's phase6-ux §3, §7 and §9 step 1, without a proposal (the build matches §3; the lead agreed at 18:16Z).
- Decision:
  - **The logged-out `/`** (and every logged-out page at its own URL, §4.6 E4) is the landing page: `<h1>Voidforge</h1>`, §7's three paragraphs, `<h2>How to start</h2>`, the fourth paragraph, then `Register · Already registered? Log in`. **Register** links to `/register`; **Log in** to `/login`, with `next` kept as before. Plain `<p>`, links, no form, no new dependency. `<title>` stays `Home – Voidforge`.
  - **The one-shot notices** (expired login, logged out, expired form, not logged in, and P6.4's registered line) now sit **above the `<h1>`**, as §3.1's drawing places them; before, they were below it. Flagged for dev-design's capture review.
  - The fast-rules line and the `/rules` read (D-059) are unchanged: the line sits above any notice, as the frame puts it on every page. The logged-in `/` is unchanged.
  - **Known limit, kept** (dev-design): a closed environment still offers Register; the form answers honestly.
- Tests: `tests/pages.rs` `logged_out_home_is_the_landing_page` (the copy, the links, only `/rules` read, no session, the notice above the `<h1>`) with four snapshots (`landing`, `landing_fast`, `landing_logged_out`, `landing_registered`); `tests/copy.rs` `the_landing_page_s_copy_is_phase6_ux_section_7`, against §7's landing rows, which `extract_register_copy.py` now extracts into `register_copy.json` too.
- **The smoke walk** (D-062, D-074): `web-login.py` step R now starts at §9's step 1: the logged-out `/` is the landing page with its `h1` and `h2`, links to `/register` and `/login`, and no session. Step 2 follows its Register link; step 4 checks the ready line is above the landing's `<h1>`; step 6 follows that page's Log in link to dex.
- Where it's recorded: `crates/voidforge-web/src/pages.rs`, `tests/{pages,copy}.rs`, `tests/fixtures/{extract_register_copy.py,register_copy.json}`, the snapshots, `.github/scripts/web-login.py`.

### D-076: version info: the build identity, /version and the trace resource

- Date and package: 2026-12-12, P7.1 (iteration 2, Phase 7, its first package; slice 62). Built by dev-build to the lead's ruling (slices/62-p7-1-version-info/RULING.md) on the proposal (PROPOSAL.md beside it), which answered the SPEC's questions and R2's pre-build concerns (prebuild-r2.md).
- Decision:
  - **One identity per build**, fixed at compile time by `voidforge-telemetry/build.rs` and read as `voidforge_telemetry::BUILD`:
    - `build` is `VOIDFORGE_BUILD` (CI: `<branch>.<run number>`, the PR's head branch else the pushed ref, with characters outside `[A-Za-z0-9._-]` turned into `-`), else `local`;
    - `commit` is `VOIDFORGE_GIT_SHA` when it is a full lowercase 40-hex commit, else `git rev-parse HEAD`, else `unknown`.

    An invalid value falls back with a cargo warning, and nothing fails the build. **On a pull request the commit is the merge commit CI checked out and built**, not the PR's head (the lead's ruling 1): `/version` and the image's label both describe what the binary contains. CI takes it from `git rev-parse HEAD` in the checkout (`.github/scripts/build-identity.sh`), never from the event's SHA. Uncommitted edits aren't marked, as with the engine build.
  - **Never stale:** the script reruns when either variable changes. When it asks git, it also reruns when HEAD, the branch ref HEAD names, or `packed-refs` changes, each resolved with `git rev-parse --git-path`. In a git worktree (`.git` is a file), that gives the worktree's own HEAD and the common dir's refs (the lead's worktree check). It also reruns when `GIT_DIR` or `GIT_CEILING_DIRECTORIES` changes. When git finds no repository, it watches where the checkout's `.git` would be. Without these, a build that once couldn't ask git kept saying `unknown` after git could answer: the rebuild test caught it, and `voidforge-store/build.rs` had the same gap and gets the same fix.
  - **The engine build keeps its interface** (D-035; the lead's ruling 2 on R2's review):
    - `voidforge-store/build.rs` accepts what it accepted before, ASCII alphanumeric up to 40 characters, and its git fallback is still `git rev-parse --short=12 HEAD`.
    - **The one intended change:** the value is the first 12 characters of the accepted input. CI and the images now pass the full commit, so this keeps the engine build per commit: a full commit gives `0.1.0+<its first 12>`, which is what the base CI gave for that commit (it passed `${GITHUB_SHA::12}`).
    - An input of up to 12 characters gives exactly the base's value. That includes the 12 the old CI and `just images` passed.
    - **Withdrawn: QA's N1**, which would have narrowed the store to telemetry's rule (lowercase 40-hex). R2 showed that would turn the established 12-character input into `unknown`.
    - **Known limit:** a hand-set `VOIDFORGE_GIT_SHA` that the store accepts but telemetry doesn't (uppercase, or shorter than 40) gives `unknown` in the build identity and its first 12 characters in the engine build. CI and `just images` can't produce one, since both pass `git rev-parse HEAD`, and telemetry's `unknown` is honest about it.
  - **The release** is `VOIDFORGE_RELEASE`, read once at startup by `telemetry::init`; changing it rebuilds nothing. Unset, empty or only spaces means none. Anything other than at most 64 bytes of `[A-Za-z0-9._+-]` **refuses startup** with a usage error naming the variable, exit 2 on every binary (ruling 2).
  - **The resource:** one resource, shared by traces and metrics as before. It holds the SDK's defaults (`telemetry.sdk.*`, `OTEL_RESOURCE_ATTRIBUTES`), then `service.name`, then:
    - `service.version`: the release when set, else the build;
    - `voidforge.build` and `voidforge.commit`;
    - `voidforge.release` when set.

    Ours win over the same keys from the environment. The keys are our own (ruling 4). The semconv `vcs.ref.head.revision` / `vcs.ref.head.name` keys are the later migration path, once they leave development status.
  - **`GET /version`** on the server and the web: public (no token, no session), `Cache-Control: no-store`, JSON `{"service", "build", "commit", "release"}`. `release` is always present and `null` without one. Nothing else is exposed: no host, path or environment value beyond the release.
    - The server's route is in the route table and OpenAPI (`VersionView` in api-types; 200 and the layers' 500), never rate limited per player, and its body is built once at start. It answers once serve is listening, after recovery.
    - The web's reports the web's own build, not the server's (two images), and touches neither the session nor the API.
  - **`--version`** on every binary: `voidforge-web main.482 at a1b2c3d`. The server and the replay tool add ` (engine 0.1.0+<12 hex>)`, since their `--version` printed the engine build before.
  - **The images:** `VOIDFORGE_GIT_SHA` and `VOIDFORGE_BUILD` are build args declared after cargo-chef's dependency cook, so a new commit or run invalidates only the final build layer. Both final stages carry the labels `org.opencontainers.image.revision` (the commit), `.version` (the build) and `.source` (the repository); there's no build-time label. Unset, they're `unknown` and `local`, as the binaries say. `just images` passes the checked-out commit and build `local`. CI passes the checkout's commit and its `<branch>.<run>`.
- Tests and proof:
  - `voidforge-telemetry`: the version rules, with sentinel builds (display, the fallback, the release unset, set, empty and invalid, `service.version`). `the_exported_resource_carries_the_version` decodes the trace **and** metrics exports the SDK actually sent to a fake collector, with the release unset and set, and checks `service.name`, every key above, and that `telemetry.sdk.name` survives.
  - The routes: `routes.rs` `the_version_is_public_exact_and_joins_nobody` and the web's `tests/version.rs`, with sentinel identities distinct from the compiled build. Parity: the contract test, the declared-statuses snapshot, the HEAD and rate-limit tables.
  - `.github/scripts/test-build-identity.sh` (the lint job) builds the web and reads `--version`, without a clean between steps:
    1. two sentinel identities;
    2. no git and no variables (`local at unknown`);
    3. git back (the checkout's commit, never a cached `unknown`). Before it, the engine build: the store's build script compiled alone and run over a table of inputs, each with the base's value and today's. With `BASE_REV=2f10d33` the script also compiles the base's own build script and checks the base column against it; every row matched. Then the replay tool's `--version` for a full commit;
    4. then, in a fresh git worktree on a branch of its own, its HEAD, and after an empty commit on that branch, the new commit.

    **The worktree's branch:**
    - It has a random name, and the script refuses to run if a branch by that name exists.
    - Cleanup deletes the worktree and branch only after `worktree add -b` has created them (R2's MEDIUM), so the script never deletes a branch it didn't make.
    - `--self-test` (the lint job) checks this in a disposable repository: a pre-existing branch with the chosen name survives, and an early failure leaves every branch and worktree as it was. A mutant with the old unconditional cleanup deletes the branch and fails.

    A mutant without the `GIT_DIR` and missing-`.git` reruns fails step 3. The worktree builds into its own target directory: cargo names a workspace crate's artifacts the same whatever the checkout's path, so two checkouts sharing a target directory overwrite each other with files newer than either's sources.
  - `.github/scripts/check-otlp-resource.py` runs a binary's telemetry check against a stdlib fake collector and decodes its protobuf export's resource. The e2e job runs it for the cargo-built server, web, bots and replay, with and without a release, against the job's own identity.
  - The images job (`images-compose.sh` step 2b):
    1. each running container's `/version` equals its image's revision and version labels, with a null release (`check-version.py`, which compares the running binary with the label, never two copies of a build argument);
    2. both are recreated with `VOIDFORGE_RELEASE` set and no rebuild, and report it from the same image IDs;
    3. each image's own export carries the label's commit and build.
  - `check-images.py` requires the labels in both stages, the args after the cook, full-commit callers, and a full revision on the built images. `just trace-check` (`verify_trace.py`) also checks that the Tempo trace's resource names the build that binary's `--version` reports.
- **Dependencies:** `opentelemetry-proto` (gen-tonic-messages, trace, metrics) and `prost` become dev-dependencies of `voidforge-telemetry`, for the decoding test (ruling 3). Both were already in `Cargo.lock` through opentelemetry-otlp at the same versions and features, so the lock gains only the two edges and `deny.toml` needed nothing new (`cargo deny check`: advisories, bans, licenses, sources ok). Nothing is added at runtime.
- **The rebuild cost of a commit** (a local dev build of server, web, bots and replay after an empty commit, in a worktree):
  - before, store, host, server and replay recompiled (6.1 s);
  - after, those four plus telemetry, web and bots (2.5 s, on a warmer machine).

  The crate lists are the firm part; the times are noisy. core, rules, worldgen, api-types and every external crate stay cached. In CI every build is fresh anyway.
- **Not done here** (P7.2's evaluation, SPEC NOTES 19:25Z): check_otel's bare OTLP connect (R1 N-pre) sits next to the telemetry check this touches, but is unchanged.
- Where it's recorded: `crates/voidforge-telemetry/{build.rs,src/version.rs,src/lib.rs}`, `crates/voidforge-store/build.rs`, `crates/voidforge-api-types/src/version.rs` and `openapi.json`, the `/version` routes in `voidforge-server/src/api/mod.rs` and `voidforge-web/src/routes.rs`, each binary's `main.rs`, `dockerfiles/Dockerfile`, `deploy/compose.images.yaml`, `.github/scripts/{build-identity.sh,test-build-identity.sh,check-otlp-resource.py,check-version.py,check-images.py,images-compose.sh}`, `deploy/verify_trace.py`, `.github/workflows/ci.yml`, `justfile`, `deploy/RUNBOOK.md` ("Which build is running") and `deploy/README.md` (Telemetry), and `docs/versions.md`.

### D-077: the telemetry evaluation, its gap list and its log-cut list

- Date and package: 2026-12-12, P7.2 (iteration 2, Phase 7; slice 63). A written report with no code, by dev-qa, to the lead's ruling on its outline with R1's pre-work bars (S-1, S-2, S-7, D-1, D-2, D-4, L-1, L-3). **The owner agreed on 2026-12-14** (the plan's only owner gate in iteration 2): the gap list (31 gaps into P7.3 to P7.6e; G1.4 and the deployed parts of G6.5 and G6.6 go to the deployment plan), the log-cut list as written (D1 to D11, N1′ to N5′), and 3 or 4 local Grafana alert rules in P7.5 (pipeline or serve absent, world behind, 5xx rate), knowing they notify no one until the deployment plan.
- Decision:
  - **"Diagnosable"** means R1's a–e (something is wrong, the component, the cause class, the scope, start and end), judged in two columns: the operator today (Grafana, stderr, exit codes, dex's and Postgres's container logs) and Grafana alone (the Phase 7 gate's rule).
  - **Every scenario is restageable** from a recipe in `docs/telemetry-evaluation/staging/`, on the scratch compose project `qa-p72` (`deploy/compose.yaml` plus an override that tags dex `qa-p72-dex:ci`). The Phase 7 gate and every P7.3–P7.6 done-when restage those recipes.
  - **The packages after P7.2** are rewritten from the gap list: P7.3 (logs over OTLP and the failures that leave nothing in Grafana), P7.4 (the log-cut list and one field convention), P7.5 (dashboards), and P7.6a to P7.6e (API and registration signals; host progress and timing; database calls and pools; Postgres and dex in the stack; replay verification). A restart policy and the deployment's database health are recorded for the deployment plan.
  - **G2.3, decided by the lead (ruling 2, after R1's review):**
    - P7.3 adds a bounded flush of traces, metrics and logs before every fatal exit (exit 4 and exit 6 at least), with a time bound so a dead collector can't hold the exit. Without it, the Phase 7 gate couldn't pass s1 iv, s2 (b) or s7's recovery failure.
    - D-065's fence is kept: before the flush starts, the host has stopped appending and the lock-loss ERROR is logged, and the flush writes nothing to the database. A mutant that appends during the flush must fail.
    - The lock watch also says which of its two causes it saw (G2.5, P7.4): this process wasn't running, or Postgres didn't answer.
    - **G7.1's root cause** (dev-build): the lock watch's in-flight query holds a clone of the `serve` span, which `Held::drop` forgets with the watch, so every exit after the lock that doesn't release it loses `serve`. P7.3 fixes the span's lifetime (the watch outside the span; recovery and start instrumented), not only the flush.
  - **The staging scripts** under `docs/telemetry-evaluation/staging/` are staging tools: CI classifies them as docs, and no lint runs on them.
  - **The carries:**
    - N-pre: check_otel's OTLP check uses the HTTP/2 preface (P7.3).
    - N2: a registration refusal counter by code, plus a once-a-minute WARN.
    - I1 stays open and is answered by dex's own ERROR lines, shipped with emails and usernames dropped at the collector, plus a `dex_unknown` outcome. There are no new serve labels.
    - R1-1: no registration correlator now; route plus time suffice at this traffic.
    - N1: dex's logs are never shipped as they are.
- Where it's recorded: `docs/Telemetry Evaluation.md`, `docs/telemetry-evaluation/staging/`, the plan's Phase 7 rows. The raw evidence stays in the slice's `proof/`.

### D-078: logs over OTLP, every exit in Grafana, and the write fence

- Date and package: 2026-12-14, P7.3 (iteration 2, Phase 7; slice 64). Built by dev-build to the lead's ruling (slices/64-p7-3-logs-otlp/RULING.md) on the proposal beside it, which answered the SPEC's questions and R2's seven pre-build concerns (prebuild-r2.md). Gaps G0.1, G0.3, G1.1, G2.3 and G7.1 of the telemetry evaluation (D-077).
- Decision:
  - **Logs over OTLP** (`opentelemetry-appender-tracing` =0.33.1, the one new crate) to `<endpoint>/v1/logs`, beside traces and metrics, on the same resource. The OTLP logs carry exactly the events stderr shows (the same `Quieting` filter), minus the exporters' own crates (`opentelemetry*`, `tracing_opentelemetry`, `hyper*`, `h2`, `reqwest`). Each record has the trace and span ID of the span it is logged in, by tracing-opentelemetry's context activation. Outside every span it has none. stderr is unchanged. Nothing ships dex's logs (P7.6d). The batch uses the SDK's defaults: a queue of 2,048 that drops when full, so recording never waits. Queue drops aren't counted (a known limit).
    - Where a line lands: a request's lines are in its `api.request` trace. The host's own lines are in its `host.turn`, a trace of its own that links to each command it carried (D-064). Grafana's Loki `trace_id` field opens the trace, and Tempo's traces-to-logs opens the lines: otel-lgtm 0.36.0 provisions both, so nothing under `deploy/` changes.
  - **G1.1:** `service.instance.id` is one v7 UUID per process, generated once, on the one resource all three providers share. It names a start and nothing else.
  - **G0.1:** every exporter is wrapped, and its export results, never the SDK's diagnostics (`internal-logs` stays off), decide per signal:
    - the first failure after a success logs WARN `telemetry export failed` (`signal`, `count`, `error`) at once;
    - while it keeps failing, at most one WARN a minute, `count` being the failures since the last line;
    - the first success logs INFO `telemetry export recovered` (`signal`, `failed`, `outage_ms`). Inside the minute it is held, never dropped: **a timer of its own reports it when the window ends** (R2's M1, the lead's RULING-3), unless an export after the window or the exit's flush does first. Before the timer, a signal gone quiet after its recovery, as a logs signal with no new lines, never reported it. The timer is one sleeping thread per signal at most, started only while a recovery is held. It ends once the recovery is said, or when a new failure takes it back. The window is injectable for tests.

    A line is decided on the exporter's thread and logged on a thread of our own. The SDK suppresses telemetry on its export threads, so a line logged there would reach stderr and never Loki. Logging only enqueues, so nothing recurses. **While a collector is stopped, its WARN reaches stderr live and Loki only if its batch survives**; the recovery INFO, with the outage's count and length, always reaches Loki.
  - **Every exit of `serve` (G2.3, G7.1; the lead's Q-A to Q-D):** `serve::run` owns the exit. It closes the `serve` span, flushes traces, metrics and logs (`Telemetry::flush_for_exit`: `force_flush` per signal on its own thread, never `shutdown`), and calls `std::process::exit` with serve's own code.
    - **`EXIT_BOUND` (3 s)** bounds all of it, from the moment the exit is decided (for a lost lock, from its detection, the fence's wait included). A flush still running then is abandoned: `telemetry not delivered within 3 s; exiting <code>`. A refused export fails fast with the delivery error. Neither changes the code (D-064).
    - A signal during the flush ends it at once (tokio keeps the signals for the process, so the wait is selected on the control runtime).
    - Exit 0 goes the same way (Q-B) and still delivers its last batch.
    - The exit flush logs what G0.1's window held back, flushes, then logs what the flush itself showed (an outage's first success) and flushes the logs again, inside the bound.
  - **The `serve` span's lifetime (G7.1):** the lock watch is now a task on the control runtime. sqlx wraps each query in the span current when it starts. A watch polled inside `serve` held a clone of it in the query left in flight, and `Held::drop` forgot that, so `serve` was never exported after any exit that didn't release the lock. Entering `Span::none()` doesn't help: it is a no-op, so the current span stays `serve`. A task is polled outside every span. Dropped without `release`, the task keeps running, so the lock stays until the process ends (D-065). `recover_universe` and `start` run under `serve`, so their errors are its events and their lines carry its trace.
  - **The write fence (D-065 amended; R2-1):** `voidforge_store::fence::WriteFence`, passed to the host's `PgLog` (`PgLog::fenced`).
    - Both of the host's writes, `append` and `write_snapshot` (now a transaction), hold a guard from before their first statement to their end, and check the fence again just before `COMMIT`. A write that finds it closed rolls back with `LogError::Fenced`, whose text starts `fenced:`, so the host's stop line isn't read as a database fault.
    - On a lost lock, `serve`:
      1. closes the fence at once;
      2. logs the ERROR;
      3. waits at most **`FENCE_BOUND` (1 s)** for writes in flight, then logs `writes fenced: no append or snapshot in flight` and runs the bounded flush.
    - If a write is still in flight after the bound, it logs `writes not fenced within 1 s …; exiting without the telemetry flush` and exits 6 at once, as before. The flush itself makes no Postgres call: the telemetry crate has no database dependency.
    - The phases that can lose the lock: recovery (no host yet), **start (now selected against the lock too)**, serving, the drain, the host's join and the final check.
    - **Known limits** (the lead's ruling):
      - **The residual window:** a write whose pre-commit check passed just before the fence closed still commits while the fence waits. Before P7.3 the same commit raced the exit. The fence narrows that, since a write not yet at its check rolls back, and widens nothing.
      - **The API stays up until the exit, for reads only** after a lock lost while serving (Q-C): the runtime and the drain's sender are kept. Reads answer from memory for at most 3 s, no staler than the up to 5 s before the watch notices.
      - **R2's M2 (the lead's RULING-3):** before this repair only the host's log was fenced, so a `POST /register` during the held flush could reserve a username and create a dex login, and a first sight could create an account. Now:
        - **The gate:** `api::fenced`, the outermost layer of the router, answers every request but GET, HEAD and OPTIONS with 503 `unavailable` ("the server is stopping; …", Retry-After 5) once the fence is closed. No route escapes it.
        - **The account store is fenced too** (`PgAccounts::fenced`, beyond the ruling's gate, which by itself couldn't meet its own probe): every authenticated request, a GET included, creates its principal's account on first sight. The insert holds a guard and checks the fence before its commit, so after the fence closes a known player still reads while a new one gets the same 503.
        - **Registration and account writes already in flight** when the fence closes aren't waited on. An exit in the middle of one is a crash, and D-073's half-done states recover it: the pending username row is reclaimed or confirmed on retry. An accepted limit.
  - **The plan's P7.3 done-when was amended** (QA's Q1, the lead's RULING-2): it said scenario 0's stop shows the export WARN in Loki. A collector that is down can't receive the WARN live, and its batch dies with the outage, as restaged. It now reads: the WARN on stderr at once, and its recovery in Loki with the outage's signal, count and length, which carries what the WARN would have.
  - **G0.3:** `verify_stack.py`'s OTLP/gRPC check sends HTTP/2's preface and needs a SETTINGS frame back (type 0x4, stream 0, a length that's a multiple of 6), bounded, the same probe as dex's gRPC. A paused collector's port still accepts a bare connect.
- Tests and proof:
  - The store's fence: unit tests, plus against Postgres a closed fence refusing both writes and a write blocked mid-INSERT rolling back. The mutant without the pre-commit check fails.
  - `serve`, against Postgres and `voidforge_telemetry::testing::collector`, a fake collector that decodes the three signals and can answer, hold, hang or refuse:
    - a recovery failure's error `serve` names the record;
    - a bind failure's error `serve`, with the lock kept through the held flush and `serve` closed before it;
    - the fence at a held flush (the order of ERROR, fence and flush; a command during the hold gets a 5xx and nothing is written; the ERROR as a log record under `serve`);
    - an append in flight rolling back;
    - a fence not established in time exiting at once without a flush;
    - a lock lost while recovering;
    - hung and refused collectors bounding exit 4 and exit 6;
    - a signal ending the flush;
    - the clean exit still delivering;
    - a request's line in its trace and the host's on its linked turn;
    - an outage warning per signal on stderr, its recoveries reaching the collector;
    - two processes, two instance IDs.
  - The telemetry crate: the watch's rules, log correlation, the OTLP filter, a 100,000-line flood at a hung collector, and the resource on all three signals.
  - R2's M1 and M2: a held recovery reported by its timer with no later export, and a renewed failure cancelling it; during a held lock-loss flush, `POST /register` and a first-sight GET get 503, with accounts, usernames and dex (a listener counting connections) untouched while a known player still reads; a closed fence refusing a new account and still finding an old one. The host's "fenced" stop line is now proven by the in-flight append test, since the gate keeps `/commands` from the host.
  - Each of these mutants was run and fails its test:
    - the store without its pre-commit check;
    - the host's log unfenced;
    - no fence before the flush;
    - a flush despite an unestablished fence;
    - the watch polled under `serve`;
    - recovery not under `serve`;
    - an unbounded flush wait;
    - no signal during the flush;
    - context activation off;
    - the OTLP logs' filter dropped;
    - no rate limit;
    - a constant instance ID;
    - a bare-connect h2 probe;
    - no recovery timer (M1);
    - no gate, and the account store unfenced (M2).

    The h2 probe's test is `test-verify-stack-h2.py`, in the lint job.
  - **Start's lock loss isn't staged by a test:** its reads can't be told apart from recovery's from outside.
  - The restaging on a scratch compose project is in the slice's PROOF.md.
- Where it's recorded: `crates/voidforge-telemetry/src/{lib,watch,testing}.rs`, `crates/voidforge-store/src/fence.rs`, `crates/voidforge-server/src/serve.rs`, `deploy/verify_stack.py`, `deploy/README.md` (Telemetry), `deploy/RUNBOOK.md` (When serve stops).

### D-079: log hygiene: one event, one line, one field convention

- Date and package: 2026-12-15, P7.4 (iteration 2, Phase 7; slice 65). Built by dev-build to the lead's ruling (slices/65-p7-4-log-hygiene/RULING.md) on the proposal beside it, which answered the SPEC's questions and R1's pre-work (prework-r1.md). It works through D-077's log-cut list (D1 to D10, N1′ to N5′; N4′ was P7.3's, D11 is P7.6d's).
- Decision:
  - **The convention (L-4).** One event is one line. Its message is a fixed string literal, so a query by message finds every occurrence. What varies goes in fields: `cause` and `outcome` from closed lists, `player` as the player's UUIDv7, `operation`, `count`, `elapsed_ms`, and `error`. No tracing line has an `eprintln!` copy; stderr shows the tracing line itself.
  - **The checked `error` (D4, G6.4).** `voidforge_store::checked::Checked` renders a sqlx error for a log: a database error as Postgres's `message()` and its SQLSTATE (`too many clients already (SQLSTATE 53300)`), never its DETAIL (which can hold a row's values), its position (` at line N`) or the statement; an I/O error as the OS's text; a refused setting as a fixed sentence. Every store error type uses it.
    - **A refused start connect says why**, not "pool timed out": `open_universe` bounds the pool's acquire (30 s, sqlx's own retry window), and on a timeout makes one direct connect, bounded at 5 s, to learn the reason: `the database refused the connection: <Postgres's message (SQLSTATE)>` or the OS's `Connection refused`, else `the pool timed out; a direct connect then succeeded` or `… didn't answer within 5 s`.
    - **The database role in an error (`password authentication failed for user "voidforge" (SQLSTATE 28P01)`) is not personal data:** it names the deployment's role, not a person. The URL and its password are never printed.
  - **`serve` stops with one line (D1, D1′).** `fail` logs ERROR `serve stopped` with `exit` (the code's name: usage, refused, input, unclean), `cause` and `error`. The closed `cause` list, each asserted by a test except where noted:
    `usage`, `rules`, `no_universe`, `database_url`, `database`, `lock_held`, `recovery_refused`, `recovery_failed`, `start_failed`, `bind_failed`, `lock_lost`, `lock_watch_late`, `postgres_silent`, `second_signal`, `host_failed`, `unclean_stop`.
    Overlapping causes were merged (the ruling allowed it): a runtime, the signal handlers, the engine build, the host's thread and the token checks are all `start_failed`; every drain, host-ended and final-snapshot shortfall is `unclean_stop`. A fence that isn't established in time is no longer a cause: it is a second ERROR, `outcome="writes_not_fenced"`, with `in_flight`. Exit codes are unchanged (D-065). The RUNBOOK's "When serve stops" has the table. P7.3's two duplicates are cut: `writes fenced` is tracing only, and a signal before serving is INFO `stopped before serving; nothing was written` with `signal` and `phase` (opening, locking, recovering).
  - **The web stops with one line (D2):** ERROR `web stopped`, `cause` (config, start_failed, bind_failed, serving_failed, drain_timeout, second_signal), `error`.
  - **G2.5, the lock watch, is read by its timer's lateness** (R1), not by the size of the gap. `serve::watched(started, ended, bound)` is a pure function: a watch that ended more than `LATE_MARGIN` (1 s) past its bound was not polled, so `lock_watch_late` ("the lock watch ran {late} ms past its bound: the process was paused, or its runtime blocked"); one that ended on time without an answer is `postgres_silent` ("Postgres didn't answer the lock watch within 5 s"). Both carry `elapsed_ms` and `bound_ms`. A failed query is `lock_lost`. If the lock's reply wins the race when the process resumes, serve survives the pause and logs WARN `the lock watch ran late; the lock still answered`. In QA's five live pauses (6.3 s to 30 s) it never did: serve exited 6 every time. Exit 6 is unchanged. The line is logged before the fence and the flush, so it reaches Loki whenever the flush runs; when the fence gives up, it may reach stderr only (a batch export can still run during the fence's 1 s wait; QA saw one reach Loki).
  - **G1.2 (D7):** when recovery replays records past the newest snapshot, WARN `recovery replayed records past the newest snapshot; the last stop wrote none`, `outcome="replayed_tail"`, with `snapshot_seq` and `last_seq`; the `serve` span carries `snapshot_seq`, `last_seq` and `replayed` on every start. After a D-067 restore of a backup taken while serving it is expected, and the RUNBOOK's drill says so.
  - **D3:** sqlx's `_sqlx_migrations already exists` notice is quieted on serve (`serve::QUIET`, through `init_quieting`), as the web's store already was.
  - **D5 and D6, slow database calls, in our words.** sqlx's slow-statement WARN (the whole SQL) and slow-acquire WARN go to debug on every serve pool (`timing::quiet_slow_logs`, `timing::pool_options`). The store reports its own timings, holding no threshold, to an `Observe` hook: the host's `keys`, `append` and `snapshot` calls and their acquires, and the account lookup (`account_lookup`). `serve` sets the hook (`slow::observe`): over 1 s, WARN `a database call was slow` or `database connections are slow to acquire`, with `operation` and `elapsed_ms`, logged inline in the call's span (`host.keys`, `host.append`, `host.snapshot`, `api.request`). The window's line, said by Tally's timer, has `count` and `max_ms`, the longest wait it counted (R1's N1).
  - **Registration (D8, D9, N1′).** One INFO `registration created a login` (`outcome=created`); dex's own two lines go to debug. A failure is one ERROR `registration failed` with `outcome` (`dex_timeout`, `dex_unknown`, `dex_refused_valid`, `pending_row_gone`, `bad_dex_id`, `usernames_database`) and an `error` that is ours or tonic's fixed text for the status code, never dex's message. Wrong invites are WARN `registrations were refused` with `code` and `count`; a user's own mistakes (a form error, a taken name) stay at debug.
  - **A full universe (N2′, G4.3):** WARN `a join found no free homeworld`, `count`, whether the early read or the core refused it.
  - **The leaderboard (D10):** a board that is behind a due event is WARN `the leaderboard is behind`, `outcome=behind`, at the start of a run of failures, and a board still behind is reminded once a minute as WARN `the leaderboard is still behind`. The first real failure of a run is the ERROR, even after a board behind (R1-1); a real failure is reminded as `the leaderboard build still fails`; the rest are debug.
  - **Fenced writes (carries a, b, c; one rule):** a write the fence refuses is at most INFO, `outcome=fenced`, fixed message, branched on the error's type (`LogError::Fenced`, `AccountError::Fenced`), never its text: `snapshot skipped: writes are fenced` (no failure count), `append refused: writes are fenced; the host stops`, `account not created: the server is stopping`. While the fence is closed the leaderboard's failed build is debug.
  - **Rate-limited lines share one helper: `voidforge_telemetry::tally::Tally`.** Per key, the first event after a quiet minute is said at once with `count=1`; later ones are counted, and a timer of the key's own says the count when the minute ends, even with no later event (P7.3's pattern); only a window cut short by the process's exit loses its count (a known limit below). `Tally::first` lets a caller say the first line with its own fields (the slow-call lines' `elapsed_ms`). The registration cap's WARN moved onto it too (small: `registration over the global cap`, `count`; D-054's `WARN_EVERY` is gone). The per-player limiter (`limit.rs`) keeps D-054's pattern: not on the list.
  - **The lint (Q2):** `.github/scripts/check-log-lines.py`, in CI's lint job and `just lint`, over `crates/*/src` outside `#[cfg(test)]`, fails on a tracing event whose message is missing, not a literal, interpolated or followed by format arguments (the CLI crates' messages are their stdout, L-1, and are exempt); on `eprintln!` in the server and web outside a (file, fn) allowlist (`serve`'s `end`, both `main`s before a subscriber exists or after its shutdown, the healthchecks and `seed`'s refused input); and on the banned field names `user`, `username`, `email`, `subject`, `sub`, `invite`, `token`, `password`, `uri`, `player_uuid`, on events and spans. **No field in the tree clashed, so the ruling's rename-or-allowlist didn't arise.** `--self-test` plants each break.
  - **The privacy scan (Q5):** `deploy/privacy_scan.py` scans stderr files and, with `--loki`, every service's lines in Loki but dex's, through Grafana's datasource proxy: emails, JWTs, `Bearer `, `invite=`, a password in a URL, ` at line N`, and every `--known` value. A truncated read is never clean: Loki is paged forward by time until a short page, and each `--stderr` file's tracing lines must be matched by as many of its service's Loki lines within that file's own first and last timestamps (1 s of slack each side), so an earlier run's lines in the window can't cover a shortfall (R1-2); else no verdict (exit 3). The positive control goes through the same path: an OTLP/HTTP record as voidforge-server, holding a canary email, a JWT-shaped token and the invite, must come back from Loki with each flagged, else no verdict. Its self-test is in lint; the real run is QA's restage. A nightly scan is not built (the ruling).
  - **The plan's P7.4 done-when is amended (P-0, R1, the lead's ruling):** scenario 1 iv terminates the lock's backend, so it says the lock's connection was terminated (`lock_lost`); scenario 2 (b) says the watch ran late; a paused Postgres, its own restage, says Postgres didn't answer.
- Known limits:
  - **"pool timed out" at runtime** (a host append whose acquire times out) still says so: only the start's connect is classified (the SPEC put it out of scope).
  - **`start_failed` is asserted only by a unit test.** No start failure can be staged without exhausting the process's threads, and then `end()`'s flush wait (P7.3) panics spawning its blocking thread (exit 101) after the `serve stopped` line is logged. Seen by hand with `prlimit --nproc=1`; not fixed here.
  - **A count held when the process stops is not said** (QA's Q1, RULING-2): Tally's timer says a window's count when the window ends, so a window cut short by the exit loses its held count. The exit is bounded, and the first line of a burst is always said at once. Seen live: four refused first sights, then a SIGTERM within the minute, logged `count=1` only.
  - **A slow call is said when it returns,** as sqlx's was: a call still stuck says nothing yet (P7.6b's `world.behind` covers a stuck host).
  - **`dex_unknown`'s `error` is tonic's description of the code** ("Unknown error"), not the code's name.
  - **The race into a full universe's WARN** (the core refusing after the early read saw a homeworld) isn't staged by a test.
  - **The lint doesn't see** `tracing::event!`, the `log` crate's macros, `println!` in the server or web, or a raw-identifier field (`r#user`). None is used in the tree today (QA's N4).
  - **The bots name their own test logins** (`bot5 joined as <uuid>`): a CLI's output (L-1), and since P7.3 it reaches Loki as `voidforge-bots`. The restage's scan with the bot usernames as known values finds them there and only there: never in serve's stderr or its Loki lines.
- Tests and proof:
  - The store: `Checked` (a unit test); against a fake 53300 server, a closed port, a `CONNECTION LIMIT 0` role, a wrong password (28P01, no URL), an undefined table (no ` at line`), and a unique violation whose planted value is absent; the account lookup's acquire reported apart from its call.
  - `serve`, as a process against Postgres and the fake collector: one `serve stopped` line per exit with its cause (and no `serve: ERROR`/`REFUSED`), a missing database named by Postgres (SQLSTATE 3D000), the replayed tail as a WARN and on `serve`, a SIGSTOPped serve told from a silent Postgres (a relay that stops forwarding: `elapsed_ms` 5000 to 6000), the held-flush lock loss with exactly one WARN-or-above line, the fenced snapshot and append INFOs, and a slow key lookup and append each one WARN in its span with no SQL.
  - The routes: a board behind is one WARN and silent while fenced. Registration: each event once at its level (20 wrong invites one WARN, two creations, a timeout and an unknown dex error one ERROR each, the cap one WARN). A full universe is one WARN. The web: a missing secret and a taken port each one `web stopped` line and nothing else. Tally: its windows and timer (6 unit tests).
  - Mutants, each run and failing its test: classifying by total elapsed time; an empty `QUIET`; each fence guard off; a stale board as an error; the leaderboard's fence guard off; no invite record; no full record; the host's log unobserved; sqlx's slow log left on; Tally without its timer; the scan without paging or without its floor; the leaderboard's ERROR only at a run's first failure (R1-1); the scan's floor counted over the whole window (R1-2).
  - The lint on the pre-P7.4 tree (e7d2f27) reports 7 findings; on this branch none.
  - The restaging on a scratch compose project (S-7) is in the slice's PROOF.md.
- Where it's recorded: `crates/voidforge-store/src/{checked,timing,lib,log,accounts}.rs`, `crates/voidforge-telemetry/src/tally.rs`, `crates/voidforge-server/src/{serve,slow,register,accounts,leaderboard}.rs`, `crates/voidforge-host/src/lib.rs`, `crates/voidforge-web/src/main.rs`, `.github/scripts/check-log-lines.py`, `deploy/privacy_scan.py`, `deploy/README.md` (Telemetry), `deploy/RUNBOOK.md` (When serve stops, the restore drill).

### D-080: dashboards and the absence rules

- Date and package: 2026-12-15, P7.5 (iteration 2, Phase 7; slice 66). Built by dev-build to the lead's ruling (slices/66-p7-5-dashboards/RULING.md) on the proposal beside it, which answered the SPEC's questions and R2's pre-build concerns (prebuild-r2.md). Every query was first run on a discovery stack, and the built files again on a build check (the slice's proof/discovery and proof/build-check).
- Decision:
  - **Two alert rules here, not four (the lead's decision).** P7.5 provisions the absence rules only: serve absent, and the pipeline absent or restarted. The 5xx-rate rule moves to P7.6a, with the HTTP metric it needs: today's span metrics carry no HTTP status (`api.request` records the status as an attribute and never sets the span's status, so every span is `STATUS_CODE_UNSET`). The world-behind rule moves to P7.6b, with `world.behind`: inbox depth and event lag read 0 while players get catching-up 503s (the evaluation's s3), so neither can stand in for it. The plan's P7.5, P7.6a and P7.6b rows are amended.
  - **The layout.** `deploy/grafana/provisioning/dashboards/voidforge.yaml` (a file provider, folder Voidforge, named by title only), `deploy/grafana/provisioning/alerting/voidforge.yaml` (group `voidforge-absence`) and `deploy/grafana/dashboards/*.json`, mounted read-only into otel-lgtm beside the image's own provisioning files: its datasources (`prometheus`, `loki`, `tempo`), trace-to-logs and its RED and JVM dashboards are untouched. Dashboard UIDs `vf-pipeline`, `vf-host`, `vf-api`, `vf-accounts`; rule UIDs `vf-serve-absent`, `vf-pipeline-absent`. **One folder, by title (QA's F2):** Grafana's rule provisioning names a folder by title only and creates it with a generated UID when it's missing; a dashboard provider with its own `folderUid` then made a second "Voidforge" whenever the rules were provisioned first. The provider names the folder by title only, so whichever side runs first creates it and the other finds it; nothing depends on its UID. `check-grafana.py` requires matching titles and no `folderUid`; `verify_stack.py` requires one folder holding the four dashboards and both rules.
  - **How a change reaches a running stack.** The provider reads the folder every 10 s, so a dashboard edit shows without a restart (seen: the edited dashboard became version 2), and a save from the UI is refused (`Cannot save provisioned dashboard`). Rules are read when Grafana starts: `docker compose -f deploy/compose.yaml restart otel-lgtm` keeps the data; a recreate loses it, as it always has.
  - **A refused rule file stops the stack.** Grafana refuses a rule group whose interval its 10 s scheduler doesn't divide, then exits, and otel-lgtm exits with it (seen on the build check with 15 s). The group interval is 10 s, and `check-grafana.py` fails on any other.
  - **Absence, not flat lines (G0.2).** A presence panel reads the newest sample within 30 s (`last_over_time(…[30s])`). A bare gauge repeats its last value for Prometheus's 5-minute lookback, which is the flat line G0.2 describes; a restart's overlap shows as 2. **The panel's step matters (QA's F1):** otel-lgtm's Prometheus datasource sets `timeInterval: 60s`, and a 30 s window sampled every 60 s goes empty only after an outage of about 90 s, so scenario 0's ~65 s stop drew as 1 straight through. Every presence and gauge panel sets `interval: 15s`; a gap then needs about 45 s of silence. `check-grafana.py` and `verify_dashboards.py` (with the datasource's live `timeInterval`) fail on a `last_over_time` window shorter than twice the panel's step, and `verify_dashboards.py` queries at the step Grafana renders. A `rate(…[5m])` panel still smooths over a short outage; each says so, and the presence panel is the gap signal.
  - **Serve's heartbeat is the inbox gauge,** `voidforge_host_inbox_depth{job="voidforge-server"}`: serve samples its host gauges at every 10 s export, idle or busy. The step histogram is absent until serve's first step, and `target_info` is a resource shared with the bots and the collector, not a heartbeat.
  - **vf-serve-absent:** `count(last_over_time(voidforge_host_inbox_depth{job="voidforge-server"}[45s])) or vector(0)` below 1, `for` 30 s, evaluated every 10 s. It fires about 75 to 105 s after serve's last export (89 s on the build check), and also on a stack where serve was never started (accepted by the ruling).
  - **vf-pipeline-absent:** A, `count(last_over_time(otelcol_process_uptime_total[45s])) or vector(0)` below 1, or B, more than one collector `instance` in 15 minutes; `for` 30 s. A catches a collector that stopped while Grafana runs (nothing restarts it). B is the only trace a stop and start of otel-lgtm (scenario 0) leaves in alerting: its summary says the data has a gap, not that the pipeline is absent now (the ruling). Neither can fire while otel-lgtm is down: then serve's stderr says `telemetry export failed`.
  - **No data and errors (R2-4).** Each absence query ends in `or vector(0)`, so absence fires through the condition, not through no-data handling; `noDataState` is Alerting as a backstop. `execErrState` is Error: a query that fails is Grafana's Error state, never "absent".
  - **They notify no one.** Nothing provisions a contact point, a policy or a receiver; otel-lgtm's default policy routes to its `empty` receiver, which has no integrations, and SMTP is off (Grafana's own config, captured before and after). The deployment plan routes them by adding a contact point and a policy beside the rule file.
  - **The panels** (each with its unit and description):
    - `vf-pipeline`: serve present, serve processes in 24 h with their build identity (P7.1), the collector's uptime per process and its intake by outcome, our exports recovered and failing, serve's stops (clean, and failed by `cause` and `exit`), an unclean last stop, and the stop and start lines.
    - `vf-host`: inbox depth and event lag as queued work (sampled every 10 s, game time, not "world behind"), snapshot age, steps by kind, step and append p50/p99, appends per second, slow database calls and acquires, leaderboard failures and lines. There is no fenced-writes panel (QA's F3): every `outcome=fenced` line is logged after the exit's telemetry send has started (D-078), so it reaches stderr only; Grafana has `serve stopped cause=lock_lost` and `writes fenced` instead. A collapsed row is the only place held for P7.6b.
    - `vf-api`: the request rate and p50/p99 from Tempo's span metrics on `api.request`, and two Tempo searches (5xx and over 1 s), for finding a request, not rates. A collapsed row is held for P7.6a.
    - `vf-accounts`: players joined, the web's logins by outcome, registrations, refused registrations by code and over the cap, and joins refused by a full universe. A collapsed row is held for P7.6a.
  - **Events, not lines (R2-5).** A rate-limited WARN (D-079's Tally) is counted by `sum_over_time(… | unwrap count …)`, so a minute of 40 refusals reads 40, not 2.
  - **Quantiles are estimates,** interpolated within the buckets (D-077): the host's from 0.1 ms to 10 s, the span metrics' from 2 ms to 16 s. Each quantile panel says so.
  - **Privacy (R2-7).** Every selector is a `service_name` with a fixed message or a field from D-079's closed lists. No panel reads the bots' service, whose CLI lines name their test logins.
  - **A panel a healthy run leaves empty says so:** its description ends "Empty until:" and names the safe event that fills it.
  - **Checks.** `check-grafana.py`, in the lint job and `just lint`:
    - Files parse.
    - Dashboard UIDs are `vf-` and unique.
    - Datasources are the built-in ones, and no query is empty.
    - Every PromQL metric is in `deploy/grafana/series.txt`, the series seen live; a renamed metric would otherwise leave a silently empty panel.
    - Rules have their `for`, no-data and error states, with `execErrState` Error, `or vector(0)` on absence queries, a 10 s-multiple interval, and no routing.
    - The compose mounts exist.
    - `--promtool` parses every PromQL query with promtool from `prom/prometheus:v3.15.0` (the version otel-lgtm bundles; pinned by digest, run with `--network none`, under a second). That is light, so it's in CI (the ruling's condition). LogQL and TraceQL have no offline parser here.
    - `--self-test` plants each break.

    `verify_stack.py` (`just up`) fails unless the four dashboards and both rules are provisioned. `deploy/verify_dashboards.py` runs every panel's and rule's query live through Grafana: it is where LogQL and TraceQL are parsed. It fails on an error, or on an empty panel not marked "Empty until:"; with `--all`, on any empty panel.
- Known limits:
  - **Grafana dies with otel-lgtm:** no rule can evaluate while the container is stopped or paused, and the restart's B half is the only trace afterwards. A recreate loses the history, and then nothing fires, which is accurate for the new stack.
  - **The serve rule can't tell a stopped serve from a stopped pipeline;** read it with vf-pipeline-absent, as its description says.
  - **No per-status or per-route API rate** until P7.6a; the Tempo searches find a request but aren't a rate.
  - **The accounts panels fill only from the web walk:** the bots log in through dex's password grant, not the web (the ruling: the web walk counts as part of the bot run).
  - **'our exports failing' is often empty even after an outage:** the WARN reaches Loki only if its batch outlives the outage (D-078). It stayed empty on the build check's 150 s collector outage; 'our exports recovered' showed it.
  - **The leaderboard panels were filled only on the build check** (serve under a 0.3% CPU quota: `behind`, `builds again`, `voidforge_leaderboard_failures_total`). QA's restage couldn't reproduce it: its bots stopped at their first catching-up 503. A Postgres pause can't stage a failed build, since it ends serve (P7.4's `postgres_silent`).
  - **The first `just up` with these mounts recreates otel-lgtm,** and that stack's history starts empty once.
- Tests and proof:
  - `check-grafana.py --self-test --promtool`: 18 planted breaks, each caught; the promtool half also catches a planted PromQL syntax error.
  - The build check on a scratch compose project, `p75`:
    - `verify_stack.py` passed its otel-lgtm half (the dex failures were the scratch stack's CI dex config).
    - After serve, a bot run and the web walk with registration, `verify_dashboards.py` ran its 44 queries with no error. Every panel had data or was marked naturally empty.
    - **Serve stop:** vf-serve-absent went Normal, Pending at +58 s, Firing at +89 s.
    - **Collector killed inside otel-lgtm:** both rules fired, the pipeline rule's summary saying the collector isn't reporting.
    - **`docker restart`:** the pipeline rule fired its restarted half, saying there's a gap, and serve logged `telemetry export recovered` for each signal.
    - **0.3% CPU quota:** serve went behind; `voidforge_leaderboard_failures_total` appeared, with `the leaderboard is behind` and `builds again`.
    - **SIGKILL under load:** the next start logged the replayed tail.
    - **Rendering:** screenshots show the stops and the collector outage as gaps.
  - QA's restage is in the slice's PROOF.md.
- Where it's recorded: `deploy/grafana/`, `deploy/compose.yaml` (otel-lgtm's mounts), `.github/scripts/check-grafana.py`, `.github/workflows/ci.yml` (lint), `justfile` (lint), `deploy/verify_stack.py`, `deploy/verify_dashboards.py`, `deploy/README.md` (Telemetry), `deploy/RUNBOOK.md` (When serve stops), `docs/versions.md` (the promtool image), the iteration 2 plan's P7.5, P7.6a and P7.6b rows.

### D-081: API and registration signals and the 5xx rule

- Date and package: 2026-12-15, P7.6a (iteration 2, Phase 7; slice 67). Built by dev-build to the lead's ruling (slices/67-p7-6a-api-signals/RULING.md) on the proposal beside it, which answered the SPEC's questions and R1's pre-work (prework-r1.md, folded into the SPEC with the lead's answers). Carries G3.3, G4.1, G4.2, G5.1 to G5.3, N2 and I1's counter half.
- Decision:
  - **One layer records every response.** `voidforge_telemetry::http` (feature `http`, off by default, so the bots and replay don't pull in axum) has `metered`, the outermost layer of serve and of the web, and `fill_route`, a `route_layer` that writes the matched template into a slot `metered` put in the request first. So a panic's 500 in serve (whose handler `catch_panic` runs as its own task; the web has none, see the known limits), the write fence's 503, a 404 for no route, a HEAD and a body over the limit are each one observation, and a panicking handler keeps its route. A request that matched nothing has no `http.route`, never its path.
  - **The metrics** (all labels are route templates or `&'static str` from closed lists):
    - `http.server.request.duration` (s), on both apps: `http.request.method` (the nine known methods, else `_OTHER`), `http.route`, `http.response.status_code` (an int), and on a 5xx `error.type`. Buckets 1, 2.5, 5, 10, 25, 50, 100, 250, 500 ms, 1, 2.5, 5, 10, 30 s: the top finite bucket is above registration's 20 s bound. serve's label sets are bounded at 10 routes × (12 statuses + 2 × 17 causes) + 10 methods × 3 unmatched statuses = 490, so at most about 8,800 series with the buckets; a bot run makes a few dozen.
    - `voidforge.api.refusals`, serve: every response that carries an error code, by `http.route`, `error.code` (the wire's) and on a 5xx `error.type`. It equals the histogram's non-2xx count (a test asserts it; the build check's 442 refusals matched the bots' 442 invalid commands).
    - `voidforge.register.refusals`, serve, by `code`.
    - `voidforge.web.logins`, the web, by `step`, `outcome` and, refused, `reason`.
  - **One writer of an error body.** `api::error::respond` builds every D-045 body and attaches a `Coded { code, cause }` extension in the same step; `ApiError` and auth's `Refusal` answer through it, and a source test fails on an `ErrorBody` built anywhere else. `ApiError` gains a closed `cause`, never on the wire: `panic`, `fenced`, `catching_up`, `host_stopped`, `keys_unavailable` and registration's. `error.type` (semconv) is the cause, else the code; the web's error pages are coded `internal` and `busy`.
  - **The span.** `api.request` gains `error.code` on every non-2xx and `error.type` on a 5xx, both from the same extension as the metrics, and `player`, recorded when the account resolves (`Players::player`), so a refused join (422 `no_free_homeworld`) carries it. The status is now recorded as an i64: tracing-opentelemetry 0.34 has no `record_u64`, so the u16 status arrived as text and TraceQL's `>= 500` didn't match it (found here; `host.command`'s `seq` and `host.append`'s `batch.size` have the same flaw and are carried to P7.6b). `host.command`'s `player_id` is now `player`, one key for one thing (the lead's answer).
  - **Registration's codes.** `registration_code` maps a refused registration to one closed code, its cause when finer than the wire's: `in_flight`, `dex_unavailable`, `dex_timeout`, `create_timeout` (new: hashing and dex together past `CREATE_BOUND`, so serve's own CPU isn't blamed on dex; the wire still says `internal`), `dex_unknown` (I1: `CreateLoginError::Other` only; dex's cause stays in dex's log, P7.6d), `dex_refused_valid`, `pending_row_gone`, `bad_dex_id`, `usernames_database`; else the wire's code. It is called once per request, in the handler, and that one call feeds the counter and P7.4's two WARN tallies (the invite flood's and the cap's), so they count the same events. G5.3's "dex_timeout on the span" is `error.type=dex_timeout`; `error.code` stays the wire's `internal`.
  - **The web's logins.** Each exit of `/login` and `/callback` returns a `LoginOutcome` (`started`, `completed`, `refused` with its `Refusal`, `failed`, `busy`), so the compiler keeps the set closed. A page load that finds the login past its expiry is `session_expired`, a different event from G5.2's "expired". **An abandoned login has no event**: a wrong password or a stopped dex never returns to the web, so vf-accounts shows completed per started over 30 minutes.
  - **Counting from birth (P-0).** serve's counters are cumulative and exported every 10 s, and each start is a new `instance` (D-078). A series first appears with its whole count already in it, and `rate()` and `increase()` read that first burst as 0; otel-lgtm's Prometheus doesn't ingest OTLP start times as zeros (no `created-timestamp-zero-ingestion`). Every event panel and the rule count instead with

    ```
    (X - X offset w)
      or ((X unless X offset w)
          and on(instance) ((time() - voidforge_process_start_time_seconds < W + 60)
                            or voidforge_process_start_time_seconds offset w))
    ```

    - A series that existed `w` ago contributes its difference. A series never resets: a restart is a new `instance`, counted from 0.
    - A series with no sample `w` ago contributes its whole value **only when its process is new**: it started within the window (`W` is `w` in seconds), with 60 s of slack, or Prometheus already saw that process `w` ago, so the label set is new inside a running process (a first 503, a first panic).
    - **The slack is 60 s, six export intervals (R1-1).** A process's first export is due 10 s after it starts (QA measured 10.6 s on an idle host) and comes later when the reader thread is starved: a restart under CPU pressure, a long recovery replay. On a panel with step `w`, a series first exported `d` s after its start keeps its birth term for `w + slack - d` s; once that is shorter than one step, the burst can fall between step points and is never drawn. R1's promtool probe showed a 15 s slack losing a burst exported 25 s late. Widening costs almost nothing: it changes a result only after a Prometheus gap within a process's first `w + 60` s, and then counts at most 60 s of that process's own real events from before the window, never an old process's lifetime total.
    - **Why the guard (QA's F1):** "no sample `w` ago" also happens when Prometheus missed the samples while serve kept running: otel-lgtm recreated (it has no data volume) or stopped for more than its 5-minute lookback. Unguarded, the form read lifetime totals as new: vf-api-5xx fired twice on 31-minute-old `dex_timeout`s with serve idle, and every event panel spiked. Guarded, an old process's series contributes nothing until Prometheus has a sample `w` ago again; the rule reads NoData meanwhile, and a label set born inside that window is not counted.
    - **The start time** is `voidforge.process.start_time` (Unix seconds, `voidforge_process_start_time_seconds` in Prometheus), a gauge every binary's telemetry exports with its `instance` at every export.
    - `w` is the panel's `$__interval` (`W` = `$__interval_ms / 1000`; a 1-minute minimum: bars are events per step), 30 minutes on the completion ratio, and 5 minutes in the rule. The cost: a dying process's last partial step is lost once its series goes stale.
    - `check-grafana.py` fails on `rate(`, `irate(` or `increase(` over these counters, and on a birth term without the guard or with a slack other than 60 s. With `--promtool` it runs `deploy/grafana/tests/born.test.yaml` (`promtool test rules`) over the committed rule and the 5xx panel: a fresh burst counts, an 8-minute gap and a recreate don't, a label set new in a running process does, and a first export 25 s or 55 s late still counts; the unguarded form fails the gap and recreate cases, and a 15 s slack fails the late cases. Quantile panels keep `rate()` on the buckets and say they're estimates. P7.6b to P7.6e reuse the form, guard included.
  - **The 5xx rule, `vf-api-5xx`** (group `voidforge-errors`, folder Voidforge, interval 10 s, label `voidforge: errors`):
    - **What counts:** serve's 500, 502 and 504. **503 is left out on purpose** (the lead's answer): `catching_up` is P7.6b's world-behind rule, `fenced` is a stopping serve (vf-serve-absent's), and `busy`, `in_flight`, `dex_unavailable`, `keys_unavailable` and `host_stopped` are designed backpressure. They're on vf-api's 5xx panel. The owner's "5xx rate" is met with 503 excluded.
    - **A count, not a ratio** (the ruling): A = the 5xx-not-503 count from birth over 5 minutes, B = all of serve's requests over 5 minutes, at least 20; C = `$A >= 3 && $B > 0`; `for` 1 minute. **The baseline:** a healthy 6-minute run of 8 bots answered 0 non-503 5xx in 12,632 requests (~35 requests/s; the build check's `live-names.txt`). At that rate 5% is about 500 errors in 5 minutes, which registration's 500s (one per request, each waiting on dex) could never reach; a 500 is never designed, so 3 is a signal.
    - **No traffic is NoData:** no `or vector(0)`; B is empty under 20 requests, and Grafana reads any empty query as NoData. **NoData is itself an alert (QA's F2):** Grafana's alertmanager holds an active `DatasourceNoData` alert for the rule while it lasts, so the deployment plan must route or mute `alertname=DatasourceNoData` for this rule on purpose, or a quiet stack pages. A and D fall back to 0 only while there is traffic (`or on() (traffic * 0)`), because the first build left D empty and the rule read NoData with traffic and no errors (seen on the build check, fixed before the restage). `noDataState: NoData`, `execErrState: Error`.
    - **The summary** names the commonest cause: D = `topk(1, sum by (error_type) (…))`, e.g. "3 server errors (not 503) from voidforge-server in 5 minutes, most dex_timeout". It notifies no one (D-080).
    - `check-grafana.py` tells the kinds apart by the label: an absence query must end in `or vector(0)`; an errors query must have no `vector(0)` and `noDataState: NoData`. `verify_stack.py` requires the three rules in the one folder; `verify_dashboards.py` accepts an errors query that is empty (no traffic).
  - **Panels.** vf-api: requests by status class and by route, p50 and p99 by route (estimate), 5xx by status and cause, refusals by code (top 10), and Tempo searches for 5xx (`status_code >= 500`, now that it's an int), slow requests and one player's refused requests (a `player` text variable; a spans table with `select()` of the code, route and status, up to 100 spans per trace, since a bot run is one trace: QA's F3). The span-metric stand-ins are gone. vf-accounts: players joined (Loki: no counter), logins by outcome, completed per started, registrations created (`/register`'s 201s), refused registrations by code, a full universe (`no_free_homeworld`), the web's 5xx, and one logs panel kept on purpose for the WARNs with their trace ids. Each panel's description names its one source, and none adds the histogram to a counter. Every query filters by `job`.
- Known limits:
  - **No player** on a 401 (no account), the limiter's 429 (it answers before the lookup), a refused registration, or an account creation the write fence refused.
  - **`failed` web logins** (the web's own store or randomness failures) have no stand-in that stages them; each such exit is typed `LoginOutcome::Failed`.
  - **A dying process's last step** is lost from the event panels once its series is stale (the cost of counting from birth); the rule's 5-minute window is unaffected until then.
  - **The quiet summary reads "0 server errors"** while the rule is NoData; NoData is the state to read.
  - **A web panic is never observed (R1's N2; predates P7.6a).** The web has no `catch_panic`: a panicking web handler drops the connection and unwinds through `metered` before it records, so the web's 5xx panel and its spans never show it. serve's API has `catch_panic` inside `metered`, so "a panic's 500" in "One layer records every response" above is serve's only. A later hardening candidate (NOTES).
  - **Unrouted requests share one series (R1's N3).** The write fence answers its 503 before routing, so a fenced write has no `http.route`, like a 404 and a HEAD; vf-api's "requests by route" labels that series `(unrouted: fenced, 404, HEAD)`, and its status and cause come from "5xx by status and cause".
  - **After a gap in Prometheus over 5 minutes** (or a recreate), the rule reads NoData for up to 5 minutes and the event panels are empty for up to a step, until each series has a sample `w` ago again; a label set born in that window isn't counted.
- Tests and proof:
  - Automated: one observation per response (a 2xx, a 422, an unmatched 404, a HEAD, an over-limit body, a panic with its route and `error.type=panic`, the fence's 503 with `fenced`), refusals equal the non-2xx count, closed label keys, and a privacy probe (`/planets/123456?secret=x`, `/nope/abc`, an over-limit body; on the web a callback with a provider `error=` marker): none in any label. Every `Refusal` and `ApiError` kind carries its code; no `ErrorBody` outside the writer. Every staged registration exit is exactly one count under its code, a 201 none; the exits the fakes can't stage map in a unit test. Every web login exit, both busy pages and `session_expired`. The player and `error.code` on a refused join's span, none on a 401 (Postgres stage). Mutants: the panic's cause dropped, and `Refusal` bypassing the writer, each caught.
  - `check-grafana.py --self-test --promtool`: 25 planted breaks, including a birth term with a 15 s slack, a dashboard variable missing from the templating (QA caught the `player` box dropped in 37ad4b4), an errors rule with `or vector(0)`, one whose no-data fires, `rate()`/`increase()` over a born counter in a panel and in a rule, and a birth term without its guard; and `born.test.yaml`'s six cases (P7.6b added a seventh), which the unguarded form fails.
  - The build check on scratch project `p76a` (each where P-0 applies on a fresh serve):
    - **P-0:** 20 wrong invites 5 ms after a fresh serve's ready line read 20 by the birth form and nothing by `increase()` or `rate()`.
    - **s5:** the flood is 20 `invalid_invite` on the refused-registrations panel; dex paused under 8 bots gave three 500s, `dex_timeout`, after 5 s each. vf-api-5xx went Pending at 21:16:10, **Firing at 21:17:10** ("3 server errors … most dex_timeout"), and **Normal at 21:21:10** (Grafana's state history). A quiet stack read **NoData**.
    - **s4 (variant a):** a bot player's refused requests found in Tempo by `span.player` and `span.error.code`; the requests with a code and no player were the refused registrations.
    - **s3:** at 1% CPU from the start serve kept up (p99 0.8 s, no 503), and at 0.3% the bots died on a client timeout before any 503. As the evaluation staged it (a fresh serve under 8 bots, its quota dropped to 1% at +2:00), the first catching-up 503 came 3 s after the drop, and the bots stopped at it. vf-api's 5xx panel shows `503 catching_up` 1 at that step: the series' first sample, which `rate()` reads as 0. vf-api-5xx stayed Normal.
    - The web walk with registration passed; `verify_dashboards.py` ran every query with no error.
    - **QA's F1, repaired and restaged on `p76a-r2`** (dex as its own tag): a fresh serve's 20 wrong invites read 20 by the guarded form. Three `dex_timeout` 500s under the bots still fired the rule (22:50:55). otel-lgtm stopped 8 minutes under the bots: from 23:04:52 to 23:08:14 the unguarded A read 3 (it would have fired on the old errors, as QA saw), and the guarded A read nothing, so the rule went NoData, then Normal; the unguarded panels drew 36,369 requests and 3 `dex_timeout` in one step, the guarded ones nothing. otel-lgtm recreated with serve idle: the unguarded A read 3 for 5 minutes, and the rule never went past NoData; the unguarded panels drew 49,679 requests, the guarded 0. The player table listed all 8 (later 28) of a player's refused spans with their codes, where `spss=3` showed 3 (QA's F3).
- Where it's recorded: `crates/voidforge-telemetry/src/http.rs`, `crates/voidforge-server/src/api/{mod,error}.rs`, `auth.rs`, `accounts.rs`, `register.rs`, `serve.rs`, `crates/voidforge-web/src/routes.rs`, `crates/voidforge-host/src/lib.rs` (`player`), `deploy/grafana/` (vf-api, vf-accounts, the rule, `series.txt`), `.github/scripts/check-grafana.py`, `deploy/verify_stack.py`, `deploy/verify_dashboards.py`, `deploy/README.md` (Telemetry), `deploy/RUNBOOK.md` (When serve answers server errors), `docs/Telemetry Evaluation.md` (the s4 TraceQL), `crates/voidforge-telemetry/src/lib.rs` (the start-time gauge), `deploy/grafana/tests/born.test.yaml`.

### D-082: host progress and timing, and the world-behind rule

- Date and package: 2026-12-16, P7.6b (iteration 2, Phase 7; slice 68). Built by dev-build to the lead's ruling (slices/68-p7-6b-host-progress/RULING.md) on the proposal beside it, which answered the SPEC's questions and R2's pre-build concerns (prebuild-r2.md). Gaps closed: G2.1, G2.2 (folded into G3.1), G3.1, G3.2, G3.4 and G6.2 of the telemetry evaluation; the alert rule D-080 moved here; P7.6a's integer-span carry.
- Decision:
  - **World behind is what a read needs.** A read projects the published read model to `now` (wall − epoch) and is refused once `now` passes the next event that would change it (`ViewError::Stale`); it waits 1 s (`STALE_WAIT`) for a publish, then answers 503 `catching_up`. The published world's first queue entry is the earliest such event, so **`voidforge.host.world.behind`** (gauge, game-time ms) is `now − first due`, 0 when nothing is due: 0 while every read can project to now, an upper bound for any one read otherwise (a read is refused only if that event touches what it shows). An idle world with an empty queue reads 0 and its reads succeed; a model time in the future and a clock set back read 0, as the API agrees.
  - **Counted from when reads are first served** (QA's F1 on c1c168c, RULING-2; R2 on f1399d7, RULING-3). serve calls `HostHandle::serving()` once its listener is bound (connections queue from there). Before that the gauge is absent and nothing is recorded: start-up (the catch-up of what came due while serve was down, the leaderboard's first build) is not behind, however long it takes, and leaves no peak. After it, an event that came due earlier is behind only from that moment. Without this a deploy held a downtime-sized peak and fired the rule with no read refused (QA saw 110,921 ms after 2 min down, 8,929 ms after a 20 s SIGTERM restart, Firing both times). f1399d7 floored at the host's start publish, before the bind, which a long pre-listen catch-up could still exceed (R2); the floor moved to the bind. A catch-up still running once reads are served shows: the operator sees world behind appear at 0 when serve is ready and climb from there (a slow turn also shows as the current turn's age), the rule fires once it has held 1,000 ms for 10 s, and reads get `catching_up` meanwhile, as for any other lag. The time serve was down is `vf-serve-absent`'s and vf-pipeline's to show. Before serving, the rule reads NoData, as before the first publish did.
  - **It is the quantity `event.lag` already computed.** The host stored the first due entry after every turn, where it publishes, and the gauge computed `now − it` against the same clock. The evaluation's s3 "lag read 0 while players got 503s" was a sampling miss (a few-second excursion between two 10 s exports), not a definition miss. The lead retired `voidforge.host.event.lag` here (RULING 1): one name per quantity. Before removal, every export of the build check's four serves showed `world.behind ≥ event.lag` (309 pairs; equal in 78; above it in the rest only by a held peak), and during s2's lock they were equal at every export (2,212 → 52,213 ms).
  - **The peak is held 20 to 30 s.** At each publish, just before the first due entry moves on, the host records the value it is leaving (the excursion's top) in one of three 10 s slots; the callback reports the largest of the slots covering the last 20 to 30 s and the live value. No reset on read: every collection (a flush, a second reader) reads the same value, and an excursion reaches at least one 10 s export. It stays raised up to 30 s after recovery, which the panel says. A failed export loses its peak with it; that shows as absence (P7.5), never as a delivered 0.
  - **Live while a turn is held.** The callback reads two atomics and the clock: no lock, no I/O. A turn held in the database (s2's lock) leaves the first due entry where it was, so world behind grows live, before the turn returns.
  - **The turn:** `voidforge.host.turn.duration` (s) is one whole turn, the key lookup, steps, append and publish (G2.1), observed when it ends, error or not. `voidforge.host.turn.running` (s) is the current turn's age, 0 between turns; a drop guard clears it on success, error, cancellation and shutdown. A whole-process stop exports nothing (scenario 2 (b)): `vf-serve-absent`'s case.
  - **Buckets** for turn, append and step: 0.1 ms to 30 s, 25 boundaries (`0.0001 … 0.5, 0.75, 1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10, 15, 30`), so a 1 s append no longer reads 2.4 s and a minute-long stuck turn lands above 30 s (G6.2).
  - **CPU** (every binary, `voidforge_telemetry::process`, read at collection on the exporter's thread). `unsafe` is forbidden, so no `getrusage`:
    - `process.cpu.time` (s, `cpu.mode` user or system): `/proc/self/stat`'s `utime` and `stime`, all threads, exited ones included, over the clock tick the kernel hands every process in `/proc/self/auxv` (`AT_CLKTCK`). The first build read `/proc/self/schedstat`, which is the main thread's alone, and showed 0.0002 CPUs for a serve under load; s3 was rerun after the fix.
    - The process's cgroup (`/proc/self/cgroup`; v2 `cpu.stat` and `cpu.max`, v1 the `cpu` controller's `cpu.stat` and `cfs_quota_us`/`cfs_period_us`), **found through `/proc/self/mountinfo`**: the cgroup mount (`cgroup2`, or v1's `cgroup` whose options name `cpu`) whose root holds the process's cgroup path, at its mount point plus the path below that root. That reads the host's own path under a mount of the whole hierarchy (root `/`), a container's own namespace (path `/`), and a container's mount rebased onto its own cgroup (root = its path). A cgroup no mount here holds is absent: f1399d7 fell back to the hierarchy's root, which can be another group's numbers (R2's probe: an unrelated root's 100 periods, 50 throttled, a 0.5 limit, reported as serve's; RULING-3). Mount roots outside the namespace (`/..`) and names that only share a prefix are not ours either. `voidforge.process.cpu.periods`, `.throttled.periods`, `.throttled.time` (s) and `.limit` (CPUs, absent without a quota). One label, `cgroup.version`; never a path. **The whole cgroup's**: in a container, the container; in a systemd scope, the scope; in a developer's terminal, a shared scope that usually has no `cpu` controller and so no figures at all. A cgroup can outlive serve, so these are `rate()`d, never counted from birth. Throttled time is not a CPU percentage; the panel shows throttled periods as a share of periods.
    - Unreadable, malformed or missing (not Linux, a native Mac process) is not observed: absent, never a healthy 0. Nothing here is needed to serve.
  - **The rule `vf-world-behind`**, group `voidforge-progress` (a progress symptom, not an error; RULING 2), folder Voidforge, interval 10 s: A = `max(last_over_time(voidforge_host_world_behind_milliseconds{job="voidforge-server"}[30s]))`, condition `$A >= 1000`, `for: 10s`, NoData, Error, no `or vector(0)`, label `voidforge: progress` (check-grafana holds it to the errors rules' bar). **The threshold from the baselines** (RULING 3): idle 0 ms in 118 samples, loaded (8 bots, 10 min) a peak of 11 ms, no catching-up 503 in either; 1,000 ms is where reads start to be refused. The held peak reaches two evaluations, so it fires on a short excursion even when the load stops at its first 503. The 30 s window makes a gone serve NoData within 30 s, not a 5-minute-old value. NoData (before the first publish, serve gone) is an active `DatasourceNoData` alert in Grafana's alertmanager: route or mute it on purpose (as D-081). It notifies no one.
  - **Span counts are integers:** `host.turn` `commands`, `host.keys` `misses` and `found`, `host.append` `records` and `batch.size` were `usize`, which tracing-opentelemetry 0.34 exports as text (no `record_u64`), so TraceQL's `> 3` matched nothing; they are `i64` now, saturating, never wrapping. `host.command`'s `seq` was already `i64`, an integer all along: NOTES's carry was wrong about it.
  - **vf-host** leads with world behind (with the rule's line), the current turn's age, turns per step (D-081's guarded birth form; the turn count joins check-grafana's born list), turn p50/p99, CPU used against its limit, and CPU throttled.
- Known limits:
  - World behind is the world's: one read may be fine while another, of a planet the due event touches, is refused.
  - The held peak keeps the panel and the rule raised up to 30 s after recovery.
  - A command-only turn held with nothing due reads 0 behind (reads stay valid); the current turn's age and the inbox show it.
  - Process CPU and throttling are Linux-only; a native Mac process exports neither.
  - A peak recorded just before a failed export is lost with it.
- Proof (slice 68 `PROOF.md`, `proof/build-check/`, on scratch project `p76b` with dex as `vf-p76b-dex:ci`, torn down to an identical inventory):
  - Tests: the peak window (excursions held across collections, slots reused, a clock set back), the turn guard (a panic unwinding), the exact buckets, absence before publish; a key lookup held in a gated store: world behind and the turn's age advance live, the turn's one observation includes the hold, both clear after; span counts exported as `I64` (a `usize` mutant fails); the CPU readers over fake v1/v2 trees, a terminal scope without the controller, missing, malformed and reset files. `born.test.yaml` gains the turn count (a fresh host's first turns count, a recreate's 50,000 don't); `progress.test.yaml` tests the rule's A (an excursion, two hosts, a gone serve empty within 30 s). check-grafana: planted breaks for a progress rule with `or vector(0)`, one whose missing telemetry is healthy, and `rate()` over the turn count.
  - **s3, 1% CPU** in a systemd scope under a bot loop: world behind held 1.7 to 2.9 s (while `event.lag`'s point read 0 at several exports), CPU at its 0.01 limit, throttled periods ~100%; the rule Pending 01:42:01, Firing 01:42:12, Normal 01:44:14 (quota lifted 01:43:38); 7 catching-up 503s.
  - **s2 (a), a 60 s lock on `log_records`:** world behind and the turn's age rose live every export (2.2 s → 52.2 s) before the release, the rule fired at 01:49:10 with the lock still held, the peak held 59,974 ms after it, and the turn histogram gained one observation above 30 s.
  - **s6, +0.2 s and +2 s per round trip:** each slow `host.append` span lands in the bucket that counted it (8.005 s in (8, 10], 10.012 and 10.017 s in (10, 15]); the p99 estimate 14.9 s is within that bucket.
  - The web walk and `verify_dashboards.py` (57 queries) passed; `verify_stack.py` counts four rules.
  - **After QA (RULING-2):** a restart's catch-up before serving holds no peak (`restart_caught_up`) and one still running after the start shows from it (`restart_still_behind`); a mutant without the floor fails both (60,000 against 0). QA's 20 s SIGTERM restart with no traffic stayed Normal (the restarted serve's peak 7 ms over 26 idle turns; QA had seen 8,929 ms and Firing), and s3 at 1% still fired (Pending 03:10:09, Firing 03:10:19, Normal 03:12:21; 2.0 to 2.8 s behind, throttled ~100%, 7 catching-up 503s). The progress test waits for the first turn's observation instead of reading it on time (CI read it before it landed); three tests looped 50 times plain and 50 on one CPU, all passing. vf-host's legends name each serve by its instance id's first 8 characters.
  - **After R2 (RULING-3):** a catch-up held 40 s (past the peak window) before serving leaves no peak and nothing shows until serving (`restart_caught_up`); a mutant that counts before serving fails it and four others (60,000 against 0). The cgroup fixtures, v1 and v2 each: the host's path under the whole hierarchy, a container's namespace, a rebased container mount (all read), R2's unrelated root, a mount rebased onto another group, one from outside the namespace, a prefix-only name and v1's other controller (all absent); a mutant restoring the root fallback fails both negative tests.
- Where it's recorded: `crates/voidforge-host/src/{instruments,lib}.rs`, `crates/voidforge-telemetry/src/{process,lib,testing}.rs`, `deploy/grafana/` (vf-host, the rule, `series.txt`, `tests/`), `.github/scripts/check-grafana.py`, `deploy/verify_stack.py`, `deploy/README.md`, `deploy/RUNBOOK.md` ("When players get catching up").

### D-083: database calls and pools

- Date and package: 2026-12-16, P7.6c (iteration 2, Phase 7; slice 69). Built by dev-build to the lead's ruling (slices/69-p7-6c-db-calls/RULING.md) on the proposal beside it, with R1's pre-work folded into the SPEC. Gaps closed: G6.1 and G6.3 of the telemetry evaluation.
- Decision:
  - **One way in.** serve's run-time stores (the host's log, accounts, usernames) hold a `voidforge_store::pool::Pool`, whose only door is `Pool::acquire`; its sqlx pool is private, so a statement can't reach Postgres without it, and a source check keeps a raw pool, `pool.begin(` and `fetch_*(&pool)` out of `log.rs`, `accounts.rs` and `usernames.rs`. One `Instant` around sqlx's acquire feeds D-079's slow-acquire WARN, the wait histogram and the `store.acquire` span. **BEGIN is no longer in the acquire:** a transaction is the acquire, then `store.begin` on that connection (the two awaits sqlx's `Pool::begin` made), so D-079's `database connections are slow to acquire` now times the wait for a connection alone. No statement, await on the database or round trip was added; a reserve now drops its insert's connection before its read, as the implicit `&pool` did (one connection at a time). The lock connection and the start-up pools (bootstrap, open, migrate) are outside, and the web has no pool.
  - **Pools, by a closed name:** `db.client.connection.pool.name` is `log` (the host's one connection), `accounts` or `usernames`; never a URL, host, user or database. Recovery, replay and tests use unnamed pools: spans, no metrics.
  - **Metrics** (meter `voidforge-store`), the conventions' names where their meaning fits:
    - `db.client.connection.count` (`{connection}`, `db.client.connection.state` used or idle: sqlx's `size − num_idle` and `num_idle`) and `db.client.connection.max`;
    - **`voidforge.db.pool.waiting`** (`{request}`): callers that have gone 10 ms (`WAITING_AFTER`) without a connection, on every path (queued for one, opening one, or after their idle connection failed its check), as **D-082's held peak** (three 10 s slots, the peak of the last 20 to 30 s, live included), now shared as `voidforge_telemetry::peak`. Our own name, because the conventions' `pending_requests` is an instantaneous count. **Narrowed after the first live run:** R1's literal "every caller inside the helper without a connection" counted an instant hand-off for its microseconds, and the peak held it 30 s, so a quick log pool read 1 and a quick accounts pool under the bots' bursts read 8 (`proof/build-check/run1-count-every-caller/`). A hand-off under 10 ms is in the histogram, not here, and so is our check of an idle connection already handed to the caller (`check_idle`, one round trip): the caller holds a connection then. The check tells its own acquire through a task-local, since sqlx runs it inside that acquire's future (`pool::checking`); if the check fails, the caller is without one again and counts. **After QA (RULING-2):** the first build gated the timer on `num_idle() == 0` at entry, so a caller that found an idle connection and then lost it, to another caller or to a failed check, waited uncounted (QA's probe: 501 ms read 0), and nothing pinned the gate. Now no path is skipped, and three tests pin it. **Why 10 ms** (accepted by the lead, RULING.md): it must sit above a hand-off that isn't a wait (a connection being returned to a queued caller, and the idle ping: sub-millisecond on a local Postgres, a few ms across a datacenter network; the quick accounts pool here waited p99 4 to 9 ms under the bots' bursts) and far below a wait anyone notices (a hundredth of D-079's 1 s slow-acquire WARN; starved, the accounts pool's waits were 0.2 to 2.5 s). A caller that waits under 10 ms is in the histogram only. On a Postgres a long network away, the idle check is still not counted; a caller queued for a connection's release ping is, as it is under `slow`, and the wait histogram tells that apart (its floor rises with every acquire, not only the queued ones). **Opening a connection counts** (the lead, RULING-2): a fresh serve reads a short blip, about 3 for up to 30 s, while its pools open their connections, a real wait a caller feels; the panel says so;
    - `db.client.connection.wait_time` (s): every acquire, D-082's 25 buckets plus 60 s, so sqlx's 30 s timeout lands below the top; a failed one has `error.type` (`pool_timeout`, `pool_closed`, `io`, …);
    - `db.client.connection.timeouts` (`{timeout}`): counted from birth on panels (D-081's guarded form; it joins check-grafana's born list).
    - **The callbacks read atomics only** (sqlx's `size` and `num_idle` are atomic loads; the waiting count and peak are ours): no lock the pool's users take, no I/O, no runtime. The live pools are found through a registry of weak references that only a pool's constructor and the exporter's thread touch; a dropped pool's series go absent, and a closed one reports what its atomics say.
  - **Spans** (`db.system.name=postgresql`, P7.4's `operation`): `store.acquire` (`db.client.connection.pool.name`), `store.begin`, `store.insert` (one per append, `statements` = its rows), `store.select`, `store.update`, `store.delete`, `store.commit` (`db.operation.name` COMMIT with `outcome=committed`, or ROLLBACK with `outcome=fenced` when the write fence closed: not an error), and `store.account_lookup` (`outcome` found, created or raced) around the lookup's own calls. Statements carry `db.operation.name` and `db.collection.name`. A failure sets `error.type` from a closed list, the SQLSTATE as `db.response.status_code`, and the error status, with no message: the cause is the caller's checked line (D-079). **Never values:** every field is a fixed string or an integer; no `db.query.text`, parameters, `db.namespace`, server address or user.
  - **The command's trace reaches the write:** one append serves a whole turn, so it runs once, in the turn's trace; each command's `host.append` now links to it (`voidforge_telemetry::link`), and its children are the phases. A request's `api.request` holds its `store.account_lookup`.
  - **`serve --accounts-connections`** (env `VOIDFORGE_ACCOUNTS_CONNECTIONS`, 1 to 100, default 10, sqlx's own and the pool's size before; exit 2 outside): the API's share of Postgres's `max_connections`. The log pool stays at one connection and usernames at sqlx's 10.
  - **sqlx's own events are dropped** from stderr and both exports (`voidforge_telemetry::sqlx_kept`, in `Quieting`, so RUST_LOG can't bring them back), after an audit of every INFO, WARN and ERROR event sqlx 0.9.0 can emit on our paths. None carries a cause we don't log ourselves:
    | sqlx event | Why it goes, or stays |
    |---|---|
    | `sqlx::query` statement and slow-statement lines | Debug on our pools already; the SQL. D-079's `a database call was slow` says it |
    | `sqlx::pool::acquire` slow acquire | D-079's `database connections are slow to acquire` says it |
    | `sqlx_core::pool::inner` INFO `ping on idle connection returned error` | A cause: replaced. Our `before_acquire` hook does sqlx's check (a ping, a hard close on failure) and says INFO `an idle database connection failed its check: dropped, and another opened`, with the checked error |
    | `sqlx_core::pool::inner` WARN `error from before_acquire` | Repeats our line above |
    | `after_connect` and `after_release` errors | Unreachable: we set no such hook |
    | `sqlx_core::pool::connection` WARN `error occurred while testing the connection on-release` | **Kept**: it runs after our call returned, so nothing of ours sees it |
    | `sqlx::postgres::notice` | **Kept at WARN and above** (a server WARNING about a statement); INFO and below notices go. The migrations raise none |
    | `sqlx_postgres::options::parse` WARN `ignoring unrecognized connect parameter` | Quotes the value, which may be a secret: serve says WARN `--database-url has a parameter the database driver does not recognise: it is ignored` with the key only (cut to 40 characters, unusual characters as `?`) |
    | pgpass warnings | The line may hold a password; a failed login is our checked connect error |
    | advisory-lock, hstore, rustls warnings | Unreachable or not compiled: the universe lock is raw SQL, no hstore, no TLS feature |
  - **vf-host's Database row:** connections by pool (used, idle, max dashed), waiting (peak), connection wait p50/p99 by pool, connection timeouts (born form), the appends and their duration and slow database calls (moved here), and a Tempo list of store spans over 500 ms. No new alert rule.
  - **The done-when is amended** (plan row, evaluation row): s6 `slow` still proves the phase spans. `slow` can queue callers too (accounts read 6 of 10 on both runs, dev-build's and QA's, since every call holds its connection longer), but too briefly and too erratically to prove the gauge, so waiting is proven on a sustained starvation case, where the acquire, not the statement, dominates the lookup: the accounts pool at 2 connections, 8 bots, +0.2 s per round trip, held 4 minutes.
- Known limits:
  - sqlx pings every connection on its release and every idle one before handing it out. Under a slow Postgres a pool's next acquire can wait for its own last connection to come back: the log pool reads waiting 1, and its acquire takes two round trips. That is a real wait, not a starved pool; the RUNBOOK says how to tell.
  - The release ping is sqlx's, after our call returns: no span covers it.
  - Waiting is held 20 to 30 s after a wait ends, as world behind is.
- Proof (slice 69 `PROOF.md`, `proof/build-check/`, on scratch project `p76c` with dex as `vf-p76c-dex:ci`, torn down to the before inventory, `voidforge-dex:local` still 424c06a28e52):
  - Tests (`crates/voidforge-store/tests/calls.rs`, captured at production's filter, which `testing::capture` now uses): an append is acquire, begin, one insert (`statements=3`) and commit, in that order and apart; one transaction; a fenced commit is ROLLBACK with `outcome=fenced` and no error; a check violation is `error.type=database`, `db.response.status_code=23514`, an error with no message; the lookup's outcome and children; the gauges read within 1 s on another thread while the only connection is held (used 1, idle 0, max 1, waiting 1), the peak held after, the series gone after the drop; a 300 ms timeout counted, marked and in the histogram, whose top bounds are 30 and 60; a quick pool of 4 under 30 bursts of 4 reads waiting 0; through a relay delaying Postgres's replies 30 ms, our idle check (over 25 ms) reads 0, and a caller whose idle connection failed its check reads 1 while it opens another (after QA, RULING-2). **The probe:** a subject, issuer, email, idempotency key and a string written in the row, planted where Postgres's own failure quotes them; none in any span or line captured, while sqlx's error the code holds does carry them. The host's two-command test checks each command's append links to the real one. serve, end to end through the fake collector: the lookup under `api.request`, the link, the four phases under the real append (acquire on `log`), the three pools by name, `--accounts-connections 2` as `max`, the subject nowhere. The flag's bounds (unit and CLI), the URL-key check, the sqlx rule, the source check.
  - **Mutants, each caught:** the acquire measured around `pool.begin()`; an insert span per row; a `db.query.text` attribute; a gauge callback that waits for a free connection (the gauges test fails in 5.9 s; the timeout test, which reads the gauges on the runtime's own thread, hangs instead); every caller counted as waiting (the quick-pool test); the command-to-append link removed (the host trace test). After QA: the first build's entry gate (`num_idle() == 0`) fails the failed-check test; no hold during the idle check (QA's M2 in the new code) fails the idle-check test; a hold not released on a failed check fails the failed-check test.
  - **s6 `slow`, +0.2 s per round trip:** a lookup is acquire 201 ms (the idle ping) and select 202 ms; an append's acquire 403 ms (its connection's release ping, then the idle ping), begin 202, insert 202 to 1,412 (`statements`), commit 202 (`slow-phases.txt`). A command's trace links to the real append, whose children are those four (`slow-trace.txt`).
  - **Starvation** (`--accounts-connections 2`, 8 bots, +0.2 s for 4 minutes): accounts waiting 0 before, **8 throughout**, 0 again 40 s after; used at its max of 2; wait p99 2.49 s; at p90 a lookup took 2,420 ms of which the acquire 2,218 and the select 202 (`watch.txt`, `starve-phases.txt`). The first run, before the 10 ms grace, held 8 and 1 with Postgres quick (`run1-count-every-caller/`).
  - **s6 `conn2`:** a start with every slot filled still says `the database refused the connection: sorry, too many clients already (SQLSTATE 53300)`, exit 4, one line (P7.4's G6.4), as before.
  - **A real timeout:** one accounts connection held in a 45 s table lock: 7 acquires timed out at 30,002 ms, `error.type=pool_timeout` on their spans and the histogram, `db_client_connection_timeouts_total` 7 (its first sample, which `increase()` reads as 0: the birth form counts it), and serve's checked `account lookup failed` lines.
  - `verify_dashboards.py`: 64 queries, every panel data or naturally empty (the Tempo list found 20 traces, 163 spans). The privacy scan read 478 Loki lines and the runs' stderr: clean, its control flagging each planted value.
- Where it's recorded: `crates/voidforge-store/src/{pool,log,accounts,usernames,timing,lib}.rs`, `crates/voidforge-telemetry/src/{peak,lib,testing}.rs`, `crates/voidforge-host/src/{instruments,lib}.rs`, `crates/voidforge-server/src/serve.rs`, `deploy/grafana/` (vf-host, `series.txt`), `.github/scripts/check-grafana.py`, `.github/scripts/database.sh` (the stage now runs the store's `timing`, `checked` and `calls` binaries; the first two had been missing since P7.4), `tests/guardrails/run_fixtures.py` (the transitive-dependency case re-planted through worldgen, since telemetry → store is now a cycle), `deploy/README.md`, `deploy/RUNBOOK.md` ("When the pools are starved"), the plan's P7.6c row.

### D-084: Postgres and dex in the local stack

- Date and package: 2026-12-16, P7.6d (iteration 2, Phase 7; slice 70). Built by dev-build to the lead's ruling (slices/70-p7-6d-pg-dex/RULING.md) on the proposal beside it, with R2's pre-build concerns folded into the SPEC. Gaps closed: G6.5 and G6.6 for the local stack; carries P6.2's I1 (dex's cause next to serve's 500) under Phase 6's N1 (no email or username shipped).
- Decision:
  - **A second collector, from the image we already pin.** The stack gains a `collector` service: otelcol-contrib 0.162.0, the binary inside the pinned otel-lgtm 0.36.0 image, run with our own config (`deploy/collector/collector.yaml`), exporting OTLP/HTTP to otel-lgtm. **otel-lgtm itself doesn't change**, so the owner's next `just up` doesn't recreate it and his telemetry history is kept. (The proposal's alternative, a config mounted into otel-lgtm's collector, would recreate it once and lose that history.) No new image, no new licence: Apache-2.0, as the image's collector already was.
  - **Postgres, every 10 s** (`service.name=postgres`, `job="postgres"` in Prometheus), as the app role over the compose network, `connect_timeout=5`:
    - `voidforge.postgres.connections`: client backends across the cluster, from `pg_stat_activity`;
    - `voidforge.postgres.connections.limit`, `limit` = `all` (`max_connections`) or `ordinary` (minus `superuser_reserved_connections` and `reserved_connections`: what a role that isn't a superuser, dex's, can use);
    - `voidforge.postgres.database.size`, `database` = `voidforge` or `dex` only (the scratch universes stay off the board; *widened by D-087* to every database but the templates);
    - `system.filesystem.usage` (free, used, reserved; free is what an unprivileged writer sees, `f_bavail`) and `system.filesystem.inodes.usage`, for the filesystem under `/pgdata`.
    Every other resource attribute (host, address, collector id) is cleared; nothing carries the DSN. A Postgres the collector can't reach is a gap on the panels, never a 0, and the disk's series go on.
  - **The data volume is mounted read-only into the collector (the ruling's condition 2):** `postgres-data:/pgdata:ro`, read for filesystem stats only (`host_metrics`' filesystem scraper with `include_virtual_filesystems`, restricted to that mount point). Nothing in the config opens a file there. On a Docker named volume that filesystem is Docker's own disk, shared with every other volume and image on it: what the panel and the healthcheck measure is what Postgres can still write.
  - **The healthcheck (G6.6), option A:** `pg_isready` is replaced with a check that writes nothing. It fails, naming the cause on its output, when:
    - free space under Postgres's data is below `VOIDFORGE_PG_MIN_FREE_MB` (default 1024 MiB), or free inodes below 1% (`df -Pk`, `df -Pi`, as the `postgres` user sees them);
    - **the disk can't be read** (R2's finding, RULING-3): a `df` that fails, or gives no number where the size or inode count should be, fails the check as `disk: the check failed: …` with df's exit code and first error line, never read as full or as healthy (the first build's probe went on to the connection check and exited 0). A threshold that isn't a whole number fails the same way. A filesystem that keeps no inode count (`-` or 0 in `df -Pi`, as btrfs gives) skips the inode test and says so on the health log: there is nothing to run out of, and free space is still checked. The script runs under `set -u`, so an unset variable fails the check, naming it;
    - **every ordinary slot is taken**: it connects over TCP as `voidforge` (2 s connect timeout, 1 s statement timeout) and compares the other client backends with `max_connections − superuser_reserved − reserved`;
    - the table is full (`too many clients`, `remaining connection slots are reserved`), or the check can't connect or answer at all.
    Each failing check names its cause in Docker's health log at once; Docker marks the container unhealthy after 30 failing checks in a row (2 s apart, about a minute), the same retries `just up`'s wait uses.
    **Why it connects as `voidforge`:** in the local stack the app role is the image's superuser (`POSTGRES_USER`). So the check still gets in when only reserved slots remain, and reports that dex (an ordinary role) is locked out; and since serve connects as the same role, the probe connecting means serve can connect. The superuser app role is the local stack's only; the deployment plan picks its own (the lead's NOTES). The check counts every client backend but its own, so a full table never reads as one free slot.
  - **Postgres runs under an init (`init: true`), found by the restage.** The image runs the postmaster as the container's PID 1, so any process orphaned inside the container is adopted by it, and Postgres 18 treats an adopted child that exits other than 0 or 1 as a crash: it ends every backend and recovers (`untracked child process … exited with exit code 2`, then `terminating any other active server processes`). This PR's `CMD-SHELL` check brings the exposure: Docker kills the check's `sh` at its timeout (a Postgres stalled mid-query), the psql it forked is left behind and then exits 2, and the owner's whole Postgres would restart, serve stopping on its lost universe lock. QA reproduced exactly that without an init (`Health check exceeded timeout`, then `untracked child process … exited with exit code 2`; slice 70 `proof/qa/run/hc-timeout-orphan.txt`). The restage hit it twice through its own `sh` session holders (`proof/build-check/conn-run2/`, `conn-run3/`): `serve stopped exit="unclean" cause="lock_lost"`. eefe4f9's `CMD pg_isready` had no such exposure (QA's F3; corrected): one process with no child, which the shim reaps when Docker kills it. Any `docker exec … sh` that forks and is killed would have it too; the repo's other execs run psql, pg_dump or pg_restore directly. With an init as PID 1 the orphan is reaped there; Docker's stop signal (SIGINT, Postgres's fast shutdown) is forwarded, and a stop is still clean (exit 0, no recovery on the next start). `test-pg-health.py` runs every case with compose's own `init` and orphans a failing psql: no restart, a held session survives; without the init (a mutant) the session is gone.
  - **dex's log (I1 and N1): an allow-list, not redaction.** dex's container logs through Docker's fluentd driver to the collector (`127.0.0.1:24224` only, the ruling's condition 3). `just logs dex` still shows dex's raw lines, from Docker's local cache (dual logging, on by default since Docker 20.10): they stay on the host, as before, and only the collector's output leaves it. The collector parses dex's text form (`time=… level=… msg="…" …`) and ships a record only if its level is ERROR and its message is one of dex's own **constant** ERROR messages (`deploy/collector/dex-errors.txt`: all 203 in dex v2.46.0's source, none with a format verb or concatenation, so a message never holds a value). What ships is that message, severity ERROR and one attribute, `error.type`, a fixed class from dex's error: by SQLSTATE class (`storage_connection` 08, `storage_auth` 28, `storage_missing_database` 3D, `storage_resources` 53, `storage_shutdown` 57), else `storage_unreachable` (connection refused, no such host), `storage_other` (another `pq:` error), `timeout`, `unclassified`, or `none`. **Never dex's `err=` text or any other field**, since those carry emails, usernames and connector errors. **Text a user types never selects a class** (QA's F1): `err` is matched only as a top-level key, by consuming whole `key=value` pairs from the start of the record (an unquoted value never starts with a quote), so `err=` inside another field's quoted value (a login typed as `a err=pq:(53300)`) is never the error; the first build's unanchored match shipped that login's failure as `storage_resources`. Anything else (INFO, WARN, DEBUG; an ERROR whose message isn't listed; a line that isn't dex's text form, as a start-up failure's bare line is) is replaced by one fixed line, `a dex record was not shipped`, with only its `reason` (`level`, `unlisted`, `unparsed`), so the board counts what was held back.
  - **dex never waits on its log (condition 1):** `fluentd-async: "true"` lets dex start and run with the collector stopped or absent, and reconnects when it returns; lines written meanwhile go to a buffer that drops when full, never blocks. Without async, Docker refuses to start the container while nothing listens. `mode: non-blocking` with a 4 MiB buffer is a second guard; async alone already doesn't block (a 20 MB burst with no collector takes 0.4 s either way). dex doesn't depend on the collector in compose.
  - **`vf-stack`, *Postgres and dex*:** connections against both limits, free space and free inodes, database sizes, dex errors by class, dex records not shipped by reason, and a logs panel of dex's errors beside serve's WARN and ERROR lines. No new alert rule (the healthcheck is the signal; the deployment plan routes).
  - **The privacy scan reads dex now** (`deploy/privacy_scan.py`): its Loki query no longer excludes dex, and `--dex-fluent HOST:PORT` sends a dex control line through dex's own path (Docker's fluentd driver, tag dex) carrying a canary email and username in its fields and error. It must come back as dex's sanitised record (message and `error.type=storage_shutdown`), or there's no verdict: an empty dex stream is never clean. A canary that comes back is a finding.
  - **The done-when is amended** (plan row, evaluation row): G6.6 asked for a healthcheck "that does a write as the app's role". It writes nothing (R2, the lead's ruling): a write per 2 s into the owner's universe is a cost and a risk, and free space, free inodes and a connection as the app role already fail on everything a write would. A read-only filesystem is the one cause a write would catch that this doesn't: Postgres then fails on its own and stops answering.
- **The owner's next `just up`:** compose recreates `postgres` (its healthcheck changed; the data volume is kept, and serve's connections drop once, as on any Postgres restart) and `dex` (its logging changed), and starts `collector`. otel-lgtm is untouched: history kept. No manual step. To go back, check out the earlier `deploy/compose.yaml` and `just up`: postgres and dex are recreated as before, and the collector is left running as an orphan until `docker compose -f deploy/compose.yaml up --remove-orphans` (or `just down`) removes it.
- Known limits:
  - dex's WARN lines aren't shipped (some are about storage too). A shipped WARN would need its own list; the dropped count by reason shows how many there are.
  - Docker's fluentd driver has no disk buffer: lines written while the collector is down beyond 4 MiB never reach Loki, and with them dex's ERRORs from that window; `just logs dex` still has them.
  - A message dex adds in a later version is `unlisted` until `dex-error-messages.py --source` is rerun on the bump (docs/versions.md says so).
  - The healthcheck's connection test needs a free superuser slot; when every slot is taken it reports the table full, correctly, but can't count what's in it.
  - With every ordinary slot taken, dex keeps answering from the connections its pool already holds (logins went on returning 200 on the stage); only a new connection is refused. The healthcheck says so before dex needs one.
  - A completely full disk stops Postgres: it PANICs on its WAL and, unable to finish recovery, shuts itself down (the container exits 1). That is Postgres's own behaviour; on the owner's named volume the data stays, and after freeing space `just up` starts it and it recovers from its WAL. The build's restage volume was a tmpfs, which empties when its container stops; QA restaged the recovery on a tmpfs kept mounted by a holder container (slice 70 `proof/qa/run/disk-recovery.txt`): freed and started again, Postgres replayed its WAL with all 1,000 prior rows and both inserts acknowledged after the fill, and a new write committed.
- Proof (slice 70 `PROOF.md`, `proof/build-check/`; project `p76d-up` for the owner upgrade and `p76d` for the stage, dex as `vf-p76d-dex:ci`, both torn down to the before inventory, `voidforge-dex:local` 424c06a28e52 after every phase):
  - **By effect in CI** (`just lint`, the lint job): `test-pg-health.py` runs the healthcheck from compose in the pinned Postgres image through idle, one ordinary slot free, every ordinary slot taken, every slot taken, released (no session of its own left after 20 checks), the server frozen (failed within its bound) and resumed, no server, the disk above and under the threshold and released on a 96 MiB tmpfs, inodes under 1% and released, and an orphaned psql (no restart). The disk probe's 16 injected-`df` cases (after R2, RULING-3; the same script in the image's own shell, `df` and `psql` stubbed): failing (loud, silent, after its header), empty, header only, malformed, under the threshold, a threshold that isn't a number, `df -Pi` failing, empty and malformed, inodes under 1%, no inode count (`-` and 0, skipped and said), and an unset password (named by `set -u`). Mutants caught: no connection check, any failure read as full, the check counting itself, no disk check, df's exit not checked, no number check, the inode count unchecked, no `set -u`, postgres without an init. `test-dex-logs.py` sends 31 fixture lines (canaries in fields, `err=` text, quotes, unicode, duplicate and case-variant keys, multiline, a 20 KB line that Docker splits in two, unlisted messages, INFO, malformed) through Docker's fluentd driver into the real config: of the 32 records, 17 shipped as listed with their class and nothing else, 15 became the dropped line with their reason, no canary out. With the collector down, a container with dex's own logging options starts, runs and writes 20 MB without blocking, and its later lines arrive when the collector comes back. Mutants caught: route everything, keep the raw body, the class is the `err` text, keep every attribute, any level, `err` matched anywhere, a quoted value read as unquoted (after QA), and dex's driver without async (it can't start). `dex-error-messages.py --check`: the list is dex v2.46.0's 203 messages.
  - **The owner's upgrade** (run 3, the final compose; one directory updated in place as a checkout): eefe4f9 up healthy; this branch's first up recreated postgres and dex, created the collector, and left otel-lgtm running (same container; the Loki and Prometheus markers planted before were still there), the volume, a marker row and dex's store kept; verify_stack passed every check; a repeat up recreated nothing; a rollback to eefe4f9 was healthy with everything kept, the collector left as an orphan with compose's warning until `--remove-orphans`. The volume is mounted `mode=ro` (a write from inside: `Read-only file system`); the port is `127.0.0.1:24224` only. Run 1 replaced `deploy/` instead of updating it and left otel-lgtm's dashboards bind on a deleted directory: a rehearsal artifact, kept.
  - **s6 conn, under the bots:** 15 clients healthy; 75 approaching; at 98 a new dex session is refused (`remaining connection slots are reserved`) and the check says `every ordinary slot is taken` from its first run, unhealthy about a minute later; the panel showed 97 against ordinary 97 and all 100; serve answered and the 8-minute bot run completed (1,414 commands accepted); at 100 the check said `the table is full`. Released, healthy, 3 backends (no session of the check's left). **conn2:** the collector started into a full table stayed healthy, logged `too many clients`, and its connection and limit panels went to a gap, never 0, while disk went on; released, they came back.
  - **s6 disk** (768 MiB tmpfs, threshold 160 MiB, under the bots): free fell on the panel 728 → 315 → 126 → 85 MB; the check failed at 09:44:11 naming the disk, unhealthy at 09:45:03, while app writes still succeeded; writes failed at 09:45:17 (`No space left on device`, 2 MiB free); Postgres then PANICked and shut itself down (above). **Inodes** (20,000): at 148 free the check failed naming them, the panel read 0.73%; at 0, `could not create file`; removed, healthy.
  - **Condition 1 on the real dex:** collector stopped, nothing on 24224, dex restarted healthy in 3 s and served 6 logins; the collector back, dex's lines flowed again.
  - **N1 and I1:** a wrong password at dex's login form: raw `failed login attempt: Invalid credentials.` with `user=<email>`; in Loki the message and `error_type=none` only. dex's role refused: `failed to get signing algorithm` and `failed to issue tokens`, `storage_auth`. **s5-i1:** a registration with dex's password table refusing rows: serve's `registration failed outcome="dex_unknown"` and dex's `failed to create password`, `storage_other`, both at 09:48:04.439 in Loki.
  - **The privacy scan** over the stage's Loki, dex included: 37 lines (dex 25), the OTLP control and dex's control through the published fluent port both back as required, clean. **The raw route:** a second collector with the raw-body mutant, one canary dex line through it: the same scan fails with `loki dex …: an email address`. A first run with stderr floors from before an otel-lgtm recreate gave NO VERDICT, as it should.
  - **The init**, found here: the release of the stage's own session holders twice restarted Postgres (`untracked child process … terminated by signal 15`) and stopped serve on `lock_lost` (`conn-run2/`, `conn-run3/`); under `init: true` the same release restarted nothing.
  - `verify_dashboards.py`: 72 queries, every panel data or naturally empty, vf-stack's eight all data.
  - **After QA (RULING-2):** F1, `err` as a top-level key only, with three fixtures (a typed `err=` with no real one is `none`, also behind an escaped quote; the same before a real `(08006)` is `storage_connection`) and the unanchored pattern as a mutant, caught. QA's suggested pattern still split `user="a err=…"`, reading `"a` as an unquoted value: an unquoted value now can't start with a quote (slog quotes any value holding a space or quote), with that as a second mutant; and `err`'s own quoted value may run to the line's end, so the 16 KB cut of a long error stays `unclassified`; F2, `VOIDFORGE_PG_MIN_FREE_MB` passed into postgres's environment (1024 unset; a created container with 500 has 500), checked by `test-pg-health.py`; F3, the exposure's attribution corrected above.
- Where it's recorded: `deploy/compose.yaml` (postgres's healthcheck, dex's logging, the `collector` service), `deploy/collector/` (`collector.yaml`, `dex-errors.txt`), `deploy/grafana/` (vf-stack, `series.txt`), `deploy/privacy_scan.py`, `deploy/verify_stack.py`, `.github/scripts/` (`dex-error-messages.py`, `test-dex-logs.py`, `test-pg-health.py`; in `just lint` and CI's lint job), `deploy/README.md`, `deploy/RUNBOOK.md`, `docs/versions.md`, the plan's P7.6d row.

### D-085: serve's replay verifier

- Date and package: 2026-12-16, P7.6e (iteration 2, Phase 7; slice 71). Built by dev-build to the lead's ruling (slices/71-p7-6e-replay/RULING.md) on the proposal beside it, with R1's pre-work (bars A0 to A7, §1 to §7) folded into the SPEC. Gaps closed: G7.2 (the replay span carries its result and finding) and G7.3 (verification that runs where the log's build runs, with a verdict on the board).
- Decision:
  - **serve verifies its own log.** Replay never crosses builds (D-038) and every build is per commit, so the one process that is both the log's build and long-lived is serve. A background task replays one interval per period (`--verify-every-secs`, env `VOIDFORGE_VERIFY_EVERY_SECS`, default 60; 0, or 10 to 86400, anything else exit 2): the closed interval `(k, k1]` between two consecutive snapshots, through the same `verify::load` and `verify::check` as recovery and `voidforge-replay`, ending on k1's state hash.
  - **What it covers, in order:** after each new snapshot, the interval behind the newest snapshot first (recovery never reads it: s7 `old`), then every verifiable interval oldest first, cycling. An interval holding any record of another build is **skipped**, never run and never refused (A3): classified by one SQL count per new interval, in the same read.
  - **Never the host's time (A0):** a pool of its own (`replay`: one connection, opened only while a run reads, `default_transaction_read_only=on`, `statement_timeout` 30 s), never the `log` pool or the lock's connection; each run reads in one `REPEATABLE READ, READ ONLY` transaction (A6: one moment, even under live appends and snapshots), which ends before the replay; the replay runs on a blocking thread, never a runtime worker. The read is bounded (25 s), the replay too (60 s): past either, the run is `error` (`timeout`).
  - **The 10 s floor (§9, the lead's amendment):** a back-to-back loop (B) raised serve's append p99 3.2× under the 8 bots (4.93 to 15.97 ms) while step p99 held. That is an upper bound confounded by the harness: each of its ~8 iterations a second was a fresh `voidforge-replay` process and connection plus two `docker exec psql` and a Python parse, not one in-serve read per period. One interval cost ~10 ms wall (p99 20 ms) and at most 9.6 MB. The floor caps the worst allowed case at one interval every 10 s, ~600× rarer than B, and C measured that case: append p99 4.928 ms against baselines of 4.930 and 4.931 ms, step p99 unchanged (slice 71 PROOF.md).
  - **Never the exits (A1):** serve drops the verifier before its drain; the replay asks between records and stops within one, recording nothing.
  - **Report only (A2):** a finding never changes what serve does. serve serves from the newest snapshot plus the tail, verified at every start; a divergence behind it is damage to the history, not to the live state.
  - **The verdict is sticky for the process (§1):** `diverged` and `refused` stay; an error or `none` never overwrites a verdict; `verified` replaces only `none`. Off is a period of 0 with verdict none, said once at start, never "stuck". **After R1 (RULING-4):** diverged outranks refused, so a divergence found after a refusal is never hidden from the rule: the verdict becomes `diverged` and the finding moves to it; a later refusal doesn't take it back.
  - **Signals:** each run is a root `replay` span (`binary`, `from_seq`, `to_seq`, `result`, and on a finding `seq`, `kind`, `error.type`, status Error); `voidforge-replay`'s own span carries the same. Metrics: `voidforge.replay.runs{result}` (born at 0 for each of verified, diverged, refused, error, none; D-081's birth form, never `rate`), gauges for the period, the verdict, the finding's seq by `kind` (a closed list of 14, anything else `other`), verifiable and other-build intervals, the last interval's seqs, and the last attempt, success and full pass as Unix seconds. A line: DEBUG for verified and none, WARN with seq, kind and the interval for a finding, WARN with `error.type` for an error. Never expected or found values, nor an error's text (D-047; the restage's planted value proves it).
  - **`vf-replay-diverged`** (folder Voidforge, group voidforge-replay) fires on `max(voidforge_replay_verdict) == 2`, at once, NoData with serve gone, and notifies no one until the deployment plan routes it.
  - **Why refused doesn't alert (the case both ways):** inside an interval the classification called this build's, refused comes from a record changed by hand: its rules version disagreeing with serve's (serve refuses to start on another, so no serve wrote it), or its build changed after the interval was classified (an interval is classified once; the fourth known limit). *For* alerting: that is a changed history too. *Against*, and chosen: it is a provenance mismatch, not a world that replays differently, and its next step (run `voidforge-replay` by hand, which names the record) is the same either way; the rule's meaning stays one thing, "the log doesn't reproduce what it recorded". Refused shows on vf-host's verdict (red, as a result: RULING-3) and in a WARN line, and is sticky. Adding it to the rule later is a one-word change (`== 2` to `>= 2`).
- **What Tom sees on `just serve`:** one more line at start (`the verifier replays one interval between snapshots per period`), one more connection to voidforge_dev for the length of each read (a second or so a minute, then closed), and vf-host's *Replay verification* row. On his per-commit checkout the coverage is the intervals written since his last rebuild: the first is verifiable once the new build writes one snapshot (1,000 records or a clean stop; the interval from the old build's last snapshot verifies, since a start snapshot is decoded under its own build). `VOIDFORGE_VERIFY_EVERY_SECS=0 just serve` turns it off. **After QA (RULING-3):** `just serve` now exports to the stack's collector unless `OTEL_EXPORTER_OTLP_ENDPOINT` says otherwise (empty turns it off), as `just images-up` does, so the row fills on his path; and Grafana loads the new rule only after `docker compose -f deploy/compose.yaml restart otel-lgtm` once, which keeps the data (P7.6d's `just up` deliberately doesn't recreate otel-lgtm). `deploy/verify_stack.py` expects the five rules. The runs panel and the verdict draw each result in a fixed colour (verified green, diverged and refused red, error orange, none grey), pinned by `check-grafana.py`.
- Known limits:
  - Not sticky across a restart or a rebuild: nothing is persisted (A4). A restart re-finds a divergence within one full pass on the same build; a rebuild skips the old build's intervals.
  - Per-build coverage: another build's intervals are never verified here, so a per-commit dev checkout covers little; `voidforge-replay --build <id>` by hand covers the rest.
  - The tail after the newest snapshot isn't covered (recovery replays and checks it at every start).
  - The intervals list is classified once per interval; a record of another build written into an old interval later (only by hand) is caught as refused, not skipped.
  - The rotation falls behind when snapshots come faster than one per period (1,000 records a period: about 17 records/s at the 60 s default): every run then takes the new newest interval, and the older ones wait. The growing *last full pass* age shows it (R1's N2).
  - A0's two promised tests were narrowed (R1's N1): the log pool's acquires during a run aren't tested, since the verifier can't reach that pool (it is built from the URL and never given the host's `PgLog` or the lock's connection); the runtime worker is, by `the_replay_leaves_the_runtime_s_worker_free` (a current-thread runtime's timer fires during a 400 ms replay), which kills R1's M-inline mutant (the replay run inline).
- **After QA (RULING-2):** a record of the wrong shape (`LogError::Corrupt`: `jsonb` can't hold invalid JSON, so it is valid JSON that isn't a record), inside an interval of this build, is a finding for serve's verifier: `diverged`, kind `malformed`, at its seq, sticky, and it fires the rule. dev-qa's live stage found it had read as an `error` run, leaving the verdict `verified` with nothing on the board pointing at it. `voidforge-replay` keeps calling it an input error (exit 4): its exit codes don't change, so for this one damage serve's verdict and the tool's exit code differ, by design. The verifier reads through `verify::load_with` with `corrupt_is_malformed`; the tool keeps `load`. Every run that chose an interval now records it, on the span and the gauges, whatever the result, a failed read included.
- Proof (slice 71 `PROOF.md`, `proof/measure/`, `proof/restage/`; scratch project `p76e-m`, dex as `vf-p76e-dex:ci`, torn down to zero):
  - **§9, the gate** (nightly sim, 8 bots, 30 min each): baselines A and A2 append p99 4.930 and 4.931 ms; C, a replay every 10 s (the floor), 4.928 ms; step p99 unchanged in all (command 99.0 µs). B, back to back, 15.97 ms: the harness-confounded upper bound above.
  - **s7 `old`, the done-when** (Tom's `just seed-reset` and `just serve` on the scratch stack): a record behind snapshot 1000 changed, serve restarted; recovery started from 1422, the verifier found seq 10 (`outcome`) 10 s after the newest interval verified, and vf-replay-diverged fired 19 s later, with no person running replay. One root `replay` span, status Error, with seq, kind and the interval; Loki holds neither the planted nor the found value (the same selector finds the verifier's lines). `just replay postgres --from 0 --to 1000`, the RUNBOOK's step, names the record.
  - **The other states, restaged:** a held lock past the read deadline is an `error` run (`timeout`) with serve serving and the verdict held; an interval stamped with another build is skipped (other_build 1, verdict verified, the rule resolved); off says so at start and on the panel; the bound exits 2; every stop was clean with the verifier running.
  - **Tests and mutants:** the verdict, the rotation, the full pass, the flag, the closed kind list and the CLI span as unit tests; in Postgres the bounded read, the one-moment snapshot, both read-only layers, the lock untouched, 200 intervals read under a live writer all verifying, the classification, and serve end to end through the fake collector. Mutants caught: READ COMMITTED, a writable session, other-build intervals verified, a verdict that isn't sticky; `parent: None` dropped is equivalent (no ambient span at spawn).
- Where it's recorded: `crates/voidforge-server/src/verifier.rs` (new), `serve.rs` (the flag, start and drop), `crates/voidforge-store/src/log.rs` (`records_between`, `ReadSnapshot`, `replay_pool`, the intervals' SQL), `verify.rs` (`load`, `check_until`, `KINDS`, `Outcome`), `pool.rs` (`replay`), `voidforge-replay`'s span, `deploy/grafana/` (vf-host's row, the rule, `series.txt`), `.github/scripts/check-grafana.py` (BORN; `replay` as a symptom rule kind), `deploy/RUNBOOK.md` (*When the log behind a snapshot doesn't replay*), the plan's P7.6e row.

### D-086: the Phase 7 repair round

- Date and package: 2026-12-16, the Phase 7 gate's repair round (iteration 2, Phase 7). Built by dev-build to the lead's ruling (mission phase7-gate/repair-ruling.md, on repair-proposal.md beside it) on R2's review (one HIGH), R1's (G-1 to G-8), QA's interim results and the blind diagnosis (31 of 33 episodes diagnosed from Grafana alone; dev-qa's comparison).
- Decision:
  - **No stored text in serve's telemetry (R2's HIGH).** A record that isn't a record (`LogError::Corrupt`) used to carry serde's error, which quotes the stored value, into `serve stopped`'s `error`, its span and Loki. Now `Corrupt` is `{ seq, field, detail }`: its Display is only `stored record N is invalid: <field>` (`field` a closed set: the line, kind, player, idempotency key, payload, outcome, events, …), and `detail` has no Display and a Debug that prints `withheld`. Fixed at the type, not only at serve's boundary, so no later `{e}` can leak it.
  - **The snapshot's header text is withheld too.** A snapshot header naming a build, or a header that doesn't decode, is stored text. `RecoverError::telemetry()` renders every variant of RecoverError, SnapshotError and ReplayError by name, with no wildcard, so a new variant can't fall through to its Display. *After R2's second round:* no build read from the database is ever named, whatever its form, on any side: the snapshot row's (it was rendered raw as the build recovery expected), the header's, and a log record's. A form is not provenance (`0.1.0-canarySecretXYZ+deadbee` has the workspace's form), so the first round's "named when it has the workspace's form" is gone. Telemetry names the seq, which sides disagreed (the snapshot's header against its row; a record against the running build) and serve's own running build, which comes from the binary. Episode 16's bar, "refused, build, seq 2003", is unchanged. serve's recovery uses it on every path. The verifier was already closed: its `Outcome` carries a closed result, kind and seq, never a finding's expected or found text.
  - **The CLI alone shows the detail.** `voidforge-replay postgres`, `inspect` and `golden` print `LogError::local_text()`, which quotes the stored value: that's the owner's offline debugging tool, run by hand against a database they can already read, and its output goes to their terminal, not to telemetry.
  - **A panic is its location, never its message (catch_panic, QA).** A panic's payload can quote anything the code had at hand. serve installs a process panic hook first in `main`: stderr gets `thread '<name>' panicked at <file>:<line> (its message is withheld, D-086)`, plus the backtrace when `RUST_BACKTRACE` asks; the hook records the location by tokio task id, and `panics::joined` renders a `JoinError` as `panicked at <file>:<line>` or `was cancelled`. catch_panic's 500 (`error.type=panic`), and serve's `recovering:` and `starting:` failures, use it.
  - **Every Postgres test binary runs in CI (R1's G-1).** `replay_read`'s Postgres tests were never in database.sh's filter. They are now, and `.github/scripts/check-db-filter.py` guards it. *After R2's second round:* it reads nextest's actual selection, not the filter's text. database.sh lists what its own filter selects (`cargo nextest list --run-ignored only`, JSON), and the check fails the run when any test marked `needs Postgres` isn't selected, by binary and test name. A narrowed arm (`binary(=replay_read) & test(=__nonexistent__)`) and a third Postgres test in crash.rs (R1's N1) both fail, shown by effect on the real script. A mark mentioning Postgres in another form needs a named exception (`crash_nightly_postgres`, run by `--nightly-crash`), and a stale exception fails. A mark outside `crates/<crate>/tests/<name>.rs` fails, closing N1's second blind spot. The lint job runs its self-test.
  - **dex's liveness in Grafana (the blind diagnosis's miss, episode 17).** The stack's collector probes dex's discovery URL (`http_check/dex`, every 5 s, 2 s timeout). A transform keeps only a closed `reason` (`timeout`, `unreachable`, `other`) and the status class, never the error's text or the URL. vf-stack's *dex answers its discovery URL* draws *answers* or *not answering* by reason. A 15 s pause showed as two `timeout` points, a stop as `unreachable`.
  - **A 6th rule, `vf-pg-disk-low` (the gate's disk episodes).** *After R1 (R1-R1):* the threshold is read as `max(max_over_time(…[1h]))`, since it comes from a query on Postgres: with `last_over_time([30s])` a full disk that took Postgres down turned the firing rule into NoData within 30 s. A lowered knob now takes up to 1 h to show (RUNBOOK). A full disk took Postgres down in all three fills, for good when the WAL can't be written, and the free-space panel had shown it 60 to 140 s ahead with nothing firing. The rule fires at once when free space under Postgres's data is below **twice `VOIDFORGE_PG_MIN_FREE_MB`**: the healthcheck's own threshold, exported by the collector (`voidforge.postgres.min_free`, from the same variable and default), so the two can't disagree and a small disk isn't under a fixed line. It warns before the healthcheck fails. Group voidforge-disk, folder Voidforge, label `voidforge: disk`, NoData with no data, notifying no one. `verify_stack.py` expects six rules.
  - **An invalid threshold reads NoData, never 0.** The collector's `sql_query` exports a NULL value as 0, which would make the rule `free < 0` and silently off (found live, not in review). The knob's SQL returns no row for an invalid value (`WHERE ok`), and keeps a CASE so Postgres can't fail the cast at plan time. Planted live: `abc` and `0100` read NoData, with no collector error. `test-collector-probes.py` (CI, with planted breaks) runs the real config beside a scratch Postgres and a stand-in dex: the knob's values (1000, `abc`, `0100`, a quote), and dex answering, paused and gone, with nothing exported but `reason` and the status class.
  - **The healthcheck refuses a leading zero** (`0100`): the shell would read it as octal.
  - **Smaller fixes:** vf-host's queries all filter by `job` (G-2); the leaderboard failures are counted from birth, and the verifier's ages read through `last_over_time` (G-3); serve's lost-lock exit test bounds the real exit, 3 s plus margins (G-5); privacy_scan says NO VERDICT on a stderr with no tracing lines (it skipped it silently); pool.rs's waiting wording.
  - **check-grafana's holes (R1's G-8).** Window functions over a born counter (deriv, delta, idelta, resets; `rate (` with a space), a born counter read bare outside the birth form (so a difference with no birth term), a birth term without braces (its guard is now checked), a guard without its `or START offset w` half, a gauge with no window, a selector with no exact `job`, `or vector(0)` on a dashboard, and an absence rule whose noDataState isn't Alerting all fail. The verdict stat's and dex's state mappings are pinned, text and colour. Each is planted in the self-test, and each passes the old checker.
  - **The owner's path (G-7).** The README says to stop `just serve` before the first `just up` after a pull (postgres may be recreated, and serve exits 6 on the lost lock; nothing is lost), that `just up` recreates any changed service, and when otel-lgtm needs its one restart for the 6th rule: not for Tom, whose first `just up` recreates it anyway (resetting Grafana's history once); once on a stack already at P7.6e. The RUNBOOK gains the disk rule, dex's panel, *When Grafana has a hole* (otel-lgtm's own series vs only the apps': episode 11), the 401s a by-player search misses (episodes 9 and 20), and the panic line.
- Known limits:
  - **G-5:** a panic on serve's control thread itself isn't inside the 3 s exit bound.
  - **G-6:** the `serve` span can be lost when a long recovery or start is interrupted; the exit stays prompt.
  - **The knob:** a `VOIDFORGE_PG_MIN_FREE_MB` holding a quote breaks the collector's query (an error each scrape, in `just logs collector`): the disk rule reads NoData, and the other Postgres series keep flowing. Any invalid value reads NoData, not firing; the healthcheck refuses it at the same time. The query accepts at most 9 digits (999,999,999 MiB) while the healthcheck takes longer values, so a 10-digit knob reads NoData with a working healthcheck (R1's N3; no disk is that big).
  - **dex's outage is visible, not alerted:** the panel, not a rule. An alert belongs with the routing. *(Since slice 75, D-097, a rule fires on it too; routing it is still the deployment's.)*
  - **The panic's message is withheld everywhere in serve, stderr included:** the location is the clue, and reproducing it locally gives the message.
  - **The CLI keeps the stored detail** (above): the owner's offline surface.
  - **The guard checks database.sh's filter, not database.sh's call of it:** deleting the check's line from the script would pass, and only review sees it.
  - **vf-api-5xx reads NoData when idle (dev-qa's gap 15):** making it Normal needs `or vector(0)` or noDataState OK, which D-081 rejected on purpose (no traffic isn't healthy). Not a one-line change; the routing decides what `DatasourceNoData` notifies.
  - **dev-qa's gaps 1 to 14** (the blind diagnosis's summary), each diagnosed from Grafana in its episode, are about alerting and attribution: a corruption found at serve start fires no rule (1); no rule for a crash or restart loop (2); an abrupt death or a restart faster than `vf-serve-absent` leaves no alert (3); a freeze is seen only after it ends (4); dex's liveness, now a panel (5); a login that never returns has no outcome (6); connection exhaustion isn't attributed by application (7); the disk, now a rule (8); intake loss with Grafana up fires nothing (9); no lock-wait visibility in Postgres (10); refused-invite and registration bursts are unalerted, and invalid invites aren't rate-limited (11); a mild CPU throttle shows only on vf-host (12); `vf-replay-diverged` clears with its process, and refused has no rule (13, D-085); serve needs a supervisor after `lock_lost` (14).
  - **Deployment carries** (the mission SPEC): web catch_panic (rendering only the location, as serve's does), routing the six rules, serve as a non-superuser role, Grafana's own absence, dex's log buffer, G1.4 (a supervisor, and gap 2's loop alert), and the deployed G6.5 (a Grafana rule on the database's free space, not only a healthcheck) and G6.6.
- Where it's recorded: `crates/voidforge-store/src/log.rs` (Corrupt), `crates/voidforge-host/src/lib.rs` (`RecoverError::telemetry`), `crates/voidforge-store/src/{snapshot,verify,golden,pool}.rs`, `crates/voidforge-server/src/{panics,serve,main}.rs`, `crates/voidforge-server/src/api/error.rs`, `crates/voidforge-server/tests/serve.rs`, `crates/voidforge-replay/src/main.rs`, `.github/scripts/{database.sh,check-db-filter.py,check-grafana.py,test-pg-health.py,test-collector-probes.py,check-log-lines.py}`, `.github/workflows/ci.yml`, `deploy/collector/collector.yaml`, `deploy/compose.yaml`, `deploy/grafana/` (the rule, vf-stack, vf-host, series.txt), `deploy/verify_stack.py`, `deploy/privacy_scan.py`, `deploy/README.md`, `deploy/RUNBOOK.md`.

### D-087: database sizes cover every database

- Date and package: 2026-12-17, a follow-up to the Phase 7 gate (the lead's ruling, mission phase7-gate.md "Post-closure finding", on dev-qa's finding from the blind re-check's key).
- Decision:
  - `voidforge.postgres.database.size` covers every database but the templates (`WHERE NOT datistemplate`), not only `voidforge` and `dex`. Tom's `just serve` runs over `voidforge_dev`, so with D-084's two names a disk filled by his game's data read "outside the database" on vf-stack and pointed at the wrong culprit (re-check episode 4). vf-pg-disk-low itself was right.
  - Database names are operator-chosen, not player data.
  - `just db-test`'s per-test databases (`_sqlx_test_*`, one per `#[sqlx::test]`, about 200 in a run on the local stack) are summed into one row named `_sqlx_test_*`. Their space is counted, without 200 short-lived series on the panel.
  - vf-stack's *database sizes* description says what's covered, and that growth missing there is outside any database (WAL or files).
- Tested by effect: `test-collector-probes.py` runs the real config beside a scratch Postgres holding `voidforge_dev` and two `_sqlx_test_*` databases. It checks that `voidforge_dev` and `voidforge` are exported, that the test databases arrive as one `_sqlx_test_*` row equal to their sum, and that no template is exported. Planted breaks: D-084's two names, and the test databases unfolded.
- Known limit: a database dropped while a scrape reads its size can fail that scrape's query (one gap on the panel, an error in `just logs collector`). Only `just db-test`'s cleanup drops databases on the local stack.
- Where it's recorded: `deploy/collector/collector.yaml`, `deploy/grafana/dashboards/vf-stack.json`, `.github/scripts/test-collector-probes.py`.

### D-088: rule sets as a data-driven catalog: the format and loader

- Date and package: 2026-12-25, slice 72 PR 1 (mission voidforge-mvp, slice 72-catalog: PROPOSAL.md v4 and RULING.md through RULING-9; Tom's answers in RULING-4 and RULING-8).
- Decision:
  - **A rule set is a directory.** Every `*.toml` file directly in it is read, and the category tables (`resources`, `buildings`, `ships`) merge across files. `version`, `name`, `planet`, `homeworld`, `scoring` and `worldgen` are each set once. A duplicate id names both files. File order and file split never matter.
  - **The sets:**
    - `rules/main/` is Tom's set and the default for `just serve`, `just seed` and the images. It starts as a copy of v0 under the name `main`.
    - `rules/v0/` is the game design's numbers.
    - `rules/v0-fast/` is derived from v0 (`derive = { from = "v0", time_scale = 3_600 }`): rates and speeds are multiplied by the scale, and durations are divided by it exactly, or the set is refused.
  - **Ids** are `[a-z][a-z0-9_]{0,31}` and permanent once a universe uses them. Today's five kinds and two resources keep their wire names.
  - **Quantities are unit strings** (`"150 t"`, `"3 h"`, `"10 t/h"`, `"150 u"`, `"10 u/h"`). Each converts exactly to grams, milliseconds, grams per hour, distance units or distance units per hour, or is refused with its file and field named. No float is ever formed.
  - **Buildings have exactly one role**: an extractor (`extracts = "10 t/h of iron_ore"`), a converter (`recipe = "1 iron_ore -> 2 iron_ingot"` in lowest terms, with `speed` measured on its input and a whole number of batches), or a shipyard.
  - **Ships** have `colonizes` and `cargo_capacity`. Costs are maps of resources, and each resource is an exact rate over the build time (D-022).
  - **The narrowed model (RULING-7, RULING-8) is checked at load.** Each resource has one source: all extractors, or all converters from one input. Alternative recipes from that input at other ratios are valid. Different-input alternatives, multi-input recipes, and cycles are refused with messages that name them.
  - **The rules hash, `vf-rules-hash/1`,** is BLAKE3-256 over the postcard encoding of a canonical struct. It holds every gameplay value in id order and no display text (`name`, `short`, `plural`, `order`, `description`, the set's name), and it hashes the derived values, not the derivation. `rules-check` prints it. The universe pin that uses it is PR 2.
  - **Legacy paths.** `rules/v0.toml` and `rules/v0-fast.toml` stay byte-identical as fixtures. A path ending in one of those names is read as the set beside it of the same name only when its bytes are the legacy file's, byte for byte, and the set it stands for still has the legacy file's rules hash. Both hashes are frozen at 537781c and compiled into the binary (`dir::LEGACY`), so nothing beside the file can vouch for it: a regenerated lock file, an edited file, or the original file beside an edited set is refused (review-r2's HIGH on 28027da). An intentionally edited `rules/v0/` therefore refuses the legacy paths, and is loaded by its directory. Any other single file is refused ("a single-file rules file is no longer read; use a rules directory"), never swapped. No old-format parser is reachable from a binary; it lives on in the crate's tests as the fixture's reader.
  - **Until PR 2, an adapter maps a catalog onto today's engine `Rules`.** Anything today's engine can't run is refused at load with "not supported until slice 72 PR 2", naming the ids:
    - other kinds or resources;
    - a refinery recipe not of the form `1 iron_ore -> k iron_ingot`;
    - costs in other resources;
    - other homeworld buildings.

    Nothing is dropped. `Rules::validate` still runs on every loaded set.
  - **The crate's one file access** is `voidforge_rules::load` (`dir.rs`). Parsing stays pure: `catalog::parse_set` takes the files' text. voidforge-rules now depends on blake3 and postcard, both already in the tree for store.
  - **Errors name the file where one is known**, including problems found after the merge (`ships.toml: ships.hauler.cost: unknown resource "steel"`). A problem spanning entries names the set's directory.
  - **Numbers group digits strictly.** After a first group of one to three digits, each `,` or `_` is followed by exactly three digits, with one kind per number, so a decimal comma ("2,5 t") is refused instead of read as 25 t (review-r1's R1-1).
  - **A set holds only `*.toml` files.** Any other regular file in it is refused and named, so a misnamed file is never silently left out; dotfiles (editor files) and a `README*` that isn't `*.toml` are skipped (R1-2; a `README.toml` is read like any set file, dev-qa's LOW A). A subdirectory is refused the same way, since a set is flat (R1-4).
  - **`just rules-check [paths]`** checks sets without the suite and prints each set's version, hash, ids by category, and every value as it was converted (`buildings.shipyard.cost.iron_ingot = 1,200 t`).
  - **A known residual:** "1.200 t" is a valid number, 1.2 t, and cannot be refused; rules-check shows it as `1,200 kg`, which is how Tom catches it.
- Tested by effect:
  - the `rules/v0/` set equals the legacy `rules/v0.toml` value for value, the derived `rules/v0-fast/` equals `rules/v0-fast.toml`, and main equals v0 but for its name;
  - every set under `rules/` loads;
  - unit strings, ids and recipes;
  - each validation refusal and each adapter refusal, with its message;
  - the hash ignores display text and file layout but not gameplay, and is pinned for v0;
  - the exact legacy alias (in a copy too), a one-byte-modified legacy file with a regenerated lock beside it, another name, and the original bytes beside an edited sibling set (for both v0 and the derived v0-fast); the compiled values are checked against the repository's files;
  - seed through every set and both legacy paths, and a refused custom file;
  - `/rules` from the sets, field by field against the legacy files, with the all-distinct fixture now written as a set;
  - replay, discovering `rules/v<N>/`.
- Known limits:
  - D-025's divisibility rule still holds through `Rules::validate` until the engine moves onto the catalog (PR 2); the catalog itself doesn't require it.
  - The numeric overflow bounds for content today's engine can't run are PR 2's, with that engine.
  - serve doesn't log the hash yet (PR 2, beside the pin).
- Where it's recorded: `rules/` (the sets), `crates/voidforge-rules/` (`catalog.rs`, `units.rs`, `adapter.rs`, `hash.rs`, `dir.rs`, `bin/rules-check.rs`, the tests), the scripts and compose files that name rules.

### D-089: the pre-catalog preservation oracle

- Date and package: 2026-12-25, slice 72 PR 0 (mission voidforge-mvp, slice 72-catalog: PROPOSAL.md v4 §2.7; the lead's routing after RULING-9).
- Decision:
  - **What is recorded.** Before the engine moves onto the catalog (D-088, PR 2), today's engine records what it does, step by step, into `tests/oracle/pre-catalog/`. That's 70 runs, with 17,546 steps plus one header line per run:
    - the six golden scenarios, from each golden's start and records;
    - 64 of the determinism suite's command economies, 165 commands over 100 hours each.
  - **Every live due event is its own advance,** so crossing times and completion order are pinned, not only command instants.
  - **A step records:**
    - its input (advance, command or recall);
    - its outcome;
    - every domain event;
    - the format-1 state hash;
    - the BLAKE3 of the World's lossless JSON dump.

    The full dump is kept at step 0, every 100th step and the end, for diagnosis. Full dumps at every step would exceed 100 MB, and the hash checks the same equality. The files are plain JSON Lines (8.2 MB), with no compression and so no new dependency; `.gitattributes` keeps them out of diffs.
  - **It's never re-blessed.** `just oracle-record` writes only into an empty directory. The rules are a frozen copy of `rules/v0.toml`, pinned by BLAKE3, so `rules/` can change without moving the proof.
  - **The proof drives the engine from the recording alone.** The start World comes from the header's dump. Each recorded input runs at its recorded time, under the frozen rules copy, never a regenerated scenario or today's `rules/`. Every field of every step is compared, index and time included, and a mutation test changes each recorded field in turn (review-r2's HIGH on fdc2953; R1-2; dev-qa). A BLAKE3 over every file's name and bytes is pinned in the test source (R1-1), so a re-record or an edit needs a reviewed line change. PR 2 reruns the same inputs on the catalog engine through a strict, test-only id mapping and frozen copies of today's World types (PROPOSAL §2.7). PR 2 also brings that mapping's negative tests and the oracle's catalog in the new format.
- Tested by effect:
  - the engine, driven from the recording, reproduces all 17,546 steps, and today's scenarios regenerate it exactly;
  - changing any recorded field of a step fails at that step;
  - the content pin;
  - the golden runs' state hashes after each record, and at the end, equal the goldens' own blessed manifests, which is independent of the recorder;
  - every event kind, every action, and both accepted and rejected outcomes occur (29 rejection reasons in all);
  - the rules copy is pinned;
- Where it's recorded: `tests/oracle/pre-catalog/` (with its README), `crates/voidforge-store/tests/oracle.rs`, `just oracle-record`.

### D-090: the forest solver (slice 72 PR 2a)

- Date and package: 2026-12-25, slice 72 PR 2a (mission voidforge-mvp, slice 72-catalog; PROPOSAL v4 §2.4 and §2.7, RULING-7 to RULING-9 and RULING-11). PR 2 is split: 2a is the solver, reviewed on its own, and 2b moves the engine onto the catalog.
- Decision:
  - **`voidforge_core::forest`** is a pure function, `solve(&Network) -> Flows`, generic over the resource id. A `Network` is one planet at an instant: each stock's class (empty, normal, full), the operational extractors and converters, and the active draws. A build costing several resources is one draw per resource. Nothing in the engine calls it yet, so **there is no behaviour change**. PR 2b builds the network from a planet and replaces `flows_with`.
  - **The model** is the narrowed one (RULING-7, RULING-8). Each resource has one source: its extractors, or converters from one input. Alternative recipes share that input. `solve` refuses anything else with `ForestError::NotAForest`, as validation already does. It also refuses an unknown stock, and a batch or rate out of range. Every total is checked, and overflow is `ForestError::Overflow`, never a panic.
  - **The allocation** follows §2.4:
    - Claims are computed bottom-up, then grants top-down.
    - At an empty stock, `even_split` runs over its claimants: draws by id, then products by resource, which is the tie order.
    - A product's grant is split evenly over its converters' rated intakes, and each converter makes ⌊x·b÷a⌋.
    - At a full stock, a product's claim is the least sufficient input, found by binary search (the output is monotone). Its discard is `max(0, O(I) − D)` from the grant actually received (RULING-9). An extracted full stock produces min(rated, D).
  - **The crossing bound is empirical** (RULING-11). PR 2a's acceptance test found the bound as §2.4 first stated it false (`pr2a/influence-set-finding.md` in the slice). A product's full join lowers its claim, and that raises its input's own net, so the influence set includes descendants. The relation is then mutual, so no closed form follows. The per-stock inequality and the absence of loops are checked in CI with fixed seeds. PR 2b caps same-instant re-solves with a typed, loud error.
- Tested by effect:
  - **On v0 it is today's solver.** In testkit's `tests/forest_v0.rs`, 4,000 random v0 and v0-fast planets compare every field of `planet_flows` with the forest's. The planets cover every mix of Drills, Refineries, Shipyards, constructions, demolitions and active and waiting ship builds, at both stocks' bounds (0, 1 g, the middle, a gram short of the cap, the cap), plus every bound pair on one busy planet. A planted mutant (a full extracted stock producing its rated rate) is caught.
  - **The named cases** (§2.7 and RULING-9):
    - a zero grant;
    - rated production below demand;
    - exact and overshooting grants (RULING-3's k = 2 with demand 1);
    - a partial grant;
    - `3 X -> 2 Y` at a supply of 2;
    - zero grants throughout;
    - the per-building counterexample, consistent per product, with its ids mirrored;
    - different ratios sharing an input at a full stock, both covered and short;
    - R2's tie, to the lowest claimant;
    - independence from input order;
    - the refusals and the overflow errors.

    Each checks conservation: production = discard + outflow + net, a discard only at a full stock and never negative, and an empty stock never draining.
  - **The allocation oracle** is a naive solver that shares no code: gram-by-gram splits, a recursive claim and a linear-scan least sufficient input. It agrees at every solve of the random advances.
  - **The `sim/forest.py` port.** On its random-forest generator (fixed seeds; 30,000 cases per suite in CI, set by `FOREST_CASES` in ci.yml, and 3,000 locally by default), each forest advances up to 1,000 h over exact rationals, with a solve at every join. At every solve the test checks:
    - the oracle;
    - conservation;
    - consistency, by classing as normal every leaving stock and every subset of up to 3 of them;
    - the influence-set inequality;
    - no loop within 400 joins.

    Again at rates up to a million times the sim's, over caps from 1 g, on an advance driven by the engine's own crossing arithmetic: each stock is a `Quantity` that crosses at `rising_crossing` or `falling_crossing` and snaps as the solver does (review-r2's HIGH on 3ec2686; its 1 g case, which reads 0 at 1 ms, is a regression). Every solve in both suites is also checked against the model's definitions at any rate, sharing no code with the solver: each split is the max-min split (by a sort-and-fill split), each output is floor(x·b÷a) in i128, a full stock's claim is the least sufficient input, and the grants, productions and demands are as defined; a mutant claim off by one above 1,000 g/h fails in core (review-r1 R1-1). A 1 g cap is pinned as a named case. The solver refuses a building id given twice and a draw given twice (R1-2). The minimal case behind RULING-11 is a named regression on both advances.
- Where it's recorded: `crates/voidforge-core/src/forest.rs` and `forest/tests.rs`, `crates/voidforge-testkit/tests/forest_v0.rs`.

### D-091: the engine on the catalog (slice 72 PR 2b)

- Date and package: 2026-12-26, slice 72 PR 2b (mission voidforge-mvp, slice 72-catalog; PROPOSAL v4 §2, §2.7 and §PR 2, RULING-10 to RULING-12). It lands as one PR: the engine change, snapshot format 2 and the golden re-bless can't be separated without a broken middle.
- Decision:
  - **Ids are `Key`s.** `voidforge_core::key::Key` is an inline id of at most 32 bytes, `Copy`, ordered by its bytes and serialized as a string. `BuildingKind(pub Key)` and `ShipKind(pub Key)` keep their names. Core never names a rule set's ids; Rules v0's are `voidforge_rules::v0` (re-exported as `voidforge_testkit::v0`), with accessors for the tools and tests that need them.
  - **`Rules` is catalog-shaped**: resources (cap, score), buildings by role (extractor, converter, shipyard) with a cost map, build and demolition times and a score, ships by capability (`cargo_capacity_g`, `colonizes`), the homeworld's buildings and stocks, scoring and worldgen. `voidforge_rules`'s adapter maps a `Catalog` onto it one to one; PR 1's "not supported until PR 2" refusals are gone. `Rules.hash` is the set's rules hash (D-088), set by the adapter; core's test rules and the legacy parser carry zeros.
  - **Maps mean `Clone`, not `Copy`.** Stocks, caps, costs, cargo and a build's deliveries are id-ordered `BTreeMap<Key, _>`. A build costing several resources has one delivery and one forest draw per resource, and completes when all are delivered. A fixed inline capacity would have put an arbitrary limit on content.
  - **The solver is the forest** (D-090): `planet_network` builds a planet's `forest::Network`, and `planet_flows` labels each building's and build's flow (halted at 0, throttled below its rated rate, otherwise running). Same-instant re-solves are capped (RULING-11): past the cap the engine stops with a typed `EngineError::ResolveLoop`, never clamped.
  - **Commands go by role and capability.** QueueShip needs a shipyard-role building; Colonize a ship that colonizes; Transport a ship with cargo capacity above 0; Demolish refuses a busy shipyard. A kind the rules lack is `unknown_kind` (422), the engine's own defence for bots and replay; the API refuses ids not in `/rules` at deserialization with a 400 (RULING-12, PR 3). (Since D-092: while the command body is decoded, as `malformed_body` naming the id.)
  - **Snapshot format 2** carries the rules hash in its header. A reader with other rules gets `RulesChanged { version, expected, found }`, named by both hashes: editing a set's gameplay values refuses an existing universe, which must be reset (`just seed-reset`, the owner's call only). A format-1 snapshot is `PredatesCatalog`. Serve, recovery, the verifier and the replay tool (exit 3) refuse both; telemetry carries them whole, since they are numbers and hashes from fixed-size bytes (D-086). The golden manifest has `rules_hash`. Recovery also checks the snapshot's World against its rules (`World::check_against`), withholding the stored ids from telemetry.
  - **The wire stays Rules v0's closed enums until PR 3.** Serve refuses at start, naming them, a set with ids the wire can't carry. (Gone since D-092.)
  - **Validation names the file** of an engine refusal too (QA LOW C on #100), and a set's dangling link or non-regular file is refused by name, never skipped (R1 on #100).
- Tested by effect:
  - **The oracle** (D-089, never re-blessed) replays PR 0's whole pre-catalog recording on the catalog engine. `voidforge_testkit::pre_catalog` holds frozen copies of the pre-catalog types with a strict mapping both ways that refuses anything it can't map. Every step compares the outcome, the mapped events, the re-serialized dump's bytes and the format-1 state hash. The oracle's catalog is `tests/oracle/pre-catalog-rules/`, pinned by a compiled-in hash (PR 1 replaced `rules/LOCK` with compiled-in hashes). Negative tests: a changed remainder, timer, counter or id order fails at its step; a truncated or noncanonical file fails; the mapping refuses unknown ids, catalog-shaped cargo and `unknown_kind`; every kind, action, mission and event round-trips; the recording covers every building and fleet state. A planted mapping fault is caught.
  - **On v0 the flows are today's**: `tests/forest_v0.rs` checks the engine's network against a hand-written v0 network, and every flow's rate, rated rate and label, the Shipyard's sum, the absence of demolitions and the refinery demand against values derived by hand (a planted label fault is caught). A core case covers two extractors on one resource.
  - **The goldens were re-blessed once**: scores, end times and every record's seq and time are unchanged; the records differ only in spelling.
- Where it's recorded: `crates/voidforge-core/src/{key,rules,state,solver}.rs`, `crates/voidforge-rules/src/{adapter,v0}.rs`, `crates/voidforge-store/src/snapshot.rs`, `crates/voidforge-testkit/src/pre_catalog.rs`, `crates/voidforge-store/tests/oracle.rs`; the slice's `pr2b/CALLOUTS.md` lists every changed expectation.

### D-092: the wire, `/rules`, the web and the bots from data (slice 72 PR 3)

- Date and package: 2026-12-26, slice 72 PR 3 (mission voidforge-mvp, slice 72-catalog; PROPOSAL §2.6 as amended by RULING-14, §2.8 item 3; RULING-12 as corrected, RULING-13, RULING-14; phase4-ux §10). One PR: the wire's shapes, the server, the web and the bots change together, since a client on the old shapes can't read the new ones.
- Decision:
  - **Ids on the wire are strings.** `BuildingType`, `ShipType` and `ResourceId` are api-types newtypes of the id form (`^[a-z][a-z0-9_]{0,31}$`, checked by serde and the schema alike); api-types stays free of core. Whether `/rules` has an id is the server's check.
  - **An id not in `/rules` is 400 `malformed_body`**, naming it (`the body is malformed: building type \`warp_gate\` is not in /rules`), checked while the command body is decoded and before the `Idempotency-Key`, as serde's refusal of an unknown kind was: on Rules v0 the status and code are unchanged (RULING-12, the precise reading). The core keeps 422 `unknown_kind` behind it.
  - **Two shape changes (RULING-14), and only two.** `Cargo` is an id-keyed map (`{"iron_ingot": 150000000}`): a response lists positive amounts only; in a request a zero is none and a negative amount stays the core's 422 `invalid_cargo`. A construction's and a ship build's progress is `parts: {resource_id: {delivered_g, cost_g, rate_g_per_h}}`, one entry per resource its cost names, a delivered part staying at rate 0. `Stocks` is an id-keyed map with v0's keys as before. Everything else is JSON-identical on v0. The old cargo shape is a 400 naming `iron_ingot_g`.
  - **`/rules` is the catalog's view**, built once at start from the loaded set and its hash: resources, buildings by role (extractor, converter, shipyard) and ships by capability, each with `name`, `plural`, `short`, `description` and `order`, plus the homeworld and `rules_hash`. Lists are in `order`, ties by id; `plural` and `short` default to the name. Serve takes any valid set: PR 2's refusal of ids the wire couldn't carry is gone.
  - **The web names nothing in code** (`src/catalog.rs`), built to phase4-ux §10: catalog order and name forms; one-resource mode (v0's costs read exactly as before) and per-resource costs and progress otherwise; per-role statuses and capability phrases; the starting economy from `homeworld.buildings`; one cargo input a line from three resources. On Rules v0 every page is byte-identical except **the one copy change (RULING-14, phase4-ux §10.4)**, `storage for ore/ingots is full` in four statuses, and the form field names: cargo fields are `cargo_<id>` and unload's display fields `aboard_<id>_g`. A page that names a kind or resource answers the page retry when `/rules` fails (the planet, Fleets and the confirm pages); the others only drop the fast-rules line, and the landing and welcome fall back to text without names. A hidden `shipyard_type` (only with more than one shipyard kind) and `ship_type` on Cancel build (only outside one-resource mode) give the banners their words; a well-formed id `/rules` lacks goes to the API, whose 400 is the answer.
  - **The bots choose kinds from `/rules`** by role and capability (`src/kinds.rs`), and the testkit's economy reads a ship's capacity from the rules.
  - **A converter's output rate must fit 64 bits** (R1-1 on #104): validation refuses one whose `intake / a * b` doesn't, naming the building, so `rules-check` catches it; `rules_view::view` computes it through the same checked function and returns a typed `ViewError` (serve's `exit=input cause=rules`), never a panic. PR 2b had refused it at serve's start; PR 3 had lost the check.
  - **A cargo key given twice is refused**, naming it (R1-2 on #104), as the struct before it refused a repeated field; never last-wins. An unknown id is checked before a repeated ship, as serde's refusal came first (R1's N1).
  - **`rules-check` refuses two kinds with one name** in a category, and two resources with one `short` (a missing short reads as the name), naming both ids: a player tells them apart by these (phase4-ux §10.1).
  - **Every refusal's sides read one way** (RULING-13, QA's LOW on #103): `expected` is what the reader requires, `found` what the source holds; verify's `rules_hash` and golden's `rules_version` and `rules_hash` had them the other way round.
- Tested by effect:
  - The contract: every example validates against the generated schema and round-trips; an uppercase id, a cargo key that isn't an id and the old shapes are refused by schema and serde both (a cargo key without its pattern was caught and fixed here); `openapi.json` is regenerated, and `parts` is inline, so no component is named after a Rust type.
  - The server (database stage): `/rules` on v0 against hand-written JSON and against a set with new kinds in `order`; 400s naming `warp_gate`, `Drill`, `hauler`, `unobtainium` and `iron_ingot_g`; the route snapshots change only by the ruled shapes.
  - The web: every v0 snapshot is unchanged but the 3 status lines of §10.4 and the 4 field names; a planet page on §10's worked set (steel, a Foundry costing ingots and steel, a Hauler) names every resource in costs, progress, storage, cargo and the capability phrases (`planet_worked_set`); the catalog's phrases on v0 and the worked set; the retry page when `/rules` fails on a page that names a kind.
  - The bots play from `/rules`, and `sim` sends an unknown kind expecting the 400.
- Where it's recorded: `crates/voidforge-api-types/src/{wire,view,rules}.rs`, `crates/voidforge-server/src/{api/wire.rs,rules_view.rs,serve.rs}`, `crates/voidforge-web/src/catalog.rs`, `crates/voidforge-bots/src/kinds.rs`, `crates/voidforge-rules/src/catalog.rs`; phase4-ux §10 is the web's spec; the slice's `pr3/CALLOUTS.md` lists every changed expectation.

### D-093: the recipe and its proof (slice 72 PR 4)

- Date and package: 2026-12-26, slice 72 PR 4 (mission voidforge-mvp, slice 72-catalog; PROPOSAL §2.8 item 4 and §2.9; RULING-15). The last PR of the slice: the content guide, a test-only set with one new kind of each category, and an e2e that builds, flies and shows them.
- Decision:
  - **`docs/adding-content.md` is the recipe**, written for the owner: one table per kind in `rules/main/`, then `just rules-check rules/main`, `just test`, and a fresh universe with `just seed-reset` once a gameplay value changed (a universe is pinned to its rules hash; text changes alone never need a reset). It lists every field per category, the unit strings and the exactness rule, how names and plurals read in the web, and what still needs code (a new role, capability or mission, and RULING-8's recipe limits), layer by layer. §2.9 of the proposal said `just db-reset`; the recipe is `just seed-reset`, the only reset there is.
  - **Buildings take an optional `plural`** (QA's LOW-2 on #104, RULING-15), as ships do: display text, outside the rules hash, defaulting to the name in `/rules`. Without it a homeworld with two of a building read "2 Drill mine iron ore". Nothing on v0 changes: no v0 building sets one.
  - **`rules/test_extra/` is v0 plus Steel, a Foundry and a Hauler**, and `rules/test_extra_fast/` is derived from it (×3,600), as v0-fast is from v0. The Foundry is a second converter (`2 iron_ingot -> 1 steel`) with the plural "Foundries"; the Hauler costs ingots and steel. The names use `_`, not the proposal's `test-extra`, because a derived set's `from` is an id.
  - **`rules/main/` is no longer pinned to v0** (R1-1 and QA's HIGH on #105). Two tests from PR 1 asserted that main's engine rules and hash equal v0's, so the guide's recipe turned `just test` red at its step 3. main is Tom's working set (RULING-4 Q5): the tests now check only that it is valid and runs, v0's identity stays pinned on `rules/v0/`, and `the_guides_examples_added_to_main_make_a_valid_set` applies the guide's own ship, building and resource blocks to a copy of main and loads and runs the result.
  - **A flow status names only the parts still owed** (QA's copy note on #105, dev-design's call, phase4-ux §10.3). A build or construction owed only steel, and its Shipyard's row, read `halted: no steel`, not `halted: no ingots or steel` beside `ingots, done`. With no part owed it names every part. Nothing on v0 changes.
  - **`e2e.sh --extra` (`just smoke-extra`) is the smoke walk on `rules/test_extra_fast/` plus step 5d**: the web's forms queue a Hauler while there is no steel, then build a Foundry, load the Hauler with steel once it's built and Transport it to the colony step 5c founded. Each step is checked against the API's JSON, and each page names the new kinds (the Foundry's offer with its recipe, Storage's Steel row, the Hauler's two-resource cost and its fleet's cargo). Two of those checks are by effect (R2 on #105). The Hauler's build has to stop with all its ingots and none of its steel, with no Hauler built and the page saying "waiting for steel", and then draw its steel from the Foundry part by part; a build that skipped its steel cost fails there. The Foundry's offered rates must equal `/rules`' `intake_g_per_h` and `output_g_per_h`, not merely some numbers. The e2e job runs it after the scenario, with its own database and logs. It refuses `--images`.
- Tested by effect:
  - rules: `test_extra` is v0 value for value once its three kinds are removed, both new sets run on the engine, and every set under `rules/` is listed and loads; a building's plural is read and leaves the hash unchanged.
  - server: `/rules` on `test_extra` is v0's answer with the three kinds in their `order` places, field by field, the Foundry's plural included.
  - e2e: `just smoke-extra` passed locally against a scratch Postgres and dex.
- Where it's recorded: `docs/adding-content.md`, `rules/test_extra/`, `rules/test_extra_fast/`, `crates/voidforge-rules/src/catalog.rs`, `.github/scripts/{e2e.sh,web-login.py}`, the e2e job in `.github/workflows/ci.yml`; the slice's `pr4/CALLOUTS.md`.

### D-094: rules-check at file:line (slice 73 PR 1)

- Date and package: 2026-12-26, slice 73 PR 1 (mission voidforge-mvp, slice 73-content-tooling; SPEC "rules-check errors point at the file and line … Where an error is cross-entry, it names every entry involved"). Tom will edit `rules/main/` often, so a refusal should open in his editor in one click.
- Decision:
  - **Every refusal reads `file:line: field: problem`.** That is the form terminals and editors link. A parse error takes its line from toml's span and drops toml's multi-line snippet, so it's one line. A validation error takes the line of its field's key, found by parsing the file again with spans (`locate.rs`, with no new dependency); a field that is absent takes its entry's table header. The engine's own refusals (`Rules::validate`) get the same treatment through `dir::line_in`, which stays the crate's file access.
  - **A problem across entries lists every entry involved, each at its own `file:line`**, one per indented line under the message (`CatalogError::entries`). This covers the RULING-7 source and shared-input rules, a recipe cycle, two kinds with one name or short, and the "needs at least one" rules, which point at the category's table.
  - **Still the first problem only.** Collecting every error would restructure all of validation, and the SPEC doesn't ask for it.
  - **A derived set's refusal is placed in the set Tom edits** (QA MED-1 on #106): a scaling refusal names the base set's field at its line, with `derive.time_scale` as a second entry. The set-level refusals each have their line too (QA LOW-1): `` `name` ``, `` `derive.time_scale` ``, `derive.from` naming a derived or a missing set, and a derived set's extra tables, each listed.
  - **Known limits** (QA N-1 to N-3, accepted):
    - An unknown entry in a map (`cost: unknown resource "steel"`) points at the map's key, not at the entry.
    - "Needs at least one" with a category's tables spread over two files cites one of them.
    - The engine's refusals print `file:line: invalid rules: …`, while the catalog's print `invalid rules: file:line: …`. That order predates this PR, and both forms link.
- Tested by effect: every refusal class of R1's probe table on #105 asserts its exact line against the v0 files, including a parse error, a missing field, an entry in another file, both kinds with one name, a cycle, and the engine's homeworld refusal. The locator has its own test for a dotted header and an inline table spread over two lines. `rules-check` on three probe sets prints the forms above.
- Where it's recorded: `crates/voidforge-rules/src/{locate.rs,catalog.rs,dir.rs,lib.rs}`, `docs/adding-content.md` step 2; the slice's `PLAN.md`.

### D-095: the balance sheet, rules-show (slice 73 PR 2)

- Date and package: 2026-12-26, slice 73 PR 2 (mission voidforge-mvp, slice 73-content-tooling; SPEC "Tom can see every entry's cost, build time, production chain and throughput at a glance"). The layout is dev-design's, in the slice's DESIGN.md §1.
- Decision:
  - **`just rules-show [--markdown] [set]`** (`rules/main` by default) prints:
    - a header;
    - RESOURCES, BUILDINGS and SHIPS tables: cost, build time, draw per hour, demolition, score, role, speed and hold;
    - CHAINS: each path from an extractor to a resource nothing converts, with the fewest whole buildings that leave nothing over between steps, or ratios once a count passes 99;
    - HOMEWORLD: the start, its net output per hour, and each kind's cost in time of that output (Homeworld time: tenths of an hour, or minutes and seconds rounded up to the second under an hour, never 0; dev-design on #107).
  - **The units are the authoring units, exact:** `62.5 t/h`, `1 h 30 min`. Integer arithmetic throughout, and never clamped (R2 HIGH on #107): a chain's balance is computed with checked 128-bit arithmetic, with each new rate pair reduced and every factor cross-reduced before each multiply, so a fraction is always in lowest terms (R2 probe-unity; a property test over 3,000 random chains built from known counts). A balance it can't show exactly says `balanced: too large to show exactly`, with no claim about why, rather than printing a wrong ratio. Known limit: counts near 128 bits (R2's probe-round-overflow: 1 : 2e18 : 2e36) get that line even though they fit, because their ratios' rounding doesn't; no more arithmetic hardening, per the lead. The only rounding is in Homeworld time and chain ratios (to two decimals). Draws use the engine's `build_rate_g_per_h`.
  - **The homeworld's net output comes from the engine's own flow solver** (`voidforge_core::forest::solve`), run on a network built from the starting buildings and stocks, without a world or a database. That is the first allocation a fresh homeworld gets. A per-building fallback, labelled as such, covers a network the solver refuses, which validation makes unreachable today.
  - **A set that doesn't load** prints rules-check's error and no sheet, and exits 1.
  - Two small differences from the design:
    - A cell with several resources lists them in §10.1 order, because the catalog keeps a cost as a map and not in the order it was typed.
    - A count needs no plural: chains read name then count (`balanced: Drill 4 : Refinery 5 : Foundry 8`, DESIGN §1.3 as amended by dev-design on #107). The start line uses a kind's `plural` when it has one, and `Refinery × 2` when it has none, never `2 Refinery`.
- Tested by effect:
  - test_extra's whole sheet equals DESIGN §1.1 as amended;
  - the markdown form;
  - a set where nothing is mined;
  - a homeworld that consumes ore faster than it mines it (the solver's net, and `makes no net`);
  - a `90 min` build time;
  - the ratio fallback.
- Where it's recorded: `crates/voidforge-rules/src/{sheet.rs,sheet_tests.rs,bin/rules-show.rs}`, the justfile, docs/adding-content.md step 2.

### D-096: the catalog in the web, without a universe (slice 73 PR 3)

- Date and package: 2026-12-26, slice 73 PR 3 (mission voidforge-mvp, slice 73-content-tooling; SPEC "the catalog is visible in the web client without starting a game"). The page layout is dev-design's, in the slice's DESIGN.md §2. orch-advisor agreed the server shape on 26 Dec (slices/73-content-tooling/rules-only-proposal.md).
- Decision:
  - **`/catalog`** shows every resource, building and ship of the loaded rules in the game's words (§10) and formatting (§3):
    - an intro naming the set and version;
    - "How a new player starts";
    - three tables, rows in §10.1 order, each row anchored `resource-{id}`, `building-{id}` and `ship-{id}` for later links.
    It reads `/rules` alone, for anyone. Logged in, the frame names Catalog in the navigation, which now lists it after Leaderboard; logged out, it's the landing's frame, with Register and Log in. A failed `/rules` is the page retry. The landing gains one line, "See every resource, building and ship in the catalog.", with no number (phase6-ux §3).
  - **Building plurals in `rules/v0`, `rules/main` and `rules/test_extra`:** Drills, Refineries, Shipyards. They're display-only, so no rules hash changes. A default plural (the name) would make "2 Refinery" in the start sentence and the game's count lines.
  - **`voidforge-server rules-only --rules <set> [--bind]`** has no database, no host and no token verifier.
    - It serves `GET /rules`, `/version` and `/openapi.json` with `serve`'s own builders and document, behind the same layers.
    - Every other path answers 503 `unavailable`, cause `rules_only`, through a fallback, so a new route can't slip through. It's the existing code, so the wire contract doesn't change, and the web shows its usual page retry.
    - A wrong method on the three answers 404, as in `serve`.
    - Exit codes: a refused set exits 1 with rules-check's file:line, a busy port exits 1 naming `just serve` or another `just catalog`, and SIGINT or SIGTERM exits 0.
  - **`just catalog [set]`** (`rules/main` by default) checks dex (`just up`) and both ports first, runs rules-only on 8080 and the web on 8081, and prints the URL. It uses serve's ports, one or the other, as orch-advisor agreed: after an edit, serve refuses the old universe anyway.
- Tested by effect:
  - **The web:** test_extra's whole page, row by row against DESIGN §2.2, logged out, with a snapshot; logged in, with the navigation and no game call; the retry on a failed `/rules`; the landing's link.
  - **The server, through the binary on port 0:** `/rules` byte for byte as `rules_view::body`; `/openapi.json` as the document; every other declared route, and an unknown one, 503 `unavailable`; a refused set at file:line; a busy port named; SIGTERM exits 0.
  - **The fixture:** the web's test_extra fixture is checked against the server's answer.
  - **CI's e2e job:** `catalog-check.sh` runs rules-only and the web on ports the OS picks, against the real dex, and reads test_extra's Foundry and Hauler rows through `/catalog`.
- Where it's recorded: `crates/voidforge-web/src/{catalog/page.rs,pages.rs,routes.rs}`, `crates/voidforge-server/src/{rules_only.rs,api/mod.rs,main.rs}`, `.github/scripts/{catalog.sh,catalog-check.sh}`, the justfile, the CI workflow, docs/adding-content.md step 2.

### D-097: alerts for dex, serve's restarts and a corruption at start (slice 75)

- Date and package: 2026-12-26, slice 75 (mission voidforge-mvp, slice 75-alert-gaps; Tom, through the advisor: "Sure, but no deployment for now"). The design is slices/75-alert-gaps/PROPOSAL.md, with the lead's two rulings in PROGRESS.md. It closes three of the gaps D-086 left on panels only: dex's outage, a restart loop (dev-qa's gaps 2 and 3) and a corruption found at serve's start (gap 1).
- Decision: three rules in `deploy/grafana/provisioning/alerting/voidforge.yaml`, each in its own group in folder Voidforge, notifying no one, `execErrState: Error`.
  - **`vf-dex-down`** (`voidforge: dex`) reads the collector's existing dex probe. The probe's `http_status_class="2xx"` series is 1 when dex answered and 0 when it didn't (seen live: it doesn't vanish). A = `max(max_over_time(…[30s]))`, so the rule fires when no probe of 30 s answered, held for 30 s: about 70 s after dex stops or freezes. A 15 s pause stays quiet. A stopped collector leaves no probe at all: NoData, never "dex is down", with a summary naming the collector.
  - **`vf-serve-restarts`** (`voidforge: restarts`) fires on 3 or more serve processes, or 3 or more logged stops, in 15 minutes.
    - A, from Prometheus, counts processes by the host's gauge (`voidforge_host_inbox_depth`). `voidforge_process_start_time_seconds` was the first choice, but `seed` and `rules-only` are the same binary and job, and the proof counted a seed.
    - B, from Loki, counts `serve stopped` and `stopped cleanly`. A start that fails before its host has only its stop line; a process killed outright has only its gauge. So each leg covers what the other misses.
    - A falls back to 0 while the pipeline reports (`or on() (otelcol uptime * 0)`, vf-api-5xx's form), so it's empty, and the rule NoData, only with the pipeline gone.
  - **`vf-serve-start-corrupt`** (`voidforge: corruption`) fires on any `serve stopped` with `cause="recovery_failed"` in 15 minutes and clears 15 minutes after the last. `recovery_refused` (other rules, no snapshot) is a setting, so it doesn't count.
  - **Two non-absence queries may end in `or vector(0)`** (the lead's ruling): restarts' B and corruption's A. Each counts log lines over 15 minutes, where no line is a real 0; without it Grafana reads the empty count as NoData all the time. A missing Loki stays vf-pipeline-absent's. check-grafana names them in `ZERO_IS_REAL`, and refuses `or vector(0)` in every other non-absence rule, Prometheus or Loki, disk and replay included: before, only the errors, progress and replay kinds were checked. *After R1 (LOW):* every kind but absence must read `noDataState: NoData`, restarts and disk included (the disk rule's gap predates this slice).
- Tested by effect:
  - **check-grafana:** a planted break for each new refusal (the exception in another query or under another uid, vector(0) in the disk and replay rules and in a second corruption query, a dex rule whose missing probe fires, `noDataState: OK` on the restarts, corruption and disk rules, a Loki query with no exact service, an unknown kind).
  - **promtool** (`deploy/grafana/tests/alerts.test.yaml`): the dex query answering, failing and gone; the restart count by process, its 15-minute window, and empty with the pipeline gone.
  - **A portless scratch stack** (slices/75-alert-gaps/PROOF.md): every case fires or stays quiet as designed, read from Grafana's rule API every 10 s.
- Known limits:
  - **With otel-lgtm's own collector dead, vf-serve-start-corrupt reads 0** (Normal) once its window has aged, not NoData: the price of the exception, by the ruling. vf-pipeline-absent fires at the same time.
  - **A serve killed within 10 s of its start**, before its first export, and writing no stop line, isn't counted.
  - **Locally nothing restarts serve**, so the loop rule fires on a person or script. Routing all nine rules, and the supervisor G1.4 needs, are still the deployment's.
- Where it's recorded: `deploy/grafana/provisioning/alerting/voidforge.yaml`, `deploy/grafana/tests/alerts.test.yaml`, `.github/scripts/check-grafana.py`, `deploy/verify_stack.py`, `deploy/README.md`, `deploy/RUNBOOK.md`.

### D-098: one heavy run at a time on a machine (slice 74)

- Date and package: 2026-12-29, slice 74 PR 1 (mission voidforge-mvp, slice 74-build-speed; Tom, through the advisor: "Alright, start with all"). The measurements and options are slices/74-build-speed/PROPOSAL.md (dev-qa); this is its item 1, S1 with S7.
- Why: on 12-26 three seats' builds and test runs at once took the 8-core host to a load of 85 to 99. A warm `just test` took 27 minutes instead of 4, a crash test failed falsely when its 20 s `PATIENCE` ran out ("the host settled: Elapsed"), and the rig daemon timed out.
- Decision:
  - **A lock around the heavy recipes.** `.github/scripts/build-lock.sh <name> <command…>` takes an exclusive `flock` on `~/.cache/voidforge/build.lock` (`VOIDFORGE_BUILD_LOCK`), shared by every seat and worktree of the user. The justfile runs every recipe that builds the workspace or runs a suite through it: lint, test, db-test, determinism, e2e, smoke, smoke-extra, smoke-images, images, the three nightlies, backup-drill, dex-test, bless, oracle-record and openapi. The multi-line ones (lint, db-test, images) call a private `_<name>` recipe under the lock. smoke-images builds the images and walks them under one hold (R1's N2).
    - **While another run holds it,** the script prints `waiting for the build lock (…), held by: just <recipe> in <folder>, pid <n> (<seat>), since <time>`, then `got the build lock after N s`.
    - **Past `VOIDFORGE_BUILD_LOCK_WAIT` seconds (3600)** it fails without running, naming the holder again, so a hung run can't make a queue wait unnoticed.
    - **The command runs without the lock's descriptor.** A process it leaves behind can't hold the lock after it ends.
    - **A TERM, INT or HUP sent to the wrapper alone** waits for the command, so the lock is never freed while the command runs (R1's N1). Ctrl-C reaches the command too, so both end.
    - **A run inside a run doesn't wait on itself** (`VOIDFORGE_BUILD_LOCK_HELD`).
    - **`VOIDFORGE_BUILD_LOCK=off` runs unlocked;** so does a machine without flock (macOS), with a warning.
  - **Not locked:** `serve` and `catalog` stay running, so a lock would hold everyone. `seed`, `rules-check`, `rules-show`, `replay` and `trace-check` build one binary or one small crate.
  - **Caps:** the justfile exports `CARGO_BUILD_JOBS` and `NEXTEST_TEST_THREADS` = 6, or the core count when it's under 6. A value already set wins, leaving two cores to the rest of the host.
  - **A nextest test group:** `.config/nextest.toml` (the workspace's first) runs `voidforge-host::crash` at most two at a time. Each of those tests re-runs its binary as killed and restarted children. This applies on CI too, where it changes nothing today: two of the four per-PR crash tests are heavy.
  - **CI is unchanged.** It doesn't use the justfile, and each job has its runner to itself. The lint job runs the lock's cases (`test-build-lock.sh`).
- Alternatives considered: a lock per recipe kind (two different suites still stack); a lock inside the scripts (CI would take it too, and scripts call each other); a cap alone (three capped runs still make a load of ~50).
- Tested by effect:
  - **`test-build-lock.sh`** checks: a free lock passes on the exit status; the holder line; the waiting line naming the holder, then the run; the wait's limit failing without running; `=off`; a nested run; a left-behind process not holding the lock; a TERM to the wrapper alone keeping it; a TERM to the command still ending it (143); no flock; a bad wait; no command. Five planted breaks each fail it: the descriptor inherited, no wait limit, the nested marker lost, no trap, and a trap that ignores the signal (`trap ''`, which the command would inherit). A fifth, `exec` replaced by a run and `exit 0`, is equivalent under `set -e`.
  - **Two `just test` runs started 3 s apart in one worktree** (slices/74-build-speed/proof-s1): the second printed the waiting line naming the first, got the lock after 114 s, and ran. Both passed 1,066 of 1,066, in 116 s and 138 s, with no `Elapsed`. The host's 1-minute load peaked at 12.3, against 40 to 99 with stacked runs on 12-26.
- Known limits:
  - **A bare `cargo` or `cargo nextest` bypasses the lock.** It's a convention, stated in AGENTS.md.
  - **The lock is per user on one machine.** Seats under another user, or in containers without the home directory, don't share it.
  - **A SIGKILL of the wrapper alone** frees the lock while its command runs on. Nothing sends one on the usual paths.
  - **Running out of wait exits 1,** the same as a failed suite. A person reads the message; a script can tell the two apart only from stderr (R1's N3).
  - **serve, seed and catalog compile the server and web outside the lock,** heavy from a cold target. If the load comes back, lock just their build step (R1's N4).
- Where it's recorded: `.github/scripts/build-lock.sh`, `.github/scripts/test-build-lock.sh`, the justfile, `.config/nextest.toml`, the CI lint job, AGENTS.md.

### D-099: CI caches from main only, and the fixtures' fresh file times (slice 74)

- Date and package: 2026-12-29, slice 74 PR 2 (mission voidforge-mvp, slice 74-build-speed; Tom: "Alright, start with all"; the lead's RULING-74-2 in the slice's SPEC.md). These are items 2 and 3 of slices/74-build-speed/PROPOSAL.md §4: C3 is done; C2 was measured and dropped.
- C3, caches saved from main only:
  - **Why:** on 12-29 the repository's Actions caches held 10.55 GB in 23 entries, against GitHub's 10 GB. That was main's 7.49 GB in 15 entries, plus one entry per job for each PR ref. Past the limit GitHub evicts the least recently used, main's too, and every job then compiles cold.
  - **Decision:** all nine `Swatinem/rust-cache` steps (six in ci.yml, three in nightly.yml) set `save-if: ${{ github.ref == 'refs/heads/main' }}`. A pull request restores main's caches and saves none. The nightly saves on its scheduled runs, which are main's.
  - **Checked:** on this PR's CI, main's cache was restored and nothing was saved (dev-qa).
- C2, a target kept between the guardrail fixtures' runs, **measured and dropped:**
  - **Why it was tried:** `tests/guardrails/run_fixtures.py` builds its workspace copy into a fresh target, so every run compiles all ~300 dependencies again. On main the step took 668 s, lint's longest.
  - **What was measured** (slices/74-build-speed/proof-c2; dev-qa's figures in qa-c2c3/):
    - The kept target saved nothing. dev-qa measured, with the copy's fresh file times: a cold run 1,028 s CPU and a warm run 1,030 s, both 143/143. On CI it was 12.0 min, against 11.1 on main.
    - An earlier warm run of 608 s came only from copying with the original file times (`shutil.copy2`). Cargo then took the previous run's builds of the copy's crates as fresh, which is the hazard below, so that figure is void.
    - rust-cache doesn't re-save on an exact key hit, so on CI a kept target would have reached the cache only when Cargo.lock or the toolchain changed.
  - **So the fixtures build into a fresh target per run, as before,** now on disk: a temporary directory inside the target directory cargo would use (`CARGO_TARGET_DIR`, else `target/`), removed when the run ends. Before, it was inside the copy in /tmp, a RAM-backed filesystem on the seats' host. The copy itself, tens of MB, stays in /tmp.
- **Fresh file times (kept, R1's N1):** the copy, and every file a case restores, gets a fresh mtime (`shutil.copyfile` and `copymode`, never `copy2`). Cargo judges freshness by time. A file put back with its old time beside a newer build of other content would be taken as built: D-052's run 1 hit it, and slice 74's S4 probe reproduced it across checkouts. dev-qa's planted check, an `arithmetic_side_effects` violation backdated to 2020, is caught.
- Known limits:
  - **The cache budget isn't checked by a script.** A new rust-cache step without `save-if` would save per PR again.
  - **A PR's second push** restores main's cache, not its own, and rebuilds its own changes.
- Where it's recorded: `.github/workflows/ci.yml`, `.github/workflows/nightly.yml`, `tests/guardrails/run_fixtures.py`, `tests/guardrails/README.md`.

### D-100: line-tables-only debug info, and a target per worktree (slice 74)

- Date and package: 2026-12-29, slice 74 PR 3 (mission voidforge-mvp, slice 74-build-speed; Tom: "Alright, start with all"; the lead's RULING-74-1 in the slice's SPEC.md). This is item 4 of slices/74-build-speed/PROPOSAL.md §4: S3, with S4 dropped.
- Decision:
  - **S3:** `[profile.dev] debug = "line-tables-only"`. The test profile inherits it; release is unchanged (no debug info, as before), so the images and the nightly's release builds aren't affected.
    - Backtraces and panics keep function names and file:line. Lost: local variables and types in a debugger, which no seat uses.
    - The build identity (D-076) doesn't depend on the profile's debug info.
  - **S4 dropped: each worktree keeps its own target.** The proposal's "one `CARGO_TARGET_DIR` per seat" would share a target across that seat's worktrees.
    - Cargo names a workspace crate's artifacts the same whatever the checkout's path, and judges freshness by file time.
    - A checkout whose sources are older than another checkout's newer build in the same target takes that build as fresh, and builds and tests the other's code. No rebuild, no warning.
    - Reproduced on this toolchain (slices/74-build-speed/proof-s4); test-build-identity.sh records the same for D-076.
    - AGENTS.md now says: never point two checkouts at one target, and remove a worktree once its PR has merged, since a worktree's target grows to tens of GB.
- Alternatives considered:
  - **S4 for dependencies only** (cargo's build-dir split, with a separate target for the workspace crates): more machinery than the gain, and the time check still applies to what's shared.
  - **sccache (S5):** a host install, not approved.
- Tested by effect (slices/74-build-speed/proof-s3): `cargo nextest run --workspace --no-run`, cold, then after a one-line edit in voidforge-core. Each mode ran in a target of its own, under the build lock, with full debug info forced by `CARGO_PROFILE_DEV_DEBUG=full` as main has it. (proof-s3/invalid-quota is a discarded first run, stopped when its target outgrew /tmp.)

  | | full (before) | line-tables-only | change |
  |---|---|---|---|
  | cold build, CPU (user+sys) | 998 s | 750 s | −25% |
  | cold build, wall (load ~11 to 19) | 237 s | 149 s | |
  | target after the cold build | 18.2 GB | 7.8 GB | −57% |
  | of which test executables | 12.2 GB | 4.3 GB | −65% |
  | the core edit's rebuild, CPU | 98 s | 60 s | −39% |
  | target growth from that one edit | 1.1 GB | 1.0 GB | |

  CI's test, lint and database jobs build the same dev and test profile, so they should gain the same way. Panics keep their file:line (the server's panic hook prints its location and, with RUST_BACKTRACE, symbolized frames).
- Known limits:
  - **The disk per worktree** is still tens of GB until S2 (one test binary per crate) lands, plus the habit of removing merged worktrees.
- **CI's caches are bumped** (QA's LOW-1): rust-cache's key ignores the build profile, so main would keep restoring the full-debug cache, and on an exact key hit it never saves another. Every rust-cache step (ci.yml 6, nightly.yml 3) sets `prefix-key: v1-rust`: the next main run saves a line-tables-only cache under the new key, and the old entries age out. A later profile change bumps it again (v2-rust).
- Where it's recorded: `Cargo.toml`, AGENTS.md.

### D-101: one integration-test binary per crate (slice 74)

- Date and package: 2026-12-29, slice 74 PR 4 (mission voidforge-mvp, slice 74-build-speed; item 5 of slices/74-build-speed/PROPOSAL.md §4, S2; Tom: "Alright, start with all").
- **Why:** each file in a crate's `tests/` was its own test binary: 59 binaries in 8 crates, each linking the whole dependency graph again. An edit in voidforge-core relinked all of them, and they took most of the target.
- **Decision:**
  - Each crate with integration tests sets `autotests = false` and declares one `[[test]]` named `it`, at `tests/it.rs`. That file declares the shared `common` module, if any, and every test file as a module.
  - The files stay where they are, so their `include_str!` paths and fixtures don't move. A file's `mod common;` becomes `use crate::common;`. insta's snapshots gain the `it__` prefix that the module path gives them; the bots crate's `include_str!` of a server snapshot follows.
  - **Files with process-wide state stay binaries of their own** (RULING-74-3, R1-1). These are host's `metrics`, `progress`, `recovery`, `restart_caught_up` and `restart_still_behind`, and web's `logs`, `metrics` and `trace`. They install a global subscriber, the metrics recorder or a log sink. Under plain `cargo test`, a crate's binary runs its tests as threads of one process, so these files' tests failed there (11 of them: R1's run). The repo promises plain `cargo test` works (web's AGENTS.md, `tests/logs.rs`, telemetry's `testing.rs`). Each is a `[[test]]` named after its file, unchanged from before; a later file like them gets the same.
  - A test is named `<file>::<test>` in `it`, and `<test>` in a binary of its own, as before. The two harnesses that run a child of their own binary (host's `crash_child`, the server's `accounts_child`) now name it through `module_path!()`.
- **Every filter moved to the new names:**
  - justfile: oracle-record, bless, dex-test and openapi.
  - CI's two dex steps; determinism.sh; the nightly scripts (sim, crash, golden).
  - database.sh: its crash run, and its Postgres filter, now `binary(=it) & (test(/^database::/) | …)`.
  - `.config/nextest.toml`'s host-crash group: `binary_id(voidforge-host::it) & test(/^crash::/)`.
  - AGENTS.md's dex command.
  - **A new check, `.github/scripts/check-test-modules.py`** (lint, in the justfile and CI). `autotests = false` turns off cargo's discovery, so a file outside `tests/it.rs` that isn't a `[[test]]` of its own would never build or run, silently. The check reads the test targets from `cargo metadata` (R1-2) and fails on each of these:
    - an undeclared file, or an `it.rs` naming a missing one;
    - an `it` target removed or repointed, or an own target not at `tests/<name>.rs`;
    - a file both in `it.rs` and its own target (autotests turned back on);
    - an undeclared `tests/<dir>/mod.rs`, or a `tests/<dir>/main.rs` (QA's LOW-1).

    It has 11 self-test cases. On the real tree, removing host's `it` target, repointing it, turning autotests on, removing an own target, or adding an undeclared `tests/extra/mod.rs` each fails it. `check-db-filter.py` names a mark in an own-binary file by that binary (15 cases).
  - `check-db-filter.py` now names a mark's test `<crate>::it`, `<file>::<fn>`, with a new self-test case: a same-named fn in another file doesn't count. 13 cases.
- **Tested by effect** (slices/74-build-speed/proof-s2):
  - **The same tests.** `cargo nextest list --workspace --run-ignored all`, before and after, lists the same 1,290 tests, by crate and `<file>::<test>` name (before, the binary's name was the file), with the same 224 ignored. The diff is empty.
  - **`just test` passes:** 1,066 run, 224 skipped, as on main.
  - **Plain `cargo test --workspace --no-fail-fast`** fails only the two tests that fail on base too (known limits); R1's 11 pass.
  - **The build,** measured with `cargo nextest run --workspace --no-run` in a target of its own on disk, under the build lock, with line-tables-only on both sides (D-100):

    | | before | after | change |
    |---|---|---|---|
    | cold CPU (user+sys) | 757 s | 620 s | −18% |
    | CPU after a one-line edit in voidforge-core | 60 s | 29 s | −51% |
    | target | 8.7 GB | 5.8 GB | −33% |
    | executables in deps | 4.3 GB (106) | 1.9 GB (55) | −55% |

    That is with the eight own-binary files (RULING-74-3). Without them it was 61 s to 23 s and 8.7 to 5.2 GB (proof-s2/times-51891cf.txt). Wall time after the edit hardly moves (18 s against 15 s): this host has the cores to link the binaries in parallel. The CPU saved goes to the other seats.
- Known limits:
  - **A `mod` line behind a `cfg` that is never true** (`#[cfg(any())] mod x;`) passes the check, and the file doesn't build (QA's N-1).
  - **Plain `cargo test` fails two tests, on base and head alike:** host's unit test `instruments::tests::latency_buckets_tell_milliseconds_apart` (3 runs in 4), and the server's `register::every_refused_registration_is_one_count_under_its_code`, which fails in its own binary on base too. A third flakes on both: the server's unit test `api::error::tests::a_handler_panic_is_logged_by_location_never_by_payload` (R1's delta: head 3 of 5, base 1 of 5, same source). None is S2's, and nextest passes all three.
  - **A new file with process-wide state** needs its own `[[test]]`. Nothing detects the need: plain `cargo test` fails, and nextest doesn't.
- Where it's recorded: `crates/*/tests/it.rs`, each crate's `Cargo.toml`, `justfile`, `.github/workflows/ci.yml`, `.github/scripts/{database.sh,check-db-filter.py,determinism.sh,nightly-*.sh}`, `.github/scripts/check-test-modules.py`, `.config/nextest.toml`, `AGENTS.md`.

### D-102: lint split into three parallel jobs (slice 74)

- Date and package: 2026-12-29, slice 74 PR 5 (mission voidforge-mvp, slice 74-build-speed; item 6 of slices/74-build-speed/PROPOSAL.md §4, C1; Tom: "Alright, start with all"). It lands only together with Tom's change to the ruleset.
- **Why:** lint was a PR's longest job, at 1,642 s on main's last run (12-29). Its two long steps were the guardrail fixtures (722 s) and the collector, Postgres-health and dex-log checks (652 s), with the nightly's checks next (121 s). Everything else, fmt and clippy included, took about 3 minutes. The next-longest job was e2e, at 630 s.
- **Decision:** three jobs, each with the same docs-only condition (D-068):
  - `lint` keeps the fast scripts, fmt, clippy, no-floats and web isolation.
  - `guardrails` runs the fixtures. It keeps the toolchain and rust-cache, with `save-if` main and `prefix-key: v1-rust` like the others (D-099, D-100). That makes ci.yml's seventh rust-cache step and the repository's tenth (QA and R1's R1-1): one more cache entry, saved from main only.
  - `stack-checks` runs the collector, Postgres-health and dex-log checks with their mutants, and the nightly's checks. They need Docker and Python only, so the job has no toolchain and no cache entry.
  - `just lint` still runs all of it, in one go.
- **The ruleset:** "main: required CI checks" (25258005) must require `guardrails` and `stack-checks` beside `lint`, or those checks stop protecting main. That is Tom's change, made when this merges; the exact body is in slices/74-build-speed/ruleset-25258005-after.json.
- **Measured on this PR's CI** (6cc3ef0, all 11 jobs green): lint 237 s, guardrails 560 s, stack-checks 786 s, e2e 615 s, drill 458 s, database 362 s. The longest job is now stack-checks, at 13.1 min, against lint's 27.4 on main. The lasting measure is the median time to green over the next ten PRs.
- **Not done, C4** (splitting e2e's new-kinds walk off): it would take e2e to ~7 min, but stack-checks would still be the longest job, so it buys nothing yet.
- Known limits:
  - **More runner minutes:** each new job checks out and sets up again, about a minute each.
  - **A new long lint step** belongs in one of the side jobs, or lint becomes the long pole again.
  - **Any new required check needs the same order, every time** (R1's nit): the ruleset change is applied first, then the PR that adds the job merges at once. A required check that never reports blocks every PR, and a job that isn't required doesn't protect main.
- Where it's recorded: `.github/workflows/ci.yml`, `.github/scripts/check-nightly.py`'s docstring, `AGENTS.md`.

