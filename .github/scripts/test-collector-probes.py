#!/usr/bin/env python3
"""The stack's collector's two probes, by effect (the Phase 7 repair, D-086): the free-space knob
it exports for vf-pg-disk-low, and its probe of dex's discovery URL.

The collector is `deploy/collector/collector.yaml` as it is, with one overlay: its metrics go to a
file instead of otel-lgtm, and the Postgres pipeline reads only `sql_query` (the filesystem
scraper needs the data volume). It runs on a throwaway network beside a scratch Postgres (as
`postgres`) and a stand-in dex (as `dex`): a second collector whose health_check answers 200 at
dex's discovery path. No port is published.

It checks:
- VOIDFORGE_PG_MIN_FREE_MB=1000 exports `voidforge.postgres.min_free` = 1000 MiB in bytes;
- `abc` and `0100` export no point at all, never a 0 (sql_query exports a NULL as 0, which
  would silently turn the rule off), while the other Postgres series keep coming, and the
  collector logs no error;
- `10'0` (a quote: D-086's named limit) exports no point, and the other series keep coming;
- dex answering is `httpcheck.status` 1 with `http.status_class=2xx`; dex paused is
  `httpcheck.error` with `reason=timeout`; dex gone is `reason=unreachable`;
- no probe point carries any attribute but `reason` and `http.status_class`, its resource is only
  `service.name=dex`, and neither dex's URL nor an error's text is exported;
- database sizes (D-087): with `voidforge_dev` and two `_sqlx_test_*` databases beside
  `voidforge`, `voidforge.postgres.database.size` names `voidforge` and `voidforge_dev`, the test
  databases as one `_sqlx_test_*` row equal to their sum, and no template.

  test-collector-probes.py              the check (exit 0 if it holds, 1 if not, 2 if it couldn't run)
  test-collector-probes.py --mutants    each planted break must fail the check (exit 0 if all do)

Needs Docker and the stack's pinned images (otel-lgtm for the collectors, Postgres's).
"""

import json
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
POSTGRES = re.search(r"image: (postgres:\S+)", COMPOSE).group(1)
COLLECTOR = "/otel-lgtm/otelcol-contrib/otelcol-contrib"
PASSWORD = "probe-test-password"
MIB = 1048576

OVERLAY = """
exporters:
  file/out:
    path: /out/out.json
    flush_interval: 1s
service:
  pipelines:
    metrics/postgres:
      receivers: [sql_query]
      exporters: [file/out]
    metrics/dex:
      exporters: [file/out]
    logs/dex_out:
      exporters: [file/out]
    logs/dex_dropped:
      exporters: [file/out]
"""

# A stand-in for dex: answers 200 at dex's discovery path, on dex's port.
FAKE_DEX = """
extensions:
  health_check:
    endpoint: 0.0.0.0:5556
    path: /dex/.well-known/openid-configuration
receivers:
  otlp:
    protocols:
      http:
        endpoint: 127.0.0.1:4318
exporters:
  debug: {}
service:
  extensions: [health_check]
  pipelines:
    traces:
      receivers: [otlp]
      exporters: [debug]
"""

# Text that must never be exported: dex's URL, and the probe's error texts.
NEVER = ["openid-configuration", "dex:5556", "deadline exceeded", "Client.Timeout",
         "no such host", "connection refused", "server misbehaving"]

MUTANTS = {
    # NULL on a bad value instead of no row: exported as 0, the rule silently off.
    "no WHERE ok": ("\n          WHERE ok", "", "knob"),
    # The probe's error text and URL kept.
    "keep every attribute": (
        '      - keep_keys(datapoint.attributes, ["reason", "http.status_class"])\n', "", "dex"),
    # A paused dex read as some other failure.
    "a timeout not classified": (
        'set(datapoint.attributes["reason"], "timeout") where',
        'set(datapoint.attributes["reason"], "timeout") where false and', "dex"),
    # D-084's two names: Tom's voidforge_dev off the board (the re-check's finding).
    "only voidforge and dex": ("WHERE NOT datistemplate GROUP BY 1",
                               "WHERE datname IN ('voidforge', 'dex') GROUP BY 1", "sizes"),
    # Each per-test database its own series.
    "test databases unfolded": ("THEN '_sqlx_test_*' ELSE datname END", "THEN datname ELSE datname END", "sizes"),
    # Not a mutant: dropping transform/dex_probe's keep_keys(resource.attributes, []) changes
    # nothing today, since http_check's resource is empty (seen: it passed). The line stays as a
    # guard against a resource processor added later; the resource check above would catch one.
}


