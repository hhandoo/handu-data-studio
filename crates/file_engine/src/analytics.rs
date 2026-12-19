//! Ad-hoc SQL over local files with DuckDB.
//!
//! ```sql
//! SELECT customer_id, COUNT(*) AS orders, SUM(amount) AS total_revenue
//! FROM read_csv_auto('orders.csv')
//! GROUP BY customer_id ORDER BY total_revenue DESC;
//! ```
//!
//! Results are streamed chunk by chunk and collection stops at `max_rows`, so
//! a query over a billion-row file does not exhaust memory.

use crate::cells::{RowSet, append_batch, columns_from_schema};
use crate::error::{FileEngineError, FileEngineResult};
use crate::sql_text::split_statements;
use duckdb::Connection;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;

pub use duckdb::InterruptHandle;

/// Settings applied to every DuckDB connection the application creates.
///
/// Extension autoinstall/autoload are disabled so a query can never trigger
/// a download, and the configuration is then locked so SQL cannot turn them
/// back on.
pub const SAFE_SETTINGS: &str = "
    SET autoinstall_known_extensions = false;
    SET autoload_known_extensions = false;
    SET allow_community_extensions = false;
    SET lock_configuration = true;
";

/// Statements that manage DuckDB extensions. `INSTALL` downloads from the
/// network, so all of them are refused: Parquet and JSON are compiled in and
/// nothing else is loaded at runtime.
pub fn check_statement_allowed(stmt: &str) -> FileEngineResult<()> {
    let kw = crate::sql_text::leading_keyword(stmt);
    let lowered = stmt.trim_start().to_ascii_lowercase();
    let blocked = matches!(kw.as_str(), "install" | "load" | "force")
        || (kw == "update" && lowered.split_whitespace().nth(1) == Some("extensions"));
    if blocked {
        return Err(FileEngineError::Query(
            "installing or loading DuckDB extensions is disabled: handu Data Studio never downloads \
             code at runtime. Parquet and JSON support are built in."
                .into(),
        ));
    }
    Ok(())
}

/// Open an in-memory DuckDB with the safe settings applied.
pub fn open_engine() -> FileEngineResult<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(SAFE_SETTINGS)?;
    Ok(conn)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryOutcome {
    pub result: RowSet,
    /// More rows existed beyond `max_rows`.
    pub truncated: bool,
    pub statements_executed: u32,
    pub elapsed_ms: u64,
}

/// Run `sql` (one statement) and collect at most `max_rows` rows.
pub fn collect(conn: &Connection, sql: &str, max_rows: usize) -> FileEngineResult<(RowSet, bool)> {
    let mut stmt = conn.prepare(sql)?;
    let mut stream = stmt.stream_arrow([])?;
    let mut out = RowSet {
        columns: columns_from_schema(&stream.get_schema()),
        rows: Vec::new(),
    };
    let mut truncated = false;
    for batch in stream.by_ref() {
        let batch = batch?;
        let remaining = max_rows - out.rows.len();
        let added = append_batch(&batch, &mut out, remaining);
        if added < batch.num_rows() {
            truncated = true;
            break;
        }
        if out.rows.len() == max_rows {
            // Peek: is there anything more?
            truncated = stream.any(|b| b.map(|b| b.num_rows() > 0).unwrap_or(false));
            break;
        }
    }
    Ok((out, truncated))
}

/// A long-lived analytics session (one DuckDB connection).
pub struct AnalyticsSession {
    conn: Connection,
}

impl AnalyticsSession {
    pub fn new() -> FileEngineResult<Self> {
        Ok(Self {
            conn: open_engine()?,
        })
    }

