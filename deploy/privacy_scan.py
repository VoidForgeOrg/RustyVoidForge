#!/usr/bin/env python3
"""The privacy scan (P7.4, D-079): no secret or personal data in a run's logs.

It reads two places:
- stderr files (serve, web, bots): `--files PATH ...`, and `--stderr SERVICE=PATH`, which is
  scanned and also sets the floor for that service's Loki count (see below);
- Loki, through Grafana's datasource proxy, for a window: every `service_name`, dex's included
  (P7.6d, D-084: dex's lines reach Loki only through the collector's allow-list).

It flags:
- any email address (`@example.test` and `@voidforge.test` included);
- a JWT (`eyJ…`), `Bearer `, `invite=`;
- a URL with a password in it (`://name:secret@`);
- ` at line N`, Postgres's position suffix (D4: the checked error never carries it);
- every `--known` value, literally: the run's invite, passwords, usernames, dex subjects, the
  web's client secret, the database password.

Two bars keep it honest:
- **A truncated read is never clean.** Loki is paged by time, under the page limit, until a page
  comes back short, and each `--stderr` file's tracing lines must be matched by at least as many
  of its service's Loki lines within the file's own first and last timestamps (1 s of slack), so
  an earlier run's lines in the window can't cover a shortfall (lines printed with no subscriber
  never reach Loki). Short of that, there's no verdict; and a `--stderr` file with no tracing
  lines at all sets no floor, so it is no verdict too.
- **The positive control goes through the same path.** Before reading Loki, the scan posts one
  OTLP/HTTP log record to the collector, as voidforge-server, holding a canary email, a JWT-shaped
  token and the invite under a run-unique marker. The Loki read must return it with each of those
  flagged, or there's no verdict. The control's own hits aren't findings.
- **dex's control goes through dex's path** (`--dex-fluent HOST:PORT`, P7.6d). A short-lived
  container with Docker's fluentd log driver, tag dex, prints one allow-listed dex ERROR line
  whose error text and fields carry a canary email and username. It must come back from Loki as
  dex's sanitised record (the message, `error.type=storage_shutdown`), or there's no verdict: an
  empty dex stream is never clean. A canary that comes back with it is a finding.

Exit: 0 clean; 1 findings (each printed with where it was, the matched value masked); 2 usage;
3 no verdict (a truncated read, or the control not found).

Usage:
  privacy_scan.py [--files PATH ...] [--stderr SERVICE=PATH ...] [--known VALUE ...]
                  [--loki] [--grafana URL] [--otlp URL] [--minutes N] [--page N]
                  [--dex-fluent HOST:PORT]
  privacy_scan.py --self-test
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys
import time
import urllib.parse
import urllib.request
import uuid

GRAFANA = "http://127.0.0.1:3000"
OTLP = "http://127.0.0.1:4318"
SERVE = "voidforge-server"
QUERY = '{service_name=~".+"}'
DEX = "dex"
# dex's control: an allow-listed message (deploy/collector/dex-errors.txt) rare in a real run, and
# an error whose SQLSTATE maps to storage_shutdown.
DEX_CONTROL_MESSAGE = "webauthn: signature counter regression, possible cloned authenticator — rejecting"
DEX_CONTROL_CLASS = "storage_shutdown"
CONTROL_WAIT_S = 60

PATTERNS = [
    ("an email address", re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+")),
    ("a JWT", re.compile(r"eyJ[A-Za-z0-9_-]{6,}")),
    ("a bearer token", re.compile(r"Bearer ")),
    ("an invite parameter", re.compile(r"invite=")),
    ("a password in a URL", re.compile(r"://[^/\s:@\"']+:[^/\s@\"']+@")),
    ("Postgres's position suffix", re.compile(r" at line \d+")),
]
TRACING_LINE = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(\.\d+)?Z\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s")
# A stderr file's span is widened by this much on each side: fmt and OTLP stamp the same event
# a little apart.
SPAN_SLACK_NS = 10**9
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def mask(value):
    return value if len(value) <= 4 else value[:2] + "…" + value[-2:]


def hits(text, known):
    """Each (what, value) found in `text`."""
    found = []
    for what, pattern in PATTERNS:
        for m in pattern.finditer(text):
            found.append((what, m.group(0)))
    for value in known:
        if value and value in text:
            found.append(("a known value", value))
    return found


# --- stderr files ---

def line_ns(m):
    """A tracing line's timestamp, in Unix nanoseconds."""
    import calendar
    seconds = calendar.timegm(time.strptime(m.group(1), "%Y-%m-%dT%H:%M:%S"))
    fraction = (m.group(2) or ".")[1:].ljust(9, "0")[:9]
    return seconds * 10**9 + int(fraction)


