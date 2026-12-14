#!/usr/bin/env bash
# P7.2 staging: a fresh fast-rules universe in its own qa_p72_<name> database, served on
# 127.0.0.1:$P72_API_PORT with OTLP export to the qa-p72 collector, and optionally the bots' load.
#
#   universe.sh up <name> [extra serve flags…]   create + seed + serve (background); pid in $P72_LOGS/serve.pid
#   universe.sh load <name> <minutes> <seed>     the nightly's 8-bot sim against it (foreground)
#   universe.sh down <name>                      SIGTERM serve (clean stop), drop the database
#
# Run from the checkout's root with P72_LOGS set. Every database name is checked against qa_p72_*.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
cmd=${1:?up, load or down}
name=${2:?a universe name}
db="qa_p72_$name"
p72_db_guard "$db"
mkdir -p "$P72_LOGS"
case "$cmd" in
up)
    shift 2
    p72_pg_guard
    p72_psql -d postgres -c "CREATE DATABASE \"$db\"" < /dev/null
    VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" "$P72_BIN/voidforge-server" seed --seed 20261023 \
        --players "${P72_PLAYERS:-8}" --rules rules/v0-fast.toml > "$P72_LOGS/seed.log" 2>&1
    echo "$(p72_now) serve starting on $db" >> "$P72_LOGS/timeline.txt"
    VOIDFORGE_REGISTER_INVITE="$P72_INVITE" VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" \
        setsid ${P72_WRAP:-} "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
        --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" "$@" \
        >> "$P72_LOGS/serve.stdout" 2>> "$P72_LOGS/serve.stderr" < /dev/null &
    echo $! > "$P72_LOGS/serve.pid"
    for _ in $(seq 1 300); do
        grep -q '^ready:' "$P72_LOGS/serve.stdout" "$P72_LOGS/serve.stderr" 2> /dev/null && break
        kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null || { echo "serve exited; see $P72_LOGS/serve.stderr" >&2; exit 1; }
        sleep 0.2
    done
    echo "$(p72_now) serve ready pid $(cat "$P72_LOGS/serve.pid")" | tee -a "$P72_LOGS/timeline.txt"
    ;;
load)
    minutes=${3:?minutes}
    seed=${4:?seed}
    echo "$(p72_now) bots start: 8 bots, seed $seed, $minutes min, host load $(cut -d' ' -f1-3 /proc/loadavg)" >> "$P72_LOGS/timeline.txt"
    set +e
    "$P72_BIN/voidforge-bots" sim --api "http://127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" \
        --run "p72$name$seed" --seed "$seed" --minutes "$minutes" \
        > "$P72_LOGS/sim.out" 2> "$P72_LOGS/bots.stderr" < /dev/null
    code=$?
    echo "$(p72_now) bots exit $code" | tee -a "$P72_LOGS/timeline.txt"
    exit "$code"
    ;;
down)
    if [ -f "$P72_LOGS/serve.pid" ] && kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null; then
        kill -TERM "$(cat "$P72_LOGS/serve.pid")"
        for _ in $(seq 1 300); do kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null || break; sleep 0.1; done
    fi
    p72_psql -d postgres -c "DROP DATABASE IF EXISTS \"$db\" WITH (FORCE)" < /dev/null
    echo "$(p72_now) dropped $db" | tee -a "$P72_LOGS/timeline.txt"
    ;;
*) echo "up, load or down" >&2; exit 2 ;;
esac
