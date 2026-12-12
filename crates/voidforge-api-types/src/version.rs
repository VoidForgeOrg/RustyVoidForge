//! `GET /version`: which build is running (iteration 2, Decision 9, P7.1; decision log D-076).
//! The server and the web answer the same shape, each with its own identity.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A running binary's build identity. Nothing about the host, its paths or its environment beyond
/// the release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VersionView {
    /// The binary: `voidforge-server` or `voidforge-web`.
    pub service: String,
    /// The branch and CI build number, as `main.482`; `local` for a build outside CI.
    #[schema(max_length = 64)]
    pub build: String,
    /// The full 40-hex commit that was checked out and built (on a pull request, the merge
    /// commit CI built); `unknown` when the build had none. Equals the image's
    /// `org.opencontainers.image.revision` label.
    pub commit: String,
    /// `VOIDFORGE_RELEASE` at startup; `null` when it is unset or empty.
    #[schema(max_length = 64)]
    pub release: Option<String>,
}
