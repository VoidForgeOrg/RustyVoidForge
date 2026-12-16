#!/usr/bin/env python3
"""The stack's Postgres healthcheck, by effect (P7.6d, D-084).

It runs the healthcheck exactly as `deploy/compose.yaml` has it, inside a Postgres container
of the stack's pinned image (no published port), through each state it must tell apart:

- healthy, and healthy with one ordinary slot still free;
- every ordinary slot taken by a role that is not a superuser, then every slot taken;
- released again, with no session of the check's own left behind after a burst of checks;
- the server frozen (SIGSTOP), so a connect times out;
- the disk: near full but above the threshold (healthy), under it (unhealthy), the filler
  removed (healthy again), on a 96 MiB tmpfs;
- inodes: under 1% free on a tmpfs with few inodes;
- an orphan: a failing psql left behind in the container (as a check Docker killed at its
  timeout leaves one) must not restart Postgres, which a postmaster as PID 1 does. Every test
  container runs with compose's own `init` for postgres.
- the disk probe fails closed (R2, RULING-3): the same script in the image's own shell, with `df`
  and `psql` injected, no Postgres: a failing, empty or malformed `df` is unhealthy and says the
  check failed; a filesystem with no inode count skips the inode test and says so.

  test-pg-health.py              the check (exit 0 if it holds, 1 if not, 2 if it couldn't run)
  test-pg-health.py --mutants    each planted break must fail the check (exit 0 if all do)
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
COMPOSE = ROOT / "deploy/compose.yaml"
IMAGE = re.search(r"image: (postgres:\S+)", COMPOSE.read_text(encoding="utf-8")).group(1)
PASSWORD = "test-only-not-a-secret"

MUTANTS = {
    # Only the disk: a full connection table reads healthy.
    "no connection check": ("out=$(PGPASSWORD", "exit 0\nout=$(PGPASSWORD"),
    # Every failure called a full table.
    "any failure is full": ('echo "connections: the check failed: $out"', 'echo "connections: the table is full"'),
    # The check's own connection counted: one free ordinary slot reads full.
    "the check counts itself": (" AND pid <> pg_backend_pid()", ""),
    # No disk check.
    "no disk check": ('if [ "$free_kb" -lt "$min_kb" ]; then', "if false; then"),
}


# Planted breaks of the disk probe, each caught by the injected-df cases (RULING-3).
DISK_MUTANTS = {
    "df's exit not checked": ('k=$(df -Pk "$PGDATA") || failed', 'k=$(df -Pk "$PGDATA") || : failed'),
    "no number check": ('number "$free_kb" || failed', ': "$free_kb" || failed'),
    "the inode count unchecked": ('elif number "$inodes" && number "$ifree"; then', 'elif true; then'),
    "no set -u": ("set -u\n", ""),
}

# The injected df: per flag (K for -Pk, I for -Pi) its stdout, stderr and exit code from the env.
FAKE_DF = r'''#!/bin/sh
case "$1" in -Pk) v=K ;; -Pi) v=I ;; *) echo "fake df: $*" >&2; exit 9 ;; esac
[ -n "${2-}" ] || { echo "df: '': No such file or directory" >&2; exit 1; }
eval "out=\${DF_${v}_OUT-}; err=\${DF_${v}_ERR-}; code=\${DF_${v}_CODE:-0}"
[ -n "$out" ] && printf '%b\n' "$out"
[ -n "$err" ] && printf '%s\n' "$err" >&2
exit "$code"
'''
FAKE_PSQL = "#!/bin/sh\nprintf 'f\\n'\n"
PGDATA = "/var/lib/postgresql/18/docker"
HEAD_K = "Filesystem 1024-blocks Used Available Capacity Mounted on"
HEAD_I = "Filesystem Inodes IUsed IFree IUse% Mounted on"
K_OK = HEAD_K + "\\noverlay 100000000 50000000 50000000 50% /var/lib/postgresql"
I_OK = HEAD_I + "\\noverlay 6000000 300000 5700000 5% /var/lib/postgresql"
# (case, env, exit, words): the env overrides a healthy disk.
DISK_CASES = [
    ("a healthy disk", {}, 0, ""),
    ("df -Pk failing", {"DF_K_OUT": "", "DF_K_ERR": "df: /var/lib/postgresql/18/docker: I/O error", "DF_K_CODE": "1"},
     1, "disk: the check failed: df -Pk exited 1: df: /var/lib/postgresql/18/docker: I/O error"),
    ("df -Pk failing silently", {"DF_K_OUT": "", "DF_K_CODE": "1"}, 1, "disk: the check failed: df -Pk exited 1"),
    ("df -Pk failing after its header", {"DF_K_OUT": HEAD_K, "DF_K_ERR": "df: I/O error", "DF_K_CODE": "1"},
     1, "disk: the check failed: df -Pk exited 1"),
    ("df -Pk empty", {"DF_K_OUT": ""}, 1, "disk: the check failed: df -Pk gave no available size"),
    ("df -Pk only its header", {"DF_K_OUT": HEAD_K}, 1, "disk: the check failed: df -Pk gave no available size"),
    ("df -Pk malformed", {"DF_K_OUT": HEAD_K + "\\noverlay 100000000 50000000 - 50% /x"}, 1,
     "disk: the check failed: df -Pk gave no available size"),
    ("df -Pk under the threshold", {"DF_K_OUT": HEAD_K + "\\noverlay 100000000 99000000 1000000 99% /x",
                                   "VOIDFORGE_PG_MIN_FREE_MB": "2048"}, 1, "KiB available at"),
    ("a threshold that is no number", {"VOIDFORGE_PG_MIN_FREE_MB": "1G"}, 1,
     "disk: the check failed: VOIDFORGE_PG_MIN_FREE_MB is not a whole number of MB: 1G"),
    ("a threshold with a leading zero (octal to the shell)", {"VOIDFORGE_PG_MIN_FREE_MB": "0100"}, 1,
     "disk: the check failed: VOIDFORGE_PG_MIN_FREE_MB has a leading zero"),
    ("a threshold of 0 is still a number", {"VOIDFORGE_PG_MIN_FREE_MB": "0"}, 0, ""),
    ("df -Pi failing", {"DF_I_OUT": "", "DF_I_ERR": "df: I/O error", "DF_I_CODE": "1"}, 1,
     "disk: the check failed: df -Pi exited 1: df: I/O error"),
    ("df -Pi empty", {"DF_I_OUT": ""}, 1, "disk: the check failed: df -Pi gave no inode count"),
    ("df -Pi malformed", {"DF_I_OUT": HEAD_I + "\\noverlay 6000000 300000 lots 5% /x"}, 1,
     "disk: the check failed: df -Pi gave no inode count"),
    ("inodes under 1%", {"DF_I_OUT": HEAD_I + "\\noverlay 6000000 5999000 1000 99% /x"}, 1,
     "disk: 1000 of 6000000 inodes free"),
    # A filesystem that keeps no inode count (btrfs gives 0; some give -): skipped, and said.
    ("no inode count (-)", {"DF_I_OUT": HEAD_I + "\\nbtrfs - - - - /x"}, 0, "the inode test is skipped"),
    ("no inode count (0)", {"DF_I_OUT": HEAD_I + "\\nbtrfs 0 0 0 - /x"}, 0, "the inode test is skipped"),
    # set -u: an unset variable stops the check, naming it (PGDATA is the image's own ENV; the
    # password is compose's, and without set -u an empty one would read healthy here).
    ("POSTGRES_PASSWORD unset", {"POSTGRES_PASSWORD": None}, 1,
     "connections: the check failed: sh: POSTGRES_PASSWORD: parameter not set"),
]


def disk_cases(script, label):
    """The disk probe with df and psql injected: every case as DISK_CASES says."""
    failures = []
    with tempfile.TemporaryDirectory() as d:
        for name, text in (("df", FAKE_DF), ("psql", FAKE_PSQL)):
            path = os.path.join(d, name)
            with open(path, "w") as f:
                f.write(text)
            os.chmod(path, 0o755)
        for case, env, code, words in DISK_CASES:
            full = {"PATH": "/fake:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                    "PGDATA": PGDATA, "POSTGRES_PASSWORD": PASSWORD, "VOIDFORGE_PG_MIN_FREE_MB": "1024",
                    "DF_K_OUT": K_OK, "DF_I_OUT": I_OK}
            full.update(env)
            full = {k: v for k, v in full.items() if v is not None}
            args = ["docker", "run", "--rm", "--network", "none", "--entrypoint", "sh",
                    "-v", os.path.abspath(d) + ":/fake:ro"]
            for k, v in full.items():
                args += ["-e", "%s=%s" % (k, v)]
            r = run(args + [IMAGE, "-c", script], check=False)
            expect(failures, "%s: %s" % (label, case), (r.returncode, (r.stdout + r.stderr).strip()), code, words)
    return failures


def run(args, check=True, **kw):
    return subprocess.run(args, check=check, capture_output=True, text=True, **kw)


def postgres_service(compose_text=None):
    """postgres's service from `docker compose config`, of the real file or of a planted text."""
    if compose_text is None:
        out = run(["docker", "compose", "-f", str(COMPOSE), "config", "--format", "json"]).stdout
    else:
        out = run(["docker", "compose", "-f", "-", "--project-directory", str(ROOT / "deploy"),
                   "config", "--format", "json"], input=compose_text).stdout
    return json.loads(out)["services"]["postgres"]


