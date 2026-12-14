#!/usr/bin/env bash
# Scenario 7: divergence after recovery. Tampers only qa_p72_s7* databases, at rest.
#  1. Universe qa_p72_s7 under 8 bots for 7 min (seed 7701: past the 1,000-record snapshot, so `old` has a record before it); then SIGKILL serve, so records stay
#     after the newest snapshot (a clean stop snapshots at the head and leaves no tail). It is
#     renamed qa_p72_s7base and used as a template.
#  2. One copy per variant (CREATE DATABASE … TEMPLATE qa_p72_s7base), tampered by one UPDATE whose
#     RETURNING proves the plant took:
#       control      untouched
#       tail         the first tail record with events: events → []
#       build        the first tail record: engine_build → another build
#       snaphash     the newest snapshot's state_hash column: first byte flipped
#       snappayload  the newest snapshot's payload: byte 100 flipped
#       old          the last record with events BEFORE the newest snapshot: events → []
#  3. Each copy: serve (60 s bound; SIGTERM if it comes up), then voidforge-replay postgres.
# Undo: every qa_p72_s7* database is dropped at the end.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
newest='(SELECT max(seq) FROM snapshots)'
drop_all() { for v in "" base control tail build snaphash snappayload old; do p72_psql -d postgres -c "DROP DATABASE IF EXISTS \"qa_p72_s7$v\" WITH (FORCE)" < /dev/null || true; done; }
trap drop_all EXIT

"$here/universe.sh" up s7 > /dev/null
"$here/universe.sh" load s7 7 7701 || mark "bots exited non-zero"
pid=$(cat "$P72_LOGS/serve.pid")
mark "SIGKILL serve $pid"
kill -KILL "$pid"
for _ in $(seq 1 100); do kill -0 "$pid" 2> /dev/null || break; sleep 0.1; done
mark "base: snapshots $(p72_psql -d qa_p72_s7 -c 'SELECT string_agg(seq::text, $$,$$ ORDER BY seq) FROM snapshots' < /dev/null), log head $(p72_psql -d qa_p72_s7 -c 'SELECT max(seq) FROM log_records' < /dev/null)"
p72_psql -d postgres -c 'ALTER DATABASE qa_p72_s7 RENAME TO qa_p72_s7base' < /dev/null

declare -A tamper=(
    [control]=""
    [tail]="UPDATE log_records SET events = '[]' WHERE seq = (SELECT min(seq) FROM log_records WHERE seq > $newest AND jsonb_array_length(events) > 0) RETURNING seq"
    [build]="UPDATE log_records SET engine_build = '0.0.9+p72tamper' WHERE seq = (SELECT min(seq) FROM log_records WHERE seq > $newest) RETURNING seq"
    [snaphash]="UPDATE snapshots SET state_hash = set_byte(state_hash, 0, get_byte(state_hash, 0) # 255) WHERE seq = $newest RETURNING seq"
    [snappayload]="UPDATE snapshots SET payload = set_byte(payload, 100, get_byte(payload, 100) # 1) WHERE seq = $newest RETURNING seq"
    [old]="UPDATE log_records SET events = '[]' WHERE seq = (SELECT max(seq) FROM log_records WHERE seq <= $newest AND jsonb_array_length(events) > 0) RETURNING seq"
)
for v in control tail build snaphash snappayload old; do
    db="qa_p72_s7$v"
    p72_db_guard "$db"
    p72_psql -d postgres -c "CREATE DATABASE \"$db\" TEMPLATE qa_p72_s7base" < /dev/null
    if [ -n "${tamper[$v]}" ]; then
        got=$(p72_psql -d "$db" -c "${tamper[$v]}" < /dev/null)
        [ -n "$got" ] || { mark "$v: the tamper changed nothing; stopping"; exit 1; }
        mark "$v: tampered seq $got"
    fi
    out="$P72_LOGS/$v"
    mark "$v: serve starting"
    set +e
    VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" setsid "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
        --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" > "$out.serve.stdout" 2> "$out.serve.stderr" < /dev/null &
    spid=$!
    for _ in $(seq 1 600); do
        grep -q '^ready:' "$out.serve.stdout" "$out.serve.stderr" 2> /dev/null && { mark "$v: serve is up; SIGTERM"; kill -TERM "$spid"; break; }
        kill -0 "$spid" 2> /dev/null || break
        sleep 0.1
    done
    wait "$spid"
    mark "$v: serve exit $?"
    DATABASE_URL="$P72_URL_BASE/$db" "$P72_BIN/voidforge-replay" postgres --rules rules/v0-fast.toml \
        > "$out.replay.stdout" 2> "$out.replay.stderr" < /dev/null
    mark "$v: replay exit $?"
    set -e
done
for v in base control tail build snaphash snappayload old; do
    p72_psql -d postgres -c "DROP DATABASE IF EXISTS \"qa_p72_s7$v\" WITH (FORCE)" < /dev/null
done
mark "dropped every qa_p72_s7* database"