def run(args, check=True, **kw):
    r = subprocess.run(args, check=False, capture_output=True, text=True, **kw)
    if check and r.returncode != 0:
        raise SystemExit("error: %s exited %d: %s" % (" ".join(args[:6]), r.returncode,
                                                     (r.stderr or r.stdout).strip()[-600:]))
    return r


def points(text):
    """Every metric point in the file exporter's output: (name, attributes, value, resource,
    time)."""
    out = []
    for line in text.splitlines():
        if not line.strip():
            continue
        for rm in json.loads(line).get("resourceMetrics", []):
            resource = {a["key"]: a["value"].get("stringValue")
                        for a in rm.get("resource", {}).get("attributes", [])}
            for sm in rm.get("scopeMetrics", []):
                for m in sm.get("metrics", []):
                    data = m.get("gauge") or m.get("sum") or {}
                    for p in data.get("dataPoints", []):
                        attrs = {a["key"]: a["value"].get("stringValue") for a in p.get("attributes", [])}
                        # OTLP's JSON leaves a zero value out.
                        value = p.get("asInt", p.get("asDouble", 0))
                        out.append((m["name"], attrs, float(value),
                                    resource, p.get("timeUnixNano")))
    return out


class Stack:
    """A scratch Postgres and a stand-in dex on a throwaway network; removed on exit."""

    def __init__(self):
        self.tag = uuid.uuid4().hex[:8]
        self.net = "vf-probes-" + self.tag
        self.pg = "vf-probes-pg-" + self.tag
        self.dex = "vf-probes-dex-" + self.tag
        self.work = pathlib.Path(tempfile.mkdtemp(prefix="probes-"))
        self.names = [self.pg, self.dex]

    def __enter__(self):
        run(["docker", "network", "create", self.net])
        run(["docker", "run", "-d", "--name", self.pg, "--network", self.net, "--network-alias",
             "postgres", "-e", "POSTGRES_USER=voidforge", "-e", "POSTGRES_PASSWORD=" + PASSWORD,
             "-e", "POSTGRES_DB=voidforge", POSTGRES])
        self.start_dex()
        deadline = time.time() + 90
        while time.time() < deadline:
            r = run(["docker", "exec", self.pg, "psql", "-h", "127.0.0.1", "-U", "voidforge", "-d",
                     "voidforge", "-tAc", "select 1"], check=False)
            if r.stdout.strip() == "1":
                return self
            time.sleep(1)
        raise SystemExit("error: the scratch Postgres never answered")

    def start_dex(self):
        (self.work / "dex.yaml").write_text(FAKE_DEX, encoding="utf-8")
        run(["docker", "run", "-d", "--name", self.dex, "--network", self.net, "--network-alias",
             "dex", "-v", "%s:/etc/fake-dex.yaml:ro" % (self.work / "dex.yaml"), "--entrypoint",
             COLLECTOR, LGTM, "--config=file:/etc/fake-dex.yaml"])

    def collector(self, config_text, knob):
        """Start the collector on config_text with the knob; returns (name, out file)."""
        name = "vf-probes-col-%s-%s" % (self.tag, uuid.uuid4().hex[:4])
        d = self.work / name
        (d / "out").mkdir(parents=True)
        (d / "out").chmod(0o777)
        (d / "collector.yaml").write_text(config_text, encoding="utf-8")
        (d / "overlay.yaml").write_text(OVERLAY, encoding="utf-8")
        self.names.append(name)
        run(["docker", "run", "-d", "--name", name, "--network", self.net,
             "-e", "VOIDFORGE_PG_PASSWORD=" + PASSWORD, "-e", "VOIDFORGE_PG_MIN_FREE_MB=" + knob,
             "-v", "%s:/etc/voidforge/collector.yaml:ro" % (d / "collector.yaml"),
             "-v", "%s:/etc/voidforge/overlay.yaml:ro" % (d / "overlay.yaml"),
             "-v", "%s:/out" % (d / "out"),
             "--entrypoint", COLLECTOR, LGTM,
             "--config=file:/etc/voidforge/collector.yaml",
             "--config=file:/etc/voidforge/overlay.yaml"])
        return name, d / "out" / "out.json"

    def __exit__(self, *_):
        run(["docker", "rm", "-fv"] + self.names, check=False)
        run(["docker", "network", "rm", self.net], check=False)
        run(["docker", "run", "--rm", "-v", "%s:/w" % self.work, "--entrypoint", "rm", POSTGRES,
             "-rf", "/w"], check=False)
        subprocess.run(["rm", "-rf", str(self.work)], check=False)


