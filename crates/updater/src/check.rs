//! Deciding whether to offer an update.

use crate::artifact::{InstallTarget, parse_artifact_name};
use crate::config::ReleaseSource;
use crate::error::UpdaterResult;
use crate::github::{GhAsset, GhRelease, parse_releases};
use crate::http::HttpClient;
use crate::manifest::{MANIFEST_NAME, SIGNATURE_NAME};
use crate::version::{Channel, channel_allows, channel_of, parse_tag};
use hds_core::{NetworkPolicy, NetworkPurpose};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOffer {
    pub current_version: String,
    pub version: String,
    pub channel: Channel,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub release_url: String,
    pub artifact: GhAsset,
    pub manifest: GhAsset,
    pub signature: GhAsset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckOutcome {
    UpToDate {
        current_version: String,
        latest_seen: Option<String>,
    },
    Available(Box<UpdateOffer>),
    /// A newer release exists but has no artifact for this platform, or lacks
    /// the signed manifest; it is deliberately not offered.
    NoCompatibleArtifact {
        current_version: String,
        version: String,
        reason: String,
    },
    /// The newest eligible release was skipped by the user.
    Skipped {
        version: String,
    },
}

#[derive(Debug, Clone)]
pub struct CheckRequest<'a> {
    pub current_version: &'a str,
    pub channel: Channel,
    pub target: InstallTarget,
    pub skipped_versions: &'a [String],
}

/// Pure decision function over an already-fetched release list.
pub fn evaluate(releases: &[GhRelease], req: &CheckRequest<'_>) -> UpdaterResult<CheckOutcome> {
    let current = parse_tag(req.current_version)?;

    // Newest eligible release first.
    let mut candidates: Vec<(semver::Version, &GhRelease)> = releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| match parse_tag(&r.tag_name) {
            Ok(v) => Some((v, r)),
            Err(_) => {
                tracing::warn!(tag = %r.tag_name, "ignoring release with non-semver tag");
                None
            }
        })
        .filter(|(v, r)| channel_allows(req.channel, channel_of(v, r.prerelease)))
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));

    let latest_seen = candidates.first().map(|(v, _)| v.to_string());
    let Some((version, release)) = candidates.into_iter().find(|(v, _)| *v > current) else {
        return Ok(CheckOutcome::UpToDate {
            current_version: current.to_string(),
            latest_seen,
        });
    };

    let version_str = version.to_string();
    if req.skipped_versions.iter().any(|s| s == &version_str) {
        return Ok(CheckOutcome::Skipped {
            version: version_str,
        });
    }

    let find = |name: &str| release.assets.iter().find(|a| a.name == name).cloned();
    let artifact = release.assets.iter().find(|a| {
        parse_artifact_name(&a.name)
            .is_some_and(|n| req.target.matches(&n) && n.version == version_str)
    });
    let (Some(artifact), Some(manifest), Some(signature)) =
        (artifact.cloned(), find(MANIFEST_NAME), find(SIGNATURE_NAME))
    else {
        let reason = if artifact.is_none() {
            format!(
                "no {}-{} {:?} package in this release",
                req.target.os.token(),
                req.target.arch.token(),
                req.target.kind
            )
        } else {
            "release is missing its signed checksum manifest".to_string()
        };
        return Ok(CheckOutcome::NoCompatibleArtifact {
            current_version: current.to_string(),
            version: version_str,
            reason,
        });
    };

    Ok(CheckOutcome::Available(Box::new(UpdateOffer {
        current_version: current.to_string(),
        channel: channel_of(&version, release.prerelease),
        version: version_str,
        release_name: release
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| release.tag_name.clone()),
        release_notes: release.body.clone().unwrap_or_default(),
        published_at: release.published_at.clone(),
        release_url: release.html_url.clone(),
        artifact,
        manifest,
        signature,
    })))
}

