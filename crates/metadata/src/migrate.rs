//! Versioned, backup-first SQLite migrations.
//!
//! Procedure (see ADR-0006):
//!
//! 1. Open the file and read `PRAGMA user_version`.
//! 2. Refuse to touch a database whose version is newer than this build knows.
//! 3. If migrations are pending on an existing, non-empty database, take an
//!    online backup into `backup_dir` first. Backups are never deleted
//!    automatically.
//! 4. Apply every pending migration inside one `IMMEDIATE` transaction,
//!    recording each in `schema_migrations` and bumping `user_version`.
//! 5. Validate (`integrity_check`, `foreign_key_check`) before committing.
//!    Any failure rolls the transaction back, leaving the original intact.

use crate::error::{MetadataError, MetadataResult};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// Strictly increasing, starting at 1.
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct MigrationSet {
    /// Human-readable name used in errors and backup file names.
    pub name: &'static str,
    pub migrations: &'static [Migration],
}

impl MigrationSet {
    pub fn latest_version(&self) -> u32 {
        self.migrations.last().map(|m| m.version).unwrap_or(0)
    }

    fn validate_definition(&self) {
        let mut prev = 0;
        for m in self.migrations {
            assert!(
                m.version == prev + 1,
                "migration set {} must be contiguous: {} follows {}",
                self.name,
                m.version,
                prev
            );
            prev = m.version;
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub from_version: u32,
    pub to_version: u32,
    pub applied: Vec<String>,
    pub backup_path: Option<PathBuf>,
}

fn configure(conn: &Connection) -> MetadataResult<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // WAL gives crash safety and lets readers proceed during writes.
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

fn user_version(conn: &Connection) -> MetadataResult<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as u32)
}

fn has_user_tables(conn: &Connection) -> MetadataResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        [],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Run `PRAGMA integrity_check` and `foreign_key_check` on a connection.
pub fn validate(conn: &Connection, label: &str) -> MetadataResult<()> {
    let result: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if result != "ok" {
        return Err(MetadataError::Integrity {
            path: label.to_string(),
            details: result,
        });
    }
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let violations: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    if !violations.is_empty() {
        return Err(MetadataError::Integrity {
            path: label.to_string(),
            details: format!("foreign key violations in: {}", violations.join(", ")),
        });
    }
    Ok(())
}

/// Copy a live database to `dest` using SQLite's online backup API.
pub fn backup_to(conn: &Connection, dest: &Path) -> MetadataResult<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| MetadataError::io(parent, e))?;
    }
    let mut target = Connection::open(dest)?;
    let backup = rusqlite::backup::Backup::new(conn, &mut target)?;
    backup.run_to_completion(256, Duration::from_millis(0), None)?;
    Ok(())
}

fn backup_file_name(set: &str, path: &Path, from: u32) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("database");
    let ts = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    format!("{set}-{stem}-v{from}-{ts}.sqlite")
}

/// Open an existing database that is already at the latest version of
/// `set`, without creating, migrating or backing it up: for a second writer
/// (the background runtime) next to the process that owns migrations. A
/// database at another version is refused and left as it is.
pub fn open_current(path: &Path, set: &MigrationSet) -> MetadataResult<Connection> {
    if !path.is_file() {
        return Err(MetadataError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::NotFound, "no such database"),
        ));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let found = user_version(&conn)?;
    let latest = set.latest_version();
    let (set_name, shown) = (set.name.to_string(), path.display().to_string());
    if found > latest {
        return Err(MetadataError::NewerSchema {
            set: set_name,
            path: shown,
            found,
            supported: latest,
        });
    }
    if found < latest {
        return Err(MetadataError::OlderSchema {
            set: set_name,
            path: shown,
            found,
            supported: latest,
        });
    }
    configure(&conn)?;
    Ok(conn)
}

