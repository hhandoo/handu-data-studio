//! Centralised release source configuration.
//!
//! The official repository is injected at build time through environment
//! variables, so forks and the official build never need code changes:
//!
//! | Variable                  | Meaning                                   |
//! |---------------------------|-------------------------------------------|
//! | `HDS_GITHUB_OWNER`        | GitHub owner (user or organisation)       |
//! | `HDS_GITHUB_REPOSITORY`   | Repository name                           |
//! | `HDS_GITHUB_API_BASE`     | API base, default `https://api.github.com`|
//! | `HDS_UPDATE_PUBLIC_KEY`   | Base64 Ed25519 verifying key (32 bytes)   |
//!
//! When unset, the placeholders `GITHUB_OWNER` / `GITHUB_REPOSITORY` remain and
//! the updater reports [`UpdaterError::NotConfigured`](crate::UpdaterError)
//! instead of contacting anything.

use crate::error::{UpdaterError, UpdaterResult};
use base64::Engine;

pub const PLACEHOLDER_OWNER: &str = "GITHUB_OWNER";
pub const PLACEHOLDER_REPOSITORY: &str = "GITHUB_REPOSITORY";
pub const DEFAULT_API_BASE: &str = "https://api.github.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSource {
    pub owner: String,
    pub repository: String,
    pub api_base: String,
    /// Raw verifying key bytes, if the build embedded one.
    pub verifying_key: Option<[u8; 32]>,
}

impl ReleaseSource {
    /// Configuration compiled into this build.
    pub fn from_build() -> Self {
        let key = option_env!("HDS_UPDATE_PUBLIC_KEY").and_then(decode_key);
        Self {
            owner: option_env!("HDS_GITHUB_OWNER")
                .unwrap_or(PLACEHOLDER_OWNER)
                .to_string(),
            repository: option_env!("HDS_GITHUB_REPOSITORY")
                .unwrap_or(PLACEHOLDER_REPOSITORY)
                .to_string(),
            api_base: option_env!("HDS_GITHUB_API_BASE")
                .unwrap_or(DEFAULT_API_BASE)
                .trim_end_matches('/')
                .to_string(),
            verifying_key: key,
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.owner.is_empty()
            && !self.repository.is_empty()
            && self.owner != PLACEHOLDER_OWNER
            && self.repository != PLACEHOLDER_REPOSITORY
    }

    fn require_configured(&self) -> UpdaterResult<()> {
        if self.is_configured() {
            Ok(())
        } else {
            Err(UpdaterError::NotConfigured)
        }
    }

    /// `GITHUB_RELEASES_API`: list endpoint for releases.
    pub fn releases_api(&self) -> UpdaterResult<String> {
        self.require_configured()?;
        Ok(format!(
            "{}/repos/{}/{}/releases?per_page=30",
            self.api_base, self.owner, self.repository
        ))
    }

    /// `GITHUB_RELEASES_PAGE`: human-facing releases page.
    pub fn releases_page(&self) -> UpdaterResult<String> {
        self.require_configured()?;
        Ok(format!(
            "https://github.com/{}/{}/releases",
            self.owner, self.repository
        ))
    }

    /// A link from the release list that the app may open in the browser:
    /// a page of this repository on github.com, over HTTPS, with no
    /// characters that could change where it goes. Anything else (the list
    /// comes from the network) is replaced with the releases page.
    pub fn release_link(&self, url: &str) -> String {
        let prefix = format!("https://github.com/{}/{}/", self.owner, self.repository);
        let safe = url.starts_with(&prefix)
            && url.len() <= 2048
            && !url.contains("..")
            && url
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~/%+:#?=&".contains(c));
        if self.is_configured() && safe {
            url.to_string()
        } else {
            self.releases_page().unwrap_or_default()
        }
    }

    /// Download URLs must point at GitHub release asset hosts over HTTPS.
    pub fn is_trusted_download_url(&self, url: &str) -> bool {
        let prefix = format!(
            "https://github.com/{}/{}/releases/download/",
            self.owner, self.repository
        );
        url.starts_with(&prefix)
            || url.starts_with("https://objects.githubusercontent.com/")
            || url.starts_with("https://release-assets.githubusercontent.com/")
            || (self.api_base != DEFAULT_API_BASE && url.starts_with(&self.api_base))
    }
}

pub fn decode_key(b64: &str) -> Option<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_links_stay_on_this_repository() {
        let s = ReleaseSource {
            owner: "acme".into(),
            repository: "studio".into(),
            api_base: DEFAULT_API_BASE.into(),
            verifying_key: None,
        };
        let page = "https://github.com/acme/studio/releases";
        let ok = "https://github.com/acme/studio/releases/tag/v1.2.3";
        assert_eq!(s.release_link(ok), ok);
        for bad in [
            "https://github.com/acme/studio-evil/releases",
            "https://github.com/acme/studio/../../evil/x",
            "http://github.com/acme/studio/releases/tag/v1",
            "https://github.com.evil.example/acme/studio/",
            "https://github.com/acme/studio/a\\b",
            "https://github.com/acme/studio/\u{202e}gpj.exe",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert_eq!(s.release_link(bad), page, "{bad}");
        }
        let unset = ReleaseSource {
            owner: PLACEHOLDER_OWNER.into(),
            ..s
        };
        assert_eq!(unset.release_link(ok), "");
    }

    #[test]
    fn placeholders_mean_not_configured() {
        let s = ReleaseSource {
            owner: PLACEHOLDER_OWNER.into(),
            repository: PLACEHOLDER_REPOSITORY.into(),
            api_base: DEFAULT_API_BASE.into(),
            verifying_key: None,
        };
        assert!(!s.is_configured());
        assert!(matches!(s.releases_api(), Err(UpdaterError::NotConfigured)));
    }

    #[test]
    fn configured_urls() {
        let s = ReleaseSource {
            owner: "acme".into(),
            repository: "hds".into(),
            api_base: DEFAULT_API_BASE.into(),
            verifying_key: None,
        };
        assert_eq!(
            s.releases_api().expect("api"),
            "https://api.github.com/repos/acme/hds/releases?per_page=30"
        );
        assert!(s.is_trusted_download_url(
            "https://github.com/acme/hds/releases/download/v1.0.0/x.AppImage"
        ));
        assert!(!s.is_trusted_download_url("http://github.com/acme/hds/releases/download/v1/x"));
        assert!(!s.is_trusted_download_url("https://evil.example/acme/hds"));
    }

    #[test]
    fn key_decoding() {
        assert!(decode_key("not base64!").is_none());
        assert!(decode_key("AAAA").is_none());
        let k = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        assert_eq!(decode_key(&k), Some([7u8; 32]));
    }
}
