#!/usr/bin/env python3
"""The images' checks (Technical Plan P5.2; decision log D-065).

  --static  (the lint job) dockerfiles/Dockerfile pins every base by digest, its builder is the
            toolchain rust-toolchain.toml names, and deploy/compose.images.yaml is a project of its
            own: named voidforge-images, none of the owner's services (postgres, dex, otel-lgtm),
            no volumes, no published ports, no build section, VOIDFORGE_DATABASE_URL without a
            default, and a server stop grace period that covers a clean stop (40 s). Every docker
            compose call on that file names the project with -p, since an inherited
            COMPOSE_PROJECT_NAME outranks `name:` (R1-1); only the justfile's images-up and
            images-down name voidforge-images itself, every script a project of its own (R1-G2).
  --built   (the images job, after `just images`) voidforge-server:local and voidforge-web:local
            run as 65532:65532, are at most MAX_MB each, and hold no shell, no cargo and no
            sources; prints each one's size and user. The size is the bytes of the image's own
            filesystem: the regular files in `docker export` of a created (never started)
            container. Docker's `.Size` depends on the image store (overlay2: unpacked; the
            containerd store: unpacked plus the compressed layers, about 1.5 times as much:
            the Phase 5 gate's QA-1), the files don't, so the bound means the same on CI and on
            a developer's machine. `.Size` is printed beside it. The container's name carries the
            PID and a random part (PIDs repeat across sandboxes' PID namespaces: R2's D1), and only
            the container this run created, by the ID `docker create` returned, is removed, on
            every path, a failure or a signal included. test-check-images.py is the regression.

Usage: check-images.py --static | --built   (run from the repository root)
Exit codes: 0 every check passed; 1 a check failed; 2 the checks couldn't run.
"""
import json
import os
import re
import signal
import subprocess
import sys
import tarfile
import uuid

DOCKERFILE = "dockerfiles/Dockerfile"
COMPOSE = "deploy/compose.images.yaml"
PROJECT = "voidforge-images"
OWNER_SERVICES = {"postgres", "dex", "otel-lgtm"}
IMAGES = {"voidforge-server:local": "/usr/local/bin/voidforge-server", "voidforge-web:local": "/usr/local/bin/voidforge-web"}
USER = "65532:65532"
MAX_MB = 64
# The OCI labels both images carry (P7.1, D-076): the revision is the full commit /version reports.
SOURCE = "https://github.com/VoidForgeOrg/RustyVoidForge"
LABEL_KEYS = ["org.opencontainers.image.revision", "org.opencontainers.image.version",
              "org.opencontainers.image.source"]
# Paths a runtime layer must not hold: a shell, the toolchain, the sources.
ABSENT = ["/bin/sh", "/usr/local/cargo", "/usr/local/rustup", "/src"]

failures = []


def check(condition, message):
    print(("pass: " if condition else "FAIL: ") + message)
    if not condition:
        failures.append(message)


# Every file that runs docker compose on the images' file (R1-1).
CALLERS = [".github/scripts/e2e.sh", ".github/scripts/images-compose.sh", "justfile", ".github/workflows/ci.yml"]


