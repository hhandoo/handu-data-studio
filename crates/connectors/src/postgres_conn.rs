//! PostgreSQL through `tokio-postgres` (rustls for TLS).
//!
//! Queries entered by the user run over the simple-query protocol, which
//! returns every value as text exactly as the server formats it, so all
//! types (numeric, arrays, ranges, json, intervals, …) display faithfully.
//! Column type names come from a `Describe` of the statement. Metadata
//! queries use bound parameters.

use crate::util::cell;
use crate::{
    CancelHandle, ColumnInfo, ColumnMeta, ConnectionConfig, Connector, ConnectorError,
    ConnectorResult, ConstraintInfo, ConstraintKind, DbObject, Driver, IndexInfo, ObjectKind,
    ObjectPath, Password, QueryOutcome, RowSet, RowSink, ServerInfo, TableDetails, TlsMode,
    check_read_only, single_query,
};
use futures_util::{StreamExt, pin_mut};
use hds_core::NetworkPolicy;
use hds_file_engine::sql_text::{Dialect, is_row_returning, quote_ident, split_statements_in};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::runtime::Runtime;
use tokio_postgres::error::SqlState;
use tokio_postgres::{CancelToken, Client, Config, NoTls, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;

#[derive(Clone)]
enum Tls {
    None,
    Rustls(MakeRustlsConnect),
}

pub(crate) struct PgConnector {
    rt: Runtime,
    policy: NetworkPolicy,
    base: Config,
    tls: Tls,
    read_only: bool,
    default_db: String,
    clients: HashMap<String, Client>,
    cancel: Arc<PgCancel>,
}

pub(crate) struct PgCancel {
    current: Mutex<Option<CancelToken>>,
    tls: Tls,
    policy: NetworkPolicy,
}

impl CancelHandle for PgCancel {
    fn cancel(&self) -> ConnectorResult<()> {
        let Some(token) = self.current.lock().clone() else {
            return Ok(());
        };
        // Cancelling opens a new connection to the server.
        crate::check_network(&self.policy)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        let result = rt.block_on(async {
            match &self.tls {
                Tls::None => token.cancel_query(NoTls).await,
                Tls::Rustls(t) => token.cancel_query(t.clone()).await,
            }
        });
        result.map_err(|e| ConnectorError::Connect(format!("cancel request failed: {e}")))
    }
}

fn map_err(e: tokio_postgres::Error) -> ConnectorError {
    if let Some(db) = e.as_db_error() {
        let code = db.code();
        if *code == SqlState::QUERY_CANCELED {
            return ConnectorError::Cancelled;
        }
        let mut msg = format!(
            "{}: {} (SQLSTATE {})",
            db.severity(),
            db.message(),
            code.code()
        );
        if let Some(d) = db.detail() {
            msg.push_str(&format!("\nDETAIL: {d}"));
        }
        if let Some(h) = db.hint() {
            msg.push_str(&format!("\nHINT: {h}"));
        }
        if let Some(tokio_postgres::error::ErrorPosition::Original(p)) = db.position() {
            msg.push_str(&format!("\nPOSITION: {p}"));
        }
        if *code == SqlState::INVALID_PASSWORD
            || *code == SqlState::INVALID_AUTHORIZATION_SPECIFICATION
        {
            return ConnectorError::Auth(db.message().to_string());
        }
        if *code == SqlState::READ_ONLY_SQL_TRANSACTION {
            return ConnectorError::ReadOnly(msg);
        }
        return ConnectorError::Query(msg);
    }
    if e.is_closed() {
        return ConnectorError::Disconnected(e.to_string());
    }
    let text = full_chain(&e);
    let lower = text.to_ascii_lowercase();
    if lower.contains("tls") || lower.contains("certificate") || lower.contains("ssl") {
        ConnectorError::Tls(text)
    } else {
        ConnectorError::Connect(text)
    }
}

fn full_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(inner) = src {
        let t = inner.to_string();
        if !s.contains(&t) {
            s.push_str(": ");
            s.push_str(&t);
        }
        src = inner.source();
    }
    s
}

async fn open(cfg: &Config, tls: &Tls) -> Result<Client, tokio_postgres::Error> {
    match tls {
        Tls::None => {
            let (client, conn) = cfg.connect(NoTls).await?;
            tokio::spawn(async move {
                if let Err(e) = conn.await {
                    tracing::warn!(error = %e, "PostgreSQL connection ended");
                }
            });
            Ok(client)
        }
        Tls::Rustls(t) => {
            let (client, conn) = cfg.connect(t.clone()).await?;
            tokio::spawn(async move {
                if let Err(e) = conn.await {
                    tracing::warn!(error = %e, "PostgreSQL connection ended");
                }
            });
            Ok(client)
        }
    }
}

