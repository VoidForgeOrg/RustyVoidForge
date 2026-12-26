#!/usr/bin/env python3
"""Voidforge's Grafana files, checked without a Grafana (P7.5, D-080).

Over deploy/grafana (the provider file, the alert rules and the dashboards) and the otel-lgtm
mounts in deploy/compose.yaml, it fails on:

1. a file that doesn't parse (JSON or YAML);
2. a dashboard without a `vf-` UID, or a UID twice;
3. a dashboard provider that sets a folderUid, or a rule group whose folder title isn't the
   provider's. Grafana's rule provisioning names its folder by title only, so both sides must
   name the same title and neither a UID, or Grafana makes two folders (QA's F2);
4. a panel whose datasource isn't one of otel-lgtm's built-in UIDs (prometheus, loki, tempo),
   a target with an empty query, or a PromQL query naming a metric that isn't in
   deploy/grafana/series.txt (the series confirmed on a live stack; a renamed metric would
   otherwise leave a silently empty panel);
5. a Prometheus panel whose `last_over_time` window is shorter than twice its step (the panel's
   `interval`, else the datasource's 60 s `timeInterval`). Grafana renders at that step, and an
   outage shorter than the step plus the window draws as no gap (QA's F1);
6. a rule group whose interval isn't a whole multiple of 10 s (Grafana's scheduler refuses it, and
   a refused rule file stops Grafana, which stops otel-lgtm); a rule without a UID of 1 to 40
   letters, digits, - or _, a UID twice, or a rule without `for`, `noDataState` and
   `execErrState`; an execErrState other than Error; an absence rule (`voidforge: absence`)
   whose queries don't all end in `or vector(0)`; or any contact point, policy or rule-level
   receiver: nothing here notifies anyone (the deployment plan routes). An errors rule
   (`voidforge: errors`, P7.6a, D-081) or a progress rule (`voidforge: progress`, P7.6b, D-082)
   is the opposite: no `or vector(0)` anywhere, and `noDataState: NoData`, so no traffic or no
   telemetry is neither healthy nor firing;
7. a compose mount whose source doesn't exist, or a provisioning file that isn't mounted;
8. rate(), irate() or increase() over one of P7.6a's counters or the request duration count
   (P-0, D-081): a series is born with its first burst already in it, which those read as 0.
   Panels and rules count from birth, `(X - X offset w) or ((X unless X offset w) and
   on(instance) ((time() - START < w + 60) or START offset w))`; a birth term without that
   guard, or with a slack other than 60 s, fails, since it reads a total Prometheus missed during a gap as new (QA's F1).
   Quantiles keep rate() on the buckets.
9. a query using a dashboard variable (`$player`) that the board's templating doesn't define:
   Grafana leaves it literal, so the panel has no box to type into and never matches;
10. (R1's G-8, the Phase 7 repair, D-086) a metric read with no window (a bare gauge, `max(X)`):
   Prometheus's 5-minute lookback draws an outage as the last value, so every gauge goes through
   `last_over_time([w])`. Only the born counters' birth form and its START guard are read bare;
   a born counter read bare anywhere else, or a difference with no birth term, fails, and so
   does any window function over one (`deriv`, `delta`, `resets`, ` rate (` with a space);
11. a selector without an exact `job="..."` matcher (`instance=~".+"` is no job: another
   process's series would join in), except the collector's own `otelcol_*` and START inside the
   guard, which joins on(instance);
12. `or vector(0)` on a dashboard: a panel would draw no telemetry as a quiet 0; an absence rule
   whose noDataState isn't Alerting;
13. a state panel (the verifier's verdict, dex's answers) whose value mappings don't give each
   state its fixed text and colour (RULING-3 F2, D-085): DIVERGED mapped green would pass.

With --promtool it also runs deploy/grafana/tests/born.test.yaml with `promtool test rules` over
the committed vf-api-5xx A and B and vf-api's 5xx panel: a fresh burst counts; an 8-minute gap
and a recreate don't; a label set new inside a running process does.

With --promtool it also parses every PromQL query with promtool, from the Prometheus image
otel-lgtm 0.36.0 bundles the version of (3.15.0), pinned, run with no network. LogQL and TraceQL
have no offline parser here: deploy/verify_dashboards.py runs every query live (QA).

Usage: check-grafana.py [--root DIR] [--self-test] [--promtool]
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

import yaml

DATASOURCES = {"prometheus", "loki", "tempo", "__expr__"}
KINDS = ("absence", "errors", "progress", "replay", "disk", "dex", "restarts", "corruption")
# The only non-absence queries allowed `or vector(0)` (slice 75, D-097, the lead's ruling): each
# counts serve's log lines over 15 minutes, where no line is a real 0, not missing data (Grafana
# would read an empty count as NoData all the time). Loki itself gone is vf-pipeline-absent's.
ZERO_IS_REAL = {
    "vf-serve-restarts": "B",       # serve's logged stops
    "vf-serve-start-corrupt": "A",  # serve's stops on recovery_failed
}
FOLDER = "Voidforge"
# otel-lgtm 0.36.0's Prometheus datasource sets `timeInterval: 60s`: the step Grafana renders a
# panel at, unless the panel sets a shorter `interval` (QA's F1).
DATASOURCE_MIN_STEP = 60
PROMTOOL = ("prom/prometheus:v3.15.0@sha256:"
            "efd719c99d83b060d9daefdcf00360461adf279f45ef5391f8d111892118753e")
RULE_UID = re.compile(r"^[A-Za-z0-9_-]{1,40}$")
# PromQL functions, aggregations and keywords: an identifier followed by `(` is one of these,
# and these words alone are operators.
# Counters a new process exports with its first burst already in them (P-0, D-081).
# Counters born with their process: counted from birth, never rate(). The CPU counters are not on
# this list on purpose: they're drawn as a rate (CPU seconds a second), where a new series' first
# window reading low is harmless; the cgroup's can also outlive serve (D-082).
BORN = ("http_server_request_duration_seconds_count", "voidforge_api_refusals_total",
        "voidforge_register_refusals_total", "voidforge_web_logins_total",
        "voidforge_host_turn_duration_seconds_count", "db_client_connection_timeouts_total",
        "voidforge_replay_runs_total", "voidforge_leaderboard_failures_total")
START = "voidforge_process_start_time_seconds"
# serve's verifier's results and their fixed colours (P7.6e, D-085; RULING-3 F2): a panel split by
# `result` draws each in its colour, never in the palette's series order (which drew verified red).
RESULT_COLOURS = {"verified": "green", "diverged": "red", "refused": "red", "error": "orange",
                  "none": "text"}
BIRTH = re.compile(r"\bunless\s+(%s)(?:\{[^}]*\})?\s+offset\s+[-$\w]+\)" % "|".join(BORN))
GUARD = re.compile(r"\s*and\s+on\s*\(instance\)\s*\(\(time\(\)\s*-\s*%s\s*<\s*[^()]*?\+\s*60\)"
                   r"\s*or\s+%s\s+offset\s+[-$\w]+\)" % (START, START))
# A difference `X - X offset w`: the first half of the birth form (D-081).
DIFF = re.compile(r"\b(%s)(?:\{[^}]*\})?\s*-\s*\1(?:\{[^}]*\})?\s+offset\b" % "|".join(BORN))
NO_RATE = re.compile(r"\b(rate|irate|increase|deriv|delta|idelta|resets)\s*\(\s*(%s)\b"
                     % "|".join(BORN))
# The state panels' fixed text and colour per value, by the metric the target reads (R1's G-8).
STATES = {
    "voidforge_replay_verdict": {"-1": ("off", "text"), "0": ("none yet", "text"),
                                 "1": ("verified", "green"), "2": ("DIVERGED", "red"),
                                 "3": ("REFUSED", "red")},
    "httpcheck_status": {"1": ("answers", "green"), "0": ("not answering", "red")},
    "httpcheck_error": {"1": ("failed", "red")},
}
KEYWORDS = {"or", "and", "unless", "by", "without", "on", "ignoring", "group_left",
            "group_right", "offset", "bool", "inf", "nan"}


def grafana_vars(expr):
    """`expr` with Grafana's interval variables as Grafana would substitute them at a 1 m step."""
    expr = expr.replace("$__interval_ms", "60000")
    return re.sub(r"\$__(interval|rate_interval|auto)\b", "1m", expr)