# Every Pg runs with compose's own init setting for postgres; a compose mutant changes it.
INIT = [bool(postgres_service().get("init"))]


def healthcheck_script():
    test = postgres_service()["healthcheck"]["test"]
    if test[0] != "CMD-SHELL":
        sys.exit("postgres's healthcheck is not CMD-SHELL: %s" % test)
    # `config` keeps compose's escape; the container gets "$$" as "$".
    return test[1].replace("$$", "$")


class Pg:
    def __init__(self, label, extra=(), env=()):
        self.name = "vf-pghealth-%s-%s" % (label, uuid.uuid4().hex[:8])
        args = ["docker", "run", "-d", "--name", self.name, "-e", "POSTGRES_USER=voidforge",
                "-e", "POSTGRES_PASSWORD=" + PASSWORD, "-e", "POSTGRES_DB=voidforge"]
        for e in env:
            args += ["-e", e]
        args += (["--init"] if INIT[0] and "--init" not in extra else []) + list(extra) + \
            [IMAGE, "-c", "max_connections=8"]
        run(args)
        deadline = time.time() + 60
        while time.time() < deadline:
            r = run(["docker", "exec", self.name, "psql", "-U", "voidforge", "-h", "127.0.0.1",
                     "-XAtqc", "SELECT 1"], check=False, env=None)
            if r.returncode == 0 and r.stdout.strip() == "1":
                return
            time.sleep(0.5)
        raise RuntimeError("Postgres never came up: " + run(["docker", "logs", self.name], check=False).stderr[-1000:])

    def sql(self, statement, user="voidforge"):
        return run(["docker", "exec", "-e", "PGPASSWORD=" + PASSWORD, self.name, "psql", "-U", user,
                    "-h", "127.0.0.1", "-d", "voidforge", "-XAtqc", statement])

    def hold(self, user, count):
        """count sessions of user, held open in the background."""
        for _ in range(count):
            run(["docker", "exec", "-d", "-e", "PGPASSWORD=" + PASSWORD, self.name, "psql", "-U", user,
                 "-h", "127.0.0.1", "-d", "voidforge", "-XAtqc", "SELECT pg_sleep(600)"])
        time.sleep(1.5)

    def release(self):
        # The held sessions' backends (pg_sleep doesn't notice a client gone), then their clients.
        run(["docker", "exec", self.name, "pkill", "-TERM", "-f", "postgres: .* SELECT"], check=False)
        run(["docker", "exec", self.name, "pkill", "-f", "pg_sleep"], check=False)
        time.sleep(1.5)

    def health(self, script):
        r = run(["docker", "exec", self.name, "sh", "-c", script], check=False)
        return r.returncode, (r.stdout + r.stderr).strip()

    def sh(self, command):
        return run(["docker", "exec", self.name, "sh", "-c", command], check=False)

    def remove(self):
        run(["docker", "rm", "-fv", self.name], check=False)


