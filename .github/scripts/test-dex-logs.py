#!/usr/bin/env python3
"""dex's log path, by effect (P7.6d, D-084): fixture lines through Docker's fluentd log driver into
the stack's collector with its real config, and the records that come out.

The collector is `deploy/collector/collector.yaml` as it is, with one overlay: its exporters
write to a file instead of otel-lgtm. The lines go through the same transport as dex's: a
container with the fluentd log driver, tag dex, async and non-blocking, sending to the
collector's fluent_forward receiver (on its bridge address: no published port).

It checks:
- exactly the expected records are shipped: body = an allow-listed message, `error.type` = its
  class, severity ERROR, resource `service.name=dex`, and no other attribute;
- no canary (an email, a username, a password, a URL, planted in fields, `err=` text, unlisted
  messages, INFO lines, malformed and partial lines) appears anywhere in what was exported;
- each dropped record becomes the one fixed line "a dex record was not shipped" with its reason
  only, and the count by reason is the expected one;
- dex starts and runs with the collector down (the ruling's condition 1): a container with dex's
  own logging options from deploy/compose.yaml, and no collector at its address, starts, logs
  and exits 0, and a 20 MB burst of lines (five times the driver's buffer) finishes within 20 s;
  the collector started while it runs then receives its later lines. Without
  `fluentd-async` (a mutant) the container can't start at all.

The emitter's log options are dex's own, read from `docker compose config`, with only the
address changed to the test collector's.

  test-dex-logs.py              the check (exit 0 if it holds, 1 if not, 2 if it couldn't run)
  test-dex-logs.py --mutants    each planted break must fail the check (exit 0 if all do)

Needs Docker and the stack's pinned images (otel-lgtm for the collector, Postgres's for the
emitter's shell).
"""

import ipaddress
import json
import random
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[2]
CONFIG = ROOT / "deploy/collector/collector.yaml"
COMPOSE = (ROOT / "deploy/compose.yaml").read_text(encoding="utf-8")
LGTM = re.search(r"image: (grafana/otel-lgtm:\S+)", COMPOSE).group(1)
SHELL = re.search(r"image: (postgres:\S+)", COMPOSE).group(1)
COLLECTOR = "/otel-lgtm/otelcol-contrib/otelcol-contrib"

CANARIES = [
    "canary-7f3a@example.test",
    "canary_user_7f3a",
    "Canary-Secret-7f3a",
    "canary-7f3a.test",
]
T = "time=2026-12-16T08:03:07.744Z"

