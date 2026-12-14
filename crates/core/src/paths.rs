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

impl AppPaths {
    /// Resolve platform-appropriate directories (or the `HDS_DATA_DIR` override).
    pub fn resolve() -> CoreResult<Self> {
        if let Some(root) = std::env::var_os("HDS_DATA_DIR") {
            return Ok(Self::rooted_at(PathBuf::from(root)));
        }
        let dirs = directories::ProjectDirs::from("com", "Handu Corporation", "handu Data Studio")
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

    /// Create every directory if missing. Never deletes anything.
    pub fn ensure(&self) -> CoreResult<()> {
        for dir in [
            &self.data_dir,
            &self.log_dir,
            &self.cache_dir,
            &self.backups_dir(),
            &self.default_projects_dir(),
        ] {
            std::fs::create_dir_all(dir).map_err(|e| CoreError::io(dir, e))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooted_layout_is_created() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = AppPaths::rooted_at(tmp.path());
        p.ensure().expect("ensure");
        assert!(p.backups_dir().is_dir());
        assert!(p.default_projects_dir().is_dir());
        assert!(p.app_database().starts_with(&p.data_dir));
    }
}
