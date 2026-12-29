#!/usr/bin/env bash
# Cases for build-lock.sh (slice 74, D-098), on a lock file of their own, never the host's: a free
# lock runs the command with its exit status; a held lock says who holds it and waits, then runs; a
# wait past VOIDFORGE_BUILD_LOCK_WAIT fails without running the command; a run inside a run doesn't
# wait on itself; a process the command leaves behind doesn't hold the lock; a TERM to the lock's
# shell alone doesn't free it while the command runs; =off and a machine
# without flock run unlocked.
# Usage: test-build-lock.sh   (run from the repository root)
set -euo pipefail
lock_sh="$(pwd)/.github/scripts/build-lock.sh"
[[ -x $lock_sh ]] || { echo "error: run from the repository root; $lock_sh not found" >&2; exit 2; }
work=$(mktemp -d)
pids=()
cleanup() {
    touch "$work/release"
    for pid in "${pids[@]}"; do kill "$pid" 2> /dev/null || true; done
    wait 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
export VOIDFORGE_BUILD_LOCK="$work/build.lock"
unset VOIDFORGE_BUILD_LOCK_HELD VOIDFORGE_BUILD_LOCK_WAIT

failures=0
pass() { echo "pass: $1"; }
fail() {
    echo "FAIL: $1"
    [[ -f $work/out ]] && sed 's/^/    /' "$work/out"
    failures=$((failures + 1))
}
run() { # run <command...>: its exit status in $got, its output in $work/out
    got=0
    "$@" > "$work/out" 2>&1 || got=$?
}
waitfor() { # waitfor <file>: up to 10 s
    for _ in $(seq 100); do [[ -e $1 ]] && return 0; sleep 0.1; done
    return 1
}
# A run that holds the lock until $work/release exists.
hold() {
    rm -f "$work/release" "$work/holding"
    "$lock_sh" holder bash -c "touch '$work/holding'; while [[ ! -e '$work/release' ]]; do sleep 0.05; done" \
        > "$work/holder.out" 2>&1 &
    pids+=($!)
    holder_pid=$!
    waitfor "$work/holding" || { echo "error: the holder never started" >&2; exit 2; }
}
release() {
    touch "$work/release"
    wait "$holder_pid" 2> /dev/null || true
}

run "$lock_sh" first bash -c 'echo ran; exit 7'
if [[ $got -eq 7 ]] && grep -qx ran "$work/out"; then pass "a free lock runs the command and passes on its exit status"
else fail "a free lock: expected exit 7 and the command's output, got exit $got"; fi
if grep -q "^just first in $(pwd), pid [0-9]*.*, since 20" "$VOIDFORGE_BUILD_LOCK"; then pass "the lock file names its last holder"
else fail "the lock file's holder line: $(cat "$VOIDFORGE_BUILD_LOCK")"; fi

hold
VOIDFORGE_BUILD_LOCK_WAIT=20 "$lock_sh" second bash -c "touch '$work/second-ran'" > "$work/second.out" 2>&1 &
second=$!
pids+=("$second")
for _ in $(seq 100); do grep -q 'waiting for the build lock' "$work/second.out" && break; sleep 0.1; done
if grep -q 'waiting for the build lock .*held by: just holder in' "$work/second.out" && [[ ! -e $work/second-ran ]]; then
    pass "a held lock says who holds it and waits"
else
    cp "$work/second.out" "$work/out"; fail "a held lock: expected the waiting line naming the holder, and no run yet"
fi
release
got=0
wait "$second" || got=$?
if [[ $got -eq 0 && -e $work/second-ran ]] && grep -q 'got the build lock after [0-9]* s' "$work/second.out"; then
    pass "the waiter runs once the holder ends"
else
    cp "$work/second.out" "$work/out"; fail "the waiter after release: exit $got"
fi

hold
run timeout 30 env VOIDFORGE_BUILD_LOCK_WAIT=1 "$lock_sh" late bash -c "touch '$work/late-ran'"
if [[ $got -eq 1 && ! -e $work/late-ran ]] && grep -q "wasn't free within 1 s, so \`just late\` didn't run; held by: just holder in" "$work/out"; then
    pass "a wait past VOIDFORGE_BUILD_LOCK_WAIT fails, names the holder and doesn't run the command"
else fail "the wait's limit: exit $got, ran: $([[ -e $work/late-ran ]] && echo yes || echo no)"; fi

kill -TERM "$holder_pid"
sleep 0.5
run timeout 30 env VOIDFORGE_BUILD_LOCK_WAIT=1 "$lock_sh" after-term true
if [[ $got -eq 1 ]] && kill -0 "$holder_pid" 2> /dev/null; then pass "a TERM to the lock's shell alone keeps the lock while its command runs"
else fail "after a TERM to the holder's shell: exit $got"; fi

run timeout 30 env VOIDFORGE_BUILD_LOCK=off "$lock_sh" unlocked bash -c 'exit 3'
if [[ $got -eq 3 ]]; then pass "VOIDFORGE_BUILD_LOCK=off runs while the lock is held"
else fail "=off: exit $got"; fi
release

# The trap handles the signal, never ignores it: an ignored one would be inherited by the command.
"$lock_sh" termed bash -c "echo \$\$ > '$work/termed'; exec sleep 30" > "$work/out" 2>&1 &
termed=$!
pids+=("$termed")
waitfor "$work/termed"
kill -TERM "$(cat "$work/termed")"
got=0
timeout 10 tail --pid="$termed" -f /dev/null || got=timeout
[[ $got == timeout ]] || { wait "$termed" || got=$?; }
if [[ $got == 143 ]]; then pass "a TERM to the command still ends it (143)"
else fail "a TERM to the command: got $got"; fi

run timeout 30 env VOIDFORGE_BUILD_LOCK_WAIT=2 "$lock_sh" outer "$lock_sh" inner bash -c 'exit 3'
if [[ $got -eq 3 ]] && ! grep -q waiting "$work/out"; then pass "a run inside a run doesn't wait on itself"
else fail "nested: exit $got"; fi

run "$lock_sh" leaver bash -c "sleep 60 > /dev/null 2>&1 & echo \$! > '$work/left'"
waitfor "$work/left"
pids+=("$(cat "$work/left")")
run env VOIDFORGE_BUILD_LOCK_WAIT=2 "$lock_sh" after true
if [[ $got -eq 0 ]] && ! grep -q waiting "$work/out"; then pass "a process the command leaves behind doesn't hold the lock"
else fail "a left-behind process held the lock: exit $got"; fi

mkdir "$work/bin"
ln -s "$(type -P bash)" "$work/bin/bash"
run env PATH="$work/bin" "$lock_sh" bare bash -c 'exit 3'
if [[ $got -eq 3 ]] && grep -q "warning: flock isn't installed, so \`just bare\` runs without the build lock" "$work/out"; then
    pass "without flock it warns and runs"
else fail "no flock: exit $got"; fi

run env VOIDFORGE_BUILD_LOCK_WAIT=soon "$lock_sh" odd true
if [[ $got -eq 2 ]] && grep -q 'VOIDFORGE_BUILD_LOCK_WAIT must be a whole number' "$work/out"; then pass "a wait that isn't a number is refused"
else fail "a bad wait: exit $got"; fi

run "$lock_sh" lonely
if [[ $got -eq 2 ]] && grep -q usage "$work/out"; then pass "no command is a usage error"
else fail "no command: exit $got"; fi

if [[ $failures -ne 0 ]]; then
    echo "test-build-lock: $failures case(s) failed" >&2
    exit 1
fi
echo "test-build-lock: every case passed"