# (line, what the collector must do with it): a (message, class) pair if shipped, else the reason.
CASES = [
    (T + ' level=ERROR msg="failed to create password" err="pq: the database system is shutting down (08006)" email=canary-7f3a@example.test',
     ("failed to create password", "storage_connection")),
    (T + ' level=ERROR msg="failed to login user" user=canary_user_7f3a err="invalid password for canary_user_7f3a: Canary-Secret-7f3a"',
     ("failed to login user", "unclassified")),
    (T + ' level=ERROR msg="failed to create password" err="pq: duplicate key value violates unique constraint \\"password_pkey\\" DETAIL: Key (email)=(canary-7f3a@example.test) already exists. (23505)"',
     ("failed to create password", "storage_other")),
    (T + ' level=ERROR msg="failed to get auth request" err="dial tcp 10.0.0.1:5432: connect: connection refused" err="canary_user_7f3a"',
     ("failed to get auth request", "storage_unreachable")),
    (T + ' level=ERROR msg="failed to get auth request" err="context deadline exceeded" connector=http://canary-7f3a.test/x',
     ("failed to get auth request", "timeout")),
    (T + ' level=ERROR msg="failed to create password" err="pq: database \\"canary_user_7f3a\\" does not exist (3D000)"',
     ("failed to create password", "storage_missing_database")),
    (T + ' level=ERROR msg="failed to create password" err="pq: password authentication failed for user \\"canary_user_7f3a\\" (28P01)"',
     ("failed to create password", "storage_auth")),
    (T + ' level=ERROR msg="failed to create password" err="pq: sorry, too many clients already (53300)"',
     ("failed to create password", "storage_resources")),
    (T + ' level=ERROR msg="failed to create password" err="pq: terminating connection due to administrator command (57P01)"',
     ("failed to create password", "storage_shutdown")),
    (T + ' level=ERROR msg="failed to login user" err="ünïcödé canary_user_7f3a ✓"',
     ("failed to login user", "unclassified")),
    (T + ' level=ERROR msg="failed to login user" err.cause=canary_user_7f3a',
     ("failed to login user", "none")),
    (T + ' level=ERROR msg="webauthn: signature counter regression, possible cloned authenticator — rejecting" user=canary_user_7f3a',
     ("webauthn: signature counter regression, possible cloned authenticator — rejecting", "none")),
    (T + " level=ERROR msg=\"invalid 'state' parameter provided\" state=Canary-Secret-7f3a",
     ("invalid 'state' parameter provided", "none")),
    # QA's F1: an `err=` someone typed into a field is never the error.
    (T + ' level=ERROR msg="failed login attempt: Invalid credentials." user="a err=pq:(53300)"',
     ("failed login attempt: Invalid credentials.", "none")),
    (T + ' level=ERROR msg="failed to create password" user="b err=pq:(28P01)" err="pq: the database system is shutting down (08006)"',
     ("failed to create password", "storage_connection")),
    (T + ' level=ERROR msg="failed login attempt: Invalid credentials." user="x\\" err=pq:(53300)"',
     ("failed login attempt: Invalid credentials.", "none")),
    # Not shipped.
    (T + ' level=ERROR msg="user canary_user_7f3a not found" err="canary-7f3a@example.test"', "unlisted"),
    (T + ' level=ERROR msg="failed to login user canary_user_7f3a"', "unlisted"),
    (T + " level=ERROR msg=failed", "unlisted"),
    (T + ' level=ERROR msg="Failed To Login User" user=canary_user_7f3a', "unlisted"),
    (T + ' level=INFO msg="login successful" connector_id=local username=canary_user_7f3a email=canary-7f3a@example.test', "level"),
    (T + ' level=WARN msg="failed to login user" user=canary_user_7f3a', "level"),
    (T + ' level=DEBUG msg="failed to login user" user=canary_user_7f3a', "level"),
    (T + ' level=error msg="failed to login user" user=canary_user_7f3a', "unparsed"),
    (T + ' level=ERROR  msg="failed to login user" user=canary_user_7f3a', "unparsed"),
    ('level=ERROR msg="failed to login user" user=canary_user_7f3a', "unparsed"),
    ("failed to initialize storage: pq: password authentication failed for user \"canary_user_7f3a\" (28P01)", "unparsed"),
    ("panic: canary-7f3a@example.test Canary-Secret-7f3a", "unparsed"),
    ('{"level":"ERROR","msg":"failed to login user","user":"canary_user_7f3a"}', "unparsed"),
    ("    at canary-7f3a@example.test", "unparsed"),
]
# Docker splits a line over 16 KiB into partial records: the first parses (a listed message, its
# `err` cut short), the rest are unparsed.
LONG = (T + ' level=ERROR msg="failed to login user" err="' + "x" * 20000 + ' canary_user_7f3a canary-7f3a@example.test"',
        ("failed to login user", "unclassified"), 1)

OVERLAY = """
exporters:
  file/out:
    path: /out/out.json
    flush_interval: 1s
service:
  pipelines:
    metrics/postgres:
      receivers: [host_metrics/pgdata]
      exporters: [file/out]
    logs/dex_out:
      exporters: [file/out]
    logs/dex_dropped:
      exporters: [file/out]
"""

MUTANTS = {
    # Ships every record, listed or not.
    "route everything": (
        'condition: log.attributes["vf.msg"] != nil',
        'condition: log.attributes["reason"] != nil',
    ),
    # Ships dex's raw line instead of the listed message.
    "keep the raw body": ('      - set(log.body, log.attributes["vf.msg"])\n', ""),
    # Ships `err=` text as the class.
    "the class is the err text": (
        'set(log.attributes["vf.class"], "unclassified") where',
        'set(log.attributes["vf.class"], log.cache["err"]) where',
    ),
    # Keeps the receiver's and the parse's attributes.
    "keep every attribute": ('      - keep_keys(log.attributes, ["error.type"])\n', ""),
    # The error found anywhere in the record, a typed field's value included (QA's F1).
    "err anywhere": ('"^(?:[^\\\\s=]+=(?:\\"(?:[^\\"\\\\\\\\]|\\\\\\\\.)*\\"|[^\\\\s\\"]\\\\S*) )*?err=', '"(?:^| )err='),
    # QA's own pattern: an unquoted value may start with a quote, so `user="a err=…"` splits.
    "a quoted value read as unquoted": ('|[^\\\\s\\"]\\\\S*) )*?err=', '|\\\\S+) )*?err='),
    # A listed message at any level.
    "any level": ('where log.cache[\\"level\\"] == \\"ERROR\\" and log.cache[\\"msg\\"]', 'where log.cache[\\"msg\\"]'),
}


