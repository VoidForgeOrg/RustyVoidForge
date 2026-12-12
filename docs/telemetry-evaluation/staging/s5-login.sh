#!/usr/bin/env bash
# Scenario 5: login and registration failures. serve (invite set) on :18181, voidforge-web on :8081,
# the bots' load (8 bots, 9 homeworlds... registrations need free homeworlds only to join, not to
# register). Every step's time and answer goes to $P72_LOGS/steps.tsv. Test-only names: p72r<N>,
# p72r<N>@example.test, password p72-eval-test-password-0001; the static user alice.
# dex pauses: `docker pause qa-p72-dex-1` around the two "dex down" steps.
# Undo: kill web, universe.sh down s5, `docker unpause` if a step failed mid-pause.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
api="http://127.0.0.1:$P72_API_PORT"
pw=p72-eval-test-password-0001
step() { printf '%s\t%s\t%s\n' "$(p72_now)" "$1" "$2" | tee -a "$P72_LOGS/steps.tsv"; }
reg() {  # label invite username email
    step "$1" "$(curl -s -m 20 -w ' %{http_code}' -H 'Content-Type: application/json' \
        -d "{\"invite\":\"$2\",\"username\":\"$3\",\"email\":\"$4\",\"password\":\"$pw\"}" "$api/register")"
}
P72_PLAYERS=9 "$here/universe.sh" up s5 > /dev/null
VOIDFORGE_WEB_CLIENT_SECRET=voidforge-web-local-test-secret VOIDFORGE_WEB_API_URL="$api" \
    "$P72_BIN/voidforge-web" > "$P72_LOGS/web.stdout" 2> "$P72_LOGS/web.stderr" < /dev/null &
web=$!
for _ in $(seq 1 50); do curl -s -o /dev/null http://localhost:8081/ && break; sleep 0.2; done
"$here/universe.sh" load s5 6 7305 &
load=$!
sleep 30
for i in $(seq 1 20); do reg wrong_invite "p72-wrong-invite-not-a-secret-$i-000000000" "p72w$i" "p72w$i@example.test"; done
sleep 15
for i in 1 2 3 4 5 6; do reg cap "$P72_INVITE" "p72r$i" "p72r$i@example.test"; done
sleep 20
reg static_email "$P72_INVITE" p72alice alice@voidforge.test
sleep 15
step dex_pause "docker pause qa-p72-dex-1"; docker pause qa-p72-dex-1 > /dev/null
reg dex_down_create "$P72_INVITE" p72half p72half@example.test
step web_login_dex_down "$(python3 -I "$here/weblogin.py" alice@voidforge.test alice-local-test-password 2>&1 | tail -1)"
docker unpause qa-p72-dex-1 > /dev/null; step dex_unpause "docker unpause qa-p72-dex-1"
sleep 15
reg half_done_retry "$P72_INVITE" p72half p72half@example.test
sleep 10
step web_wrong_password "$(python3 -I "$here/weblogin.py" alice@voidforge.test not-the-password 2>&1 | tail -1)"
step web_ok_and_replay "$(python3 -I "$here/weblogin.py" alice@voidforge.test alice-local-test-password replay 2>&1 | tr '\n' ' ')"
wait "$load" || step bots "exited non-zero"
kill "$web"
"$here/universe.sh" down s5 > /dev/null
