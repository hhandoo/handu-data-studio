//! MySQL and MariaDB through the `mysql` crate (rustls for TLS).
//!
//! User queries use the text protocol, so values display as the server
//! formats them. Metadata comes from `information_schema` with bound
//! parameters. MySQL has no schemas inside a database: the navigator shows
//! objects directly under each database.

use crate::util::{bytes_cell, bytes_exact, quote_mysql_ident};
use crate::{
    CancelHandle, ColumnInfo, ColumnMeta, ConnectionConfig, Connector, ConnectorError,
    ConnectorResult, ConstraintInfo, ConstraintKind, DbObject, Driver, IndexInfo, ObjectKind,
    ObjectPath, Password, QueryOutcome, RowSet, RowSink, ServerInfo, TableDetails, TlsMode,
    check_read_only, single_query,
};
use hds_core::NetworkPolicy;
use hds_file_engine::sql_text::{Dialect, split_statements_in};
use mysql::prelude::Queryable;
use mysql::{ClientIdentity, Conn, Opts, OptsBuilder, SslOpts, Value};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Instant;

const SYSTEM_DATABASES: [&str; 4] = ["information_schema", "performance_schema", "mysql", "sys"];

/// MySQL error codes we treat specially.
const ER_ACCESS_DENIED: u16 = 1045;
const ER_DBACCESS_DENIED: u16 = 1044;
const ER_QUERY_INTERRUPTED: u16 = 1317;
const ER_CANT_EXECUTE_IN_READ_ONLY_TRANSACTION: u16 = 1792;

pub(crate) struct MySqlConnector {
    conn: Conn,
    driver: Driver,
    read_only: bool,
    mariadb: bool,
    current_db: Option<String>,
    cancel: Arc<MySqlCancel>,
}

pub(crate) struct MySqlCancel {
    opts: Opts,
    policy: NetworkPolicy,
    connection_id: Mutex<u32>,
}

impl CancelHandle for MySqlCancel {
    fn cancel(&self) -> ConnectorResult<()> {
        let id = *self.connection_id.lock();
        // Cancelling opens a new connection to the server.
        crate::check_network(&self.policy)?;
        let mut killer = Conn::new(self.opts.clone()).map_err(map_err)?;
        match killer.query_drop(format!("KILL QUERY {id}")) {
            Ok(()) => Ok(()),
            // The connection finished in the meantime: nothing to cancel.
            Err(mysql::Error::MySqlError(e)) if e.code == 1094 => Ok(()),
            Err(e) => Err(map_err(e)),
        }
    }
}

fn map_err(e: mysql::Error) -> ConnectorError {
    match e {
        mysql::Error::MySqlError(m) => match m.code {
            ER_QUERY_INTERRUPTED => ConnectorError::Cancelled,
            ER_ACCESS_DENIED | ER_DBACCESS_DENIED => ConnectorError::Auth(m.message),
            ER_CANT_EXECUTE_IN_READ_ONLY_TRANSACTION => {
                ConnectorError::ReadOnly(format!("ERROR {} ({}): {}", m.code, m.state, m.message))
            }
            _ => ConnectorError::Query(format!("ERROR {} ({}): {}", m.code, m.state, m.message)),
        },
        mysql::Error::TlsError(t) => ConnectorError::Tls(t.to_string()),
        mysql::Error::IoError(io) => ConnectorError::Disconnected(io.to_string()),
        mysql::Error::CodecError(c) => ConnectorError::Disconnected(c.to_string()),
        mysql::Error::DriverError(d) => {
            let text = d.to_string();
            if text.to_ascii_lowercase().contains("tls")
                || text.to_ascii_lowercase().contains("ssl")
            {
                ConnectorError::Tls(text)
            } else {
                ConnectorError::Connect(text)
            }
        }
        other => ConnectorError::Query(other.to_string()),
    }
}

/// Map a connection-time error: I/O errors there are connect failures, not
/// lost connections.
fn map_connect_err(e: mysql::Error) -> ConnectorError {
    match e {
        mysql::Error::IoError(io) => ConnectorError::Connect(io.to_string()),
        mysql::Error::CodecError(c) => ConnectorError::Connect(c.to_string()),
        other => map_err(other),
    }
}

/// Render a value from either protocol as display text.
fn value_text(v: &Value) -> Option<String> {
    match v {
        Value::Bytes(b) => Some(bytes_cell(b)),
        other => value_exact(other),
    }
}