def expect(failures, label, got, code, words):
    rc, text = got
    if rc != code or words not in text:
        failures.append("%s: got exit %d %r, want exit %d with %r" % (label, rc, text, code, words))


def check(script, label):
    failures = []
    pg = Pg("conn")
    try:
        # max_connections 8, superuser_reserved 3, reserved 0: 5 ordinary slots.
        pg.sql("CREATE ROLE app LOGIN PASSWORD '%s'" % PASSWORD)
        pg.sql("GRANT CONNECT ON DATABASE voidforge TO app")
        expect(failures, label + ": idle", pg.health(script), 0, "")
        pg.hold("app", 4)
        expect(failures, label + ": one ordinary slot free", pg.health(script), 0, "")
        pg.hold("app", 1)
        expect(failures, label + ": every ordinary slot taken", pg.health(script), 1,
               "connections: every ordinary slot is taken")
        pg.hold("voidforge", 3)
        expect(failures, label + ": every slot taken", pg.health(script), 1,
               "connections: the table is full")
        pg.release()
        expect(failures, label + ": released", pg.health(script), 0, "")
        for _ in range(20):
            pg.health(script)
        left = pg.sql("SELECT count(*) FROM pg_stat_activity WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()").stdout.strip()
        if left != "0":
            failures.append("%s: %s sessions left after 20 checks" % (label, left))
    finally:
        pg.remove()

    # Frozen: the postmaster stopped (SIGSTOP), so a connect hangs until its 2 s bound. Under
    # --init the postmaster is not the namespace's PID 1, which ignores a signal from inside.
    pg = Pg("frozen", ["--init"])
    try:
        pg.sh("kill -STOP $(head -1 \"$PGDATA/postmaster.pid\")")
        started = time.time()
        got = pg.health(script)
        took = time.time() - started
        pg.sh("kill -CONT $(head -1 \"$PGDATA/postmaster.pid\")")
        expect(failures, label + ": the server frozen", got, 1, "connections: the check failed")
        if took > 5:
            failures.append("%s: the frozen check took %.1f s, over the 5 s healthcheck timeout" % (label, took))
        expect(failures, label + ": the server resumed", pg.health(script), 0, "")
    finally:
        pg.remove()

    # No server at all: the image's shell, nothing listening.
    name = "vf-pghealth-down-" + uuid.uuid4().hex[:8]
    try:
        run(["docker", "run", "-d", "--name", name, "-e", "POSTGRES_PASSWORD=" + PASSWORD,
             "--entrypoint", "sh", IMAGE, "-c", "mkdir -p \"$PGDATA\" && sleep 600"])
        r = run(["docker", "exec", name, "sh", "-c", script], check=False)
        expect(failures, label + ": no server", (r.returncode, (r.stdout + r.stderr).strip()), 1,
               "connections: the check failed")
    finally:
        run(["docker", "rm", "-fv", name], check=False)

    pg = Pg("disk", ["--tmpfs", "/var/lib/postgresql:size=96m"], ["VOIDFORGE_PG_MIN_FREE_MB=32"])
    try:
        def available_mb():
            return int(pg.sh("df -Pk \"$PGDATA\" | awk 'NR == 2 { print $4 }'").stdout) // 1024

        filler = 0
        while available_mb() > 40:
            pg.sh("dd if=/dev/zero of=/var/lib/postgresql/filler-%d bs=1M count=4 2>/dev/null" % filler)
            filler += 1
        expect(failures, label + ": near full, above the threshold (%d MiB)" % available_mb(), pg.health(script), 0, "")
        while available_mb() >= 32:
            pg.sh("dd if=/dev/zero of=/var/lib/postgresql/filler-%d bs=1M count=4 2>/dev/null" % filler)
            filler += 1
        expect(failures, label + ": under the threshold (%d MiB)" % available_mb(), pg.health(script), 1, "disk: ")
        pg.sh("rm -f /var/lib/postgresql/filler-*")
        expect(failures, label + ": the filler removed", pg.health(script), 0, "")
    finally:
        pg.remove()

    pg = Pg("inodes", ["--tmpfs", "/var/lib/postgresql:size=96m,nr_inodes=4000"], ["VOIDFORGE_PG_MIN_FREE_MB=8"])
    try:
        # 4000 inodes: under 1% is under 40 free. Ten files at a time, until it is.
        pg.sh("mkdir -p /var/lib/postgresql/filler && cd /var/lib/postgresql/filler && i=0 && "
              "while [ $(df -Pi \"$PGDATA\" | awk 'NR == 2 { print $4 }') -ge 40 ]; do "
              "for n in 0 1 2 3 4 5 6 7 8 9; do i=$((i + 1)); touch f$i || break 2; done; done")
        expect(failures, label + ": inodes under 1%", pg.health(script), 1, "inodes free")
        pg.sh("rm -rf /var/lib/postgresql/filler")
        expect(failures, label + ": inodes released", pg.health(script), 0, "")
    finally:
        pg.remove()
    failures += orphan(label)
    return failures


