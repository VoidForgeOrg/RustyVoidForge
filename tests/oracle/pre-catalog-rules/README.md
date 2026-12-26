# The pre-catalog oracle's own catalog

Rules v0 in the catalog format, as `rules/v0/` was when slice 72 PR 2b (D-091) moved the engine onto the catalog. The oracle in `../pre-catalog/` replays on these rules, never on `rules/`, so `rules/v0/` may change later without touching the proof.

- They equal the frozen `../pre-catalog/rules-v0.toml` value for value, the pre-catalog rules the recording was made under.
- Their `vf-rules-hash/1` is pinned in `crates/voidforge-store/tests/oracle.rs` (`ORACLE_RULES_HASH`), like the legacy files' hashes in `voidforge-rules/src/dir.rs` (PR 1 replaced `rules/LOCK` with compiled-in pins).

`the_oracles_rules_are_frozen` checks both. Changing a byte here changes the pin, and that needs a reviewed edit of the constant.
