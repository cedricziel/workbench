//! The version, commit, and build time this binary was built from.
//!
//! CI passes `GIT_SHA` and `BUILD_TIME` as build arguments; a local build has
//! neither and reports `unknown`.

use serde_json::{json, Value};
use workbench_core::Counts;

const UNKNOWN: &str = "unknown";
const SHORT_SHA: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: &'static str,
    pub commit: &'static str,
    pub built_at: &'static str,
}

const fn or_unknown(value: Option<&'static str>) -> &'static str {
    match value {
        Some(value) if !value.is_empty() => value,
        _ => UNKNOWN,
    }
}

impl BuildInfo {
    pub const CURRENT: BuildInfo = BuildInfo {
        version: env!("CARGO_PKG_VERSION"),
        commit: or_unknown(option_env!("GIT_SHA")),
        built_at: or_unknown(option_env!("BUILD_TIME")),
    };

    /// `<version>+<sha7>`, or the plain version when the commit is unknown.
    pub fn display_version(&self) -> String {
        if self.commit == UNKNOWN {
            return self.version.to_string();
        }
        let short = self.commit.get(..SHORT_SHA).unwrap_or(self.commit);
        format!("{}+{short}", self.version)
    }

    /// The validator for public JSON: it changes with every build.
    pub fn etag(&self) -> String {
        format!("\"{}\"", self.display_version())
    }

    /// The body of `GET /api/health` and `get_health`.
    pub fn health(&self, counts: Counts) -> Value {
        json!({
            "status": "ok",
            "projects": counts.projects,
            "attempts": counts.attempts,
            "version": self.version,
            "commit": self.commit,
            "built_at": self.built_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: BuildInfo = BuildInfo {
        version: "0.1.0",
        commit: "f08fb413779737ab42745fcd1fd2a5af85c2717b",
        built_at: "2026-12-03T19:41:10Z",
    };

    #[test]
    fn display_version_carries_the_short_commit() {
        assert_eq!(INFO.display_version(), "0.1.0+f08fb41");
    }

    #[test]
    fn display_version_is_plain_without_a_commit() {
        let local = BuildInfo {
            commit: UNKNOWN,
            ..INFO
        };
        assert_eq!(local.display_version(), "0.1.0");
        assert_eq!(local.etag(), "\"0.1.0\"");
    }

    #[test]
    fn etag_changes_when_the_commit_changes() {
        let other = BuildInfo {
            commit: "fedcba9876543210fedcba9876543210fedcba98",
            ..INFO
        };
        assert_eq!(INFO.etag(), "\"0.1.0+f08fb41\"");
        assert_ne!(INFO.etag(), other.etag());
    }

    #[test]
    fn empty_or_missing_values_are_unknown() {
        assert_eq!(or_unknown(None), UNKNOWN);
        assert_eq!(or_unknown(Some("")), UNKNOWN);
        assert_eq!(or_unknown(Some("abc")), "abc");
    }

    #[test]
    fn health_has_counts_and_identity() {
        let body = INFO.health(Counts {
            projects: 2,
            attempts: 3,
        });
        assert_eq!(
            body,
            json!({
                "status": "ok",
                "projects": 2,
                "attempts": 3,
                "version": "0.1.0",
                "commit": "f08fb413779737ab42745fcd1fd2a5af85c2717b",
                "built_at": "2026-12-03T19:41:10Z",
            })
        );
    }
}