/// A value as streamed and exported: long text and binary values in full.
fn value_exact(v: &Value) -> Option<String> {
    match v {
        Value::NULL => None,
        Value::Bytes(b) => Some(bytes_exact(b)),
        Value::Int(i) => Some(i.to_string()),
        Value::UInt(u) => Some(u.to_string()),
        Value::Float(f) => Some(f.to_string()),
        Value::Double(d) => Some(d.to_string()),
        Value::Date(y, mo, d, h, mi, s, us) => Some(if *us > 0 {
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{us:06}")
        } else {
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
        }),
        Value::Time(neg, days, h, mi, s, us) => {
            let hours = u32::from(*h) + days * 24;
            let sign = if *neg { "-" } else { "" };
            Some(if *us > 0 {
                format!("{sign}{hours:02}:{mi:02}:{s:02}.{us:06}")
            } else {
                format!("{sign}{hours:02}:{mi:02}:{s:02}")
            })
        }
    }
}

fn type_label(t: mysql::consts::ColumnType) -> String {
    let raw = format!("{t:?}");
    raw.strip_prefix("MYSQL_TYPE_").unwrap_or(&raw).to_string()
}

impl MySqlConnector {
    pub(crate) fn connect(
        config: &ConnectionConfig,
        password: &Password,
        policy: NetworkPolicy,
    ) -> ConnectorResult<Self> {
        let ssl = match config.tls.mode {
            TlsMode::Disable => None,
            TlsMode::Prefer => {
                return Err(ConnectorError::Config(
                    "TLS \"prefer\" is not available for MySQL/MariaDB".into(),
                ));
            }
            TlsMode::Require => Some(
                SslOpts::default()
                    .with_danger_accept_invalid_certs(true)
                    .with_danger_skip_domain_validation(true),
            ),
            TlsMode::VerifyFull => {
                let mut o = SslOpts::default();
                if !config.tls.ca_cert_path.trim().is_empty() {
                    o = o.with_root_cert_path(Some(std::path::PathBuf::from(
                        config.tls.ca_cert_path.trim(),
                    )));
                }
                Some(o)
            }
        }
        .map(|o| {
            if config.tls.client_cert_path.is_empty() {
                o
            } else {
                o.with_client_identity(Some(ClientIdentity::new(
                    std::path::PathBuf::from(&config.tls.client_cert_path),
                    std::path::PathBuf::from(&config.tls.client_key_path),
                )))
            }
        });
        if ssl.is_some() {
            crate::tls::install_default_provider();
        }
        let db = Some(config.database.trim())
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        let opts: Opts = OptsBuilder::new()
            .ip_or_hostname(Some(config.host.trim()))
            .tcp_port(config.port)
            .user(Some(config.username.trim()))
            .pass(Some(password.expose()).filter(|p| !p.is_empty()))
            .db_name(db.clone())
            .prefer_socket(false)
            .tcp_connect_timeout(Some(config.connect_timeout()))
            .ssl_opts(ssl)
            .into();
        let mut conn = Conn::new(opts.clone()).map_err(map_connect_err)?;
        let version: String = conn
            .query_first("SELECT VERSION()")
            .map_err(map_err)?
            .unwrap_or_default();
        if config.read_only {
            conn.query_drop("SET SESSION TRANSACTION READ ONLY")
                .map_err(map_err)?;
        }
        let cancel = Arc::new(MySqlCancel {
            opts,
            policy,
            connection_id: Mutex::new(conn.connection_id()),
        });
        Ok(Self {
            conn,
            driver: config.driver,
            read_only: config.read_only,
            mariadb: version.to_ascii_lowercase().contains("mariadb"),
            current_db: db,
            cancel,
        })
    }

    /// Have the server parse `statement` as a prepared statement, which
    /// holds exactly one: a second statement the splitter missed (behind a
    /// backslash escape or a comment) is a syntax error here and never runs.
    /// A statement the prepared protocol does not support (error 1295) was
    /// still parsed as one, so it passes.
    fn check_one_statement(&mut self, statement: &str) -> ConnectorResult<()> {
        match self.conn.prep(statement) {
            Ok(stmt) => {
                if let Err(e) = self.conn.close(stmt) {
                    tracing::debug!(error = %e, "closing a checked statement failed");
                }
                Ok(())
            }
            Err(mysql::Error::MySqlError(e)) if e.code == 1295 => Ok(()),
            Err(e) => Err(map_err(e)),
        }
    }

    fn use_db(&mut self, database: Option<&str>) -> ConnectorResult<()> {
        if let Some(db) = database.filter(|d| !d.is_empty())
            && self.current_db.as_deref() != Some(db)
        {
            self.conn.select_db(db).map_err(map_err)?;
            self.current_db = Some(db.to_string());
        }
        Ok(())
    }

    fn rows(&mut self, sql: &str, params: Vec<Value>) -> ConnectorResult<Vec<Vec<Option<String>>>> {
        let rows: Vec<mysql::Row> = self.conn.exec(sql, params).map_err(map_err)?;
        Ok(rows
            .into_iter()
            .map(|r| r.unwrap().iter().map(value_text).collect())
            .collect())
    }

