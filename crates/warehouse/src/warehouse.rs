//! One open warehouse: browsing, SQL, schemas, managed and external tables.

use crate::error::{WarehouseError, WarehouseResult};
use crate::store::{BACKUP_DIR, DB_FILE};
use duckdb::{AccessMode, Config, Connection, InterruptHandle, params};
use hds_file_engine::FileEngineError;
use hds_file_engine::analytics::{QueryOutcome, check_statement_allowed, collect, safe_settings};
use hds_file_engine::cells::{RowSet, append_batch_exact, columns_from_schema};
use hds_file_engine::sql_text::{
    is_row_returning, leading_keyword, quote_ident, quote_literal, split_statements,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Schema holding the warehouse's own bookkeeping.
pub(crate) const INTERNAL_SCHEMA: &str = "_hds";
/// Version of the `_hds` layout this build writes.
const FORMAT_VERSION: i64 = 1;
/// Schemas never shown or written by the explorer.
const HIDDEN_SCHEMAS: [&str; 3] = [INTERNAL_SCHEMA, "information_schema", "pg_catalog"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObjectKind {
    Table,
    View,
    /// A view over local files, registered with [`Warehouse::register_external`].
    External,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseObject {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    /// DuckDB's row estimate for tables (exact after a checkpoint); `None`
    /// for views and external tables, whose size is only known by scanning.
    pub estimated_rows: Option<i64>,
    pub column_count: i64,
    /// Files an external table reads (path or glob).
    pub location: Option<String>,
    /// Reader of an external table: `parquet`, `csv` or `json`.
    pub format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
}

/// What `export_parquet` writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportSource {
    Table {
        schema: String,
        name: String,
        limit: Option<u64>,
    },
    /// One row-returning query.
    Query(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalRequest {
    pub schema: String,
    pub name: String,
    /// A local file, folder glob (`/data/sales/*.parquet`) or file list.
    pub location: String,
    pub format: crate::load::FileFormat,
    /// Read `key=value` folder names as columns (Hive partitioning).
    pub hive_partitioning: bool,
}

/// Interrupts whatever the warehouse is running, from another thread. It
/// stays valid across the reconnects that backup and restore do.
#[derive(Clone, Default)]
pub struct Interrupter(Arc<Mutex<Option<Arc<InterruptHandle>>>>);

impl Interrupter {
    pub fn interrupt(&self) {
        if let Some(h) = self.0.lock().as_ref() {
            h.interrupt();
        }
    }
}

pub struct Warehouse {
    name: String,
    dir: PathBuf,
    read_only: bool,
    conn: Option<Connection>,
    interrupter: Interrupter,
}

impl std::fmt::Debug for Warehouse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Warehouse")
            .field("name", &self.name)
            .field("dir", &self.dir)
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

impl Warehouse {
    pub(crate) fn open_dir(name: &str, dir: &Path, read_only: bool) -> WarehouseResult<Self> {
        let mut w = Self {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            read_only,
            conn: None,
            interrupter: Interrupter::default(),
        };
        w.connect()?;
        Ok(w)
    }

    pub(crate) fn connect(&mut self) -> WarehouseResult<()> {
        let mode = if self.read_only {
            AccessMode::ReadOnly
        } else {
            AccessMode::ReadWrite
        };
        let cfg = Config::default()
            .access_mode(mode)
            .and_then(|c| c.enable_autoload_extension(false))?;
        let conn = Connection::open_with_flags(self.db_path(), cfg)?;
        conn.execute_batch(&safe_settings())?;
        if !self.read_only {
            init_internal(&conn)?;
        }
        check_format(&conn)?;
        *self.interrupter.0.lock() = Some(conn.interrupt_handle());
        self.conn = Some(conn);
        Ok(())
    }

    /// Close the connection (DuckDB checkpoints the write-ahead log into the
    /// database file on close).
    pub(crate) fn disconnect(&mut self) {
        *self.interrupter.0.lock() = None;
        self.conn = None;
    }

    pub(crate) fn conn(&self) -> WarehouseResult<&Connection> {
        self.conn
            .as_ref()
            .ok_or_else(|| WarehouseError::Invalid("the warehouse is not open".into()))
    }

    pub(crate) fn writable(&self) -> WarehouseResult<&Connection> {
        if self.read_only {
            return Err(WarehouseError::Invalid(
                "the warehouse is open read-only".into(),
            ));
        }
        self.conn()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn db_path(&self) -> PathBuf {
        self.dir.join(DB_FILE)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.dir.join(BACKUP_DIR)
    }

    pub fn interrupter(&self) -> Interrupter {
        self.interrupter.clone()
    }

    // ---------------------------------------------------------------- browse

    /// User schemas, sorted (`main` first).
    pub fn schemas(&self) -> WarehouseResult<Vec<String>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT schema_name FROM duckdb_schemas() WHERE database_name = current_database() \
             ORDER BY schema_name <> 'main', lower(schema_name)",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            let s = r?;
            if !is_hidden_schema(&s) {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// Tables, views and external tables of every user schema.
    pub fn objects(&self) -> WarehouseResult<Vec<WarehouseObject>> {
        let conn = self.conn()?;
        let externals = self.externals()?;
        let mut out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT schema_name, table_name, estimated_size, column_count FROM duckdb_tables() \
             WHERE database_name = current_database() AND NOT temporary",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for r in rows {
            let (schema, name, est, cols) = r?;
            if is_hidden_schema(&schema) {
                continue;
            }
            out.push(WarehouseObject {
                schema,
                name,
                kind: ObjectKind::Table,
                estimated_rows: est,
                column_count: cols,
                location: None,
                format: None,
            });
        }
        let mut stmt = conn.prepare(
            "SELECT schema_name, view_name, column_count FROM duckdb_views() \
             WHERE database_name = current_database() AND NOT internal AND NOT temporary",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for r in rows {
            let (schema, name, cols) = r?;
            if is_hidden_schema(&schema) {
                continue;
            }
            let ext = externals
                .iter()
                .find(|e| e.0.eq_ignore_ascii_case(&schema) && e.1.eq_ignore_ascii_case(&name));
            out.push(WarehouseObject {
                kind: if ext.is_some() {
                    ObjectKind::External
                } else {
                    ObjectKind::View
                },
                location: ext.map(|e| e.2.clone()),
                format: ext.map(|e| e.3.clone()),
                schema,
                name,
                estimated_rows: None,
                column_count: cols,
            });
        }
        out.sort_by(|a, b| {
            (
                a.schema != "main",
                a.schema.to_lowercase(),
                a.name.to_lowercase(),
            )
                .cmp(&(
                    b.schema != "main",
                    b.schema.to_lowercase(),
                    b.name.to_lowercase(),
                ))
        });
        Ok(out)
    }

    /// (schema, name, location, format) of registered external tables.
    fn externals(&self) -> WarehouseResult<Vec<(String, String, String, String)>> {
        let conn = self.conn()?;
        if !internal_exists(conn)? {
            return Ok(Vec::new());
        }
        let mut stmt =
            conn.prepare("SELECT schema_name, name, location, format FROM _hds.external")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The kind of `schema.name`, or `None` if there is no such object.
    pub fn kind_of(&self, schema: &str, name: &str) -> WarehouseResult<Option<ObjectKind>> {
        Ok(self
            .objects()?
            .into_iter()
            .find(|o| o.schema.eq_ignore_ascii_case(schema) && o.name.eq_ignore_ascii_case(name))
            .map(|o| o.kind))
    }

    pub fn columns(&self, schema: &str, name: &str) -> WarehouseResult<Vec<ColumnInfo>> {
        columns_of(self.conn()?, schema, name)
    }

    /// The `CREATE VIEW` text DuckDB keeps for a view (also for external
    /// tables, which are views over files), or `None` for anything else.
    pub fn view_sql(&self, schema: &str, name: &str) -> WarehouseResult<Option<String>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT sql FROM duckdb_views() WHERE database_name = current_database() \
             AND NOT internal AND lower(schema_name) = lower(?) AND lower(view_name) = lower(?)",
        )?;
        let mut rows = stmt.query(params![schema, name])?;
        match rows.next()? {
            Some(r) => Ok(r.get::<_, Option<String>>(0)?),
            None => Ok(None),
        }
    }

    /// The first `limit` rows of a table or view.
    pub fn preview(
        &self,
        schema: &str,
        name: &str,
        limit: usize,
    ) -> WarehouseResult<(RowSet, bool)> {
        if self.kind_of(schema, name)?.is_none() {
            return Err(WarehouseError::NotFound(qualified(schema, name)));
        }
        let sql = format!("SELECT * FROM {}", qualified(schema, name));
        Ok(collect(self.conn()?, &sql, limit.max(1))?)
    }

    /// Exact row count (scans views and external tables).
    pub fn count_rows(&self, schema: &str, name: &str) -> WarehouseResult<i64> {
        if self.kind_of(schema, name)?.is_none() {
            return Err(WarehouseError::NotFound(qualified(schema, name)));
        }
        let sql = format!("SELECT count(*) FROM {}", qualified(schema, name));
        Ok(self.conn()?.query_row(&sql, [], |r| r.get::<_, i64>(0))?)
    }

    /// Run a script against the warehouse; rows of the last statement are
    /// returned, capped at `max_rows`. Extension statements are refused.
    pub fn query(&self, sql: &str, max_rows: usize) -> WarehouseResult<QueryOutcome> {
        let started = Instant::now();
        let statements = split_statements(sql);
        let Some((last, rest)) = statements.split_last() else {
            return Err(WarehouseError::Invalid("nothing to execute".into()));
        };
        for s in &statements {
            check_statement_allowed(s)?;
        }
        let conn = self.conn()?;
        for s in rest {
            hds_file_engine::analytics::execute_one(conn, s)?;
        }
        let (result, truncated) = collect(conn, last, max_rows.max(1))?;
        Ok(QueryOutcome {
            result,
            truncated,
            statements_executed: statements.len() as u32,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Runs one query that reads and hands every row to `row` as text
    /// (`None` is NULL), batch by batch, without collecting the rows. Values
    /// are whole, not shortened for display. Returns the column names and
    /// the number of rows. Anything but one reading statement is refused.
    /// Used by data-quality checks.
    pub fn read_rows(
        &self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> WarehouseResult<(Vec<String>, u64)> {
        let statements = split_statements(sql);
        let [statement] = statements.as_slice() else {
            return Err(WarehouseError::Invalid("run one query at a time".into()));
        };
        check_statement_allowed(statement)?;
        if !matches!(
            leading_keyword(statement).as_str(),
            "select" | "with" | "from" | "values" | "table"
        ) {
            return Err(WarehouseError::Invalid(
                "only a query that reads can be run here".into(),
            ));
        }
        let conn = self.conn()?;
        hds_file_engine::analytics::check_single_statement(conn, statement)?;
        let mut stmt = conn.prepare(statement)?;
        let mut stream = stmt.stream_arrow([])?;
        let names = columns_from_schema(&stream.get_schema())
            .into_iter()
            .map(|c| c.name)
            .collect();
        let mut count = 0u64;
        for batch in stream.by_ref() {
            let batch = batch.map_err(FileEngineError::from)?;
            let mut chunk = RowSet::default();
            append_batch_exact(&batch, &mut chunk, usize::MAX);
            for r in &chunk.rows {
                row(r);
                count += 1;
            }
        }
        Ok((names, count))
    }

    /// Write the rows of a table (optionally the first `limit`) or of one
    /// row-returning query to a Parquet file; returns the rows written.
    /// Used to hand data to notebooks.
    pub fn export_parquet(&self, source: &ExportSource, dest: &Path) -> WarehouseResult<u64> {
        let select = match source {
            ExportSource::Table {
                schema,
                name,
                limit,
            } => {
                if self.kind_of(schema, name)?.is_none() {
                    return Err(WarehouseError::NotFound(format!("{schema}.{name}")));
                }
                let mut s = format!("SELECT * FROM {}", qualified(schema, name));
                if let Some(n) = limit {
                    s.push_str(&format!(" LIMIT {n}"));
                }
                s
            }
            ExportSource::Query(sql) => single_query(sql)?,
        };
        let path = dest.to_string_lossy();
        let rows = self.conn()?.execute(
            &format!("COPY ({select}) TO {} (FORMAT parquet)", lit(&path)),
            [],
        )?;
        Ok(rows as u64)
    }

    // ---------------------------------------------------------------- change

    pub fn create_schema(&self, schema: &str) -> WarehouseResult<()> {
        validate_object_name("schema", schema)?;
        check_user_schema(schema)?;
        let conn = self.writable()?;
        if self
            .schemas()?
            .iter()
            .any(|s| s.eq_ignore_ascii_case(schema))
        {
            return Err(WarehouseError::Exists(format!("schema {schema:?}")));
        }
        conn.execute_batch(&format!("CREATE SCHEMA {}", quote_ident(schema)))?;
        Ok(())
    }

    /// Drop an empty schema. `main` cannot be dropped.
    pub fn drop_schema(&self, schema: &str) -> WarehouseResult<()> {
        check_user_schema(schema)?;
        if schema.eq_ignore_ascii_case("main") {
            return Err(WarehouseError::Invalid(
                "the main schema cannot be dropped".into(),
            ));
        }
        let conn = self.writable()?;
        if !self
            .schemas()?
            .iter()
            .any(|s| s.eq_ignore_ascii_case(schema))
        {
            return Err(WarehouseError::NotFound(format!("schema {schema:?}")));
        }
        if self
            .objects()?
            .iter()
            .any(|o| o.schema.eq_ignore_ascii_case(schema))
        {
            return Err(WarehouseError::Invalid(format!(
                "schema {schema:?} still holds tables or views; drop them first"
            )));
        }
        conn.execute_batch(&format!("DROP SCHEMA {}", quote_ident(schema)))?;
        Ok(())
    }

    /// Create a managed table from the rows of one query.
    pub fn create_table_as(&self, schema: &str, name: &str, sql: &str) -> WarehouseResult<i64> {
        validate_object_name("table", name)?;
        check_user_schema(schema)?;
        let body = single_query(sql)?;
        let conn = self.writable()?;
        if self.kind_of(schema, name)?.is_some() {
            return Err(WarehouseError::Exists(qualified(schema, name)));
        }
        let n = conn.execute(
            &format!("CREATE TABLE {} AS {body}", qualified(schema, name)),
            [],
        )?;
        Ok(n as i64)
    }

    /// Create a view from one query.
    pub fn create_view(&self, schema: &str, name: &str, sql: &str) -> WarehouseResult<()> {
        validate_object_name("view", name)?;
        check_user_schema(schema)?;
        let body = single_query(sql)?;
        let conn = self.writable()?;
        if self.kind_of(schema, name)?.is_some() {
            return Err(WarehouseError::Exists(qualified(schema, name)));
        }
        conn.execute_batch(&format!(
            "CREATE VIEW {} AS {body}",
            qualified(schema, name)
        ))?;
        Ok(())
    }

    /// Drop a table, view or external table. For an external table only the
    /// definition goes; its files are never touched. The caller must have
    /// the user's confirmation.
    pub fn drop_object(&self, schema: &str, name: &str) -> WarehouseResult<ObjectKind> {
        check_user_schema(schema)?;
        let conn = self.writable()?;
        let Some(kind) = self.kind_of(schema, name)? else {
            return Err(WarehouseError::NotFound(qualified(schema, name)));
        };
        let what = if kind == ObjectKind::Table {
            "TABLE"
        } else {
            "VIEW"
        };
        in_transaction(conn, |c| {
            c.execute_batch(&format!("DROP {what} {}", qualified(schema, name)))?;
            c.execute(
                "DELETE FROM _hds.external WHERE lower(schema_name) = lower(?) AND lower(name) = lower(?)",
                params![schema, name],
            )?;
            Ok(())
        })?;
        Ok(kind)
    }

    /// Register local files as an external table: a view over
    /// `read_parquet` / `read_csv_auto` / `read_json_auto`. The files are
    /// read where they are; nothing is copied. Remote URLs are refused (the
    /// warehouse has no network access).
    pub fn register_external(&self, req: &ExternalRequest) -> WarehouseResult<WarehouseObject> {
        validate_object_name("external table", &req.name)?;
        check_user_schema(&req.schema)?;
        let location = req.location.trim();
        let conn = self.writable()?;
        check_local_location(conn, location)?;
        if self.kind_of(&req.schema, &req.name)?.is_some() {
            return Err(WarehouseError::Exists(qualified(&req.schema, &req.name)));
        }
        let reader = req.format.reader(location, req.hive_partitioning);
        let target = qualified(&req.schema, &req.name);
        in_transaction(conn, |c| {
            c.execute_batch(&format!("CREATE VIEW {target} AS SELECT * FROM {reader}"))?;
            // Prove the files can be read now rather than at first use.
            collect(c, &format!("SELECT * FROM {target} LIMIT 0"), 1)?;
            c.execute(
                "INSERT INTO _hds.external (schema_name, name, location, format, hive_partitioning, registered_at) \
                 VALUES (?, ?, ?, ?, ?, now()::TIMESTAMP)",
                params![req.schema, req.name, location, req.format.label(), req.hive_partitioning],
            )?;
            Ok(())
        })?;
        self.objects()?
            .into_iter()
            .find(|o| {
                o.schema.eq_ignore_ascii_case(&req.schema) && o.name.eq_ignore_ascii_case(&req.name)
            })
            .ok_or(WarehouseError::NotFound(target))
    }
}

// -------------------------------------------------------------------- helpers

fn init_internal(conn: &Connection) -> WarehouseResult<()> {
    conn.execute_batch(
        "CREATE SCHEMA IF NOT EXISTS _hds;
         CREATE TABLE IF NOT EXISTS _hds.meta (key VARCHAR PRIMARY KEY, value VARCHAR NOT NULL);
         CREATE TABLE IF NOT EXISTS _hds.external (
             schema_name VARCHAR NOT NULL, name VARCHAR NOT NULL, location VARCHAR NOT NULL,
             format VARCHAR NOT NULL, hive_partitioning BOOLEAN NOT NULL, registered_at TIMESTAMP NOT NULL);
         CREATE SEQUENCE IF NOT EXISTS _hds.load_seq;
         CREATE TABLE IF NOT EXISTS _hds.loads (
             id BIGINT NOT NULL, loaded_at TIMESTAMP NOT NULL, target VARCHAR NOT NULL, operation VARCHAR NOT NULL,
             source VARCHAR NOT NULL, rows_inserted BIGINT NOT NULL, rows_updated BIGINT NOT NULL,
             rows_deleted BIGINT NOT NULL, watermark VARCHAR, elapsed_ms BIGINT NOT NULL);",
    )?;
    conn.execute(
        "INSERT INTO _hds.meta VALUES ('format_version', ?) ON CONFLICT DO NOTHING",
        params![FORMAT_VERSION.to_string()],
    )?;
    Ok(())
}

fn internal_exists(conn: &Connection) -> WarehouseResult<bool> {
    Ok(conn.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE database_name = current_database() \
         AND schema_name = '_hds' AND table_name = 'meta'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0)
}

fn check_format(conn: &Connection) -> WarehouseResult<()> {
    if !internal_exists(conn)? {
        return Ok(());
    }
    let v: Option<String> = conn
        .query_row(
            "SELECT value FROM _hds.meta WHERE key = 'format_version'",
            [],
            |r| r.get(0),
        )
        .ok();
    let v = v
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(FORMAT_VERSION);
    if v > FORMAT_VERSION {
        return Err(WarehouseError::Invalid(format!(
            "this warehouse was written by a newer version of handuFORGE (format {v}); update the app to open it"
        )));
    }
    Ok(())
}

pub(crate) fn is_hidden_schema(schema: &str) -> bool {
    HIDDEN_SCHEMAS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(schema))
}

pub(crate) fn check_user_schema(schema: &str) -> WarehouseResult<()> {
    validate_object_name("schema", schema)?;
    if is_hidden_schema(schema) {
        return Err(WarehouseError::Invalid(format!(
            "schema {schema:?} is reserved"
        )));
    }
    Ok(())
}

pub(crate) fn validate_object_name(what: &str, name: &str) -> WarehouseResult<()> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(WarehouseError::Invalid(format!(
            "{name:?} is not a valid {what} name: use 1–128 characters with no control characters"
        )));
    }
    Ok(())
}

pub(crate) fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(name))
}

/// One row-returning statement, without its trailing semicolon.
pub(crate) fn single_query(sql: &str) -> WarehouseResult<String> {
    let statements = split_statements(sql);
    let [stmt] = statements.as_slice() else {
        return Err(WarehouseError::Invalid("enter exactly one query".into()));
    };
    check_statement_allowed(stmt)?;
    if !is_row_returning(stmt) {
        return Err(WarehouseError::Invalid(
            "the source must be a query that returns rows (SELECT, WITH, FROM, VALUES)".into(),
        ));
    }
    hds_file_engine::analytics::check_single_query(stmt)?;
    Ok(stmt.trim().trim_end_matches(';').to_string())
}

/// Check a load or external-table location before DuckDB reads it: local
/// only, and every file it names (each match of a glob) is a regular file
/// or a folder. A FIFO, a device or a link to one (a path that came from a
/// shared project's pipeline, for example) is refused, because DuckDB would
/// block for ever reading it (F62).
pub(crate) fn check_local_location(conn: &Connection, location: &str) -> WarehouseResult<()> {
    if location.is_empty() {
        return Err(WarehouseError::Invalid("choose a file or folder".into()));
    }
    // A location from a shared pipeline may name a network share; on
    // Windows even the lookup below would sign in to it (HDS-088). Check
    // the text before any filesystem call.
    if let Err(e) = hds_file_engine::check_local_path(Path::new(location)) {
        return Err(WarehouseError::Invalid(format!(
            "{e}; the warehouse never reads from the network"
        )));
    }
    let globbed = location.contains(['*', '?', '[']);
    if !globbed {
        if !Path::new(location).exists() {
            return Err(WarehouseError::NotFound(location.to_string()));
        }
        return check_readable_kind(location);
    }
    // The matches as DuckDB itself will expand the pattern. DuckDB lists
    // only regular files today; checking each match keeps that true if it
    // ever changes.
    let mut stmt = conn.prepare("SELECT file FROM glob(?)")?;
    let files = stmt
        .query_map(params![location], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    files.iter().try_for_each(|f| check_readable_kind(f))
}

/// `path` (links followed) is a regular file or a folder. `metadata` only
/// stats the path, so it never blocks on a FIFO.
fn check_readable_kind(path: &str) -> WarehouseResult<()> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() || m.is_dir() => Ok(()),
        Ok(_) => Err(WarehouseError::Invalid(format!(
            "{path} is not a regular file (a pipe, a device or a link to one); only files can be loaded"
        ))),
        Err(_) => Err(WarehouseError::NotFound(path.to_string())),
    }
}

pub(crate) fn columns_of(
    conn: &Connection,
    schema: &str,
    name: &str,
) -> WarehouseResult<Vec<ColumnInfo>> {
    let mut stmt = conn.prepare(
        "SELECT column_name, data_type, is_nullable FROM duckdb_columns() \
         WHERE database_name = current_database() AND lower(schema_name) = lower(?) \
         AND lower(table_name) = lower(?) ORDER BY column_index",
    )?;
    let rows = stmt.query_map(params![schema, name], |r| {
        Ok(ColumnInfo {
            name: r.get(0)?,
            data_type: r.get(1)?,
            nullable: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Run `f` in a transaction, rolling back on any error.
pub(crate) fn in_transaction<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> WarehouseResult<T>,
) -> WarehouseResult<T> {
    conn.execute_batch("BEGIN TRANSACTION")?;
    match f(conn) {
        Ok(v) => {
            conn.execute_batch("COMMIT")?;
            Ok(v)
        }
        Err(e) => {
            if let Err(rb) = conn.execute_batch("ROLLBACK") {
                return Err(WarehouseError::Engine(format!(
                    "{e}; rolling back also failed: {rb}"
                )));
            }
            Err(e)
        }
    }
}

pub(crate) fn lit(s: &str) -> String {
    quote_literal(s)
}

#[cfg(test)]
mod local_location_tests {
    use super::*;

    /// F12: a load or external-table location from a shared pipeline that
    /// names a network share is refused before any lookup. `//tmp` exists
    /// on Linux (it is `/tmp`), so a lookup would accept it; on Windows the
    /// same lookup of `//host/share` signs in to `host` over SMB.
    #[test]
    fn network_and_device_locations_are_refused_before_any_lookup() {
        let conn = Connection::open_in_memory().expect("duckdb");
        for bad in [
            "//tmp",
            r"\\attacker.example\s\sales.csv",
            r"\\?\UNC\attacker.example\s\sales.csv",
            r"\??\UNC\attacker.example\s\sales.csv",
            r"\\.\pipe\x",
            "//attacker.example/s/*.csv",
        ] {
            match check_local_location(&conn, bad) {
                Err(WarehouseError::Invalid(m)) => {
                    assert!(m.contains("only files on this computer"), "{bad}: {m}")
                }
                other => panic!("{bad}: {other:?}"),
            }
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("a.csv");
        std::fs::write(&file, "x\n1\n").expect("write");
        check_local_location(&conn, &file.display().to_string()).expect("local file");
        check_local_location(&conn, &format!("{}/*.csv", dir.path().display()))
            .expect("local glob");
        assert!(matches!(
            check_local_location(&conn, "s3://bucket/x.parquet"),
            Err(WarehouseError::Invalid(_))
        ));
    }
}
