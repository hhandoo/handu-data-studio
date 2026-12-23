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

/// Stops the running query of a session. For an [`AnalyticsSession`] it
/// also stops the query of its confined session
/// ([`AnalyticsSession::confined`]), so cancelling a recipe run works
/// whichever of the two runs it.
pub struct InterruptHandle {
    own: Arc<duckdb::InterruptHandle>,
    confined: parking_lot::Mutex<Option<Arc<duckdb::InterruptHandle>>>,
}

impl InterruptHandle {
    pub(crate) fn new(own: Arc<duckdb::InterruptHandle>) -> Self {
        Self {
            own,
            confined: parking_lot::Mutex::new(None),
        }
    }

    /// Interrupt the query running now, if any.
    pub fn interrupt(&self) {
        self.own.interrupt();
        if let Some(c) = self.confined.lock().as_ref() {
            c.interrupt();
        }
    }
}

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
            "installing or loading DuckDB extensions is disabled: handuFORGE never downloads \
             code at runtime. Parquet and JSON support are built in."
                .into(),
        ));
    }
    Ok(())
}

/// How DuckDB's own parser reads a text.
enum Reading {
    /// This many SELECT-like statements.
    Queries(usize),
    /// At least one statement that is not a query.
    NotOnlyQueries,
    /// A syntax error: DuckDB refuses to run any of it.
    Invalid,
}

fn duckdb_reading(conn: &Connection, sql: &str) -> FileEngineResult<Reading> {
    let json: String =
        conn.query_row("SELECT json_serialize_sql(?::VARCHAR)", [sql], |r| r.get(0))?;
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|e| FileEngineError::Query(format!("could not read DuckDB's parse: {e}")))?;
    if value["error"].as_bool() == Some(true) {
        let message = value["error_message"].as_str().unwrap_or_default();
        return Ok(if message.starts_with("Only SELECT statements") {
            Reading::NotOnlyQueries
        } else {
            Reading::Invalid
        });
    }
    Ok(Reading::Queries(
        value["statements"].as_array().map_or(0, Vec::len),
    ))
}

/// Refuse a statement that DuckDB would read as more than one.
///
/// The application splits scripts itself ([`split_statements`]) to check
/// and run each statement, and DuckDB runs every statement in the text it
/// is given. This asks DuckDB's own parser so a lexical difference (a
/// comment, a quote) can never hide a second statement. A text that reads
/// as a query to the splitter must be exactly one query to DuckDB; any other
/// statement must not be several queries. A syntax error is left for DuckDB
/// to report: it then runs nothing.
pub fn check_single_statement(conn: &Connection, stmt: &str) -> FileEngineResult<()> {
    let hidden = || {
        FileEngineError::Query(
            "DuckDB reads more than one statement here: check the comments and quotes, and run \
             one statement at a time"
                .into(),
        )
    };
    match duckdb_reading(conn, stmt)? {
        Reading::Queries(0 | 1) | Reading::Invalid => Ok(()),
        Reading::Queries(_) => Err(hidden()),
        Reading::NotOnlyQueries if crate::sql_text::is_row_returning(stmt) => Err(hidden()),
        Reading::NotOnlyQueries => Ok(()),
    }
}

/// Refuse `query` unless DuckDB's parser reads it as exactly one query
/// (or cannot parse it at all, in which case DuckDB will run none of it).
/// Needs no connection of the caller's: it uses a private in-memory DuckDB
/// that only parses.
pub fn check_single_query(query: &str) -> FileEngineResult<()> {
    static PARSER: std::sync::OnceLock<std::sync::Mutex<Option<Connection>>> =
        std::sync::OnceLock::new();
    let lock = PARSER.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = lock
        .lock()
        .map_err(|_| FileEngineError::Query("the SQL parser is unavailable".into()))?;
    if guard.is_none() {
        *guard = Some(open_engine()?);
    }
    let Some(conn) = guard.as_ref() else {
        return Err(FileEngineError::Query(
            "the SQL parser is unavailable".into(),
        ));
    };
    match duckdb_reading(conn, query)? {
        Reading::Queries(1) | Reading::Invalid => Ok(()),
        _ => Err(FileEngineError::Query(
            "DuckDB does not read this as a single query: check the comments and quotes".into(),
        )),
    }
}

