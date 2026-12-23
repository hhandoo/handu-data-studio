//! SQLite database files (rusqlite, bundled SQLite).
//!
//! The file must already exist: a mistyped path is an error, never a new
//! empty database. Read-only connections open the file read-only and set
//! `query_only`.

use crate::util::{bytes_cell, bytes_exact, cell};
use crate::{
    CancelHandle, ColumnInfo, ColumnMeta, ConnectionConfig, Connector, ConnectorError,
    ConnectorResult, ConstraintInfo, ConstraintKind, DbObject, Driver, IndexInfo, ObjectKind,
    ObjectPath, QueryOutcome, RowSet, RowSink, ServerInfo, TableDetails, check_read_only,
    single_query,
};
use hds_file_engine::sql_text::{Dialect, quote_ident, split_statements_in};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, InterruptHandle, OpenFlags};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) struct SqliteConnector {
    conn: Connection,
    read_only: bool,
    cancel: Arc<SqliteCancel>,
}

pub(crate) struct SqliteCancel(InterruptHandle);

impl CancelHandle for SqliteCancel {
    fn cancel(&self) -> ConnectorResult<()> {
        self.0.interrupt();
        Ok(())
    }
}

fn map_err(e: rusqlite::Error) -> ConnectorError {
    match &e {
        rusqlite::Error::SqliteFailure(f, _) => match f.code {
            rusqlite::ErrorCode::OperationInterrupted => ConnectorError::Cancelled,
            rusqlite::ErrorCode::ReadOnly => ConnectorError::ReadOnly(e.to_string()),
            _ => ConnectorError::Query(e.to_string()),
        },
        _ => ConnectorError::Query(e.to_string()),
    }
}

fn value_text(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(real_text(f)),
        ValueRef::Text(t) => Some(cell(String::from_utf8_lossy(t).into_owned())),
        ValueRef::Blob(b) => Some(bytes_cell(b)),
    }
}

/// A value as streamed and exported: long text and binary values in full.
fn value_exact(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Some(bytes_exact(b)),
        other => value_text(other),
    }
}

/// Keep REAL values recognisable as reals (`1.0`, not `1`).
fn real_text(f: f64) -> String {
    let s = f.to_string();
    if f.is_finite() && !s.contains(['.', 'e', 'E']) {
        format!("{s}.0")
    } else {
        s
    }
}

