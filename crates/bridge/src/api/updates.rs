//! Update checks, downloads and installer handoff.

use crate::frb_generated::StreamSink;
use crate::state::{self, PREF_UPDATES, STATE_LAST_CHECK};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use hds_updater::artifact::{InstallTarget, PackageKind};
use hds_updater::check::{
    check_for_updates, fetch_release_history, CheckOutcome, CheckRequest, UpdateOffer,
};
use hds_updater::config::ReleaseSource;
use hds_updater::download::download_and_verify;
use hds_updater::http::UreqClient;
use hds_updater::install::{self, InstallAction};
use hds_updater::schedule::UpdatePreferences;
use hds_updater::version::Channel;
use hds_updater::UpdaterError;
use std::sync::atomic::Ordering;

const STATE_OFFER: &str = "last_offer";

pub enum UpdateState {
    UpToDate,
    Available,
    NoCompatibleArtifact,
    Skipped,
    NotConfigured,
    Disabled,
    Unavailable,
}

pub struct UpdateStatus {
    pub state: UpdateState,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub artifact_name: Option<String>,
    pub artifact_size: Option<i64>,
    pub prerelease: bool,
    /// Explanation for every non-Available state.
    pub message: String,
    /// False when "Remind me later" is active (UI should stay quiet).
    pub should_notify: bool,
}

pub struct UpdatePreferencesDto {
    pub check_on_startup: bool,
    pub prerelease_channel: bool,
    pub frequency_hours: u32,
    pub skipped_versions: Vec<String>,
    pub remind_after: Option<String>,
    pub last_check_at: Option<String>,
}

pub struct UpdateSourceInfo {
    pub configured: bool,
    pub owner: String,
    pub repository: String,
    pub releases_page: Option<String>,
    pub can_verify_downloads: bool,
    pub install_target: Option<String>,
}

pub struct DownloadProgress {
    pub downloaded: i64,
    pub total: Option<i64>,
    pub done: bool,
    pub error: Option<String>,
    pub install_summary: Option<String>,
    pub requires_exit: bool,
    pub manual_command: Option<String>,
    pub platform_installer_path: Option<String>,
}

pub struct ReleaseHistoryEntry {
    pub version: String,
    pub name: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub url: String,
    pub prerelease: bool,
}

fn prefs() -> Result<UpdatePreferences> {
    Ok(state::get()?
        .store
        .lock()
        .get_pref(PREF_UPDATES)?
        .unwrap_or_default())
}

fn save_prefs(p: &UpdatePreferences) -> Result<()> {
    state::get()?.store.lock().set_pref(PREF_UPDATES, p)?;
    Ok(())
}

fn last_check() -> Result<Option<DateTime<Utc>>> {
    Ok(state::get()?
        .store
        .lock()
        .get_update_state(STATE_LAST_CHECK)?)
}

pub fn get_update_preferences() -> Result<UpdatePreferencesDto> {
    let p = prefs()?;
    Ok(UpdatePreferencesDto {
        check_on_startup: p.check_on_startup,
        prerelease_channel: p.channel == Channel::Prerelease,
        frequency_hours: p.frequency_hours,
        skipped_versions: p.skipped_versions,
        remind_after: p.remind_after.map(|t| t.to_rfc3339()),
        last_check_at: last_check()?.map(|t| t.to_rfc3339()),
    })
}

pub fn set_update_preferences(
    check_on_startup: bool,
    prerelease_channel: bool,
    frequency_hours: u32,
) -> Result<()> {
    let mut p = prefs()?;
    p.check_on_startup = check_on_startup;
    p.channel = if prerelease_channel {
        Channel::Prerelease
    } else {
        Channel::Stable
    };
    p.frequency_hours = frequency_hours.clamp(1, 24 * 30);
    save_prefs(&p)
}

pub fn clear_skipped_versions() -> Result<()> {
    let mut p = prefs()?;
    p.skipped_versions.clear();
    save_prefs(&p)
}

#[flutter_rust_bridge::frb(sync)]
pub fn update_source_info() -> UpdateSourceInfo {
    let s = ReleaseSource::from_build();
    UpdateSourceInfo {
        configured: s.is_configured(),
        releases_page: s.releases_page().ok(),
        owner: s.owner,
        repository: s.repository,
        can_verify_downloads: s.verifying_key.is_some(),
        install_target: InstallTarget::detect()
            .map(|t| format!("{}-{} {:?}", t.os.token(), t.arch.token(), t.kind)),
    }
}

fn status(state: UpdateState, message: impl Into<String>) -> UpdateStatus {
    UpdateStatus {
        state,
        current_version: hds_core::APP_VERSION.into(),
        latest_version: None,
        release_name: None,
        release_notes: None,
        published_at: None,
        release_url: None,
        artifact_name: None,
        artifact_size: None,
        prerelease: false,
        message: message.into(),
        should_notify: false,
    }
}

