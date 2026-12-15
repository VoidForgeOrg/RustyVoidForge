#!/usr/bin/env python3
"""Every Voidforge dashboard query and alert-rule query, run live through Grafana (P7.5, D-080).

It reads deploy/grafana from the repo and runs each panel's queries through Grafana's datasource
proxy on localhost:3000, over the last --minutes (default 30): PromQL as range queries, LogQL
as range queries ($__auto as 1m), TraceQL as a Tempo search. This is where LogQL and TraceQL are
parsed; check-grafana.py parses the PromQL offline.

Per panel it prints `data`, `empty` or `ERROR`. A panel whose description has "Empty until:"
names the safe test event that fills it: a healthy bot run leaves it empty, and that is not a
failure unless --all asks for every panel's data (after QA has fired each test event). It fails
on any ERROR, on an empty panel not so marked, and on a rule query that returns nothing (each
ends in `or vector(0)`).

Usage: verify_dashboards.py [--minutes N] [--all] [--grafana URL]
"""

import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

import yaml

HERE = os.path.dirname(os.path.abspath(__file__))


def get(url):
    try:
        with urllib.request.urlopen(url, timeout=30) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        return e.code, {"error": e.read().decode(errors="replace")[:300]}
    except (urllib.error.URLError, OSError, ValueError) as e:
        return 0, {"error": str(e)}


def run(grafana, target, ds, start, end):
    """(state, detail) for one target: state is data, empty or error."""
    proxy = grafana + "/api/datasources/proxy/uid/"
    if ds == "prometheus":
        q = {"query": target["expr"], "start": start, "end": end, "step": 15}
        status, body = get(proxy + "prometheus/api/v1/query_range?" + urllib.parse.urlencode(q))
        if status != 200 or body.get("status") != "success":
            return "error", body.get("error", status)
        series = body["data"]["result"]
        return ("data" if series else "empty"), "%d series" % len(series)
    if ds == "loki":
        expr = target["expr"].replace("$__auto", "1m")
        q = {"query": expr, "start": int(start * 1e9), "end": int(end * 1e9), "limit": 100,
             "step": "60s"}
        status, body = get(proxy + "loki/loki/api/v1/query_range?" + urllib.parse.urlencode(q))
        if status != 200 or body.get("status") != "success":
            return "error", body.get("error", status)
        result = body["data"]["result"]
        n = sum(len(r.get("values", [])) for r in result)
        return ("data" if n else "empty"), "%d streams/series, %d values" % (len(result), n)
    if ds == "tempo":
        q = {"q": target["query"], "start": int(start), "end": int(end), "limit": 20}
        status, body = get(proxy + "tempo/api/search?" + urllib.parse.urlencode(q))
        if status != 200 or "traces" not in body:
            return "error", body.get("error", body if status == 200 else status)
        n = len(body["traces"])
        return ("data" if n else "empty"), "%d traces" % n
    return "error", "unknown datasource %s" % ds


def main():
    args = sys.argv[1:]
    minutes = int(args[args.index("--minutes") + 1]) if "--minutes" in args else 30
    grafana = args[args.index("--grafana") + 1] if "--grafana" in args else "http://localhost:3000"
    require_all = "--all" in args
    end = time.time()
    start = end - minutes * 60
    failures, total = [], 0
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
            for t in p.get("targets", []):
                ds = (t.get("datasource") or p["datasource"])["uid"]
                state, detail = run(grafana, t, ds, start, end)
                total += 1
                states.append(state)
                print("   %-5s %s/%s %s: %s" % (state, board["uid"], t["refId"], p["title"], detail))
                if state == "error":
                    failures.append("%s %r %s: %s" % (board["uid"], p["title"], t["refId"], detail))
            if "data" not in states and "error" not in states:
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
                if not values:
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
