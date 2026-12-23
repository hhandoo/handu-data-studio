//! Database connectors.
//!
//! Every database is reached through the [`Connector`] trait. A connector
//! reports its [`Capabilities`] instead of pretending that every database
//! supports the same operations: the UI builds its navigator and menus from
//! those capabilities, never from the driver name.
//!
//! Rules every connector follows:
//!
//! * Remote connections are opened only after
//!   [`NetworkPolicy::check`](hds_core::NetworkPolicy::check) allows
//!   [`NetworkPurpose::UserDatabaseConnection`].
//! * Passwords arrive as [`Password`], whose `Debug` output is redacted, and
//!   are never logged.
//! * Query results are bounded by `max_rows`; the remainder is not fetched
//!   into memory (the server-side query is cancelled once the limit is hit).
//! * Read-only connections are enforced by the server or engine (read-only
//!   transactions, read-only open modes) *and* by a client-side statement
//!   allowlist ([`check_read_only`]).

mod duckdb_conn;
mod duckdb_views;
mod mysql_conn;
mod postgres_conn;
pub mod profiles;
mod sqlite_conn;
mod tls;
mod util;

use hds_core::{NetworkPolicy, NetworkPurpose};
use hds_file_engine::sql_text::{Dialect, leading_keyword_in, split_statements_in, words_in};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

pub use hds_file_engine::cells::{ColumnMeta, RowSet};
pub use hds_file_engine::export::{ExportFormat, ExportOutcome};
use hds_file_engine::export::{RowFileWriter, not_written};
use std::path::Path;

/// Result of running a script.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryOutcome {
    /// Rows of the last statement (empty columns when it returned no rows).
    pub result: RowSet,
    /// More rows existed than were fetched.
    pub truncated: bool,
    pub statements_executed: u32,
    /// Rows affected by the last statement, when the engine reports it.
    pub rows_affected: Option<u64>,
    pub elapsed_ms: u64,
}

// ---- configuration ----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Driver {
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
    DuckDb,
}

impl Driver {
    pub const ALL: [Driver; 5] = [
        Driver::Postgres,
        Driver::MySql,
        Driver::MariaDb,
        Driver::Sqlite,
        Driver::DuckDb,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Driver::Postgres => "PostgreSQL",
            Driver::MySql => "MySQL",
            Driver::MariaDb => "MariaDB",
            Driver::Sqlite => "SQLite",
            Driver::DuckDb => "DuckDB",
        }
    }

    pub fn token(self) -> &'static str {
        match self {
            Driver::Postgres => "postgres",
            Driver::MySql => "mysql",
            Driver::MariaDb => "mariadb",
            Driver::Sqlite => "sqlite",
            Driver::DuckDb => "duckdb",
        }
    }

    /// The lexical rules of this engine's SQL.
    pub fn dialect(self) -> Dialect {
        match self {
            Driver::Postgres => Dialect::Postgres,
            Driver::MySql | Driver::MariaDb => Dialect::MySql,
            Driver::Sqlite => Dialect::Sqlite,
            Driver::DuckDb => Dialect::DuckDb,
        }
    }

    pub fn from_token(token: &str) -> Option<Driver> {
        Driver::ALL.into_iter().find(|d| d.token() == token)
    }

    /// The statement that shows the plan of `statement` without running it,
    /// or `None` when it is not a single statement whose kind has a plan on
    /// this engine. Plain `EXPLAIN` (never `ANALYZE`) on every engine, and
    /// `EXPLAIN QUERY PLAN` on SQLite, so nothing is executed.
    pub fn explain_sql(self, statement: &str) -> Option<String> {
        let mut parts = split_statements_in(statement, self.dialect());
        if parts.len() != 1 {
            return None;
        }
        let stmt = parts.pop()?;
        let kw = leading_keyword_in(&stmt, self.dialect());
        let plannable = match kw.as_str() {
            "select" | "with" | "values" | "insert" | "update" | "delete" => true,
            "table" => self != Driver::Sqlite,
            "from" => self == Driver::DuckDb,
            _ => false,
        };
        if !plannable {
            return None;
        }
        let prefix = match self {
            Driver::Sqlite => "EXPLAIN QUERY PLAN",
            Driver::Postgres | Driver::MySql | Driver::MariaDb | Driver::DuckDb => "EXPLAIN",
        };
        Some(format!("{prefix} {stmt}"))
    }

    /// File-based engines run in-process; server engines use the network.
    pub fn is_file_based(self) -> bool {
        matches!(self, Driver::Sqlite | Driver::DuckDb)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Driver::Postgres => 5432,
            Driver::MySql | Driver::MariaDb => 3306,
            Driver::Sqlite | Driver::DuckDb => 0,
        }
    }

    pub fn capabilities(self) -> Capabilities {
        match self {
            Driver::Postgres => Capabilities {
                multiple_databases: true,
                schemas: true,
                views: true,
                materialized_views: true,
                functions: true,
                procedures: true,
                sequences: true,
                indexes: true,
                foreign_keys: true,
                check_constraints: true,
                table_ddl: false,
                tls: true,
                tls_prefer: true,
                cancel: true,
                read_only: true,
            },
            Driver::MySql | Driver::MariaDb => Capabilities {
                multiple_databases: true,
                schemas: false,
                views: true,
                materialized_views: false,
                functions: true,
                procedures: true,
                sequences: self == Driver::MariaDb,
                indexes: true,
                foreign_keys: true,
                check_constraints: true,
                table_ddl: true,
                tls: true,
                tls_prefer: false,
                cancel: true,
                read_only: true,
            },
            Driver::Sqlite => Capabilities {
                multiple_databases: true, // attached databases
                schemas: false,
                views: true,
                materialized_views: false,
                functions: false,
                procedures: false,
                sequences: false,
                indexes: true,
                foreign_keys: true,
                check_constraints: false,
                table_ddl: true,
                tls: false,
                tls_prefer: false,
                cancel: true,
                read_only: true,
            },
            Driver::DuckDb => Capabilities {
                multiple_databases: true,
                schemas: true,
                views: true,
                materialized_views: false,
                functions: false,
                procedures: false,
                sequences: true,
                indexes: true,
                foreign_keys: true,
                check_constraints: true,
                table_ddl: true,
                tls: false,
                tls_prefer: false,
                cancel: true,
                read_only: true,
            },
        }
    }
}

