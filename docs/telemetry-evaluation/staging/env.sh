# Sourced by every P7.2 staging recipe. A scratch stack of its own: compose project qa-p72
# (deploy/compose.yaml plus compose.qa-p72.override.yaml beside this file, which tags dex qa-p72-dex:ci
# and builds it with DEX_CONFIG=config.ci.yaml), never the owner's `voidforge` project.
# Databases are qa_p72_* only. Binaries come from a release build of the pinned SHA.
export P72_SHA=c618ca0
export P72_PROJECT=qa-p72
export P72_COMPOSE="docker compose -f deploy/compose.yaml -f docs/telemetry-evaluation/staging/compose.qa-p72.override.yaml -p qa-p72"
export P72_BIN="${P72_BIN:-$HOME/.cache/dev-qa-p72-target/release}"
export P72_LOGS="${P72_LOGS:?set P72_LOGS to the evidence directory of this run}"
export P72_URL_BASE="${P72_URL_BASE:-postgres://voidforge:voidforge-local-test-password@localhost:5432}"
export P72_ISSUER=http://localhost:5556/dex
export P72_API_PORT=18181
export OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318
export VOIDFORGE_RELEASE=p72-eval
# A distinctive test-only invite, so every capture can be grepped for it before it's published.
export P72_INVITE=p72-eval-test-only-invite-not-a-secret-000
p72_psql() { docker exec -i "${P72_PG_CONTAINER:-qa-p72-postgres-1}" psql -U voidforge -X -q -v ON_ERROR_STOP=1 -At "$@"; }
p72_db_guard() { case "$1" in qa_p72_*) ;; *) echo "refusing database $1" >&2; return 2 ;; esac; }
# The Postgres that serve reaches by URL must be the scratch container that psql execs into: a
# direct URL port must be the one that container publishes (15432, the delay proxy, is exempt).
p72_pg_guard() {
    local c="${P72_PG_CONTAINER:-qa-p72-postgres-1}" port="${P72_URL_BASE##*:}"
    [ "$port" = 15432 ] && return 0
    docker port "$c" 5432 2> /dev/null | grep -qx "127.0.0.1:$port" \
        || { echo "refusing: $P72_URL_BASE is not $c's published port" >&2; return 2; }
}
p72_now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
mkdir -p "$P72_LOGS"