impl PgConnector {
    pub(crate) fn connect(
        config: &ConnectionConfig,
        password: &Password,
        policy: NetworkPolicy,
    ) -> ConnectorResult<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        let mut base = Config::new();
        base.host(config.host.trim())
            .port(config.port)
            .user(config.username.trim())
            .application_name("handuFORGE")
            .connect_timeout(config.connect_timeout());
        if !password.expose().is_empty() {
            base.password(password.expose());
        }
        if !config.database.trim().is_empty() {
            base.dbname(config.database.trim());
        }
        let tls = match config.tls.mode {
            TlsMode::Disable => {
                base.ssl_mode(tokio_postgres::config::SslMode::Disable);
                Tls::None
            }
            mode => {
                base.ssl_mode(if mode == TlsMode::Prefer {
                    tokio_postgres::config::SslMode::Prefer
                } else {
                    tokio_postgres::config::SslMode::Require
                });
                Tls::Rustls(MakeRustlsConnect::new(crate::tls::client_config(
                    &config.tls,
                )?))
            }
        };
        let client = rt.block_on(open(&base, &tls)).map_err(map_err)?;
        let cancel = Arc::new(PgCancel {
            current: Mutex::new(Some(client.cancel_token())),
            tls: tls.clone(),
            policy: policy.clone(),
        });
        let read_only = config.read_only;
        let default_db = rt
            .block_on(async {
                if read_only {
                    client
                        .batch_execute("SET default_transaction_read_only = on")
                        .await?;
                }
                client
                    .query_one("SELECT current_database()::text", &[])
                    .await
            })
            .map_err(map_err)?
            .get::<_, String>(0);
        let mut clients = HashMap::new();
        clients.insert(default_db.clone(), client);
        Ok(Self {
            rt,
            policy,
            base,
            tls,
            read_only,
            default_db,
            clients,
            cancel,
        })
    }

    /// Make sure a connection to `database` exists (opening one on first
    /// use) and return its key in `clients`.
    fn ensure(&mut self, database: Option<&str>) -> ConnectorResult<String> {
        let db = database
            .filter(|d| !d.is_empty())
            .unwrap_or(&self.default_db)
            .to_string();
        if self.clients.get(&db).is_some_and(|c| c.is_closed()) {
            self.clients.remove(&db);
            return Err(ConnectorError::Disconnected(
                "the server closed the connection; reconnect to continue".into(),
            ));
        }
        if !self.clients.contains_key(&db) {
            // Another database is another network connection: offline mode
            // may have been turned on since the session opened.
            crate::check_network(&self.policy)?;
            let mut cfg = self.base.clone();
            cfg.dbname(&db);
            let read_only = self.read_only;
            let client = self
                .rt
                .block_on(async {
                    let c = open(&cfg, &self.tls).await?;
                    if read_only {
                        c.batch_execute("SET default_transaction_read_only = on")
                            .await?;
                    }
                    Ok::<_, tokio_postgres::Error>(c)
                })
                .map_err(map_err)?;
            self.clients.insert(db.clone(), client);
        }
        let client = self
            .clients
            .get(&db)
            .ok_or_else(|| ConnectorError::Disconnected("connection unavailable".into()))?;
        *self.cancel.current.lock() = Some(client.cancel_token());
        Ok(db)
    }

    fn query_strings(
        &mut self,
        database: Option<&str>,
        sql: &str,
        params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    ) -> ConnectorResult<Vec<tokio_postgres::Row>> {
        let key = self.ensure(database)?;
        let client = &self.clients[&key];
        self.rt.block_on(client.query(sql, params)).map_err(map_err)
    }

    fn relation_oid(&mut self, object: &ObjectPath) -> ConnectorResult<u32> {
        let schema = object.schema.clone().unwrap_or_else(|| "public".into());
        let rows = self.query_strings(
            Some(&object.database),
            "SELECT c.oid FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND c.relname = $2",
            &[&schema, &object.name],
        )?;
        rows.first().map(|r| r.get::<_, u32>(0)).ok_or_else(|| {
            ConnectorError::Query(format!("{schema}.{} does not exist", object.name))
        })
    }
}

/// Run one statement over the simple-query protocol, keeping at most
/// `max_rows` rows. When the limit is hit the server-side query is
/// cancelled so the rest of the result is not transferred.
async fn run_simple(
    client: &Client,
    tls: &Tls,
    sql: &str,
    max_rows: usize,
) -> Result<(RowSet, bool, Option<u64>), tokio_postgres::Error> {
    let types: Option<Vec<String>> = if is_row_returning(sql) {
        client.prepare(sql).await.ok().map(|st| {
            st.columns()
                .iter()
                .map(|c| c.type_().name().to_uppercase())
                .collect()
        })
    } else {
        None
    };
    let stream = client.simple_query_raw(sql).await?;
    pin_mut!(stream);
    let mut out = RowSet::default();
    let mut truncated = false;
    let mut affected = None;
    while let Some(msg) = stream.next().await {
        match msg? {
            SimpleQueryMessage::RowDescription(cols) => {
                out.columns = cols
                    .iter()
                    .enumerate()
                    .map(|(i, c)| ColumnMeta {
                        name: c.name().to_string(),
                        data_type: types
                            .as_ref()
                            .and_then(|t| t.get(i).cloned())
                            .unwrap_or_default(),
                    })
                    .collect();
                out.rows.clear();
            }
            SimpleQueryMessage::Row(row) => {
                if out.rows.len() >= max_rows {
                    truncated = true;
                    break;
                }
                out.rows.push(
                    (0..row.len())
                        .map(|i| row.get(i).map(|v| cell(v.to_string())))
                        .collect(),
                );
            }
            SimpleQueryMessage::CommandComplete(n) => affected = Some(n),
            _ => {}
        }
    }
    if truncated {
        // Stop the server from producing the rest, then drain what is in
        // flight so the connection is idle before the next statement.
        let token = client.cancel_token();
        let cancelled = match tls {
            Tls::None => token.cancel_query(NoTls).await,
            Tls::Rustls(t) => token.cancel_query(t.clone()).await,
        };
        if let Err(e) = cancelled {
            tracing::debug!(error = %e, "cancel after row limit failed; draining");
        }
        while let Some(msg) = stream.next().await {
            if let Err(e) = msg {
                if e.code() != Some(&SqlState::QUERY_CANCELED) {
                    return Err(e);
                }
                break;
            }
        }
        affected = None;
    }
    Ok((out, truncated, affected))
}