def static(dockerfile=DOCKERFILE, compose=COMPOSE, toolchain="rust-toolchain.toml", callers=CALLERS):
    text = open(dockerfile).read()
    stages = set()
    froms = re.findall(r"^FROM\s+(\S+)(?:\s+AS\s+(\S+))?\s*$", text, re.M | re.I)
    check(bool(froms), "%s has FROM lines" % dockerfile)
    for image, stage in froms:
        pinned = re.fullmatch(r"[^@\s]+@sha256:[0-9a-f]{64}", image) is not None
        check(pinned or image in stages, "FROM %s is pinned by digest (or an earlier stage)" % image)
        if stage:
            stages.add(stage)
    channel = re.search(r'^channel\s*=\s*"([^"]+)"', open(toolchain).read(), re.M).group(1)
    builder = froms[0][0] if froms else ""
    check(builder.startswith("rust:%s-" % channel),
          "the builder (%s) is the toolchain rust-toolchain.toml names (%s)" % (builder.split("@")[0], channel))
    check("RUSTUP_TOOLCHAIN=%s" % channel in text, "RUSTUP_TOOLCHAIN names the same toolchain (%s)" % channel)
    # D-076: each final stage labels the image with all three keys, and the identity's args come
    # after the dependency cook, so a new commit or run doesn't invalidate it.
    for stage in ("server", "web"):
        body = re.search(r"^FROM\s+\S+\s+AS\s+%s\s*$(.*?)(?=^FROM\s|\Z)" % stage, text, re.M | re.S | re.I)
        check(body is not None and all(k in body.group(1) for k in LABEL_KEYS),
              "the %s stage carries the OCI labels %s" % (stage, ", ".join(LABEL_KEYS)))
    cook, arg = text.find("cargo chef cook"), text.find("ARG VOIDFORGE_BUILD")
    check(0 <= cook < arg, "the identity's ARGs come after the dependency cook")
    for path in ("justfile", ".github/workflows/ci.yml"):
        lines = open(path).read().replace("\\\n", " ").splitlines()
        for line in (l for l in lines if "docker build" in l and DOCKERFILE in l):
            check('VOIDFORGE_GIT_SHA="$(git rev-parse HEAD)"' in line and "VOIDFORGE_BUILD=" in line,
                  "%s's image build passes the checked-out full commit and the build: %s" % (path, line.strip()[:120]))

    env = dict(os.environ, VOIDFORGE_DATABASE_URL="postgres://x@localhost/voidforge_e2e_0_0",
               VOIDFORGE_WEB_CLIENT_SECRET="x")
    # The file's own name is what's checked here, whatever this shell inherits.
    env.pop("COMPOSE_PROJECT_NAME", None)
    out = subprocess.run(["docker", "compose", "-f", compose, "config", "--format", "json"],
                         env=env, capture_output=True, text=True)
    if out.returncode != 0:
        check(False, "docker compose config reads %s: %s" % (compose, out.stderr.strip()))
        return
    config = json.loads(out.stdout)
    check(config.get("name") == PROJECT, "the project is %s (got %r), never the owner's voidforge" % (PROJECT, config.get("name")))
    services = config.get("services", {})
    check(not OWNER_SERVICES & set(services), "no owner service in it (%s)" % ", ".join(sorted(services)))
    check(not config.get("volumes"), "no volumes")
    for name, service in services.items():
        check(not service.get("build"), "%s has no build section (only `just images` builds, with its commit)" % name)
        check(not service.get("ports"), "%s publishes no ports" % name)
        check(service.get("network_mode") == "host", "%s uses host networking (the issuer's URL)" % name)
        check(not service.get("volumes"), "%s mounts nothing" % name)
    # serve's clean stop is bounded by its drain (5 s by default), the 10 s join and the 5 s check
    # (D-050): SIGKILL must never come before them, with room to spare.
    grace = services.get("server", {}).get("stop_grace_period", "")
    seconds = sum(int(n) * {"h": 3600, "m": 60, "s": 1}[u] for n, u in re.findall(r"(\d+)([hms])", grace))
    check(seconds >= 40, "the server's stop_grace_period covers a clean stop: at least 40 s (%r)" % grace)
    # R1-1: an inherited COMPOSE_PROJECT_NAME outranks `name:`, so every command names the project.
    pinned = subprocess.run(["docker", "compose", "-f", compose, "-p", PROJECT, "config", "--format", "json"],
                            env=dict(env, COMPOSE_PROJECT_NAME="voidforge"), capture_output=True, text=True)
    check(pinned.returncode == 0 and json.loads(pinned.stdout).get("name") == PROJECT,
          "with COMPOSE_PROJECT_NAME=voidforge inherited, -p %s still names the project %s" % (PROJECT, PROJECT))
    for path in callers:
        for n, line in enumerate(open(path), 1):
            if "docker compose" in line and os.path.basename(compose) in line:
                check(re.search(r"\s-p\s", line) is not None,
                      "%s:%d names its compose project with -p" % (path, n))
    # R1-G2: only images-up and images-down (the justfile) name the deployment's own project; a
    # script that used it, directly or through a variable, would take a running deployment down
    # in its cleanup. Comments may name it.
    bare = re.compile(r"(?<![-\w])%s(?![-\w])" % re.escape(PROJECT))
    for path in callers:
        if path == "justfile":
            continue
        uses = [n for n, line in enumerate(open(path), 1)
                if bare.search(line) and not line.lstrip().startswith("#")]
        check(not uses, "%s uses a project of its own, never images-up's %s (lines: %s)"
              % (path, PROJECT, ", ".join(map(str, uses)) or "none"))
    env.pop("VOIDFORGE_DATABASE_URL")
    out = subprocess.run(["docker", "compose", "-f", compose, "config"], env=env, capture_output=True, text=True)
    check(out.returncode != 0 and "VOIDFORGE_DATABASE_URL" in out.stderr,
          "VOIDFORGE_DATABASE_URL has no default: compose refuses without it")


