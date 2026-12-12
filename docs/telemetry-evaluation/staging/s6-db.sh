#!/usr/bin/env bash
# Scenario 6: a slow or full database, under the bots' load. One part per run:
#   s6-db.sh slow   serve reaches Postgres through delayproxy.py on 15432: 0 s for 2 min, then
#                   0.2 s for 2 min, 2 s for 2 min, 0 s again (8 bots, 9 min, seed 7601).
#   s6-db.sh slow2  the 2 s phase alone, under live load: 0 s for 1 min, 2 s for 2 min, 0 s (seed 7611).
#   s6-db.sh conn   +1:30 psql sessions inside the Postgres container fill every connection slot
#                   with pg_sleep(150) (they expire on their own); a dex password grant is tried;
#                   serve is stopped cleanly and restarted during the fill, then again after it
#                   (8 bots, 7 min, seed 7602).
#   s6-db.sh conn2  serve stopped first, THEN every slot filled (pg_sleep(120)), then serve started
#                   (90 s bound): the restart case (2 min of 8 bots before, seed 7612).
#   s6-db.sh disk   serve on a throwaway Postgres whose data directory is a 128 MB tmpfs (S6_TMPFS;
#                   64 MB, the first try, is too small to seed: initdb alone takes 46 MB)
#                   (compose.s6.yaml, project qa-p72-s6, port 25432); +1:00 a filler table
#                   takes the space until writes fail; 3 min watched (8 bots, 6 min, seed 7603).
# Undo: each part drops its own qa_p72_s6* database and stops what it started;
#       disk also runs `docker compose -f compose.s6.yaml -p qa-p72-s6 down --volumes`.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
part=${1:?slow, slow2, conn, conn2 or disk}
url_local=postgres://voidforge:voidforge-local-test-password@localhost

case "$part" in
slow)
    echo 0 > "$P72_LOGS/delay"
    python3 -I "$here/delayproxy.py" 15432 5432 "$P72_LOGS/delay" > "$P72_LOGS/proxy.log" 2>&1 &
    proxy=$!
    trap 'kill $proxy 2> /dev/null || true' EXIT
    sleep 1
    P72_URL_BASE="$url_local:15432" "$here/universe.sh" up s6slow > /dev/null
    "$here/universe.sh" load s6slow 9 7601 &
    load=$!
    sleep 120
    mark "FAULT i-a: +0.2 s per round trip"; echo 0.2 > "$P72_LOGS/delay"; sleep 120
    mark "FAULT i-b: +2 s per round trip"; echo 2 > "$P72_LOGS/delay"; sleep 120
    mark "CLEAR i: 0 s"; echo 0 > "$P72_LOGS/delay"
    wait "$load" || mark "bots exited non-zero"
    if kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null; then mark "serve still running"; else mark "serve is gone"; fi
    "$here/universe.sh" down s6slow > /dev/null
    ;;
slow2)
    # The 2 s phase again, with the bots' load live in it (in `slow` the bots had stopped at 0.2 s).
    echo 0 > "$P72_LOGS/delay"
    python3 -I "$here/delayproxy.py" 15432 5432 "$P72_LOGS/delay" > "$P72_LOGS/proxy.log" 2>&1 &
    proxy=$!
    trap 'kill $proxy 2> /dev/null || true' EXIT
    sleep 1
    P72_URL_BASE="$url_local:15432" "$here/universe.sh" up s6slow2 > /dev/null
    "$here/universe.sh" load s6slow2 5 7611 &
    load=$!
    sleep 60
    mark "FAULT i-b: +2 s per round trip, under load"; echo 2 > "$P72_LOGS/delay"; sleep 120
    mark "CLEAR i: 0 s"; echo 0 > "$P72_LOGS/delay"
    wait "$load" || mark "bots exited non-zero"
    if kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null; then mark "serve still running"; else mark "serve is gone"; fi
    "$here/universe.sh" down s6slow2 > /dev/null
    ;;
conn)
    db=qa_p72_s6conn
    "$here/universe.sh" up s6conn > /dev/null
    "$here/universe.sh" load s6conn 7 7602 &
    load=$!
    sleep 90
    mark "connections before: $(p72_psql -d postgres -c 'SELECT count(*) FROM pg_stat_activity' < /dev/null)"
    mark "FAULT ii: filling every connection slot with pg_sleep(150)"
    docker exec qa-p72-postgres-1 sh -c 'for i in $(seq 1 110); do PGAPPNAME=p72fill psql -U voidforge -X -q -d postgres -c "SELECT pg_sleep(150)" > /dev/null 2>&1 & done; wait' &
    sleep 10
    mark "a new connection: $(p72_psql -d postgres -c 'SELECT 1' < /dev/null 2>&1 | head -1)"
    mark "dex password grant: HTTP $(curl -s -o "$P72_LOGS/grant.json" -w '%{http_code}' --max-time 15 \
        -d 'grant_type=password&username=alice%40voidforge.test&password=alice-local-test-password&client_id=voidforge-cli&scope=openid%20email' \
        "$P72_ISSUER/token")"
    sleep 20
    mark "stopping serve cleanly (SIGTERM) during the fill"
    pid=$(cat "$P72_LOGS/serve.pid"); kill -TERM "$pid"
    for _ in $(seq 1 600); do kill -0 "$pid" 2> /dev/null || break; sleep 0.1; done
    mark "restarting serve during the fill"
    set +e
    VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" timeout 60 "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
        --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" > "$P72_LOGS/serve2.stdout" 2> "$P72_LOGS/serve2.stderr" < /dev/null
    mark "restart during the fill: exit $?"
    set -e
    for _ in $(seq 1 200); do
        [ "$(docker exec qa-p72-postgres-1 sh -c 'pgrep psql | wc -l' 2> /dev/null || echo 0)" = 0 ] && break; sleep 1
    done
    mark "CLEAR ii: the fill expired; restarting serve"
    VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" setsid "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
        --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" >> "$P72_LOGS/serve3.stdout" 2>> "$P72_LOGS/serve3.stderr" < /dev/null &
    echo $! > "$P72_LOGS/serve.pid"
    for _ in $(seq 1 300); do grep -q '^ready:' "$P72_LOGS/serve3.stdout" "$P72_LOGS/serve3.stderr" 2> /dev/null && break; sleep 0.2; done
    mark "serve after the fill: $(grep -h '^ready:' "$P72_LOGS/serve3.stdout" "$P72_LOGS/serve3.stderr" | head -1)"
    wait "$load" || mark "bots exited non-zero"
    "$here/universe.sh" down s6conn > /dev/null
    ;;
