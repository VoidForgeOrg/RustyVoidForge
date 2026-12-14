#!/usr/bin/env bash
# Scenario 1 (iii), as restaged: `docker kill` doesn't trigger compose's restart policy (Docker treats
# it as a user stop: RestartCount stays 0), so the crash runs serve on the host under a shell
# supervisor (`until serve; do …; done`, R1's S-4 option) and SIGKILLs serve itself under load.
# Undo: kill the supervisor, then universe.sh down s1k.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
db=qa_p72_s1k
p72_psql -d postgres -c "CREATE DATABASE $db" < /dev/null
VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" "$P72_BIN/voidforge-server" seed --seed 20261023 --players 8 --rules rules/v0-fast.toml > "$P72_LOGS/seed.log" 2>&1
( until VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
      --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" >> "$P72_LOGS/serve.stdout" 2>> "$P72_LOGS/serve.stderr" < /dev/null; do
    echo "$(p72_now) supervisor: serve exited $?; restarting in 1 s" >> "$P72_LOGS/serve.stderr"; sleep 1; done ) &
sup=$!
for _ in $(seq 1 100); do curl -sf -o /dev/null "http://127.0.0.1:$P72_API_PORT/openapi.json" && break; sleep 0.3; done
"$P72_BIN/voidforge-bots" sim --api "http://127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" --run p72s1k --seed 732 --minutes 4 \
    > "$P72_LOGS/sim.out" 2> "$P72_LOGS/bots.stderr" < /dev/null &
bots=$!
sleep 120
pid=$(pgrep -f "voidforge-server serve --rules rules/v0-fast.toml --bind 127.0.0.1:$P72_API_PORT" | head -1)
mark "FAULT iii: kill -KILL serve pid $pid"
kill -KILL "$pid"
wait "$bots" || mark "bots exited $?"
sleep 30
mark "CLEAR iii: stopping the supervisor and serve"
kill "$sup"; pkill -TERM -f "voidforge-server serve --rules rules/v0-fast.toml --bind 127.0.0.1:$P72_API_PORT" || true
sleep 3
p72_psql -d postgres -c "DROP DATABASE IF EXISTS $db WITH (FORCE)" < /dev/null