/// What a connector can do. The navigator hierarchy and available actions
/// are derived from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// More than one database (catalog) can be browsed.
    pub multiple_databases: bool,
    /// Databases contain schemas (otherwise objects live directly in a database).
    pub schemas: bool,
    pub views: bool,
    pub materialized_views: bool,
    pub functions: bool,
    pub procedures: bool,
    pub sequences: bool,
    pub indexes: bool,
    pub foreign_keys: bool,
    pub check_constraints: bool,
    /// The engine can produce a table's DDL natively.
    pub table_ddl: bool,
    pub tls: bool,
    /// TLS "prefer" (opportunistic) mode is available.
    pub tls_prefer: bool,
    pub cancel: bool,
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// Plain TCP.
    Disable,
    /// Use TLS when the server offers it, otherwise plain TCP (PostgreSQL only).
    Prefer,
    /// Encrypt, but do not verify the server certificate.
    Require,
    /// Encrypt and verify the certificate chain and host name. The default:
    /// the other modes send the password to a server whose identity is not
    /// checked.
    #[default]
    VerifyFull,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsConfig {
    pub mode: TlsMode,
    /// PEM file with trusted CA certificates. When empty, PostgreSQL uses
    /// the operating system's trust store and MySQL/MariaDB the Mozilla root
    /// set built into the driver. The MySQL driver also keeps the Mozilla
    /// roots when a file is given, so the file adds trust there rather than
    /// narrowing it.
    #[serde(default)]
    pub ca_cert_path: String,
    /// PEM client certificate chain for certificate authentication.
    #[serde(default)]
    pub client_cert_path: String,
    /// PEM private key for `client_cert_path`.
    #[serde(default)]
    pub client_key_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub driver: Driver,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    /// Initial database. For SQLite/DuckDB unused (see `file_path`).
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub username: String,
    /// Database file for SQLite and DuckDB.
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub tls: TlsConfig,
    #[serde(default)]
    pub read_only: bool,
    /// Seconds to wait for the connection to open.
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u32,
    /// Seconds after which a running query is cancelled; 0 = no limit.
    #[serde(default)]
    pub query_timeout_secs: u32,
}

fn default_connect_timeout() -> u32 {
    15
}

impl ConnectionConfig {
    pub fn new(driver: Driver) -> Self {
        Self {
            driver,
            host: if driver.is_file_based() {
                String::new()
            } else {
                "localhost".into()
            },
            port: driver.default_port(),
            database: String::new(),
            username: String::new(),
            file_path: String::new(),
            tls: TlsConfig::default(),
            read_only: false,
            connect_timeout_secs: default_connect_timeout(),
            query_timeout_secs: 0,
        }
    }

