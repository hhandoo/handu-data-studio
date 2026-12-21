//! Locations of user data.
//!
//! User data never lives inside the installation directory, so upgrading or
//! reinstalling the application cannot remove it. The layout is:
//!
//! ```text
//! <data_dir>/
//!   app.sqlite          application metadata (preferences, recent projects,
//!                       connection profiles, update state)
//!   backups/            automatic backups taken before migrations
//!   projects/           default location offered for new projects
//! <log_dir>/            rotating local log files (never uploaded)
//! <cache_dir>/          disposable data (downloaded updates, temp files)
//! ```
//!
//! `HDS_DATA_DIR` overrides the root for portable installs and tests.

use crate::error::{CoreError, CoreResult};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub cache_dir: PathBuf,
}

/// Name of the per-user data folder. It is not the display name and must not
/// change: existing installs keep their data under it.
pub const DATA_FOLDER_NAME: &str = "handu Data Studio";

impl AppPaths {
    /// Resolve platform-appropriate directories (or the `HDS_DATA_DIR` override).
    pub fn resolve() -> CoreResult<Self> {
        if let Some(root) = std::env::var_os("HDS_DATA_DIR") {
            return Ok(Self::rooted_at(PathBuf::from(root)));
        }
        // The folder keeps the product's first name ("handu Data Studio") so
        // an upgrade from earlier versions finds its settings, projects
        // list, logs and credentials where they are (ADR-0055).
        let dirs = directories::ProjectDirs::from("com", "Handu Corporation", DATA_FOLDER_NAME)
            .ok_or(CoreError::NoDataDirectory)?;
        Ok(Self {
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.data_local_dir().join("logs"),
            cache_dir: dirs.cache_dir().to_path_buf(),
        })
    }

    /// All directories under a single root (portable mode, mobile sandboxes, tests).
    pub fn rooted_at(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            data_dir: root.join("data"),
            log_dir: root.join("logs"),
            cache_dir: root.join("cache"),
        }
    }

    pub fn app_database(&self) -> PathBuf {
        self.data_dir.join("app.sqlite")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    pub fn default_projects_dir(&self) -> PathBuf {
        self.data_dir.join("projects")
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.cache_dir.join("updates")
    }

    /// This computer's secret key for approvals (see [`load_or_create_key`]).
    pub fn approval_key_file(&self) -> PathBuf {
        self.data_dir.join("approval.key")
    }

    /// Create every directory if missing. Never deletes anything. The data,
    /// log and cache folders are the user's alone (mode 0700 on Unix, also
    /// when an earlier version created them more open): they hold
    /// connection settings, run history, logs and downloaded updates.
    pub fn ensure(&self) -> CoreResult<()> {
        for dir in [&self.data_dir, &self.log_dir, &self.cache_dir] {
            create_private_dir(dir)?;
        }
        for dir in [&self.backups_dir(), &self.default_projects_dir()] {
            std::fs::create_dir_all(dir).map_err(|e| CoreError::io(dir, e))?;
        }
        Ok(())
    }
}

/// Read the 32-byte secret in `path`, or create it (random, owner-only) when
/// there is none. It never leaves this computer: what it signs (approvals of
/// custom SQL) is therefore valid here only, whatever files arrive with a
/// project.
pub fn load_or_create_key(path: &Path) -> CoreResult<[u8; 32]> {
    use std::io::{Read, Write};
    match std::fs::OpenOptions::new().read(true).open(path) {
        Ok(mut f) => {
            let mut key = [0u8; 32];
            let mut extra = [0u8; 1];
            let ok = f.metadata().map(|m| m.is_file()).unwrap_or(false)
                && f.read_exact(&mut key).is_ok()
                && matches!(f.read(&mut extra), Ok(0));
            if ok {
                Ok(key)
            } else {
                Err(CoreError::io(
                    path,
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "not a 32-byte key file; remove it to create a new one",
                    ),
                ))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| {
                CoreError::io(
                    path,
                    std::io::Error::other(format!("no random source: {e}")),
                )
            })?;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(path).map_err(|e| CoreError::io(path, e))?;
            f.write_all(&key)
                .and_then(|()| f.sync_all())
                .map_err(|e| CoreError::io(path, e))?;
            Ok(key)
        }
        Err(e) => Err(CoreError::io(path, e)),
    }
}

/// Create `dir` (and missing parents) and make it accessible to the current
/// user only (mode 0700 on Unix; on Windows the per-user profile folders the
/// app uses are already private).
pub fn create_private_dir(dir: &Path) -> CoreResult<()> {
    std::fs::create_dir_all(dir).map_err(|e| CoreError::io(dir, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| CoreError::io(dir, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computer_key_is_created_once_and_kept() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = AppPaths::rooted_at(tmp.path());
        p.ensure().expect("ensure");
        let a = load_or_create_key(&p.approval_key_file()).expect("create");
        let b = load_or_create_key(&p.approval_key_file()).expect("read");
        assert_eq!(a, b);
        assert_ne!(a, [0u8; 32]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(p.approval_key_file())
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(p.approval_key_file(), b"short").expect("write");
        assert!(load_or_create_key(&p.approval_key_file()).is_err());
    }

    #[test]
    fn rooted_layout_is_created() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = AppPaths::rooted_at(tmp.path());
        p.ensure().expect("ensure");
        assert!(p.backups_dir().is_dir());
        assert!(p.default_projects_dir().is_dir());
        assert!(p.app_database().starts_with(&p.data_dir));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // An older, more open folder is tightened too.
            std::fs::set_permissions(&p.log_dir, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
            p.ensure().expect("ensure again");
            for d in [&p.data_dir, &p.log_dir, &p.cache_dir] {
                let mode = std::fs::metadata(d).expect("meta").permissions().mode();
                assert_eq!(mode & 0o777, 0o700, "{}", d.display());
            }
        }
    }
}