/// The target this build can install an update on, or what to tell the user
/// on a platform where it cannot.
fn in_app_update_target(target: Option<InstallTarget>) -> Result<InstallTarget, Box<UpdateStatus>> {
    match target {
        None => Err(Box::new(status(
            UpdateState::NotConfigured,
            "Updates for this platform are delivered by the platform's app store.",
        ))),
        // The APK handoff to Android's package installer is not implemented, so
        // an offer could be downloaded but never installed.
        Some(t) if t.kind == PackageKind::Apk => Err(Box::new(status(
            UpdateState::NotConfigured,
            "In-app updates are not available on Android yet. Download new versions from the releases page.",
        ))),
        Some(t) => Ok(t),
    }
}

/// Check GitHub Releases. `manual` bypasses the schedule (but never offline
/// mode). Automatic checks that are not due return `Disabled` quietly.
pub fn check_updates(manual: bool) -> Result<UpdateStatus> {
    let st = state::get()?;
    let source = ReleaseSource::from_build();
    if !source.is_configured() {
        return Ok(status(
            UpdateState::NotConfigured,
            "This build has no update source configured.",
        ));
    }
    let target = match in_app_update_target(InstallTarget::detect()) {
        Ok(t) => t,
        Err(not_here) => return Ok(*not_here),
    };
    let p = prefs()?;
    let now = Utc::now();
    if !manual && !p.automatic_check_due(now, last_check()?) {
        return Ok(status(UpdateState::Disabled, "Automatic check not due."));
    }
    let req = CheckRequest {
        current_version: hds_core::APP_VERSION,
        channel: p.channel,
        target,
        skipped_versions: &p.skipped_versions,
    };
    let outcome = check_for_updates(&UreqClient::new(), &source, &st.policy, &req);
    {
        let store = st.store.lock();
        if outcome.is_ok() {
            store.set_update_state(STATE_LAST_CHECK, &now)?;
        }
        let (event, detail) = match &outcome {
            Ok(CheckOutcome::Available(o)) => ("available", Some(o.version.clone())),
            Ok(_) => ("checked", None),
            Err(e) => ("check_failed", Some(e.to_string())),
        };
        store.record_update_event(event, detail.as_deref(), None)?;
    }
    Ok(match outcome {
        Ok(CheckOutcome::UpToDate { latest_seen, .. }) => {
            let mut s = status(UpdateState::UpToDate, "You are running the latest version.");
            s.latest_version = latest_seen;
            s
        }
        Ok(CheckOutcome::Skipped { version }) => {
            let mut s = status(
                UpdateState::Skipped,
                format!("Version {version} was skipped."),
            );
            s.latest_version = Some(version);
            s
        }
        Ok(CheckOutcome::NoCompatibleArtifact {
            version, reason, ..
        }) => {
            let mut s = status(
                UpdateState::NoCompatibleArtifact,
                format!("Version {version} is available but cannot be installed here: {reason}."),
            );
            s.latest_version = Some(version);
            s
        }
        Ok(CheckOutcome::Available(offer)) => {
            st.store.lock().set_update_state(STATE_OFFER, &*offer)?;
            UpdateStatus {
                state: UpdateState::Available,
                current_version: offer.current_version.clone(),
                latest_version: Some(offer.version.clone()),
                release_name: Some(offer.release_name.clone()),
                release_notes: Some(offer.release_notes.clone()),
                published_at: offer.published_at.clone(),
                release_url: Some(offer.release_url.clone()),
                artifact_name: Some(offer.artifact.name.clone()),
                artifact_size: Some(offer.artifact.size as i64),
                prerelease: offer.channel == Channel::Prerelease,
                message: String::new(),
                should_notify: manual || p.may_notify(now),
            }
        }
        Err(UpdaterError::Network(e)) => status(UpdateState::Disabled, e.to_string()),
        Err(e) => status(UpdateState::Unavailable, e.to_string()),
    })
}

pub fn skip_update_version(version: String) -> Result<()> {
    let mut p = prefs()?;
    p.skip_version(&version);
    save_prefs(&p)?;
    state::get()?
        .store
        .lock()
        .record_update_event("skipped", Some(&version), None)?;
    Ok(())
}

pub fn remind_update_later(hours: u32) -> Result<()> {
    let mut p = prefs()?;
    p.remind_later(Utc::now(), hours.clamp(1, 24 * 30));
    save_prefs(&p)
}