    /// Start loading rows into the temporary table for `key`
    /// ([`crate::stage::table_name`]); see [`crate::stage`].
    pub fn stage(&self, key: &str) -> crate::stage::Stager<'_> {
        crate::stage::Stager::new(&self.conn, key)
    }

    /// Whether the table for `key` was loaded with this `fingerprint`.
    pub fn is_staged(&self, key: &str, fingerprint: &str) -> FileEngineResult<bool> {
        crate::stage::is_staged(&self.conn, key, fingerprint)
    }

    pub fn interrupt_handle(&self) -> Arc<InterruptHandle> {
        self.conn.interrupt_handle()
    }

    /// Execute a script. Every statement runs in order; rows of the last
    /// statement are returned.
    pub fn run(&self, sql: &str, max_rows: usize) -> FileEngineResult<QueryOutcome> {
        let started = Instant::now();
        let statements = split_statements(sql);
        let Some((last, rest)) = statements.split_last() else {
            return Err(FileEngineError::Query("nothing to execute".into()));
        };
        for s in &statements {
            check_statement_allowed(s)?;
        }
        for s in rest {
            self.conn.execute_batch(s)?;
        }
        let (result, truncated) = collect(&self.conn, last, max_rows.max(1))?;
        Ok(QueryOutcome {
            result,
            truncated,
            statements_executed: statements.len() as u32,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Export the full result of a single row-returning statement (no row
    /// limit: DuckDB streams it straight to the file).
    pub fn export(
        &self,
        sql: &str,
        dest: &std::path::Path,
        format: crate::export::ExportFormat,
        overwrite: bool,
    ) -> FileEngineResult<crate::export::ExportOutcome> {
        let statements = split_statements(sql);
        let [stmt] = statements.as_slice() else {
            return Err(FileEngineError::Query(
                "export needs exactly one query; select the statement to export".into(),
            ));
        };
        check_statement_allowed(stmt)?;
        if !crate::sql_text::is_row_returning(stmt) {
            return Err(FileEngineError::Query(
                "only queries that return rows (SELECT, WITH, VALUES, …) can be exported".into(),
            ));
        }
        let body = stmt.trim().trim_end_matches(';');
        crate::export::copy_select(&self.conn, body, dest, format, overwrite)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_queries_over_csv_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let csv = dir.path().join("orders.csv");
        std::fs::write(&csv, "customer_id,amount\n1,10.5\n2,3\n1,4.5\n").expect("write");
        let s = AnalyticsSession::new().expect("session");
        let sql = format!(
            "SELECT customer_id, COUNT(*) AS orders, SUM(amount) AS total_revenue
             FROM read_csv_auto({}) GROUP BY customer_id ORDER BY total_revenue DESC;",
            crate::sql_text::quote_literal(&csv.display().to_string())
        );
        let out = s.run(&sql, 100).expect("run");
        assert_eq!(out.result.columns.len(), 3);
        assert_eq!(out.result.rows[0][0].as_deref(), Some("1"));
        assert_eq!(out.result.rows[0][2].as_deref(), Some("15.0"));
        assert!(!out.truncated);
    }

    #[test]
    fn caps_rows_and_reports_truncation() {
        let s = AnalyticsSession::new().expect("session");
        let out = s.run("SELECT * FROM range(1000000)", 50).expect("run");
        assert_eq!(out.result.rows.len(), 50);
        assert!(out.truncated);
        let exact = s.run("SELECT * FROM range(50)", 50).expect("run");
        assert!(!exact.truncated);
    }

    #[test]
    fn multi_statement_scripts_and_nulls() {
        let s = AnalyticsSession::new().expect("session");
        let out = s
            .run("CREATE TABLE t(a INT, b VARCHAR); INSERT INTO t VALUES (1, NULL), (2, 'x'); SELECT * FROM t ORDER BY a", 10)
            .expect("run");
        assert_eq!(out.statements_executed, 3);
        assert_eq!(out.result.rows[0][1], None);
        assert_eq!(out.result.columns[1].data_type, "VARCHAR");
    }

    #[test]
    fn errors_are_reported_not_panicked() {
        let s = AnalyticsSession::new().expect("session");
        assert!(matches!(
            s.run("SELEC 1", 10),
            Err(FileEngineError::Query(_))
        ));
        assert!(
            s.run("SELECT * FROM read_csv_auto('/no/such/file.csv')", 10)
                .is_err()
        );
        assert!(s.run("  -- only a comment", 10).is_err());
    }

    #[test]
    fn extensions_are_never_auto_installed() {
        let s = AnalyticsSession::new().expect("session");
        // httpfs is not compiled in and must not be downloaded on demand.
        assert!(
            s.run(
                "SELECT * FROM read_csv_auto('https://example.com/x.csv')",
                1
            )
            .is_err()
        );
        for sql in [
            "SELECT * FROM read_csv('https://example.com/x.csv')",
            "SELECT * FROM 'https://example.com/x.parquet'",
            "INSTALL httpfs",
            "  -- comment\n  install httpfs from 'https://example.com'",
            "LOAD httpfs",
            "FORCE INSTALL httpfs",
            "UPDATE EXTENSIONS",
            "SET autoinstall_known_extensions = true",
            "SELECT 1; INSTALL httpfs",
        ] {
            let r = s.run(sql, 1);
            assert!(r.is_err(), "{sql} must fail without network access");
        }
    }

    #[test]
    fn missing_extension_after_successful_query_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let csv = dir.path().join("p.csv");
        std::fs::write(&csv, "id,score\n1,5\n2,7\n").expect("write");
        let s = AnalyticsSession::new().expect("session");
        let ok = s
            .run(
                &format!(
                    "SELECT count(*) AS n, max(score) AS m FROM read_csv_auto('{}')",
                    csv.display()
                ),
                10_000,
            )
            .expect("query");
        assert_eq!(
            ok.result.rows,
            vec![vec![Some("2".to_string()), Some("7".to_string())]]
        );
        for _ in 0..3 {
            assert!(
                s.run(
                    "SELECT * FROM read_csv('https://example.com/x.csv')",
                    10_000
                )
                .is_err()
            );
        }
        // The session is still usable afterwards.
        assert!(s.run("SELECT 1", 10).is_ok());
    }

    #[test]
    fn exports_full_query_results_beyond_display_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = AnalyticsSession::new().expect("session");
        let dest = dir.path().join("big.parquet");
        let out = s
            .export(
                "SELECT range AS id FROM range(25000);",
                &dest,
                crate::export::ExportFormat::Parquet,
                false,
            )
            .expect("export");
        assert_eq!(out.rows, 25_000);
        let back = s
            .run(
                &format!(
                    "SELECT count(*), max(id) FROM read_parquet('{}')",
                    dest.display()
                ),
                1,
            )
            .expect("read back");
        assert_eq!(
            back.result.rows[0],
            vec![Some("25000".into()), Some("24999".into())]
        );
        assert!(
            s.export(
                "SELECT 1; SELECT 2",
                &dest,
                crate::export::ExportFormat::Csv,
                true
            )
            .is_err()
        );
        assert!(
            s.export(
                "CREATE TABLE t (a INT)",
                &dest,
                crate::export::ExportFormat::Csv,
                true
            )
            .is_err()
        );
    }

    #[test]
    fn interrupt_cancels_long_query() {
        let s = AnalyticsSession::new().expect("session");
        let h = s.interrupt_handle();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            h.interrupt();
        });
        let r = s.run(
            "SELECT count(*) FROM range(100000000000) a WHERE a % 7 = 3",
            10,
        );
        t.join().expect("join");
        assert!(r.is_err(), "query should have been interrupted");
    }
}
