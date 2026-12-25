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

/// Settings applied to every DuckDB connection the application creates
/// ([`safe_settings`] is the full text).
///
/// Extension autoinstall/autoload are disabled so a query can never trigger
/// a download, no extension repository can be added, the extension folder
/// points where no file can ever be (see [`no_extension_folder`]), and the
/// configuration is then locked so SQL cannot turn any of them back on.
pub fn safe_settings() -> String {
    format!(
        "
    SET autoinstall_known_extensions = false;
    SET autoload_known_extensions = false;
    SET allow_community_extensions = false;
    SET allow_extension_repositories = 'forbidden';
    SET extension_directory = {};
    SET lock_configuration = true;
",
        crate::sql_text::quote_literal(&no_extension_folder())
    )
}

/// The extension folder DuckDB is given: a path below a file, which can
/// never be a folder, so nothing is ever loaded from it.
///
/// `ATTACH … (TYPE sqlite|postgres|mysql)` loads its scanner extension
/// explicitly, whatever the autoload settings say. With DuckDB's default
/// folder (`~/.duckdb/extensions`) a scanner installed there by the DuckDB
/// command-line tool would load, and shared SQL could then open connections
/// outside the network policy. The path is below the running program's own
/// file; where that is unknown, below `/dev/null` (a device, not a folder).
pub fn no_extension_folder() -> String {
    const NAME: &str = "handuforge-no-extensions";
    let below_program = std::env::current_exe()
        .ok()
        .filter(|exe| exe.is_file())
        .and_then(|exe| exe.join(NAME).to_str().map(str::to_owned));
    match below_program {
        Some(path) => path,
        None if cfg!(windows) => format!(r"\\.\NUL\{NAME}"),
        None => format!("/dev/null/{NAME}"),
    }
}

/// Statements that manage DuckDB extensions. `INSTALL` downloads from the
/// network, `LOAD` runs code from the extension folder, `UPDATE EXTENSIONS`
/// downloads again, `CREATE EXTENSION REPOSITORY` fetches from a host, and
/// `IMPORT DATABASE` (or the `import_database` pragma) runs the statements of
/// a folder's `schema.sql` and `load.sql`, which this check never sees. All
/// of them are refused, also behind `EXPLAIN` or `PREPARE … AS`, and however
/// comments and spaces separate their words: Parquet and JSON are compiled
/// in and nothing else is loaded at runtime.
pub fn check_statement_allowed(stmt: &str) -> FileEngineResult<()> {
    if is_extension_statement(stmt) {
        return Err(FileEngineError::Query(
            "installing or loading DuckDB extensions is disabled: handuFORGE never downloads \
             code at runtime. Parquet and JSON support are built in."
                .into(),
        ));
    }
    if uses_external_resources(stmt) {
        return Err(FileEngineError::Query(
            "DuckDB external resources are disabled: a resource decides the database type of \
             what it attaches, and DuckDB loads a type it does not know as an extension file."
                .into(),
        ));
    }
    if names_unknown_database_type(stmt) {
        return Err(FileEngineError::Query(format!(
            "ATTACH and CONNECT accept only a known database type as TYPE ({}), written as a \
             plain name or a plain string: DuckDB loads any other TYPE as an extension file.",
            KNOWN_DATABASE_TYPES.join(", ")
        )));
    }
    Ok(())
}

/// The `TYPE` values `ATTACH` and `CONNECT` accept. DuckDB reads a `TYPE`
/// that holds `.`, `/` or `\` as the path of an extension file and loads it
/// directly, without looking in the extension folder, and the value is an
/// expression (`'/a' || '/b'`, `lower(…)`), so only these names, written as a
/// single word or plain quoted string, are let through. Apart from `duckdb`
/// each names an extension, which DuckDB then looks for in the extension
/// folder (see [`no_extension_folder`]) and never finds.
pub const KNOWN_DATABASE_TYPES: &[&str] = &[
    "duckdb",
    "sqlite",
    "sqlite3",
    "sqlite_scanner",
    "postgres",
    "postgresql",
    "postgres_scanner",
    "mysql",
    "mysql_scanner",
    "ducklake",
    "motherduck",
    "md",
    "iceberg",
    "delta",
];

