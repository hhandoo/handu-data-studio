//! Connection profiles and folders (application database, migration v2).
//!
//! A profile stores the driver configuration as JSON (host, port, TLS
//! options...) and, when the user chose to save a password, an opaque
//! credential reference into a vault. Secrets never reach this database.
//! The connection configuration is opaque to this crate: `hds-connectors`
//! owns its schema.

use crate::app_store::AppStore;
use crate::error::{MetadataError, MetadataResult};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionFolder {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredConnection {
    pub id: String,
    pub name: String,
    pub folder_id: Option<String>,
    pub driver: String,
    pub config: serde_json::Value,
    pub credential_ref: Option<String>,
    /// `none`, `os` or `file`.
    pub credential_store: String,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_connected_at: Option<String>,
}

impl StoredConnection {
    /// A new, unsaved profile with a fresh id.
    pub fn new(
        name: impl Into<String>,
        driver: impl Into<String>,
        config: serde_json::Value,
    ) -> Self {
        let now = now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            folder_id: None,
            driver: driver.into(),
            config,
            credential_ref: None,
            credential_store: "none".into(),
            color: None,
            favorite: false,
            tags: Vec::new(),
            description: String::new(),
            created_at: now.clone(),
            updated_at: now,
            last_connected_at: None,
        }
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

const CONN_COLS: &str = "id, name, folder_id, driver, config, credential_ref, credential_store, \
     color, favorite, tags, description, created_at, updated_at, last_connected_at";

fn conn_from_row(r: &Row<'_>) -> rusqlite::Result<(StoredConnection, String, String)> {
    Ok((
        StoredConnection {
            id: r.get(0)?,
            name: r.get(1)?,
            folder_id: r.get(2)?,
            driver: r.get(3)?,
            config: serde_json::Value::Null,
            credential_ref: r.get(5)?,
            credential_store: r.get(6)?,
            color: r.get(7)?,
            favorite: r.get::<_, i64>(8)? != 0,
            tags: Vec::new(),
            description: r.get(10)?,
            created_at: r.get(11)?,
            updated_at: r.get(12)?,
            last_connected_at: r.get(13)?,
        },
        r.get(4)?,
        r.get(9)?,
    ))
}

fn finish(raw: (StoredConnection, String, String)) -> MetadataResult<StoredConnection> {
    let (mut c, config, tags) = raw;
    c.config = serde_json::from_str(&config)?;
    c.tags = serde_json::from_str(&tags)?;
    Ok(c)
}

fn check_store(kind: &str) -> MetadataResult<()> {
    match kind {
        "none" | "os" | "file" => Ok(()),
        other => Err(MetadataError::Invalid(format!(
            "unknown credential store `{other}`"
        ))),
    }
}

fn check_name(name: &str) -> MetadataResult<()> {
    if name.trim().is_empty() {
        return Err(MetadataError::Invalid("a name is required".into()));
    }
    Ok(())
}

impl AppStore {
    // ---- folders ---------------------------------------------------------

    pub fn list_connection_folders(&self) -> MetadataResult<Vec<ConnectionFolder>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, parent_id, sort_order FROM connection_folders
             ORDER BY sort_order, name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ConnectionFolder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    sort_order: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_connection_folder(
        &self,
        name: &str,
        parent_id: Option<&str>,
    ) -> MetadataResult<ConnectionFolder> {
        check_name(name)?;
        if let Some(p) = parent_id {
            self.require_folder(p)?;
        }
        let f = ConnectionFolder {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.trim().to_string(),
            parent_id: parent_id.map(str::to_string),
            sort_order: 0,
        };
        self.conn.execute(
            "INSERT INTO connection_folders (id, name, parent_id, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![f.id, f.name, f.parent_id, f.sort_order, now()],
        )?;
        Ok(f)
    }

    pub fn rename_connection_folder(&self, id: &str, name: &str) -> MetadataResult<()> {
        check_name(name)?;
        let n = self.conn.execute(
            "UPDATE connection_folders SET name = ?2 WHERE id = ?1",
            params![id, name.trim()],
        )?;
        if n == 0 {
            return Err(MetadataError::NotFound("the folder".into()));
        }
        Ok(())
    }

    /// Move a folder under another folder (or to the top level). Refuses to
    /// create a cycle.
    pub fn move_connection_folder(&self, id: &str, new_parent: Option<&str>) -> MetadataResult<()> {
        self.require_folder(id)?;
        if let Some(p) = new_parent {
            self.require_folder(p)?;
            // Walk up from the new parent; reaching `id` would make a cycle.
            let mut cur = Some(p.to_string());
            while let Some(c) = cur {
                if c == id {
                    return Err(MetadataError::Invalid(
                        "a folder cannot be moved into itself or one of its sub-folders".into(),
                    ));
                }
                cur = self
                    .conn
                    .query_row(
                        "SELECT parent_id FROM connection_folders WHERE id = ?1",
                        [&c],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten();
            }
        }
        self.conn.execute(
            "UPDATE connection_folders SET parent_id = ?2 WHERE id = ?1",
            params![id, new_parent],
        )?;
        Ok(())
    }

    /// Delete a folder. Its sub-folders and connections move to its parent:
    /// deleting a folder never deletes a connection.
    pub fn delete_connection_folder(&mut self, id: &str) -> MetadataResult<()> {
        let parent: Option<String> = self
            .conn
            .query_row(
                "SELECT parent_id FROM connection_folders WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| MetadataError::NotFound("the folder".into()))?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE connection_folders SET parent_id = ?2 WHERE parent_id = ?1",
            params![id, parent],
        )?;
        tx.execute(
            "UPDATE connections SET folder_id = ?2 WHERE folder_id = ?1",
            params![id, parent],
        )?;
        tx.execute("DELETE FROM connection_folders WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    fn require_folder(&self, id: &str) -> MetadataResult<()> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM connection_folders WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        found
            .map(|_| ())
            .ok_or_else(|| MetadataError::NotFound("the folder".into()))
    }

    // ---- connections -------------------------------------------------------

    pub fn list_connections(&self) -> MetadataResult<Vec<StoredConnection>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {CONN_COLS} FROM connections ORDER BY name COLLATE NOCASE"
        ))?;
        let raw = stmt
            .query_map([], conn_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(finish).collect()
    }

    pub fn get_connection(&self, id: &str) -> MetadataResult<StoredConnection> {
        let raw = self
            .conn
            .query_row(
                &format!("SELECT {CONN_COLS} FROM connections WHERE id = ?1"),
                [id],
                conn_from_row,
            )
            .optional()?
            .ok_or_else(|| MetadataError::NotFound("the connection".into()))?;
        finish(raw)
    }

    /// Insert or update a profile (keyed by `id`). `updated_at` is set here.
    pub fn save_connection(&self, c: &StoredConnection) -> MetadataResult<StoredConnection> {
        check_name(&c.name)?;
        check_store(&c.credential_store)?;
        if c.credential_store != "none" && c.credential_ref.is_none() {
            return Err(MetadataError::Invalid(
                "a saved credential needs a credential reference".into(),
            ));
        }
        if let Some(f) = &c.folder_id {
            self.require_folder(f)?;
        }
        let mut c = c.clone();
        c.name = c.name.trim().to_string();
        c.updated_at = now();
        self.conn.execute(
            &format!(
                "INSERT INTO connections ({CONN_COLS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name, folder_id = excluded.folder_id,
                    driver = excluded.driver, config = excluded.config,
                    credential_ref = excluded.credential_ref,
                    credential_store = excluded.credential_store,
                    color = excluded.color, favorite = excluded.favorite,
                    tags = excluded.tags, description = excluded.description,
                    updated_at = excluded.updated_at"
            ),
            params![
                c.id,
                c.name,
                c.folder_id,
                c.driver,
                serde_json::to_string(&c.config)?,
                c.credential_ref,
                c.credential_store,
                c.color,
                c.favorite as i64,
                serde_json::to_string(&c.tags)?,
                c.description,
                c.created_at,
                c.updated_at,
                c.last_connected_at,
            ],
        )?;
        Ok(c)
    }

    /// Remove a profile. The caller deletes its vault entry.
    pub fn delete_connection(&self, id: &str) -> MetadataResult<()> {
        let n = self
            .conn
            .execute("DELETE FROM connections WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(MetadataError::NotFound("the connection".into()));
        }
        Ok(())
    }

    pub fn mark_connection_used(&self, id: &str) -> MetadataResult<()> {
        self.conn.execute(
            "UPDATE connections SET last_connected_at = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        Ok(())
    }

    /// Next free "Name (copy)", "Name (copy 2)"... among existing profiles.
    pub fn unique_connection_name(&self, base: &str) -> MetadataResult<String> {
        let taken: std::collections::HashSet<String> = self
            .list_connections()?
            .into_iter()
            .map(|c| c.name)
            .collect();
        if !taken.contains(base) {
            return Ok(base.to_string());
        }
        for i in 1.. {
            let candidate = if i == 1 {
                format!("{base} (copy)")
            } else {
                format!("{base} (copy {i})")
            };
            if !taken.contains(&candidate) {
                return Ok(candidate);
            }
        }
        unreachable!("an unbounded range always yields a free name")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, AppStore) {
        let dir = tempfile::tempdir().expect("tmp");
        let (s, _) = AppStore::open(&dir.path().join("app.sqlite"), dir.path()).expect("open");
        (dir, s)
    }

    #[test]
    fn connection_crud() {
        let (_d, s) = store();
        let mut c = StoredConnection::new(
            "Prod",
            "postgres",
            serde_json::json!({"host": "db", "port": 5432}),
        );
        c.tags = vec!["prod".into()];
        c.favorite = true;
        let saved = s.save_connection(&c).expect("save");
        let got = s.get_connection(&c.id).expect("get");
        assert_eq!(got, saved);
        assert_eq!(got.config["port"], 5432);

        c.name = "  Production ".into();
        s.save_connection(&c).expect("update");
        assert_eq!(s.get_connection(&c.id).expect("get").name, "Production");
        assert_eq!(s.list_connections().expect("list").len(), 1);

        assert_eq!(
            s.unique_connection_name("Production").expect("n"),
            "Production (copy)"
        );
        assert_eq!(s.unique_connection_name("Other").expect("n"), "Other");

        // A saved credential must carry a reference; unknown stores are refused.
        c.credential_store = "os".into();
        assert!(s.save_connection(&c).is_err());
        c.credential_store = "cloud".into();
        c.credential_ref = Some("hds-x".into());
        assert!(s.save_connection(&c).is_err());

        s.mark_connection_used(&c.id).expect("touch");
        assert!(
            s.get_connection(&c.id)
                .expect("get")
                .last_connected_at
                .is_some()
        );
        s.delete_connection(&c.id).expect("delete");
        assert!(matches!(
            s.get_connection(&c.id),
            Err(MetadataError::NotFound(_))
        ));
    }

    #[test]
    fn folders_nest_move_and_delete_without_losing_connections() {
        let (_d, mut s) = store();
        let a = s.create_connection_folder("A", None).expect("a");
        let b = s.create_connection_folder("B", Some(&a.id)).expect("b");
        let c = s.create_connection_folder("C", Some(&b.id)).expect("c");
        assert!(s.create_connection_folder(" ", None).is_err());
        assert!(s.create_connection_folder("X", Some("missing")).is_err());

        // Cycles are refused.
        assert!(s.move_connection_folder(&a.id, Some(&c.id)).is_err());
        assert!(s.move_connection_folder(&a.id, Some(&a.id)).is_err());

        let mut conn = StoredConnection::new("In B", "sqlite", serde_json::json!({}));
        conn.folder_id = Some(b.id.clone());
        s.save_connection(&conn).expect("save");

        s.delete_connection_folder(&b.id).expect("delete b");
        let folders = s.list_connection_folders().expect("list");
        assert_eq!(folders.len(), 2);
        let moved = folders.iter().find(|f| f.id == c.id).expect("c");
        assert_eq!(moved.parent_id.as_deref(), Some(a.id.as_str()));
        assert_eq!(
            s.get_connection(&conn.id)
                .expect("get")
                .folder_id
                .as_deref(),
            Some(a.id.as_str())
        );

        s.rename_connection_folder(&a.id, "Renamed")
            .expect("rename");
        s.move_connection_folder(&c.id, None).expect("to top");
        s.delete_connection_folder(&a.id).expect("delete a");
        assert_eq!(s.get_connection(&conn.id).expect("get").folder_id, None);
    }
}