/// Stream the rows of one query to `sink`. If the sink fails, the server is
/// told to stop and the connection is drained before the error is returned.
async fn stream_simple(
    client: &Client,
    tls: &Tls,
    sql: &str,
    sink: &mut dyn RowSink,
) -> ConnectorResult<u64> {
    let types: Option<Vec<String>> = client.prepare(sql).await.ok().map(|st| {
        st.columns()
            .iter()
            .map(|c| c.type_().name().to_uppercase())
            .collect()
    });
    let stream = client.simple_query_raw(sql).await.map_err(map_err)?;
    pin_mut!(stream);
    let mut rows = 0u64;
    let mut failure = None;
    while let Some(msg) = stream.next().await {
        let step = match msg.map_err(map_err)? {
            SimpleQueryMessage::RowDescription(cols) => {
                let metas: Vec<ColumnMeta> = cols
                    .iter()
                    .enumerate()
                    .map(|(i, c)| ColumnMeta {
                        name: c.name().to_string(),
                        data_type: types
                            .as_ref()
                            .and_then(|t| t.get(i).cloned())
                            .unwrap_or_default(),
                    })
                    .collect();
                sink.columns(&metas)
            }
            SimpleQueryMessage::Row(row) => {
                let cells: Vec<Option<String>> = (0..row.len())
                    // Streamed rows feed exports and checks: never shortened.
                    .map(|i| row.get(i).map(str::to_string))
                    .collect();
                rows += 1;
                sink.row(&cells)
            }
            _ => Ok(()),
        };
        if let Err(e) = step {
            failure = Some(e);
            break;
        }
    }
    if let Some(e) = failure {
        let token = client.cancel_token();
        let cancelled = match tls {
            Tls::None => token.cancel_query(NoTls).await,
            Tls::Rustls(t) => token.cancel_query(t.clone()).await,
        };
        if let Err(c) = cancelled {
            tracing::debug!(error = %c, "cancel after a failed export failed; draining");
        }
        while let Some(msg) = stream.next().await {
            if msg.is_err() {
                break;
            }
        }
        return Err(e);
    }
    Ok(rows)
}

impl Connector for PgConnector {
    fn driver(&self) -> Driver {
        Driver::Postgres
    }

    fn server_info(&mut self) -> ConnectorResult<ServerInfo> {
        let rows = self.query_strings(
            None,
            "SELECT version()::text, current_database()::text",
            &[],
        )?;
        let r = rows
            .first()
            .ok_or_else(|| ConnectorError::Query("no server information".into()))?;
        Ok(ServerInfo {
            version: r.get(0),
            current_database: r.get(1),
        })
    }

    fn ping(&mut self) -> ConnectorResult<()> {
        self.query_strings(None, "SELECT 1", &[]).map(|_| ())
    }

    fn list_databases(&mut self) -> ConnectorResult<Vec<String>> {
        Ok(self
            .query_strings(
                None,
                "SELECT datname::text FROM pg_database \
                 WHERE datallowconn AND NOT datistemplate ORDER BY 1",
                &[],
            )?
            .iter()
            .map(|r| r.get(0))
            .collect())
    }

    fn list_schemas(&mut self, database: &str) -> ConnectorResult<Vec<String>> {
        Ok(self
            .query_strings(
                Some(database),
                "SELECT nspname::text FROM pg_namespace \
                 WHERE nspname <> 'information_schema' AND nspname NOT LIKE 'pg\\_%' \
                 ORDER BY 1",
                &[],
            )?
            .iter()
            .map(|r| r.get(0))
            .collect())
    }

