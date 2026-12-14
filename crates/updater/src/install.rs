//! Platform-specific installer handoff.
//!
//! The updater never silently installs anything. After the user approves,
//! [`plan`] describes what will happen and [`execute`] carries it out using
//! each platform's own mechanism. User data lives outside the install
//! location (see `hds_core::paths`), so none of these steps touch it.
//!
//! | Package   | Action                                                       |
//! |-----------|--------------------------------------------------------------|
//! | setup.exe | Launch the signed installer (it closes the running app and  |
//! |           | upgrades in place); the app then exits.                      |
//! | .msix     | Open with App Installer.                                     |
//! | .dmg      | Open the disk image; the user drags the app to Applications. |
//! | AppImage  | Atomically replace the running AppImage (old copy kept as   |
//! |           | `.previous`), then ask the user to restart.                  |
//! | .deb/.rpm | Hand off to the system package installer; the app never     |
//! |           | runs privileged commands itself.                             |
//! | .apk      | Handled by the Flutter layer through Android's               |
//! |           | PackageInstaller, which shows the system confirmation.       |
//! | iOS       | Not supported: updates come from the App Store / TestFlight. |

use crate::artifact::PackageKind;
use crate::download::VerifiedArtifact;
use crate::error::{UpdaterError, UpdaterResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallAction {
    LaunchInstaller {
        path: String,
    },
    OpenWithSystem {
        path: String,
    },
    ReplaceAppImage {
        new: String,
        target: String,
    },
    PackageManagerHandoff {
        path: String,
        suggested_command: String,
    },
    PlatformInstaller {
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub action: InstallAction,
    /// User-facing explanation shown in the confirmation dialog.
    pub summary: String,
    /// Whether the application must exit for the installer to proceed.
    pub requires_exit: bool,
}

/// Describe what installing `artifact` will do on this system.
pub fn plan(artifact: &VerifiedArtifact) -> UpdaterResult<InstallPlan> {
    let path = artifact.path().display().to_string();
    Ok(match artifact.name().kind {
        PackageKind::WindowsSetupExe => InstallPlan {
            summary: "The installer will start, close handu Data Studio and upgrade it in place. \
                      Your projects, connections and settings are kept."
                .into(),
            requires_exit: true,
            action: InstallAction::LaunchInstaller { path },
        },
        PackageKind::Msix => InstallPlan {
            summary: "Windows App Installer will open to upgrade handu Data Studio.".into(),
            requires_exit: true,
            action: InstallAction::OpenWithSystem { path },
        },
        PackageKind::Dmg => InstallPlan {
            summary: "The disk image will open. Quit handu Data Studio and drag the new version \
                      into Applications to replace the old one. Your data is kept."
                .into(),
            requires_exit: false,
            action: InstallAction::OpenWithSystem { path },
        },
        PackageKind::AppImage => {
            let target = std::env::var("APPIMAGE").map_err(|_| {
                UpdaterError::Unsupported(
                    "this copy is not running from an AppImage, so it cannot replace itself; \
                     the downloaded file was kept"
                        .into(),
                )
            })?;
            InstallPlan {
                summary: format!(
                    "{target} will be replaced with the new version (the old file is kept as \
                     {target}.previous). Restart the application afterwards."
                ),
                requires_exit: false,
                action: InstallAction::ReplaceAppImage { new: path, target },
            }
        }
        PackageKind::Deb => InstallPlan {
            summary: "This installation is managed by your system package manager. The \
                      downloaded package will open in your software installer, or you can \
                      run the command shown."
                .into(),
            requires_exit: false,
            action: InstallAction::PackageManagerHandoff {
                suggested_command: format!("sudo apt install '{path}'"),
                path,
            },
        },
        PackageKind::Rpm => InstallPlan {
            summary: "This installation is managed by your system package manager. The \
                      downloaded package will open in your software installer, or you can \
                      run the command shown."
                .into(),
            requires_exit: false,
            action: InstallAction::PackageManagerHandoff {
                suggested_command: format!("sudo dnf install '{path}'"),
                path,
            },
        },
        PackageKind::Apk => InstallPlan {
            summary: "Android will ask you to confirm the update.".into(),
            requires_exit: false,
            action: InstallAction::PlatformInstaller { path },
        },
    })
}

/// Execute an approved plan. The artifact is re-verified first.
pub fn execute(artifact: &VerifiedArtifact, plan: &InstallPlan) -> UpdaterResult<()> {
    artifact.reverify()?;
    match &plan.action {
        InstallAction::LaunchInstaller { path } => spawn(Command::new(path)),
        InstallAction::OpenWithSystem { path }
        | InstallAction::PackageManagerHandoff { path, .. } => open_with_system(Path::new(path)),
        InstallAction::ReplaceAppImage { new, target } => {
            replace_appimage(Path::new(new), Path::new(target)).map(|_| ())
        }
        InstallAction::PlatformInstaller { .. } => Err(UpdaterError::Unsupported(
            "the platform installer is started by the application UI".into(),
        )),
    }
}

fn spawn(mut cmd: Command) -> UpdaterResult<()> {
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| UpdaterError::InstallerLaunch(e.to_string()))
}

fn open_with_system(path: &Path) -> UpdaterResult<()> {
    let cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("explorer");
        c.arg(path);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    spawn(cmd)
}

/// Replace an AppImage atomically, keeping the previous version.
pub fn replace_appimage(new: &Path, target: &Path) -> UpdaterResult<PathBuf> {
    let dir = target
        .parent()
        .ok_or_else(|| UpdaterError::Unsupported("AppImage has no parent directory".into()))?;
    let staged = dir.join(format!(
        ".{}.new",
        target.file_name().and_then(|s| s.to_str()).unwrap_or("app")
    ));
    std::fs::copy(new, &staged).map_err(|e| UpdaterError::io(&staged, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| UpdaterError::io(&staged, e))?;
    }
    let previous = PathBuf::from(format!("{}.previous", target.display()));
    if target.exists() {
        std::fs::copy(target, &previous).map_err(|e| UpdaterError::io(&previous, e))?;
    }
    std::fs::rename(&staged, target).map_err(|e| UpdaterError::io(target, e))?;
    Ok(previous)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_replacement_keeps_previous() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hds.AppImage");
        let new = dir.path().join("download.AppImage");
        std::fs::write(&target, b"old").expect("old");
        std::fs::write(&new, b"new").expect("new");
        let prev = replace_appimage(&new, &target).expect("replace");
        assert_eq!(std::fs::read(&target).expect("t"), b"new");
        assert_eq!(std::fs::read(prev).expect("p"), b"old");
    }
}