    /// Run one statement with the text protocol, keeping at most `max_rows`.
    fn run_text(
        &mut self,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<(RowSet, bool, Option<u64>)> {
        let cancel = self.cancel.clone();
        let mut result = self.conn.query_iter(sql).map_err(map_err)?;
        let mut out = RowSet::default();
        let mut truncated = false;
        let mut affected = None;
        if let Some(mut set) = result.iter() {
            out.columns = set
                .columns()
                .as_ref()
                .iter()
                .map(|c| ColumnMeta {
                    name: c.name_str().to_string(),
                    data_type: type_label(c.column_type()),
                })
                .collect();
            if out.columns.is_empty() {
                // No result set: the OK packet is current until iterated.
                affected = Some(set.affected_rows());
            }
            for row in set.by_ref() {
                let row = row.map_err(map_err)?;
                if out.rows.len() >= max_rows {
                    truncated = true;
                    break;
                }
                out.rows.push(row.unwrap().iter().map(value_text).collect());
            }
        }
        if truncated {
            // Stop the server from sending the rest; dropping the result
            // then drains only what is already in flight.
            if let Err(e) = cancel.cancel() {
                tracing::debug!(error = %e, "cancel after row limit failed; draining");
            }
        }
        drop(result);
        Ok((out, truncated, affected))
    }

    /// Stream the rows of one query to `sink`; see [`Connector::stream_query`].
    fn stream_text(&mut self, sql: &str, sink: &mut dyn RowSink) -> ConnectorResult<u64> {
        let cancel = self.cancel.clone();
        let mut result = self.conn.query_iter(sql).map_err(map_err)?;
        let mut rows = 0u64;
        let mut failure = None;
        if let Some(mut set) = result.iter() {
            let columns: Vec<ColumnMeta> = set
                .columns()
                .as_ref()
                .iter()
                .map(|c| ColumnMeta {
                    name: c.name_str().to_string(),
                    data_type: type_label(c.column_type()),
                })
                .collect();
            if !columns.is_empty() {
                failure = sink.columns(&columns).err();
            }
            if failure.is_none() {
                for row in set.by_ref() {
                    let row = row.map_err(map_err)?;
                    let cells: Vec<Option<String>> = row.unwrap().iter().map(value_exact).collect();
                    if let Err(e) = sink.row(&cells) {
                        failure = Some(e);
                        break;
                    }
                    rows += 1;
                }
            }
        }
        if failure.is_some()
            && let Err(e) = cancel.cancel()
        {
            tracing::debug!(error = %e, "cancel after a failed export failed; draining");
        }
        drop(result);
        match failure {
            Some(e) => Err(e),
            None => Ok(rows),
        }
    }
}

impl Connector for MySqlConnector {
    fn driver(&self) -> Driver {
        self.driver
    }

    fn server_info(&mut self) -> ConnectorResult<ServerInfo> {
        let rows = self.rows("SELECT VERSION(), DATABASE()", vec![])?;
        let r = rows.into_iter().next().unwrap_or_default();
        Ok(ServerInfo {
            version: r.first().cloned().flatten().unwrap_or_default(),
            current_database: r.get(1).cloned().flatten().unwrap_or_default(),
        })
    }

    fn ping(&mut self) -> ConnectorResult<()> {
        self.conn.ping().map_err(map_err)
    }