def orphan(label):
    """A failing psql orphaned in the container, as compose runs Postgres: no crash restart."""
    pg = Pg("orphan")
    try:
        pg.hold("voidforge", 1)
        before = pg.sql("SELECT pid FROM pg_stat_activity WHERE query LIKE 'SELECT pg_sleep%'").stdout.split()
        run(["docker", "exec", "-d", pg.name, "sh", "-c",
             '(sleep 1; PGPASSWORD=wrong psql -h 127.0.0.1 -U nobody -XAtc "select 1") & exit 0'])
        time.sleep(4)
        logs = run(["docker", "logs", pg.name], check=False)
        text = logs.stdout + logs.stderr
        after = pg.sql("SELECT pid FROM pg_stat_activity WHERE query LIKE 'SELECT pg_sleep%'").stdout.split()
        if "terminating any other active server processes" in text or not before or after != before:
            return ["%s: an orphaned psql restarted Postgres (held session %s, now %s): %s" % (
                label, before, after,
                " ".join(l for l in text.splitlines() if "untracked" in l)[:200])]
        return []
    finally:
        pg.remove()


# Planted breaks in deploy/compose.yaml's postgres: (old, new).
COMPOSE_MUTANTS = {
    "postgres without an init": ("    init: true\n", ""),
}


