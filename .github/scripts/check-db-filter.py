#!/usr/bin/env python3
"""Every Postgres test is in what database.sh's filter selects (the Phase 7 gate, R1's G-1 and
R2's second round; D-086).

database.sh is the only path that runs the `#[ignore = "needs Postgres…"]` tests, and only those
its nextest filter selects. Twice a new test file was left out of it (timing and checked in P7.4,
replay_read in P7.6e), and its tests then ran nowhere. Reading the filter's text isn't enough: a
binary named under a narrowing `& test(=…)` counts as named while selecting nothing (R2), and a
new Postgres test in a binary the filter picks by test name (crash) would be named and not run
(R1's N1). So this check compares what nextest itself selects with the tests marked in the source.

database.sh lists its own filter's selection (`cargo nextest list --run-ignored only -E <filter>
--message-format json`) and passes the JSON here before it runs the same filter. It fails when:
- a test marked `#[ignore = "needs Postgres…"]` in `crates/<crate>/tests/<name>.rs` isn't
  selected (matched in the crate's one test binary, `<crate>::it`, by `<name>::<test>`, a `mod`'s
  tests in that file included: slice 74's S2, D-101);
- a mark mentions Postgres in any other form, unless EXCEPTIONS names that test with where it
  runs; an exception that is selected, or isn't in the list, is stale and fails too;
- a mark sits anywhere but a test binary's own file (`crates/<crate>/tests/<name>.rs`), or isn't
  followed by a test function.

    check-db-filter.py <nextest list JSON>  check the selection
    check-db-filter.py --self-test          the check's own cases
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# A Postgres-only test's own mark: the reason starts with it.
MARK = "needs Postgres"
# Tests that need Postgres but run elsewhere, by (binary id, <file>::<test>): where they run.
EXCEPTIONS = {
    ("voidforge-host::it", "crash::crash_nightly_postgres"): "database.sh --nightly-crash",
}
IGNORE = re.compile(r'^\s*#\[ignore = "([^"]*)"\]')
FN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)")
# Lines that may sit between the mark and its fn: attributes and comments.
BETWEEN = re.compile(r"^\s*(#\[|//)")


class Bad(Exception):
    pass


def marks(files: dict[str, str], packages: dict[str, str],
          own: frozenset[tuple[str, str]] = frozenset()) -> list[tuple[str, str, str]]:
    """(binary id, test name, the mark's reason) for every mark mentioning Postgres. A file is a
    module of its crate's one binary, `<crate>::it`, named `<file>::<fn>`; a file in `own` (crate
    dir, file stem) is a binary of its own, `<crate>::<file>`, named `<fn>` (RULING-74-3)."""
    found = []
    for path, text in files.items():
        lines = text.splitlines()
        for i, line in enumerate(lines):
            m = IGNORE.match(line)
            if not m or "Postgres" not in m.group(1):
                continue
            parts = Path(path).parts
            if len(parts) != 4 or parts[0] != "crates" or parts[2] != "tests" or not path.endswith(".rs"):
                raise Bad("%s:%d: a Postgres mark outside a test binary's own file "
                          "(crates/<crate>/tests/<name>.rs); this check can't name its binary" % (path, i + 1))
            name = None
            for after in lines[i + 1:i + 8]:
                f = FN.match(after)
                if f:
                    name = f.group(1)
                    break
                if not BETWEEN.match(after):
                    break
            if name is None:
                raise Bad("%s:%d: a Postgres mark not followed by a test function" % (path, i + 1))
            stem = Path(path).stem
            if (parts[1], stem) in own:
                found.append(("%s::%s" % (packages[parts[1]], stem), name, m.group(1)))
            else:
                found.append(("%s::it" % packages[parts[1]], "%s::%s" % (stem, name), m.group(1)))
    return found


def listed(listing: dict) -> dict[str, dict[str, bool]]:
    """{binary id: {test name: selected}} from `cargo nextest list --message-format json`."""
    return {
        binary: {name: case["filter-match"]["status"] == "matches" for name, case in suite["testcases"].items()}
        for binary, suite in listing["rust-suites"].items()
    }


def problems(found: list[tuple[str, str, str]], tests: dict[str, dict[str, bool]]) -> list[str]:
    def cases(binary: str, name: str) -> list[bool]:
        # The test itself, or the same fn in a mod of its file: <file>::<mod>::<fn> in the crate's
        # one binary, <mod>::<fn> in a binary of its own.
        if binary.endswith("::it"):
            file, _, fn = name.partition("::")
            return [sel for test, sel in tests.get(binary, {}).items()
                    if test == name or (test.startswith(file + "::") and test.endswith("::" + fn))]
        return [sel for test, sel in tests.get(binary, {}).items() if test == name or test.endswith("::" + name)]

    out = []
    for binary, name, reason in found:
        here = cases(binary, name)
        if reason.startswith(MARK):
            if not here:
                out.append("%s %s: marked %r but not in nextest's list" % (binary, name, reason))
            elif not all(here):
                out.append("%s %s: marked %r but not selected by database.sh's filter, so it runs "
                           "nowhere" % (binary, name, reason))
        elif (binary, name) not in EXCEPTIONS:
            out.append("%s %s: marked %r, which mentions Postgres but doesn't start with %r: mark it "
                       "so, or name it in EXCEPTIONS with where it runs" % (binary, name, reason, MARK))
    marked = {(b, n) for b, n, _ in found}
    for (binary, name), where in EXCEPTIONS.items():
        here = cases(binary, name)
        if (binary, name) not in marked or not here:
            out.append("the exception %s %s (%s) is no longer a marked test in the list: remove it"
                       % (binary, name, where))
        elif any(here):
            out.append("the exception %s %s (%s) is selected by database.sh's filter: remove it, or "
                       "narrow the filter" % (binary, name, where))
    return out


def self_test() -> int:
    # The mark as the test files write it, not MARK: a changed MARK must fail these cases.
    PG = '#[ignore = "needs Postgres: just db-test"]'
    pkgs = {"voidforge-host": "voidforge-host", "voidforge-store": "voidforge-store"}

    def listing(suites: dict[str, dict[str, bool]]) -> dict:
        return {"rust-suites": {binary: {"testcases": {
            name: {"filter-match": {"status": "matches" if sel else "mismatch"}} for name, sel in tests.items()}}
            for binary, tests in suites.items()}}

    DB, CRASH = "voidforge-store::it", "voidforge-host::it"
    db = {"crates/voidforge-store/tests/database.rs":
          "%s\nasync fn a(pool: PgPool) {}\nmod m {\n    #[sqlx::test]\n    %s\n    // why\n    async fn b() {}\n}\n"
          % (PG, PG)}
    crash_rs = ('%s\nasync fn every_retried(p: P) {}\n#[ignore = "nightly, needs Postgres: just nightly-crash"]\n'
                'async fn crash_nightly_postgres(p: P) {}\n' % PG)
    both = {**db, "crates/voidforge-host/tests/crash.rs": crash_rs}
    good = {DB: {"database::a": True, "database::m::b": True},
            CRASH: {"crash::every_retried": True, "crash::crash_nightly_postgres": False, "crash::other": False,
                    # The same fn name in another file is another test (the one binary, D-101).
                    "golden::every_retried": False}}

    def with_(binary: str, **tests: bool) -> dict:
        return {**good, binary: {**good[binary], **tests}}

    cases = [
        ("every marked test selected, a mod's and the nightly exception", both, good, 0),
        # R2's narrowed arm: `(binary(=replay_read) & test(=__nonexistent__))` selects nothing.
        ("a binary named but narrowed to nothing", both, {**good, DB: {"database::a": False, "database::m::b": False}}, 2),
        # R1's N1: a third Postgres test in crash, which the filter picks by one test's name.
        ("a new Postgres test in a test-scoped binary",
         {**db, "crates/voidforge-host/tests/crash.rs": crash_rs + "%s\nasync fn a_third(p: P) {}\n" % PG},
         with_(CRASH, **{"crash::a_third": False}), 1),
        ("a binary missing from the list", both, {CRASH: good[CRASH]}, 2),
        ("a mod's test unselected", both, with_(DB, **{"database::m::b": False}), 1),
        ("the same fn selected in another file only", both,
         with_(CRASH, **{"crash::every_retried": False, "golden::every_retried": True}), 1),
        ("the nightly exception selected", both, with_(CRASH, **{"crash::crash_nightly_postgres": True}), 1),
        ("a Postgres mark in another form, not an exception",
         {**db, "crates/voidforge-host/tests/crash.rs": crash_rs + '#[ignore = "slow, needs Postgres"]\nasync fn x(p: P) {}\n'},
         with_(CRASH, **{"crash::x": False}), 1),
        ("the exception gone from the source", db, good, 1),
        ("a marked test in a file that is its own binary",
         {**both, "crates/voidforge-host/tests/metrics.rs": "%s\nasync fn m(p: P) {}\n" % PG},
         {**good, "voidforge-host::metrics": {"m": True}}, 0, {("voidforge-host", "metrics")}),
        ("the same, unselected",
         {**both, "crates/voidforge-host/tests/metrics.rs": "%s\nasync fn m(p: P) {}\n" % PG},
         {**good, "voidforge-host::metrics": {"m": False}}, 1, {("voidforge-host", "metrics")}),
        ("an unmarked test is not needed",
         {**both, "crates/voidforge-store/tests/line.rs": "#[test]\nfn l() {}\n"},
         with_(DB, **{"line::l": False}), 0),
    ]
    failures = 0
    for name, files, suites, want, *own in cases:
        try:
            got = problems(marks(files, pkgs, frozenset(own[0] if own else ())), listed(listing(suites)))
        except Bad as e:
            got = [str(e)]
        if len(got) != want:
            print("self-test FAILED: %s: want %d problems, got %s" % (name, want, got))
            failures += 1
    for name, files in [
        ("a mark in a lib's source", {"crates/voidforge-store/src/log.rs": "%s\nfn t() {}\n" % PG}),
        ("a mark in a shared module", {"crates/voidforge-store/tests/common/mod.rs": "%s\nfn t() {}\n" % PG}),
        ("a mark not followed by a fn", {"crates/voidforge-store/tests/database.rs": "%s\nlet x = 1;\n" % PG}),
    ]:
        try:
            marks(files, pkgs)
            print("self-test FAILED: %s passed" % name)
            failures += 1
        except Bad:
            pass
    print("check-db-filter self-test: %d cases, %d failed" % (len(cases) + 3, failures))
    return 1 if failures else 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    packages = {}
    for manifest in ROOT.glob("crates/*/Cargo.toml"):
        m = re.search(r'^name = "([^"]+)"', manifest.read_text(), re.M)
        packages[manifest.parent.name] = m.group(1)
    # Test files that are binaries of their own: a [[test]] named other than "it" (RULING-74-3).
    own = frozenset((manifest.parent.name, name) for manifest in ROOT.glob("crates/*/Cargo.toml")
                    for name in re.findall(r'^\[\[test\]\]\nname = "([^"]+)"', manifest.read_text(), re.M)
                    if name != "it")
    files = {str(p.relative_to(ROOT)): p.read_text() for p in sorted(ROOT.glob("crates/**/*.rs"))}
    try:
        found = marks(files, packages, own)
    except Bad as e:
        print("check-db-filter: %s" % e)
        return 1
    if not any(reason.startswith(MARK) for _, _, reason in found):
        print("check-db-filter: no test is marked %r: the mark changed?" % MARK)
        return 1
    tests = listed(json.loads(Path(sys.argv[1]).read_text()))
    bad = problems(found, tests)
    if bad:
        print("check-db-filter: database.sh's filter misses Postgres tests, which then run nowhere:\n  "
              + "\n  ".join(bad))
        return 1
    selected = sum(sel for suite in tests.values() for sel in suite.values())
    print("check-db-filter: all %d tests marked %r are selected (%d selected in all; exceptions: %s)"
          % (sum(r.startswith(MARK) for _, _, r in found), MARK, selected,
             ", ".join("%s %s (%s)" % (b, n, w) for (b, n), w in EXCEPTIONS.items())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
