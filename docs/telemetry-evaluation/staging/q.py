#!/usr/bin/env python3
"""Evidence queries against the qa-p72 Grafana (staging tool). Prints one line per series.

    q.py prom START END STEP 'promql' ['promql' …]     START/END as HH:MM:SS UTC today, STEP in s
    q.py traceql START END 'traceql' [limit]           search; prints trace id, root, duration
    q.py trace TRACEID                                 spans: name, duration, status, events
"""
import json, sys, urllib.parse, urllib.request, datetime as dt

G = "http://127.0.0.1:3000/api/datasources/proxy/uid"


def get(url):
    with urllib.request.urlopen(url, timeout=60) as r:
        return json.load(r)


def ts(hms):
    d = dt.datetime.now(dt.timezone.utc).date()
    t = dt.datetime.strptime(hms, "%H:%M:%S").time()
    return int(dt.datetime.combine(d, t, dt.timezone.utc).timestamp())


def fmt(v):
    f = float(v)
    return "nan" if f != f else f"{f:.3g}"


cmd = sys.argv[1]
if cmd == "prom":
    start, end, step = ts(sys.argv[2]), ts(sys.argv[3]), sys.argv[4]
    for q in sys.argv[5:]:
        print(q)
        u = f"{G}/prometheus/api/v1/query_range?" + urllib.parse.urlencode(
            {"query": q, "start": start, "end": end, "step": step})
        for s in get(u)["data"]["result"]:
            lab = ",".join(f"{k}={v}" for k, v in s["metric"].items() if k != "__name__")
            pts = " ".join(dt.datetime.fromtimestamp(t, dt.timezone.utc).strftime("%M:%S") + "=" + fmt(v)
                           for t, v in s["values"])
            print(f"  {{{lab}}} {pts}")
elif cmd == "traceql":
    start, end, q = ts(sys.argv[2]), ts(sys.argv[3]), sys.argv[4]
    lim = sys.argv[5] if len(sys.argv) > 5 else "50"
    u = f"{G}/tempo/api/search?" + urllib.parse.urlencode({"q": q, "start": start, "end": end, "limit": lim})
    for t in get(u).get("traces", []):
        st = dt.datetime.fromtimestamp(int(t["startTimeUnixNano"]) / 1e9, dt.timezone.utc).strftime("%H:%M:%S.%f")[:-3]
        print(t["traceID"], st, t.get("rootServiceName"), t.get("rootTraceName"), t.get("durationMs"), "ms")
elif cmd == "trace":
    d = get(f"{G}/tempo/api/traces/{sys.argv[2]}")
    for b in d.get("batches", []):
        svc = next((a["value"].get("stringValue") for a in b["resource"]["attributes"] if a["key"] == "service.name"), "?")
        for ss in b.get("scopeSpans", []):
            for s in ss["spans"]:
                dur = (int(s["endTimeUnixNano"]) - int(s["startTimeUnixNano"])) / 1e6
                at = {a["key"]: list(a["value"].values())[0] for a in s.get("attributes", [])}
                st = dt.datetime.fromtimestamp(int(s["startTimeUnixNano"]) / 1e9, dt.timezone.utc).strftime("%H:%M:%S.%f")[:-3]
                print(f"{st} {svc} {s['name']} {dur:.1f}ms status={s.get('status', {})} {at}")
                for e in s.get("events", []):
                    ea = {a["key"]: list(a["value"].values())[0] for a in e.get("attributes", [])}
                    print(f"    event: {e.get('name')} {ea}")
