#!/usr/bin/env bash
# Regression cases for check-dex-proto.sh (P6.2, D-072): the real pair passes; a changed proto,
# a changed recorded hash and a missing header each fail.
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
check="$repo/.github/scripts/check-dex-proto.sh"
proto="$repo/crates/voidforge-server/proto/dex/api.proto"
generated="$repo/crates/voidforge-server/src/dex/api.rs"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

expect() {
    local want=$1 name=$2
    shift 2
    if "$check" "$@" >/dev/null 2>&1; then got=pass; else got=fail; fi
    if [[ "$got" != "$want" ]]; then
        echo "FAIL: $name: expected $want, got $got" >&2
        exit 1
    fi
    echo "ok: $name ($want)"
}

expect pass "the committed pair" "$proto" "$generated"

cp "$proto" "$work/api.proto"
echo "// one more line" >> "$work/api.proto"
expect fail "a proto changed without regenerating" "$work/api.proto" "$generated"

sed 's|^// proto-sha256: .*|// proto-sha256: '"$(printf '0%.0s' {1..64})"'|' "$generated" > "$work/hash.rs"
expect fail "a different recorded hash" "$proto" "$work/hash.rs"

grep -v '^// proto-sha256:' "$generated" > "$work/none.rs"
expect fail "no recorded hash" "$proto" "$work/none.rs"