impl SqliteConnector {
    pub(crate) fn open(config: &ConnectionConfig) -> ConnectorResult<Self> {
        let path = Path::new(config.file_path.trim());
        // Before any lookup: a share's lookup is a sign-in on Windows.
        hds_core::local_path::check(path)
            .map_err(|e| ConnectorError::Config(format!("database file: {e}")))?;
        if !path.is_file() {
            return Err(ConnectorError::Connect(format!(
                "database file not found: {}",
                path.display()
            )));
        }
        let flags = if config.read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX
        };
        let conn = Connection::open_with_flags(path, flags)
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(map_err)?;
        // Validate that this really is a SQLite database.
        conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|e| ConnectorError::Connect(format!("not a usable SQLite database: {e}")))?;
        if config.read_only {
            conn.execute_batch("PRAGMA query_only = ON")
                .map_err(map_err)?;
        }
        let cancel = Arc::new(SqliteCancel(conn.get_interrupt_handle()));
        Ok(Self {
            conn,
            read_only: config.read_only,
            cancel,
        })
    }

    fn strings(
        &self,
        sql: &str,
        params: &[&dyn rusqlite::ToSql],
    ) -> ConnectorResult<Vec<Vec<Option<String>>>> {
        let mut stmt = self.conn.prepare(sql).map_err(map_err)?;
        let n = stmt.column_count();
        let rows = stmt
            .query_map(params, |r| {
                (0..n)
                    .map(|i| r.get_ref(i).map(value_text))
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(map_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(map_err)
    }

    /// Run one statement; rows are kept only when `max_rows > 0`.
    fn run(&self, sql: &str, max_rows: usize) -> ConnectorResult<(RowSet, bool, Option<u64>)> {
        let mut stmt = self.conn.prepare(sql).map_err(map_err)?;
        let n = stmt.column_count();
        if n == 0 {
            let changed = stmt.raw_execute().map_err(map_err)?;
            return Ok((RowSet::default(), false, Some(changed as u64)));
        }
        let columns: Vec<ColumnMeta> = stmt
            .columns()
            .map(|c| ColumnMeta {
                name: c.name().to_string(),
                data_type: c.decl_type().unwrap_or("").to_uppercase(),
            })
            .collect();
        let mut rows = stmt.raw_query();
        let mut out = RowSet {
            columns,
            rows: Vec::new(),
        };
        let mut truncated = false;
        while let Some(r) = rows.next().map_err(map_err)? {
            if out.rows.len() >= max_rows {
                truncated = max_rows > 0;
                // SQLite computes rows lazily: stopping here does not read
                // the rest.
                break;
            }
            out.rows.push(
                (0..n)
                    .map(|i| r.get_ref(i).map(value_text))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_err)?,
            );
        }
        Ok((out, truncated, None))
    }
}

impl Connector for SqliteConnector {
    fn driver(&self) -> Driver {
        Driver::Sqlite
    }

    fn server_info(&mut self) -> ConnectorResult<ServerInfo> {
        Ok(ServerInfo {
            version: format!("SQLite {}", rusqlite::version()),
            current_database: "main".into(),
        })
    }

    fn ping(&mut self) -> ConnectorResult<()> {
        self.conn
            .query_row("SELECT 1", [], |_| Ok(()))
            .map_err(map_err)
    }

    fn list_databases(&mut self) -> ConnectorResult<Vec<String>> {
        Ok(self
            .strings(
                "SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq",
                &[],
            )?
            .into_iter()
            .filter_map(|r| r.into_iter().next().flatten())
            .collect())
    }

    fn list_schemas(&mut self, _database: &str) -> ConnectorResult<Vec<String>> {
        Ok(Vec::new())
    }

    fn list_objects(
        &mut self,
        database: &str,
        _schema: Option<&str>,
    ) -> ConnectorResult<Vec<DbObject>> {
        let sql = format!(
            "SELECT name, type FROM {}.sqlite_schema \
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY type, name",
            quote_ident(database)
        );
        Ok(self
            .strings(&sql, &[])?
            .into_iter()
            .map(|r| DbObject {
                name: r[0].clone().unwrap_or_default(),
                kind: if r[1].as_deref() == Some("view") {
                    ObjectKind::View
                } else {
                    ObjectKind::Table
                },
                detail: String::new(),
            })
            .collect())
    }

    fn describe(&mut self, object: &ObjectPath) -> ConnectorResult<TableDetails> {
        let db = object.database.as_str();
        let t = object.name.as_str();
        let cols = self.strings(
            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_xinfo(?1, ?2) \
             WHERE hidden <> 1 ORDER BY cid",
            &[&t, &db],
        )?;
        if cols.is_empty() {
            return Err(ConnectorError::Query(format!("{db}.{t} does not exist")));
        }
        let mut pk: Vec<(i64, String)> = Vec::new();
        let columns = cols
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let pk_pos: i64 = r[4].as_deref().and_then(|v| v.parse().ok()).unwrap_or(0);
                if pk_pos > 0 {
                    pk.push((pk_pos, name.clone()));
                }
                ColumnInfo {
                    name,
                    data_type: r[1].clone().unwrap_or_default(),
                    nullable: r[2].as_deref() != Some("1") && pk_pos == 0,
                    default_value: r[3].clone(),
                    primary_key: pk_pos > 0,
                }
            })
            .collect();
        pk.sort();

        let mut indexes = Vec::new();
        let mut constraints = Vec::new();
        if !pk.is_empty() {
            constraints.push(ConstraintInfo {
                name: "PRIMARY KEY".into(),
                kind: ConstraintKind::PrimaryKey,
                columns: pk.into_iter().map(|(_, n)| n).collect(),
                referenced_table: None,
                referenced_columns: Vec::new(),
                definition: String::new(),
            });
        }
        let schema_sql = format!(
            "SELECT sql FROM {}.sqlite_schema WHERE name = ?1",
            quote_ident(db)
        );
        for r in self.strings(
            "SELECT name, \"unique\", origin FROM pragma_index_list(?1, ?2) ORDER BY name",
            &[&t, &db],
        )? {
            let name = r[0].clone().unwrap_or_default();
            let cols: Vec<String> = self
                .strings(
                    "SELECT name FROM pragma_index_info(?1, ?2) ORDER BY seqno",
                    &[&name, &db],
                )?
                .into_iter()
                .map(|c| c[0].clone().unwrap_or_else(|| "(expression)".into()))
                .collect();
            let origin = r[2].clone().unwrap_or_default();
            let unique = r[1].as_deref() == Some("1");
            if origin == "u" {
                constraints.push(ConstraintInfo {
                    name: name.clone(),
                    kind: ConstraintKind::Unique,
                    columns: cols.clone(),
                    referenced_table: None,
                    referenced_columns: Vec::new(),
                    definition: String::new(),
                });
            }
            let definition = self
                .strings(&schema_sql, &[&name])?
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next().flatten())
                .unwrap_or_default();
            indexes.push(IndexInfo {
                primary: origin == "pk",
                unique,
                name,
                columns: cols,
                definition,
            });
        }
        let mut fk_id: Option<String> = None;
        for r in self.strings(
            "SELECT id, \"table\", \"from\", \"to\", on_update, on_delete FROM pragma_foreign_key_list(?1, ?2) ORDER BY id, seq",
            &[&t, &db],
        )? {
            let id = r[0].clone().unwrap_or_default();
            let from = r[2].clone().unwrap_or_default();
            let to = r[3].clone();
            if fk_id.as_deref() == Some(id.as_str()) {
                if let Some(last) = constraints.last_mut() {
                    last.columns.push(from);
                    last.referenced_columns.extend(to);
                }
            } else {
                constraints.push(ConstraintInfo {
                    name: format!("foreign key {}", id.parse::<i64>().unwrap_or(0) + 1),
                    kind: ConstraintKind::ForeignKey,
                    columns: vec![from],
                    referenced_table: r[1].clone(),
                    referenced_columns: to.into_iter().collect(),
                    definition: fk_actions(r[4].as_deref(), r[5].as_deref()),
                });
                fk_id = Some(id);
            }
        }
        let ddl = self
            .strings(&schema_sql, &[&t])?
            .into_iter()
            .next()
            .and_then(|r| r.into_iter().next().flatten());
        Ok(TableDetails {
            columns,
            indexes,
            constraints,
            ddl,
        })
    }

    fn preview(&mut self, object: &ObjectPath, limit: usize) -> ConnectorResult<RowSet> {
        let sql = format!(
            "SELECT * FROM {}.{} LIMIT {limit}",
            quote_ident(&object.database),
            quote_ident(&object.name)
        );
        Ok(self.run(&sql, limit)?.0)
    }

    fn execute_script(
        &mut self,
        _database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<QueryOutcome> {
        let statements = split_statements_in(sql, Dialect::Sqlite);
        if statements.is_empty() {
            return Err(ConnectorError::Query("nothing to execute".into()));
        }
        if self.read_only {
            for s in &statements {
                check_read_only(Driver::Sqlite, s)?;
            }
        }
        let started = Instant::now();
        let count = statements.len();
        let mut last = (RowSet::default(), false, None);
        for (i, s) in statements.iter().enumerate() {
            let limit = if i + 1 == count { max_rows.max(1) } else { 0 };
            last = self.run(s, limit).map_err(|e| match e {
                ConnectorError::Query(m) if count > 1 => {
                    ConnectorError::Query(format!("statement {} of {count}: {m}", i + 1))
                }
                other => other,
            })?;
        }
        let (result, truncated, rows_affected) = last;
        Ok(QueryOutcome {
            result,
            truncated,
            statements_executed: count as u32,
            rows_affected,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn stream_query(
        &mut self,
        _database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        let statement = single_query(Driver::Sqlite, sql)?;
        let mut stmt = self.conn.prepare(&statement).map_err(map_err)?;
        let n = stmt.column_count();
        if n == 0 {
            return Err(ConnectorError::Query(
                "the statement returned no rows to export".into(),
            ));
        }
        let columns: Vec<ColumnMeta> = stmt
            .columns()
            .map(|c| ColumnMeta {
                name: c.name().to_string(),
                data_type: c.decl_type().unwrap_or("").to_uppercase(),
            })
            .collect();
        sink.columns(&columns)?;
        let mut rows = stmt.raw_query();
        let mut count = 0u64;
        while let Some(r) = rows.next().map_err(map_err)? {
            let cells = (0..n)
                .map(|i| r.get_ref(i).map(value_exact))
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_err)?;
            sink.row(&cells)?;
            count += 1;
        }
        Ok(count)
    }

    /// `PRAGMA query_only` for the query, which a transaction the person
    /// has open keeps.
    fn stream_query_read_only(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        if self.read_only {
            return self.stream_query(database, sql, sink);
        }
        self.conn
            .execute_batch("PRAGMA query_only = ON")
            .map_err(map_err)?;
        let out = self.stream_query(database, sql, sink);
        self.conn
            .execute_batch("PRAGMA query_only = OFF")
            .map_err(|e| {
                ConnectorError::Query(format!(
                    "the connection could not be made writable again ({e}); reconnect it"
                ))
            })?;
        out
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        self.cancel.clone()
    }
}

/// `ON UPDATE …/ON DELETE …` for actions other than the default.
fn fk_actions(on_update: Option<&str>, on_delete: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(a) = on_update.filter(|a| !a.eq_ignore_ascii_case("NO ACTION")) {
        parts.push(format!("ON UPDATE {a}"));
    }
    if let Some(a) = on_delete.filter(|a| !a.eq_ignore_ascii_case("NO ACTION")) {
        parts.push(format!("ON DELETE {a}"));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Password, connect, execute_with_timeout};
    use hds_core::NetworkPolicy;

    fn fixture(dir: &Path) -> ConnectionConfig {
        let p = dir.join("shop.db");
        let c = Connection::open(&p).expect("create");
        c.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, balance REAL DEFAULT 0, photo BLOB);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), placed TEXT);
             CREATE INDEX orders_by_customer ON orders (customer_id, placed);
             CREATE VIEW rich AS SELECT * FROM customers WHERE balance > 10;
             WITH RECURSIVE g(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM g WHERE n < 500)
             INSERT INTO customers SELECT n, 'u' || n || '@x', n * 0.5, x'ff00' FROM g;",
        )
        .expect("fixture");
        let mut cfg = ConnectionConfig::new(Driver::Sqlite);
        cfg.file_path = p.display().to_string();
        cfg
    }

    #[test]
    fn sqlite_metadata_queries_and_limits() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        assert_eq!(c.list_databases().expect("dbs"), vec!["main".to_string()]);
        let objs = c.list_objects("main", None).expect("objects");
        assert_eq!(
            objs.iter()
                .map(|o| (o.name.as_str(), o.kind))
                .collect::<Vec<_>>(),
            vec![
                ("customers", ObjectKind::Table),
                ("orders", ObjectKind::Table),
                ("rich", ObjectKind::View)
            ]
        );
        let path = ObjectPath {
            database: "main".into(),
            schema: None,
            name: "orders".into(),
        };
        let o = c.describe(&path).expect("describe");
        assert!(o.columns[0].primary_key);
        assert!(o.indexes.iter().any(|i| i.name == "orders_by_customer"
            && i.columns == vec!["customer_id".to_string(), "placed".to_string()]
            && i.definition.starts_with("CREATE INDEX")));
        let fk = o
            .constraints
            .iter()
            .find(|k| k.kind == ConstraintKind::ForeignKey)
            .expect("fk");
        assert_eq!(fk.referenced_table.as_deref(), Some("customers"));
        assert!(
            o.ddl
                .as_deref()
                .unwrap_or("")
                .starts_with("CREATE TABLE orders")
        );
        let cust = c
            .describe(&ObjectPath {
                name: "customers".into(),
                ..path.clone()
            })
            .expect("customers");
        assert!(cust.constraints.iter().any(|k| k.kind == ConstraintKind::Unique && k.columns == vec!["email".to_string()]));
        assert!(!cust.columns[1].nullable);
        assert_eq!(cust.columns[2].default_value.as_deref(), Some("0"));

        let out = c
            .execute_script(
                None,
                "SELECT id, balance, photo FROM customers ORDER BY id",
                20,
            )
            .expect("select");
        assert!(out.truncated);
        assert_eq!(
            out.result.rows[1],
            vec![
                Some("2".into()),
                Some("1.0".into()),
                Some("\\xff00 (2 bytes)".into())
            ]
        );
        assert_eq!(out.result.columns[1].data_type, "REAL");
        let upd = c
            .execute_script(None, "UPDATE customers SET balance = 1 WHERE id < 4", 1)
            .expect("update");
        assert_eq!(upd.rows_affected, Some(3));
        let e = c
            .execute_script(None, "SELECT 1; SELECT nope FROM customers", 1)
            .expect_err("error");
        assert!(e.to_string().contains("statement 2 of 2"), "{e}");
        assert_eq!(
            c.preview(
                &ObjectPath {
                    name: "rich".into(),
                    ..path
                },
                3
            )
            .expect("preview")
            .rows
            .len(),
            3
        );

        let e = execute_with_timeout(
            c.as_mut(),
            None,
            "WITH RECURSIVE g(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM g) SELECT count(*) FROM g",
            1,
            1,
        )
        .expect_err("timeout");
        assert!(matches!(e, ConnectorError::Timeout(1)), "{e}");
    }

    #[test]
    fn sqlite_export_streams_query_results() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        c.execute_script(
            None,
            "CREATE TABLE people (id INT, name VARCHAR(40), note VARCHAR(40) NULL)",
            1,
        )
        .expect("create");
        crate::check_export(c.as_mut(), None, "people");
    }

    /// Review of scan C45: a read-only export on a writable connection
    /// cannot change data, even with a statement that passes the first-word
    /// check (`WITH … DELETE … RETURNING`), and leaves the connection, and a
    /// transaction the person has open, as they were.
    #[test]
    fn sqlite_read_only_export_cannot_write() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        let count = |c: &mut Box<dyn Connector>| {
            c.execute_script(None, "SELECT count(*) FROM customers", 1)
                .expect("count")
                .result
                .rows[0][0]
                .clone()
        };
        let out = d.path().join("out.csv");
        let bad = "WITH x AS (SELECT 1) DELETE FROM customers RETURNING id";
        let e = crate::export_query_read_only(
            c.as_mut(),
            None,
            bad,
            &out,
            crate::ExportFormat::Csv,
            true,
        )
        .expect_err("writes");
        assert!(
            matches!(e, ConnectorError::ReadOnly(_) | ConnectorError::Query(_)),
            "{e}"
        );
        assert_eq!(count(&mut c).as_deref(), Some("500"), "rows were deleted");
        assert!(!out.exists());

        // An open transaction is kept, and writes work again afterwards.
        c.execute_script(None, "BEGIN; DELETE FROM customers WHERE id = 1", 1)
            .expect("begin");
        let ok = crate::export_query_read_only(
            c.as_mut(),
            None,
            "SELECT id FROM customers",
            &out,
            crate::ExportFormat::Csv,
            true,
        )
        .expect("reads");
        assert_eq!(ok.rows, 499);
        c.execute_script(None, "DELETE FROM customers WHERE id = 2; COMMIT", 1)
            .expect("still writable");
        assert_eq!(count(&mut c).as_deref(), Some("498"));
    }

    #[test]
    fn sqlite_read_only_and_missing_files() {
        let d = tempfile::tempdir().expect("tmp");
        let mut cfg = fixture(d.path());
        cfg.read_only = true;
        let before = std::fs::read(&cfg.file_path).expect("read");
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        assert!(matches!(
            c.execute_script(None, "DELETE FROM customers", 1),
            Err(ConnectorError::ReadOnly(_))
        ));
        // Even a statement that slips past the allowlist cannot write.
        let e = c
            .execute_script(None, "PRAGMA user_version = 7", 1)
            .expect_err("pragma write");
        assert!(
            matches!(e, ConnectorError::ReadOnly(_) | ConnectorError::Query(_)),
            "{e}"
        );
        assert_eq!(
            c.execute_script(None, "SELECT count(*) FROM customers", 1)
                .expect("read")
                .result
                .rows[0][0]
                .as_deref(),
            Some("500")
        );
        drop(c);
        assert_eq!(std::fs::read(&cfg.file_path).expect("read"), before);

        let mut missing = ConnectionConfig::new(Driver::Sqlite);
        missing.file_path = d.path().join("nope.db").display().to_string();
        let e = match connect(&missing, &Password::none(), &NetworkPolicy::default()) {
            Err(e) => e,
            Ok(_) => panic!("missing file opened"),
        };
        assert!(e.to_string().contains("not found"), "{e}");
        assert!(!d.path().join("nope.db").exists(), "no file may be created");
        let junk = d.path().join("junk.db");
        std::fs::write(
            &junk,
            b"definitely not sqlite, just some text that is long enough",
        )
        .expect("write");
        missing.file_path = junk.display().to_string();
        assert!(connect(&missing, &Password::none(), &NetworkPolicy::default()).is_err());
    }
}
