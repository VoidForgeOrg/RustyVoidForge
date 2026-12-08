#!/usr/bin/env bash
# Regression cases for database.sh's URL guard (Phase 5 gate, P5-R2-1): through both entry points,
# the stage and `--nightly-crash` (nightly-crash.sh's), a DATABASE_URL whose query, fragment or
# escape could name another database than voidforge_test is refused before any psql or cargo call;
# a plain voidforge_test URL gets past the guard. sqlx 0.9 names a database from the query only with
# `dbname`; `application_name=/…` hides one behind a slash, and the path is percent-decoded.
# Nothing here reaches a server: psql, sqlx and cargo-nextest are fakes that log their calls.
# Run by CI's lint job and just lint. Exit codes: 0 every case passed; 1 one failed.
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
for tool in psql sqlx cargo-nextest cargo; do
    printf '#!/usr/bin/env bash\necho "%s $*" >> "$FAKE_CALLS"\nexit 1\n' "$tool" > "$tmp/bin/$tool"
done
chmod +x "$tmp/bin/"*
base="postgres://voidforge:pw@localhost:5432"
bad=0

# run <mode> <url>: runs database.sh with the fakes; sets code, calls and err.
run() {
    : > "$tmp/calls"
    env PATH="$tmp/bin:$PATH" FAKE_CALLS="$tmp/calls" DATABASE_URL="$2" PSQL="$tmp/bin/psql" \
        VOIDFORGE_DB_LOCK_WAIT=0 "$here/database.sh" $1 > /dev/null 2> "$tmp/err" < /dev/null
    code=$?
    calls=$(wc -l < "$tmp/calls" | tr -d ' ')
}
refused() {
    local mode
    for mode in "" --nightly-crash; do
        run "$mode" "$1"
        if [ "$code" = 2 ] && [ "$calls" = 0 ] && grep -q '^error: refusing database URL' "$tmp/err"; then
            echo "pass: ${mode:-stage}: refuses $1 before any call"
        else
            echo "FAIL: ${mode:-stage}: $1 (exit $code, $calls calls: $(head -2 "$tmp/err" | tr '\n' ' '))"; bad=1
        fi
    done
}
allowed() {
    local mode
    for mode in "" --nightly-crash; do
        run "$mode" "$1"
        # Past the guard, the first call is psql's (the fake fails it): the guard let it through.
        if [ "$calls" -gt 0 ] && head -1 "$tmp/calls" | grep -q '^psql ' && ! grep -q 'refusing' "$tmp/err"; then
            echo "pass: ${mode:-stage}: lets $1 past the guard"
        else
            echo "FAIL: ${mode:-stage}: $1 should pass the guard (exit $code, $calls calls)"; bad=1
        fi
    done
}

# P5-R2-1: the query's dbname overrides the path (reproduced with real writes on 445cf81).
refused "$base/voidforge_test?dbname=voidforge"
refused "$base/voidforge_test?sslmode=disable&dbname=voidforge"
# A slash in the query hides the real database (P5.3's R2-B4).
refused "$base/voidforge?application_name=/voidforge_test"
# The path is percent-decoded: %76 is v.
refused "$base/%76oidforge_test"
refused "$base/voidforge_test#x"
refused "$base/voidforge"
refused "$base/voidforge_test_lock"
refused "$base/"
allowed "$base/voidforge_test"
[ "$bad" = 0 ] && echo "ok: every database guard case passed"
exit "$bad"