def read(path):
    """The output's complete lines: the file exporter may be mid-way through the last one."""
    text = path.read_text(encoding="utf-8") if path.exists() else ""
    return text[:text.rfind("\n") + 1]


def wait_for(path, pred, seconds):
    """Poll the output until pred(points) holds or the time runs out; the last points."""
    deadline = time.time() + seconds
    while True:
        ps = points(read(path))
        if pred(ps) or time.time() > deadline:
            return ps
        time.sleep(1)


def min_free(ps):
    return [v for n, _, v, _, _ in ps if n == "voidforge.postgres.min_free"]


def scrapes(ps):
    """The scrapes so far, by the connections query's time (each query has its own)."""
    return {t for n, _, _, _, t in ps if n == "voidforge.postgres.connections"}


def errors_logged(name):
    logs = run(["docker", "logs", name], check=False)
    return [l for l in (logs.stdout + logs.stderr).splitlines() if "\terror\t" in l]


def check_knob(stack, config, label):
    failures = []
    name, out = stack.collector(config, "1000")
    ps = wait_for(out, lambda ps: min_free(ps), 45)
    if min_free(ps) != [] and set(min_free(ps)) == {1000.0 * MIB}:
        pass
    else:
        failures.append("%s: knob 1000 exported min_free %s, want %d" % (label, min_free(ps)[:4], 1000 * MIB))
    run(["docker", "rm", "-f", name], check=False)
    for knob in ("abc", "0100", "10'0"):
        name, out = stack.collector(config, knob)
        # Three scrapes of the other Postgres series: the knob's own query has had its chances.
        ps = wait_for(out, lambda ps: len(scrapes(ps)) >= 3, 60)
        if len(scrapes(ps)) < 3:
            failures.append("%s: knob %r: the other Postgres series stopped (%d scrapes)"
                            % (label, knob, len(scrapes(ps))))
        if min_free(ps):
            failures.append("%s: knob %r exported min_free %s: an invalid value must export no "
                            "point, never a 0" % (label, knob, min_free(ps)[:4]))
        if knob != "10'0" and errors_logged(name):
            failures.append("%s: knob %r: the collector logged errors: %s"
                            % (label, knob, errors_logged(name)[:2]))
        run(["docker", "rm", "-f", name], check=False)
    return failures


def probe(ps):
    return [(n, a, v, r) for n, a, v, r, _ in ps if n.startswith("httpcheck.")]


def check_dex(stack, config, label):
    failures = []
    name, out = stack.collector(config, "1000")
    answered = lambda ps: any(n == "httpcheck.status" and a.get("http.status_class") == "2xx" and v == 1
                              for n, a, v, _ in probe(ps))
    if not answered(wait_for(out, answered, 45)):
        failures.append("%s: dex answering never exported httpcheck.status 1 (2xx)" % label)
    run(["docker", "pause", stack.dex])
    reason = lambda want: lambda ps: any(n == "httpcheck.error" and a.get("reason") == want and v == 1
                                         for n, a, v, _ in probe(ps))
    if not reason("timeout")(wait_for(out, reason("timeout"), 20)):
        failures.append("%s: dex paused never exported httpcheck.error reason=timeout" % label)
    run(["docker", "unpause", stack.dex])
    run(["docker", "rm", "-f", stack.dex])
    ps = wait_for(out, reason("unreachable"), 25)
    if not reason("unreachable")(ps):
        failures.append("%s: dex gone never exported httpcheck.error reason=unreachable (%s)"
                        % (label, sorted({a.get("reason") for n, a, _, _ in probe(ps) if n == "httpcheck.error"}, key=str)))
    time.sleep(3)
    ps = points(read(out))
    for n, a, _, r in probe(ps):
        if not set(a) <= {"reason", "http.status_class"}:
            failures.append("%s: a %s point carries %s" % (label, n, sorted(a)))
            break
    for n, a, _, r in probe(ps):
        if r != {"service.name": "dex"}:
            failures.append("%s: a %s point's resource is %s" % (label, n, r))
            break
    text = read(out)
    for never in NEVER:
        if never in text:
            failures.append("%s: %r was exported" % (label, never))
    run(["docker", "rm", "-f", name], check=False)
    stack.start_dex()  # for a later part
    return failures