def selectors(expr):
    """The vector selectors a PromQL expression reads: (metric, its matchers' text, windowed)."""
    matchers = []

    def keep(m):
        matchers.append(m.group(2))
        return "%s{%d}" % (m.group(1), len(matchers) - 1)
    # A selector's braces follow its name; `${1}` in a label_replace string follows a `$`.
    e = re.sub(r"([A-Za-z_:][A-Za-z0-9_:]*)\s*\{([^}]*)\}", keep, expr)
    e = re.sub(r'"(?:[^"\\]|\\.)*"', '""', e)            # string literals
    e = re.sub(r"\[[^\]]*\]", "[]", e)                     # ranges
    e = re.sub(r"\boffset\s+[-$\w]+", "", e)              # offsets: 5m, $__interval
    e = re.sub(r"\$\w+", "", e)                            # Grafana's variables
    e = re.sub(r"\b(by|without|on|ignoring|group_left|group_right)\s*\([^)]*\)", "", e)
    found = []
    for m in re.finditer(r"[A-Za-z_:][A-Za-z0-9_:]*", e):
        word, rest = m.group(0), e[m.end():].lstrip()
        if rest.startswith("(") or word.lower() in KEYWORDS:
            continue
        if re.match(r"^[0-9]", word) or e[m.start() - 1:m.start()] == "{":
            continue
        own = re.match(r"\{(\d+)\}\s*", rest)
        text = matchers[int(own.group(1))] if own else ""
        found.append((word, text, rest[own.end() if own else 0:].startswith("[")))
    return found


def metrics_in(expr):
    """The metric names a PromQL expression reads."""
    return {name for name, _, _ in selectors(expr)}


def seconds(text):
    """`15s`, `1m` → seconds; None or unparsable → 0."""
    m = re.fullmatch(r"(\d+)(s|m)", str(text or ""))
    return int(m.group(1)) * (60 if m.group(2) == "m" else 1) if m else 0


def targets(panel):
    for t in panel.get("targets", []):
        yield t
    for p in panel.get("panels", []):                      # a collapsed row's panels
        yield from targets(p)


def panels(board):
    for p in board.get("panels", []):
        yield p
        yield from p.get("panels", [])


