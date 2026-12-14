//! Semantic version handling. Never compare version strings lexically.

use crate::error::{UpdaterError, UpdaterResult};
use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Prerelease,
}

/// Parse a release tag such as `v1.2.3` or `1.2.3-beta.1`.
pub fn parse_tag(tag: &str) -> UpdaterResult<Version> {
    let t = tag.trim();
    let t = t
        .strip_prefix('v')
        .or_else(|| t.strip_prefix('V'))
        .unwrap_or(t);
    Version::parse(t).map_err(|_| UpdaterError::InvalidVersion(tag.to_string()))
}

/// The release channel a version belongs to. A version with a pre-release
/// component, or a release flagged as pre-release on GitHub, is a pre-release.
pub fn channel_of(v: &Version, github_prerelease_flag: bool) -> Channel {
    if github_prerelease_flag || !v.pre.is_empty() {
        Channel::Prerelease
    } else {
        Channel::Stable
    }
}

/// Whether a release on `release_channel` should be offered to a user who
/// follows `subscribed`.
pub fn channel_allows(subscribed: Channel, release_channel: Channel) -> bool {
    match subscribed {
        Channel::Prerelease => true,
        Channel::Stable => release_channel == Channel::Stable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_not_lexical_ordering() {
        assert!(parse_tag("v1.10.0").expect("a") > parse_tag("v1.9.0").expect("b"));
        assert!(parse_tag("2.0.0").expect("a") > parse_tag("v1.99.99").expect("b"));
        assert!(parse_tag("1.1.0").expect("a") > parse_tag("1.1.0-rc.1").expect("b"));
        assert!(parse_tag("1.1.0-rc.2").expect("a") > parse_tag("1.1.0-rc.1").expect("b"));
    }

    #[test]
    fn invalid_tags_are_rejected() {
        for t in ["", "latest", "v1", "1.2", "v1.2.3.4", "nightly-2026"] {
            assert!(parse_tag(t).is_err(), "{t} should be rejected");
        }
    }

    #[test]
    fn channels() {
        let rc = parse_tag("1.0.0-rc.1").expect("rc");
        let stable = parse_tag("1.0.0").expect("stable");
        assert_eq!(channel_of(&rc, false), Channel::Prerelease);
        assert_eq!(channel_of(&stable, true), Channel::Prerelease);
        assert_eq!(channel_of(&stable, false), Channel::Stable);
        assert!(!channel_allows(Channel::Stable, Channel::Prerelease));
        assert!(channel_allows(Channel::Prerelease, Channel::Stable));
    }
}
