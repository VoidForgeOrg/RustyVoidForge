#!/usr/bin/env bash
# Scenario 5, carry P6.2 QA I1: a dex refusal serve can't name (gRPC Unknown other than the
# static-user text), staged from outside: dex stays up while its storage refuses every new
# password row (a NOT VALID CHECK (false) on the scratch qa-p72 dex database's `password` table).
#   1. a registration (fresh test username p72i1a) while the constraint is in place;
#   2. the constraint dropped, a registration with another fresh username (p72i1b): the control.
# Test-only values: p72i1*@example.test, password p72-eval-test-password-0001.
# Undo: the constraint is dropped in step 2 (and again on exit); universe.sh down s5i1.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/env.sh"
api="http://127.0.0.1:$P72_API_PORT"
pw=p72-eval-test-password-0001
dexsql() { docker exec -i qa-p72-postgres-1 psql -U voidforge -X -q -v ON_ERROR_STOP=1 -At -d dex "$@"; }
undo() { dexsql -c 'ALTER TABLE password DROP CONSTRAINT IF EXISTS p72_i1_refuse' < /dev/null; }
trap undo EXIT
step() { printf '%s\t%s\t%s\n' "$(p72_now)" "$1" "$2" | tee -a "$P72_LOGS/steps.tsv"; }
reg() {  # label username
    step "$1" "$(curl -s -m 20 -w ' %{http_code}' -H 'Content-Type: application/json' \
        -d "{\"invite\":\"$P72_INVITE\",\"username\":\"$2\",\"email\":\"$2@example.test\",\"password\":\"$pw\"}" "$api/register")"
}
"$here/universe.sh" up s5i1 > /dev/null
sleep 3
dexsql -c 'ALTER TABLE password ADD CONSTRAINT p72_i1_refuse CHECK (false) NOT VALID' < /dev/null
step "FAULT" "dex's password table refuses every new row"
reg "register p72i1a while dex's storage refuses" p72i1a
undo
step "CLEAR" "constraint dropped"
reg "register p72i1b (control)" p72i1b
sleep 2
docker logs --since 2m qa-p72-dex-1 > "$P72_LOGS/dex.log" 2>&1
"$here/universe.sh" down s5i1 > /dev/null