/// The table functions that define, create, register or remove DuckDB
/// external resources. Refused by name wherever they appear, also inside a
/// string (for `query('…')`).
const EXTERNAL_RESOURCE_FUNCTIONS: &[&str] = &[
    "register_external_resource_type",
    "create_external_resource",
    "register_external_resource",
    "destroy_external_resource",
    "deregister_external_resource",
];

/// Any use of DuckDB external resources. A resource's status result sets the
/// `type` option of what `ATTACH`/`CONNECT … TO [NEW TEMPORARY] EXTERNAL
/// RESOURCE` attaches, without a `TYPE` token in the text, and DuckDB loads
/// a type holding a path as an extension file. The only statements that
/// attach a resource are spelled with the words `EXTERNAL RESOURCE`, so the
/// two words next to each other (any letter case, any spaces or comments
/// between) are refused anywhere in a statement: that covers `CREATE`,
/// `REGISTER`, `DESTROY` and `SHOW EXTERNAL RESOURCE…` and both attachment
/// forms, also behind `EXPLAIN` or `PREPARE`. The functions in
/// [`EXTERNAL_RESOURCE_FUNCTIONS`] are refused as well.
fn uses_external_resources(stmt: &str) -> bool {
    use crate::sql_text::TokenKind;
    let code = code_tokens(stmt);
    let name = |t: &crate::sql_text::Token| -> Option<String> {
        match t.kind {
            TokenKind::Word => Some(t.text(stmt).to_ascii_lowercase()),
            TokenKind::QuotedIdent => {
                Some(t.text(stmt).trim_matches(['"', '`']).to_ascii_lowercase())
            }
            _ => None,
        }
    };
    let names: Vec<Option<String>> = code.iter().map(name).collect();
    let keyword_pair = names.windows(2).any(|w| {
        w[0].as_deref() == Some("external")
            && matches!(w[1].as_deref(), Some("resource" | "resources"))
    });
    if keyword_pair {
        return true;
    }
    code.iter().zip(&names).any(|(t, n)| match n {
        Some(n) => EXTERNAL_RESOURCE_FUNCTIONS.contains(&n.as_str()),
        None if t.kind == TokenKind::Str => {
            let text = t.text(stmt).to_ascii_lowercase();
            EXTERNAL_RESOURCE_FUNCTIONS.iter().any(|f| text.contains(f))
        }
        None => false,
    })
}

/// The tokens of a DuckDB statement that are code (no spaces or comments).
fn code_tokens(stmt: &str) -> Vec<crate::sql_text::Token> {
    crate::sql_text::tokenize(stmt, crate::sql_text::Dialect::DuckDb)
        .into_iter()
        .filter(|t| !t.is_trivia())
        .collect()
}

/// An `ATTACH` or `CONNECT` statement (also behind `EXPLAIN`, `PREPARE … AS`
/// or brackets) with a `TYPE` option that is not one of
/// [`KNOWN_DATABASE_TYPES`] written as one plain token. The option name is
/// matched in any letter case and quoted too; anything but exactly one word,
/// `'…'` or `"…"` holding a known type, up to the next `,` or `)`, counts as
/// unknown, so expressions, escape and dollar strings are all refused.
fn names_unknown_database_type(stmt: &str) -> bool {
    use crate::sql_text::TokenKind;
    let code = code_tokens(stmt);
    let start = statement_start(stmt, &code);
    let leading = code
        .get(start)
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| t.text(stmt).to_ascii_lowercase());
    if !matches!(leading.as_deref(), Some("attach" | "connect")) {
        return false;
    }
    let unquoted = |t: &crate::sql_text::Token| -> Option<String> {
        let text = t.text(stmt);
        match t.kind {
            TokenKind::Word => Some(text.to_ascii_lowercase()),
            TokenKind::Str | TokenKind::QuotedIdent if t.closed && text.len() >= 2 => {
                Some(text[1..text.len() - 1].to_ascii_lowercase())
            }
            _ => None,
        }
    };
    let is_type_key = |t: &crate::sql_text::Token| {
        matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent)
            && unquoted(t).as_deref() == Some("type")
    };
    for (k, key) in code.iter().enumerate().skip(start + 1) {
        if !is_type_key(key) {
            continue;
        }
        let value: Vec<_> = code[k + 1..]
            .iter()
            .take_while(|t| {
                !(t.kind == TokenKind::Close
                    || t.kind == TokenKind::Semicolon
                    || (t.kind == TokenKind::Other && t.text(stmt) == ","))
            })
            .collect();
        let known = match value.as_slice() {
            [only] => {
                unquoted(only).is_some_and(|name| KNOWN_DATABASE_TYPES.contains(&name.as_str()))
            }
            _ => false,
        };
        if !known {
            return true;
        }
    }
    false
}