    fn list_objects(
        &mut self,
        database: &str,
        schema: Option<&str>,
    ) -> ConnectorResult<Vec<DbObject>> {
        let schema = schema.unwrap_or("public").to_string();
        let rows = self.query_strings(
            Some(database),
            "SELECT c.relname::text, CASE c.relkind WHEN 'v' THEN 'view' WHEN 'm' THEN 'mview' \
                    WHEN 'S' THEN 'sequence' ELSE 'table' END, ''::text \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND c.relkind IN ('r','p','f','v','m','S') AND NOT c.relispartition \
             UNION ALL \
             SELECT p.proname::text, CASE p.prokind WHEN 'p' THEN 'procedure' ELSE 'function' END, \
                    pg_get_function_identity_arguments(p.oid)::text \
             FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
             WHERE n.nspname = $1 AND p.prokind IN ('f','p') \
             ORDER BY 2, 1",
            &[&schema],
        )?;
        Ok(rows
            .iter()
            .map(|r| DbObject {
                name: r.get(0),
                kind: match r.get::<_, String>(1).as_str() {
                    "view" => ObjectKind::View,
                    "mview" => ObjectKind::MaterializedView,
                    "sequence" => ObjectKind::Sequence,
                    "procedure" => ObjectKind::Procedure,
                    "function" => ObjectKind::Function,
                    _ => ObjectKind::Table,
                },
                detail: r.get(2),
            })
            .collect())
    }

    fn describe(&mut self, object: &ObjectPath) -> ConnectorResult<TableDetails> {
        let oid = self.relation_oid(object)?;
        let db = Some(object.database.as_str());
        let columns = self
            .query_strings(
                db,
                "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod)::text, NOT a.attnotnull, \
                        pg_get_expr(d.adbin, d.adrelid)::text, \
                        EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid \
                                AND i.indisprimary AND a.attnum = ANY (i.indkey)) \
                 FROM pg_attribute a \
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped \
                 ORDER BY a.attnum",
                &[&oid],
            )?
            .iter()
            .map(|r| ColumnInfo {
                name: r.get(0),
                data_type: r.get(1),
                nullable: r.get(2),
                default_value: r.get(3),
                primary_key: r.get(4),
            })
            .collect();
        let indexes = self
            .query_strings(
                db,
                "SELECT i.relname::text, ix.indisunique, ix.indisprimary, \
                        pg_get_indexdef(ix.indexrelid)::text, \
                        ARRAY(SELECT pg_get_indexdef(ix.indexrelid, k, true)::text \
                              FROM generate_series(1, ix.indnkeyatts) k ORDER BY k) \
                 FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid \
                 WHERE ix.indrelid = $1 ORDER BY 1",
                &[&oid],
            )?
            .iter()
            .map(|r| IndexInfo {
                name: r.get(0),
                unique: r.get(1),
                primary: r.get(2),
                definition: r.get(3),
                columns: r.get(4),
            })
            .collect();
        let constraints = self
            .query_strings(
                db,
                "SELECT c.conname::text, c.contype::text, pg_get_constraintdef(c.oid)::text, \
                        ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY k(n, o) \
                              JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.n ORDER BY k.o), \
                        CASE WHEN c.confrelid <> 0 THEN c.confrelid::regclass::text END, \
                        ARRAY(SELECT a.attname::text FROM unnest(c.confkey) WITH ORDINALITY k(n, o) \
                              JOIN pg_attribute a ON a.attrelid = c.confrelid AND a.attnum = k.n ORDER BY k.o) \
                 FROM pg_constraint c WHERE c.conrelid = $1 AND c.contype IN ('p','f','u','c') \
                 ORDER BY 1",
                &[&oid],
            )?
            .iter()
            .filter_map(|r| {
                let kind = match r.get::<_, String>(1).as_str() {
                    "p" => ConstraintKind::PrimaryKey,
                    "f" => ConstraintKind::ForeignKey,
                    "u" => ConstraintKind::Unique,
                    "c" => ConstraintKind::Check,
                    _ => return None,
                };
                Some(ConstraintInfo {
                    name: r.get(0),
                    kind,
                    definition: r.get(2),
                    columns: r.get(3),
                    referenced_table: r.get(4),
                    referenced_columns: r.get(5),
                })
            })
            .collect();
        Ok(TableDetails {
            columns,
            indexes,
            constraints,
            ddl: None,
        })
    }

    fn preview(&mut self, object: &ObjectPath, limit: usize) -> ConnectorResult<RowSet> {
        let schema = object.schema.clone().unwrap_or_else(|| "public".into());
        let sql = format!(
            "SELECT * FROM {}.{} LIMIT {}",
            quote_ident(&schema),
            quote_ident(&object.name),
            limit
        );
        let key = self.ensure(Some(&object.database))?;
        let client = &self.clients[&key];
        let (rows, _, _) = self
            .rt
            .block_on(run_simple(client, &self.tls, &sql, limit))
            .map_err(map_err)?;
        Ok(rows)
    }

