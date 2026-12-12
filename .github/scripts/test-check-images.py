#!/usr/bin/env python3
"""Regression cases for check-images.py --built's container cleanup (Phase 5 gate, R2's D1), with no
Docker: the script's docker() adapter and its export reader are replaced by a recording stand-in.

  - a failed `docker create` (a name already in use, another run's container) removes nothing;
  - a created container is removed by the ID `docker create` returned, never by its name, once;
  - a failure after the create still removes it, and the failure goes on;
  - each name carries the PID and a random part, so two runs with the same PID don't share one.

Run by CI's lint job and just lint. Exit codes: 0 every case passed; 1 one failed.
"""
import contextlib
import importlib.util
import io
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("check_images", os.path.join(HERE, "check-images.py"))
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)

bad = []


def expect(condition, message):
    print(("pass: " if condition else "FAIL: ") + message)
    if not condition:
        bad.append(message)


class FakeDocker:
    """Answers the calls built() makes; records each one. create: 'ok' or 'conflict'."""

    def __init__(self, create="ok", labels=None):
        self.create = create
        self.labels = {"org.opencontainers.image.revision": "a" * 40,
                       "org.opencontainers.image.version": "main.1",
                       "org.opencontainers.image.source": ci.SOURCE} if labels is None else labels
        self.calls = []
        self.created = 0

    def __call__(self, *args):
        self.calls.append(list(args))
        ok = lambda out="": subprocess.CompletedProcess(list(args), 0, out, "")
        if args[0] == "image":
            image = args[2]
            info = {"Id": "sha256:fake", "Size": 1, "Config": {
                "User": ci.USER, "Entrypoint": [ci.IMAGES[image]], "Labels": self.labels}}
            return ok(json.dumps([info]))
        if args[0] == "create":
            if self.create == "conflict":
                return subprocess.CompletedProcess(list(args), 1, "", "Conflict. The container name "
                                                   "\"%s\" is already in use" % args[2])
            self.created += 1
            return ok("cafe%04d\n" % self.created)
        if args[0] == "cp":
            path = args[1].split(":", 1)[1]
            return subprocess.CompletedProcess(list(args), 1 if path in ci.ABSENT else 0, "", "")
        return ok()


def run(fake, export=lambda container: 1_000_000):
    """built() with the stand-ins; its own pass/FAIL lines are kept out of this test's output."""
    ci.failures.clear()
    ci.docker = fake
    ci.filesystem_bytes = export
    with contextlib.redirect_stdout(io.StringIO()):
        ci.built()


def calls(fake, verb):
    return [c for c in fake.calls if c[0] == verb]


# A failed create: the name is in use by another run's container. Nothing is removed.
fake = FakeDocker(create="conflict")
run(fake)
expect(len(calls(fake, "create")) == 2, "a failed create: both images tried (%d creates)" % len(calls(fake, "create")))
expect(calls(fake, "rm") == [], "a failed create: no rm at all, of the name or anything (%s)" % calls(fake, "rm"))
expect(sum("docker create" in f for f in ci.failures) == 2, "a failed create: each is a failed check")

# Normal cleanup: each created container is removed once, by the ID create returned.
fake = FakeDocker()
run(fake)
names = [c[2] for c in calls(fake, "create")]
expect(calls(fake, "rm") == [["rm", "--force", "cafe0001"], ["rm", "--force", "cafe0002"]],
       "normal cleanup: rm --force of each created ID, once (%s)" % calls(fake, "rm"))
expect(not any(n in c for c in calls(fake, "rm") for n in names), "normal cleanup: never by name")
expect(ci.failures == [], "normal cleanup: every check passed (%s)" % ci.failures)

# D-076: an image without the labels, or with a short or `unknown` revision, fails.
for labels, what in [({}, "no labels"), ({"org.opencontainers.image.revision": "a" * 12}, "a short revision"),
                     ({"org.opencontainers.image.revision": "unknown"}, "an unknown revision")]:
    run(FakeDocker(labels=labels))
    expect(any("revision label" in f for f in ci.failures), "%s fails the revision check" % what)

# A failure after the create: still removed by its ID, and the failure isn't swallowed.
fake = FakeDocker()


def export_fails(container):
    raise RuntimeError("docker export %s failed" % container)


try:
    run(fake, export=export_fails)
    raised = False
except RuntimeError:
    raised = True
expect(raised, "a failure after create: the error goes on")
expect(calls(fake, "rm") == [["rm", "--force", "cafe0001"]],
       "a failure after create: its container removed by ID (%s)" % calls(fake, "rm"))

# The names: the PID and a random part, so a second run with the same PID gets another name.
fake2 = FakeDocker()
run(fake2)
again = [c[2] for c in calls(fake2, "create")]
pid = str(os.getpid())
expect(all(n.startswith("voidforge-check-images-%s-" % pid) for n in names + again), "names carry the PID")
expect(len(set(names + again)) == 4, "names differ between two runs with one PID (%s)" % (names + again))

if bad:
    print("error: %d check-images cleanup case(s) failed" % len(bad), file=sys.stderr)
    sys.exit(1)
print("ok: every check-images cleanup case passed")
