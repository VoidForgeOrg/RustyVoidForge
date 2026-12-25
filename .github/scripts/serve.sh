#!/usr/bin/env bash
# The local server (Technical Plan P3.4s; decision log D-050), run by `just serve` against the
# local stack's dev universe.
#
# Owner safety: the only database this script names is voidforge_dev. It never touches the owner's
# voidforge database. serve itself refuses a database without a universe (exit 3) before migrating
# anything, so run `just seed` first.
#
# The rules are the set rules/main/ (slice 72, D-088); RULES=v0 uses rules/v0/ and RULES=fast
# rules/v0-fast/. The universe must have been seeded with the same rules version. The token checks use the local dex (D-046's defaults).
#
# It exports to the stack's collector (localhost:4318) unless OTEL_EXPORTER_OTLP_ENDPOINT says
# otherwise; set it empty to keep telemetry local (P7.6e, D-085, as `just images-up`). With the stack
# down, serve's exports fail loudly and its exits stay bounded (D-078).
set -euo pipefail

db=voidforge_dev
case "${RULES:-main}" in
    main) rules=rules/main ;;
    v0) rules=rules/v0 ;;
    fast) rules=rules/v0-fast ;;
    *) echo "error: RULES is main, v0 or fast, not ${RULES}" >&2; exit 2 ;;
esac
[ "$db" = voidforge_dev ] || { echo "error: refusing database $db" >&2; exit 2; }
# The queries are checked against .sqlx/, never against this database (D-034). `cargo run` finds the
# binary wherever cargo builds it (CARGO_TARGET_DIR included), and on Unix it execs the binary in
# its own place, so after this exec Ctrl-C and SIGTERM reach serve itself, which stops with its
# final snapshot. (Compose runs the binary directly, never `just`: D-050.)
# Registration is open locally with the TEST-ONLY invite (P6.3, D-073); set
# VOIDFORGE_REGISTER_INVITE to use another; run serve yourself without it for a closed registration.
VOIDFORGE_REGISTER_INVITE="${VOIDFORGE_REGISTER_INVITE-test-only-invite-not-a-secret-0123456789ab}" \
OTEL_EXPORTER_OTLP_ENDPOINT="${OTEL_EXPORTER_OTLP_ENDPOINT-http://localhost:4318}" \
VOIDFORGE_DATABASE_URL="postgres://voidforge:voidforge-local-test-password@localhost:5432/$db" \
    SQLX_OFFLINE=true exec cargo run -q -p voidforge-server --locked -- serve --rules "$rules"