    fn execute_script(
        &mut self,
        database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<QueryOutcome> {
        let statements = split_statements_in(sql, Dialect::Postgres);
        if statements.is_empty() {
            return Err(ConnectorError::Query("nothing to execute".into()));
        }
        let read_only = self.read_only;
        if read_only {
            for s in &statements {
                check_read_only(Driver::Postgres, s)?;
            }
        }
        let started = Instant::now();
        let key = self.ensure(database)?;
        let client = &self.clients[&key];
        let rt = &self.rt;
        let tls = &self.tls;
        let count = statements.len();
        let outcome = rt.block_on(async {
            if read_only {
                // Every statement runs in a read-only transaction, which
                // cannot be switched to read-write once it has started.
                client
                    .batch_execute("BEGIN TRANSACTION READ ONLY")
                    .await
                    .map_err(|e| (0, e))?;
            }
            let mut last = (RowSet::default(), false, None);
            for (i, s) in statements.iter().enumerate() {
                // The server parses the text first: a prepared statement holds
                // exactly one command, so nothing the splitter missed (a
                // comment, a quote, a server setting such as
                // standard_conforming_strings) can run in its shadow. Writable
                // connections too: the simple protocol runs every command in
                // the text.
                client.prepare(s).await.map_err(|e| (i, e))?;
                let limit = if i + 1 == count { max_rows.max(1) } else { 0 };
                let res = if limit == 0 {
                    client
                        .batch_execute(s)
                        .await
                        .map(|_| (RowSet::default(), false, None))
                } else {
                    run_simple(client, tls, s, limit).await
                };
                match res {
                    Ok(r) => last = r,
                    Err(e) => return Err((i, e)),
                }
            }
            Ok(last)
        });
        let outcome = match outcome {
            Ok(v) => Ok(v),
            Err((i, e)) => {
                let err = map_err(e);
                Err(if count > 1 {
                    match err {
                        ConnectorError::Query(m) => {
                            ConnectorError::Query(format!("statement {} of {count}: {m}", i + 1))
                        }
                        other => other,
                    }
                } else {
                    err
                })
            }
        };
        if read_only {
            // Nothing can have been written; end the transaction either way.
            if let Err(e) = rt.block_on(client.batch_execute("ROLLBACK")) {
                tracing::debug!(error = %e, "rollback after read-only script failed");
            }
        }
        let (result, truncated, rows_affected) = outcome?;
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
        let statement = single_query(Driver::Postgres, sql)?;
        let read_only = self.read_only;
        let key = self.ensure(database)?;
        let client = &self.clients[&key];
        // One command, as the server parses it (see `execute_script`).
        self.rt
            .block_on(client.prepare(&statement))
            .map_err(map_err)?;
        if read_only {
            self.rt
                .block_on(client.batch_execute("BEGIN TRANSACTION READ ONLY"))
                .map_err(map_err)?;
        }
        let out = self
            .rt
            .block_on(stream_simple(client, &self.tls, &statement, sink));
        if read_only && let Err(e) = self.rt.block_on(client.batch_execute("ROLLBACK")) {
            tracing::debug!(error = %e, "rollback after read-only export failed");
        }
        out
    }

    /// A read-only transaction. In a transaction the person has open (a
    /// `BEGIN` in SQL Studio), a savepoint turns the rest of it read-only
    /// for the query and back after, keeping its work.
    fn stream_query_read_only(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64> {
        if self.read_only {
            return self.stream_query(database, sql, sink);
        }
        let statement = single_query(Driver::Postgres, sql)?;
        let key = self.ensure(database)?;
        let client = &self.clients[&key];
        let rt = &self.rt;
        rt.block_on(client.prepare(&statement)).map_err(map_err)?;
        // Outside a transaction the server refuses a savepoint.
        let in_transaction = match rt.block_on(client.batch_execute("SAVEPOINT hds_read_only")) {
            Ok(()) => true,
            Err(e) if e.code() == Some(&SqlState::NO_ACTIVE_SQL_TRANSACTION) => false,
            Err(e) => return Err(map_err(e)),
        };
        let (begin, end) = if in_transaction {
            (
                "SET TRANSACTION READ ONLY",
                "ROLLBACK TO SAVEPOINT hds_read_only; RELEASE SAVEPOINT hds_read_only",
            )
        } else {
            ("BEGIN TRANSACTION READ ONLY", "ROLLBACK")
        };
        let out = match rt.block_on(client.batch_execute(begin)) {
            Ok(()) => rt.block_on(stream_simple(client, &self.tls, &statement, sink)),
            Err(e) => Err(map_err(e)),
        };
        // Nothing can have been written; the savepoint or transaction ends
        // either way. Should that fail, the result is not trusted.
        rt.block_on(client.batch_execute(end)).map_err(map_err)?;
        out
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        self.cancel.clone()
    }
}

// Run with a server: HDS_TEST_PG="host=127.0.0.1 port=5432 user=hds password=… dbname=hds_test"
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TlsConfig, connect, execute_with_timeout};
    use hds_core::NetworkPolicy;

    fn config() -> Option<(ConnectionConfig, Password)> {
        let raw = std::env::var("HDS_TEST_PG").ok()?;
        let mut c = ConnectionConfig::new(Driver::Postgres);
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
        c.tls = TlsConfig {
            mode: TlsMode::Disable,
            ..Default::default()
        };
        Some((c, Password::new(pw)))
    }

