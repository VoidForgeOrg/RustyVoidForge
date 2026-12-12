# dex's gRPC API, vendored

`api.proto` is dex's `api/v2/api.proto` at tag **v2.46.0**, the dex the stack runs (`deploy/dex/Dockerfile`), byte for byte:

- Source: https://raw.githubusercontent.com/dexidp/dex/v2.46.0/api/v2/api.proto
- sha256: `24b7ae0368b57ba082b13c6b40521bbed9bae058bbe150c1b0163b0018c90b67`
- Licence: Apache-2.0, dex's (https://github.com/dexidp/dex/blob/v2.46.0/LICENSE). Copyright the dex authors.

The client generated from it is committed as `../../src/dex/api.rs` (decision log D-072). When dex is bumped:

1. Replace `api.proto` with the new tag's file and update the tag and sha256 above.
2. Run `.github/scripts/gen-dex-proto.sh` (no `protoc` needed: it runs protox in a temporary crate outside the workspace).
3. `just lint`: `check-dex-proto.sh` fails while `api.rs` records another proto's sha256. Then `just dex-test` against the new dex: the static-user message that maps to "taken" is pinned there.
