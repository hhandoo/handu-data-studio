//! Application-level metadata (`app.sqlite` in the user data directory).

use crate::error::MetadataResult;
use crate::migrate::{Migration, MigrationReport, MigrationSet, open_and_migrate};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;

pub static APP_MIGRATIONS: MigrationSet = MigrationSet {
    name: "app",
    migrations: &[
        Migration {
            version: 1,
            name: "preferences, recent projects, update state",
            sql: r#"
            CREATE TABLE preferences (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,          -- JSON
                updated_at TEXT NOT NULL
            );
            CREATE TABLE recent_projects (
                path TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                last_opened_at TEXT NOT NULL
            );
            CREATE INDEX recent_projects_by_time ON recent_projects (last_opened_at DESC);
            CREATE TABLE update_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL           -- JSON
            );
            CREATE TABLE update_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                occurred_at TEXT NOT NULL,
                event TEXT NOT NULL,
                version TEXT,
                detail TEXT
            );
        "#,
        },
        Migration {
            version: 2,
            name: "connection profiles and folders",
            sql: r#"
            CREATE TABLE connection_folders (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                parent_id TEXT REFERENCES connection_folders (id),
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            CREATE TABLE connections (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                folder_id TEXT REFERENCES connection_folders (id),
                driver TEXT NOT NULL,
                config TEXT NOT NULL,             -- JSON; never contains secrets
                credential_ref TEXT,              -- opaque key into a vault
                credential_store TEXT NOT NULL DEFAULT 'none', -- none | os | file
                color TEXT,
                favorite INTEGER NOT NULL DEFAULT 0,
                tags TEXT NOT NULL DEFAULT '[]',  -- JSON array
                description TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_connected_at TEXT
            );
            CREATE INDEX connections_by_folder ON connections (folder_id);
        "#,
        },
        Migration {
            version: 3,
            name: "audit log",
            sql: r#"
            CREATE TABLE audit_log (
                id INTEGER PRIMARY KEY,
                occurred_at TEXT NOT NULL,
                category TEXT NOT NULL,
                action TEXT NOT NULL,
                target TEXT NOT NULL,
                outcome TEXT NOT NULL,          -- ok | refused | failed
                detail TEXT NOT NULL,
                actor TEXT NOT NULL,
                prev_hash TEXT NOT NULL,
                hash TEXT NOT NULL
            );
            CREATE INDEX audit_log_by_category ON audit_log (category, id);
            -- Append-only: entries are never changed or removed by the app.
            CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
            BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
            CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
            BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
        "#,
        },
    ],
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct RecentProject {
    pub path: String,
    pub name: String,
    pub last_opened_at: String,
}

pub struct AppStore {
    pub(crate) conn: Connection,
}

impl AppStore {
    pub fn open(path: &Path, backup_dir: &Path) -> MetadataResult<(Self, MigrationReport)> {
        let (conn, report) = open_and_migrate(path, &APP_MIGRATIONS, backup_dir)?;
        Ok((Self { conn }, report))
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    // ---- preferences ---------------------------------------------------

    pub fn get_pref<T: DeserializeOwned>(&self, key: &str) -> MetadataResult<Option<T>> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT value FROM preferences WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match raw {
            Some(s) => Some(serde_json::from_str(&s)?),
            None => None,
        })
    }

    pub fn set_pref<T: Serialize>(&self, key: &str, value: &T) -> MetadataResult<()> {
        self.conn.execute(
            "INSERT INTO preferences (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, serde_json::to_string(value)?, chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    // ---- recent projects -------------------------------------------------

    pub fn touch_recent_project(&self, path: &str, name: &str) -> MetadataResult<()> {
        self.conn.execute(
            "INSERT INTO recent_projects (path, name, last_opened_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET name = excluded.name, last_opened_at = excluded.last_opened_at",
            params![path, name, chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn recent_projects(&self, limit: u32) -> MetadataResult<Vec<RecentProject>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, last_opened_at FROM recent_projects
             ORDER BY last_opened_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(RecentProject {
                    path: r.get(0)?,
                    name: r.get(1)?,
                    last_opened_at: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Removes the entry from the list only; the project itself is untouched.
    pub fn forget_recent_project(&self, path: &str) -> MetadataResult<()> {
        self.conn
            .execute("DELETE FROM recent_projects WHERE path = ?1", [path])?;
        Ok(())
    }

    // ---- update state ----------------------------------------------------

    pub fn get_update_state<T: DeserializeOwned>(&self, key: &str) -> MetadataResult<Option<T>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM update_state WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match raw {
            Some(s) => Some(serde_json::from_str(&s)?),
            None => None,
        })
    }

    pub fn set_update_state<T: Serialize>(&self, key: &str, value: &T) -> MetadataResult<()> {
        self.conn.execute(
            "INSERT INTO update_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn record_update_event(
        &self,
        event: &str,
        version: Option<&str>,
        detail: Option<&str>,
    ) -> MetadataResult<()> {
        self.conn.execute(
            "INSERT INTO update_history (occurred_at, event, version, detail) VALUES (?1, ?2, ?3, ?4)",
            params![chrono::Utc::now().to_rfc3339(), event, version, detail],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_and_recent_projects_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, report) =
            AppStore::open(&dir.path().join("app.sqlite"), dir.path()).expect("open");
        assert_eq!(report.to_version, 3);

        assert_eq!(store.get_pref::<bool>("theme.dark").expect("get"), None);
        store.set_pref("theme.dark", &true).expect("set");
        store.set_pref("theme.dark", &false).expect("overwrite");
        assert_eq!(
            store.get_pref::<bool>("theme.dark").expect("get"),
            Some(false)
        );

        store.touch_recent_project("/a.hdw", "A").expect("a");
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.touch_recent_project("/b.hdw", "B").expect("b");
        let recent = store.recent_projects(10).expect("list");
        assert_eq!(recent[0].path, "/b.hdw");
        store.forget_recent_project("/b.hdw").expect("forget");
        assert_eq!(store.recent_projects(10).expect("list").len(), 1);
    }
}
