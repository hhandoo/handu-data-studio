//! The folder of warehouses: `<data_dir>/warehouses/<name>/`.

use crate::error::{WarehouseError, WarehouseResult};
use crate::warehouse::Warehouse;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(crate) const DB_FILE: &str = "warehouse.duckdb";
pub(crate) const BACKUP_DIR: &str = "backups";
const RETIRED_DIR: &str = ".deleted";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseInfo {
    pub name: String,
    pub path: String,
    /// Size of the database file and its write-ahead log, in bytes.
    pub size_bytes: u64,
    /// Last change to the database file, RFC 3339.
    pub modified_at: Option<String>,
}

/// Lists, creates, opens and retires warehouses under one root folder.
#[derive(Debug, Clone)]
pub struct WarehouseStore {
    root: PathBuf,
}

impl WarehouseStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Warehouse names: 1–64 letters, digits, `-` or `_`, not starting with
    /// `-` or `_`, so a name is always a plain folder name on every OS.
    pub fn validate_name(name: &str) -> WarehouseResult<()> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !name.starts_with(['-', '_']);
        if ok {
            Ok(())
        } else {
            Err(WarehouseError::Invalid(format!(
                "{name:?} is not a valid warehouse name: use 1–64 letters, digits, '-' or '_', starting with a letter or digit"
            )))
        }
    }

    fn dir_of(&self, name: &str) -> WarehouseResult<PathBuf> {
        Self::validate_name(name)?;
        Ok(self.root.join(name))
    }

    pub fn list(&self) -> WarehouseResult<Vec<WarehouseInfo>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(WarehouseError::io(&self.root, e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| WarehouseError::io(&self.root, e))?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if Self::validate_name(&name).is_err() {
                continue;
            }
            let db = entry.path().join(DB_FILE);
            let Ok(meta) = std::fs::metadata(&db) else {
                continue;
            };
            let wal = std::fs::metadata(wal_path(&db))
                .map(|m| m.len())
                .unwrap_or(0);
            out.push(WarehouseInfo {
                name,
                path: entry.path().display().to_string(),
                size_bytes: meta.len() + wal,
                modified_at: meta
                    .modified()
                    .ok()
                    .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()),
            });
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    }

    /// Create an empty warehouse. Refuses a name that is already taken.
    pub fn create(&self, name: &str) -> WarehouseResult<Warehouse> {
        let dir = self.dir_of(name)?;
        if dir.exists() {
            return Err(WarehouseError::Exists(format!("warehouse {name:?}")));
        }
        std::fs::create_dir_all(dir.join(BACKUP_DIR)).map_err(|e| WarehouseError::io(&dir, e))?;
        Warehouse::open_dir(name, &dir, false)
    }

    pub fn open(&self, name: &str) -> WarehouseResult<Warehouse> {
        let dir = self.dir_of(name)?;
        if !dir.join(DB_FILE).is_file() {
            return Err(WarehouseError::NotFound(format!("warehouse {name:?}")));
        }
        Warehouse::open_dir(name, &dir, false)
    }

    /// Open without write access: queries and previews only.
    pub fn open_read_only(&self, name: &str) -> WarehouseResult<Warehouse> {
        let dir = self.dir_of(name)?;
        if !dir.join(DB_FILE).is_file() {
            return Err(WarehouseError::NotFound(format!("warehouse {name:?}")));
        }
        Warehouse::open_dir(name, &dir, true)
    }

    /// Move a (closed) warehouse folder, backups included, to
    /// `.deleted/<name>-<timestamp>` under the root. Nothing is erased: the
    /// folder can be moved back by hand. The caller must have the user's
    /// confirmation and must have closed the warehouse.
    pub fn retire(&self, name: &str) -> WarehouseResult<PathBuf> {
        let dir = self.dir_of(name)?;
        if !dir.is_dir() {
            return Err(WarehouseError::NotFound(format!("warehouse {name:?}")));
        }
        let bin = self.root.join(RETIRED_DIR);
        std::fs::create_dir_all(&bin).map_err(|e| WarehouseError::io(&bin, e))?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut dest = bin.join(format!("{name}-{stamp}"));
        let mut n = 2;
        while dest.exists() {
            dest = bin.join(format!("{name}-{stamp}-{n}"));
            n += 1;
        }
        std::fs::rename(&dir, &dest).map_err(|e| WarehouseError::io(&dir, e))?;
        Ok(dest)
    }
}

pub(crate) fn wal_path(db: &Path) -> PathBuf {
    let mut s = db.as_os_str().to_owned();
    s.push(".wal");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_folder_names() {
        for ok in ["sales", "Sales_2026", "a-b", "x"] {
            assert!(WarehouseStore::validate_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "../x",
            "a/b",
            "a\\b",
            ".hidden",
            "_hds",
            "-x",
            "a b",
            &"x".repeat(65),
        ] {
            assert!(WarehouseStore::validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn create_list_open_and_retire() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = WarehouseStore::new(dir.path().join("warehouses"));
        assert!(store.list().expect("empty").is_empty());
        drop(store.create("sales").expect("create"));
        assert!(matches!(
            store.create("sales"),
            Err(WarehouseError::Exists(_))
        ));
        let listed = store.list().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "sales");
        assert!(listed[0].size_bytes > 0);
        drop(store.open("sales").expect("open"));
        assert!(matches!(
            store.open("nope"),
            Err(WarehouseError::NotFound(_))
        ));

        let moved = store.retire("sales").expect("retire");
        assert!(
            moved.join(DB_FILE).is_file(),
            "the data is moved, not erased"
        );
        assert!(store.list().expect("list").is_empty());
    }
}
