# voidforge-rules

Rule sets as a data-driven catalog ([D-088](../../docs/decision-log.md#d-088-rule-sets-as-a-data-driven-catalog-the-format-and-loader)): a set is a directory of TOML files in `rules/` keyed by snake_case ids, with quantities as unit strings. The crate parses a set into a validated `Catalog`, computes its rules hash, and maps it one to one onto the core's catalog-shaped `Rules`, whose `hash` is the set's rules hash ([D-091](../../docs/decision-log.md#d-091-the-engine-on-the-catalog-slice-72-pr-2b)). `v0` names Rules v0's ids and accessors for the tools and tests that need them; the engine never does. `rules/main/` is Tom's set and the default; `rules/v0/` is the game design's Rules v0; `rules/v0-fast/` is derived from it, with an hour of play in a second. `rules/test_extra/` (and its derived `test_extra_fast/`) is test-only: v0 plus Steel, a Foundry and a Hauler, the proof of [docs/adding-content.md](../../docs/adding-content.md) ([D-093](../../docs/decision-log.md#d-093-the-recipe-and-its-proof-slice-72-pr-4)); a test checks it is v0 plus exactly those three. Ships and buildings take an optional `plural`, resources an optional `short`: display text, outside the hash.

Library, plus the `rules-check` binary (`just rules-check`) and the `rules-show` binary (`just rules-show`, the balance sheet: `sheet.rs`, slice 73, [D-095](../../docs/decision-log.md#d-095-the-balance-sheet-rules-show-slice-73-pr-2)). P1.2 delivered the single-file parser ([D-020](../../docs/decision-log.md#d-020-rules-data-files-and-ids)); slice 72 PR 1 replaced it with rule sets (D-088). The old parser survives only in the tests, as the reader of the legacy fixtures. The layering in [Project layering](../../docs/Voidforge%20Technical%20Plan.md#project-layering) is the authority, and the [root AGENTS.md](../../AGENTS.md) covers repository-wide rules.

## Allowed dependencies

- Workspace: `voidforge-core`.
- External, per the [Tech stack](../../docs/Voidforge%20Technical%20Plan.md#tech-stack): toml (std, parse and serde only), serde (derive) for the file schema and the canonical form, thiserror for its error types, and postcard and blake3 for the rules hash and the legacy-file check (D-088).
- Never: Any workspace crate other than core.
- Every new dependency needs a [decision log](../../docs/decision-log.md) entry, and its version goes in the [version table](../../docs/versions.md).

## Invariants

- Parsing is pure: `catalog::parse_set` takes the set's files as text. `dir.rs` (`voidforge_rules::load`) is the crate's only file access: it reads a set's directory, resolves a derived set from its sibling base, and accepts the legacy `v0.toml` and `v0-fast.toml` only when their bytes and their set's rules hash match the values compiled into `dir::LEGACY`. No clock or network access. `locate.rs` finds a field path's line in a file's text (toml's spans), so every refusal reads `file:line: field: problem`, and a problem across entries lists each entry at its own `file:line` (`CatalogError::entries`; slice 73, [D-094](../../docs/decision-log.md#d-094-rules-check-at-fileline-slice-73-pr-1)); `dir::line_in` is the one re-read, for the engine's refusals.
- Strict schema: required fields are required, optional ones have documented defaults (`cargo_capacity` 0, `colonizes` false, display text empty), and unknown fields are rejected. Every unit string converts exactly or is refused. Errors name the file, the field and the problem (`ships.toml: ships.hauler.cost: unknown resource "steel"`). A mapped set also passes `Rules::validate` in core. Nothing falls back to a default.
- The narrowed model (slice 72 RULING-7, RULING-8) is a validation rule: each resource has one source, all extractors or all converters from one input. Different-input alternatives and multi-input recipes are refused by name.
- Players tell kinds apart by display text (phase4-ux §10.1): two kinds in one category with the same `name`, or two resources with the same `short` (a missing one reads as the name), are refused, naming both ids (D-092).
- The rules hash (`vf-rules-hash/1`, `hash.rs`) covers every gameplay value and no display text; changing what it covers is a new tag, never a silent change. A test pins v0's hash.
- `rules/v0-fast/` must stay exactly v0 with rates and speeds x3,600 and durations /3,600; the derivation enforces it, and a test checks it against the legacy `v0-fast.toml`. The legacy files and `rules/v0/` stay as they are: `dir::LEGACY` pins both, and a test checks it.
- Rules are data in one versioned table, and the starting values are the game design's [Rules v0](../../docs/Voidforge%20MVP%20Game%20Design.md#rules-v0). A rules change is a document change first.
- Log records and snapshots name the rules version in force, and replay refuses a mismatch ([Determinism rules](../../docs/Voidforge%20Architectural%20Design.md#determinism-rules)). A `rules_change` log record switches versions at a game time ([Persistence](../../docs/Voidforge%20Architectural%20Design.md#persistence)).
- The determinism rules apply here: no clocks, hash-ordered collections, threads, locks, system randomness, UUID generation or float arithmetic ([P0.4](../../docs/Voidforge%20Technical%20Plan.md#phase-0-foundations), [Determinism rules](../../docs/Voidforge%20Architectural%20Design.md#determinism-rules)). This crate's `clippy.toml` lists the banned paths, and `lib.rs` forbids the lints they feed, so no item can opt out. `tests/guardrails/run_fixtures.py` proves every ban here ([D-010](../../docs/decision-log.md#d-010-determinism-bans-in-core-rules-and-worldgen)). To ban another item, add it to all three identical `clippy.toml` files (core, rules, worldgen) and to a fixture. `tests/guardrails/check_no_floats.py` also rejects any `f32` or `f64` in this crate's compiled library, including floats no clippy ban can see ([D-013](../../docs/decision-log.md#d-013-type-aware-float-check)).

## Tests

```sh
cargo build -p voidforge-rules
cargo clippy -p voidforge-rules --all-targets -- -D warnings
cargo nextest run -p voidforge-rules
```

The tests check:
- that `rules/v0/` and the derived `rules/v0-fast/` equal the legacy files value for value, and that every set under `rules/` loads;
- unit strings, ids, recipes, merging across files, every validation and adapter refusal, the hash's coverage, and the loader's legacy alias;
- every Rules v0 and P1.12 value, against the source tables in tons, hours and world units;
- the game design's worked examples;
- that v0-fast is exactly the fast transform of v0;
- reading equivalence through P1.1 quantities: a fast second equals a v0 hour, and each build completes at its build time;
- invalid files (malformed, missing, unknown, float, string, negative, out of range, and each invariant), checking the error's field and text.

## Specs

- [MVP Game Design](../../docs/Voidforge%20MVP%20Game%20Design.md), [Architectural Design](../../docs/Voidforge%20Architectural%20Design.md), [Technical Plan](../../docs/Voidforge%20Technical%20Plan.md)
- Most relevant: [Rules v0](../../docs/Voidforge%20MVP%20Game%20Design.md#rules-v0), [State model](../../docs/Voidforge%20Architectural%20Design.md#state-model), [Persistence](../../docs/Voidforge%20Architectural%20Design.md#persistence), [Phase 1](../../docs/Voidforge%20Technical%20Plan.md#phase-1-core-engine)
