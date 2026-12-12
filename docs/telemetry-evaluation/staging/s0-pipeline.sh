#!/usr/bin/env bash
# Scenario 0: the telemetry pipeline itself fails while the bots play.
# A fresh universe s0; the bots play 8 minutes. At +2 min otel-lgtm is paused for 90 s (the
# userland proxy keeps accepting on 3000/4317/4318), at +5 min it is stopped for 90 s, then
# started. Each step's time goes to $P72_LOGS/timeline.txt; a bare connect to 4317 (what
# deploy/verify_stack.py's check_otel does) and a real OTLP/HTTP POST are tried during each fault.
# Undo: universe.sh down s0; otel-lgtm is started again by the script itself.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
c=qa-p72-otel-lgtm-1
probe() {
    local tag=$1
    python3 -I -c 'import socket; socket.create_connection(("127.0.0.1", 4317), timeout=5).close(); print("bare connect 4317: OK")' \
        > "$P72_LOGS/probe-$tag.txt" 2>&1 || echo "bare connect 4317: FAILED" >> "$P72_LOGS/probe-$tag.txt"
    curl -s -m 8 -o /dev/null -w 'POST 4318/v1/traces: %{http_code} in %{time_total}s\n' \
        -H 'Content-Type: application/json' -d '{"resourceSpans":[]}' http://localhost:4318/v1/traces \
        >> "$P72_LOGS/probe-$tag.txt" 2>&1 || true
    curl -s -m 8 -o /dev/null -w 'GET 3000/api/health: %{http_code} in %{time_total}s\n' \
        http://localhost:3000/api/health >> "$P72_LOGS/probe-$tag.txt" 2>&1 || true
}
"$here/universe.sh" up s0
"$here/universe.sh" load s0 8 7300 &
load=$!
sleep 120
probe before
echo "$(p72_now) FAULT docker pause $c" >> "$P72_LOGS/timeline.txt"
docker pause "$c" > /dev/null
sleep 30; probe paused; sleep 60
docker unpause "$c" > /dev/null
echo "$(p72_now) CLEAR docker unpause $c" >> "$P72_LOGS/timeline.txt"
sleep 90
echo "$(p72_now) FAULT docker stop $c" >> "$P72_LOGS/timeline.txt"
docker stop "$c" > /dev/null
sleep 30; probe stopped; sleep 60
docker start "$c" > /dev/null
echo "$(p72_now) CLEAR docker start $c" >> "$P72_LOGS/timeline.txt"
wait "$load" || echo "$(p72_now) bots exited non-zero" >> "$P72_LOGS/timeline.txt"
probe after