    macro_rules! require_server {
        () => {
            match config() {
                Some(c) => c,
                None => {
                    eprintln!("HDS_TEST_PG not set; PostgreSQL tests need a server");
                    return;
                }
            }
        };
    }

    /// The server, not the splitter, decides what one statement is, on
    /// writable connections too: with standard_conforming_strings off a
    /// backslash ends a plain string early, which the splitter cannot know.
    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn writable_connections_never_run_statements_the_splitter_missed() {
        let (cfg, pw) = require_server!();
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let table = format!("hds_hidden_{}", std::process::id());
        c.execute_script(None, &format!("DROP TABLE IF EXISTS {table}"), 1)
            .expect("clean");
        let script = format!(
            "SET standard_conforming_strings = off; SELECT 'a\\''; CREATE TABLE {table} (a int); --'"
        );
        assert!(c.execute_script(None, &script, 1).is_err());
        c.execute_script(None, "SET standard_conforming_strings = on", 1)
            .expect("reset");
        let exists = c
            .execute_script(None, &format!("SELECT to_regclass('{table}') IS NULL"), 1)
            .expect("look");
        assert_eq!(
            exists.result.rows[0][0].as_deref(),
            Some("t"),
            "a hidden statement ran"
        );
        // Ordinary scripts still run, utility statements included.
        c.execute_script(
            None,
            &format!(
                "CREATE TABLE {table} (a int); INSERT INTO {table} VALUES (1); VACUUM {table}; \
                 DO $$ BEGIN PERFORM 1; END $$; DROP TABLE {table}"
            ),
            1,
        )
        .expect("ordinary script");
    }

