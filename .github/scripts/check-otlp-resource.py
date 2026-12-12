#!/usr/bin/env python3
"""The build identity on what a binary actually exports over OTLP (P7.1, decision log D-076).

Runs one binary's telemetry check (D-064: it records one telemetry_check span and exits) with
OTEL_EXPORTER_OTLP_ENDPOINT pointed at a fake collector on 127.0.0.1, decodes the protobuf trace
export it receives, and checks the resource of the span batch:
  service.name      equals --service
  voidforge.commit  equals --commit (a full 40-hex commit; never `unknown`)
  voidforge.build   equals --build
  voidforge.release equals --release, or is absent without one
  service.version   the release when given, else the build
The command after `--` is run as given, with the endpoint added to its environment; for a container,
pass `{endpoint}` in it (for example `-e OTEL_EXPORTER_OTLP_ENDPOINT={endpoint}`) and run it with
host networking.

Usage: check-otlp-resource.py --service S --commit C --build B [--release R] -- <command...>
Exit codes: 0 the resource matched; 1 it didn't, or nothing arrived; 2 usage.
"""
import argparse
import http.server
import os
import queue
import re
import subprocess
import sys
import threading

TIMEOUT_S = 60


def varint(buf, i):
    shift = value = 0
    while True:
        b = buf[i]
        i += 1
        value |= (b & 0x7F) << shift
        if b < 0x80:
            return value, i
        shift += 7


def fields(buf):
    """(field number, wire type, value) for each field of one protobuf message; a
    length-delimited value is its bytes."""
    i = 0
    while i < len(buf):
        key, i = varint(buf, i)
        number, wire = key >> 3, key & 7
        if wire == 0:
            value, i = varint(buf, i)
        elif wire == 1:
            value, i = buf[i:i + 8], i + 8
        elif wire == 2:
            n, i = varint(buf, i)
            value, i = buf[i:i + n], i + n
        elif wire == 5:
            value, i = buf[i:i + 4], i + 4
        else:
            raise ValueError("unsupported wire type %d" % wire)
        yield number, wire, value


def resources(export):
    """Each ResourceSpans' resource attributes with string values, as dicts.
    ExportTraceServiceRequest{1: ResourceSpans{1: Resource{1: KeyValue{1: key, 2: AnyValue{1: string}}}}}."""
    out = []
    for n, w, resource_spans in fields(export):
        if n != 1 or w != 2:
            continue
        attrs = {}
        for rn, rw, resource in fields(resource_spans):
            if rn != 1 or rw != 2:
                continue
            for an, aw, kv in fields(resource):
                if an != 1 or aw != 2:
                    continue
                parts = {k: v for k, _, v in fields(kv)}
                key = parts.get(1, b"").decode()
                value = {k: v for k, _, v in fields(parts.get(2, b""))}
                if 1 in value:
                    attrs[key] = value[1].decode()
        out.append(attrs)
    return out


def collector():
    received = queue.Queue()

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers.get("content-length", 0)))
            received.put((self.path, body))
            self.send_response(200)
            self.send_header("content-length", "0")
            self.end_headers()

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, received


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--service", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--build", required=True)
    parser.add_argument("--release")
    parser.add_argument("command", nargs="+")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        parser.error("--commit must be a full 40-hex commit, not %r" % args.commit)
    server, received = collector()
    endpoint = "http://127.0.0.1:%d" % server.server_address[1]
    command = [part.replace("{endpoint}", endpoint) for part in args.command]
    env = dict(os.environ, OTEL_EXPORTER_OTLP_ENDPOINT=endpoint)
    env.pop("VOIDFORGE_RELEASE", None)
    if args.release is not None:
        env["VOIDFORGE_RELEASE"] = args.release
    run = subprocess.run(command, env=env, capture_output=True, text=True, timeout=TIMEOUT_S)
    label = "%s (%s)" % (args.service, " ".join(command[:3]))
    if run.returncode != 0:
        print("FAIL: %s exited %d: %s" % (label, run.returncode, run.stderr.strip()[-500:]))
        return 1
    try:
        while True:
            path, body = received.get(timeout=10)
            if path == "/v1/traces":
                break
    except queue.Empty:
        print("FAIL: %s: no trace export arrived" % label)
        return 1
    found = resources(body)
    want = {"service.name": args.service, "voidforge.commit": args.commit, "voidforge.build": args.build,
            "service.version": args.release or args.build}
    bad = []
    for attrs in found:
        for key, value in want.items():
            if attrs.get(key) != value:
                bad.append("%s is %r, not %r" % (key, attrs.get(key), value))
        if attrs.get("voidforge.release") != args.release:
            bad.append("voidforge.release is %r, not %r" % (attrs.get("voidforge.release"), args.release))
    if not found or bad:
        print("FAIL: %s: the exported resource: %s" % (label, "; ".join(bad) or "no resource"))
        return 1
    print("ok: %s exported service.version=%s, voidforge.build=%s, voidforge.commit=%s, voidforge.release=%s"
          % (label, want["service.version"], args.build, args.commit, args.release))
    return 0


if __name__ == "__main__":
    sys.exit(main())
