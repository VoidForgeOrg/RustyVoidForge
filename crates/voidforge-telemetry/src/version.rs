//! Which build is running (Technical Plan iteration 2, Decision 9; decision log D-076).
//!
//! The build and the commit are fixed when the binary is compiled (`build.rs`); the release is
//! read from [`RELEASE_VAR`] at startup. Every binary that starts telemetry carries the same
//! [`Version`]: on its OTLP resource, on `/version` (the server and the web), and in `--version`.

use std::fmt;

/// The optional runtime release name, for the deployment plan. Unset or empty means none.
pub const RELEASE_VAR: &str = "VOIDFORGE_RELEASE";

/// The longest release name accepted.
pub const MAX_RELEASE_LEN: usize = 64;

/// The compile-time identity: `<branch>.<run>` (or `local`) and the full commit (or `unknown`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildInfo {
    /// The branch and CI build number, as `main.482`; `local` outside CI.
    pub build: &'static str,
    /// The full 40-hex commit that was checked out and built; `unknown` without one.
    pub commit: &'static str,
}

/// This binary's build identity.
pub const BUILD: BuildInfo = BuildInfo {
    build: env!("VOIDFORGE_BUILD_ID"),
    commit: env!("VOIDFORGE_BUILD_COMMIT"),
};

/// [`BUILD`] as `main.482 at a1b2c3d`, a constant for clap's `--version`.
pub const BUILD_DISPLAY: &str = env!("VOIDFORGE_BUILD_DISPLAY");

impl BuildInfo {
    /// The commit's 7-character form, for display; `unknown` as it is.
    #[must_use]
    pub fn short_commit(&self) -> &'static str {
        self.commit.get(..7).unwrap_or(self.commit)
    }
}

impl fmt::Display for BuildInfo {
    /// `main.482 at a1b2c3d` (Decision 9's form).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.build, self.short_commit())
    }
}

/// `VOIDFORGE_RELEASE` was set to something a release can't be.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{RELEASE_VAR} must be at most {MAX_RELEASE_LEN} bytes of letters, digits, '.', '_', '+' or '-' (unset or empty means no release)"
)]
pub struct InvalidRelease;

/// A running binary's identity: its service, its build, and the release it runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The binary, as its OpenTelemetry `service.name`.
    pub service: &'static str,
    /// The compile-time build and commit.
    pub build: BuildInfo,
    /// The runtime release, when one is set.
    pub release: Option<String>,
}

impl Version {
    /// `service`'s identity with the release read from [`RELEASE_VAR`].
    ///
    /// # Errors
    /// [`InvalidRelease`] when the variable holds something a release can't be.
    pub fn from_env(service: &'static str) -> Result<Self, InvalidRelease> {
        Self::with_release(service, BUILD, std::env::var(RELEASE_VAR).ok().as_deref())
    }

    /// `service`'s identity with `build` and the release as the variable's value (`None` when
    /// unset). Empty, or only spaces, means no release.
    ///
    /// # Errors
    /// [`InvalidRelease`] for anything else that isn't a release name.
    pub fn with_release(
        service: &'static str,
        build: BuildInfo,
        release: Option<&str>,
    ) -> Result<Self, InvalidRelease> {
        let release = match release.map(str::trim) {
            None | Some("") => None,
            Some(r)
                if r.len() <= MAX_RELEASE_LEN
                    && r.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-')
                    }) =>
            {
                Some(r.to_owned())
            }
            Some(_) => return Err(InvalidRelease),
        };
        Ok(Self {
            service,
            build,
            release,
        })
    }

    /// OpenTelemetry's `service.version`: the release when set, else the build.
    #[must_use]
    pub fn service_version(&self) -> &str {
        self.release.as_deref().unwrap_or(self.build.build)
    }
}

impl fmt::Display for Version {
    /// `main.482 at a1b2c3d`, with ` (release 2027.01)` when a release is set.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.build)?;
        if let Some(release) = &self.release {
            write!(f, " (release {release})")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: BuildInfo = BuildInfo {
        build: "main.482",
        commit: "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
    };

    #[test]
    fn the_display_is_build_at_short_commit() {
        assert_eq!(B.to_string(), "main.482 at a1b2c3d");
        let unknown = BuildInfo {
            build: "local",
            commit: "unknown",
        };
        assert_eq!(unknown.to_string(), "local at unknown");
    }

    #[test]
    fn service_version_is_the_release_when_set_else_the_build() {
        let unset = Version::with_release("s", B, None).unwrap();
        assert_eq!(
            (unset.release.as_deref(), unset.service_version()),
            (None, "main.482")
        );
        let set = Version::with_release("s", B, Some("2027.01-alpha")).unwrap();
        assert_eq!(set.service_version(), "2027.01-alpha");
        assert_eq!(
            set.to_string(),
            "main.482 at a1b2c3d (release 2027.01-alpha)"
        );
        for empty in ["", "   "] {
            let v = Version::with_release("s", B, Some(empty)).unwrap();
            assert_eq!(
                (v.release.as_deref(), v.service_version()),
                (None, "main.482"),
                "{empty:?}"
            );
        }
    }

    #[test]
    fn an_invalid_release_is_refused() {
        for bad in [
            "has space",
            "slash/no",
            "a".repeat(65).as_str(),
            "naïve",
            "x\ny",
        ] {
            assert_eq!(
                Version::with_release("s", B, Some(bad)),
                Err(InvalidRelease),
                "{bad:?}"
            );
        }
        assert!(Version::with_release("s", B, Some(&"a".repeat(64))).is_ok());
        assert!(Version::with_release("s", B, Some("1.2.3+build_4")).is_ok());
    }

    #[test]
    fn the_display_constant_is_the_build_s_display() {
        assert_eq!(BUILD_DISPLAY, BUILD.to_string());
    }

    #[test]
    fn the_compiled_build_is_well_formed() {
        assert!(!BUILD.build.is_empty() && BUILD.build.len() <= 64);
        assert!(
            BUILD.commit == "unknown"
                || (BUILD.commit.len() == 40
                    && BUILD.commit.bytes().all(|b| b.is_ascii_hexdigit())),
            "{}",
            BUILD.commit
        );
    }
}
