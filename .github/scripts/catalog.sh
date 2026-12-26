#!/usr/bin/env bash
# `just catalog [set]` (slice 73 PR 3, D-096): the web's /catalog for a rule set, with no universe.
# It runs `voidforge-server rules-only` on 127.0.0.1:8080 and voidforge-web on 127.0.0.1:8081
# (just serve's usual ports, so it's one or the other), then prints the page's URL. Ctrl-C stops both.
#
# It needs the local stack's dex (`just up`), because the web reads the issuer's discovery when it
# starts. It touches no database. A busy port fails loudly and names the likely cause.
set -euo pipefail
rules="${1:-rules/main}"
issuer=http://localhost:5556/dex
web_secret=voidforge-web-local-test-secret  # TEST-ONLY, from deploy/dex/config*.yaml

say() { printf 'catalog: %s\n' "$*" >&2; }

if ! curl -fsS -o /dev/null --max-time 3 "$issuer/.well-known/openid-configuration"; then
    say "dex isn't answering at $issuer: start the stack with \`just up\` first"
    exit 1
fi
for port in 8080 8081; do
    if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
        say "127.0.0.1:$port is in use: is \`just serve\` or another \`just catalog\` running? Stop it first"
        exit 1
    fi
done

SQLX_OFFLINE=true cargo build -q --locked -p voidforge-server -p voidforge-web
target_dir=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

pids=()
stop() {
    for pid in "${pids[@]}"; do kill -TERM "$pid" 2>/dev/null || true; done
    wait 2>/dev/null || true
}
trap stop EXIT
trap 'exit 130' INT TERM

ready=$(mktemp)
OTEL_EXPORTER_OTLP_ENDPOINT="${OTEL_EXPORTER_OTLP_ENDPOINT-}" \
    "$target_dir/debug/voidforge-server" rules-only --rules "$rules" --bind 127.0.0.1:8080 > "$ready" &
pids+=("$!")
for _ in $(seq 100); do
    grep -q '^ready:' "$ready" && break
    kill -0 "${pids[0]}" 2>/dev/null || { say "rules-only stopped: see its message above"; exit 1; }
    sleep 0.1
done
grep -q '^ready:' "$ready" || { say "rules-only didn't get ready in 10 s"; exit 1; }
rm -f "$ready"

VOIDFORGE_WEB_CLIENT_SECRET="$web_secret" OTEL_EXPORTER_OTLP_ENDPOINT="${OTEL_EXPORTER_OTLP_ENDPOINT-}" \
    "$target_dir/debug/voidforge-web" &
pids+=("$!")
for _ in $(seq 100); do
    curl -fsS -o /dev/null --max-time 1 http://127.0.0.1:8081/catalog && break
    kill -0 "${pids[1]}" 2>/dev/null || { say "the web stopped: see its message above"; exit 1; }
    sleep 0.1
done
say "the catalog of $rules: http://localhost:8081/catalog  (Ctrl-C stops it)"
wait -n "${pids[@]}"