def check(root, queries=None):
    """The errors; with `queries` (a list), also every PromQL query, as (where, expr)."""
    errors = []
    g = os.path.join(root, "deploy", "grafana")
    try:
        with open(os.path.join(g, "series.txt")) as f:
            series = {line.split("#")[0].strip() for line in f} - {""}
    except OSError as e:
        return ["series.txt: %s" % e]

    def load(path, kind):
        try:
            with open(path) as f:
                return json.load(f) if kind == "json" else yaml.safe_load(f)
        except (OSError, ValueError, yaml.YAMLError) as e:
            errors.append("%s: doesn't parse: %s" % (os.path.relpath(path, root), e))
            return None

    def promql(where, expr, board=False):
        if queries is not None:
            queries.append((where, grafana_vars(expr)))
        if board and re.search(r"\bor\s+vector\(0\)", expr):
            errors.append("%s: `or vector(0)` on a dashboard draws no telemetry as a quiet 0 "
                          "(R1's G-8)" % where)
        sel = selectors(expr)
        for name, text, windowed in sel:
            if name.startswith("otelcol_") or name == START:
                pass
            elif not re.search(r'\bjob\s*=\s*"[^"]+"', text):
                errors.append("%s: %s has no job=\"...\" matcher: another process's series "
                              "would join in (R1's G-2, G-8)" % (where, name))
            if not windowed and name not in BORN and name != START:
                errors.append("%s: %s is read with no window: Prometheus's 5-minute lookback "
                              "draws an outage as its last value; read it through "
                              "last_over_time([w]) (R1's G-8)" % (where, name))
        for name in BORN:
            bare = sum(1 for n, _, w in sel if n == name and not w)
            births = sum(1 for m in BIRTH.finditer(expr) if m.group(1) == name)
            diffs = sum(1 for m in DIFF.finditer(expr) if m.group(1) == name)
            if bare != 4 * births or diffs != births:
                errors.append("%s: %s is read bare outside the birth form `(X - X offset w) or "
                              "((X unless X offset w) and on(instance) (...))`: %d difference(s), "
                              "%d birth term(s), %d bare read(s) (R1's G-8, D-081)"
                              % (where, name, diffs, births, bare))
        for m in BIRTH.finditer(expr):
            if not GUARD.match(expr, m.end()):
                errors.append("%s: a birth term over %s without the process guard (or with a slack "
                              "other than 60 s) reads a total "
                              "Prometheus missed during a gap as new: `and on(instance) "
                              "((time() - %s < w + 60) or %s offset w)`, 60 s being 6 export intervals "
                              "(QA's F1, R1-1, D-081)"
                              % (where, m.group(1), START, START))
        for m in NO_RATE.finditer(expr):
            errors.append("%s: %s() over %s reads a new series' first burst as 0: count from "
                          "birth with the process guard (P-0, D-081)"
                          % (where, m.group(1), m.group(2)))
        for name in sorted(metrics_in(expr) - series):
            errors.append("%s: metric %s isn't in deploy/grafana/series.txt" % (where, name))

    def states(here, panel, target, expr):
        """A state panel's mappings, as its target draws them: the panel's, else its refId's."""
        fc = panel.get("fieldConfig") or {}
        mappings = (fc.get("defaults") or {}).get("mappings") or []
        for o in fc.get("overrides", []):
            if (o.get("matcher") or {}) == {"id": "byFrameRefID", "options": target.get("refId")}:
                for prop in o.get("properties", []):
                    if prop.get("id") == "mappings":
                        mappings = prop.get("value") or []
        drawn = {}
        for m in mappings:
            if m.get("type") == "value":
                for value, to in (m.get("options") or {}).items():
                    drawn[value] = (to.get("text"), to.get("color"))
        for name in metrics_in(expr) & set(STATES):
            for value, want in STATES[name].items():
                if drawn.get(value) != want:
                    errors.append("%s target %s: %s %s is drawn %s, not %s: pin each state's "
                                  "text and colour (RULING-3 F2, R1's G-8)"
                                  % (here, target.get("refId"), name, value,
                                     drawn.get(value) or "unmapped", want))

    provider = load(os.path.join(g, "provisioning", "dashboards", "voidforge.yaml"), "yaml")
    if provider:
        for p in provider.get("providers", []):
            if p.get("folder") != FOLDER:
                errors.append("dashboard provider %s: folder isn't %s" % (p.get("name"), FOLDER))
            if p.get("folderUid"):
                errors.append("dashboard provider %s: sets folderUid; the rules can only name the "
                              "folder by title, so Grafana would make two (QA's F2)" % p.get("name"))

    seen = {}
    ddir = os.path.join(g, "dashboards")
    for name in sorted(os.listdir(ddir)):
        if not name.endswith(".json"):
            errors.append("dashboards/%s: not a .json file" % name)
            continue
        board = load(os.path.join(ddir, name), "json")
        if board is None:
            continue
        uid = board.get("uid", "")
        where = "dashboards/%s" % name
        if not uid.startswith("vf-"):
            errors.append("%s: uid %r doesn't start with vf-" % (where, uid))
        if uid in seen:
            errors.append("%s: uid %s is also %s's" % (where, uid, seen[uid]))
        seen[uid] = name
        ids = set()
        defined = {v.get("name") for v in (board.get("templating") or {}).get("list", [])}
        for p in panels(board):
            here = "%s panel %r" % (where, p.get("title"))
            if p.get("id") in ids:
                errors.append("%s: panel id %s twice" % (here, p.get("id")))
            ids.add(p.get("id"))
            if p.get("type") == "row":
                continue
            ds = (p.get("datasource") or {}).get("uid")
            if ds not in DATASOURCES:
                errors.append("%s: datasource %r isn't a built-in one" % (here, ds))
            step = seconds(p.get("interval")) or DATASOURCE_MIN_STEP
            ts = list(targets(p))
            if any(re.search(r"\bby\s*\(\s*result\s*\)", t.get("expr") or "") for t in ts):
                colours = {}
                for o in (p.get("fieldConfig") or {}).get("overrides", []):
                    if (o.get("matcher") or {}).get("id") == "byName":
                        for prop in o.get("properties", []):
                            if prop.get("id") == "color":
                                colours[o["matcher"].get("options")] = (
                                    prop.get("value") or {}).get("fixedColor")
                for result, colour in RESULT_COLOURS.items():
                    if colours.get(result) != colour:
                        errors.append("%s: result %s is drawn %s, not %s: give each result its "
                                      "fixed colour (RULING-3 F2)"
                                      % (here, result, colours.get(result) or "by the palette",
                                         colour))
            if not ts:
                errors.append("%s: no query" % here)
            for t in ts:
                tds = (t.get("datasource") or p.get("datasource") or {}).get("uid")
                if tds not in DATASOURCES:
                    errors.append("%s: target %s datasource %r isn't a built-in one"
                                  % (here, t.get("refId"), tds))
                q = (t.get("expr") or t.get("query") or "").strip()
                for var in sorted(set(re.findall(r"\$\{?([A-Za-z_]\w*)", q)) - defined):
                    if not var.startswith("__"):
                        errors.append("%s target %s: variable $%s isn't in the dashboard's "
                                      "templating, so Grafana leaves it literal"
                                      % (here, t.get("refId"), var))
                if not q:
                    errors.append("%s: target %s has an empty query" % (here, t.get("refId")))
                elif tds == "prometheus":
                    promql("%s target %s" % (here, t.get("refId")), q, board=True)
                    states(here, p, t, q)
                    for w in re.findall(r"last_over_time\([^\[]*\[(\d+[sm])\]", q):
                        if seconds(w) < 2 * step:
                            errors.append("%s target %s: a %s window at a %d s step draws no gap "
                                          "for a short outage: set the panel's interval to at "
                                          "most %d s (QA's F1)" % (here, t.get("refId"), w, step,
                                                                    seconds(w) // 2))

    rules = load(os.path.join(g, "provisioning", "alerting", "voidforge.yaml"), "yaml")
    if rules:
        for key in ("contactPoints", "policies", "templates", "muteTimes"):
            if rules.get(key):
                errors.append("alerting: %s is provisioned: nothing here notifies anyone "
                              "(D-080)" % key)
        uids = set()
        for group in rules.get("groups", []):
            secs = seconds(group.get("interval"))
            if secs <= 0 or secs % 10:
                errors.append("alerting group %s: interval %r isn't a multiple of 10 s: Grafana "
                              "refuses the file and otel-lgtm stops" % (group.get("name"),
                                                                       group.get("interval")))
            if group.get("folder") != FOLDER:
                errors.append("alerting group %s: folder isn't Voidforge" % group.get("name"))
            for r in group.get("rules", []):
                uid = r.get("uid", "")
                here = "rule %s" % (uid or r.get("title"))
                if not RULE_UID.match(uid):
                    errors.append("%s: uid isn't 1 to 40 letters, digits, - or _" % here)
                if uid in uids:
                    errors.append("%s: uid twice" % here)
                uids.add(uid)
                for key in ("for", "noDataState", "execErrState"):
                    if key not in r:
                        errors.append("%s: no %s" % (here, key))
                if r.get("execErrState", "Error") != "Error":
                    errors.append("%s: execErrState isn't Error: a failing query must not read "
                                  "as absence (R2-4)" % here)
                if "notification_settings" in r:
                    errors.append("%s: notification_settings routes it: nothing here notifies "
                                  "anyone (D-080)" % here)
                if r.get("dashboardUid") and r["dashboardUid"] not in seen:
                    errors.append("%s: dashboardUid %s isn't a dashboard here"
                                  % (here, r["dashboardUid"]))
                kind = (r.get("labels") or {}).get("voidforge")
                absence = kind == "absence"
                # replay: serve's verifier's verdict (P7.6e, D-085), a symptom rule like these.
                # Every kind but absence reads NoData when there's nothing to read: slice 75's
                # three (D-097), and the disk rule (D-086), which R1 found unchecked on #109.
                symptom = kind in ("errors", "progress", "replay", "disk", "dex", "restarts",
                                   "corruption")
                if kind not in KINDS:
                    errors.append("%s: label voidforge isn't one of %s" % (here, ", ".join(KINDS)))
                if absence and r.get("noDataState") != "Alerting":
                    errors.append("%s: an absence rule's noDataState isn't Alerting: a Prometheus "
                                  "with no answer must not read as present (R1's G-8)" % here)
                if symptom and r.get("noDataState") != "NoData":
                    errors.append("%s: %s %s rule's noDataState isn't NoData: no traffic or "
                                  "telemetry must not read as healthy or as firing (D-081)"
                                  % (here, "an" if kind == "errors" else "a", kind))
                for d in r.get("data", []):
                    if d.get("datasourceUid") not in DATASOURCES:
                        errors.append("%s %s: datasource %r isn't a built-in one"
                                      % (here, d.get("refId"), d.get("datasourceUid")))
                    expr = (d.get("model") or {}).get("expr", "").strip()
                    # No non-absence query turns nothing into 0, on Prometheus or Loki, but the
                    # one named in ZERO_IS_REAL (the lead's ruling on slice 75's design).
                    if (not absence and re.search(r"\bvector\(0\)", expr)
                            and ZERO_IS_REAL.get(uid) != d.get("refId")):
                        errors.append("%s %s: %s %s query has vector(0): no data would "
                                      "read as healthy (D-081)"
                                      % (here, d.get("refId"),
                                         "an" if str(kind)[:1] in "aeiou" else "a", kind))
                    if d.get("datasourceUid") == "loki":
                        if not re.search(r'\{service_name="[a-z-]+"\}', expr):
                            errors.append("%s %s: a Loki query without an exact service_name "
                                          "selector" % (here, d.get("refId")))
                        continue
                    if d.get("datasourceUid") != "prometheus":
                        continue
                    promql("%s %s" % (here, d.get("refId")), expr)
                    if absence and not re.search(r"\bor\s+vector\(0\)$", expr):
                        errors.append("%s %s: an absence query must end in `or vector(0)`, so "
                                      "absence fires through the condition" % (here, d.get("refId")))

    compose = load(os.path.join(root, "deploy", "compose.yaml"), "yaml")
    if compose:
        mounts = (compose.get("services", {}).get("otel-lgtm", {}) or {}).get("volumes", [])
        sources = set()
        for m in mounts:
            src = m.split(":")[0]
            path = os.path.normpath(os.path.join(root, "deploy", src))
            sources.add(path)
            if not os.path.exists(path):
                errors.append("compose: otel-lgtm mounts %s, which doesn't exist" % src)
        for f in ("provisioning/dashboards/voidforge.yaml", "provisioning/alerting/voidforge.yaml",
                  "dashboards"):
            if os.path.normpath(os.path.join(g, f)) not in sources:
                errors.append("compose: otel-lgtm doesn't mount deploy/grafana/%s" % f)
    return errors


def promtool(root):
    """Parse every PromQL query with promtool, as recording rules: the errors."""
    queries = []
    errors = check(root, queries)
    rules = {"groups": [{"name": "parse", "rules": [
        {"record": "q%d" % i, "expr": expr} for i, (_, expr) in enumerate(queries)]}]}
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "rules.yaml"), "w") as f:
            yaml.safe_dump(rules, f)
        os.chmod(d, 0o755)
        out = subprocess.run(["docker", "run", "--rm", "--network", "none", "--entrypoint",
                              "promtool", "-v", "%s:/r:ro" % d, PROMTOOL, "check", "rules",
                              "/r/rules.yaml"], capture_output=True, text=True)
    if out.returncode == 0:
        errors.extend(born_tests(root))
    if out.returncode != 0:
        text = out.stdout + out.stderr
        bad = {int(n) for n in re.findall(r"\bq(\d+)\b", text)} or set(range(len(queries)))
        named = [queries[n][0] for n in sorted(bad) if n < len(queries)]
        errors.append("promtool: %s (%s)" % (text.strip().splitlines()[-1] if text.strip()
                                             else "exit %d" % out.returncode, "; ".join(named)))
    return errors, len(queries)