    /// Check the settings before any connection attempt.
    ///
    /// Every file the profile names (the database file, the CA, client
    /// certificate and key files) must be on this computer's own disks: an
    /// imported profile may name a network share, and on Windows opening
    /// one signs in to that server with the user's hash (HDS-088). File
    /// drivers do not consult the network policy, so this is the only guard.
    pub fn validate(&self) -> ConnectorResult<()> {
        let bad = |m: &str| Err(ConnectorError::Config(m.into()));
        let local = |what: &str, path: &str| -> ConnectorResult<()> {
            hds_core::local_path::check_str(path.trim())
                .map_err(|e| ConnectorError::Config(format!("{what}: {e}")))
        };
        if self.driver.is_file_based() {
            if self.file_path.trim().is_empty() {
                return bad("choose a database file");
            }
            return local("database file", &self.file_path);
        }
        for (what, path) in [
            ("CA certificate file", &self.tls.ca_cert_path),
            ("client certificate file", &self.tls.client_cert_path),
            ("client key file", &self.tls.client_key_path),
        ] {
            if !path.trim().is_empty() {
                local(what, path)?;
            }
        }
        if self.host.trim().is_empty() {
            return bad("enter a host name");
        }
        if self.port == 0 {
            return bad("enter a port");
        }
        if self.username.trim().is_empty() {
            return bad("enter a user name");
        }
        if self.connect_timeout_secs == 0 {
            return bad("the connect timeout must be at least one second");
        }
        if self.tls.mode == TlsMode::Prefer && !self.driver.capabilities().tls_prefer {
            return bad(
                "TLS \"prefer\" is not available for this database; choose disable, require or verify-full",
            );
        }
        if self.tls.client_cert_path.is_empty() != self.tls.client_key_path.is_empty() {
            return bad("a client certificate needs both a certificate file and a key file");
        }
        Ok(())
    }

    fn connect_timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.connect_timeout_secs.max(1)))
    }
}

/// A password held in memory for the duration of a connection attempt.
/// `Debug` is redacted, and the buffer (of every clone) is zeroed on drop.
#[derive(Clone)]
pub struct Password(zeroize::Zeroizing<String>);

impl Default for Password {
    fn default() -> Self {
        Self::none()
    }
}

