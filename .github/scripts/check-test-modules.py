#!/usr/bin/env python3
"""Every integration-test file is built: in its crate's one test binary or as one of its own (D-101).

Each crate's integration tests are one binary, tests/it.rs, which declares each file as a module
(`autotests = false`). A file holding process-wide state (a global subscriber, the metrics
recorder, a log sink) is a binary of its own instead, a [[test]] named after it, so that plain
`cargo test` still passes (RULING-74-3). cargo no longer finds a test file by itself, so a file in
neither place would never build or run, and nothing would say so. This reads the test targets
from `cargo metadata` (R1-2) and fails when a crate with tests/*.rs:
- has no test target "it" at tests/it.rs (removed or repointed);
- has another test target that isn't tests/<its name>.rs;
- has a tests/*.rs that is neither declared in it.rs (`mod <file>;`) nor a target of its own, or
  is both (autotests turned back on makes every file a target, so it shows as this);
- declares in it.rs a module with no file (tests/<m>.rs or tests/<m>/mod.rs);
- has a tests/<dir>/main.rs: cargo's multi-file layout, which autotests = false never builds
  (QA's LOW-1). Make it tests/<dir>/mod.rs, declared in it.rs.
A `mod` behind a `cfg` that is never true passes (QA's N-1).

    check-test-modules.py              check the workspace (runs cargo metadata)
    check-test-modules.py --self-test  the check's own cases
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

MOD = re.compile(r"^\s*mod ([a-z0-9_]+);\s*$", re.M)


def problems(crates):
    """crates: {crate dir: {test target name: path relative to the crate}}."""
    out = []
    for crate, targets in sorted(crates.items()):
        name = os.path.basename(crate)
        tests = os.path.join(crate, "tests")
        if not os.path.isdir(tests):
            continue
        entries = sorted(os.listdir(tests))
        files = {f[:-3] for f in entries if f.endswith(".rs")}
        dirs = {d for d in entries if os.path.isfile(os.path.join(tests, d, "mod.rs"))}
        for d in entries:
            if os.path.isfile(os.path.join(tests, d, "main.rs")):
                out.append("%s: tests/%s/main.rs is cargo's own test layout, which autotests = false never "
                           "builds: make it tests/%s/mod.rs with `mod %s;` in tests/it.rs" % (name, d, d, d))
        if not files:
            continue
        if targets.get("it") != "tests/it.rs":
            out.append("%s: no test target \"it\" at tests/it.rs (%s), so its tests never build"
                       % (name, "it is at %s" % targets["it"] if "it" in targets else "none"))
        own = {t for t in targets if t != "it"}
        for t in sorted(own):
            if targets[t] != "tests/%s.rs" % t:
                out.append("%s: test target %s is at %s, not tests/%s.rs" % (name, t, targets[t], t))
        declared = set(MOD.findall(open(os.path.join(tests, "it.rs")).read())) if "it" in files else set()
        for f in sorted(files - {"it"}):
            if f in declared and f in own:
                out.append("%s: tests/%s.rs is both in tests/it.rs and a binary of its own (autotests on?)"
                           % (name, f))
            elif f not in declared and f not in own:
                out.append("%s: tests/%s.rs is neither in tests/it.rs (`mod %s;`) nor a [[test]] of its own, "
                           "so it never runs" % (name, f, f))
        for m in sorted(declared - files - dirs):
            out.append("%s: tests/it.rs declares `mod %s;` but there is no such file" % (name, m))
        for d in sorted(dirs - declared):
            out.append("%s: tests/%s/mod.rs is not declared in tests/it.rs, so it never runs" % (name, d))
    return out


def from_metadata(root):
    meta = json.loads(subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
                                     cwd=root, check=True, stdout=subprocess.PIPE).stdout)
    crates = {}
    for pkg in meta["packages"]:
        crate = os.path.dirname(pkg["manifest_path"])
        crates[crate] = {t["name"]: os.path.relpath(t["src_path"], crate)
                         for t in pkg["targets"] if t["kind"] == ["test"]}
    return crates


def self_test():
    def check(files, targets):
        root = tempfile.mkdtemp(prefix="check-test-modules-")
        try:
            for rel, text in files.items():
                path = os.path.join(root, rel)
                os.makedirs(os.path.dirname(path), exist_ok=True)
                open(path, "w").write(text)
            return problems({os.path.join(root, c): t for c, t in targets.items()})
        finally:
            shutil.rmtree(root)

    good = {"a/tests/it.rs": "mod common;\nmod x;\n", "a/tests/x.rs": "", "a/tests/common/mod.rs": "",
            "a/tests/solo.rs": "", "b/src/lib.rs": ""}
    tg = {"a": {"it": "tests/it.rs", "solo": "tests/solo.rs"}, "b": {}}
    cases = [
        ("every file declared or its own; a crate without tests", good, tg, 0),
        ("a new file in neither", {**good, "a/tests/y.rs": ""}, tg, 1),
        ("a declared file gone", {**good, "a/tests/it.rs": "mod common;\nmod x;\nmod z;\n"}, tg, 1),
        ("common not declared", {**good, "a/tests/it.rs": "mod x;\n"}, tg, 1),
        ("the it target removed (R1-2)", good, {**tg, "a": {"solo": "tests/solo.rs"}}, 1),
        ("the it target repointed (R1-2)", good, {**tg, "a": {"it": "tests/x.rs", "solo": "tests/solo.rs"}}, 1),
        ("an own target repointed", good, {**tg, "a": {"it": "tests/it.rs", "solo": "tests/x.rs"}}, 1),
        ("autotests on: every file a target",
         good, {**tg, "a": {"it": "tests/it.rs", "x": "tests/x.rs", "solo": "tests/solo.rs"}}, 1),
        ("a tests/<dir>/main.rs", {**good, "a/tests/multi/main.rs": ""}, tg, 1),
        ("a tests/<dir>/mod.rs declared", {**good, "a/tests/it.rs": "mod common;\nmod multi;\nmod x;\n",
                                           "a/tests/multi/mod.rs": ""}, tg, 0),
        ("a tests/<dir>/mod.rs not declared (R1-2)", {**good, "a/tests/multi/mod.rs": ""}, tg, 1),
    ]
    failures = 0
    for name, files, targets, want in cases:
        got = check(files, targets)
        if len(got) != want:
            print("self-test FAILED: %s: want %d problems, got %s" % (name, want, got))
            failures += 1
    print("check-test-modules self-test: %d cases, %d failed" % (len(cases), failures))
    return 1 if failures else 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
    bad = problems(from_metadata(root))
    if bad:
        print("check-test-modules: test files that would not run:\n  " + "\n  ".join(bad))
        return 1
    print("check-test-modules: every integration-test file is in its crate's tests/it.rs or a binary of its own")
    return 0


if __name__ == "__main__":
    sys.exit(main())