def born_tests(root):
    """Run deploy/grafana/tests/born.test.yaml and progress.test.yaml over the committed queries:
    the errors."""
    g = os.path.join(root, "deploy", "grafana")
    with open(os.path.join(g, "provisioning", "alerting", "voidforge.yaml")) as f:
        rules = yaml.safe_load(f)
    rule = next(r for grp in rules["groups"] for r in grp["rules"] if r["uid"] == "vf-api-5xx")
    expr = {d["refId"]: d["model"]["expr"] for d in rule["data"] if "expr" in d.get("model", {})}
    with open(os.path.join(g, "dashboards", "vf-api.json")) as f:
        panel = next(p for p in panels(json.load(f)) if p.get("title") == "5xx by status and cause")
    behind = next(r for grp in rules["groups"] for r in grp["rules"]
                  if r["uid"] == "vf-world-behind")
    behind_a = next(d["model"]["expr"] for d in behind["data"] if d["refId"] == "A")
    with open(os.path.join(g, "dashboards", "vf-host.json")) as f:
        turns = next(p for p in panels(json.load(f)) if p.get("title") == "turns")
    records = [("rule_a", expr["A"]), ("rule_b", expr["B"]),
               ("panel_5xx", grafana_vars(panel["targets"][0]["expr"])),
               ("panel_turns", grafana_vars(turns["targets"][0]["expr"])),
               ("behind_a", behind_a)]
    # Slice 75 (D-097): the dex rule's A and the restart rule's Prometheus A.
    for uid, name in (("vf-dex-down", "dex_a"), ("vf-serve-restarts", "restarts_a")):
        r = next(r for grp in rules["groups"] for r in grp["rules"] if r["uid"] == uid)
        records.append((name, next(d["model"]["expr"] for d in r["data"] if d["refId"] == "A")))
    files = ["born.test.yaml", "progress.test.yaml", "alerts.test.yaml"]
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "rules.yaml"), "w") as f:
            yaml.safe_dump({"groups": [{"name": "born", "interval": "10s", "rules": [
                {"record": n, "expr": e} for n, e in records]}]}, f)
        for name in files:
            shutil.copy(os.path.join(g, "tests", name), d)
        os.chmod(d, 0o755)
        out = subprocess.run(["docker", "run", "--rm", "--network", "none", "--entrypoint",
                              "promtool", "-v", "%s:/r:ro" % d, "-w", "/r", PROMTOOL, "test",
                              "rules", *files], capture_output=True, text=True)
    if out.returncode != 0:
        return ["born.test.yaml, progress.test.yaml, alerts.test.yaml: promtool test rules failed "
                "(D-081, D-082, D-097):\n%s"
                % (out.stdout + out.stderr).strip()]
    return []