/// Run one statement that returns no rows, after [`check_single_statement`].
pub fn execute_one(conn: &Connection, stmt: &str) -> FileEngineResult<()> {
    check_single_statement(conn, stmt)?;
    conn.execute_batch(stmt)?;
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
    check_single_statement(conn, sql)?;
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

/// The confined session handed out by [`AnalyticsSession::confined`]; it
/// is locked while held.
pub type ConfinedSession<'a> = parking_lot::MappedMutexGuard<'a, AnalyticsSession>;

/// A long-lived analytics session (one DuckDB connection).
pub struct AnalyticsSession {
    conn: Connection,
    interrupt: Arc<InterruptHandle>,
    /// The private scratch folder of a confined session: the only folder
    /// its DuckDB may write to (see [`crate::confined`]).
    scratch: Option<tempfile::TempDir>,
    /// The confined session handed out by [`AnalyticsSession::confined`].
    confined: parking_lot::Mutex<Option<Box<ConfinedChild>>>,
}

struct ConfinedChild {
    files: Vec<String>,
    session: AnalyticsSession,
}

impl AnalyticsSession {
    pub fn new() -> FileEngineResult<Self> {
        Ok(Self::with(open_engine()?, None))
    }

    fn with(conn: Connection, scratch: Option<tempfile::TempDir>) -> Self {
        Self {
            interrupt: Arc::new(InterruptHandle::new(conn.interrupt_handle())),
            conn,
            scratch,
            confined: parking_lot::Mutex::new(None),
        }
    }

    /// A session that can open only `files` (those that pass
    /// [`crate::check_local_path`]) and its own scratch folder: for SQL
    /// that comes from someone else, such as a shared recipe. See
    /// [`crate::confined`].
    pub fn new_confined(files: &[std::path::PathBuf]) -> FileEngineResult<Self> {
        let (conn, scratch) = crate::confined::open(&crate::confined::allowed_files(files), None)?;
        Ok(Self::with(conn, Some(scratch)))
    }

    /// Whether this session's DuckDB can open only the files it was given.
    pub fn is_confined(&self) -> bool {
        self.scratch.is_some()
    }

    /// The confined session of this session for `files`: one that can open
    /// only those files (see [`AnalyticsSession::new_confined`]). It is kept
    /// and reused while `files` stay the same, so tables loaded into it stay
    /// loaded; for other files a new one replaces it. Interrupting this
    /// session also interrupts it.
    pub fn confined(&self, files: &[std::path::PathBuf]) -> FileEngineResult<ConfinedSession<'_>> {
        let files = crate::confined::allowed_files(files);
        let mut guard = self.confined.lock();
        if guard.as_ref().is_none_or(|c| c.files != files) {
            *guard = None;
            *self.interrupt.confined.lock() = None;
            let (conn, scratch) = crate::confined::open(&files, None)?;
            let session = Self::with(conn, Some(scratch));
            *self.interrupt.confined.lock() = Some(session.interrupt.own.clone());
            *guard = Some(Box::new(ConfinedChild { files, session }));
        }
        parking_lot::MutexGuard::try_map(guard, |g| g.as_mut().map(|c| &mut c.session))
            .map_err(|_| FileEngineError::Query("the confined session is unavailable".into()))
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

    /// Refuse `sql` when it names a network or device path, before DuckDB
    /// binds any of it: for SQL that may come from someone else but runs
    /// with this session's full file access, such as a pipeline's local SQL
    /// and Copy activities. See [`crate::sql_guard::check_unconfined`].
    pub fn check_unconfined(&self, sql: &str) -> FileEngineResult<()> {
        crate::sql_guard::check_unconfined(&self.conn, sql)
    }

    pub fn interrupt_handle(&self) -> Arc<InterruptHandle> {
        self.interrupt.clone()
    }

    /// Execute a script. Every statement runs in order; rows of the last
    /// statement are returned.
    pub fn run(&self, sql: &str, max_rows: usize) -> FileEngineResult<QueryOutcome> {
        self.run_checked(sql, max_rows, false)
    }

    /// [`AnalyticsSession::run`] for a script that may come from someone
    /// else but runs with this session's full file access, such as a
    /// pipeline's local SQL: every statement is checked with
    /// [`crate::sql_guard::check_unconfined_statement`] before any runs, and
    /// again just before it runs, against the catalogue as the statements
    /// before it left it (a statement can attach a database or create a
    /// view or macro that a later one reads).
    pub fn run_unconfined(&self, sql: &str, max_rows: usize) -> FileEngineResult<QueryOutcome> {
        self.run_checked(sql, max_rows, true)
    }

    fn run_checked(
        &self,
        sql: &str,
        max_rows: usize,
        unconfined: bool,
    ) -> FileEngineResult<QueryOutcome> {
        let started = Instant::now();
        let statements = split_statements(sql);
        let Some((last, rest)) = statements.split_last() else {
            return Err(FileEngineError::Query("nothing to execute".into()));
        };
        for s in &statements {
            check_statement_allowed(s)?;
            if self.is_confined() {
                crate::sql_guard::check(&self.conn, s)?;
            }
            if unconfined {
                crate::sql_guard::check_unconfined_statement(&self.conn, s)?;
            }
        }
        for s in rest {
            if unconfined {
                crate::sql_guard::check_unconfined_statement(&self.conn, s)?;
            }
            execute_one(&self.conn, s)?;
        }
        if unconfined {
            crate::sql_guard::check_unconfined_statement(&self.conn, last)?;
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
        check_single_statement(&self.conn, body)?;
        if self.is_confined() {
            crate::sql_guard::check(&self.conn, body)?;
        }
        match &self.scratch {
            Some(scratch) => {
                crate::confined::export(&self.conn, scratch.path(), body, dest, format, overwrite)
            }
            None => crate::export::copy_select(&self.conn, body, dest, format, overwrite),
        }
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
    fn duckdb_decides_what_one_statement_is() {
        let s = AnalyticsSession::new().expect("session");
        let c = &s.conn;
        assert!(check_single_statement(c, "SELECT 1").is_ok());
        assert!(check_single_statement(c, "CREATE TABLE x AS SELECT 1").is_ok());
        assert!(
            check_single_statement(c, "SELECT 1 FROM nowhere WHERE").is_ok(),
            "DuckDB reports it"
        );
        assert!(check_single_statement(c, "SELECT 1; SELECT 2").is_err());
        // Looks like a query, but DuckDB reads a second statement after it.
        assert!(check_single_statement(c, "SELECT 1; CREATE TABLE y AS SELECT 1").is_err());
        assert!(check_single_query("FROM range(3)").is_ok());
        assert!(check_single_query("SELECT 1; SELECT 2").is_err());
        assert!(check_single_query("CREATE TABLE z AS SELECT 1").is_err());
        // Nothing ran: collect and export refuse before DuckDB executes.
        let dir = tempfile::tempdir().expect("tempdir");
        let out = dir.path().join("x.csv");
        let copy = format!(
            "SELECT 1; COPY (SELECT 1) TO {}",
            crate::sql_text::quote_literal(&out.display().to_string())
        );
        assert!(collect(c, &copy, 10).is_err());
        assert!(!out.exists());
        assert!(
            s.run("SELECT 1 AS a /* /* */ ' */ ; SELECT 2", 10)
                .is_ok_and(|o| o.statements_executed == 2)
        );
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
    fn confined_sessions_are_reused_per_file_list_and_interrupted_with_the_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = dir.path().join("a.csv");
        std::fs::write(&a, "x\n1\n").expect("write");
        let b = dir.path().join("b.csv");
        std::fs::write(&b, "x\n2\n").expect("write");
        let read = |p: &std::path::Path| {
            format!(
                "SELECT * FROM read_csv_auto({})",
                crate::sql_text::quote_literal(&p.display().to_string())
            )
        };
        let s = AnalyticsSession::new().expect("session");
        assert!(!s.is_confined());
        {
            let c = s.confined(std::slice::from_ref(&a)).expect("confined");
            assert!(c.is_confined());
            assert!(c.run(&read(&a), 1).is_ok());
            assert!(c.run(&read(&b), 1).is_err());
            // Only queries run in a confined session (see `crate::sql_guard`);
            // tables are loaded into it by staging.
            assert!(c.run("CREATE TEMP TABLE x AS SELECT 1 AS k", 1).is_err());
            let mut st = c.stage("kept");
            st.columns(&[crate::cells::ColumnMeta {
                name: "k".into(),
                data_type: "INTEGER".into(),
            }])
            .expect("columns");
            st.row(&[Some("1".into())]).expect("row");
            st.finish("fp").expect("create");
        }
        let kept = format!("SELECT * FROM {}", crate::stage::table_name("kept"));
        {
            let c = s.confined(&[a.clone(), a.clone()]).expect("same files");
            assert!(c.is_staged("kept", "fp").expect("staged"), "reused");
            assert!(c.run(&kept, 1).is_ok(), "reused");
        }
        {
            let c = s.confined(std::slice::from_ref(&b)).expect("other files");
            assert!(c.run(&kept, 1).is_err(), "replaced");
            assert!(c.run(&read(&b), 1).is_ok());
            assert!(c.run(&read(&a), 1).is_err());
        }
        // The parent still reads any local file.
        assert!(s.run(&read(&a), 1).is_ok());
        let h = s.interrupt_handle();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            h.interrupt();
        });
        let c = s.confined(std::slice::from_ref(&b)).expect("confined");
        let r = c.run(
            "SELECT count(*) FROM range(100000000000) a WHERE a % 7 = 3",
            10,
        );
        t.join().expect("join");
        assert!(
            r.is_err(),
            "the confined query should have been interrupted"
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