def psql(stack, sql):
    return run(["docker", "exec", stack.pg, "psql", "-h", "127.0.0.1", "-U", "voidforge", "-d",
                "voidforge", "-tAc", sql]).stdout.strip()


def check_sizes(stack, config, label):
    failures = []
    for db in ("voidforge_dev", "_sqlx_test_probe_a", "_sqlx_test_probe_b"):
        psql(stack, 'CREATE DATABASE "%s"' % db)
    want_tests = int(psql(stack, "SELECT sum(pg_database_size(datname)) FROM pg_database "
                                 "WHERE datname LIKE '\\_sqlx\\_test\\_%'"))
    name, out = stack.collector(config, "1000")
    sizes = lambda ps: {a.get("database"): v for n, a, v, _, _ in ps if n == "voidforge.postgres.database.size"}
    got = sizes(wait_for(out, lambda ps: len(scrapes(ps)) >= 2 and sizes(ps), 45))
    for db in ("voidforge", "voidforge_dev", "_sqlx_test_*"):
        if db not in got:
            failures.append("%s: no database size for %s (got %s)" % (label, db, sorted(got, key=str)))
    unfolded = [d for d in got if d and d.startswith("_sqlx_test_") and d != "_sqlx_test_*"]
    if unfolded:
        failures.append("%s: per-test databases exported one by one: %s" % (label, unfolded))
    if "_sqlx_test_*" in got and abs(got["_sqlx_test_*"] - want_tests) > 64 * 1024:
        failures.append("%s: _sqlx_test_* is %d, want their sum %d" % (label, got["_sqlx_test_*"], want_tests))
    if {"template0", "template1"} & set(got):
        failures.append("%s: a template's size was exported" % label)
    run(["docker", "rm", "-f", name], check=False)
    for db in ("voidforge_dev", "_sqlx_test_probe_a", "_sqlx_test_probe_b"):
        psql(stack, 'DROP DATABASE "%s"' % db)
    return failures


def check(config, label, parts=("knob", "dex", "sizes")):
    with Stack() as stack:
        failures = []
        if "sizes" in parts:
            failures += check_sizes(stack, config, label)
        if "knob" in parts:
            failures += check_knob(stack, config, label)
        if "dex" in parts:
            failures += check_dex(stack, config, label)
        return failures


def main(argv):
    config = CONFIG.read_text(encoding="utf-8")
    if len(argv) == 1:
        failures = check(config, "the config")
        for f in failures:
            print("FAIL " + f)
        if failures:
            return 1
        print("ok: the knob exports 1000 MiB for 1000 and no point for abc, 0100 or 10'0 (the "
              "other series kept coming); dex answering, paused and gone read 2xx, timeout and "
              "unreachable, with no attribute but reason and the status class, and no URL or "
              "error text exported; database sizes name voidforge_dev, fold the per-test databases "
              "into their sum, and leave the templates out")
        return 0
    if argv[1:] == ["--mutants"]:
        bad = 0
        for name, (old, new, part) in MUTANTS.items():
            if config.count(old) != 1:
                print("FAIL mutant %r: its text is not in the config once" % name)
                bad += 1
                continue
            failures = check(config.replace(old, new), "mutant " + name, (part,))
            if failures:
                print("ok: mutant %r caught (%s)" % (name, failures[0][:200]))
            else:
                print("FAIL mutant %r passed the check" % name)
                bad += 1
        return 1 if bad else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