def self_test():
    """Plant one break of each kind in a copy and require its error."""
    here = os.path.dirname(os.path.abspath(__file__))
    repo = os.path.normpath(os.path.join(here, "..", ".."))
    assert metrics_in('histogram_quantile(0.99, sum by (le, kind) (rate(a_b_bucket{x="y"}[5m])))'
                      ) == {"a_b_bucket"}
    assert metrics_in('count(last_over_time(m{job="j"}[45s])) or vector(0)') == {"m"}
    assert metrics_in("sum(rate(a[5m])) + sum(rate(b[5m]))") == {"a", "b"}
    assert metrics_in("sum((x - x offset $__interval) or (x unless x offset 5m))") == {"x"}

    def board(d, name):
        return os.path.join(d, "deploy", "grafana", "dashboards", name)

    def edit_json(path, fn):
        with open(path) as f:
            data = json.load(f)
        fn(data)
        with open(path, "w") as f:
            json.dump(data, f)

    def edit_yaml(path, fn):
        with open(path) as f:
            data = yaml.safe_load(f)
        fn(data)
        with open(path, "w") as f:
            yaml.safe_dump(data, f)

    def rules(d):
        return os.path.join(d, "deploy", "grafana", "provisioning", "alerting", "voidforge.yaml")

    def rule0(data):
        return data["groups"][0]["rules"][0]

    def first_prom(data):
        for p in panels(data):
            for t in p.get("targets", []):
                if (t.get("datasource") or {}).get("uid") == "prometheus":
                    return t
        raise AssertionError("no Prometheus target")

    def unguard(expr):
        """The birth form as D-081 first wrote it: no process guard (QA's F1's mutant)."""
        return re.sub(r"\s*and\s+on\s*\(instance\)\s*\(\(time\(\) - %s < [^()]*\) or %s "
                      r"offset [-$\w]+\)" % (START, START), "", expr)

    def by_uid(data, uid):
        return next(r for g in data["groups"] for r in g["rules"] if r.get("uid") == uid)

    def errors_rule(data):
        return next(r for g in data["groups"] for r in g["rules"]
                    if (r.get("labels") or {}).get("voidforge") == "errors")

    def progress_rule(data):
        return next(r for g in data["groups"] for r in g["rules"]
                    if (r.get("labels") or {}).get("voidforge") == "progress")

    def host_turns(b):
        return next(p for p in panels(b) if p.get("title") == "turns")

    def db_timeouts(b):
        return next(p for p in panels(b) if p.get("title") == "connection timeouts")

    def db_waiting(b):
        return next(p for p in panels(b) if p.get("title") == "waiting for a connection (peak)")

    def by_title(b, title):
        return next(p for p in panels(b) if p.get("title") == title)

    def api_5xx(b):
        return next(p for p in panels(b) if p.get("title") == "5xx by status and cause")

    cases = [
        ("a result panel without colours", "is drawn by the palette",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: next(
             p for p in panels(b) if p.get("title") == "verifier runs by result")[
                 "fieldConfig"].update(overrides=[]))),
        ("verified drawn red", "result verified is drawn red",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: next(
             p for p in panels(b) if p.get("title") == "verifier runs by result")[
                 "fieldConfig"]["overrides"][0]["properties"][0]["value"].update(
                     fixedColor="red"))),
        ("a dashboard that doesn't parse", "doesn't parse",
         lambda d: open(board(d, "vf-host.json"), "a").write("}")),
        ("a UID without vf-", "doesn't start with vf-",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: b.update(uid="host"))),
        ("a UID twice", "is also",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: b.update(uid="vf-api"))),
        ("an unknown datasource", "isn't a built-in one",
         lambda d: edit_json(board(d, "vf-host.json"),
                             lambda b: b["panels"][0].update(datasource={"uid": "mimir"}))),
        ("an empty query", "empty query",
         lambda d: edit_json(board(d, "vf-host.json"),
                             lambda b: first_prom(b).update(expr=" "))),
        ("a renamed metric", "isn't in deploy/grafana/series.txt",
         lambda d: edit_json(board(d, "vf-host.json"),
                             lambda b: first_prom(b).update(
                                 expr="max(voidforge_host_inbox_size)"))),
        ("a contact point", "contactPoints is provisioned",
         lambda d: edit_yaml(rules(d), lambda r: r.update(
             contactPoints=[{"orgId": 1, "name": "x", "receivers": []}]))),
        ("a rule routed to a receiver", "notification_settings",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r).update(
             notification_settings={"receiver": "x"}))),
        ("a rule without for", "no for",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r).pop("for"))),
        ("an error read as absence", "execErrState isn't Error",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r).update(execErrState="Alerting"))),
        ("an absence query without or vector(0)", "must end in `or vector(0)`",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r)["data"][0]["model"].update(
             expr="count(last_over_time(voidforge_host_inbox_depth[45s]))"))),
        ("a 15 s group interval", "isn't a multiple of 10 s",
         lambda d: edit_yaml(rules(d), lambda r: r["groups"][0].update(interval="15s"))),
        ("a provider folderUid", "sets folderUid",
         lambda d: edit_yaml(os.path.join(d, "deploy", "grafana", "provisioning", "dashboards",
                                          "voidforge.yaml"),
                             lambda c: c["providers"][0].update(folderUid="voidforge"))),
        ("a rules folder the provider doesn't name", "folder isn't Voidforge",
         lambda d: edit_yaml(rules(d), lambda r: r["groups"][0].update(folder="Voidforge alerts"))),
        ("a presence panel without its 15 s interval", "draws no gap",
         lambda d: edit_json(board(d, "vf-pipeline.json"),
                             lambda b: b["panels"][0].pop("interval"))),
        ("a long rule UID", "1 to 40",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r).update(uid="x" * 41))),
        ("an errors rule with or vector(0)", "an errors query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: errors_rule(r)["data"][0]["model"].update(
             expr=errors_rule(r)["data"][0]["model"]["expr"] + " or vector(0)"))),
        # Slice 75 (D-097): the one exception stays one rule's one query.
        ("vector(0) in vf-serve-restarts's other query", "vf-serve-restarts A: a restarts query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-restarts")["data"][0]["model"].update(
             expr=by_uid(r, "vf-serve-restarts")["data"][0]["model"]["expr"] + " or vector(0)"))),
        ("vector(0) in a disk rule", "vf-pg-disk-low A: a disk query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-pg-disk-low")["data"][0]["model"].update(
             expr=by_uid(r, "vf-pg-disk-low")["data"][0]["model"]["expr"] + " or vector(0)"))),
        ("vector(0) in the replay rule", "vf-replay-diverged A: a replay query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-replay-diverged")["data"][0]["model"].update(
             expr=by_uid(r, "vf-replay-diverged")["data"][0]["model"]["expr"] + " or vector(0)"))),
        # The corruption rule's own exception is its A alone: a second query with vector(0) fails.
        ("vector(0) in the corruption rule's other query", "vf-serve-start-corrupt B: a corruption query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-start-corrupt")["data"].insert(1, dict(
             by_uid(r, "vf-serve-start-corrupt")["data"][0], refId="B",
             model=dict(by_uid(r, "vf-serve-start-corrupt")["data"][0]["model"], refId="B"))))),
        ("the exception moved to another rule's uid", "a restarts query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-restarts").update(uid="vf-serve-restart"))),
        ("a dex rule whose missing probe fires", "a dex rule's noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-dex-down").update(noDataState="Alerting"))),
        ("a Loki rule query with no exact service", "without an exact service_name",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-start-corrupt")["data"][0]["model"].update(
             expr='sum(count_over_time({service_name=~".+"} |= "serve stopped" [15m]))'))),
        ("a restarts rule whose missing data is healthy", "a restarts rule's noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-restarts").update(noDataState="OK"))),
        ("a disk rule whose missing data is healthy", "a disk rule's noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-pg-disk-low").update(noDataState="OK"))),
        ("a corruption rule whose missing data is healthy", "a corruption rule's noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-serve-start-corrupt").update(noDataState="OK"))),
        ("an unknown rule kind", "label voidforge isn't one of",
         lambda d: edit_yaml(rules(d), lambda r: by_uid(r, "vf-dex-down")["labels"].update(voidforge="auth"))),
        ("an errors rule whose no traffic fires", "noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: errors_rule(r).update(noDataState="Alerting"))),
        ("a progress rule with or vector(0)", "a progress query has vector(0)",
         lambda d: edit_yaml(rules(d), lambda r: progress_rule(r)["data"][0]["model"].update(
             expr=progress_rule(r)["data"][0]["model"]["expr"] + " or vector(0)"))),
        ("a progress rule whose missing telemetry is healthy", "noDataState isn't NoData",
         lambda d: edit_yaml(rules(d), lambda r: progress_rule(r).update(noDataState="OK"))),
        ("rate() over the turn count", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr="sum(rate(voidforge_host_turn_duration_seconds_count"
                                          "[5m]))"))),
        ("rate() over a born counter in a panel", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-api.json"), lambda b: api_5xx(b)["targets"][0].update(
             expr='sum(rate(http_server_request_duration_seconds_count{job="voidforge-server"}'
                  '[5m]))'))),
        ("increase() over a born counter in a rule", "reads a new series' first burst as 0",
         lambda d: edit_yaml(rules(d), lambda r: errors_rule(r)["data"][0]["model"].update(
             expr='sum(increase(http_server_request_duration_seconds_count[5m]))'))),
        ("a dashboard variable that isn't defined", "isn't in the dashboard's templating",
         lambda d: edit_json(board(d, "vf-api.json"), lambda b: b["templating"].update(list=[]))),
        ("a birth term with a 15 s slack", "without the process guard",
         lambda d: edit_json(board(d, "vf-api.json"), lambda b: api_5xx(b)["targets"][0].update(
             expr=api_5xx(b)["targets"][0]["expr"].replace("+ 60)", "+ 15)")))),
        ("a birth term without the process guard", "without the process guard",
         lambda d: edit_json(board(d, "vf-api.json"), lambda b: api_5xx(b)["targets"][0].update(
             expr=unguard(api_5xx(b)["targets"][0]["expr"])))),
        ("rate() over the pool timeouts (P7.6c)", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: db_timeouts(b)["targets"][0]
                             .update(expr="sum(rate(db_client_connection_timeouts_total[5m]))"))),
        ("the pool timeouts' birth term without the process guard", "without the process guard",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: db_timeouts(b)["targets"][0]
                             .update(expr=unguard(db_timeouts(b)["targets"][0]["expr"])))),
        ("the waiting peak without its 15 s interval", "draws no gap",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: db_waiting(b).pop("interval"))),
        # R1's G-8: each hole as R1 planted it.
        ("rate (X) with a space", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr='sum(rate (voidforge_host_turn_duration_seconds_count'
                                          '{job="voidforge-server"}[5m]))'))),
        ("deriv() over a born counter", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr='sum(deriv(voidforge_host_turn_duration_seconds_count'
                                          '{job="voidforge-server"}[5m]))'))),
        ("resets() over a born counter", "reads a new series' first burst as 0",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr='sum(resets(voidforge_host_turn_duration_seconds_count'
                                          '{job="voidforge-server"}[5m]))'))),
        ("a difference with no birth term", "read bare outside the birth form",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr='sum(voidforge_host_turn_duration_seconds_count'
                                          '{job="voidforge-server"} - voidforge_host_turn_'
                                          'duration_seconds_count{job="voidforge-server"} '
                                          'offset $__interval)'))),
        ("a born counter read bare", "read bare outside the birth form",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr='sum(voidforge_host_turn_duration_seconds_count'
                                          '{job="voidforge-server"})'))),
        ("an unguarded birth term with no braces", "without the process guard",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr=unguard(host_turns(b)["targets"][0]["expr"]).replace(
                                 'unless voidforge_host_turn_duration_seconds_count'
                                 '{job="voidforge-server"} offset',
                                 'unless voidforge_host_turn_duration_seconds_count offset')))),
        ("a guard without its `or START offset w` half", "without the process guard",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: host_turns(b)["targets"][0]
                             .update(expr=host_turns(b)["targets"][0]["expr"].replace(
                                 " or %s offset $__interval)" % START, ")")))),
        ("a bare gauge", "is read with no window",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: by_title(b, "snapshot age")[
             "targets"][0].update(
                 expr='max(voidforge_host_snapshot_age_seconds{job="voidforge-server"})'))),
        ("or vector(0) on a dashboard", "`or vector(0)` on a dashboard",
         lambda d: edit_json(board(d, "vf-pipeline.json"), lambda b: b["panels"][0]["targets"][0]
                             .update(expr=b["panels"][0]["targets"][0]["expr"] + " or vector(0)"))),
        ("instance=~\".+\" for job", "has no job=",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: by_title(b, "snapshot age")[
             "targets"][0].update(expr=by_title(b, "snapshot age")["targets"][0]["expr"].replace(
                 'job="voidforge-server"', 'instance=~".+"')))),
        ("an absence rule whose no data is OK", "noDataState isn't Alerting",
         lambda d: edit_yaml(rules(d), lambda r: rule0(r).update(noDataState="OK"))),
        ("the verdict's DIVERGED mapped green", "voidforge_replay_verdict 2 is drawn",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: by_title(b, "verdict")[
             "fieldConfig"]["defaults"]["mappings"][0]["options"]["2"].update(color="green"))),
        ("the verdict's off unmapped", "voidforge_replay_verdict -1 is drawn unmapped",
         lambda d: edit_json(board(d, "vf-host.json"), lambda b: by_title(b, "verdict")[
             "fieldConfig"]["defaults"]["mappings"][0]["options"].pop("-1"))),
        ("dex not answering mapped green", "httpcheck_status 0 is drawn",
         lambda d: edit_json(board(d, "vf-stack.json"), lambda b: by_title(
             b, "dex answers its discovery URL")["fieldConfig"]["defaults"]["mappings"][0][
                 "options"]["0"].update(color="green"))),
        ("dex's failures without their own mapping", "httpcheck_error 1 is drawn",
         lambda d: edit_json(board(d, "vf-stack.json"), lambda b: by_title(
             b, "dex answers its discovery URL")["fieldConfig"].update(overrides=[]))),
        ("a missing mount source", "doesn't exist",
         lambda d: os.remove(os.path.join(d, "deploy", "grafana", "provisioning", "dashboards",
                                          "voidforge.yaml"))),
        ("an unmounted rules file", "doesn't mount deploy/grafana/provisioning/alerting",
         lambda d: edit_yaml(os.path.join(d, "deploy", "compose.yaml"),
                             lambda c: c["services"]["otel-lgtm"]["volumes"].pop(1))),
    ]
    failed = 0
    clean = check(repo)
    if clean:
        print("FAIL self-test: the committed files don't pass: %s" % clean)
        return 1
    for name, expect, plant in cases:
        with tempfile.TemporaryDirectory() as d:
            shutil.copytree(os.path.join(repo, "deploy"), os.path.join(d, "deploy"))
            plant(d)
            errors = check(d)
            if any(expect in e for e in errors):
                print("ok   planted %s: %s" % (name, next(e for e in errors if expect in e)))
            else:
                failed += 1
                print("FAIL planted %s: expected %r, got %s" % (name, expect, errors))
    if "--promtool" in sys.argv:
        errors, n = promtool(repo)
        if errors:
            failed += 1
            print("FAIL promtool on the committed files: %s" % errors)
        else:
            print("ok   promtool parses the committed files' %d PromQL queries" % n)
        with tempfile.TemporaryDirectory() as d:
            shutil.copytree(os.path.join(repo, "deploy"), os.path.join(d, "deploy"))
            edit_json(board(d, "vf-host.json"), lambda b: first_prom(b).update(
                expr="max(voidforge_host_inbox_depth{job=\"voidforge-server\"}[30s)"))
            errors, _ = promtool(d)
            if any(e.startswith("promtool:") for e in errors):
                print("ok   planted a PromQL syntax error: %s" % errors[-1][:200])
            else:
                failed += 1
                print("FAIL planted a PromQL syntax error: promtool passed it: %s" % errors)
        # QA's F1's mutant: the rule and the panel without the guard, past check 8's regex.
        with tempfile.TemporaryDirectory() as d:
            shutil.copytree(os.path.join(repo, "deploy"), os.path.join(d, "deploy"))
            edit_yaml(rules(d), lambda r: [m["model"].update(expr=unguard(m["model"]["expr"]))
                                           for m in errors_rule(r)["data"] if "expr" in m["model"]])
            edit_json(board(d, "vf-api.json"), lambda b: api_5xx(b)["targets"][0].update(
                expr=unguard(api_5xx(b)["targets"][0]["expr"])))
            errors = born_tests(d)
            # The gap case is evaluated at 21m, the recreate case's B at 11m.
            gap = errors and 'rule_a", time: 21m,' in errors[0] and 'rule_b", time: 11m,' in errors[0]
            if gap:
                print("ok   the unguarded birth form fails born.test.yaml's gap and recreate cases")
            else:
                failed += 1
                print("FAIL the unguarded birth form passed born.test.yaml: %s" % errors)
        # R1-1's mutant: the guard with a 15 s slack, past check 8's regex.
        with tempfile.TemporaryDirectory() as d:
            shutil.copytree(os.path.join(repo, "deploy"), os.path.join(d, "deploy"))
            narrow = lambda e: e.replace("+ 60)", "+ 15)")
            edit_yaml(rules(d), lambda r: [m["model"].update(expr=narrow(m["model"]["expr"]))
                                           for m in errors_rule(r)["data"] if "expr" in m["model"]])
            edit_json(board(d, "vf-api.json"), lambda b: api_5xx(b)["targets"][0].update(
                expr=narrow(api_5xx(b)["targets"][0]["expr"])))
            errors = born_tests(d)
            # Both late cases evaluate the panel at 11m; no other case does.
            late = errors and errors[0].count('panel_5xx", time: 11m,') == 2
            if late:
                print("ok   a 15 s slack fails born.test.yaml's late-first-export cases (R1-1)")
            else:
                failed += 1
                print("FAIL a 15 s slack passed born.test.yaml's late-export cases: %s" % errors)
    return 1 if failed else 0


def main():
    args = sys.argv[1:]
    if "--self-test" in args:
        sys.exit(self_test())
    root = args[args.index("--root") + 1] if "--root" in args else os.getcwd()
    if "--promtool" in args:
        errors, n = promtool(root)
    else:
        errors, n = check(root), None
    for e in errors:
        print("FAIL %s" % e)
    if errors:
        sys.exit(1)
    print("ok   deploy/grafana: dashboards, alert rules and their mounts (P7.5, D-080; P7.6a, "
          "D-081)")
    if n is not None:
        print("ok   promtool parses all %d PromQL queries (Prometheus 3.15.0, no network)" % n)


main()
