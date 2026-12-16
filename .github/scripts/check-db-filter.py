#!/usr/bin/env python3
"""Every Postgres test binary is in database.sh's filter (the Phase 7 gate, R1's G-1; D-086).

database.sh is the only path that runs the `#[ignore = "needs Postgres…"]` tests, and only the
binaries its nextest filter names. Twice a new test file was left out of it (timing and checked
in P7.4, replay_read in P7.6e), and its tests then ran nowhere. This fails when a file
`crates/*/tests/<name>.rs` marked `needs Postgres` has no `binary(=<name>)` in the filter.

Two blind spots (R1's N1): a binary the filter names only with a `test(=…)` scope counts as
covered (today `crash`, whose two Postgres tests run one here and one in the nightly), so a third
marked test added there would pass this check and run nowhere; and only `crates/*/tests/*.rs` is
scanned, so a mark on a lib's own unit test in `src/` isn't seen (none exist today).

    check-db-filter.py              check the repository
    check-db-filter.py --self-test  the check's own cases
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MARK = 'ignore = "needs Postgres'


def filtered(script: str) -> set[str]:
    """The binaries database.sh's nextest filter names."""
    # The run over the binaries (another filter picks one nightly test by name).
    filters = [f for f in re.findall(r"-E '([^']*)'", script) if "binary(=" in f]
    if len(filters) != 1:
        raise SystemExit("check-db-filter: database.sh has %d nextest filters naming binaries, not "
                         "one" % len(filters))
    return set(re.findall(r"binary\(=([A-Za-z0-9_]+)\)", filters[0]))


def marked(files: dict[str, str]) -> set[str]:
    """The test binaries (file stems) holding a Postgres-only test."""
    return {Path(path).stem for path, text in files.items() if MARK in text}


def missing(script: str, files: dict[str, str]) -> list[str]:
    return sorted(marked(files) - filtered(script))


def self_test() -> int:
    # The mark as the test files write it, not MARK: a changed MARK must fail these cases.
    LITERAL = '#[ignore = "needs Postgres: just db-test"]'
    script = ("cargo nextest run -E 'test(=crash_nightly_postgres)'\n"
              "cargo nextest run -E 'binary(=database) | (binary(=crash) & test(=x)) | binary(=serve)'\n")
    cases = [
        ("every marked file named", {"a/tests/database.rs": LITERAL, "b/tests/serve.rs": LITERAL}, []),
        ("a test-scoped binary counts", {"a/tests/crash.rs": LITERAL}, []),
        ("an unmarked file is not needed", {"a/tests/line.rs": "#[test]"}, []),
        ("a marked file missing", {"a/tests/replay_read.rs": LITERAL, "a/tests/database.rs": LITERAL},
         ["replay_read"]),
    ]
    failures = 0
    for name, files, want in cases:
        got = missing(script, files)
        if got != want:
            print("self-test FAILED: %s: got %s, want %s" % (name, got, want))
            failures += 1
    try:
        filtered("no filter here")
        print("self-test FAILED: a script without a filter passed")
        failures += 1
    except SystemExit:
        pass
    print("check-db-filter self-test: %d cases, %d failed" % (len(cases) + 1, failures))
    return 1 if failures else 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    script = (ROOT / ".github/scripts/database.sh").read_text()
    files = {str(p.relative_to(ROOT)): p.read_text() for p in sorted(ROOT.glob("crates/*/tests/*.rs"))}
    if not marked(files):
        print("check-db-filter: no test file is marked %r: the mark changed?" % MARK)
        return 1
    absent = missing(script, files)
    if absent:
        print("check-db-filter: these Postgres test binaries are not in database.sh's filter, so their "
              "tests run nowhere: %s. Add `| binary(=<name>)` to the filter." % ", ".join(absent))
        return 1
    print("check-db-filter: all %d Postgres test binaries are in database.sh's filter" % len(marked(files)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
