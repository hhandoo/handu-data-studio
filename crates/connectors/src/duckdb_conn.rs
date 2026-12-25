//! DuckDB database files.
//!
//! Connections get the same hardening as the Data Explorer's engine:
//! extension autoinstall/autoload off and the configuration locked, and
//! `INSTALL`/`LOAD` statements refused, so nothing is ever downloaded.
//! The file must already exist and be on this computer's own disks.
//! A view is previewed only after [`crate::duckdb_views`] checked what its
//! stored SQL reads.

use crate::{
    CancelHandle, ColumnInfo, ConnectionConfig, Connector, ConnectorError, ConnectorResult,
    ConstraintInfo, ConstraintKind, DbObject, Driver, IndexInfo, ObjectKind, ObjectPath,
    QueryOutcome, RowSet, RowSink, ServerInfo, TableDetails, check_read_only, single_query,
};
use duckdb::{AccessMode, Config, Connection, InterruptHandle, params_from_iter};
use hds_file_engine::analytics::{check_statement_allowed, collect, safe_settings};
use hds_file_engine::cells::{append_batch_exact, columns_from_schema};
use hds_file_engine::sql_text::{Dialect, quote_ident, split_statements_in};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Separator for list values flattened to text in metadata queries.
const SEP: char = '\u{1f}';

pub(crate) struct DuckDbConnector {
    conn: Connection,
    read_only: bool,
    cancel: Arc<DuckCancel>,
}

pub(crate) struct DuckCancel(Arc<InterruptHandle>);

impl CancelHandle for DuckCancel {
    fn cancel(&self) -> ConnectorResult<()> {
        self.0.interrupt();
        Ok(())
    }
}

fn map_err(e: duckdb::Error) -> ConnectorError {
    let text = e.to_string();
    if text.contains("INTERRUPT") || text.to_ascii_lowercase().contains("interrupted") {
        ConnectorError::Cancelled
    } else if text.contains("read-only mode") || text.contains("read only mode") {
        ConnectorError::ReadOnly(text)
    } else {
        ConnectorError::Query(text)
    }
}

impl DuckDbConnector {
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
        let mode = if config.read_only {
            AccessMode::ReadOnly
        } else {
            AccessMode::ReadWrite
        };
        let cfg = Config::default()
            .access_mode(mode)
            .and_then(|c| c.enable_autoload_extension(false))
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        let conn = Connection::open_with_flags(path, cfg)
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        conn.execute_batch(&safe_settings()).map_err(map_err)?;
        let cancel = Arc::new(DuckCancel(conn.interrupt_handle()));
        Ok(Self {
            conn,
            read_only: config.read_only,
            cancel,
        })
    }

    fn strings(&self, sql: &str, params: &[&str]) -> ConnectorResult<Vec<Vec<Option<String>>>> {
        let mut stmt = self.conn.prepare(sql).map_err(map_err)?;
        let mut rows = stmt
            .query(params_from_iter(params.iter()))
            .map_err(map_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(map_err)? {
            let n = r.as_ref().column_count();
            out.push(
                (0..n)
                    .map(|i| r.get::<_, Option<String>>(i))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_err)?,
            );
        }
        Ok(out)
    }

    fn qualified(object: &ObjectPath) -> String {
        format!(
            "{}.{}.{}",
            quote_ident(&object.database),
            quote_ident(object.schema.as_deref().unwrap_or("main")),
            quote_ident(&object.name)
        )
    }
}

fn split_list(v: Option<String>) -> Vec<String> {
    v.filter(|s| !s.is_empty())
        .map(|s| s.split(SEP).map(str::to_string).collect())
        .unwrap_or_default()
}

impl Connector for DuckDbConnector {
    fn driver(&self) -> Driver {
        Driver::DuckDb
    }