def threshold_passes_through():
    """VOIDFORGE_PG_MIN_FREE_MB reaches postgres's environment, 1024 unset (QA's F2)."""
    failures = []
    for value, want in ((None, "1024"), ("500", "500")):
        env = {k: v for k, v in os.environ.items() if k != "VOIDFORGE_PG_MIN_FREE_MB"}
        if value:
            env["VOIDFORGE_PG_MIN_FREE_MB"] = value
        out = run(["docker", "compose", "-f", str(COMPOSE), "config", "--format", "json"], env=env).stdout
        got = (json.loads(out)["services"]["postgres"].get("environment") or {}).get("VOIDFORGE_PG_MIN_FREE_MB")
        if got != want:
            failures.append("the threshold: with VOIDFORGE_PG_MIN_FREE_MB=%s postgres gets %r, want %r" % (value, got, want))
    return failures


def main(argv):
    script = healthcheck_script()
    if len(argv) == 1:
        failures = threshold_passes_through() + disk_cases(script, "the disk probe") + check(script, "the healthcheck")
        for f in failures:
            print("FAIL " + f)
        if failures:
            return 1
        print("ok: the healthcheck tells every state apart, and leaves no session")
        return 0
    if argv[1:] == ["--mutants"]:
        bad = 0
        for name, (old, new) in MUTANTS.items():
            if old not in script:
                print("FAIL mutant %r: its text is not in the healthcheck" % name)
                bad += 1
                continue
            failures = check(script.replace(old, new, 1), "mutant " + name)
            if failures:
                print("ok: mutant %r caught (%s)" % (name, failures[0][:160]))
            else:
                print("FAIL mutant %r passed the check" % name)
                bad += 1
        for name, (old, new) in DISK_MUTANTS.items():
            if script.count(old) != 1:
                print("FAIL disk mutant %r: its text is not in the healthcheck once" % name)
                bad += 1
                continue
            failures = disk_cases(script.replace(old, new), "disk mutant " + name)
            if failures:
                print("ok: disk mutant %r caught (%s)" % (name, failures[0][:160]))
            else:
                print("FAIL disk mutant %r passed the check" % name)
                bad += 1
        text = COMPOSE.read_text(encoding="utf-8")
        for name, (old, new) in COMPOSE_MUTANTS.items():
            if text.count(old) != 1:
                print("FAIL compose mutant %r: its text is not in deploy/compose.yaml once" % name)
                bad += 1
                continue
            INIT[0] = bool(postgres_service(text.replace(old, new)).get("init"))
            failures = orphan("compose mutant " + name)
            INIT[0] = bool(postgres_service().get("init"))
            if failures:
                print("ok: compose mutant %r caught (%s)" % (name, failures[0][:160]))
            else:
                print("FAIL compose mutant %r passed the check" % name)
                bad += 1
        return 1 if bad else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
