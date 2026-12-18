//! Datasets, saved queries and query history stored in a project.

use crate::error::{ProjectError, ProjectResult};
use crate::project::Project;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dataset {
    pub id: String,
    pub name: String,
    pub source_path: String,
    pub format: String,
    pub description: String,
    pub added_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    pub sql: String,
    pub target: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryHistoryEntry {
    pub id: i64,
    pub sql: String,
    pub target: String,
    pub started_at: String,
    pub duration_ms: i64,
    pub row_count: Option<i64>,
    pub status: String,
    pub error: Option<String>,
}

impl Project {
    // ---- datasets --------------------------------------------------------

    /// Register a file dataset (idempotent per path). Returns the dataset.
    pub fn add_dataset(
        &self,
        name: &str,
        source_path: &str,
        format: &str,
    ) -> ProjectResult<Dataset> {
        let now = chrono::Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO datasets (id, name, source_path, format, added_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source_path) DO UPDATE SET name = excluded.name, format = excluded.format",
            params![id, name, source_path, format, now],
        )?;
        self.datasets()?
            .into_iter()
            .find(|d| d.source_path == source_path)
            .ok_or_else(|| ProjectError::NotFound(source_path.to_string()))
    }

    pub fn datasets(&self) -> ProjectResult<Vec<Dataset>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, source_path, format, description, added_at FROM datasets ORDER BY name",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Dataset {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    source_path: r.get(2)?,
                    format: r.get(3)?,
                    description: r.get(4)?,
                    added_at: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Removes the dataset reference; the underlying file is never touched.
    pub fn remove_dataset(&self, id: &str) -> ProjectResult<()> {
        let n = self
            .conn
            .execute("DELETE FROM datasets WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(ProjectError::NotFound(format!("dataset {id}")));
        }
        Ok(())
    }

    // ---- saved queries ---------------------------------------------------

    pub fn save_query(&self, name: &str, sql: &str, target: &str) -> ProjectResult<SavedQuery> {
        let now = chrono::Utc::now().to_rfc3339();
        let q = SavedQuery {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.trim().to_string(),
            sql: sql.to_string(),
            target: target.to_string(),
            description: String::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        if q.name.is_empty() {
            return Err(ProjectError::EmptyName);
        }
        self.conn.execute(
            "INSERT INTO saved_queries (id, name, sql, target, description, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                q.id,
                q.name,
                q.sql,
                q.target,
                q.description,
                q.created_at,
                q.updated_at
            ],
        )?;
        Ok(q)
    }

    pub fn update_query(&self, id: &str, name: &str, sql: &str) -> ProjectResult<()> {
        let n = self.conn.execute(
            "UPDATE saved_queries SET name = ?2, sql = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, name.trim(), sql, chrono::Utc::now().to_rfc3339()],
        )?;
        if n == 0 {
            return Err(ProjectError::NotFound(format!("query {id}")));
        }
        Ok(())
    }

    pub fn delete_query(&self, id: &str) -> ProjectResult<()> {
        let n = self
            .conn
            .execute("DELETE FROM saved_queries WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(ProjectError::NotFound(format!("query {id}")));
        }
        Ok(())
    }

    pub fn saved_queries(&self) -> ProjectResult<Vec<SavedQuery>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, sql, target, description, created_at, updated_at
             FROM saved_queries ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SavedQuery {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    sql: r.get(2)?,
                    target: r.get(3)?,
                    description: r.get(4)?,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---- history ---------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn record_history(
        &self,
        sql: &str,
        target: &str,
        started_at: &str,
        duration_ms: i64,
        row_count: Option<i64>,
        status: &str,
        error: Option<&str>,
    ) -> ProjectResult<()> {
        self.conn.execute(
            "INSERT INTO query_history (sql, target, started_at, duration_ms, row_count, status, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![sql, target, started_at, duration_ms, row_count, status, error],
        )?;
        Ok(())
    }

    /// Delete every history entry. Returns how many were removed. Saved
    /// queries are not touched.
    pub fn clear_history(&self) -> ProjectResult<usize> {
        Ok(self.conn.execute("DELETE FROM query_history", [])?)
    }

    pub fn history(&self, limit: u32) -> ProjectResult<Vec<QueryHistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, sql, target, started_at, duration_ms, row_count, status, error
             FROM query_history ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(QueryHistoryEntry {
                    id: r.get(0)?,
                    sql: r.get(1)?,
                    target: r.get(2)?,
                    started_at: r.get(3)?,
                    duration_ms: r.get(4)?,
                    row_count: r.get(5)?,
                    status: r.get(6)?,
                    error: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_history_and_datasets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = Project::create(&dir.path().join("q"), "Q").expect("create");

        let q = p
            .save_query("Top customers", "SELECT 1", "local-duckdb")
            .expect("save");
        p.update_query(&q.id, "Top customers v2", "SELECT 2")
            .expect("update");
        let all = p.saved_queries().expect("list");
        assert_eq!(all[0].sql, "SELECT 2");
        p.delete_query(&q.id).expect("delete");
        assert!(p.delete_query(&q.id).is_err());

        p.record_history(
            "SELECT 1",
            "local-duckdb",
            "2026-01-01T00:00:00Z",
            3,
            Some(1),
            "ok",
            None,
        )
        .expect("ok");
        p.record_history(
            "SELEC",
            "local-duckdb",
            "2026-01-01T00:00:01Z",
            1,
            None,
            "error",
            Some("syntax"),
        )
        .expect("err");
        let h = p.history(10).expect("history");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].status, "error");
        let q2 = p.save_query("kept", "SELECT 3", "conn-1").expect("save");
        assert_eq!(p.clear_history().expect("clear"), 2);
        assert!(p.history(10).expect("history").is_empty());
        assert_eq!(p.saved_queries().expect("list")[0].id, q2.id);
        assert_eq!(p.saved_queries().expect("list")[0].target, "conn-1");

        let d1 = p
            .add_dataset("orders", "/data/orders.csv", "csv")
            .expect("add");
        let d2 = p
            .add_dataset("orders renamed", "/data/orders.csv", "csv")
            .expect("re-add");
        assert_eq!(d1.id, d2.id, "same path is the same dataset");
        assert_eq!(p.datasets().expect("list").len(), 1);
        let report = p.check_integrity().expect("check");
        assert_eq!(
            report.issues.len(),
            1,
            "missing source is reported, not deleted"
        );
        p.remove_dataset(&d1.id).expect("remove");
    }
}