    fn server_info(&mut self) -> ConnectorResult<ServerInfo> {
        let r = self.strings("SELECT 'DuckDB ' || version(), current_database()", &[])?;
        let r = r.into_iter().next().unwrap_or_default();
        Ok(ServerInfo {
            version: r.first().cloned().flatten().unwrap_or_default(),
            current_database: r.get(1).cloned().flatten().unwrap_or_default(),
        })
    }

    fn ping(&mut self) -> ConnectorResult<()> {
        self.strings("SELECT 'ok'", &[]).map(|_| ())
    }

    fn list_databases(&mut self) -> ConnectorResult<Vec<String>> {
        Ok(self
            .strings(
                "SELECT database_name FROM duckdb_databases() WHERE NOT internal ORDER BY 1",
                &[],
            )?
            .into_iter()
            .filter_map(|r| r.into_iter().next().flatten())
            .collect())
    }

    fn list_schemas(&mut self, database: &str) -> ConnectorResult<Vec<String>> {
        Ok(self
            .strings(
                "SELECT schema_name FROM duckdb_schemas() \
                 WHERE database_name = ? AND (NOT internal OR schema_name = 'main') ORDER BY 1",
                &[database],
            )?
            .into_iter()
            .filter_map(|r| r.into_iter().next().flatten())
            .collect())
    }