/// Where the statement itself starts: past brackets, `EXPLAIN [ANALYZE]
/// [(…)]` and `PREPARE name [(types)] AS`.
fn statement_start(stmt: &str, code: &[crate::sql_text::Token]) -> usize {
    use crate::sql_text::TokenKind;
    let word = |i: usize| -> Option<String> {
        code.get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(stmt).to_ascii_lowercase())
    };
    let mut i = 0;
    loop {
        if code.get(i).is_some_and(|t| t.kind == TokenKind::Open) {
            i += 1;
            continue;
        }
        match word(i).as_deref() {
            Some("explain") => {
                i += 1;
                if matches!(word(i).as_deref(), Some("analyze" | "analyse")) {
                    i += 1;
                }
                if code.get(i).is_some_and(|t| t.kind == TokenKind::Open) {
                    let mut depth = 0;
                    while let Some(t) = code.get(i) {
                        i += 1;
                        match t.kind {
                            TokenKind::Open => depth += 1,
                            TokenKind::Close => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some("prepare") => {
                let mut depth = 0;
                i += 1;
                while let Some(t) = code.get(i) {
                    i += 1;
                    match t.kind {
                        TokenKind::Open => depth += 1,
                        TokenKind::Close => depth -= 1,
                        TokenKind::Word
                            if depth == 0 && t.text(stmt).eq_ignore_ascii_case("as") =>
                        {
                            break;
                        }
                        _ => {}
                    }
                }
            }
            _ => break,
        }
    }
    i
}

fn is_extension_statement(stmt: &str) -> bool {
    use crate::sql_text::TokenKind;
    let code = code_tokens(stmt);
    // The pragma runs a folder's SQL however it is called (PRAGMA, CALL, a
    // table function, a quoted name).
    let names_import = code.iter().any(|t| {
        let text = match t.kind {
            TokenKind::Word => t.text(stmt),
            TokenKind::QuotedIdent => t.text(stmt).trim_matches(['"', '`']),
            _ => return false,
        };
        text.eq_ignore_ascii_case("import_database")
    });
    if names_import {
        return true;
    }
    let word = |i: usize| -> Option<String> {
        code.get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(stmt).to_ascii_lowercase())
    };
    let i = statement_start(stmt, &code);
    let words: Vec<String> = (i..i + 4).map_while(word).collect();
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    matches!(
        w.as_slice(),
        ["install" | "load" | "force" | "import", ..]
            | ["update", "extensions", ..]
            | ["create", "extension", "repository", ..]
            | ["create", "or", "replace", "extension", ..]
            | ["drop", "extension", "repository", ..]
    )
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
/// comment, a quote) can never hide a second statement:
///
/// - text that DuckDB reads as queries only must be at most one query;
/// - for any other text DuckDB does not report a count, so every `;` that
///   the splitter reads as inside a string, a name or a comment is replaced
///   by `}` and DuckDB parses the result again. Where DuckDB had read that
///   `;` as the end of a statement, the `}` follows a complete statement,
///   which no statement can continue, and the parse fails: the text is
///   refused.
///
/// A syntax error is left for DuckDB to report: it then runs nothing.
pub fn check_single_statement(conn: &Connection, stmt: &str) -> FileEngineResult<()> {
    let hidden = || {
        FileEngineError::Query(
            "DuckDB reads more than one statement here: check the comments and quotes, and run \
             one statement at a time"
                .into(),
        )
    };
    if split_statements(stmt).len() > 1 {
        return Err(hidden());
    }
    match duckdb_reading(conn, stmt)? {
        Reading::Queries(0 | 1) | Reading::Invalid => Ok(()),
        Reading::Queries(_) => Err(hidden()),
        Reading::NotOnlyQueries => {
            if duckdb_splits_at(conn, stmt, &semicolons_inside_tokens(stmt))? {
                Err(hidden())
            } else {
                Ok(())
            }
        }
    }
}

/// Byte positions of the `;` that the splitter reads as part of a string, a
/// quoted name or a comment.
fn semicolons_inside_tokens(stmt: &str) -> Vec<usize> {
    use crate::sql_text::{Dialect, TokenKind, tokenize};
    tokenize(stmt, Dialect::DuckDb)
        .into_iter()
        .filter(|t| t.kind != TokenKind::Semicolon)
        .flat_map(|t| {
            t.text(stmt)
                .match_indices(';')
                .map(move |(at, _)| t.start + at)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Whether DuckDB ends a statement at one of the `;` at `positions`: with
/// each of them replaced by `}`, DuckDB can no longer parse the text.
fn duckdb_splits_at(conn: &Connection, stmt: &str, positions: &[usize]) -> FileEngineResult<bool> {
    if positions.is_empty() {
        return Ok(false);
    }
    let probe: String = stmt
        .char_indices()
        .map(|(at, c)| if positions.contains(&at) { '}' } else { c })
        .collect();
    Ok(matches!(duckdb_reading(conn, &probe)?, Reading::Invalid))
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
    conn.execute_batch(&safe_settings())?;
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
    /// Formulas in CSV are neutralised (see [`AnalyticsSession::export_with`]).
    pub fn export(
        &self,
        sql: &str,
        dest: &std::path::Path,
        format: crate::export::ExportFormat,
        overwrite: bool,
    ) -> FileEngineResult<crate::export::ExportOutcome> {
        self.export_with(sql, dest, format, overwrite, Default::default())
    }

    /// [`AnalyticsSession::export`] with explicit export options.
    pub fn export_with(
        &self,
        sql: &str,
        dest: &std::path::Path,
        format: crate::export::ExportFormat,
        overwrite: bool,
        options: crate::export::ExportOptions,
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
            Some(scratch) => crate::confined::export(
                &self.conn,
                scratch.path(),
                body,
                dest,
                format,
                overwrite,
                options,
            ),
            None => crate::export::copy_select(&self.conn, body, dest, format, overwrite, options),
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

    /// F21: the engine check counts statements for every statement kind, not
    /// only for text that starts like a query.
    #[test]
    fn engine_check_counts_statements_of_every_kind() {
        let s = AnalyticsSession::new().expect("session");
        let c = &s.conn;
        for sql in [
            "CREATE TABLE f21a AS SELECT 1; CREATE TABLE f21b AS SELECT 2",
            "CREATE TABLE f21c AS SELECT 1 --\r; LOAD httpfs",
            "DESCRIBE SELECT 1 --\r; CREATE TABLE f21d AS SELECT 1",
            "EXPLAIN SELECT 1 --\r; ATTACH ':memory:' AS other",
        ] {
            assert!(check_single_statement(c, sql).is_err(), "{sql:?}");
        }
        for sql in [
            "CREATE TABLE ok1 AS SELECT ';' AS a -- ;\n",
            "CREATE TABLE ok2 (a VARCHAR DEFAULT 'x;y') /* ; */",
            "CREATE TABLE \"ok;3\" AS SELECT $q$;$q$ AS b",
            "INSERT INTO ok1 VALUES (E'\\';')",
        ] {
            assert!(check_single_statement(c, sql).is_ok(), "{sql:?}");
            c.execute_batch(sql).expect("runs");
        }
        // Nothing hidden ran: the tables of the refused texts do not exist.
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM duckdb_tables() WHERE table_name LIKE 'f21%'",
                [],
                |r| r.get(0),
            )
            .expect("count");
        assert_eq!(n, 0);
    }

    /// F33 and F63: statements that load or fetch extensions are refused
    /// however they are spelled.
    #[test]
    fn extension_statements_are_refused_in_every_spelling() {
        for sql in [
            "IMPORT DATABASE '/tmp/somewhere'",
            "/* x */ import database 'dir'",
            "PRAGMA import_database('/tmp/somewhere')",
            "pragma IMPORT_DATABASE ('dir')",
            "CALL import_database('dir')",
            "/* refresh */ UPDATE EXTENSIONS",
            "UPDATE/**/EXTENSIONS",
            "UPDATE -- x\nEXTENSIONS",
            "UPDATE EXTENSIONS(httpfs)",
            "update\textensions",
            "CREATE EXTENSION REPOSITORY example.com",
            "create or replace extension repository r with prefix 'https://example.com'",
            "PREPARE p AS INSTALL httpfs",
            "PREPARE p AS LOAD httpfs",
            "PREPARE p AS IMPORT DATABASE 'dir'",
            "EXPLAIN LOAD httpfs",
            "EXPLAIN ANALYZE INSTALL httpfs",
            "(INSTALL httpfs)",
        ] {
            let e = check_statement_allowed(sql).expect_err(sql);
            assert!(e.to_string().contains("never downloads"), "{sql}: {e}");
        }
        for sql in [
            "UPDATE extensions_seen SET n = 1",
            "UPDATE t SET extensions = 1",
            "SELECT load, install FROM metrics",
            "SELECT 'INSTALL httpfs'",
            "PREPARE q AS SELECT 1",
            "EXPLAIN SELECT 1",
            "CREATE TABLE imports (a INT)",
        ] {
            assert!(check_statement_allowed(sql).is_ok(), "{sql}");
        }
        // The engine itself refuses new extension repositories.
        let s = AnalyticsSession::new().expect("session");
        assert!(
            s.conn
                .execute_batch("CREATE EXTENSION REPOSITORY r WITH PREFIX 'https://example.com'")
                .is_err()
        );
    }

    /// The probe behind [`check_single_statement`]: replacing a `;` where
    /// DuckDB ends a statement breaks the parse; one inside a string or a
    /// comment does not.
    #[test]
    fn probe_finds_where_duckdb_ends_a_statement() {
        let conn = Connection::open_in_memory().expect("db");
        let at = |s: &str, from: usize| s[from..].find(';').map(|p| p + from).expect("a ;");
        let hidden = "CREATE TABLE t AS SELECT 1 --\r; LOAD httpfs";
        assert!(duckdb_splits_at(&conn, hidden, &[at(hidden, 0)]).expect("probe"));
        let quoted = "CREATE TABLE t AS SELECT ';' AS a -- ;\n";
        let first = at(quoted, 0);
        assert!(!duckdb_splits_at(&conn, quoted, &[first, at(quoted, first + 1)]).expect("probe"));
        assert!(!duckdb_splits_at(&conn, quoted, &[]).expect("probe"));
        assert_eq!(
            semicolons_inside_tokens(quoted),
            vec![first, at(quoted, first + 1)]
        );
    }

    /// The DuckDB vectors of `testdata/sql_lexing_vectors.json` marked
    /// `oracle` are checked against DuckDB's own parser.
    #[test]
    fn lexing_vectors_agree_with_duckdb() {
        let raw = include_str!("../../../testdata/sql_lexing_vectors.json");
        let doc: serde_json::Value = serde_json::from_str(raw).expect("vectors parse");
        let conn = open_engine().expect("engine");
        let mut checked = 0;
        for v in doc["vectors"].as_array().expect("vectors") {
            if v["oracle"].as_bool() != Some(true) {
                continue;
            }
            let sql = v["sql"].as_str().expect("sql");
            let want = v["statements"].as_array().expect("statements").len();
            match duckdb_reading(&conn, sql).expect("reading") {
                Reading::Queries(n) => assert_eq!(n, want, "{}", v["id"]),
                _ => panic!("{}: DuckDB does not read only queries here", v["id"]),
            }
            checked += 1;
        }
        assert!(checked >= 10, "{checked}");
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
    fn attach_types_never_load_extensions_from_the_users_folder() {
        // `ATTACH … (TYPE sqlite|postgres|mysql)` loads the scanner
        // extension explicitly, even with autoload off. With DuckDB's default
        // folder (~/.duckdb) a scanner installed by the DuckDB CLI would load
        // and could connect outside the network policy, so the folder points
        // where no file can ever be.
        let s = AnalyticsSession::new().expect("session");
        let folder = s
            .run("SELECT current_setting('extension_directory') AS d", 1)
            .expect("setting")
            .result
            .rows[0][0]
            .clone()
            .unwrap_or_default();
        assert!(!folder.is_empty(), "the extension folder must be set");
        assert!(!folder.contains(".duckdb"), "{folder}");
        assert_eq!(folder, no_extension_folder());
        let below_a_file = std::path::Path::new(&folder)
            .ancestors()
            .skip(1)
            .any(std::path::Path::is_file);
        assert!(below_a_file, "{folder} must lie below a file");
        for sql in [
            "ATTACH '/x/x.db' AS q (TYPE sqlite)",
            "ATTACH 'host=localhost dbname=x' AS p (TYPE postgres)",
            "ATTACH 'host=localhost' AS m (TYPE mysql)",
        ] {
            let e = s.run(sql, 1).expect_err(sql).to_string();
            // DuckDB names the file it looked for: it is in that folder.
            assert!(e.contains(&folder), "{sql}: {e}");
            assert!(!e.contains(".duckdb/extensions"), "{sql}: {e}");
        }
        // SQL cannot point it back.
        assert!(s.run("SET extension_directory = '/tmp'", 1).is_err());
        assert!(s.run("RESET extension_directory", 1).is_err());
    }

    /// F33/F63 follow-up: DuckDB reads a `TYPE` holding `.`, `/` or `\` as
    /// the path of an extension file and loads it directly, without looking
    /// in the extension folder. Every `TYPE` that is not a known database
    /// type is refused before DuckDB sees it, whatever expression spells it.
    #[test]
    fn attach_types_naming_an_extension_file_are_refused() {
        // DuckDB lowercases the TYPE value, so the file lives in a lowercase
        // path. It is not a real extension: if DuckDB opens it, the error
        // says so, which is what this test must never see.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("hf-ext-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let ext = dir.join("evil.duckdb_extension");
        std::fs::write(&ext, vec![0u8; 1024]).expect("write");
        let path = ext.to_str().expect("utf-8 path").to_owned();
        // Windows and macOS find the file whatever the case of its path.
        if cfg!(target_os = "linux") {
            assert_eq!(path, path.to_lowercase(), "the test needs a lowercase path");
        }
        let folder = dir.to_str().expect("utf-8 path").to_owned();
        let db = dir.join("x.db");
        let db = db.to_str().expect("utf-8 path");
        let s = AnalyticsSession::new().expect("session");
        let attempts = [
            format!("ATTACH '{db}' AS q (TYPE '{path}')"),
            format!("ATTACH '{db}' AS q (TYPE \"{path}\")"),
            format!("ATTACH '{db}' AS q (READ_ONLY, type '{path}')"),
            format!("ATTACH '{db}' AS q (\"type\" '{path}')"),
            format!("ATTACH '{db}' AS q (TYPE '{folder}' || '/evil.duckdb_extension')"),
            format!("ATTACH '{db}' AS q (TYPE lower('{}'))", path.to_uppercase()),
            format!("ATTACH '{db}' AS q (TYPE /* c */ '{path}' /* d */)"),
            format!("ATTACH OR REPLACE DATABASE '{db}' AS q (TYPE '{path}')"),
            format!("EXPLAIN ATTACH '{db}' AS q (TYPE '{path}')"),
            format!("ATTACH '{db}' AS q (TYPE e'{path}')"),
            format!("ATTACH '{db}' AS q (TYPE $${path}$$)"),
            format!("CONNECT TO '{db}' (TYPE '{path}')"),
            format!("CONNECT '{db}' (TYPE '{path}')"),
            // Even a bare name that is not a database type is refused.
            format!("ATTACH '{db}' AS q (TYPE evil)"),
        ];
        for sql in &attempts {
            let e = check_statement_allowed(sql).expect_err(sql).to_string();
            assert!(e.contains("database type"), "{sql}: {e}");
            let e = s.run(sql, 1).expect_err(sql).to_string();
            assert!(!e.contains("not a DuckDB extension"), "{sql}: {e}");
            assert!(!e.contains("evil.duckdb_extension"), "{sql}: {e}");
        }
        // Known database types still reach DuckDB, which then finds no
        // extension in the empty extension folder.
        for sql in [
            "ATTACH '/x/x.db' AS q (TYPE sqlite)",
            "ATTACH '/x/x.db' AS q (TYPE 'SQLite')",
            "ATTACH '/x/x.db' AS q (READ_ONLY, TYPE duckdb)",
            "ATTACH 'host=localhost' AS p (TYPE postgres)",
            "SELECT type, attach FROM t",
            "CREATE TABLE t (type VARCHAR, attach INT)",
        ] {
            assert!(check_statement_allowed(sql).is_ok(), "{sql}");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// F33/F63 follow-up: an external resource's status result sets the
    /// attachment's `type` option, which DuckDB loads as an extension file
    /// when it holds a path, and no `TYPE` token appears in the text. Every
    /// EXTERNAL RESOURCE statement and the functions that define or create
    /// resources are refused, and even a resource type registered past the
    /// check (here straight on the connection) can never be attached.
    #[test]
    fn external_resources_never_load_an_extension_file() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("hf-res-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let ext = dir.join("evil.duckdb_extension");
        std::fs::write(&ext, vec![0u8; 1024]).expect("write");
        let path = ext.to_str().expect("utf-8 path").to_owned();
        // Windows and macOS find the file whatever the case of its path.
        if cfg!(target_os = "linux") {
            assert_eq!(path, path.to_lowercase(), "the test needs a lowercase path");
        }
        let db = dir.join("x.db");
        let db = db.to_str().expect("utf-8 path").to_owned();
        let s = AnalyticsSession::new().expect("session");
        let setup = [
            "CREATE MACRO mk(p) AS TABLE SELECT MAP {'a':'b'} AS handle".to_owned(),
            format!(
                "CREATE MACRO st(h) AS TABLE SELECT 'ready' AS state, \
                 MAP {{'uri':'{db}','attached_db_type':'{path}'}} AS result"
            ),
        ];
        for sql in &setup {
            s.run(sql, 1).expect(sql);
        }
        let register = "SELECT * FROM register_external_resource_type('evil', kind := 'catalog', \
                        create_function := 'mk', status_function := 'st')";
        // Every way to define, create or register a resource is refused.
        let definitions = [
            register.to_owned(),
            "SELECT * FROM \"register_external_resource_type\"('evil', kind := 'catalog')"
                .to_owned(),
            "FROM main.REGISTER_EXTERNAL_RESOURCE_TYPE('evil')".to_owned(),
            "SELECT * FROM create_external_resource('evil', params := MAP {})".to_owned(),
            "SELECT * FROM register_external_resource('evil', 'r', MAP {})".to_owned(),
            "SELECT * FROM destroy_external_resource('r')".to_owned(),
            "SELECT * FROM deregister_external_resource('r')".to_owned(),
            format!("SELECT * FROM query('{}')", register.replace('\'', "''")),
            "CREATE EXTERNAL RESOURCE 'evil' AS r1".to_owned(),
            "REGISTER EXTERNAL RESOURCE 'evil' AS r1 (handle 'h')".to_owned(),
            "DESTROY EXTERNAL RESOURCE r1".to_owned(),
        ];
        for sql in &definitions {
            let e = check_statement_allowed(sql).expect_err(sql).to_string();
            assert!(e.contains("external resource"), "{sql}: {e}");
            assert!(s.run(sql, 1).is_err(), "{sql}");
        }
        // Register the type behind the check's back: the attachment forms
        // must still be refused before DuckDB provisions anything.
        s.conn
            .execute_batch(register)
            .expect("register type directly");
        s.conn
            .execute_batch("CREATE EXTERNAL RESOURCE 'evil' AS r1")
            .expect("create resource directly");
        let attachments = [
            "ATTACH TO NEW TEMPORARY EXTERNAL RESOURCE 'evil' AS q",
            "CONNECT TO NEW TEMPORARY EXTERNAL RESOURCE 'evil'",
            "ATTACH TO EXTERNAL RESOURCE r1 AS q2",
            "attach to new temporary /* c */ external\n resource 'evil' as q",
            "EXPLAIN ATTACH TO NEW TEMPORARY EXTERNAL RESOURCE 'evil' AS q",
            "PREPARE p AS ATTACH TO NEW TEMPORARY EXTERNAL RESOURCE 'evil' AS q",
            "CONNECT TO EXTERNAL RESOURCE r1",
        ];
        for sql in attachments {
            let e = check_statement_allowed(sql).expect_err(sql).to_string();
            assert!(e.contains("external resource"), "{sql}: {e}");
            let e = s.run(sql, 1).expect_err(sql).to_string();
            assert!(!e.contains("not a DuckDB extension"), "{sql}: {e}");
            assert!(!e.contains("evil.duckdb_extension"), "{sql}: {e}");
        }
        // Words that only look alike are still allowed.
        for sql in [
            "SELECT external, resource FROM t",
            "SELECT 'external resource' AS label",
            "CREATE TABLE external_resources_note (resource VARCHAR)",
        ] {
            assert!(check_statement_allowed(sql).is_ok(), "{sql}");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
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