/// Open (creating if needed) and migrate a database.
pub fn open_and_migrate(
    path: &Path,
    set: &MigrationSet,
    backup_dir: &Path,
) -> MetadataResult<(Connection, MigrationReport)> {
    set.validate_definition();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| MetadataError::io(parent, e))?;
    }
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    configure(&conn)?;

    let from = user_version(&conn)?;
    let latest = set.latest_version();
    let mut report = MigrationReport {
        from_version: from,
        to_version: from,
        ..Default::default()
    };

    if from > latest {
        return Err(MetadataError::NewerSchema {
            set: set.name.to_string(),
            path: path.display().to_string(),
            found: from,
            supported: latest,
        });
    }
    if from == latest {
        return Ok((conn, report));
    }

    if has_user_tables(&conn)? {
        let dest = backup_dir.join(backup_file_name(set.name, path, from));
        backup_to(&conn, &dest)?;
        tracing::info!(set = set.name, from, to = latest, backup = %dest.display(), "backed up database before migration");
        report.backup_path = Some(dest);
    }

    let backup_note = report
        .backup_path
        .as_ref()
        .map(|p| format!("; a backup is available at {}", p.display()))
        .unwrap_or_default();
    let fail = |reason: String| MetadataError::MigrationFailed {
        set: set.name.to_string(),
        from,
        to: latest,
        reason,
        backup_note: backup_note.clone(),
    };

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| fail(e.to_string()))?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )
    .map_err(|e| fail(e.to_string()))?;
    for m in set.migrations.iter().filter(|m| m.version > from) {
        tx.execute_batch(m.sql)
            .map_err(|e| fail(format!("migration {} ({}): {e}", m.version, m.name)))?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![m.version, m.name, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(|e| fail(e.to_string()))?;
        report.applied.push(format!("{}: {}", m.version, m.name));
    }
    tx.pragma_update(None, "user_version", latest)
        .map_err(|e| fail(e.to_string()))?;
    validate(&tx, &path.display().to_string()).map_err(|e| fail(e.to_string()))?;
    tx.commit().map_err(|e| fail(e.to_string()))?;

    report.to_version = latest;
    tracing::info!(set = set.name, from, to = latest, "migration complete");
    Ok((conn, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: Migration = Migration {
        version: 1,
        name: "create items",
        sql: "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
    };
    const V2: Migration = Migration {
        version: 2,
        name: "add note",
        sql: "ALTER TABLE items ADD COLUMN note TEXT;",
    };
    const BROKEN: Migration = Migration {
        version: 2,
        name: "broken",
        sql: "ALTER TABLE items ADD COLUMN x TEXT; THIS IS NOT SQL;",
    };

    static SET_V1: MigrationSet = MigrationSet {
        name: "test",
        migrations: &[V1],
    };
    static SET_V2: MigrationSet = MigrationSet {
        name: "test",
        migrations: &[V1, V2],
    };
    static SET_BROKEN: MigrationSet = MigrationSet {
        name: "test",
        migrations: &[V1, BROKEN],
    };

    #[test]
    fn fresh_database_migrates_without_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (_c, r) =
            open_and_migrate(&dir.path().join("a.sqlite"), &SET_V2, dir.path()).expect("migrate");
        assert_eq!((r.from_version, r.to_version), (0, 2));
        assert_eq!(r.applied.len(), 2);
        assert!(r.backup_path.is_none());
    }

    #[test]
    fn open_current_opens_only_a_database_at_the_latest_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("a.sqlite");
        let missing = open_current(&db, &SET_V1).expect_err("missing");
        assert!(matches!(missing, MetadataError::Io { .. }));
        assert!(!db.exists(), "nothing is created");
        {
            let (c, _) = open_and_migrate(&db, &SET_V1, dir.path()).expect("v1");
            c.execute("INSERT INTO items (name) VALUES ('kept')", [])
                .expect("insert");
        }
        // Older than the build: refused, not migrated, no backup taken.
        let older = open_current(&db, &SET_V2).expect_err("older");
        assert!(matches!(older, MetadataError::OlderSchema { found: 1, .. }));
        assert!(older.to_string().contains("open it in the application"));
        let c = Connection::open(&db).expect("reopen");
        assert_eq!(user_version(&c).expect("uv"), 1);
        drop(c);
        assert_eq!(
            std::fs::read_dir(dir.path()).expect("dir").count(),
            1 + usize::from(db.with_extension("sqlite-wal").exists())
                + usize::from(db.with_extension("sqlite-shm").exists()),
            "no backup or other file was written"
        );
        // Current: opened, readable and writable.
        let c = open_current(&db, &SET_V1).expect("current");
        c.execute("INSERT INTO items (name) VALUES ('more')", [])
            .expect("write");
        drop(c);
        // Newer than the build: refused.
        open_and_migrate(&db, &SET_V2, dir.path()).expect("v2");
        let newer = open_current(&db, &SET_V1).expect_err("newer");
        assert!(matches!(newer, MetadataError::NewerSchema { found: 2, .. }));
    }

    #[test]
    fn upgrade_backs_up_and_preserves_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("a.sqlite");
        {
            let (c, _) = open_and_migrate(&db, &SET_V1, dir.path()).expect("v1");
            c.execute("INSERT INTO items (name) VALUES ('keep me')", [])
                .expect("insert");
        }
        let (c, r) = open_and_migrate(&db, &SET_V2, &dir.path().join("backups")).expect("v2");
        assert_eq!((r.from_version, r.to_version), (1, 2));
        let backup = r.backup_path.expect("backup taken");
        assert!(backup.exists());
        let name: String = c
            .query_row("SELECT name FROM items", [], |r| r.get(0))
            .expect("row");
        assert_eq!(name, "keep me");
        // The backup is a valid v1 database with the same row.
        let b = Connection::open(&backup).expect("open backup");
        assert_eq!(user_version(&b).expect("uv"), 1);
    }

    #[test]
    fn failed_migration_leaves_original_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("a.sqlite");
        {
            let (c, _) = open_and_migrate(&db, &SET_V1, dir.path()).expect("v1");
            c.execute("INSERT INTO items (name) VALUES ('original')", [])
                .expect("insert");
        }
        let err = open_and_migrate(&db, &SET_BROKEN, &dir.path().join("b")).expect_err("fails");
        assert!(matches!(err, MetadataError::MigrationFailed { .. }));
        assert!(err.to_string().contains("backup is available"));
        let c = Connection::open(&db).expect("reopen");
        assert_eq!(user_version(&c).expect("uv"), 1);
        let cols: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('items') WHERE name = 'x'",
                [],
                |r| r.get(0),
            )
            .expect("cols");
        assert_eq!(cols, 0, "partial migration must be rolled back");
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("a.sqlite");
        drop(open_and_migrate(&db, &SET_V2, dir.path()).expect("v2"));
        let err = open_and_migrate(&db, &SET_V1, dir.path()).expect_err("refuse");
        assert!(matches!(
            err,
            MetadataError::NewerSchema {
                found: 2,
                supported: 1,
                ..
            }
        ));
    }
}