    fn list_objects(
        &mut self,
        database: &str,
        schema: Option<&str>,
    ) -> ConnectorResult<Vec<DbObject>> {
        let schema = schema.unwrap_or("main");
        let rows = self.strings(
            "SELECT table_name, 'table' FROM duckdb_tables() \
               WHERE database_name = ?1 AND schema_name = ?2 AND NOT internal AND NOT temporary \
             UNION ALL SELECT view_name, 'view' FROM duckdb_views() \
               WHERE database_name = ?1 AND schema_name = ?2 AND NOT internal AND NOT temporary \
             UNION ALL SELECT sequence_name, 'sequence' FROM duckdb_sequences() \
               WHERE database_name = ?1 AND schema_name = ?2 AND NOT temporary \
             ORDER BY 2, 1",
            &[database, schema],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| DbObject {
                name: r[0].clone().unwrap_or_default(),
                kind: match r[1].as_deref() {
                    Some("view") => ObjectKind::View,
                    Some("sequence") => ObjectKind::Sequence,
                    _ => ObjectKind::Table,
                },
                detail: String::new(),
            })
            .collect())
    }

    fn describe(&mut self, object: &ObjectPath) -> ConnectorResult<TableDetails> {
        let db = object.database.as_str();
        let schema = object.schema.as_deref().unwrap_or("main");
        let t = object.name.as_str();
        let sep = SEP.to_string();
        let constraint_rows = self.strings(
            "SELECT coalesce(constraint_name, constraint_type || ' ' || constraint_index), \
                    constraint_type, constraint_text, \
                    array_to_string(constraint_column_names, ?4), referenced_table, \
                    array_to_string(referenced_column_names, ?4) \
             FROM duckdb_constraints() \
             WHERE database_name = ?1 AND schema_name = ?2 AND table_name = ?3 \
               AND constraint_type IN ('PRIMARY KEY', 'FOREIGN KEY', 'UNIQUE', 'CHECK') \
             ORDER BY constraint_index",
            &[db, schema, t, &sep],
        )?;
        let mut pk_columns: Vec<String> = Vec::new();
        let constraints: Vec<ConstraintInfo> = constraint_rows
            .into_iter()
            .filter_map(|r| {
                let kind = match r[1].as_deref() {
                    Some("PRIMARY KEY") => ConstraintKind::PrimaryKey,
                    Some("FOREIGN KEY") => ConstraintKind::ForeignKey,
                    Some("UNIQUE") => ConstraintKind::Unique,
                    Some("CHECK") => ConstraintKind::Check,
                    _ => return None,
                };
                let columns = split_list(r[3].clone());
                if kind == ConstraintKind::PrimaryKey {
                    pk_columns.extend(columns.iter().cloned());
                }
                Some(ConstraintInfo {
                    name: r[0].clone().unwrap_or_default(),
                    kind,
                    columns,
                    referenced_table: r[4].clone().filter(|s| !s.is_empty()),
                    referenced_columns: split_list(r[5].clone()),
                    definition: r[2].clone().unwrap_or_default(),
                })
            })
            .collect();
        let columns: Vec<ColumnInfo> = self
            .strings(
                "SELECT column_name, data_type, is_nullable::VARCHAR, column_default \
                 FROM duckdb_columns() \
                 WHERE database_name = ?1 AND schema_name = ?2 AND table_name = ?3 \
                 ORDER BY column_index",
                &[db, schema, t],
            )?
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                ColumnInfo {
                    primary_key: pk_columns.contains(&name),
                    name,
                    data_type: r[1].clone().unwrap_or_default(),
                    nullable: r[2].as_deref() == Some("true"),
                    default_value: r[3].clone(),
                }
            })
            .collect();
        if columns.is_empty() {
            return Err(ConnectorError::Query(format!(
                "{db}.{schema}.{t} does not exist"
            )));
        }
        let indexes = self
            .strings(
                "SELECT index_name, is_unique::VARCHAR, is_primary::VARCHAR, expressions, sql \
                 FROM duckdb_indexes() \
                 WHERE database_name = ?1 AND schema_name = ?2 AND table_name = ?3 ORDER BY 1",
                &[db, schema, t],
            )?
            .into_iter()
            .map(|r| IndexInfo {
                name: r[0].clone().unwrap_or_default(),
                unique: r[1].as_deref() == Some("true"),
                primary: r[2].as_deref() == Some("true"),
                columns: r[3]
                    .clone()
                    .map(|e| {
                        e.trim_matches(|c| c == '[' || c == ']')
                            .split(", ")
                            .map(|s| s.trim_matches('\'').to_string())
                            .collect()
                    })
                    .unwrap_or_default(),
                definition: r[4].clone().unwrap_or_default(),
            })
            .collect();
        let ddl = self
            .strings(
                "SELECT sql FROM duckdb_tables() WHERE database_name = ?1 AND schema_name = ?2 AND table_name = ?3 \
                 UNION ALL \
                 SELECT sql FROM duckdb_views() WHERE database_name = ?1 AND schema_name = ?2 AND view_name = ?3",
                &[db, schema, t],
            )?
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
        // A view's stored SQL runs here: check what it reads first (C100).
        crate::duckdb_views::check_preview(
            &self.conn,
            &object.database,
            object.schema.as_deref().unwrap_or("main"),
            &object.name,
        )?;
        let sql = format!("SELECT * FROM {} LIMIT {limit}", Self::qualified(object));
        Ok(collect(&self.conn, &sql, limit.max(1))?.0)
    }

    fn execute_script(
        &mut self,
        database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<QueryOutcome> {
        let statements = split_statements_in(sql, Dialect::DuckDb);
        if statements.is_empty() {
            return Err(ConnectorError::Query("nothing to execute".into()));
        }
        for s in &statements {
            check_statement_allowed(s)?;
            if self.read_only {
                check_read_only(Driver::DuckDb, s)?;
            }
        }
        let started = Instant::now();
        if let Some(db) = database.filter(|d| !d.is_empty()) {
            self.conn
                .execute_batch(&format!("USE {}", quote_ident(db)))
                .map_err(map_err)?;
        }
        let count = statements.len();
        let numbered = |i: usize, e: ConnectorError| match e {
            ConnectorError::Query(m) if count > 1 => {
                ConnectorError::Query(format!("statement {} of {count}: {m}", i + 1))
            }
            other => other,
        };
        for (i, s) in statements[..count - 1].iter().enumerate() {
            hds_file_engine::analytics::check_single_statement(&self.conn, s)?;
            self.conn
                .execute_batch(s)
                .map_err(|e| numbered(i, map_err(e)))?;
        }
        let (result, truncated) = collect(&self.conn, &statements[count - 1], max_rows.max(1))
            .map_err(|e| numbered(count - 1, e.into()))?;
        Ok(QueryOutcome {
            result,
            truncated,
            statements_executed: count as u32,
            rows_affected: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn stream_query(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        let statement = single_query(Driver::DuckDb, sql)?;
        check_statement_allowed(&statement)?;
        if let Some(db) = database.filter(|d| !d.is_empty()) {
            self.conn
                .execute_batch(&format!("USE {}", quote_ident(db)))
                .map_err(map_err)?;
        }
        self.stream_statement(&statement, sink)
    }

    /// DuckDB has no read-only transaction, and a file connection's access
    /// mode is set when it opens: the statement checks of
    /// [`Connector::stream_query`] are what applies.
    fn stream_query_read_only(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        self.stream_query(database, sql, sink)
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        self.cancel.clone()
    }
}

impl DuckDbConnector {
    /// Stream the rows of `statement`, which the splitter took for one
    /// query. DuckDB's `prepare` runs every statement it reads in the text
    /// but the last, so DuckDB's own parser must first read exactly one:
    /// this holds even where the splitter and DuckDB disagree.
    fn stream_statement(
        &mut self,
        statement: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        hds_file_engine::analytics::check_single_statement(&self.conn, statement)?;
        let mut stmt = self.conn.prepare(statement).map_err(map_err)?;
        let mut stream = stmt.stream_arrow([]).map_err(map_err)?;
        sink.columns(&columns_from_schema(&stream.get_schema()))?;
        let mut count = 0u64;
        for batch in stream.by_ref() {
            let batch = batch.map_err(map_err)?;
            let mut chunk = RowSet::default();
            append_batch_exact(&batch, &mut chunk, usize::MAX);
            for row in &chunk.rows {
                sink.row(row)?;
                count += 1;
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Password, connect, execute_with_timeout};
    use hds_core::NetworkPolicy;

    fn fixture(dir: &Path) -> ConnectionConfig {
        let p = dir.join("warehouse.duckdb");
        {
            let c = Connection::open(&p).expect("create");
            c.execute_batch(
                "CREATE SCHEMA sales;
                 CREATE TABLE sales.regions (id INTEGER PRIMARY KEY, name VARCHAR UNIQUE);
                 CREATE TABLE sales.orders (id INTEGER PRIMARY KEY, region INTEGER REFERENCES sales.regions(id),
                   amount DECIMAL(10,2) DEFAULT 0 CHECK (amount >= 0), note VARCHAR);
                 CREATE INDEX orders_by_amount ON sales.orders (amount);
                 CREATE VIEW sales.big AS SELECT * FROM sales.orders WHERE amount > 900;
                 CREATE SEQUENCE sales.ids;
                 INSERT INTO sales.regions SELECT range, 'r' || range FROM range(5);
                 INSERT INTO sales.orders SELECT range, range % 5, range % 1000, NULL FROM range(3000);",
            )
            .expect("fixture");
        }
        let mut cfg = ConnectionConfig::new(Driver::DuckDb);
        cfg.file_path = p.display().to_string();
        cfg
    }

    #[test]
    fn duckdb_metadata_queries_and_limits() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        assert!(c.server_info().expect("info").version.starts_with("DuckDB"));
        assert_eq!(
            c.list_databases().expect("dbs"),
            vec!["warehouse".to_string()]
        );
        let schemas = c.list_schemas("warehouse").expect("schemas");
        assert!(
            schemas.contains(&"sales".to_string()) && schemas.contains(&"main".to_string()),
            "{schemas:?}"
        );
        let objs = c.list_objects("warehouse", Some("sales")).expect("objects");
        assert_eq!(
            objs.iter()
                .map(|o| (o.name.as_str(), o.kind))
                .collect::<Vec<_>>(),
            vec![
                ("ids", ObjectKind::Sequence),
                ("orders", ObjectKind::Table),
                ("regions", ObjectKind::Table),
                ("big", ObjectKind::View)
            ]
        );
        let path = ObjectPath {
            database: "warehouse".into(),
            schema: Some("sales".into()),
            name: "orders".into(),
        };
        let o = c.describe(&path).expect("describe");
        assert_eq!(o.columns.len(), 4);
        assert!(o.columns[0].primary_key && !o.columns[0].nullable);
        assert_eq!(o.columns[2].data_type, "DECIMAL(10,2)");
        let fk = o
            .constraints
            .iter()
            .find(|k| k.kind == ConstraintKind::ForeignKey)
            .expect("fk");
        assert_eq!(fk.columns, vec!["region".to_string()]);
        assert_eq!(fk.referenced_table.as_deref(), Some("regions"));
        assert!(
            o.constraints
                .iter()
                .any(|k| k.kind == ConstraintKind::Check)
        );
        assert!(o.indexes.iter().any(|i| i.name == "orders_by_amount"));
        assert!(o.ddl.as_deref().unwrap_or("").starts_with("CREATE TABLE"));

        let out = c
            .execute_script(None, "SELECT * FROM sales.orders ORDER BY id", 25)
            .expect("select");
        assert!(out.truncated);
        assert_eq!(out.result.rows.len(), 25);
        assert_eq!(
            c.preview(
                &ObjectPath {
                    name: "big".into(),
                    ..path.clone()
                },
                4
            )
            .expect("preview")
            .rows
            .len(),
            4
        );
        assert!(c.execute_script(None, "INSTALL httpfs", 1).is_err());
        let e = c
            .execute_script(None, "SELECT 1; SELECT nope", 1)
            .expect_err("error");
        assert!(e.to_string().contains("statement 2 of 2"), "{e}");
        let e = execute_with_timeout(
            c.as_mut(),
            None,
            "SELECT count(*) FROM range(10000000000) a",
            1,
            1,
        )
        .expect_err("timeout");
        assert!(matches!(e, ConnectorError::Timeout(1)), "{e}");
        c.ping().expect("alive");
    }

    #[test]
    fn duckdb_export_streams_query_results() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        c.execute_script(
            None,
            "CREATE TABLE people (id INT, name VARCHAR(40), note VARCHAR(40))",
            1,
        )
        .expect("create");
        crate::check_export(c.as_mut(), None, "people");
    }

    /// F10/F11: a `--` comment ended by a carriage return hides the rest of
    /// the line from a splitter that only ends comments at a line feed, while
    /// DuckDB runs it. Neither an export nor a script may run the hidden COPY.
    /// F10: DuckDB's own parser decides, before `prepare`, how many
    /// statements an export holds, whatever the splitter took it for. The
    /// text is given straight to the step after the splitter, as if the
    /// splitter had read it as one query.
    #[test]
    fn exports_refuse_text_duckdb_reads_as_several_statements() {
        struct Count(u64);
        impl RowSink for Count {
            fn columns(&mut self, _: &[crate::ColumnMeta]) -> ConnectorResult<()> {
                Ok(())
            }
            fn row(&mut self, _: &[Option<String>]) -> ConnectorResult<()> {
                self.0 += 1;
                Ok(())
            }
        }
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = DuckDbConnector::open(&cfg).expect("open");
        let hidden = d.path().join("hidden.csv");
        let sql = format!(
            "COPY (SELECT 'payload') TO {}; SELECT id FROM sales.orders",
            hds_file_engine::sql_text::quote_literal(&hidden.display().to_string())
        );
        let mut count = Count(0);
        let streamed = c.stream_statement(&sql, &mut count);
        assert!(streamed.is_err(), "{streamed:?}");
        assert!(!hidden.exists(), "prepare ran the first statement");
        assert_eq!(count.0, 0);
        // One query still streams.
        let mut count = Count(0);
        assert_eq!(
            c.stream_statement("SELECT id FROM sales.orders", &mut count)
                .expect("one query"),
            3000
        );
    }

    #[test]
    fn statements_after_a_cr_ended_comment_are_never_hidden() {
        let d = tempfile::tempdir().expect("tmp");
        let cfg = fixture(d.path());
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        let hidden = d.path().join("hidden.csv");
        let sql = format!(
            "SELECT id FROM sales.orders --\r; COPY (SELECT 'payload') TO {}; SELECT 1 AS a",
            hds_file_engine::sql_text::quote_literal(&hidden.display().to_string())
        );
        let dest = d.path().join("export.csv");
        let exported = crate::export_query(
            c.as_mut(),
            None,
            &sql,
            &dest,
            hds_file_engine::export::ExportFormat::Csv,
            true,
        );
        assert!(exported.is_err(), "{exported:?}");
        assert!(!hidden.exists(), "the hidden COPY ran during an export");
        // An extension statement hidden the same way is refused too.
        // (LOAD, not INSTALL, so the test never reaches for the network.)
        let load = "CREATE TABLE s AS SELECT 1 --\r; LOAD httpfs; SELECT 1";
        let e = c.execute_script(None, load, 10).expect_err("hidden LOAD");
        assert!(e.to_string().contains("never downloads"), "{e}");
        // On a read-only connection the hidden COPY is refused as a write.
        // (Windows lets only one connection at a time open the file.)
        drop(c);
        let mut ro = cfg.clone();
        ro.read_only = true;
        let mut r = connect(&ro, &Password::none(), &NetworkPolicy::default()).expect("open");
        assert!(r.execute_script(None, &sql, 10).is_err());
        assert!(
            !hidden.exists(),
            "the hidden COPY ran on a read-only connection"
        );
    }

    #[test]
    fn duckdb_read_only_and_missing_files() {
        let d = tempfile::tempdir().expect("tmp");
        let mut cfg = fixture(d.path());
        cfg.read_only = true;
        let before = std::fs::read(&cfg.file_path).expect("read");
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        assert!(matches!(
            c.execute_script(None, "DELETE FROM sales.orders", 1),
            Err(ConnectorError::ReadOnly(_))
        ));
        assert_eq!(
            c.execute_script(None, "FROM sales.orders SELECT count(*)", 1)
                .expect("read")
                .result
                .rows[0][0]
                .as_deref(),
            Some("3000")
        );
        drop(c);
        assert_eq!(std::fs::read(&cfg.file_path).expect("read"), before);

        let mut missing = ConnectionConfig::new(Driver::DuckDb);
        missing.file_path = d.path().join("nope.duckdb").display().to_string();
        assert!(connect(&missing, &Password::none(), &NetworkPolicy::default()).is_err());
        assert!(!d.path().join("nope.duckdb").exists());
    }

    /// C100: previewing a view of a DuckDB connection file runs the view's
    /// stored SQL. A view from someone else's file that names a network
    /// share (on Windows an SMB sign-in that sends the user's hash), builds
    /// its path at run time, or runs SQL text is not previewed. `//<dir>` is
    /// a real folder on Linux, so before the check the preview read it.
    #[test]
    fn views_that_reach_network_paths_are_not_previewed() {
        let d = tempfile::tempdir().expect("tmp");
        let csv = d.path().join("x.csv");
        std::fs::write(&csv, "a\n1\n").expect("write");
        let local = csv.display().to_string().replace('\'', "''");
        // `/` and this is the network form of the same file: `//tmp/x` is
        // `/tmp/x` on Linux, `//./C:/x` is `C:/x` on Windows.
        let slashed = if cfg!(windows) {
            format!("/./{}", local.replace('\\', "/"))
        } else {
            local.clone()
        };
        let net = format!("/{slashed}");
        // The same file named as a qualified table: DuckDB joins every part
        // of a name it cannot find with '.' and reads that as a file.
        std::fs::write(d.path().join("x.c.csv"), "a\n1\n").expect("write");
        let stem = net.strip_suffix(".csv").expect("csv").to_string();
        let p = d.path().join("shared.duckdb");
        {
            let c = Connection::open(&p).expect("create");
            c.execute_batch(&format!(
                "CREATE TABLE t AS SELECT 1 AS a;
                 CREATE VIEW plain AS SELECT * FROM t;
                 CREATE VIEW local_file AS SELECT * FROM read_csv_auto('{local}');
                 CREATE VIEW local_scan AS SELECT * FROM '{local}';
                 CREATE VIEW unc_reader AS SELECT * FROM read_csv_auto('{net}', header = true);
                 CREATE VIEW unc_scan AS SELECT * FROM '{net}';
                 CREATE VIEW unc_list AS SELECT * FROM read_csv_auto(['{local}', '{net}']);
                 CREATE VIEW computed AS SELECT * FROM read_csv_auto(concat('/', '{slashed}'));
                 CREATE VIEW sql_text AS SELECT * FROM query('SELECT * FROM read_csv_auto(''{net}'')');
                 CREATE VIEW \"odd AS name\" AS SELECT * FROM unc_reader;
                 CREATE VIEW nested AS SELECT * FROM plain WHERE a IN (SELECT a FROM \"odd AS name\");
                 CREATE MACRO m() AS (SELECT count(*) FROM read_text('{net}'));
                 CREATE VIEW via_macro AS SELECT m() AS n;
                 CREATE MACRO pth() AS '{net}';
                 CREATE VIEW via_macro_arg AS SELECT * FROM read_text(pth());
                 CREATE MACRO tm() AS TABLE SELECT * FROM read_text('{net}');
                 CREATE VIEW via_table_macro AS SELECT * FROM tm();
                 CREATE MACRO harmless(x) AS x + 1;
                 CREATE VIEW via_any_macro AS SELECT harmless(a) AS b FROM t;
                 CREATE VIEW qualified AS SELECT * FROM \"{stem}\".csv;
                 CREATE VIEW qualified_quoted AS SELECT * FROM \"{stem}\".\"csv\";
                 CREATE VIEW three_part AS SELECT * FROM \"{stem}\".c.csv;
                 CREATE VIEW plain_info AS SELECT * FROM pragma_table_info('plain');
                 CREATE VIEW by_table_info AS SELECT * FROM pragma_table_info('unc_reader');
                 CREATE VIEW by_show AS SELECT * FROM pragma_show('shared.main.unc_scan');
                 CREATE VIEW by_quoted_name AS SELECT * FROM pragma_table_info('\"shared\".\"main\".\"odd AS name\"');"
            ))
            .expect("fixture");
        }
        let mut cfg = ConnectionConfig::new(Driver::DuckDb);
        cfg.file_path = p.display().to_string();
        let mut c = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
        let view = |name: &str| ObjectPath {
            database: "shared".into(),
            schema: Some("main".into()),
            name: name.into(),
        };
        for ok in ["t", "plain", "local_file", "local_scan", "plain_info"] {
            c.preview(&view(ok), 10)
                .unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        for bad in [
            "unc_reader",
            "unc_scan",
            "unc_list",
            "computed",
            "sql_text",
            "odd AS name",
            "nested",
            "via_macro",
            "via_macro_arg",
            "via_table_macro",
            "via_any_macro",
            "qualified",
            "qualified_quoted",
            "three_part",
            "by_table_info",
            "by_show",
            "by_quoted_name",
        ] {
            let e = c.preview(&view(bad), 10).expect_err(bad);
            assert!(e.to_string().contains("not previewed"), "{bad}: {e}");
        }
    }
}
