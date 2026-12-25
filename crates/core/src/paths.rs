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

/// Name of the per-user data folder for new installs (ADR-0057).
pub const DATA_FOLDER_NAME: &str = "handuFORGE";

/// The data folder's name before the rename (ADR-0055). An install that has
/// data there keeps using it: see [`AppPaths::resolve`].
pub const LEGACY_DATA_FOLDER_NAME: &str = "handu Data Studio";

impl AppPaths {
    /// Resolve platform-appropriate directories (or the `HDS_DATA_DIR` override).
    ///
    /// New installs use the `handuFORGE` folder. An install made before the
    /// rename, whose data is under the old folder name, keeps using that
    /// folder (settings, projects list, connections, the encrypted credential
    /// file, logs and the background runtime's state), so nothing is moved or
    /// copied and nothing can be lost. The app and the background runtime
    /// resolve the same folder because they run this same rule.
    pub fn resolve() -> CoreResult<Self> {
        if let Some(root) = std::env::var_os("HDS_DATA_DIR") {
            return Ok(Self::rooted_at(PathBuf::from(root)));
        }
        let current = Self::project(DATA_FOLDER_NAME)?;
        let legacy = Self::project(LEGACY_DATA_FOLDER_NAME)?;
        #[cfg(target_os = "macos")]
        if let Some(home) = directories::BaseDirs::new()
            && let Err(e) = import_sandboxed(home.home_dir(), &current, &legacy)
        {
            // The old data is still where it was; the app starts without it.
            eprintln!("the data of handu Data Studio was not copied: {e}");
        }
        Ok(Self::pick(current, legacy))
    }

    fn project(folder: &str) -> CoreResult<Self> {
        let dirs = directories::ProjectDirs::from("com", "Handu Corporation", folder)
            .ok_or(CoreError::NoDataDirectory)?;
        Ok(Self {
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.data_local_dir().join("logs"),
            cache_dir: dirs.cache_dir().to_path_buf(),
        })
    }

    /// The folders in use: `legacy` only when it holds data and `current`
    /// does not exist yet.
    pub fn pick(current: Self, legacy: Self) -> Self {
        if !current.data_dir.exists() && legacy.data_dir.exists() {
            legacy
        } else {
            current
        }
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

/// Where macOS kept the files of the sandboxed 0.1.0 alphas, whose bundle id
/// was `com.handu.datastudio`, under the home folder.
#[cfg(any(target_os = "macos", test))]
const LEGACY_CONTAINER: &str = "Library/Containers/com.handu.datastudio/Data";

/// Copy the data of a sandboxed 0.1.0 alpha to `current`, once: only when
/// neither `current` nor `legacy` exists. Since 0.2.1 the macOS app is not
/// sandboxed (ADR-0060), so it no longer sees its container. The original is
/// read and never changed, and `current` appears only when the copy is
/// complete. Returns whether data was copied.
#[cfg(any(target_os = "macos", test))]
fn import_sandboxed(home: &Path, current: &AppPaths, legacy: &AppPaths) -> CoreResult<bool> {
    let Ok(inside) = legacy.data_dir.strip_prefix(home) else {
        return Ok(false);
    };
    let source = home.join(LEGACY_CONTAINER).join(inside);
    if current.data_dir.exists() || legacy.data_dir.exists() || !source.is_dir() {
        return Ok(false);
    }
    let (Some(parent), Some(name)) = (current.data_dir.parent(), current.data_dir.file_name())
    else {
        return Ok(false);
    };
    std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
    let part = parent.join(format!(
        ".{}-import-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let copied = copy_tree(&source, &part).and_then(|()| {
        std::fs::rename(&part, &current.data_dir).map_err(|e| CoreError::io(&current.data_dir, e))
    });
    if copied.is_err() {
        // Only the unfinished copy made above.
        let _ = std::fs::remove_dir_all(&part);
    }
    copied.map(|()| true)
}

/// Copy the folders and regular files of `from`; links are left out.
#[cfg(any(target_os = "macos", test))]
fn copy_tree(from: &Path, to: &Path) -> CoreResult<()> {
    create_private_dir(to)?;
    for entry in std::fs::read_dir(from).map_err(|e| CoreError::io(from, e))? {
        let entry = entry.map_err(|e| CoreError::io(from, e))?;
        let (path, dest) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(|e| CoreError::io(&path, e))?;
        if kind.is_dir() {
            copy_tree(&path, &dest)?;
        } else if kind.is_file() {
            std::fs::copy(&path, &dest).map_err(|e| CoreError::io(&path, e))?;
        }
    }
    Ok(())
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
    fn new_installs_use_the_new_folder_and_upgrades_keep_the_old_one() {
        let tmp = tempfile::tempdir().expect("test step");
        let current = AppPaths::rooted_at(tmp.path().join("handuforge"));
        let legacy = AppPaths::rooted_at(tmp.path().join("handudatastudio"));

        // Nothing yet: a new install.
        assert_eq!(
            AppPaths::pick(current.clone(), legacy.clone()).data_dir,
            current.data_dir
        );

        // Data from before the rename, and none under the new name: keep it.
        std::fs::create_dir_all(&legacy.data_dir).expect("test step");
        assert_eq!(
            AppPaths::pick(current.clone(), legacy.clone()).data_dir,
            legacy.data_dir
        );

        // Once the new folder exists it wins.
        std::fs::create_dir_all(&current.data_dir).expect("test step");
        assert_eq!(
            AppPaths::pick(current.clone(), legacy.clone()).data_dir,
            current.data_dir
        );
    }

    #[test]
    fn data_of_the_sandboxed_mac_alphas_is_copied_once_and_kept() {
        let tmp = tempfile::tempdir().expect("test step");
        let home = tmp.path();
        let at = |name: &str| {
            let mut p = AppPaths::rooted_at(home);
            p.data_dir = home.join("Library/Application Support").join(name);
            p
        };
        let (current, legacy) = (at("handuFORGE"), at("handu-Data-Studio"));

        // No alpha was installed.
        assert!(!import_sandboxed(home, &current, &legacy).expect("nothing"));
        assert!(!current.data_dir.exists());

        let old = home
            .join(LEGACY_CONTAINER)
            .join("Library/Application Support/handu-Data-Studio");
        std::fs::create_dir_all(old.join("projects/P.hdw")).expect("test step");
        std::fs::write(old.join("app.sqlite"), "old").expect("test step");
        std::fs::write(old.join("projects/P.hdw/q.sql"), "SELECT 1").expect("test step");
        assert!(import_sandboxed(home, &current, &legacy).expect("copied"));
        let read = |p: PathBuf| std::fs::read_to_string(p).expect("test step");
        assert_eq!(read(current.data_dir.join("app.sqlite")), "old");
        assert_eq!(
            read(current.data_dir.join("projects/P.hdw/q.sql")),
            "SELECT 1"
        );
        assert_eq!(read(old.join("app.sqlite")), "old", "the original stays");
        let left = std::fs::read_dir(home.join("Library/Application Support"))
            .expect("test step")
            .count();
        assert_eq!(left, 1, "no unfinished copy is left");

        // Never again: what the app wrote since then is not replaced.
        std::fs::write(current.data_dir.join("app.sqlite"), "new").expect("test step");
        assert!(!import_sandboxed(home, &current, &legacy).expect("kept"));
        assert_eq!(read(current.data_dir.join("app.sqlite")), "new");
    }

    #[test]
    fn folder_names() {
        assert_eq!(DATA_FOLDER_NAME, "handuFORGE");
        assert_eq!(LEGACY_DATA_FOLDER_NAME, "handu Data Studio");
    }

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