def scan_file(path, known):
    """(findings, the floor: its tracing lines' count, first and last timestamps)."""
    findings, tracing_lines, first, last = [], 0, None, None
    with open(path, encoding="utf-8", errors="replace") as f:
        for n, line in enumerate(f, 1):
            line = ANSI.sub("", line)
            m = TRACING_LINE.match(line)
            if m:
                tracing_lines += 1
                ns = line_ns(m)
                first = ns if first is None else min(first, ns)
                last = ns if last is None else max(last, ns)
            for what, value in hits(line, known):
                findings.append("%s:%d: %s (%s)" % (path, n, what, mask(value)))
    return findings, (tracing_lines, first, last)


# --- Loki, through Grafana ---

def get_json(url, headers=None):
    request = urllib.request.Request(url, headers=headers or {})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def loki_entries(grafana, start_ns, end_ns, page):
    """Every entry in the window, paged forward by time; (entries, truncated_reason)."""
    seen, entries, cursor = set(), [], start_ns
    while True:
        url = grafana + "/api/datasources/proxy/uid/loki/loki/api/v1/query_range?" + \
            urllib.parse.urlencode({"query": QUERY, "start": cursor, "end": end_ns,
                                    "limit": page, "direction": "forward"})
        data = get_json(url, {"X-Loki-Response-Encoding-Flags": "categorize-labels"})
        if data.get("status") != "success":
            return entries, "Loki answered %s" % data.get("status")
        batch = []
        for stream in data["data"]["result"]:
            labels = stream.get("stream", {})
            for value in stream["values"]:
                metadata = value[2] if len(value) > 2 else {}
                batch.append((int(value[0]), labels, value[1], metadata))
        fresh = 0
        for ts, labels, line, metadata in batch:
            key = (ts, json.dumps(labels, sort_keys=True), line,
                   json.dumps(metadata, sort_keys=True))
            if key not in seen:
                seen.add(key)
                entries.append((ts, labels, line, metadata))
                fresh += 1
        if len(batch) < page:
            return entries, None
        latest = max(ts for ts, _, _, _ in batch)
        if fresh == 0 or latest == cursor and fresh < len(batch):
            # A full page at one instant: the next page can't move past it.
            return entries, "a full page of %d lines at one instant; raise --page" % page
        cursor = latest  # inclusive: the same instant's other lines come again, deduplicated


def entry_text(labels, line, metadata):
    parts = [line] + ["%s=%s" % kv for kv in labels.items()]
    for group in metadata.values() if isinstance(metadata, dict) else []:
        if isinstance(group, dict):
            parts += ["%s=%s" % kv for kv in group.items()]
    return " ".join(parts)


def post_control(otlp, marker, canary):
    now = str(time.time_ns())
    body = {"resourceLogs": [{
        "resource": {"attributes": [
            {"key": "service.name", "value": {"stringValue": SERVE}}]},
        "scopeLogs": [{"scope": {"name": "privacy_scan"}, "logRecords": [{
            "timeUnixNano": now, "observedTimeUnixNano": now,
            "severityNumber": 13, "severityText": "WARN",
            "body": {"stringValue": "privacy scan control"},
            "attributes": [{"key": "privacy_scan_control", "value": {"stringValue": marker}}] +
                          [{"key": "canary_%d" % i, "value": {"stringValue": v}}
                           for i, v in enumerate(canary)],
        }]}],
    }]}
    request = urllib.request.Request(otlp + "/v1/logs", data=json.dumps(body).encode(),
                                     headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=10) as response:
        response.read()


