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
            replace_appimage_checked(Path::new(new), Path::new(target), Some(artifact.sha256()))
                .map(|_| ())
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
    replace_appimage_checked(new, target, None)
}

/// Replace an AppImage atomically, keeping the previous version. With
/// `expected_sha256`, the copy that is moved into place is the one hashed,
/// so a file swapped after verification is never installed (HDS-093).
pub fn replace_appimage_checked(
    new: &Path,
    target: &Path,
    expected_sha256: Option<&str>,
) -> UpdaterResult<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let dir = target
        .parent()
        .ok_or_else(|| UpdaterError::Unsupported("AppImage has no parent directory".into()))?;
    // A random name, created exclusively: never a guessable one that could
    // already exist as a link.
    let mut staged = tempfile::Builder::new()
        .prefix(".hds-update-")
        .tempfile_in(dir)
        .map_err(|e| UpdaterError::io(dir, e))?;
    let mut src = std::fs::File::open(new).map_err(|e| UpdaterError::io(new, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = src.read(&mut buf).map_err(|e| UpdaterError::io(new, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        staged
            .write_all(&buf[..n])
            .map_err(|e| UpdaterError::io(staged.path(), e))?;
    }
    staged
        .as_file()
        .sync_all()
        .map_err(|e| UpdaterError::io(staged.path(), e))?;
    if let Some(expected) = expected_sha256 {
        let actual = hex::encode(hasher.finalize());
        if actual != expected {
            return Err(UpdaterError::ChecksumMismatch {
                file: new.display().to_string(),
                expected: expected.to_string(),
                actual,
            });
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(staged.path(), std::fs::Permissions::from_mode(0o755))
            .map_err(|e| UpdaterError::io(staged.path(), e))?;
    }
    let previous = PathBuf::from(format!("{}.previous", target.display()));
    if target.exists() {
        std::fs::copy(target, &previous).map_err(|e| UpdaterError::io(&previous, e))?;
    }
    staged
        .persist(target)
        .map_err(|e| UpdaterError::io(target, e.error))?;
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

    #[test]
    fn the_copy_moved_into_place_is_the_one_checked() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hds.AppImage");
        std::fs::write(&target, b"old").expect("old");
        let new = dir.path().join("download.AppImage");
        std::fs::write(&new, b"swapped after verification").expect("new");
        let verified = hex::encode(Sha256::digest(b"the verified bytes"));
        let e = replace_appimage_checked(&new, &target, Some(&verified)).expect_err("mismatch");
        assert!(matches!(e, UpdaterError::ChecksumMismatch { .. }));
        assert_eq!(std::fs::read(&target).expect("read"), b"old");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names.len(), 2, "no staged copy left: {names:?}");
        let good = hex::encode(Sha256::digest(b"swapped after verification"));
        replace_appimage_checked(&new, &target, Some(&good)).expect("replace");
        assert_eq!(
            std::fs::read(&target).expect("read"),
            b"swapped after verification"
        );
    }
}