conn2)
    # The restart case done right: in `conn` the restarted serve took the slots its own clean stop
    # had freed. Here serve is stopped FIRST, then every slot is filled, then serve is started.
    db=qa_p72_s6conn2
    "$here/universe.sh" up s6conn2 > /dev/null
    "$here/universe.sh" load s6conn2 2 7612 || mark "bots exited non-zero"
    mark "stopping serve cleanly (SIGTERM)"
    pid=$(cat "$P72_LOGS/serve.pid"); kill -TERM "$pid"
    for _ in $(seq 1 600); do kill -0 "$pid" 2> /dev/null || break; sleep 0.1; done
    mark "connections before: $(p72_psql -d postgres -c 'SELECT count(*) FROM pg_stat_activity' < /dev/null)"
    mark "FAULT ii: filling every connection slot with pg_sleep(120)"
    docker exec qa-p72-postgres-1 sh -c 'for i in $(seq 1 110); do PGAPPNAME=p72fill psql -U voidforge -X -q -d postgres -c "SELECT pg_sleep(120)" > /dev/null 2>&1 & done; wait' &
    sleep 10
    mark "a new connection: $(p72_psql -d postgres -c 'SELECT 1' < /dev/null 2>&1 | head -1)"
    mark "starting serve during the fill (90 s bound)"
    set +e
    VOIDFORGE_DATABASE_URL="$P72_URL_BASE/$db" timeout 90 "$P72_BIN/voidforge-server" serve --rules rules/v0-fast.toml \
        --bind "127.0.0.1:$P72_API_PORT" --issuer "$P72_ISSUER" > "$P72_LOGS/serve2.stdout" 2> "$P72_LOGS/serve2.stderr" < /dev/null
    mark "serve during the fill: exit $?"
    set -e
    for _ in $(seq 1 200); do
        [ "$(docker exec qa-p72-postgres-1 sh -c 'pgrep psql | wc -l' 2> /dev/null || echo 0)" = 0 ] && break; sleep 1
    done
    mark "CLEAR ii: the fill expired"
    p72_psql -d postgres -c "DROP DATABASE IF EXISTS \"$db\" WITH (FORCE)" < /dev/null
    mark "dropped $db"
    ;;
disk)
    s6() { docker compose -f "$here/compose.s6.yaml" -p qa-p72-s6 "$@"; }
    # A failure anywhere still takes the throwaway Postgres down (attempt 1 at 64 MB died in seed).
    trap 's6 down --volumes > /dev/null 2>&1 || true' EXIT
    export S6_TMPFS="${S6_TMPFS:-128m}"
    s6 up -d --wait
    export P72_PG_CONTAINER=qa-p72-s6-pg-small-1 P72_URL_BASE="$url_local:25432"
    mark "pg-small up: $(docker exec qa-p72-s6-pg-small-1 df -h /var/lib/postgresql | tail -1)"
    "$here/universe.sh" up s6disk > /dev/null
    "$here/universe.sh" load s6disk 6 7603 &
    load=$!
    sleep 60
    mark "FAULT iii: a filler table takes the space ($(docker exec qa-p72-s6-pg-small-1 df -h /var/lib/postgresql | tail -1))"
    p72_psql -d qa_p72_s6disk -c "CREATE TABLE p72_filler (b bytea)" < /dev/null
    set +e
    for i in $(seq 1 200); do
        out=$(p72_psql -d qa_p72_s6disk -c "INSERT INTO p72_filler SELECT decode(string_agg(md5(random()::text), ''), 'hex') FROM generate_series(1, 32768)" < /dev/null 2>&1)
        [ -n "$out" ] && { mark "filler insert $i: $out"; break; }
    done
    set -e
    mark "after the fill: $(docker exec qa-p72-s6-pg-small-1 df -h /var/lib/postgresql | tail -1)"
    sleep 180
    if kill -0 "$(cat "$P72_LOGS/serve.pid")" 2> /dev/null; then mark "serve still running"; else mark "serve is gone"; fi
    wait "$load" || mark "bots exited non-zero"
    docker logs qa-p72-s6-pg-small-1 > "$P72_LOGS/pg-small.log" 2>&1 || true
    "$here/universe.sh" down s6disk > /dev/null || mark "down failed (the database may be gone)"
    s6 down --volumes
    mark "qa-p72-s6 down"
    ;;
*) echo "slow, conn or disk" >&2; exit 2 ;;
esac
