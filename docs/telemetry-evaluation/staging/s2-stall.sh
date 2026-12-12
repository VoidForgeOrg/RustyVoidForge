#!/usr/bin/env bash
# Scenario 2: a slow or stuck step, under the bots' load (8 bots, 7 min, seed 7302).
#  +2:00 a psql session takes LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE for 60 s (append blocked);
#  +4:30 SIGSTOP serve for 30 s, then SIGCONT (whole-process stall, exporter included).
# Undo: universe.sh down s2.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
"$here/universe.sh" up s2 > /dev/null
"$here/universe.sh" load s2 7 7302 &
load=$!
sleep 120
mark "FAULT a: LOCK TABLE log_records ACCESS EXCLUSIVE for 60 s"
p72_psql -d qa_p72_s2 -c "BEGIN; LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(60); COMMIT;" < /dev/null > /dev/null
mark "CLEAR a"
sleep 90
pid=$(cat "$P72_LOGS/serve.pid")
mark "FAULT b: SIGSTOP serve $pid for 30 s"
kill -STOP "$pid"; sleep 30; kill -CONT "$pid"
mark "CLEAR b"
wait "$load" || mark "bots exited non-zero"
"$here/universe.sh" down s2 > /dev/null