def emit_dex_line(address, line):
    """One line through Docker's fluentd log driver, as dex's own are sent (deploy/compose.yaml)."""
    compose = (pathlib.Path(__file__).resolve().parent / "compose.yaml").read_text(encoding="utf-8")
    image = re.search(r"image: (postgres:\S+)", compose).group(1)
    subprocess.run(["docker", "run", "--rm", "--log-driver", "fluentd",
                    "--log-opt", "fluentd-address=" + address, "--log-opt", "tag=dex",
                    "--log-opt", "fluentd-async=true", "--log-opt", "fluentd-sub-second-precision=true",
                    "--log-opt", "mode=non-blocking", "--entrypoint", "echo", image, line],
                   check=True, capture_output=True, timeout=120)


def dex_control_line(marker):
    """dex's control line, and the canaries in it: (line, [email, username])."""
    email, username = marker + "@example.test", marker.replace("-", "_")
    stamp = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime()) + ".000Z"
    line = ('time=%s level=ERROR msg="%s" err="pq: terminating connection for %s (57P01)" '
            "user=%s email=%s" % (stamp, DEX_CONTROL_MESSAGE, username, username, email))
    return line, [email, username]


def scan_loki(args, known, floors):
    """(findings, no_verdict_reason)."""
    marker = "p74-control-" + uuid.uuid4().hex[:12]
    canary = [marker + "@example.test",
              "eyJhbGciOiJub25lIn0." + marker.replace("-", "") + ".sig"]
    invite = args.invite or ("invite-" + marker)
    canary.append(invite)
    start_ns = time.time_ns() - args.minutes * 60 * 10**9
    post_control(args.otlp, marker, canary)
    dex_sent_ns = None
    if args.dex_fluent:
        dex_marker = "p76d-dex-" + uuid.uuid4().hex[:12]
        line, dex_canary = dex_control_line(dex_marker)
        known = known + dex_canary
        dex_sent_ns = time.time_ns() - 2 * 10**9
        EMIT_DEX[0](args.dex_fluent, line)
    deadline = time.monotonic() + args.control_wait
    while True:
        end_ns = time.time_ns()
        entries, truncated = loki_entries(args.grafana, start_ns, end_ns, args.page)
        if truncated:
            return [], "a truncated read: " + truncated
        control = [e for e in entries if marker in entry_text(e[1], e[2], e[3])]
        dex_control = [e for e in entries if dex_sent_ns is not None and e[0] >= dex_sent_ns
                       and e[1].get("service_name") == DEX and e[2] == DEX_CONTROL_MESSAGE]
        if (control and (dex_sent_ns is None or dex_control)) or time.monotonic() > deadline:
            break
        time.sleep(2)
    if not control:
        return [], "the positive control never came back from Loki"
    if dex_sent_ns is not None:
        if not dex_control:
            return [], "dex's control never came back from Loki: dex's stream was not read"
        classes = {json.dumps(e[3], sort_keys=True) for e in dex_control}
        if not any(DEX_CONTROL_CLASS in c for c in classes):
            return [], "dex's control came back without its class %s: %s" % (
                DEX_CONTROL_CLASS, ", ".join(sorted(classes)))
    control_text = entry_text(control[0][1], control[0][2], control[0][3])
    flagged = {value for _, value in hits(control_text, known + [invite])}
    missed = [v for v in canary if not any(v in f or f in v for f in flagged)]
    if missed:
        return [], "the positive control came back, but the scan missed %s" % \
            ", ".join(mask(v) for v in missed)
    findings, counts, stamps = [], {}, {}
    for ts, labels, line, metadata in entries:
        text = entry_text(labels, line, metadata)
        if "privacy_scan_control" in text:
            continue  # this run's control, or an earlier scan's in the same window
        service = labels.get("service_name", "?")
        counts[service] = counts.get(service, 0) + 1
        stamps.setdefault(service, []).append(ts)
        for what, value in hits(text, known):
            findings.append("loki %s @%d: %s (%s)" % (service, ts, what, mask(value)))
    # Each stderr file is matched only by Loki's lines inside its own span, so an earlier run's
    # lines in the window can't cover this run's shortfall (R1-2).
    for service, path, (lines, first, last) in floors:
        # A stderr with no tracing lines sets no floor, so Loki's count for it can't be checked:
        # no verdict, never a silent pass (P7.4 R1 N3, the Phase 7 gate).
        if not lines:
            return [], ("no floor: %s holds no tracing lines, so %s's Loki count can't be "
                        "checked; pass the stderr of a run that logged" % (path, service))
        held = sum(1 for ts in stamps.get(service, [])
                   if first - SPAN_SLACK_NS <= ts <= last + SPAN_SLACK_NS)
        if held < lines:
            return [], ("a truncated read: Loki holds %d of %s's lines within %s's span, its "
                        "stderr %d" % (held, service, path, lines))
    print("loki: %d lines read (%s); the control came back with each value flagged" %
          (sum(counts.values()), ", ".join("%s %d" % kv for kv in sorted(counts.items()))))
    return findings, None


