//! GitHub Releases API data model (`GET /repos/{owner}/{repo}/releases`).
//! Only the fields the updater needs are deserialised; everything else is
//! ignored so API additions cannot break parsing.

use crate::error::{UpdaterError, UpdaterResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub published_at: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

/// Parse the releases list. Individual malformed entries are skipped (and
/// logged) rather than failing the whole check; a non-array payload fails.
pub fn parse_releases(json: &[u8]) -> UpdaterResult<Vec<GhRelease>> {
    let raw: Vec<serde_json::Value> = serde_json::from_slice(json)
        .map_err(|e| UpdaterError::MalformedRelease(format!("expected a JSON array: {e}")))?;
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        match serde_json::from_value::<GhRelease>(v) {
            Ok(r) => out.push(r),
            Err(e) => tracing::warn!(error = %e, "skipping malformed release entry"),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_skips_bad_entries() {
        let json = br#"[
            {"tag_name":"v1.1.0","html_url":"https://github.com/a/b/releases/tag/v1.1.0",
             "prerelease":false,"draft":false,"body":"notes","published_at":"2026-01-01T00:00:00Z",
             "assets":[{"name":"SHA256SUMS","size":10,"browser_download_url":"https://github.com/a/b/releases/download/v1.1.0/SHA256SUMS","extra":1}],
             "unknown_field": {"nested": true}},
            {"no_tag": true},
            {"tag_name":"v1.0.0","html_url":"https://x"}
        ]"#;
        let r = parse_releases(json).expect("parse");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].assets.len(), 1);
        assert!(r[1].assets.is_empty());
    }

    #[test]
    fn non_array_is_malformed() {
        assert!(parse_releases(br#"{"message":"Not Found"}"#).is_err());
        assert!(parse_releases(b"<html>").is_err());
    }
}
