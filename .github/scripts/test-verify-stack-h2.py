#!/usr/bin/env python3
"""The HTTP/2 check verify_stack.py runs on dex's gRPC (5557) and OTLP/gRPC (4317) (P7.3's G0.3,
D-078), against local fixtures: only a real SETTINGS frame passes. A server that accepts and never
answers (a paused collector), a truncated or malformed reply, another frame type, plain HTTP/1.1,
or a closed port each fail, within the bound.

Usage: test-verify-stack-h2.py   (run from the repository root)
"""
import os
import socket
import sys
import threading
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "deploy"))
import verify_stack  # noqa: E402

SETTINGS = b"\x00\x00\x06\x04\x00\x00\x00\x00\x00" + b"\x00\x03\x00\x00\x00\x64"


def fixture(reply, hold=False):
    """A local server that reads the preface, sends `reply` (or nothing), then holds or closes."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    port = listener.getsockname()[1]

    def serve():
        while True:
            conn, _ = listener.accept()
            conn.recv(len(verify_stack.H2_PREFACE))
            if reply:
                conn.sendall(reply)
            if hold:
                threading.Timer(30, conn.close).start()
            else:
                conn.close()

    threading.Thread(target=serve, daemon=True).start()
    return port


def closed_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def main():
    cases = [
        ("a SETTINGS frame", fixture(SETTINGS, hold=True), True),
        ("an empty SETTINGS frame", fixture(SETTINGS[:9], hold=True), True),
        ("accepts and never answers (a paused collector)", fixture(b"", hold=True), False),
        ("a truncated header", fixture(SETTINGS[:5]), False),
        ("a GOAWAY frame", fixture(b"\x00\x00\x08\x07\x00\x00\x00\x00\x00", hold=True), False),
        ("SETTINGS on a stream", fixture(b"\x00\x00\x00\x04\x00\x00\x00\x00\x01", hold=True), False),
        ("a SETTINGS length not a multiple of 6", fixture(b"\x00\x00\x05\x04\x00\x00\x00\x00\x00", hold=True), False),
        ("plain HTTP/1.1", fixture(b"HTTP/1.1 400 Bad Request\r\n\r\n"), False),
        ("a closed port", closed_port(), False),
    ]
    failed = 0
    for name, port, want in cases:
        started = time.monotonic()
        answers, why = verify_stack.h2_answers("127.0.0.1", port, timeout=1.0)
        took = time.monotonic() - started
        good = answers == want and took < 2.0
        failed += not good
        print("%s: %s -> %s%s (%.1f s)" % ("ok" if good else "FAIL", name, answers, "" if why is None else ", " + why, took))
    if failed:
        print("error: %d case(s) failed" % failed, file=sys.stderr)
        return 1
    print("ok: only a real HTTP/2 SETTINGS frame passes, every wait bounded")
    return 0


if __name__ == "__main__":
    sys.exit(main())