# How dex's control line is sent: replaced in the self-test.
EMIT_DEX = [emit_dex_line]


def run(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--files", nargs="*", default=[])
    p.add_argument("--stderr", action="append", default=[], metavar="SERVICE=PATH")
    p.add_argument("--known", action="append", default=[], metavar="VALUE")
    p.add_argument("--invite", help="the run's invite: also the control's planted invite")
    p.add_argument("--loki", action="store_true", help="also read Loki, with the control")
    p.add_argument("--grafana", default=GRAFANA)
    p.add_argument("--otlp", default=OTLP)
    p.add_argument("--minutes", type=int, default=60, help="Loki's window, back from now")
    p.add_argument("--page", type=int, default=1000)
    p.add_argument("--control-wait", type=float, default=CONTROL_WAIT_S)
    p.add_argument("--dex-fluent", metavar="HOST:PORT",
                   help="with --loki: send dex's control through Docker's fluentd driver to this "
                        "collector, and require it back as dex's sanitised record")
    args = p.parse_args(argv)
    known = [k for k in args.known if k] + ([args.invite] if args.invite else [])
    findings, floors = [], []
    for path in args.files:
        findings += scan_file(path, known)[0]
    for pair in args.stderr:
        service, _, path = pair.partition("=")
        if not path:
            print("error: --stderr takes SERVICE=PATH", file=sys.stderr)
            return 2
        found, floor = scan_file(path, known)
        findings += found
        floors.append((service, path, floor))
    if not (args.files or args.stderr or args.loki):
        print("error: nothing to scan", file=sys.stderr)
        return 2
    if args.dex_fluent and not args.loki:
        print("error: --dex-fluent needs --loki", file=sys.stderr)
        return 2
    if args.loki:
        found, no_verdict = scan_loki(args, known, floors)
        if no_verdict:
            print("NO VERDICT: " + no_verdict, file=sys.stderr)
            return 3
        findings += found
    elif floors:
        print("note: --stderr's floor applies to Loki; without --loki it is only scanned")
    for f in findings:
        print(f)
    if findings:
        print("FAILED: %d finding(s)" % len(findings), file=sys.stderr)
        return 1
    print("clean: no secret or personal data found")
    return 0


# --- The self-test: fixtures, a fake collector and a fake Loki behind a fake Grafana. ---

def self_test():
    import http.server
    import os
    import tempfile
    import threading

    state = {"entries": [], "cap": None, "drop_control": False}

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            for rl in body["resourceLogs"]:
                service = rl["resource"]["attributes"][0]["value"]["stringValue"]
                for sl in rl["scopeLogs"]:
                    for r in sl["logRecords"]:
                        if state["drop_control"]:
                            continue
                        attrs = {a["key"]: a["value"]["stringValue"] for a in r["attributes"]}
                        state["entries"].append((int(r["timeUnixNano"]), service,
                                                 r["body"]["stringValue"], attrs))
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"{}")

        def do_GET(self):
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            start, end, limit = int(q["start"][0]), int(q["end"][0]), int(q["limit"][0])
            rows = sorted(e for e in state["entries"] if start <= e[0] <= end)
            if state["cap"] is not None:  # a Loki that lost lines; the control still arrives
                ordinary = [e for e in rows if "privacy_scan_control" not in e[3]]
                rows = sorted(ordinary[:state["cap"]] +
                              [e for e in rows if "privacy_scan_control" in e[3]])
            rows = rows[:limit]
            streams = {}
            for ts, service, line, attrs in rows:
                streams.setdefault(service, []).append(
                    [str(ts), line, {"structuredMetadata": attrs}])
            body = {"status": "success", "data": {"resultType": "streams", "result": [
                {"stream": {"service_name": s}, "values": v} for s, v in streams.items()]}}
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps(body).encode())

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = "http://127.0.0.1:%d" % server.server_address[1]
    failures = []

    def expect(name, code, argv, contains=None):
        import contextlib
        import io
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            got = run(argv)
        if got != code or (contains and contains not in out.getvalue()):
            failures.append(name)
            print("FAIL: %s: exit %d (wanted %d)\n%s" % (name, got, code, out.getvalue()))
        else:
            print("pass: %s" % name)

    clean_line = ('2026-12-15T10:00:00.000Z  INFO api.request{method=POST route="/commands" '
                  'player=0193b2c4-0000-7000-8000-000000000001}: voidforge_server: a command '
                  'was refused code="unknown_order"\n')
    planted = [
        ("an email", "alice@example.test"),
        ("a voidforge.test email", "bob@voidforge.test"),
        ("a JWT", "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.c2ln"),
        ("a bearer token", "authorization: Bearer abc"),
        ("an invite parameter", "GET /register?invite=abc"),
        ("a database URL's password", "postgres://voidforge:hunter2@db/voidforge"),
        ("Postgres's position suffix", 'error="relation x does not exist at line 1"'),
        ("a known username", "joined as p74walker"),
        ("a known secret", "secret=WEBSECRETxyz"),
    ]
    known = ["--known", "p74walker", "--known", "WEBSECRETxyz"]
    with tempfile.TemporaryDirectory() as tmp:
        base = time.time_ns() - 10**9

        def at(ns):
            stamp = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(ns // 10**9))
            return clean_line.replace("2026-12-15T10:00:00.000Z",
                                      "%s.%06dZ" % (stamp, ns % 10**9 // 1000))

        clean = os.path.join(tmp, "serve.log")
        with open(clean, "w") as f:
            f.write("".join(at(base + i * 1000) for i in range(5)) + "serve: the flush failed\n")
        expect("a clean stderr file", 0, ["--files", clean] + known)
        for name, text in planted:
            dirty = os.path.join(tmp, "dirty.log")
            with open(dirty, "w") as f:
                f.write(clean_line + clean_line.rstrip("\n") + " " + text + "\n")
            expect("%s is flagged in a file" % name, 1, ["--files", dirty] + known,
                   contains="dirty.log:2")

        lines = [(base + i * 1000, "voidforge-server", clean_line.strip(), {"player": "x"})
                 for i in range(25)]
        loki = ["--loki", "--grafana", url, "--otlp", url, "--page", "10",
                "--control-wait", "0", "--minutes", "5"] + known

        state.update(entries=list(lines), cap=None, drop_control=False)
        expect("a clean Loki read, paged, with the control", 0,
               loki + ["--stderr", "voidforge-server=" + clean], contains="came back")

        earlier = (base + 3, "voidforge-server", "privacy scan control",
                   {"privacy_scan_control": "p74-control-old", "canary_0": "old@example.test"})
        state.update(entries=list(lines) + [earlier])
        expect("an earlier scan's control in the window is not a finding", 0, loki)

        state.update(entries=list(lines) + [
            (base + 25 * 1000 + 1, "voidforge-web", "a login", {"email": "eve@example.test"})])
        expect("a value in structured metadata on page 3 is flagged", 1, loki,
               contains="voidforge-web")

        state.update(entries=list(lines), cap=7)
        many = os.path.join(tmp, "many.log")
        with open(many, "w") as f:
            f.write("".join(at(base + i * 1000) for i in range(25)))
        expect("a truncated read is no verdict", 3,
               loki + ["--stderr", "voidforge-server=" + many], contains="truncated")

        # R1-2: an earlier run's 30 lines in the window, and only 7 of this run's 25.
        earlier_run = [(base - 60 * 10**9 + i * 1000, "voidforge-server", clean_line.strip(), {})
                       for i in range(30)]
        state.update(entries=earlier_run + list(lines)[:7], cap=None)
        expect("an earlier run's lines can't cover this run's shortfall", 3,
               loki + ["--stderr", "voidforge-server=" + many], contains="within")

        state.update(entries=list(lines), cap=None)
        quiet = os.path.join(tmp, "quiet.log")
        with open(quiet, "w") as f:
            f.write("listening on 127.0.0.1:1\n")
        expect("a stderr with no tracing lines is no verdict, never a skipped floor", 3,
               loki + ["--stderr", "voidforge-server=" + quiet], contains="no floor")

        state.update(entries=[(base, "voidforge-server", "x", {})] * 12, cap=None)
        expect("a full page at one instant is no verdict", 3, loki, contains="one instant")

        state.update(entries=list(lines), cap=None, drop_control=True)
        expect("a control that never comes back is no verdict", 3, loki,
               contains="never came back")

        # dex (P7.6d): its stream is read, and its control must come back through its path.
        if "dex" in QUERY:
            failures.append("the Loki query still names dex")
            print("FAIL: the Loki query still names dex: %s" % QUERY)
        else:
            print("pass: the Loki query reads every service, dex's included")
        state.update(entries=list(lines) + [(base + 7, "dex", "failed to login user",
                                             {"error.type": "none", "user": "eve@example.test"})],
                     drop_control=False)
        expect("an email in a dex line is flagged", 1, loki, contains="loki dex")

        def sanitised(address, line):
            state["entries"].append((time.time_ns(), "dex", DEX_CONTROL_MESSAGE,
                                     {"error.type": DEX_CONTROL_CLASS}))

        def raw(address, line):
            state["entries"].append((time.time_ns(), "dex", DEX_CONTROL_MESSAGE,
                                     {"error.type": DEX_CONTROL_CLASS, "line": line}))

        def lost(address, line):
            pass

        dex = loki + ["--dex-fluent", "127.0.0.1:1"]
        for name, emit, code, contains in [
                ("dex's sanitised control comes back: clean", sanitised, 0, "came back"),
                ("dex's control with its canaries: flagged", raw, 1, "loki dex"),
                ("dex's control never back (an empty dex stream) is no verdict", lost, 3,
                 "dex's control never came back")]:
            EMIT_DEX[0] = emit
            state.update(entries=list(lines))
            expect(name, code, dex, contains=contains)
        EMIT_DEX[0] = emit_dex_line
    server.shutdown()
    if failures:
        print("error: %d self-test case(s) failed" % len(failures), file=sys.stderr)
        return 1
    print("ok: privacy_scan.py flags every pattern, pages Loki, and gives no verdict on a "
          "truncated read or a missing control")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else run(sys.argv[1:]))
