//! Backups, restore and storage usage.
//!
//! A backup is a full copy of the database file taken with the connection
//! closed (DuckDB checkpoints its write-ahead log on close), so the copy is
//! a complete, consistent database that can be opened on its own. Restore
//! first takes a safety backup of the current state, so it never loses
//! data.

use crate::error::{WarehouseError, WarehouseResult};
use crate::store::wal_path;
use crate::warehouse::{ObjectKind, Warehouse};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    /// File name inside the warehouse's `backups/` folder.
    pub id: String,
    pub path: String,
    pub size_bytes: u64,
    /// Local time the backup was taken, `YYYY-MM-DD HH:MM:SS`.
    pub created_at: String,
    /// Taken automatically before a restore.
    pub before_restore: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableUsage {
    pub schema: String,
    pub name: String,
    pub estimated_rows: i64,
    /// Bytes of the storage blocks holding this table (an approximation:
    /// blocks can be shared with other tables).
    pub approx_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageUsage {
    pub database_bytes: u64,
    pub wal_bytes: u64,
    pub backup_bytes: u64,
    pub backup_count: u32,
    pub block_size: i64,
    pub total_blocks: i64,
    pub used_blocks: i64,
    pub free_blocks: i64,
    /// Largest first.
    pub tables: Vec<TableUsage>,
}

impl Warehouse {
    /// Take a full backup. The connection is closed for the copy and
    /// reopened afterwards.
    pub fn backup(&mut self) -> WarehouseResult<BackupInfo> {
        self.backup_tagged(false)
    }

    fn backup_tagged(&mut self, before_restore: bool) -> WarehouseResult<BackupInfo> {
        self.writable()?;
        let dir = self.backup_dir();
        std::fs::create_dir_all(&dir).map_err(|e| WarehouseError::io(&dir, e))?;
        let now = chrono::Local::now();
        let tag = if before_restore {
            "-before-restore"
        } else {
            ""
        };
        let base = format!("{}-{}{tag}", self.name(), now.format("%Y%m%d-%H%M%S"));
        let mut dest = dir.join(format!("{base}.duckdb"));
        let mut n = 2;
        while dest.exists() {
            dest = dir.join(format!("{base}-{n}.duckdb"));
            n += 1;
        }
        self.disconnect();
        let copied = copy_file(&self.db_path(), &dest);
        // Reopen even if the copy failed, so the warehouse stays usable.
        let reopened = self.connect();
        copied?;
        reopened?;
        describe_backup(&dest)
    }

    /// Backups of this warehouse, newest first.
    pub fn backups(&self) -> WarehouseResult<Vec<BackupInfo>> {
        let dir = self.backup_dir();
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(WarehouseError::io(&dir, e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| WarehouseError::io(&dir, e))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("duckdb") {
                out.push(describe_backup(&path)?);
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        Ok(out)
    }

    /// Replace the warehouse with a backup. The current state is backed up
    /// first (returned), so a restore can itself be undone. The caller must
    /// have the user's confirmation.
    pub fn restore(&mut self, backup_id: &str) -> WarehouseResult<BackupInfo> {
        let source = self.backup_path(backup_id)?;
        let safety = self.backup_tagged(true)?;
        self.disconnect();
        let db = self.db_path();
        let staged = db.with_extension("duckdb.restoring");
        let result = copy_file(&source, &staged).and_then(|()| {
            // A clean close leaves no WAL; if one is left it belongs to the
            // replaced file, so it is kept beside the safety backup rather
            // than replayed into the restored database.
            let wal = wal_path(&db);
            if wal.exists() {
                let keep = PathBuf::from(format!("{}.wal", safety.path));
                std::fs::rename(&wal, &keep).map_err(|e| WarehouseError::io(&wal, e))?;
            }
            std::fs::rename(&staged, &db).map_err(|e| WarehouseError::io(&db, e))
        });
        let reopened = self.connect();
        result?;
        reopened?;
        Ok(safety)
    }

    /// Delete one backup file. The caller must have the user's confirmation.
    pub fn delete_backup(&self, backup_id: &str) -> WarehouseResult<()> {
        let path = self.backup_path(backup_id)?;
        std::fs::remove_file(&path).map_err(|e| WarehouseError::io(&path, e))
    }

    fn backup_path(&self, backup_id: &str) -> WarehouseResult<PathBuf> {
        let plain = !backup_id.is_empty()
            && !backup_id.contains(['/', '\\'])
            && !backup_id.starts_with('.')
            && backup_id.ends_with(".duckdb");
        if !plain {
            return Err(WarehouseError::Invalid(format!(
                "{backup_id:?} is not a backup of this warehouse"
            )));
        }
        let path = self.backup_dir().join(backup_id);
        if !path.is_file() {
            return Err(WarehouseError::NotFound(format!("backup {backup_id:?}")));
        }
        Ok(path)
    }

    /// Sizes on disk and per table.
    pub fn usage(&self) -> WarehouseResult<StorageUsage> {
        let conn = self.conn()?;
        let (block_size, total_blocks, used_blocks, free_blocks) = conn.query_row(
            "SELECT block_size, total_blocks, used_blocks, free_blocks FROM pragma_database_size() \
             WHERE database_name = current_database()",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )?;
        let mut tables = Vec::new();
        for o in self.objects()? {
            if o.kind != ObjectKind::Table {
                continue;
            }
            let fq = crate::warehouse::qualified(&o.schema, &o.name);
            let blocks: i64 = conn.query_row(
                &format!(
                    "SELECT count(DISTINCT block_id) FROM pragma_storage_info({}) WHERE persistent AND block_id >= 0",
                    crate::warehouse::lit(&fq)
                ),
                [],
                |r| r.get(0),
            )?;
            tables.push(TableUsage {
                schema: o.schema,
                name: o.name,
                estimated_rows: o.estimated_rows.unwrap_or(0),
                approx_bytes: blocks * block_size,
            });
        }
        tables.sort_by(|a, b| {
            b.approx_bytes
                .cmp(&a.approx_bytes)
                .then(b.estimated_rows.cmp(&a.estimated_rows))
        });
        let db = self.db_path();
        let backups = self.backups()?;
        Ok(StorageUsage {
            database_bytes: std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0),
            wal_bytes: std::fs::metadata(wal_path(&db))
                .map(|m| m.len())
                .unwrap_or(0),
            backup_bytes: backups.iter().map(|b| b.size_bytes).sum(),
            backup_count: backups.len() as u32,
            block_size,
            total_blocks,
            used_blocks,
            free_blocks,
            tables,
        })
    }
}

fn copy_file(from: &Path, to: &Path) -> WarehouseResult<()> {
    std::fs::copy(from, to).map_err(|e| WarehouseError::io(from, e))?;
    Ok(())
}

fn describe_backup(path: &Path) -> WarehouseResult<BackupInfo> {
    let meta = std::fs::metadata(path).map_err(|e| WarehouseError::io(path, e))?;
    let id = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    // The time is in the file name: copies keep the source's modification
    // time on some systems, so the file's own timestamp is only a fallback.
    let created_at = stamp_in_name(&id).unwrap_or_else(|| {
        meta.modified()
            .ok()
            .map(|t| {
                chrono::DateTime::<chrono::Local>::from(t)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default()
    });
    Ok(BackupInfo {
        before_restore: id.contains("-before-restore"),
        path: path.display().to_string(),
        size_bytes: meta.len(),
        created_at,
        id,
    })
}

/// The last `YYYYMMDD-HHMMSS` in a backup file name, formatted.
fn stamp_in_name(id: &str) -> Option<String> {
    let b = id.as_bytes();
    (0..b.len().saturating_sub(14)).rev().find_map(|i| {
        let w = &b[i..i + 15];
        let ok = w[..8].iter().all(u8::is_ascii_digit)
            && w[8] == b'-'
            && w[9..].iter().all(u8::is_ascii_digit);
        let t =
            chrono::NaiveDateTime::parse_from_str(std::str::from_utf8(w).ok()?, "%Y%m%d-%H%M%S")
                .ok()?;
        ok.then(|| t.format("%Y-%m-%d %H:%M:%S").to_string())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn backup_time_comes_from_the_name() {
        assert_eq!(
            super::stamp_in_name("sales-20261219-143005-before-restore.duckdb").as_deref(),
            Some("2026-12-19 14:30:05")
        );
        assert_eq!(super::stamp_in_name("x.duckdb"), None);
    }
}