def dex_log_opts(compose_text, address):
    """dex's logging driver and options from the compose file, the address replaced."""
    with tempfile.TemporaryDirectory() as d:
        path = pathlib.Path(d) / "compose.yaml"
        path.write_text(compose_text, encoding="utf-8")
        # Relative build contexts and mounts resolve against the real deploy/ dir.
        out = run(["docker", "compose", "-f", str(path), "--project-directory", str(ROOT / "deploy"),
                   "config", "--format", "json"]).stdout
    logging = json.loads(out)["services"]["dex"]["logging"]
    if logging.get("driver") != "fluentd":
        raise SystemExit("error: dex's logging driver is %r, not fluentd" % logging.get("driver"))
    opts = dict(logging.get("options") or {})
    opts["fluentd-address"] = address
    args = ["--log-driver", "fluentd"]
    for k, v in sorted(opts.items()):
        args += ["--log-opt", "%s=%s" % (k, v)]
    return args


def run(args, check=True, **kw):
    r = subprocess.run(args, check=False, capture_output=True, text=True, **kw)
    if check and r.returncode != 0:
        raise SystemExit("error: %s exited %d: %s" % (" ".join(args[:6]), r.returncode,
                                                     (r.stderr or r.stdout).strip()[-600:]))
    return r


def network_with_subnet(name):
    """A network whose subnet we set: `--ip` needs one on Docker engines before 29 (CI's).
    Tries a few rarely used private /24s until one doesn't overlap the host's."""
    last = ""
    for third in random.sample(range(16, 240), 12):
        subnet = "10.217.%d.0/24" % third
        r = run(["docker", "network", "create", "--subnet", subnet, name], check=False)
        if r.returncode == 0:
            return subnet
        last = (r.stderr or r.stdout).strip()
        if "overlap" not in last:
            break  # not a taken subnet: no point trying another (QA's nit)
    raise SystemExit("error: couldn't create the test network: %s" % last[-400:])


def expected():
    shipped, dropped = [], {}
    for line, want in CASES:
        if isinstance(want, tuple):
            shipped.append(want)
        else:
            dropped[want] = dropped.get(want, 0) + 1
    shipped.append(LONG[1])
    dropped["unparsed"] = dropped.get("unparsed", 0) + LONG[2]
    return sorted(shipped), dropped


DROPPED = "a dex record was not shipped"


def records(text):
    """Every exported log record: (shipped records, dropped counts by reason, the rest)."""
    shipped, counts, odd = [], {}, []
    for line in text.splitlines():
        if not line.strip():
            continue
        doc = json.loads(line)
        for rl in doc.get("resourceLogs", []):
            resource = {a["key"]: a["value"] for a in rl["resource"].get("attributes", [])}
            for sl in rl["scopeLogs"]:
                for r in sl["logRecords"]:
                    if r.get("body", {}).get("stringValue") == DROPPED:
                        attrs = {a["key"]: a["value"].get("stringValue") for a in r.get("attributes", [])}
                        if set(attrs) != {"reason"} or \
                                {k: v.get("stringValue") for k, v in resource.items()} != {"service.name": "dex"}:
                            odd.append("a dropped line with %s, resource %s" % (sorted(attrs), resource))
                        counts[attrs.get("reason")] = counts.get(attrs.get("reason"), 0) + 1
                    else:
                        shipped.append((resource, r))
    return shipped, counts, odd


