#!/usr/bin/env python3
"""Every integration-test file is built: each crate's tests/it.rs declares each file (D-101).

A crate with tests/*.rs is one test binary (`autotests = false`, one [[test]] named "it"), so cargo
no longer finds a test file by itself: a file without its `mod <file>;` line in tests/it.rs would
never build or run, and nothing would say so. This fails when:
- a crate has tests/*.rs but no tests/it.rs, or its Cargo.toml lacks `autotests = false`;
- a tests/*.rs file has no `mod <file>;` in tests/it.rs, or it.rs names a file that isn't there;
- a tests/<dir>/main.rs exists: cargo's multi-file test layout, which autotests = false never
  builds (QA's LOW-1 on S2). Make it a module of it.rs (tests/<dir>/mod.rs) instead.

    check-test-modules.py              check crates/*
    check-test-modules.py --self-test  the check's own cases
"""
import os
import re
import shutil
import sys
import tempfile

MOD = re.compile(r"^\s*mod ([a-z0-9_]+);\s*$", re.M)


def problems(crates):
    out = []
    for crate in sorted(os.listdir(crates)):
        tests = os.path.join(crates, crate, "tests")
        if os.path.isdir(tests):
            for d in sorted(os.listdir(tests)):
                if os.path.isfile(os.path.join(tests, d, "main.rs")):
                    out.append("%s: tests/%s/main.rs is cargo's own test layout, which autotests = false never "
                               "builds: make it tests/%s/mod.rs with `mod %s;` in tests/it.rs" % (crate, d, d, d))
        files = sorted(f[:-3] for f in os.listdir(tests) if f.endswith(".rs")) if os.path.isdir(tests) else []
        if not files:
            continue
        if "it" not in files:
            out.append("%s: tests/*.rs without tests/it.rs" % crate)
            continue
        manifest = open(os.path.join(crates, crate, "Cargo.toml")).read()
        if not re.search(r"(?m)^autotests = false$", manifest):
            out.append("%s: Cargo.toml lacks `autotests = false`, so each file is a binary again" % crate)
        declared = set(MOD.findall(open(os.path.join(tests, "it.rs")).read()))
        present = set(files) - {"it"}
        # A module directory (tests/<dir>/mod.rs) is declared like a file; common is one.
        present |= {d for d in os.listdir(tests) if os.path.isfile(os.path.join(tests, d, "mod.rs"))}
        for f in sorted(present - declared):
            out.append("%s: tests/%s.rs is not declared in tests/it.rs (`mod %s;`), so it never runs" % (crate, f, f))
        for f in sorted(declared - present):
            out.append("%s: tests/it.rs declares `mod %s;` but there is no such file" % (crate, f))
    return out


def self_test():
    def tree(files):
        root = tempfile.mkdtemp(prefix="check-test-modules-")
        for rel, text in files.items():
            path = os.path.join(root, rel)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            open(path, "w").write(text)
        return root

    ok_toml = '[package]\nautotests = false\nname = "a"\n'
    good = {"a/Cargo.toml": ok_toml, "a/tests/it.rs": "mod common;\nmod x;\n", "a/tests/x.rs": "",
            "a/tests/common/mod.rs": "", "b/Cargo.toml": '[package]\nname = "b"\n', "b/src/lib.rs": ""}
    cases = [
        ("every file declared, a crate without tests", good, 0),
        ("a new file not declared", {**good, "a/tests/y.rs": ""}, 1),
        ("a declared file gone", {**good, "a/tests/it.rs": "mod common;\nmod x;\nmod z;\n"}, 1),
        ("common not declared", {**good, "a/tests/it.rs": "mod x;\n"}, 1),
        ("no it.rs", {"c/Cargo.toml": ok_toml, "c/tests/x.rs": ""}, 1),
        ("autotests left on", {**good, "a/Cargo.toml": '[package]\nname = "a"\n'}, 1),
        ("a tests/<dir>/main.rs", {**good, "a/tests/multi/main.rs": ""}, 1),
        ("a tests/<dir>/mod.rs declared", {**good, "a/tests/it.rs": "mod common;\nmod multi;\nmod x;\n",
                                           "a/tests/multi/mod.rs": ""}, 0),
        ("a tests/<dir>/mod.rs not declared", {**good, "a/tests/multi/mod.rs": ""}, 1),
    ]
    failures = 0
    for name, files, want in cases:
        root = tree(files)
        try:
            got = problems(root)
        finally:
            shutil.rmtree(root)
        if len(got) != want:
            print("self-test FAILED: %s: want %d problems, got %s" % (name, want, got))
            failures += 1
    print("check-test-modules self-test: %d cases, %d failed" % (len(cases), failures))
    return 1 if failures else 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "crates")
    bad = problems(root)
    if bad:
        print("check-test-modules: test files that would not run:\n  " + "\n  ".join(bad))
        return 1
    print("check-test-modules: every integration-test file is declared in its crate's tests/it.rs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
