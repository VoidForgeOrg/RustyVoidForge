#!/usr/bin/env bash
# The committed dex client was generated from the vendored proto (P6.2, D-072): the sha256 that
# api.rs records must be the proto's. A proto bumped without running gen-dex-proto.sh fails here.
# Cheap (no codegen), so it runs in `just lint` and the CI lint job.
#
# Usage: .github/scripts/check-dex-proto.sh [<proto> <generated>]
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
proto=${1:-$repo/crates/voidforge-server/proto/dex/api.proto}
generated=${2:-$repo/crates/voidforge-server/src/dex/api.rs}

actual=$(sha256sum "$proto" | cut -d' ' -f1)
recorded=$(sed -n 's|^// proto-sha256: \([0-9a-f]\{64\}\)$|\1|p' "$generated")
if [[ -z "$recorded" ]]; then
    echo "error: $generated records no proto-sha256 line; regenerate with .github/scripts/gen-dex-proto.sh" >&2
    exit 1
fi
if [[ "$recorded" != "$actual" ]]; then
    echo "error: $proto has sha256 $actual, but $generated was generated from $recorded; run .github/scripts/gen-dex-proto.sh" >&2
    exit 1
fi
echo "dex proto: the generated client matches the vendored proto ($actual)"
