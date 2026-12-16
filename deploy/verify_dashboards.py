#!/usr/bin/env python3
"""Every Voidforge dashboard query and alert-rule query, run live through Grafana (P7.5, D-080).

It reads deploy/grafana from the repo and runs each panel's queries through Grafana's datasource
proxy on localhost:3000, over the last --minutes (default 30): PromQL as range queries at the step
Grafana renders the panel at, LogQL as range queries ($__auto as 1m), TraceQL as a Tempo search.
This is where LogQL and TraceQL are parsed; check-grafana.py parses the PromQL offline.

The step is the panel's `interval`, else the Prometheus datasource's `timeInterval` read from
this Grafana (otel-lgtm's is 60 s), and never under the range over 1,000 points: what Grafana
itself uses as the minimum. A `last_over_time` window shorter than twice that step fails: an
outage shorter than the step plus the window would draw as no gap (QA's F1).

Per panel it prints `data`, `zero` (every value 0), `empty` or `ERROR`. A panel whose description has "Empty until:"
names the safe test event that fills it: a healthy bot run leaves it empty, and that is not a
failure unless --all asks for every panel's data (after QA has fired each test event). It fails
on any ERROR, on an empty panel not so marked, and on an absence rule query that returns nothing
(each ends in `or vector(0)`); an errors rule's query may be empty (NoData without traffic,
D-081). With --all, a marked panel needs a non-zero value, not just a series. `$__interval` is
the panel's step; `$player` is --player's UUID, else empty.

Usage: verify_dashboards.py [--minutes N] [--all] [--grafana URL] [--player UUID]
"""

import json
import math
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

import yaml

HERE = os.path.dirname(os.path.abspath(__file__))
# The vf-api `player` variable's value (--player UUID); empty matches no player.
PLAYER = sys.argv[sys.argv.index("--player") + 1] if "--player" in sys.argv else ""


def get(url):
    try:
        with urllib.request.urlopen(url, timeout=30) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        return e.code, {"error": e.read().decode(errors="replace")[:300]}
    except (urllib.error.URLError, OSError, ValueError) as e:
        return 0, {"error": str(e)}


def seconds(text):
    m = re.fullmatch(r"(\d+)(ms|s|m|h)", str(text or "").strip())
    if not m:
        return 0
    return int(m.group(1)) * {"ms": 0.001, "s": 1, "m": 60, "h": 3600}[m.group(2)]


def nonzero(values):
    for v in values:
        try:
            if float(v) != 0:
                return True
        except (TypeError, ValueError):
            return True   # a log line
    return False


def run(grafana, target, ds, start, end, step=15):
    """(state, detail) for one target: state is data, empty or error."""
    proxy = grafana + "/api/datasources/proxy/uid/"
    if ds == "prometheus":
        # Grafana's $__interval is the step it renders at (P7.6a's count-from-birth panels).
        expr = target["expr"].replace("$__interval_ms", "%d" % (math.ceil(step) * 1000))
        expr = expr.replace("$__interval", "%ds" % math.ceil(step))
        q = {"query": expr, "start": start, "end": end, "step": step}
        status, body = get(proxy + "prometheus/api/v1/query_range?" + urllib.parse.urlencode(q))
        if status != 200 or body.get("status") != "success":
            return "error", body.get("error", status)
        series = body["data"]["result"]
        values = [v[1] for r in series for v in r.get("values", [])]
        state = "empty" if not series else ("data" if nonzero(values) else "zero")
        return state, "%d series at a %s s step" % (len(series), step)
    if ds == "loki":
        expr = target["expr"].replace("$__auto", "1m")
        q = {"query": expr, "start": int(start * 1e9), "end": int(end * 1e9), "limit": 100,
             "step": "60s"}
        status, body = get(proxy + "loki/loki/api/v1/query_range?" + urllib.parse.urlencode(q))
        if status != 200 or body.get("status") != "success":
            return "error", body.get("error", status)
        result = body["data"]["result"]
        values = [v[1] for r in result for v in r.get("values", [])]
        state = "empty" if not values else ("data" if nonzero(values) else "zero")
        return state, "%d streams/series, %d values" % (len(result), len(values))
    if ds == "tempo":
        q = {"q": target["query"].replace("$player", PLAYER), "start": int(start),
             "end": int(end), "limit": 20}
        if target.get("spss"):
            q["spss"] = target["spss"]
        status, body = get(proxy + "tempo/api/search?" + urllib.parse.urlencode(q))
        if status != 200 or "traces" not in body:
            return "error", body.get("error", body if status == 200 else status)
        n = len(body["traces"])
        spans = sum(len(ss.get("spans", [])) for t in body["traces"]
                    for ss in t.get("spanSets") or [t.get("spanSet") or {}])
        return ("data" if n else "empty"), "%d traces, %d spans" % (n, spans)
    return "error", "unknown datasource %s" % ds


