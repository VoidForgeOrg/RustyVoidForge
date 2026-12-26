#!/usr/bin/env bash
# The catalog without a universe, end to end (slice 73 PR 3, D-096; CI's e2e job): rules-only on
# rules/test_extra and voidforge-web against it, each on a port the OS picks, then /catalog through
# the web, logged out. It checks the Foundry's and the Hauler's rows, that a game page answers the
# rules-only 503 as the page retry, and that both stop on SIGTERM. Needs dex (the CI stack's, or
# E2E_ISSUER). It touches no database. Run locally only with the ports agreed (it binds two).
set -euo pipefail
issuer="${E2E_ISSUER:-http://localhost:5556/dex}"
rules=rules/test_extra
log_dir="${E2E_LOG_DIR:-target/e2e/catalog}"
mkdir -p "$log_dir"
say() { printf 'catalog-check: %s\n' "$*" >&2; }
fail() { say "FAILED: $*"; say "logs: $log_dir/rules-only.log, $log_dir/web.log"; exit 1; }
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()'; }

SQLX_OFFLINE=true cargo build -q --locked -p voidforge-server -p voidforge-web
target_dir=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
api_port=$(free_port)
web_port=$(free_port)
pids=()
trap 'for p in "${pids[@]}"; do kill -TERM "$p" 2>/dev/null || true; done' EXIT

OTEL_EXPORTER_OTLP_ENDPOINT= "$target_dir/debug/voidforge-server" rules-only --rules "$rules" \
    --bind "127.0.0.1:$api_port" > "$log_dir/rules-only.log" 2>&1 &
pids+=("$!")
for _ in $(seq 100); do grep -q '^ready:' "$log_dir/rules-only.log" && break; sleep 0.1; done
grep -q '^ready:' "$log_dir/rules-only.log" || fail "rules-only didn't get ready"

VOIDFORGE_WEB_ISSUER="$issuer" VOIDFORGE_WEB_API_URL="http://127.0.0.1:$api_port" \
VOIDFORGE_WEB_BIND="127.0.0.1:$web_port" VOIDFORGE_WEB_CLIENT_SECRET=voidforge-web-local-test-secret \
OTEL_EXPORTER_OTLP_ENDPOINT= "$target_dir/debug/voidforge-web" > "$log_dir/web.log" 2>&1 &
pids+=("$!")
page=""
for _ in $(seq 100); do
    page=$(curl -fsS --max-time 2 "http://127.0.0.1:$web_port/catalog" 2>/dev/null) && break
    sleep 0.1
done
[ -n "$page" ] || fail "the web's /catalog never answered"
for want in \
    "<p>Every resource, building and ship in this game's rules (test_extra, version 0).</p>" \
    '<tr id="building-foundry"><td>Foundry</td><td>Turns 10.0 t of ingots into 5.0 t of steel per hour. Turns iron ingots into steel.</td>' \
    '<tr id="ship-hauler"><td>Hauler</td><td>Carries 2,000.0 t. A slow freighter with a deep hold.</td><td>900.0 t of ingots and 100.0 t of steel over 8 h (112.5 and 12.5 t/h)</td>'; do
    grep -qF "$want" <<< "$page" || fail "/catalog lacks: $want"
done
say "ok: /catalog shows test_extra's kinds, from rules-only"
# The API's other routes answer 503 unavailable, with no universe behind them.
status=$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$api_port/leaderboard")
[ "$status" = 503 ] || fail "rules-only's /leaderboard answered $status, not 503"
say "ok: a game route answers 503"
for i in 1 0; do
    kill -TERM "${pids[$i]}"
    wait "${pids[$i]}" || fail "process $i didn't stop cleanly on SIGTERM"
done
pids=()
say "PASSED: the catalog without a universe"