/// Download and verify the last offered update, streaming progress. The
/// final event carries the install plan for the confirmation dialog.
pub fn download_update(sink: StreamSink<DownloadProgress>) -> Result<()> {
    let st = state::get()?;
    let offer: UpdateOffer = st
        .store
        .lock()
        .get_update_state(STATE_OFFER)?
        .context("no update has been offered; check for updates first")?;
    st.cancel_download.store(false, Ordering::SeqCst);
    let source = ReleaseSource::from_build();
    let mut progress = |done: u64, total: Option<u64>| {
        let _ = sink.add(DownloadProgress {
            downloaded: done as i64,
            total: total.map(|t| t as i64),
            done: false,
            error: None,
            install_summary: None,
            requires_exit: false,
            manual_command: None,
            platform_installer_path: None,
        });
        !st.cancel_download.load(Ordering::SeqCst)
    };
    let result = download_and_verify(
        &UreqClient::new(),
        &source,
        &st.policy,
        &offer,
        &st.paths.updates_dir(),
        &mut progress,
    )
    .map_err(anyhow::Error::from)
    .and_then(|artifact| {
        let plan = install::plan(&artifact)?;
        Ok((artifact, plan))
    });
    let final_event = match result {
        Ok((artifact, plan)) => {
            let (manual_command, platform_path) = match &plan.action {
                InstallAction::PackageManagerHandoff {
                    suggested_command, ..
                } => (Some(suggested_command.clone()), None),
                InstallAction::PlatformInstaller { path } => (None, Some(path.clone())),
                _ => (None, None),
            };
            st.store.lock().record_update_event(
                "downloaded",
                Some(&offer.version),
                Some(artifact.sha256()),
            )?;
            *st.pending_update.lock() = Some(artifact);
            DownloadProgress {
                downloaded: offer.artifact.size as i64,
                total: Some(offer.artifact.size as i64),
                done: true,
                error: None,
                install_summary: Some(plan.summary),
                requires_exit: plan.requires_exit,
                manual_command,
                platform_installer_path: platform_path,
            }
        }
        Err(e) => {
            st.store.lock().record_update_event(
                "download_failed",
                Some(&offer.version),
                Some(&e.to_string()),
            )?;
            DownloadProgress {
                downloaded: 0,
                total: None,
                done: true,
                error: Some(e.to_string()),
                install_summary: None,
                requires_exit: false,
                manual_command: None,
                platform_installer_path: None,
            }
        }
    };
    let _ = sink.add(final_event);
    Ok(())
}

pub fn cancel_update_download() -> Result<()> {
    state::get()?.cancel_download.store(true, Ordering::SeqCst);
    Ok(())
}

/// Execute the install plan for the verified download. Only call after the
/// user confirmed the dialog showing the plan summary.
pub fn install_downloaded_update() -> Result<()> {
    crate::audit_log::record(
        "updates",
        "installed an update",
        "",
        "",
        install_downloaded_update_unaudited(),
    )
}

fn install_downloaded_update_unaudited() -> Result<()> {
    let st = state::get()?;
    let guard = st.pending_update.lock();
    let artifact = guard
        .as_ref()
        .context("no verified update is ready to install")?;
    let plan = install::plan(artifact)?;
    install::execute(artifact, &plan)?;
    st.store.lock().record_update_event(
        "installer_started",
        Some(&artifact.name().version),
        None,
    )?;
    Ok(())
}

pub fn release_history() -> Result<Vec<ReleaseHistoryEntry>> {
    let st = state::get()?;
    let releases =
        fetch_release_history(&UreqClient::new(), &ReleaseSource::from_build(), &st.policy)?;
    Ok(releases
        .into_iter()
        .map(|r| ReleaseHistoryEntry {
            version: r.tag_name.trim_start_matches('v').to_string(),
            name: r.name.unwrap_or_else(|| r.tag_name.clone()),
            notes: r.body.unwrap_or_default(),
            published_at: r.published_at,
            url: r.html_url,
            prerelease: r.prerelease,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hds_updater::artifact::{Arch, Os};

    /// HDS-022: on Android no update is offered (its APK could be downloaded
    /// but not installed); the user is pointed at the releases page instead.
    #[test]
    fn android_reports_no_in_app_updates_and_points_at_the_releases_page() {
        let android = InstallTarget {
            os: Os::from_rust("android").expect("android"),
            arch: Arch::Arm64,
            kind: PackageKind::Apk,
        };
        let Err(s) = in_app_update_target(Some(android)) else {
            panic!("Android must not get an update offer");
        };
        assert!(matches!(s.state, UpdateState::NotConfigured));
        assert!(s.message.contains("releases page"), "{}", s.message);
        assert_eq!(
            (s.release_url.as_deref(), s.artifact_name.as_deref()),
            (None, None)
        );

        let Err(s) = in_app_update_target(None) else {
            panic!("no target, no offer");
        };
        assert!(matches!(s.state, UpdateState::NotConfigured));

        for kind in [
            PackageKind::Deb,
            PackageKind::AppImage,
            PackageKind::WindowsSetupExe,
            PackageKind::Dmg,
        ] {
            let t = InstallTarget {
                os: Os::Linux,
                arch: Arch::X64,
                kind,
            };
            assert!(in_app_update_target(Some(t)).is_ok(), "{kind:?}");
        }
    }
}
