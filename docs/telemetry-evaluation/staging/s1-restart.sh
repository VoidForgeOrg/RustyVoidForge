#!/usr/bin/env bash
# Scenario 1: a crash or restart loop, with the server image under compose `restart: on-failure`
# (compose.s1.yaml, project qa-p72-s1). Needs `docker build -f dockerfiles/Dockerfile --target server
# -t qa-p72-server:ci .` at the pinned SHA. Variants, each with its own window in timeline.txt:
#   i    the database doesn't exist: every start fails;
#   ii   another serve (a host process) holds the universe's lock;
#   iii  SIGKILL mid-run under the bots' load, then the restart and recovery. `docker kill` turned out not
#        to trigger the restart policy (a user stop to Docker): iii was restaged as s1-kill-host.sh;
#   iv   the lock's Postgres connection is terminated (pg_terminate_backend) under load.
# Undo: compose down for qa-p72-s1, universe.sh down s1.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
s1() { S1_DB="${S1_DB:-qa_p72_s1}" docker compose -f "$here/compose.s1.yaml" -p qa-p72-s1 "$@"; }
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
counts() { mark "restarts=$(docker inspect qa-p72-s1-server-1 --format '{{.RestartCount}} status={{.State.Status}} exit={{.State.ExitCode}}' 2>/dev/null || echo none)"; }
case "${1:?i, ii, iii or iv}" in
i)
    mark "FAULT i: serve under compose on qa_p72_s1_missing (no such database)"
    export S1_DB=qa_p72_s1_missing; s1 up -d server 2>&1 | tail -1
    sleep 90; counts
    s1 logs --no-log-prefix --timestamps server > "$P72_LOGS/i-server.log" 2>&1
    S1_DB=qa_p72_s1_missing s1 down 2>&1 | tail -1
    mark "CLEAR i"
    ;;
ii)
    "$here/universe.sh" up s1
    mark "FAULT ii: a host serve holds qa_p72_s1; compose serve (bind :0) tries the same universe"
    S1_DB=qa_p72_s1 S1_BIND=127.0.0.1:0 s1 up -d server 2>&1 | tail -1
    sleep 90; counts
    s1 logs --no-log-prefix --timestamps server > "$P72_LOGS/ii-server.log" 2>&1
    S1_DB=qa_p72_s1 s1 down 2>&1 | tail -1
    mark "CLEAR ii"
    "$here/universe.sh" down s1
    ;;
iii|iv)
    v=$1
    "$here/universe.sh" up s1 > /dev/null
    kill -TERM "$(cat "$P72_LOGS/serve.pid")"; sleep 3   # seeded and migrated; the container serves it
    S1_DB=qa_p72_s1 s1 up -d server 2>&1 | tail -1
    for _ in $(seq 1 100); do curl -sf -o /dev/null http://127.0.0.1:18181/openapi.json && break; sleep 0.3; done
    "$here/universe.sh" load s1 6 "73$( [ "$v" = iii ] && echo 1 || echo 4 )" &
    load=$!
    sleep 120
    if [ "$v" = iii ]; then
        mark "FAULT iii: docker kill -s KILL qa-p72-s1-server-1"
        docker kill -s KILL qa-p72-s1-server-1 > /dev/null
    else
        mark "FAULT iv: pg_terminate_backend on qa_p72_s1's advisory-lock holder"
        p72_psql -d postgres -c "SELECT pid, pg_terminate_backend(pid) FROM pg_locks l JOIN pg_database d ON d.oid = l.database WHERE l.locktype = 'advisory' AND l.granted AND d.datname = 'qa_p72_s1'" < /dev/null | tee -a "$P72_LOGS/timeline.txt"
    fi
    sleep 60; counts
    wait "$load" || mark "bots exited non-zero"
    counts
    s1 logs --no-log-prefix --timestamps server > "$P72_LOGS/$v-server.log" 2>&1
    S1_DB=qa_p72_s1 s1 down 2>&1 | tail -1
    mark "CLEAR $v"
    "$here/universe.sh" down s1
    ;;
esac
