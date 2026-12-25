# Version table

What is pinned, what is only installed, and what has not been introduced yet. The [Tech stack](Voidforge%20Technical%20Plan.md#tech-stack) names the tools and crates; this table records the versions. A version change is its own pull request with a [decision log](decision-log.md) entry.

## Pinned in the repository

| Item | Version | Where | Decision |
| --- | --- | --- | --- |
| Rust toolchain | 1.99.1, minimal profile plus clippy and rustfmt | `rust-toolchain.toml` | [D-001](decision-log.md#d-001-rust-toolchain-1991-edition-2024) |
| Minimum Rust version | 1.99.1 | `rust-version` in `Cargo.toml` `[workspace.package]` | [D-001](decision-log.md#d-001-rust-toolchain-1991-edition-2024) |
| Edition | 2024 | `Cargo.toml` `[workspace.package]` | [D-001](decision-log.md#d-001-rust-toolchain-1991-edition-2024) |
| Cargo resolver | 3 | `Cargo.toml` `[workspace]` | [D-001](decision-log.md#d-001-rust-toolchain-1991-edition-2024) |
| Workspace crates | 0.1.0, unpublished | `Cargo.toml` `[workspace.package]` | [D-003](decision-log.md#d-003-crate-shapes-and-workspace-registration) |

Upgrading the toolchain also means re-running `python3 tests/guardrails/run_fixtures.py`. The float check reads rustc's MIR text, which is not a stable interface, and the clippy bans depend on clippy's lint names ([D-013](decision-log.md#d-013-type-aware-float-check)).

## CI: runner, actions and tools

Pinned in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) ([D-007](decision-log.md#d-007-ci-baseline-and-required-checks)). Actions are pinned to the commit of their release tag. Local runs should use the same tool versions.

| Item | Version | Pin |
| --- | --- | --- |
| Runner image | `ubuntu-24.04` | `runs-on` |
| actions/checkout | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| Swatinem/rust-cache | v2.9.2 | `6323deb102c322ba6fcbdcafc7e3dddab59af2b6` |
| taiki-e/install-action | v2.87.27 | `ab6895351a88b908e96a4697860d4ffea5e57dbe` |
| cargo-nextest | 0.9.148 | `tool: cargo-nextest@0.9.148` |
| cargo-deny | 0.20.2 | `tool: cargo-deny@0.20.2` ([D-008](decision-log.md#d-008-cargo-deny-policy-and-dependency-allowlist)) |
| sqlx-cli | 0.9.0 (postgres only, no TLS) | `cargo install sqlx-cli@0.9.0 --locked --no-default-features --features postgres` in the `database` job; no install-action manifest exists ([D-034](decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)) |
| Postgres service (`database` job) | 18.6, Alpine image | The same digest as the local stack's Postgres, below ([D-034](decision-log.md#d-034-schema-and-migrations-sqlx-and-the-database-tests-stage)) |

## Security updates to locked dependencies

A transitive crate moved in `Cargo.lock` alone, for an advisory `cargo deny check` reports. No manifest names it; `cargo tree -i <crate> --locked` shows its path.

| Crate | Version | Why | Decision |
| --- | --- | --- | --- |
| ctutils | 0.4.5 (was 0.4.3), through digest and sqlx-postgres | RUSTSEC-2026-0385: non-constant-time mask generation and `u128` comparisons, fixed in 0.4.4 | [D-066](decision-log.md#d-066-the-nightly-runs) |

## Guardrail fixtures

Used only by `tests/guardrails/run_fixtures.py`, inside a temporary copy of the workspace ([D-012](decision-log.md#d-012-guardrail-fixtures)). They are not workspace dependencies.

| Item | Version | Why |
| --- | --- | --- |
| uuid | 1.28.0 (features v1, v3 to v8) | Proves the UUID-generation and `Timestamp::now` bans |
| getrandom | 0.4.3 (feature sys_rng) | Proves the system-randomness bans |
| rand_chacha | 0.9.0 (default features off) | Control: seeded generation stays allowed; the same pin worldgen uses (D-031) |
| toml | 1.1.8 | Proves the float check sees a float read from a dependency |
| Python | 3, standard library only; CI uses the runner image's `python3`, and the scripts also run on Python 3.9 | Runs the fixture harness and the web check |

## Local stack

Pinned in [`deploy/compose.yaml`](../deploy/compose.yaml) and [`deploy/dex/Dockerfile`](../deploy/dex/Dockerfile) by tag and multi-platform digest ([D-014](decision-log.md#d-014-local-stack)).

| Item | Version | Pin |
| --- | --- | --- |
| Postgres | 18.6, Alpine image | `postgres:18.6-alpine@sha256:77f585114c32fbca283dc835b0596f4e52b51b4c6662d7810b2f4084f60a1873` |
| dex | v2.46.0 | `ghcr.io/dexidp/dex:v2.46.0@sha256:933fcd3f523338c847b88ef84a7145fb2fcb7b9917f08418612afeaaa2001777` |
| otel-lgtm | 0.36.0 | `grafana/otel-lgtm:0.36.0@sha256:57c04cbd8e7022f32bb84c4ac005d79baf8b08e2c5be44facf11f5f1f9944ba2` |
| The stack's collector (P7.6d, [D-084](decision-log.md#d-084-postgres-and-dex-in-the-local-stack)) | otelcol-contrib 0.162.0, the one otel-lgtm 0.36.0 bundles (Apache-2.0); no image of its own | otel-lgtm's digest above, run as `/otel-lgtm/otelcol-contrib/otelcol-contrib`. Bumping otel-lgtm bumps it: rerun `test-dex-logs.py` and `test-pg-health.py` (both in `just lint`) |
| dex's ERROR messages (P7.6d, D-084) | dex v2.46.0's 203 constant ERROR messages | `deploy/collector/dex-errors.txt`, the collector's allow-list. Bumping dex: `dex-error-messages.py --source <dex checkout at the new tag>` names messages added and gone; review them, then `--write` |
| promtool, CI's PromQL parse (P7.5, D-080) | Prometheus 3.15.0, the version otel-lgtm 0.36.0 bundles | `prom/prometheus:v3.15.0@sha256:efd719c99d83b060d9daefdcf00360461adf279f45ef5391f8d111892118753e`, pinned in `.github/scripts/check-grafana.py` |
| Discovery probe (curl) | 8.16.0 | `curlimages/curl:8.16.0@sha256:463eaf6072688fe96ac64fa623fe73e1dbe25d8ad6c34404a669ad3ce1f104b6` |
| Docker Compose | 5.6.0 verified (needs `up --wait`, Compose 2.17 or later) | Not pinned; installed per machine |
| just | 1.59.0 verified | Not pinned; installed per machine |

## Images

Pinned in [`dockerfiles/Dockerfile`](../dockerfiles/Dockerfile) by tag and multi-platform digest (an OCI index: amd64 and arm64 both resolve); `.github/scripts/check-images.py --static` refuses a base without a digest, and a builder that isn't the toolchain above ([D-065](decision-log.md#d-065-container-images-serve-as-pid-1-and-the-watched-lock)).

| Item | Version | Pin |
| --- | --- | --- |
| Build base | Rust 1.99.1, Debian trixie slim | `rust:1.99.1-slim-trixie@sha256:aab42391a986424e22d6a3ec14f37bc6dd3dacff4d457ca7cccd781e02297cc6` |
| Runtime base | distroless cc, Debian 13, nonroot (65532:65532) | `gcr.io/distroless/cc-debian13:nonroot@sha256:83b9b50586253821cf63ffcec87d3d94265a093ad30da232039af962dd8f4edf` |
| cargo-chef | 0.1.78, build stage only | `cargo install cargo-chef --locked --version 0.1.78`; never in a runtime image |
| Docker | 29.5.2 verified locally (colima; the legacy builder, no buildx); the runner image's Docker in CI | Not pinned; installed per machine |

## Tools: planned, not introduced

None.

## Code generation, outside the workspace

Run by hand, never in a build or CI: their crates don't enter `Cargo.lock` or `deny.toml` ([D-072](decision-log.md#d-072-the-dex-client-in-the-server)).

| Item | Version | Where |
| --- | --- | --- |
| dex's `api/v2/api.proto` | dex v2.46.0, sha256 `24b7ae0368b57ba082b13c6b40521bbed9bae058bbe150c1b0163b0018c90b67` | `crates/voidforge-server/proto/dex/` (its README: source and licence) |
| tonic-prost-build | 0.14.10 | `.github/scripts/gen-dex-proto.sh` |
| protox | 0.10.0 (a Rust protobuf compiler, so no `protoc`) | `.github/scripts/gen-dex-proto.sh` |

## Crate dependencies

The first external crates arrived with P0.6. `deny.toml` allowlists every crate in the tree ([D-008](decision-log.md#d-008-cargo-deny-policy-and-dependency-allowlist), [D-017](decision-log.md#d-017-telemetry-dependencies-licenses-and-duplicates)). Each remaining Tech stack crate (anyhow, tower-http, scraper) gets its exact version here, with a decision-log entry, in the package that first adds it. Two were dropped for code of our own: tower_governor for a rate limiter ([D-054](decision-log.md#d-054-rate-limits-per-principal-gcra-read-and-write-budgets)), and openidconnect for the web login's OIDC client ([D-057](decision-log.md#d-057-web-login-our-own-code-flow-with-pkce-and-the-session)).

| Crate | Version | Used by | Added in | Decision |
| --- | --- | --- | --- | --- |
| tracing | =0.1.44 | telemetry, all four binaries | P0.6 | D-017 |
| tracing-subscriber | =0.3.23 (std, fmt, registry) | telemetry; server, dev-dependency only (the privacy test's capture, D-047); web, dev-dependency only: the login's leak test (D-057) | P0.6 | D-017 |
| opentelemetry | =0.33.1 (trace, metrics, logs) | telemetry | P0.6 | D-017, D-064, D-078 |
| opentelemetry_sdk | =0.33.1 (trace, metrics, logs; testing behind telemetry's dev-only `testing` feature) | telemetry | P0.6 | D-017, D-064, D-078 |
| opentelemetry-otlp | =0.33.1 (http-proto, reqwest-blocking-client, trace, metrics, logs) | telemetry | P0.6 | D-017, D-064, D-078 |
| opentelemetry-appender-tracing | =0.33.1 (no default features; Apache-2.0) | telemetry: logs over OTLP, each with its span's trace context. Its dependencies (opentelemetry, tracing, tracing-core, tracing-subscriber) were already in the tree | P7.3 | D-078 |
| tracing-opentelemetry | =0.34.0 (no default features) | telemetry | P0.6 | D-017 |
| thiserror | =2.0.21 | telemetry; core from P1.1; rules from P1.2 | P0.6 | D-017, D-018, D-020 |
| proptest | =1.12.0 (std only, no fork or timeout) | core and testkit, dev-dependency only | P1.1 | D-019, D-024 |
| postcard | =1.1.3 (alloc, default features off) | testkit (dev-only crate), for canonical bytes; store from P2.2, a runtime dependency (the snapshot codec); rules from slice 72, the rules hash's canonical bytes | P1.5 | D-024, D-035, D-088 |
| blake3 | =1.8.7 (pure, default features off) | store, the state hash; rules from slice 72, the rules hash and the legacy-file check | P2.2 | D-035, D-088 |
| rand_chacha | =0.9.0 (default features off) | worldgen, the only randomness source, seeded from the universe seed; already in the tree through opentelemetry_sdk's rand 0.9, so no new crate or duplicate | P1.12 | D-031 |
| serde | =1.0.230 (std, derive) | rules; core from P1.3; api-types from P3.1; bots from P3.6, dex's token response | P1.2 | D-020, D-022, D-045, D-052 |
| serde_json | =1.0.157 (std) | core and testkit, dev-dependency only; store from P2.3, the log's JSON columns; api-types from P3.1; bots from P3.6, a reply decoded after reading its text | P1.3 | D-022, D-036, D-045, D-052 |
| sqlx | =0.9.0 (postgres, runtime-tokio, macros, migrate; default features off) | store | P2.1 | D-034 |
| toml | =1.1.8 (std, parse, serde) | rules | P1.2 | D-020 |
| tokio | =1.53.3 (rt, sync, time, macros; default features off) | host, the loop and its runtime; already in the tree through sqlx and reqwest. The server adds net, rt-multi-thread and signal for `serve` (P3.4s, D-050); signal brings one crate, signal-hook-registry 1.4.8 (MIT OR Apache-2.0). The bots use it from P3.6 (D-052), with test-util for paused time in their tests (no new crate). The web app from P4.1, with net, rt-multi-thread and signal as serve has (D-057). The store uses it to bound the one direct connect after a pool timeout at open (P7.4, D-079) | P2.3 | D-036, D-050, D-052, D-079 |
| clap | =4.6.7 (std, derive, help, usage, error-context, env; default features off, so no color crates) | replay, its command line; the server's from P2.9; the bots' from P3.6; the web app's from P4.1 (D-057) | P2.7 | D-041, D-052 |
| utoipa | =6.0.0 (macros; default features off) | api-types, the OpenAPI document | P3.1 | D-045 |
| axum | =0.8.9 (http1, tokio, json, query, matched-path since P5.1 for the request span's route, D-064; default features off) | server: the token extractor, the routes (query since P3.4, D-049); the tests' local servers; web, its routes from P4.1 (D-057) | P3.2 | D-046, D-049 |
| jsonwebtoken | =11.1.0 (aws_lc_rs; default features off, so no PEM) | server, token signatures (RS256); web, the ID token check from P4.1 (D-057) | P3.2 | D-046 |
| reqwest | =0.13.5 (json; default features off, no TLS until P5) | server, dex's discovery document and keys; already in the tree through telemetry's OTLP exporter. The bots' HTTP client from P3.6: dex's token endpoint and the API. The web app's, with `form` for the token POST, from P4.1 (D-057) | P3.2 | D-046, D-052 |
| aws-lc-rs | =1.18.2 | server, dev-dependency only: generates the token tests' RSA keys (also jsonwebtoken's backend). A normal dependency of the web app from P4.1: its CSPRNG and SHA-256 (D-057) | P3.2 | D-046 |
| jsonschema | =0.59.0 (default features off: no HTTP or TLS) | api-types, dev-dependency only: validates examples against the OpenAPI schemas (draft 2020-12), with exact integer bounds | P3.1 | D-045 |
| uuid | =1.28.0 (std, v7; default features off) | server: draws each new player's UUIDv7; telemetry: the process's `service.instance.id` (P7.3, D-078) | P3.3 | D-047, D-078 |
| insta | =1.46.1 (json; default features off) | server and web, dev-dependency only: the routes' contract snapshots, and the web pages' HTML snapshots (P4.3, D-060) | P3.4 | D-049, D-060 |
| log | =0.4.34 (std; default features off) | server, dev-dependency only: the privacy test captures sqlx's `log` events. Store: sets sqlx's slow-statement and slow-acquire levels (P7.4, no new crate) | P3.3 | D-047, D-079 |
| tower-sessions | =0.15.0 (axum-core; default features off: our own bounded store replaces its memory-store) | web, the session and its cookie; brings tower-cookies, cookie and the time crates | P4.1 | D-057 |
| async-trait | =0.1.92 | web, the bounded session store implements tower-sessions' `SessionStore`; already in the tree, so no new crate | P4.1 | D-057 |
| maud | =0.27.0 (axum; default features off) | web, the pages | P4.1 | D-057 |
| base64 | =0.23.1 (std; default features off) | web, state, nonce, the verifier and the challenge; already in the tree under reqwest, so no new version. The server's dex client from P6.2: the subject it computes (D-072) | P4.1 | D-057, D-072 |
| tonic | =0.14.10 (channel, codegen; default features off: no server, no TLS) | server, the dex gRPC client (the committed generated code); brings h2, fnv, hyper-timeout, tokio-util and pin-project, and moves hyper from 1.12.0 to 1.13.1 (tonic needs at least 1.13) | P6.2 | D-072 |
| tonic-prost | =0.14.10 (default features off) | server, the generated client's codec | P6.2 | D-072 |
| prost | =0.14.4 (std, derive; default features off) | server, the generated messages; already in the tree through opentelemetry-proto, so no new crate | P6.2 | D-072 |
| bcrypt | =0.19.3 (std, zeroize; default features off) | server, the dex login's password hash at cost 12; brings blowfish, cipher, inout and subtle | P6.2 | D-072 |
| zeroize | =1.9.1 (alloc; default features off) | server, the password wiped on drop; already in the tree through aws-lc-rs, jsonwebtoken and bcrypt, so no new crate | P6.2 | D-072 |
| sha2 | =0.11.1 (default features off) | server, the invite compare: both sides hashed to 32 bytes before a constant-time compare, so the secret's length doesn't show; already in the tree through sqlx-postgres, so no new crate | P6.3 | D-073 |
| subtle | =2.6.1 (default features off) | server, the invite's constant-time compare (`ConstantTimeEq`); already in the tree through bcrypt, so no new crate | P6.3 | D-073 |
| opentelemetry-proto | =0.33.1 (gen-tonic-messages, trace, metrics, logs; default features off) | telemetry, dev-dependency, and optional behind telemetry's test-only `testing` feature (P7.3's fake collector, D-078): decodes the OTLP exports a binary actually sent; already in the tree through opentelemetry-otlp with these features, so no new crate. With `prost` (above) beside it | P7.1 | D-076, D-078 |