def main():
    args = sys.argv[1:]
    minutes = int(args[args.index("--minutes") + 1]) if "--minutes" in args else 30
    grafana = args[args.index("--grafana") + 1] if "--grafana" in args else "http://localhost:3000"
    require_all = "--all" in args
    end = time.time()
    start = end - minutes * 60
    failures, total = [], 0
    status, body = get(grafana + "/api/datasources/uid/prometheus")
    if status != 200:
        print("FAIL the Prometheus datasource can't be read: %s" % body)
        sys.exit(1)
    ds_min = seconds((body.get("jsonData") or {}).get("timeInterval")) or 15
    floor = math.ceil((end - start) / 1000)
    print("the Prometheus datasource's minimum step is %g s" % ds_min)
    ddir = os.path.join(HERE, "grafana", "dashboards")
    for name in sorted(os.listdir(ddir)):
        if not name.endswith(".json"):
            continue
        with open(os.path.join(ddir, name)) as f:
            board = json.load(f)
        print("## %s (%s)" % (board["title"], board["uid"]))
        for p in board["panels"]:
            if p.get("type") == "row":
                continue
            marked = "Empty until:" in p.get("description", "")
            states = []
            step = max(seconds(p.get("interval")) or ds_min, floor)
            for t in p.get("targets", []):
                ds = (t.get("datasource") or p["datasource"])["uid"]
                if ds == "prometheus":
                    for w in re.findall(r"last_over_time\([^\[]*\[(\d+[smh])\]", t["expr"]):
                        if seconds(w) < 2 * step:
                            failures.append("%s %r %s: a %s window at Grafana's %g s step draws "
                                            "no gap for a short outage (QA's F1)"
                                            % (board["uid"], p["title"], t["refId"], w, step))
                state, detail = run(grafana, t, ds, start, end, step)
                total += 1
                states.append(state)
                print("   %-5s %s/%s %s: %s" % (state, board["uid"], t["refId"], p["title"], detail))
                if state == "error":
                    failures.append("%s %r %s: %s" % (board["uid"], p["title"], t["refId"], detail))
            if "data" not in states and "error" not in states and not (
                    "zero" in states and not (require_all and marked)):
                if require_all or not marked:
                    failures.append("%s %r: empty%s" % (board["uid"], p["title"],
                                                        "" if marked else " (not marked Empty until)"))
                else:
                    event = p["description"].split("Empty until:")[1].strip()
                    print("         (naturally empty until: %s)" % event)

    print("## alert rules")
    with open(os.path.join(HERE, "grafana", "provisioning", "alerting", "voidforge.yaml")) as f:
        rules = yaml.safe_load(f)
    for group in rules["groups"]:
        for r in group["rules"]:
            for d in r["data"]:
                if d["datasourceUid"] != "prometheus":
                    continue
                q = {"query": d["model"]["expr"], "time": end}
                status, body = get(grafana + "/api/datasources/proxy/uid/prometheus/api/v1/query?"
                                   + urllib.parse.urlencode(q))
                total += 1
                if status != 200 or body.get("status") != "success":
                    failures.append("%s %s: %s" % (r["uid"], d["refId"], body.get("error", status)))
                    print("   ERROR %s/%s" % (r["uid"], d["refId"]))
                    continue
                values = [s["value"][1] for s in body["data"]["result"]]
                print("   %-5s %s/%s: %s" % ("data" if values else "empty", r["uid"], d["refId"], values))
                # An errors rule (P7.6a, D-081) is NoData without traffic, on purpose.
                if not values and (r.get("labels") or {}).get("voidforge") == "errors":
                    print("         (NoData: under 20 requests in 5 minutes)")
                # A progress rule (P7.6b, D-082) is NoData until serve publishes, and with
                # serve gone: no value then is a failure, but not one vector(0) should hide.
                elif not values and (r.get("labels") or {}).get("voidforge") == "progress":
                    failures.append("%s %s: no value (is serve running and publishing?)"
                                    % (r["uid"], d["refId"]))
                elif not values:
                    failures.append("%s %s: no value (or vector(0) should give one)"
                                    % (r["uid"], d["refId"]))
    status, body = get(grafana + "/api/prometheus/grafana/api/v1/rules")
    if status == 200:
        for g in body["data"]["groups"]:
            for r in g["rules"]:
                print("   state %s: %s (%s)" % (r["name"], r["state"], r.get("health")))
                if r.get("health") not in ("ok", None):
                    failures.append("rule %s: health %s: %s" % (r["name"], r.get("health"),
                                                               r.get("lastError", "")))
    for f in failures:
        print("FAIL %s" % f)
    if failures:
        sys.exit(1)
    print("ok   %d queries ran over the last %d minutes; every panel has data or is marked "
          "naturally empty" % (total, minutes) if not require_all else
          "ok   %d queries ran over the last %d minutes; every panel has data" % (total, minutes))


main()
