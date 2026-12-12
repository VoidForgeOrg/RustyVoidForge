#!/usr/bin/env bash
# Scenario 4: one player's failing commands among normal play. Under the bots' load (8 bots, 6 min,
# seed 7304), a registered test player (username p72eve, test-only email and password below) joins
# at +1:00, then from +1:30 sends one refused command every 3 s for 2 min, cycling through:
#   foreign planet (another player's homeworld), not enough to build, a malformed body,
#   an invalid idempotency key, a junk bearer token. Each answer goes to $P72_LOGS/eve.tsv.
# Undo: universe.sh down s4 (the dex login p72eve stays in the scratch dex store; down -v removes it).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
api="http://127.0.0.1:$P72_API_PORT"
P72_PLAYERS=9 "$here/universe.sh" up s4 > /dev/null
"$here/universe.sh" load s4 6 7304 &
load=$!
sleep 60
pw=p72-eval-test-password-0001
curl -s -o "$P72_LOGS/register.json" -w '%{http_code}\n' -H 'Content-Type: application/json' \
    -d "{\"invite\":\"$P72_INVITE\",\"username\":\"p72eve\",\"email\":\"p72eve@example.test\",\"password\":\"$pw\"}" \
    "$api/register" | sed 's/^/register: /' | tee -a "$P72_LOGS/timeline.txt"
tok=$(curl -s -d "grant_type=password&username=p72eve%40example.test&password=$pw&client_id=voidforge-cli&scope=openid%20email" \
    "$P72_ISSUER/token" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["id_token"])')
me=$(curl -s -H "Authorization: Bearer $tok" "$api/players/me")
echo "$me" | python3 -I -c 'import json,sys; d=json.load(sys.stdin); print("eve player_id", d.get("player_id") or d.get("id"))' | tee -a "$P72_LOGS/timeline.txt"
sleep 30
mark "FAULT: eve's refused commands begin"
send() {  # kind, body, key, token
    local out
    out=$(curl -s -w ' %{http_code}' -H "Authorization: Bearer $4" -H 'Content-Type: application/json' \
        -H "Idempotency-Key: $3" -d "$2" "$api/commands")
    printf '%s\t%s\t%s\n' "$(p72_now)" "$1" "$out" >> "$P72_LOGS/eve.tsv"
}
for i in $(seq 1 8); do
    send foreign_planet '{"type":"build_building","payload":{"planet_id":49,"building_type":"shipyard"}}' "p72eve-f$i" "$tok"; sleep 3
    send unknown_planet '{"type":"build_building","payload":{"planet_id":999999,"building_type":"shipyard"}}' "p72eve-u$i" "$tok"; sleep 3
    send malformed '{"type":"build_building","payload":' "p72eve-m$i" "$tok"; sleep 3
    send bad_key '{"type":"build_building","payload":{"planet_id":49,"building_type":"shipyard"}}' 'bad key with spaces' "$tok"; sleep 3
    send junk_token '{"type":"build_building","payload":{"planet_id":49,"building_type":"shipyard"}}' "p72eve-j$i" 'junk.token.here'; sleep 3
done
mark "CLEAR: eve stops"
wait "$load" || mark "bots exited non-zero"
"$here/universe.sh" down s4 > /dev/null