def docker(*args):
    """Runs docker; stdout may be a tar stream (`docker cp ... -`), so it's decoded leniently."""
    out = subprocess.run(["docker", *args], capture_output=True)
    return subprocess.CompletedProcess(out.args, out.returncode, out.stdout.decode("utf-8", "replace"),
                                       out.stderr.decode("utf-8", "replace"))


def filesystem_bytes(container):
    """The bytes of the regular files in `docker export` of a container: the image's own files,
    whatever store holds its layers. A hard link counts once (its tar member has no data)."""
    export = subprocess.Popen(["docker", "export", container], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    total = 0
    try:
        with tarfile.open(fileobj=export.stdout, mode="r|") as tar:
            for member in tar:
                if member.isreg():
                    total += member.size
    except BaseException:
        # A signal or a bad stream: stop the export, and let the first cause through.
        export.kill()
        export.wait()
        raise
    finally:
        export.stdout.close()
    err = export.stderr.read().decode("utf-8", "replace").strip()
    if export.wait() != 0:
        raise RuntimeError("docker export %s failed: %s" % (container, err))
    return total


def on_signal(signum, _frame):
    """A signal ends the run through its finally blocks, so a created container is removed."""
    raise SystemExit(128 + signum)


def built():
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, on_signal)
    for n, (image, binary) in enumerate(IMAGES.items()):
        out = docker("image", "inspect", image)
        if out.returncode != 0:
            check(False, "%s is built (just images)" % image)
            continue
        info = json.loads(out.stdout)[0]
        user = info["Config"].get("User", "")
        check(user == USER, "%s runs as %s (got %r)" % (image, USER, user))
        check(info["Config"].get("Entrypoint") == [binary], "%s's entrypoint is its binary, exec form" % image)
        labels = info["Config"].get("Labels") or {}
        revision = labels.get(LABEL_KEYS[0], "")
        check(re.fullmatch(r"[0-9a-f]{40}", revision) is not None,
              "%s's revision label is a full commit (got %r)" % (image, revision))
        check(bool(labels.get(LABEL_KEYS[1])), "%s has a version label (got %r)" % (image, labels.get(LABEL_KEYS[1])))
        check(labels.get(LABEL_KEYS[2]) == SOURCE, "%s's source label is %s" % (image, SOURCE))
        name = "voidforge-check-images-%d-%s-%d" % (os.getpid(), uuid.uuid4().hex[:12], n)
        container = None
        try:
            created = docker("create", "--name", name, image)
            if created.returncode != 0:
                # Not ours to remove: a failed create (a name in use) made nothing (R2's D1).
                check(False, "docker create %s: %s" % (image, created.stderr.strip()))
                continue
            container = created.stdout.strip()
            size_mb = filesystem_bytes(container) / 1_000_000
            print("%s: %s, %.1f MB of files (the store's .Size: %.1f MB), user %s"
                  % (image, info["Id"], size_mb, info["Size"] / 1_000_000, user or "(root)"))
            check(size_mb <= MAX_MB, "%s is at most %d MB of files (%.1f MB)" % (image, MAX_MB, size_mb))
            check(docker("cp", "%s:%s" % (container, binary), "-").returncode == 0, "%s holds %s" % (image, binary))
            for path in ABSENT:
                check(docker("cp", "%s:%s" % (container, path), "-").returncode != 0, "%s holds no %s" % (image, path))
        finally:
            # Only the container this run created, by its ID, on every path.
            if container:
                docker("rm", "--force", container)


def main():
    if not os.path.isfile(DOCKERFILE):
        print("error: run from the repository root", file=sys.stderr)
        sys.exit(2)
    mode = sys.argv[1:]
    if mode == ["--static"]:
        static()
    elif mode == ["--built"]:
        built()
    else:
        print(__doc__.split("\n\n")[-2], file=sys.stderr)
        sys.exit(2)
    if failures:
        print("error: %d image check(s) failed" % len(failures), file=sys.stderr)
        sys.exit(1)
    print("ok: the image checks passed")


if __name__ == "__main__":
    main()
