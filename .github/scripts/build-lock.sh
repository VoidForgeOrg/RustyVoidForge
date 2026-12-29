#!/usr/bin/env bash
# One heavy run at a time on this host (slice 74, D-098). The justfile runs every recipe that
# builds the workspace or runs a suite through this script, so several seats or terminals on one
# machine queue instead of stacking: three test runs at once took an 8-core host to a load of 95,
# slow enough for a test's own timeout to fail it falsely.
#
#   build-lock.sh <name> <command> [args...]
#
# It takes an exclusive flock on VOIDFORGE_BUILD_LOCK (default ~/.cache/voidforge/build.lock), runs
# the command and passes on its exit status. While another run holds the lock it says so, naming
# the holder, and waits up to VOIDFORGE_BUILD_LOCK_WAIT seconds (default 3600); past that it fails
# without running the command, again naming the holder, so a hung run can't make a queue wait
# forever unnoticed.
#   - The command doesn't inherit the lock's descriptor: a process it leaves behind (a server a
#     script forgot to stop) can't hold the lock after the run ends.
#   - A run inside a run (VOIDFORGE_BUILD_LOCK_HELD, which this script sets) doesn't wait on itself.
#   - VOIDFORGE_BUILD_LOCK=off runs without the lock; so does a machine without flock (macOS), with
#     a warning.
# CI doesn't call the justfile, and each job has its runner to itself, so CI never takes it.
set -euo pipefail

say() { echo "build-lock: $*" >&2; }

[[ $# -ge 2 ]] || { say "usage: build-lock.sh <name> <command> [args...]"; exit 2; }
name=$1
shift

if [[ -n "${VOIDFORGE_BUILD_LOCK_HELD:-}" || "${VOIDFORGE_BUILD_LOCK:-}" == off ]]; then
    exec "$@"
fi
if ! command -v flock > /dev/null; then
    say "warning: flock isn't installed, so \`just $name\` runs without the build lock (other heavy runs on this machine aren't waited for)"
    exec "$@"
fi

lock=${VOIDFORGE_BUILD_LOCK:-${XDG_CACHE_HOME:-$HOME/.cache}/voidforge/build.lock}
wait=${VOIDFORGE_BUILD_LOCK_WAIT:-3600}
[[ $wait =~ ^[0-9]+$ ]] || { say "VOIDFORGE_BUILD_LOCK_WAIT must be a whole number of seconds (got '$wait')"; exit 2; }
mkdir -p "$(dirname "$lock")"
holder() { tr -d '\n' < "$lock" 2> /dev/null || true; }

# Appending, so opening it never erases the holder's line.
exec 9>> "$lock"
if ! flock -n 9; then
    since=$(date +%s)
    say "waiting for the build lock ($lock), held by: $(holder)"
    say "(up to ${wait} s; VOIDFORGE_BUILD_LOCK_WAIT sets how long)"
    if ! flock -w "$wait" 9; then
        say "error: the build lock wasn't free within ${wait} s, so \`just $name\` didn't run; held by: $(holder)"
        say "if that run is hung, stop it; if it's still working, wait for it or set VOIDFORGE_BUILD_LOCK_WAIT"
        exit 1
    fi
    say "got the build lock after $(($(date +%s) - since)) s"
fi
printf 'just %s in %s, pid %s%s, since %s\n' "$name" "$PWD" "$$" \
    "${OPENRIG_SESSION_NAME:+ ($OPENRIG_SESSION_NAME)}" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$lock"

export VOIDFORGE_BUILD_LOCK_HELD=1
# A TERM, INT or HUP sent to this shell alone waits for the command (bash runs a trap only after the
# foreground command ends), so the lock is never freed while the command still runs (R1's N1).
# Ctrl-C reaches the command too, and ends both. Only a SIGKILL of this shell alone frees it early.
trap 'signalled=1' TERM INT HUP
# 9>&-: the command runs without the lock's descriptor; this shell holds it until the command ends.
"$@" 9>&-