impl Password {
    pub fn new(value: impl Into<String>) -> Self {
        Self(zeroize::Zeroizing::new(value.into()))
    }
    pub fn none() -> Self {
        Self::new(String::new())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

// ---- metadata -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Table,
    View,
    MaterializedView,
    Function,
    Procedure,
    Sequence,
}

impl ObjectKind {
    /// Kinds whose rows can be previewed and whose structure can be inspected.
    pub fn is_relation(self) -> bool {
        matches!(
            self,
            ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbObject {
    pub name: String,
    pub kind: ObjectKind,
    /// Extra detail (e.g. a routine's signature), may be empty.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub primary_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    /// Engine-provided definition when available.
    pub definition: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintKind {
    PrimaryKey,
    ForeignKey,
    Unique,
    Check,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintInfo {
    pub name: String,
    pub kind: ConstraintKind,
    pub columns: Vec<String>,
    /// Referenced table for foreign keys (qualified as the engine reports it).
    pub referenced_table: Option<String>,
    pub referenced_columns: Vec<String>,
    /// Engine-provided definition text when available.
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDetails {
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<IndexInfo>,
    pub constraints: Vec<ConstraintInfo>,
    /// Native DDL when the engine provides it (`Capabilities::table_ddl`).
    pub ddl: Option<String>,
}

/// Location of an object. `schema` is `None` for engines without schemas.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectPath {
    pub database: String,
    pub schema: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Product and version as reported by the server or engine.
    pub version: String,
    /// The database the connection is attached to by default.
    pub current_database: String,
}

// ---- errors -------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum ConnectorError {
    #[error("{0}")]
    Config(String),
    #[error("{0}")]
    NetworkBlocked(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("could not connect: {0}")]
    Connect(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("{0}")]
    Query(String),
    #[error("the query was cancelled")]
    Cancelled,
    #[error("the query exceeded the {0} s timeout and was cancelled")]
    Timeout(u32),
    #[error("{0}")]
    ReadOnly(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("the connection was lost: {0}")]
    Disconnected(String),
}

pub type ConnectorResult<T> = Result<T, ConnectorError>;

impl From<hds_file_engine::FileEngineError> for ConnectorError {
    fn from(e: hds_file_engine::FileEngineError) -> Self {
        match e {
            hds_file_engine::FileEngineError::Cancelled => ConnectorError::Cancelled,
            other => ConnectorError::Query(other.to_string()),
        }
    }
}

// ---- the abstraction ----------------------------------------------------------

/// Receives the rows of a streamed query (see [`Connector::stream_query`]).
pub trait RowSink {
    /// Called once, before any row.
    fn columns(&mut self, columns: &[ColumnMeta]) -> ConnectorResult<()>;
    /// One row; `None` is SQL NULL. An error stops the query.
    fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()>;
}

/// Interrupts the query currently running on a connection. Safe to call from
/// any thread, and harmless when nothing is running.
pub trait CancelHandle: Send + Sync {
    fn cancel(&self) -> ConnectorResult<()>;
}

/// An open connection to one database server or file.
///
/// Methods take `&mut self`: a connection runs one operation at a time.
/// Use [`Connector::cancel_handle`] to interrupt from another thread.
pub trait Connector: Send {
    fn driver(&self) -> Driver;
    fn capabilities(&self) -> Capabilities {
        self.driver().capabilities()
    }
    fn server_info(&mut self) -> ConnectorResult<ServerInfo>;
    /// Cheap round trip used by health checks.
    fn ping(&mut self) -> ConnectorResult<()>;
    fn list_databases(&mut self) -> ConnectorResult<Vec<String>>;
    /// Empty when the engine has no schemas.
    fn list_schemas(&mut self, database: &str) -> ConnectorResult<Vec<String>>;
    fn list_objects(
        &mut self,
        database: &str,
        schema: Option<&str>,
    ) -> ConnectorResult<Vec<DbObject>>;
    fn describe(&mut self, object: &ObjectPath) -> ConnectorResult<TableDetails>;
    /// First `limit` rows of a table or view.
    fn preview(&mut self, object: &ObjectPath, limit: usize) -> ConnectorResult<RowSet>;
    /// Run a script in `database` (the connection's default when `None`).
    /// Rows of the last statement are returned, at most `max_rows`.
    fn execute_script(
        &mut self,
        database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> ConnectorResult<QueryOutcome>;
    /// Run one query that reads and hand every row to `sink` as it arrives,
    /// with no row limit and nothing collected in memory. Returns the row
    /// count. The statement must pass [`check_read_only`] whatever the
    /// connection's mode, and read-only connections keep their server-side
    /// protection. Interrupted by [`Connector::cancel_handle`].
    fn stream_query(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn RowSink,
    ) -> ConnectorResult<u64>;
    fn cancel_handle(&self) -> Arc<dyn CancelHandle>;
}

/// The single reading statement in `sql`, for [`Connector::stream_query`].
pub(crate) fn single_query(driver: Driver, sql: &str) -> ConnectorResult<String> {
    let mut statements = split_statements_in(sql, driver.dialect());
    match statements.len() {
        0 => Err(ConnectorError::Query("nothing to export".into())),
        1 => {
            let s = statements.remove(0);
            check_read_only(driver, &s).map_err(|_| {
                ConnectorError::ReadOnly(
                    "only a query that reads (SELECT, WITH, SHOW, …) can be exported".into(),
                )
            })?;
            Ok(s)
        }
        n => Err(ConnectorError::Query(format!(
            "export runs one query, and this script has {n} statements: select the one to export"
        ))),
    }
}

/// `SELECT * FROM` the object, qualified and quoted as its driver needs
/// (the same form the connectors' previews use).
pub fn select_all_sql(driver: Driver, object: &ObjectPath) -> String {
    use hds_file_engine::sql_text::quote_ident;
    let target = match driver {
        Driver::Postgres => format!(
            "{}.{}",
            quote_ident(object.schema.as_deref().unwrap_or("public")),
            quote_ident(&object.name)
        ),
        Driver::MySql | Driver::MariaDb => format!(
            "{}.{}",
            util::quote_mysql_ident(&object.database),
            util::quote_mysql_ident(&object.name)
        ),
        Driver::Sqlite => format!(
            "{}.{}",
            quote_ident(&object.database),
            quote_ident(&object.name)
        ),
        Driver::DuckDb => format!(
            "{}.{}.{}",
            quote_ident(&object.database),
            quote_ident(object.schema.as_deref().unwrap_or("main")),
            quote_ident(&object.name)
        ),
    };
    format!("SELECT * FROM {target}")
}

/// Write the full result of one query to `dest` as CSV or JSON Lines,
/// streaming rows from the server to the file. Nothing is written when the
/// destination exists and `overwrite` is false; a failed or cancelled export
/// leaves any existing file untouched (see [`RowFileWriter`]).
pub fn export_query(
    conn: &mut dyn Connector,
    database: Option<&str>,
    sql: &str,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
) -> ConnectorResult<ExportOutcome> {
    single_query(conn.driver(), sql)?;
    let Some(mut writer) = RowFileWriter::create(dest, format, overwrite)? else {
        return Ok(not_written(dest));
    };
    struct Sink<'a>(&'a mut RowFileWriter);
    impl RowSink for Sink<'_> {
        fn columns(&mut self, columns: &[ColumnMeta]) -> ConnectorResult<()> {
            Ok(self.0.columns(columns)?)
        }
        fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()> {
            Ok(self.0.row(row)?)
        }
    }
    conn.stream_query(database, sql, &mut Sink(&mut writer))?;
    Ok(writer.finish()?)
}

/// Refuse when the network policy (offline mode, database connections off)
/// does not allow opening a connection to a database server now. Checked
/// before every new network connection a server connector makes: the first
/// one, one per extra database, and the one that cancels a query.
pub(crate) fn check_network(policy: &NetworkPolicy) -> ConnectorResult<()> {
    policy
        .check(NetworkPurpose::UserDatabaseConnection)
        .map_err(|e| ConnectorError::NetworkBlocked(e.to_string()))
}

/// Open a connection. Remote drivers consult the network policy first.
pub fn connect(
    config: &ConnectionConfig,
    password: &Password,
    policy: &NetworkPolicy,
) -> ConnectorResult<Box<dyn Connector>> {
    config.validate()?;
    if !config.driver.is_file_based() {
        check_network(policy)?;
    }
    tracing::info!(
        driver = config.driver.token(),
        read_only = config.read_only,
        "opening database connection"
    );
    let conn: Box<dyn Connector> = match config.driver {
        Driver::Postgres => Box::new(postgres_conn::PgConnector::connect(
            config,
            password,
            policy.clone(),
        )?),
        Driver::MySql | Driver::MariaDb => Box::new(mysql_conn::MySqlConnector::connect(
            config,
            password,
            policy.clone(),
        )?),
        Driver::Sqlite => Box::new(sqlite_conn::SqliteConnector::open(config)?),
        Driver::DuckDb => Box::new(duckdb_conn::DuckDbConnector::open(config)?),
    };
    Ok(conn)
}

/// Run `execute_script` with the configured query timeout: when it elapses,
/// the query is cancelled through the connection's cancel handle.
pub fn execute_with_timeout(
    conn: &mut dyn Connector,
    database: Option<&str>,
    sql: &str,
    max_rows: usize,
    timeout_secs: u32,
) -> ConnectorResult<QueryOutcome> {
    if timeout_secs == 0 {
        return conn.execute_script(database, sql, max_rows);
    }
    let watchdog = util::Watchdog::start(
        conn.cancel_handle(),
        Duration::from_secs(u64::from(timeout_secs)),
    );
    let result = conn.execute_script(database, sql, max_rows);
    if watchdog.finish() {
        // Some engines end an interrupted statement without an error (MySQL's
        // SLEEP() returns 1); once the deadline fired the result is partial.
        return Err(ConnectorError::Timeout(timeout_secs));
    }
    result
}

// ---- read-only guard ------------------------------------------------------------

/// Client-side check for read-only connections: only statements that read
/// are sent. The server-side protection (read-only transactions or open
/// modes) remains in force; this guard additionally keeps session settings
/// that could lift it (`SET`, `BEGIN`, …) from being sent at all.
pub fn check_read_only(driver: Driver, statement: &str) -> ConnectorResult<()> {
    let kw = leading_keyword_in(statement, driver.dialect());
    let allowed = matches!(
        kw.as_str(),
        "select" | "with" | "values" | "table" | "show" | "explain" | "describe" | "desc"
    ) || (kw == "pragma" && driver == Driver::Sqlite)
        || (kw == "from" && driver == Driver::DuckDb);
    if !allowed {
        return Err(ConnectorError::ReadOnly(format!(
            "this connection is read-only: {} statements are not allowed",
            if kw.is_empty() {
                "these".to_string()
            } else {
                kw.to_uppercase()
            }
        )));
    }
    if matches!(driver, Driver::MySql | Driver::MariaDb) {
        // Any OUTFILE or DUMPFILE word, wherever comments or spaces put it
        // (`INTO/**/OUTFILE`), and inside `/*!…*/`, which MySQL runs.
        let words = words_in(statement, driver.dialect());
        if words.iter().any(|w| w == "outfile" || w == "dumpfile") {
            return Err(ConnectorError::ReadOnly(
                "this connection is read-only: SELECT … INTO OUTFILE/DUMPFILE is not allowed"
                    .into(),
            ));
        }
    }
    if driver == Driver::DuckDb {
        hds_file_engine::analytics::check_statement_allowed(statement)?;
    }
    Ok(())
}

/// Shared check of [`export_query`] for every driver's tests. `table` must
/// exist, be empty and have the columns `id INT, name VARCHAR(40), note
/// VARCHAR(40) NULL`.
#[cfg(test)]
pub(crate) fn check_export(c: &mut dyn Connector, database: Option<&str>, table: &str) {
    const N: u64 = 1500;
    let values: Vec<String> = (1..=N)
        .map(|i| {
            let note = if i % 2 == 0 {
                "NULL".to_string()
            } else {
                format!("'n{i}'")
            };
            format!("({i}, 'name, \"{i}\"', {note})")
        })
        .collect();
    c.execute_script(
        database,
        &format!("INSERT INTO {table} VALUES {}", values.join(",")),
        1,
    )
    .expect("insert");
    let dir = tempfile::tempdir().expect("tmp");
    let query = format!("SELECT id, name, note FROM {table} ORDER BY id");

    let csv = dir.path().join("out.csv");
    let out = export_query(c, database, &query, &csv, ExportFormat::Csv, false).expect("csv");
    assert!(out.written && out.rows == N, "{out:?}");
    let text = std::fs::read_to_string(&csv).expect("read csv");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len() as u64, N + 1);
    assert_eq!(lines[0], "id,name,note");
    assert_eq!(lines[1], "1,\"name, \"\"1\"\"\",n1");
    assert_eq!(lines[2], "2,\"name, \"\"2\"\"\",");

    let jsonl = dir.path().join("out.jsonl");
    let out =
        export_query(c, database, &query, &jsonl, ExportFormat::JsonLines, false).expect("jsonl");
    assert_eq!(out.rows, N);
    let text = std::fs::read_to_string(&jsonl).expect("read jsonl");
    let first: Vec<serde_json::Value> = text
        .lines()
        .take(2)
        .map(|l| serde_json::from_str(l).expect("json line"))
        .collect();
    assert_eq!(
        first[0],
        serde_json::json!({"id": 1, "name": "name, \"1\"", "note": "n1"})
    );
    assert_eq!(
        first[1],
        serde_json::json!({"id": 2, "name": "name, \"2\"", "note": null})
    );

    // An existing file is kept unless overwrite was confirmed.
    let again = export_query(c, database, &query, &csv, ExportFormat::Csv, false).expect("again");
    assert!(again.already_exists && !again.written);

    // An empty result still writes the header.
    let empty = dir.path().join("empty.csv");
    let q = format!("SELECT id, name FROM {table} WHERE id < 0");
    assert_eq!(
        export_query(c, database, &q, &empty, ExportFormat::Csv, false)
            .expect("empty")
            .rows,
        0
    );
    assert_eq!(
        std::fs::read_to_string(&empty).expect("read").trim(),
        "id,name"
    );

    // Only one query that reads is exported; nothing else is run.
    let refused = dir.path().join("refused.csv");
    let delete = format!("DELETE FROM {table}");
    assert!(matches!(
        export_query(c, database, &delete, &refused, ExportFormat::Csv, false),
        Err(ConnectorError::ReadOnly(_))
    ));
    let two = format!("{query}; {query}");
    assert!(matches!(
        export_query(c, database, &two, &refused, ExportFormat::Csv, false),
        Err(ConnectorError::Query(_))
    ));
    assert!(!refused.exists());

    // A whole table, addressed as the navigator shows it.
    let current = c.server_info().expect("info").current_database;
    let object = ObjectPath {
        database: current,
        schema: None,
        name: table.to_string(),
    };
    struct Count(u64);
    impl RowSink for Count {
        fn columns(&mut self, _: &[ColumnMeta]) -> ConnectorResult<()> {
            Ok(())
        }
        fn row(&mut self, _: &[Option<String>]) -> ConnectorResult<()> {
            self.0 += 1;
            Ok(())
        }
    }
    let mut count = Count(0);
    let sql = select_all_sql(c.driver(), &object);
    assert_eq!(
        c.stream_query(database, &sql, &mut count)
            .expect("whole table"),
        N
    );
    assert_eq!(count.0, N);

    // A sink that fails part-way stops the query, and the connection stays usable.
    struct Failing(u32);
    impl RowSink for Failing {
        fn columns(&mut self, _: &[ColumnMeta]) -> ConnectorResult<()> {
            Ok(())
        }
        fn row(&mut self, _: &[Option<String>]) -> ConnectorResult<()> {
            self.0 += 1;
            if self.0 > 10 {
                Err(ConnectorError::Query("disk full".into()))
            } else {
                Ok(())
            }
        }
    }
    let e = c
        .stream_query(database, &query, &mut Failing(0))
        .expect_err("sink error");
    assert!(e.to_string().contains("disk full"), "{e}");
    let count = c
        .execute_script(database, &format!("SELECT COUNT(*) FROM {table}"), 1)
        .expect("still usable");
    assert_eq!(
        count.result.rows[0][0].as_deref(),
        Some(N.to_string().as_str())
    );

    // Streamed values are whole: long text and binary values are not
    // shortened as they are for display (HDS-058).
    let (long, blob) = match c.driver() {
        Driver::Sqlite => (
            "replace(hex(zeroblob(2500)), '00', 'xx')",
            "x'abababababababababababababababababababababababababababababababababababababababab'",
        ),
        Driver::Postgres => ("repeat('x', 5000)", "decode(repeat('ab', 40), 'hex')"),
        Driver::MySql | Driver::MariaDb => ("REPEAT('x', 5000)", "UNHEX(REPEAT('AB', 40))"),
        Driver::DuckDb => ("repeat('x', 5000)", "unhex(repeat('ab', 40))"),
    };
    struct Keep(Vec<Vec<Option<String>>>);
    impl RowSink for Keep {
        fn columns(&mut self, _: &[ColumnMeta]) -> ConnectorResult<()> {
            Ok(())
        }
        fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()> {
            self.0.push(row.to_vec());
            Ok(())
        }
    }
    let sql = format!("SELECT {long} AS long_text, {blob} AS bytes");
    let mut kept = Keep(Vec::new());
    c.stream_query(database, &sql, &mut kept)
        .expect("long values");
    let row = &kept.0[0];
    assert_eq!(row[0].as_deref(), Some("x".repeat(5000).as_str()));
    let bytes = row[1].as_deref().expect("bytes").to_ascii_lowercase();
    assert!(
        bytes.contains(&"ab".repeat(40)) && !bytes.contains('…'),
        "{bytes}"
    );
    let long_csv = dir.path().join("long.csv");
    export_query(c, database, &sql, &long_csv, ExportFormat::Csv, false).expect("long csv");
    assert!(
        std::fs::read_to_string(&long_csv)
            .expect("read")
            .contains(&"x".repeat(5000))
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_is_redacted() {
        assert_eq!(
            format!("{:?}", Password::new("s3cret")),
            "Password(<redacted>)"
        );
    }

    #[test]
    fn explain_wraps_one_plannable_statement() {
        assert_eq!(
            Driver::Postgres.explain_sql("  SELECT 1 ; ").as_deref(),
            Some("EXPLAIN SELECT 1")
        );
        assert_eq!(
            Driver::Sqlite
                .explain_sql("-- c\nDELETE FROM t WHERE a = ';'")
                .as_deref(),
            Some("EXPLAIN QUERY PLAN -- c\nDELETE FROM t WHERE a = ';'")
        );
        assert_eq!(
            Driver::DuckDb.explain_sql("FROM t").as_deref(),
            Some("EXPLAIN FROM t")
        );
        assert!(Driver::Postgres.explain_sql("FROM t").is_none());
        assert!(Driver::Sqlite.explain_sql("TABLE t").is_none());
        assert!(Driver::MySql.explain_sql("SELECT 1; SELECT 2").is_none());
        assert!(Driver::MySql.explain_sql("DROP TABLE t").is_none());
        assert!(
            Driver::Postgres
                .explain_sql("EXPLAIN ANALYZE SELECT 1")
                .is_none()
        );
        assert!(Driver::DuckDb.explain_sql("   ").is_none());
    }

    #[test]
    fn read_only_guard_allows_reads_only() {
        for ok in [
            "SELECT 1",
            "  with x as (select 1) select * from x",
            "(SELECT 1)",
            "show tables",
            "EXPLAIN SELECT 1",
        ] {
            assert!(check_read_only(Driver::Postgres, ok).is_ok(), "{ok}");
        }
        for bad in [
            "INSERT INTO t VALUES (1)",
            "set default_transaction_read_only = off",
            "BEGIN",
            "drop table t",
            "COPY t TO '/tmp/x'",
            "",
        ] {
            assert!(
                matches!(
                    check_read_only(Driver::Postgres, bad),
                    Err(ConnectorError::ReadOnly(_))
                ),
                "{bad}"
            );
        }
        assert!(check_read_only(Driver::MySql, "SELECT * FROM t INTO OUTFILE '/tmp/x'").is_err());
        assert!(check_read_only(Driver::Sqlite, "PRAGMA table_info(t)").is_ok());
        assert!(check_read_only(Driver::Postgres, "PRAGMA x").is_err());
    }

    #[test]
    fn validation_catches_incomplete_settings() {
        let mut c = ConnectionConfig::new(Driver::Postgres);
        assert!(c.validate().is_err()); // no user
        c.username = "me".into();
        assert!(c.validate().is_ok());
        let mut m = ConnectionConfig::new(Driver::MySql);
        m.username = "me".into();
        assert_eq!(
            m.tls.mode,
            TlsMode::VerifyFull,
            "certificates are checked by default"
        );
        assert!(m.validate().is_ok());
        m.tls.mode = TlsMode::Prefer;
        assert!(m.validate().is_err(), "MySQL does not offer TLS prefer");
        m.tls.mode = TlsMode::Require;
        assert!(m.validate().is_ok());
        m.tls.client_cert_path = "/c.pem".into();
        assert!(m.validate().is_err());
        assert!(ConnectionConfig::new(Driver::Sqlite).validate().is_err());
    }

    #[test]
    fn blocked_network_refuses_remote_but_not_files() {
        let policy = NetworkPolicy::new(hds_core::network::NetworkSettings {
            block_database_connections: true,
            ..Default::default()
        });
        let mut c = ConnectionConfig::new(Driver::Postgres);
        c.username = "me".into();
        // Nothing listens on this port; the policy must refuse before trying.
        c.port = 1;
        assert!(matches!(
            connect(&c, &Password::none(), &policy),
            Err(ConnectorError::NetworkBlocked(_))
        ));
        let d = tempfile::tempdir().expect("tmp");
        let mut f = ConnectionConfig::new(Driver::DuckDb);
        let file = d.path().join("x.duckdb");
        drop(duckdb::Connection::open(&file).expect("create"));
        f.file_path = file.display().to_string();
        assert!(connect(&f, &Password::none(), &policy).is_ok());
    }

    /// F19/F20: an imported or saved profile may not name a network share
    /// as its database file or TLS file. `//tmp/...` is a real file on
    /// Linux, so before the check the connection opened; on Windows the
    /// same `//host/share/...` is an SMB sign-in to `host`, and file
    /// drivers skip the network policy, so it happened even offline.
    #[test]
    fn database_and_tls_files_must_be_on_this_computer() {
        let policy = NetworkPolicy::default();
        let d = tempfile::tempdir().expect("tmp");
        let file = d.path().join("x.sqlite");
        drop(rusqlite::Connection::open(&file).expect("create"));
        let duck = d.path().join("x.duckdb");
        drop(duckdb::Connection::open(&duck).expect("create"));
        for (driver, path) in [(Driver::Sqlite, &file), (Driver::DuckDb, &duck)] {
            let mut c = ConnectionConfig::new(driver);
            c.file_path = format!("/{}", path.display());
            let e = c.validate().expect_err("network form");
            assert!(e.to_string().contains("only files on this computer"), "{e}");
            assert!(connect(&c, &Password::none(), &policy).is_err());
            for bad in [
                r"\\attacker.example\s\x.sqlite",
                r"\??\UNC\attacker.example\s\x.sqlite",
                r"\\?\UNC\attacker.example\s\x.sqlite",
            ] {
                c.file_path = bad.into();
                assert!(c.validate().is_err(), "{bad}");
            }
            c.file_path = path.display().to_string();
            c.validate().expect("local file");
            assert!(connect(&c, &Password::none(), &policy).is_ok());
        }
        let mut m = ConnectionConfig::new(Driver::Postgres);
        m.username = "me".into();
        m.tls.mode = TlsMode::VerifyFull;
        m.tls.ca_cert_path = r"\\attacker.example\s\ca.pem".into();
        assert!(m.validate().is_err(), "CA file on a share");
        m.tls.ca_cert_path = "/etc/ssl/ca.pem".into();
        m.validate().expect("local CA file");
        m.tls.client_cert_path = "//attacker.example/s/c.pem".into();
        m.tls.client_key_path = "/home/me/k.pem".into();
        assert!(m.validate().is_err(), "client certificate on a share");
        m.tls.client_cert_path = "/home/me/c.pem".into();
        m.tls.client_key_path = r"\??\UNC\attacker.example\s\k.pem".into();
        assert!(m.validate().is_err(), "client key on a share");
        m.tls.client_key_path = "/home/me/k.pem".into();
        m.validate().expect("local client files");
    }
}