/// Fetch releases from GitHub (subject to the network policy) and evaluate.
pub fn check_for_updates(
    http: &dyn HttpClient,
    source: &ReleaseSource,
    policy: &NetworkPolicy,
    req: &CheckRequest<'_>,
) -> UpdaterResult<CheckOutcome> {
    policy.check(NetworkPurpose::UpdateCheck)?;
    let url = source.releases_api()?;
    let body = http.get_bytes(&url, "application/vnd.github+json")?;
    let releases = parse_releases(&body)?;
    let mut outcome = evaluate(&releases, req)?;
    if let CheckOutcome::Available(offer) = &mut outcome {
        offer.release_url = source.release_link(&offer.release_url);
    }
    Ok(outcome)
}

/// Fetch the release list for the "release history" view.
pub fn fetch_release_history(
    http: &dyn HttpClient,
    source: &ReleaseSource,
    policy: &NetworkPolicy,
) -> UpdaterResult<Vec<GhRelease>> {
    policy.check(NetworkPurpose::UpdateCheck)?;
    let body = http.get_bytes(&source.releases_api()?, "application/vnd.github+json")?;
    let mut releases: Vec<GhRelease> = parse_releases(&body)?
        .into_iter()
        .filter(|r| !r.draft && parse_tag(&r.tag_name).is_ok())
        .map(|mut r| {
            r.html_url = source.release_link(&r.html_url);
            r
        })
        .collect();
    releases.sort_by(|a, b| {
        parse_tag(&b.tag_name)
            .ok()
            .cmp(&parse_tag(&a.tag_name).ok())
    });
    Ok(releases)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::artifact::{Arch, Os, PackageKind};

    pub fn asset(name: &str) -> GhAsset {
        GhAsset {
            name: name.into(),
            size: 100,
            browser_download_url: format!("https://github.com/acme/hds/releases/download/x/{name}"),
        }
    }

    pub fn release(tag: &str, pre: bool, assets: &[&str]) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            name: Some(format!("Release {tag}")),
            body: Some("- Improved things".into()),
            draft: false,
            prerelease: pre,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            html_url: format!("https://github.com/acme/hds/releases/tag/{tag}"),
            assets: assets.iter().map(|a| asset(a)).collect(),
        }
    }

    pub fn linux_appimage() -> InstallTarget {
        InstallTarget {
            os: Os::Linux,
            arch: Arch::X64,
            kind: PackageKind::AppImage,
        }
    }

    fn req<'a>(current: &'a str, channel: Channel, skipped: &'a [String]) -> CheckRequest<'a> {
        CheckRequest {
            current_version: current,
            channel,
            target: linux_appimage(),
            skipped_versions: skipped,
        }
    }

    fn full(v: &str) -> Vec<String> {
        vec![
            format!("handu-data-studio-{v}-linux-x64.AppImage"),
            format!("handu-data-studio-{v}-windows-x64-setup.exe"),
            "SHA256SUMS".into(),
            "SHA256SUMS.sig".into(),
        ]
    }

    fn rel(tag: &str, pre: bool, v: &str) -> GhRelease {
        let names = full(v);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        release(tag, pre, &refs)
    }

    #[test]
    fn no_update_when_current_is_latest() {
        let rs = vec![rel("v1.0.0", false, "1.0.0"), rel("v0.9.0", false, "0.9.0")];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval"),
            CheckOutcome::UpToDate { .. }
        ));
    }

    #[test]
    fn offers_newest_compatible_stable() {
        let rs = vec![
            rel("v1.1.0", false, "1.1.0"),
            rel("v1.10.0", false, "1.10.0"),
            rel("v1.2.0", false, "1.2.0"),
        ];
        match evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval") {
            CheckOutcome::Available(o) => {
                assert_eq!(o.version, "1.10.0");
                assert_eq!(
                    o.artifact.name,
                    "handu-data-studio-1.10.0-linux-x64.AppImage"
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn prereleases_only_on_prerelease_channel() {
        let rs = vec![
            rel("v2.0.0-rc.1", true, "2.0.0-rc.1"),
            rel("v1.0.0", false, "1.0.0"),
        ];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval"),
            CheckOutcome::UpToDate { .. }
        ));
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Prerelease, &[])).expect("eval"),
            CheckOutcome::Available(_)
        ));
    }

    #[test]
    fn drafts_and_bad_tags_ignored() {
        let mut d = rel("v3.0.0", false, "3.0.0");
        d.draft = true;
        let rs = vec![
            d,
            release("nightly", false, &[]),
            rel("v1.0.0", false, "1.0.0"),
        ];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval"),
            CheckOutcome::UpToDate { .. }
        ));
    }

    #[test]
    fn missing_platform_artifact_is_not_offered() {
        let rs = vec![release(
            "v1.1.0",
            false,
            &[
                "handu-data-studio-1.1.0-macos-arm64.dmg",
                "SHA256SUMS",
                "SHA256SUMS.sig",
            ],
        )];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval"),
            CheckOutcome::NoCompatibleArtifact { .. }
        ));
    }

    #[test]
    fn unsigned_release_is_not_offered() {
        let rs = vec![release(
            "v1.1.0",
            false,
            &["handu-data-studio-1.1.0-linux-x64.AppImage"],
        )];
        match evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval") {
            CheckOutcome::NoCompatibleArtifact { reason, .. } => assert!(reason.contains("signed")),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn artifact_version_must_match_tag() {
        // Asset from another version attached by mistake must not be offered.
        let rs = vec![release(
            "v1.1.0",
            false,
            &[
                "handu-data-studio-1.0.5-linux-x64.AppImage",
                "SHA256SUMS",
                "SHA256SUMS.sig",
            ],
        )];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &[])).expect("eval"),
            CheckOutcome::NoCompatibleArtifact { .. }
        ));
    }

    #[test]
    fn skipped_version_is_reported() {
        let rs = vec![rel("v1.1.0", false, "1.1.0")];
        let skipped = vec!["1.1.0".to_string()];
        assert!(matches!(
            evaluate(&rs, &req("1.0.0", Channel::Stable, &skipped)).expect("eval"),
            CheckOutcome::Skipped { .. }
        ));
    }

    #[test]
    fn invalid_current_version_is_an_error() {
        assert!(evaluate(&[], &req("dev", Channel::Stable, &[])).is_err());
    }

    struct FakeHttp(Vec<u8>);
    impl HttpClient for FakeHttp {
        fn get_bytes(&self, _: &str, _: &str) -> UpdaterResult<Vec<u8>> {
            Ok(self.0.clone())
        }
        fn download(
            &self,
            _: &str,
            _: &mut dyn std::io::Write,
            _: &mut dyn FnMut(u64, Option<u64>) -> bool,
        ) -> UpdaterResult<u64> {
            unreachable!()
        }
    }

    fn source() -> ReleaseSource {
        ReleaseSource {
            owner: "acme".into(),
            repository: "hds".into(),
            api_base: crate::config::DEFAULT_API_BASE.into(),
            verifying_key: None,
        }
    }

    #[test]
    fn offline_mode_prevents_any_request() {
        struct Panics;
        impl HttpClient for Panics {
            fn get_bytes(&self, _: &str, _: &str) -> UpdaterResult<Vec<u8>> {
                panic!("network must not be used in offline mode")
            }
            fn download(
                &self,
                _: &str,
                _: &mut dyn std::io::Write,
                _: &mut dyn FnMut(u64, Option<u64>) -> bool,
            ) -> UpdaterResult<u64> {
                panic!("network must not be used in offline mode")
            }
        }
        let policy = NetworkPolicy::new(hds_core::network::NetworkSettings {
            offline_mode: true,
            ..Default::default()
        });
        let r = check_for_updates(
            &Panics,
            &source(),
            &policy,
            &req("1.0.0", Channel::Stable, &[]),
        );
        assert!(matches!(r, Err(crate::UpdaterError::Network(_))));
    }

    #[test]
    fn end_to_end_with_fake_http() {
        let json = serde_json::to_vec(&vec![rel("v1.1.0", false, "1.1.0")]).expect("json");
        let out = check_for_updates(
            &FakeHttp(json),
            &source(),
            &NetworkPolicy::default(),
            &req("1.0.0", Channel::Stable, &[]),
        )
        .expect("check");
        assert!(matches!(out, CheckOutcome::Available(_)));
        let malformed = check_for_updates(
            &FakeHttp(b"{oops".to_vec()),
            &source(),
            &NetworkPolicy::default(),
            &req("1.0.0", Channel::Stable, &[]),
        );
        assert!(malformed.is_err());
    }
}