    fn list_databases(&mut self) -> ConnectorResult<Vec<String>> {
        let names: Vec<String> = self.conn.query("SHOW DATABASES").map_err(map_err)?;
        Ok(names
            .into_iter()
            .filter(|n| !SYSTEM_DATABASES.contains(&n.to_ascii_lowercase().as_str()))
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
        let mut out = Vec::new();
        for r in self.rows(
            "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
            vec![database.into()],
        )? {
            let name = r.first().cloned().flatten().unwrap_or_default();
            let kind = match r.get(1).cloned().flatten().unwrap_or_default().as_str() {
                "VIEW" | "SYSTEM VIEW" => ObjectKind::View,
                "SEQUENCE" => ObjectKind::Sequence,
                _ => ObjectKind::Table,
            };
            out.push(DbObject {
                name,
                kind,
                detail: String::new(),
            });
        }
        for r in self.rows(
            "SELECT ROUTINE_NAME, ROUTINE_TYPE FROM information_schema.ROUTINES \
             WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_NAME",
            vec![database.into()],
        )? {
            let kind = match r.get(1).cloned().flatten().unwrap_or_default().as_str() {
                "PROCEDURE" => ObjectKind::Procedure,
                "FUNCTION" => ObjectKind::Function,
                _ => continue,
            };
            out.push(DbObject {
                name: r.first().cloned().flatten().unwrap_or_default(),
                kind,
                detail: String::new(),
            });
        }
        Ok(out)
    }

    fn describe(&mut self, object: &ObjectPath) -> ConnectorResult<TableDetails> {
        let db: Value = object.database.as_str().into();
        let table: Value = object.name.as_str().into();
        let col_rows = self.rows(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, COLUMN_KEY \
             FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
             ORDER BY ORDINAL_POSITION",
            vec![db.clone(), table.clone()],
        )?;
        if col_rows.is_empty() {
            return Err(ConnectorError::Query(format!(
                "{}.{} does not exist",
                object.database, object.name
            )));
        }
        let mariadb = self.mariadb;
        let columns = col_rows
            .into_iter()
            .map(|r| {
                let get = |i: usize| r.get(i).cloned().flatten();
                let mut default_value = get(3);
                // MariaDB reports "no default" on nullable columns as the
                // bare word NULL (string defaults are quoted).
                if mariadb && default_value.as_deref() == Some("NULL") {
                    default_value = None;
                }
                ColumnInfo {
                    name: get(0).unwrap_or_default(),
                    data_type: get(1).unwrap_or_default(),
                    nullable: get(2).as_deref() == Some("YES"),
                    default_value,
                    primary_key: get(4).as_deref() == Some("PRI"),
                }
            })
            .collect();

        let mut indexes: Vec<IndexInfo> = Vec::new();
        for r in self.rows(
            "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY INDEX_NAME, SEQ_IN_INDEX",
            vec![db.clone(), table.clone()],
        )? {
            let name = r.first().cloned().flatten().unwrap_or_default();
            let column = r
                .get(2)
                .cloned()
                .flatten()
                .unwrap_or_else(|| "(expression)".into());
            match indexes.last_mut() {
                Some(last) if last.name == name => last.columns.push(column),
                _ => indexes.push(IndexInfo {
                    primary: name == "PRIMARY",
                    unique: r.get(1).cloned().flatten().as_deref() == Some("0"),
                    name,
                    columns: vec![column],
                    definition: String::new(),
                }),
            }
        }

        let mut constraints: Vec<ConstraintInfo> = Vec::new();
        for r in self.rows(
            "SELECT tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE, k.COLUMN_NAME, \
                    k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME \
             FROM information_schema.TABLE_CONSTRAINTS tc \
             LEFT JOIN information_schema.KEY_COLUMN_USAGE k \
               ON k.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
              AND k.TABLE_SCHEMA = tc.TABLE_SCHEMA AND k.TABLE_NAME = tc.TABLE_NAME \
             WHERE tc.TABLE_SCHEMA = ? AND tc.TABLE_NAME = ? \
             ORDER BY tc.CONSTRAINT_NAME, k.ORDINAL_POSITION",
            vec![db.clone(), table.clone()],
        )? {
            let get = |i: usize| r.get(i).cloned().flatten();
            let name = get(0).unwrap_or_default();
            let kind = match get(1).unwrap_or_default().as_str() {
                "PRIMARY KEY" => ConstraintKind::PrimaryKey,
                "FOREIGN KEY" => ConstraintKind::ForeignKey,
                "UNIQUE" => ConstraintKind::Unique,
                "CHECK" => ConstraintKind::Check,
                _ => continue,
            };
            let referenced = match (get(3), get(4)) {
                (Some(s), Some(t)) => Some(format!("{s}.{t}")),
                _ => None,
            };
            match constraints.last_mut() {
                Some(last) if last.name == name && last.kind == kind => {
                    last.columns.extend(get(2));
                    last.referenced_columns.extend(get(5));
                }
                _ => constraints.push(ConstraintInfo {
                    name,
                    kind,
                    columns: get(2).into_iter().collect(),
                    referenced_table: referenced,
                    referenced_columns: get(5).into_iter().collect(),
                    definition: String::new(),
                }),
            }
        }
        match self.rows(
            "SELECT cc.CONSTRAINT_NAME, cc.CHECK_CLAUSE FROM information_schema.CHECK_CONSTRAINTS cc \
             JOIN information_schema.TABLE_CONSTRAINTS tc \
               ON tc.CONSTRAINT_SCHEMA = cc.CONSTRAINT_SCHEMA AND tc.CONSTRAINT_NAME = cc.CONSTRAINT_NAME \
             WHERE tc.TABLE_SCHEMA = ? AND tc.TABLE_NAME = ? AND tc.CONSTRAINT_TYPE = 'CHECK'",
            vec![db, table],
        ) {
            Ok(checks) => {
                for r in checks {
                    let name = r.first().cloned().flatten().unwrap_or_default();
                    let clause = r.get(1).cloned().flatten().unwrap_or_default();
                    if let Some(c) = constraints
                        .iter_mut()
                        .find(|c| c.kind == ConstraintKind::Check && c.name == name)
                    {
                        c.definition = format!("CHECK ({clause})");
                    }
                }
            }
            // Servers before MySQL 8.0.16 / MariaDB 10.2 have no such view.
            Err(e) => tracing::warn!(error = %e, "check constraint definitions unavailable"),
        }

        let ddl_sql = format!(
            "SHOW CREATE TABLE {}.{}",
            quote_mysql_ident(&object.database),
            quote_mysql_ident(&object.name)
        );
        let ddl = self
            .conn
            .query_first::<mysql::Row, _>(ddl_sql)
            .map_err(map_err)?
            .and_then(|r| r.unwrap().get(1).and_then(value_text));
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
            quote_mysql_ident(&object.database),
            quote_mysql_ident(&object.name)
        );
        Ok(self.run_text(&sql, limit)?.0)
    }