def check(config_text, label, compose_text=COMPOSE):
    """Run the collector on config_text, push the cases, return a list of failures."""
    tag = uuid.uuid4().hex[:8]
    col, emit = "vf-dexlogs-col-" + tag, "vf-dexlogs-emit-" + tag
    work = pathlib.Path(tempfile.mkdtemp(prefix="dexlogs-"))
    (work / "out").mkdir()
    (work / "out").chmod(0o777)
    (work / "collector.yaml").write_text(config_text, encoding="utf-8")
    (work / "overlay.yaml").write_text(OVERLAY, encoding="utf-8")
    lines = [c[0] for c in CASES] + [LONG[0]]
    (work / "lines.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    failures = []
    try:
        run(["docker", "run", "-d", "--name", col, "-e", "VOIDFORGE_PG_PASSWORD=unused",
             "-v", "%s:/etc/voidforge/collector.yaml:ro" % (work / "collector.yaml"),
             "-v", "%s:/etc/voidforge/overlay.yaml:ro" % (work / "overlay.yaml"),
             "-v", "%s:/out" % (work / "out"),
             "--entrypoint", COLLECTOR, LGTM,
             "--config=file:/etc/voidforge/collector.yaml", "--config=file:/etc/voidforge/overlay.yaml"])
        ip = ""
        deadline = time.time() + 60
        while time.time() < deadline:
            state = run(["docker", "inspect", "-f", "{{.State.Running}} {{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", col]).stdout.split()
            logs = run(["docker", "logs", col], check=False)
            if state and state[0] == "true" and len(state) > 1 and "Everything is ready" in logs.stderr + logs.stdout:
                ip = state[1]
                break
            if state and state[0] != "true":
                return ["%s: the collector exited: %s" % (label, (logs.stderr + logs.stdout)[-2000:])]
            time.sleep(0.5)
        if not ip:
            return ["%s: the collector never became ready" % label]
        run(["docker", "run", "--rm", "--name", emit] + dex_log_opts(compose_text, "%s:24224" % ip) +
            ["-v", "%s:/lines.txt:ro" % (work / "lines.txt"),
             "--entrypoint", "cat", SHELL, "/lines.txt"])
        want_shipped, want_dropped = expected()
        want_total = len(want_shipped)
        text = ""
        deadline = time.time() + 60
        while time.time() < deadline:
            time.sleep(2)
            text = (work / "out" / "out.json").read_text(encoding="utf-8") if (work / "out" / "out.json").exists() else ""
            shipped, counts, _ = records(text)
            if len(shipped) >= want_total and sum(counts.values()) >= sum(want_dropped.values()):
                time.sleep(3)
                text = (work / "out" / "out.json").read_text(encoding="utf-8")
                break
        shipped, counts, odd = records(text)
        failures += ["%s: %s" % (label, o) for o in odd]
        got = []
        for resource, r in shipped:
            attrs = {a["key"]: a["value"].get("stringValue") for a in r.get("attributes", [])}
            body = r.get("body", {}).get("stringValue")
            got.append((body, attrs.get("error.type")))
            if set(attrs) != {"error.type"}:
                failures.append("%s: a shipped record has attributes %s" % (label, sorted(attrs)))
            if r.get("severityText") != "ERROR":
                failures.append("%s: a shipped record has severity %r" % (label, r.get("severityText")))
            if {k: v.get("stringValue") for k, v in resource.items()} != {"service.name": "dex"}:
                failures.append("%s: a shipped record's resource is %s" % (label, resource))
        if sorted(got, key=repr) != sorted(want_shipped, key=repr):
            failures.append("%s: shipped %s, want %s" % (label, sorted(got, key=repr), want_shipped))
        if counts != want_dropped:
            failures.append("%s: dropped %s, want %s" % (label, counts, want_dropped))
        for canary in CANARIES:
            if canary in text:
                failures.append("%s: %s was exported" % (label, canary))
        return failures
    finally:
        run(["docker", "rm", "-fv", col, emit], check=False)
        run(["docker", "run", "--rm", "-v", "%s:/w" % work, "--entrypoint", "rm", SHELL, "-rf", "/w/out"], check=False)
        subprocess.run(["rm", "-rf", str(work)], check=False)


BURST_BOUND_S = 20
LISTED = T + ' level=ERROR msg="failed to login user" err="pq: the database system is shutting down (57P03)"'


def collector_down(config_text, label, compose_text=COMPOSE):
    """Condition 1: dex's log options with no collector, then the collector arriving mid-run."""
    tag = uuid.uuid4().hex[:8]
    net, col, emit = "vf-dexlogs-net-" + tag, "vf-dexlogs-col-" + tag, "vf-dexlogs-emit-" + tag
    work = pathlib.Path(tempfile.mkdtemp(prefix="dexlogs-"))
    (work / "out").mkdir()
    (work / "out").chmod(0o777)
    (work / "collector.yaml").write_text(config_text, encoding="utf-8")
    (work / "overlay.yaml").write_text(OVERLAY, encoding="utf-8")
    failures = []
    try:
        subnet = network_with_subnet(net)
        ip = str(list(ipaddress.ip_network(subnet).hosts())[-2])  # unused until the collector takes it
        opts = dex_log_opts(compose_text, "%s:24224" % ip)
        script = 'i=0; while [ $i -lt 40 ]; do echo \'%s\'; i=$((i+1)); sleep 0.5; done' % LISTED
        r = run(["docker", "run", "-d", "--name", emit] + opts + ["--entrypoint", "sh", SHELL, "-c", script],
                check=False)
        if r.returncode != 0:
            return ["%s: with the collector down, the container didn't start: %s" % (label, r.stderr.strip()[-300:])]
        time.sleep(4)
        if run(["docker", "inspect", "-f", "{{.State.Running}}", emit]).stdout.strip() != "true":
            return ["%s: with the collector down, the container isn't running after 4 s" % label]
        # Never blocked on its log: 20 MB of lines, five times the driver's buffer, with nothing
        # to send them to, written in well under the bound.
        started = time.time()
        burst = run(["docker", "run", "--rm", "--name", emit + "-burst"] + opts +
                    ["--entrypoint", "sh", SHELL, "-c",
                     'head -c 20000000 /dev/zero | tr "\\0" x | fold -w 1000 && echo done >&2'],
                    check=False, timeout=120)
        took = time.time() - started
        if burst.returncode != 0 or "done" not in burst.stderr or took > BURST_BOUND_S:
            failures.append("%s: a 20 MB burst with the collector down: exit %s in %.1f s (bound %d s)"
                            % (label, burst.returncode, took, BURST_BOUND_S))
        run(["docker", "run", "-d", "--name", col, "--network", net, "--ip", ip,
             "-e", "VOIDFORGE_PG_PASSWORD=unused",
             "-v", "%s:/etc/voidforge/collector.yaml:ro" % (work / "collector.yaml"),
             "-v", "%s:/etc/voidforge/overlay.yaml:ro" % (work / "overlay.yaml"),
             "-v", "%s:/out" % (work / "out"),
             "--entrypoint", COLLECTOR, LGTM,
             "--config=file:/etc/voidforge/collector.yaml", "--config=file:/etc/voidforge/overlay.yaml"])
        code = run(["docker", "wait", emit], timeout=120).stdout.strip()
        if code != "0":
            failures.append("%s: the container exited %s with the collector down at its start" % (label, code))
        shipped = []
        deadline = time.time() + 60
        while time.time() < deadline and not shipped:
            time.sleep(2)
            out = work / "out" / "out.json"
            shipped = records(out.read_text(encoding="utf-8"))[0] if out.exists() else []
        if not shipped:
            failures.append("%s: the collector came back, but none of the container's later lines arrived" % label)
        return failures
    finally:
        run(["docker", "rm", "-fv", col, emit, emit + "-burst"], check=False)
        run(["docker", "network", "rm", net], check=False)
        run(["docker", "run", "--rm", "-v", "%s:/w" % work, "--entrypoint", "rm", SHELL, "-rf", "/w/out"], check=False)
        subprocess.run(["rm", "-rf", str(work)], check=False)


# Planted breaks in deploy/compose.yaml's dex logging: (old, new).
COMPOSE_MUTANTS = {
    "dex's driver not async": ('        fluentd-async: "true"\n', ""),
}


def main(argv):
    config = CONFIG.read_text(encoding="utf-8")
    if len(argv) == 1:
        failures = check(config, "the config") + collector_down(config, "the collector down")
        for f in failures:
            print("FAIL " + f)
        if failures:
            return 1
        shipped, dropped = expected()
        print("ok: %d records shipped as listed, %s dropped and counted, no canary exported; "
              "with the collector down, the container started and ran, and its later lines "
              "arrived once the collector came back" % (len(shipped), dropped))
        return 0
    if argv[1:] == ["--mutants"]:
        bad = 0
        for name, (old, new) in MUTANTS.items():
            if config.count(old) < 1:
                print("FAIL mutant %r: its text is not in the config" % name)
                bad += 1
                continue
            failures = check(config.replace(old, new), "mutant " + name)
            if failures:
                print("ok: mutant %r caught (%s)" % (name, failures[0][:160]))
            else:
                print("FAIL mutant %r passed the check" % name)
                bad += 1
        for name, (old, new) in COMPOSE_MUTANTS.items():
            if COMPOSE.count(old) != 1:
                print("FAIL compose mutant %r: its text is not in deploy/compose.yaml once" % name)
                bad += 1
                continue
            failures = collector_down(config, "compose mutant " + name, COMPOSE.replace(old, new))
            if failures:
                print("ok: compose mutant %r caught (%s)" % (name, failures[0][:160]))
            else:
                print("FAIL compose mutant %r passed the check" % name)
                bad += 1
        return 1 if bad else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