    /// F59 against a server: functions whose effects outlive the read-only
    /// transaction are refused before they are sent.
    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn read_only_refuses_session_locks_and_backend_signals() {
        let (mut cfg, pw) = require_server!();
        cfg.read_only = true;
        let mut ro = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        for bad in [
            "SELECT pg_advisory_lock(4242)",
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE pid <> pg_backend_pid()",
        ] {
            assert!(
                matches!(
                    ro.execute_script(None, bad, 1),
                    Err(ConnectorError::ReadOnly(_))
                ),
                "{bad}"
            );
        }
        let held = ro
            .execute_script(
                None,
                "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory'",
                1,
            )
            .expect("locks");
        assert_eq!(held.result.rows[0][0].as_deref(), Some("0"));
    }

    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn postgres_end_to_end() {
        let (cfg, pw) = require_server!();
        let policy = NetworkPolicy::default();
        let mut c = connect(&cfg, &pw, &policy).expect("connect");
        let info = c.server_info().expect("info");
        assert!(info.version.starts_with("PostgreSQL"), "{}", info.version);
        c.execute_script(
            None,
            "DROP SCHEMA IF EXISTS hds_t CASCADE; CREATE SCHEMA hds_t;
             CREATE TABLE hds_t.customers (id int PRIMARY KEY, name text NOT NULL, balance numeric(10,2) DEFAULT 0,
               tags text[], CONSTRAINT positive CHECK (balance >= 0));
             CREATE TABLE hds_t.orders (id serial PRIMARY KEY, customer_id int REFERENCES hds_t.customers(id),
               placed date, UNIQUE (customer_id, placed));
             CREATE INDEX orders_by_date ON hds_t.orders (placed DESC);
             CREATE VIEW hds_t.rich AS SELECT * FROM hds_t.customers WHERE balance > 100;
             CREATE FUNCTION hds_t.twice(x int) RETURNS int LANGUAGE sql AS $$ SELECT x * 2 $$;
             INSERT INTO hds_t.customers SELECT g, 'name ' || g, g * 1.5, ARRAY['a','b'] FROM generate_series(1, 5000) g;",
            10,
        )
        .expect("setup");

        assert!(c.list_databases().expect("dbs").contains(&cfg.database));
        assert!(
            c.list_schemas(&cfg.database)
                .expect("schemas")
                .contains(&"hds_t".to_string())
        );
        let objs = c
            .list_objects(&cfg.database, Some("hds_t"))
            .expect("objects");
        let find = |n: &str| objs.iter().find(|o| o.name == n).map(|o| o.kind);
        assert_eq!(find("customers"), Some(ObjectKind::Table));
        assert_eq!(find("rich"), Some(ObjectKind::View));
        assert_eq!(find("twice"), Some(ObjectKind::Function));
        assert_eq!(find("orders_id_seq"), Some(ObjectKind::Sequence));

        let path = ObjectPath {
            database: cfg.database.clone(),
            schema: Some("hds_t".into()),
            name: "orders".into(),
        };
        let d = c.describe(&path).expect("describe");
        assert_eq!(d.columns.len(), 3);
        assert!(d.columns[0].primary_key && !d.columns[0].nullable);
        assert!(
            d.indexes
                .iter()
                .any(|i| i.name == "orders_by_date" && i.columns == vec!["placed".to_string()])
        );
        let fk = d
            .constraints
            .iter()
            .find(|k| k.kind == ConstraintKind::ForeignKey)
            .expect("fk");
        assert_eq!(fk.columns, vec!["customer_id".to_string()]);
        assert_eq!(fk.referenced_table.as_deref(), Some("hds_t.customers"));
        assert_eq!(fk.referenced_columns, vec!["id".to_string()]);
        let cust = c
            .describe(&ObjectPath {
                name: "customers".into(),
                ..path.clone()
            })
            .expect("describe");
        assert!(
            cust.constraints
                .iter()
                .any(|k| k.kind == ConstraintKind::Check && k.definition.contains(">="))
        );
        assert_eq!(cust.columns[2].data_type, "numeric(10,2)");

        // Text rendering of every type, types from Describe, bounded rows.
        let out = c
            .execute_script(
                None,
                "SELECT id, balance, tags FROM hds_t.customers ORDER BY id",
                100,
            )
            .expect("select");
        assert!(out.truncated);
        assert_eq!(out.result.rows.len(), 100);
        assert_eq!(
            out.result.rows[0],
            vec![Some("1".into()), Some("1.50".into()), Some("{a,b}".into())]
        );
        assert_eq!(out.result.columns[1].data_type, "NUMERIC");
        // The connection is usable after the early cancel.
        let n = c
            .execute_script(None, "SELECT count(*) FROM hds_t.customers", 10)
            .expect("count");
        assert_eq!(n.result.rows[0][0].as_deref(), Some("5000"));
        let upd = c
            .execute_script(
                None,
                "UPDATE hds_t.customers SET balance = balance WHERE id <= 7",
                10,
            )
            .expect("update");
        assert_eq!(upd.rows_affected, Some(7));
        let preview = c
            .preview(
                &ObjectPath {
                    name: "rich".into(),
                    ..path.clone()
                },
                5,
            )
            .expect("preview");
        assert_eq!(preview.rows.len(), 5);

        // Errors carry the server's message; scripts report the statement.
        let e = c
            .execute_script(None, "SELECT 1; SELECT nope FROM hds_t.customers", 10)
            .expect_err("err");
        assert!(
            e.to_string().contains("statement 2 of 2") && e.to_string().contains("nope"),
            "{e}"
        );

        // Cancellation and timeouts.
        let e = execute_with_timeout(c.as_mut(), None, "SELECT pg_sleep(30)", 10, 1)
            .expect_err("timeout");
        assert!(matches!(e, ConnectorError::Timeout(1)), "{e}");
        let handle = c.cancel_handle();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            handle.cancel().expect("cancel");
        });
        let e = c
            .execute_script(None, "SELECT pg_sleep(30)", 10)
            .expect_err("cancelled");
        assert!(matches!(e, ConnectorError::Cancelled), "{e}");
        t.join().expect("join");
        c.ping().expect("still alive");

        // Read-only connections cannot write, even with tricks.
        let mut ro_cfg = cfg.clone();
        ro_cfg.read_only = true;
        let mut ro = connect(&ro_cfg, &pw, &policy).expect("connect ro");
        assert!(matches!(
            ro.execute_script(None, "DELETE FROM hds_t.customers", 10),
            Err(ConnectorError::ReadOnly(_))
        ));
        let e = ro
            .execute_script(
                None,
                "SELECT set_config('default_transaction_read_only', 'off', false); \
                 WITH d AS (DELETE FROM hds_t.customers RETURNING 1) SELECT count(*) FROM d",
                10,
            )
            .expect_err("must stay read-only");
        assert!(e.to_string().contains("read-only"), "{e}");
        // Security audit: an E-string with a backslash escape, which a
        // splitter without E-strings ends early, hiding a COMMIT and a write.
        let hidden =
            "SELECT E'\\''; COMMIT; BEGIN READ WRITE; DELETE FROM hds_t.customers; COMMIT; -- '";
        assert!(ro.execute_script(None, hidden, 10).is_err());
        // The server, not only the splitter, decides what one statement is:
        // a nested comment in a single "statement" is still one command.
        let one = ro
            .execute_script(None, "SELECT 1 /* /* */ ; */ AS n", 10)
            .expect("one statement");
        assert_eq!(one.result.rows[0][0].as_deref(), Some("1"));
        let n = c
            .execute_script(None, "SELECT count(*) FROM hds_t.customers", 10)
            .expect("count");
        assert_eq!(n.result.rows[0][0].as_deref(), Some("5000"));

        // Bad password is an authentication error.
        let e = match connect(&cfg, &Password::new("wrong"), &policy) {
            Err(e) => e,
            Ok(_) => panic!("connected with a wrong password"),
        };
        assert!(matches!(e, ConnectorError::Auth(_)), "{e}");
        c.execute_script(None, "DROP SCHEMA hds_t CASCADE", 1)
            .expect("cleanup");
    }

    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn postgres_export_streams_query_results() {
        let (cfg, pw) = require_server!();
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let table = format!("hds_export_{}", std::process::id());
        c.execute_script(
            None,
            &format!("DROP TABLE IF EXISTS {table}; CREATE TABLE {table} (id INT, name VARCHAR(40), note VARCHAR(40))"),
            1,
        )
        .expect("create");
        crate::check_export(c.as_mut(), None, &table);
        // Read-only connections export through a read-only transaction.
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

    /// Review of scan C45: on a writable connection a read-only export
    /// cannot change data through a function (`setval`), and keeps a
    /// transaction the person has open, which stays writable.
    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn read_only_export_on_a_writable_connection() {
        let (cfg, pw) = require_server!();
        let mut c = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
        let t = format!("hds_ro_export_{}", std::process::id());
        c.execute_script(
            None,
            &format!(
                "DROP TABLE IF EXISTS {t}; DROP SEQUENCE IF EXISTS {t}_s; \
                 CREATE TABLE {t} (id INT); CREATE SEQUENCE {t}_s"
            ),
            1,
        )
        .expect("create");
        let dir = tempfile::tempdir().expect("tmp");
        let out = dir.path().join("out.csv");
        let export = |c: &mut Box<dyn Connector>, sql: &str| {
            crate::export_query_read_only(
                c.as_mut(),
                None,
                sql,
                &out,
                crate::ExportFormat::Csv,
                true,
            )
        };
        let value = |c: &mut Box<dyn Connector>, sql: &str| {
            c.execute_script(None, sql, 1).expect("read").result.rows[0][0].clone()
        };
        let e = export(&mut c, &format!("SELECT setval('{t}_s', 100)")).expect_err("writes");
        assert!(matches!(e, ConnectorError::ReadOnly(_)), "{e}");
        assert_eq!(
            value(&mut c, &format!("SELECT last_value FROM {t}_s")).as_deref(),
            Some("1")
        );
        // Outside a transaction the connection is writable afterwards.
        c.execute_script(None, &format!("INSERT INTO {t} VALUES (1)"), 1)
            .expect("writable");

        // In an open transaction: refused, then read, and the transaction
        // keeps its work and stays writable.
        c.execute_script(None, &format!("BEGIN; INSERT INTO {t} VALUES (2)"), 1)
            .expect("begin");
        let e = export(&mut c, &format!("SELECT setval('{t}_s', 100)")).expect_err("writes");
        assert!(matches!(e, ConnectorError::ReadOnly(_)), "{e}");
        assert_eq!(
            export(&mut c, &format!("SELECT id FROM {t}"))
                .expect("reads")
                .rows,
            2
        );
        c.execute_script(None, &format!("INSERT INTO {t} VALUES (3); COMMIT"), 1)
            .expect("still writable");
        assert_eq!(
            value(&mut c, &format!("SELECT count(*) FROM {t}")).as_deref(),
            Some("3")
        );
        assert_eq!(
            value(&mut c, &format!("SELECT last_value FROM {t}_s")).as_deref(),
            Some("1")
        );
        c.execute_script(None, &format!("DROP TABLE {t}; DROP SEQUENCE {t}_s"), 1)
            .expect("drop");
    }

    #[test]
    #[ignore = "needs a PostgreSQL server (HDS_TEST_PG)"]
    fn blocking_database_connections_stops_new_connections_of_open_sessions() {
        let (cfg, pw) = require_server!();
        let policy = NetworkPolicy::default();
        let mut c = connect(&cfg, &pw, &policy).expect("connect");
        let cancel = c.cancel_handle();
        let mut settings = policy.settings();
        settings.block_database_connections = true;
        policy.update(settings);
        // The open connection keeps working: it is already established.
        c.execute_script(None, "SELECT 1", 1)
            .expect("same connection");
        // Another database needs a new connection; so does a cancel.
        let e = c
            .execute_script(Some("postgres"), "SELECT 1", 1)
            .expect_err("a new connection while blocked");
        assert!(matches!(e, ConnectorError::NetworkBlocked(_)), "{e}");
        let e = cancel
            .cancel()
            .expect_err("a cancel connection while blocked");
        assert!(matches!(e, ConnectorError::NetworkBlocked(_)), "{e}");
        settings.block_database_connections = false;
        policy.update(settings);
        c.execute_script(Some("postgres"), "SELECT 1", 1)
            .expect("allowed again");
    }

    #[test]
    #[ignore = "needs a PostgreSQL server with TLS (HDS_TEST_PG)"]
    fn postgres_tls_modes() {
        let (mut cfg, pw) = require_server!();
        let policy = NetworkPolicy::default();
        cfg.tls.mode = TlsMode::Require;
        let mut c = connect(&cfg, &pw, &policy).expect("tls require");
        let ssl = c
            .execute_script(
                None,
                "SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
                1,
            )
            .expect("ssl");
        assert_eq!(ssl.result.rows[0][0].as_deref(), Some("true"));
        // The test server uses a self-signed certificate: full verification
        // against the system roots must refuse it.
        cfg.tls.mode = TlsMode::VerifyFull;
        let e = match connect(&cfg, &pw, &policy) {
            Err(e) => e,
            Ok(_) => panic!("self-signed certificate was accepted"),
        };
        assert!(
            matches!(e, ConnectorError::Tls(_) | ConnectorError::Connect(_)),
            "{e}"
        );
    }
}