    fn execute_script(
        &mut self,
        database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<QueryOutcome> {
        let statements = split_statements_in(sql, Dialect::MySql);
        if statements.is_empty() {
            return Err(ConnectorError::Query("nothing to execute".into()));
        }
        if self.read_only {
            for s in &statements {
                check_read_only(self.driver, s)?;
            }
        }
        self.use_db(database)?;
        if self.read_only {
            for s in &statements {
                self.check_one_statement(s)?;
            }
        }
        let started = Instant::now();
        if self.read_only {
            self.conn
                .query_drop("START TRANSACTION READ ONLY")
                .map_err(map_err)?;
        }
        let count = statements.len();
        let mut last = (RowSet::default(), false, None);
        let mut failure = None;
        for (i, s) in statements.iter().enumerate() {
            // The driver always enables multi-statement text queries, so a
            // writable connection also has the server parse each statement
            // first, just before it runs (it may use what the one before it
            // created): text that holds more than one statement never runs.
            let checked = if self.read_only {
                Ok(())
            } else {
                self.check_one_statement(s)
            };
            let res = checked.and_then(|()| {
                if i + 1 == count {
                    self.run_text(s, max_rows.max(1))
                } else {
                    self.conn
                        .query_drop(s)
                        .map(|_| (RowSet::default(), false, None))
                        .map_err(map_err)
                }
            });
            match res {
                Ok(r) => last = r,
                Err(e) => {
                    failure = Some(match e {
                        ConnectorError::Query(m) if count > 1 => {
                            ConnectorError::Query(format!("statement {} of {count}: {m}", i + 1))
                        }
                        other => other,
                    });
                    break;
                }
            }
        }
        if self.read_only
            && let Err(e) = self.conn.query_drop("ROLLBACK")
        {
            tracing::debug!(error = %e, "rollback after read-only script failed");
        }
        if let Some(e) = failure {
            return Err(e);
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
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        let statement = single_query(self.driver, sql)?;
        self.use_db(database)?;
        self.check_one_statement(&statement)?;
        if self.read_only {
            self.conn
                .query_drop("START TRANSACTION READ ONLY")
                .map_err(map_err)?;
        }
        let out = self.stream_text(&statement, sink);
        if self.read_only
            && let Err(e) = self.conn.query_drop("ROLLBACK")
        {
            tracing::debug!(error = %e, "rollback after read-only export failed");
        }
        out
    }

    /// The session's next transactions read-only for the query, so with
    /// autocommit the query runs in one. In a transaction the person has
    /// open (a `START TRANSACTION` in SQL Studio) MySQL keeps that
    /// transaction's mode, so there only the statement checks apply.
    fn stream_query_read_only(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        if self.read_only {
            return self.stream_query(database, sql, sink);
        }
        let statement = single_query(self.driver, sql)?;
        self.use_db(database)?;
        self.check_one_statement(&statement)?;
        self.conn
            .query_drop("SET SESSION TRANSACTION READ ONLY")
            .map_err(map_err)?;
        let out = self.stream_text(&statement, sink);
        self.conn
            .query_drop("SET SESSION TRANSACTION READ WRITE")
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

// Run with a server: HDS_TEST_MYSQL="host=127.0.0.1 port=3306 user=hds password=… dbname=hds_test"
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{connect, execute_with_timeout};
    use hds_core::NetworkPolicy;

    fn config() -> Option<(ConnectionConfig, Password)> {
        let raw = std::env::var("HDS_TEST_MYSQL").ok()?;
        let mut c = ConnectionConfig::new(Driver::MySql);
        let mut pw = String::new();
        for kv in raw.split_whitespace() {
            let (k, v) = kv.split_once('=')?;
            match k {
                "host" => c.host = v.into(),
                "port" => c.port = v.parse().ok()?,
                "user" => c.username = v.into(),
                "password" => pw = v.into(),
                "dbname" => c.database = v.into(),
                _ => {}
            }
        }
        c.tls.mode = TlsMode::Disable;
        Some((c, Password::new(pw)))
    }

    /// Review of scan C45: on a writable connection a read-only export
    /// cannot change data through a function that deletes rows, and the
    /// connection is writable afterwards.
    #[test]
    #[ignore = "needs a MySQL or MariaDB server (HDS_TEST_MYSQL)"]
    fn read_only_export_on_a_writable_connection() {
        let Some((cfg, pw)) = config() else {
            eprintln!("HDS_TEST_MYSQL not set; MySQL tests need a server");
            return;
        };
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let t = format!("hds_ro_export_{}", std::process::id());
        c.execute_script(
            None,
            &format!(
                "DROP TABLE IF EXISTS {t}; DROP FUNCTION IF EXISTS {t}_f; \
                 CREATE TABLE {t} (id INT); INSERT INTO {t} VALUES (1), (2)"
            ),
            1,
        )
        .expect("create");
        // The app's splitter would cut the body at its `;`: create it with
        // the client library directly.
        let opts: Opts = OptsBuilder::new()
            .ip_or_hostname(Some(cfg.host.clone()))
            .tcp_port(cfg.port)
            .user(Some(cfg.username.clone()))
            .pass(Some(pw.expose().to_string()))
            .db_name(Some(cfg.database.clone()))
            .into();
        Conn::new(opts)
            .and_then(|mut admin| {
                admin.query_drop(format!(
                    "CREATE FUNCTION {t}_f() RETURNS INT MODIFIES SQL DATA \
                     BEGIN DELETE FROM {t}; RETURN 1; END"
                ))
            })
            .expect("function");
        let dir = tempfile::tempdir().expect("tmp");
        let out = dir.path().join("out.csv");
        let count = |c: &mut Box<dyn Connector>| {
            c.execute_script(None, &format!("SELECT count(*) FROM {t}"), 1)
                .expect("count")
                .result
                .rows[0][0]
                .clone()
        };
        let e = crate::export_query_read_only(
            c.as_mut(),
            None,
            &format!("SELECT {t}_f()"),
            &out,
            crate::ExportFormat::Csv,
            true,
        )
        .expect_err("writes");
        assert!(
            matches!(e, ConnectorError::ReadOnly(_) | ConnectorError::Query(_)),
            "{e}"
        );
        assert_eq!(
            count(&mut c).as_deref(),
            Some("2"),
            "the function deleted rows"
        );
        let ok = crate::export_query_read_only(
            c.as_mut(),
            None,
            &format!("SELECT id FROM {t}"),
            &out,
            crate::ExportFormat::Csv,
            true,
        )
        .expect("reads");
        assert_eq!(ok.rows, 2);
        c.execute_script(None, &format!("INSERT INTO {t} VALUES (3)"), 1)
            .expect("writable again");
        assert_eq!(count(&mut c).as_deref(), Some("3"));
        c.execute_script(None, &format!("DROP FUNCTION {t}_f; DROP TABLE {t}"), 1)
            .expect("drop");
    }

    #[test]
    #[ignore = "needs a MySQL or MariaDB server (HDS_TEST_MYSQL)"]
    fn blocking_database_connections_stops_the_cancel_connection() {
        let Some((cfg, pw)) = config() else {
            eprintln!("HDS_TEST_MYSQL not set; MySQL tests need a server");
            return;
        };
        let policy = NetworkPolicy::default();
        let mut c = connect(&cfg, &pw, &policy).expect("connect");
        let cancel = c.cancel_handle();
        let mut settings = policy.settings();
        settings.block_database_connections = true;
        policy.update(settings);
        c.execute_script(None, "SELECT 1", 1)
            .expect("same connection");
        let e = cancel
            .cancel()
            .expect_err("a cancel connection while blocked");
        assert!(matches!(e, ConnectorError::NetworkBlocked(_)), "{e}");
        settings.block_database_connections = false;
        policy.update(settings);
        cancel.cancel().expect("allowed again");
    }

    #[test]
    #[ignore = "needs a MySQL or MariaDB server (HDS_TEST_MYSQL)"]
    fn mysql_export_streams_query_results() {
        let Some((cfg, pw)) = config() else {
            eprintln!("HDS_TEST_MYSQL not set; MySQL tests need a server");
            return;
        };
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let table = format!("hds_export_{}", std::process::id());
        c.execute_script(
            None,
            &format!("DROP TABLE IF EXISTS {table}; CREATE TABLE {table} (id INT, name VARCHAR(40), note VARCHAR(40))"),
            1,
        )
        .expect("create");
        crate::check_export(c.as_mut(), None, &table);
        let mut ro_cfg = cfg.clone();
        ro_cfg.read_only = true;
        let mut ro = connect(&ro_cfg, &pw, &NetworkPolicy::default()).expect("connect read-only");
        let dir = tempfile::tempdir().expect("tmp");
        let out = crate::export_query(
            ro.as_mut(),
            None,
            &format!("SELECT * FROM {table}"),
            &dir.path().join("ro.csv"),
            crate::ExportFormat::Csv,
            false,
        )
        .expect("read-only export");
        assert_eq!(out.rows, 1500);
        c.execute_script(None, &format!("DROP TABLE {table}"), 1)
            .expect("drop");
    }

    /// The server, not the splitter, decides what one statement is, on
    /// writable connections too: with NO_BACKSLASH_ESCAPES the splitter's
    /// backslash rule is wrong, and a MariaDB server runs `/*M!` comments.
    #[test]
    #[ignore = "needs a MySQL or MariaDB server (HDS_TEST_MYSQL)"]
    fn writable_connections_never_run_statements_the_splitter_missed() {
        let Some((cfg, pw)) = config() else {
            eprintln!("HDS_TEST_MYSQL not set; MySQL tests need a server");
            return;
        };
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let table = format!("hds_hidden_{}", std::process::id());
        c.execute_script(None, &format!("DROP TABLE IF EXISTS {table}"), 1)
            .expect("clean");
        let script = format!(
            "SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES'; SELECT '\\' ; CREATE TABLE {table} (a INT); -- '"
        );
        assert!(c.execute_script(None, &script, 1).is_err());
        if c.server_info()
            .expect("info")
            .version
            .to_ascii_lowercase()
            .contains("mariadb")
        {
            let hidden = format!("SELECT 1 /*M! ; CREATE TABLE {table} (a INT) */");
            assert!(c.execute_script(None, &hidden, 1).is_err());
        }
        let exists = c
            .execute_script(
                None,
                &format!(
                    "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '{table}'"
                ),
                1,
            )
            .expect("look");
        assert_eq!(
            exists.result.rows[0][0].as_deref(),
            Some("0"),
            "a hidden statement ran"
        );
        // Ordinary scripts, procedures included, still run statement by statement.
        c.execute_script(
            None,
            &format!(
                "CREATE TABLE {table} (a INT); INSERT INTO {table} VALUES (1); DROP TABLE {table}"
            ),
            1,
        )
        .expect("ordinary script");
    }

    #[test]
    #[ignore = "needs a MySQL or MariaDB server (HDS_TEST_MYSQL)"]
    fn mysql_end_to_end() {
        let Some((cfg, pw)) = config() else {
            eprintln!("HDS_TEST_MYSQL not set; MySQL tests need a server");
            return;
        };
        let policy = NetworkPolicy::default();
        let mut c = connect(&cfg, &pw, &policy).expect("connect");
        let info = c.server_info().expect("info");
        assert_eq!(info.current_database, cfg.database);
        c.execute_script(
            None,
            "DROP TABLE IF EXISTS hds_orders; DROP TABLE IF EXISTS hds_customers; DROP VIEW IF EXISTS hds_rich;
             DROP PROCEDURE IF EXISTS hds_noop;
             CREATE TABLE hds_customers (id INT PRIMARY KEY, name VARCHAR(50) NOT NULL, balance DECIMAL(10,2) DEFAULT 0,
               note TEXT, photo BLOB, CONSTRAINT positive CHECK (balance >= 0)) ENGINE=InnoDB;
             CREATE TABLE hds_orders (id INT AUTO_INCREMENT PRIMARY KEY, customer_id INT, placed DATE,
               UNIQUE KEY one_per_day (customer_id, placed),
               CONSTRAINT fk_cust FOREIGN KEY (customer_id) REFERENCES hds_customers(id)) ENGINE=InnoDB;
             CREATE VIEW hds_rich AS SELECT * FROM hds_customers WHERE balance > 100;
             CREATE PROCEDURE hds_noop() SELECT 1;
             INSERT INTO hds_customers (id, name, balance, photo)
               SELECT n, CONCAT('name ', n), n * 1.5, X'FF00' FROM (
                 SELECT a.d + b.d * 10 + c.d * 100 + e.d * 1000 + 1 AS n
                 FROM (SELECT 0 d UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4
                       UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) a,
                      (SELECT 0 d UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4
                       UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) b,
                      (SELECT 0 d UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4
                       UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) c,
                      (SELECT 0 d UNION ALL SELECT 1 UNION ALL SELECT 2) e
               ) g;",
            10,
        )
        .expect("setup");

        assert!(c.list_databases().expect("dbs").contains(&cfg.database));
        assert!(c.list_schemas(&cfg.database).expect("schemas").is_empty());
        let objs = c.list_objects(&cfg.database, None).expect("objects");
        let find = |n: &str| objs.iter().find(|o| o.name == n).map(|o| o.kind);
        assert_eq!(find("hds_customers"), Some(ObjectKind::Table));
        assert_eq!(find("hds_rich"), Some(ObjectKind::View));
        assert_eq!(find("hds_noop"), Some(ObjectKind::Procedure));

        let path = ObjectPath {
            database: cfg.database.clone(),
            schema: None,
            name: "hds_orders".into(),
        };
        let d = c.describe(&path).expect("describe");
        assert_eq!(d.columns.len(), 3);
        assert!(d.columns[0].primary_key);
        let uk = d
            .indexes
            .iter()
            .find(|i| i.name == "one_per_day")
            .expect("unique index");
        assert!(uk.unique && uk.columns == vec!["customer_id".to_string(), "placed".to_string()]);
        let fk = d
            .constraints
            .iter()
            .find(|k| k.kind == ConstraintKind::ForeignKey)
            .expect("fk");
        assert_eq!(
            fk.referenced_table.as_deref(),
            Some(&*format!("{}.hds_customers", cfg.database))
        );
        assert_eq!(fk.referenced_columns, vec!["id".to_string()]);
        assert!(d.ddl.as_deref().unwrap_or("").contains("CREATE TABLE"));
        let cust = c
            .describe(&ObjectPath {
                name: "hds_customers".into(),
                ..path.clone()
            })
            .expect("customers");
        assert!(
            cust.constraints
                .iter()
                .any(|k| k.kind == ConstraintKind::Check && k.definition.contains(">="))
        );
        assert_eq!(cust.columns[2].default_value.as_deref(), Some("0.00"));
        assert_eq!(cust.columns[3].default_value, None);

        let out = c
            .execute_script(
                None,
                "SELECT id, balance, note, photo FROM hds_customers ORDER BY id",
                50,
            )
            .expect("select");
        assert!(out.truncated);
        assert_eq!(out.result.rows.len(), 50);
        assert_eq!(
            out.result.rows[0],
            vec![
                Some("1".into()),
                Some("1.50".into()),
                None,
                Some("\\xff00 (2 bytes)".into())
            ]
        );
        assert_eq!(out.result.columns[1].data_type, "NEWDECIMAL");
        let n = c
            .execute_script(None, "SELECT COUNT(*) FROM hds_customers", 1)
            .expect("count");
        assert_eq!(n.result.rows[0][0].as_deref(), Some("3000"));
        let upd = c
            .execute_script(None, "UPDATE hds_customers SET note = 'x' WHERE id <= 4", 1)
            .expect("update");
        assert_eq!(upd.rows_affected, Some(4));
        assert_eq!(
            c.preview(
                &ObjectPath {
                    name: "hds_rich".into(),
                    ..path.clone()
                },
                7
            )
            .expect("preview")
            .rows
            .len(),
            7
        );

        let e = c
            .execute_script(None, "SELECT 1; SELECT nope FROM hds_customers", 1)
            .expect_err("err");
        assert!(
            e.to_string().contains("statement 2 of 2") && e.to_string().contains("nope"),
            "{e}"
        );

        let e =
            execute_with_timeout(c.as_mut(), None, "SELECT SLEEP(30)", 1, 1).expect_err("timeout");
        assert!(matches!(e, ConnectorError::Timeout(1)), "{e}");
        c.ping().expect("still alive");

        let mut ro_cfg = cfg.clone();
        ro_cfg.read_only = true;
        let mut ro = connect(&ro_cfg, &pw, &policy).expect("connect ro");
        assert!(matches!(
            ro.execute_script(None, "DELETE FROM hds_customers", 1),
            Err(ConnectorError::ReadOnly(_))
        ));
        assert!(
            ro.execute_script(None, "SELECT COUNT(*) FROM hds_customers", 1)
                .is_ok()
        );
        // Security audit: a backslash escape ends a standard-SQL string early
        // and hid a COMMIT and a write; executable comments run as code; and
        // comments between INTO and OUTFILE.
        for hidden in [
            "SELECT 'a\\''; COMMIT; SET SESSION TRANSACTION READ WRITE; DELETE FROM hds_customers; -- '",
            "SELECT 1 /*!50000 ; DELETE FROM hds_customers */",
            "SELECT 1 INTO/**/OUTFILE '/tmp/hds_audit_outfile'",
            "SELECT 1 /*!INTO OUTFILE '/tmp/hds_audit_outfile' */",
        ] {
            assert!(ro.execute_script(None, hidden, 1).is_err(), "{hidden}");
        }
        let n = c
            .execute_script(None, "SELECT COUNT(*) FROM hds_customers", 1)
            .expect("count");
        assert_ne!(
            n.result.rows[0][0].as_deref(),
            Some("0"),
            "nothing was deleted"
        );
        assert!(
            ro.execute_script(None, "SHOW TABLES", 1).is_ok(),
            "statements the prepared protocol may not support still run"
        );

        let e = match connect(&cfg, &Password::new("wrong"), &policy) {
            Err(e) => e,
            Ok(_) => panic!("connected with a wrong password"),
        };
        assert!(matches!(e, ConnectorError::Auth(_)), "{e}");
        c.execute_script(None, "DROP VIEW hds_rich; DROP TABLE hds_orders; DROP TABLE hds_customers; DROP PROCEDURE hds_noop", 1)
            .expect("cleanup");
    }
}
