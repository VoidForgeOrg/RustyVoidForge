#!/usr/bin/env python3
"""A running container's /version against its image's OCI labels (P7.1, decision log D-076).

For each SERVICE=CONTAINER=URL: reads the image the container runs (`docker inspect`), that image's
labels, and GET URL/version from the running container. It checks:
  commit  equals org.opencontainers.image.revision, a full 40-hex commit (never `unknown`)
  build   equals org.opencontainers.image.version
  service is voidforge-SERVICE
  release equals --release, or is null when --release is empty
  the answer is JSON with exactly service, build, commit and release, and Cache-Control no-store
It compares what the running binary says with what the image is labelled, never two copies of a
build argument.

Usage: check-version.py --release R SERVICE=CONTAINER=URL...   (R may be empty: no release)
Exit codes: 0 every check passed; 1 a check failed; 2 a check couldn't run.
"""
import argparse
import json
import re
import subprocess
import sys
import urllib.request

REVISION = "org.opencontainers.image.revision"
VERSION = "org.opencontainers.image.version"


def inspect(fmt, target):
    out = subprocess.run(["docker", "inspect", "-f", fmt, target], capture_output=True, text=True)
    if out.returncode != 0:
        print("error: docker inspect %s: %s" % (target, out.stderr.strip()), file=sys.stderr)
        sys.exit(2)
    return out.stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--release", required=True, help="the expected release; empty for none")
    parser.add_argument("checks", nargs="+", metavar="SERVICE=CONTAINER=URL")
    args = parser.parse_args()
    release = args.release or None
    failed = False
    for check in args.checks:
        service, container, url = check.split("=", 2)
        image = inspect("{{.Image}}", container)
        labels = json.loads(inspect("{{json .Config.Labels}}", image)) or {}
        with urllib.request.urlopen(url.rstrip("/") + "/version", timeout=5) as r:
            cache = r.headers.get("Cache-Control")
            body = json.loads(r.read())
        want = {"service": "voidforge-" + service, "build": labels.get(VERSION),
                "commit": labels.get(REVISION), "release": release}
        problems = []
        if not re.fullmatch(r"[0-9a-f]{40}", labels.get(REVISION) or ""):
            problems.append("the image's revision label %r isn't a full commit" % labels.get(REVISION))
        if body != want:
            problems.append("/version is %s, the image's labels say %s" % (json.dumps(body), json.dumps(want)))
        if cache != "no-store":
            problems.append("Cache-Control is %r, not no-store" % cache)
        if problems:
            failed = True
            print("FAIL: %s (container %s, image %s): %s" % (service, container[:12], image[7:19], "; ".join(problems)))
        else:
            print("ok: %s (container %s, image %s): /version commit %s = its revision label, build %s = its "
                  "version label, release %s" % (service, container[:12], image[7:19], body["commit"],
                                                 body["build"], json.dumps(release)))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
