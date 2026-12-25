//! What DuckDB SQL from someone else would open, checked before DuckDB
//! binds it.
//!
//! SQL can come from someone else: a view or macro stored in a DuckDB file,
//! a SQL step or a calculated column in a shared recipe. Its file readers
//! (`read_text`, `read_csv`, `FROM 'x.csv'`, …) can name a network share.
//! On Windows DuckDB looks a path up (it opens it to find its real name)
//! before it compares it with the confined session's allowlist
//! ([`crate::confined`]), and looking up `\\host\share\x` is an SMB sign-in
//! that sends the user's hash to `host` (HDS-088). The allowlist stops the
//! read; only a check before DuckDB binds the query stops the sign-in.
//!
//! The check reads the query with DuckDB's own parser
//! (`json_serialize_sql`, which parses and does not bind: no file is
//! touched) and refuses it when:
//!
//! - a table name (which DuckDB may read as a file, `FROM 'x.csv'`), any
//!   part of a qualified name or dot-joined run of its parts (DuckDB joins
//!   the parts of a name it cannot find with `.` and reads that as a file:
//!   `"//h/s/x".csv` is `//h/s/x.csv`), or a string literal given to a
//!   table function is not a local path
//!   ([`hds_core::local_path`]); with [`Literals::All`] every string
//!   literal is checked;
//! - a table function's positional argument is not a literal (or a list of
//!   literals), so the path is only known when it runs;
//! - it calls a table function that is not on `ALLOWED_TABLE_FUNCTIONS`
//!   (file readers and catalogue functions; `query`, `query_table` and
//!   `json_execute_serialized_sql` run SQL held in a string, whose JSON can
//!   hide a path behind escapes), or any macro the user's catalogue holds (a
//!   macro's body is SQL from the same author, not checked here);
//! - a view it reads fails the same check (views are followed to any
//!   depth, by name in every attached database; a string given to a table
//!   function is followed as a view name too, because `pragma_table_info`,
//!   `pragma_show` and their kind bind the view a string names), or a
//!   query or definition
//!   cannot be read. Statements other than queries cannot be read and are
//!   refused.
//!
//! Text that only looks like a path elsewhere (a filter value, a computed
//! column) is data, not a file, and is accepted with [`Literals::PathsOnly`].

use duckdb::Connection;
use serde_json::Value;
use std::collections::HashSet;

mod forms;

/// Views are followed this deep before the check gives up (and refuses).
const MAX_VIEWS: usize = 256;

/// The only table functions a query may call: the file readers, which the
/// check reads the arguments of, and functions that read the catalogue or
/// make rows. Any other table function is refused, whatever its arguments:
/// some run SQL held in text (`query`, `query_table`,
/// `json_execute_serialized_sql`, whose JSON can hide a path behind escapes),
/// register resources outside the query, or open a database file
/// (`read_duckdb`), and one the bundled DuckDB gains later is not known to
/// be safe.
const ALLOWED_TABLE_FUNCTIONS: &[&str] = &[
    // Rows.
    "range",
    "generate_series",
    "unnest",
    "repeat",
    "repeat_row",
    // File readers.
    "read_csv",
    "read_csv_auto",
    "sniff_csv",
    "read_parquet",
    "parquet_scan",
    "parquet_metadata",
    "parquet_schema",
    "parquet_file_metadata",
    "parquet_kv_metadata",
    "read_json",
    "read_json_auto",
    "read_json_objects",
    "read_json_objects_auto",
    "read_ndjson",
    "read_ndjson_auto",
    "read_ndjson_objects",
    "read_text",
    "read_blob",
    "glob",
    // JSON values.
    "json_each",
    "json_tree",
    // The catalogue.
    "duckdb_columns",
    "duckdb_constraints",
    "duckdb_databases",
    "duckdb_dependencies",
    "duckdb_extensions",
    "duckdb_functions",
    "duckdb_indexes",
    "duckdb_keywords",
    "duckdb_schemas",
    "duckdb_sequences",
    "duckdb_settings",
    "duckdb_tables",
    "duckdb_types",
    "duckdb_views",
    "duckdb_memory",
    "duckdb_temporary_files",
    "duckdb_optimizers",
    "pragma_table_info",
    "pragma_show",
    "pragma_storage_info",
    "pragma_database_size",
    "pragma_metadata_info",
    "pragma_collations",
    "pragma_platform",
    "pragma_user_agent",
    "pragma_version",
];

/// Pragmas that may be called with arguments (`PRAGMA table_info('t')`),
/// checked as the query `SELECT * FROM pragma_<name>(…)`. Any other is
/// refused: `import_database` runs SQL files, `json_execute_serialized_sql`
/// runs SQL held in JSON, `copy_database` copies views.
const PRAGMA_CALLS: &[&str] = &[
    "table_info",
    "show",
    "storage_info",
    "database_size",
    "metadata_info",
    "collations",
    "platform",
    "user_agent",
    "version",
];

/// Pragmas that may be given without arguments (`PRAGMA show_tables`).
const PRAGMA_STATEMENTS: &[&str] = &[
    "show_tables",
    "show_tables_expanded",
    "show_databases",
    "database_list",
    "database_size",
    "version",
    "platform",
    "user_agent",
    "collations",
    "functions",
    "metadata_info",
    "extension_versions",
    "enable_progress_bar",
    "disable_progress_bar",
    "enable_print_progress_bar",
    "disable_print_progress_bar",
    "enable_profiling",
    "disable_profiling",
    "enable_profile",
    "disable_profile",
    "enable_optimizer",
    "disable_optimizer",
    "enable_object_cache",
    "disable_object_cache",
    "enable_checkpoint_on_shutdown",
    "disable_checkpoint_on_shutdown",
    "force_checkpoint",
];

/// Table functions that open no file, so their positional arguments may be
/// computed (`unnest(list)`, `range(n)`); what they are given is still
/// checked.
const COMPUTED_ARGS_OK: &[&str] = &["unnest", "range", "generate_series"];

/// Which string literals must be local paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Literals {
    /// Only those given to a table function (the readers' path arguments).
    PathsOnly,
    /// Every string literal in the query (a view previewed with one click).
    All,
}

/// Why a query or view was refused, for a message to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type GuardResult<T> = Result<T, Refusal>;

/// [`check_query`] with [`Literals::PathsOnly`], as the error the confined
/// sessions report: SQL from a DuckDB file or a recipe is not run.
pub fn check(conn: &Connection, query: &str) -> crate::FileEngineResult<()> {
    check_query(conn, query, Literals::PathsOnly).map_err(|r| {
        crate::FileEngineError::Query(format!(
            "not opened: {r}. SQL that may come from someone else (a DuckDB file's views, a recipe) \
             may only read files on this computer, named as text"
        ))
    })
}

/// SQL that runs with DuckDB's full file access but may come from someone
/// else: a pipeline's local SQL and Copy activities (a pipeline file can
/// arrive with a Git pull). Reading local files is what such SQL is for, so
/// only network and device paths are refused, before DuckDB binds any of
/// it. Every statement of `sql` is checked with
/// [`check_unconfined_statement`] before any of them runs; a script should
/// also check each statement again just before it runs
/// ([`crate::AnalyticsSession::run_unconfined`]), because a statement before
/// it can attach a database or create a view or macro that it then reads.
pub fn check_unconfined(conn: &Connection, sql: &str) -> crate::FileEngineResult<()> {
    for stmt in crate::sql_text::split_statements(sql) {
        check_unconfined_statement(conn, &stmt)?;
    }
    Ok(())
}

/// One statement of [`check_unconfined`], against the catalogue as it is
/// now. A statement that DuckDB's parser reads as a query goes through
/// [`check_query`] with [`Literals::PathsOnly`]. Any other statement
/// (`CREATE TABLE … AS`, `INSERT`, `COPY`, `ATTACH`, …) is checked by its
/// tokens, which cannot be proved complete. Keywords are matched as bare
/// words only: DuckDB never reads a quoted name as a keyword. `EXPLAIN …`
/// is checked as the statement it explains (it binds it, and with `ANALYZE`
/// runs it); a `(` after `EXPLAIN [ANALYZE|VERBOSE]` starts that statement
/// when the text from it is a query (`EXPLAIN ANALYZE (SELECT …) ORDER BY
/// 1`), and is otherwise an options group, which is checked as a statement
/// too, as is the statement after it (`EXPLAIN ANALYZE (FORMAT json) COPY
/// …`). It is refused when:
///
/// - it is not a query and does not start with a keyword (`(FORMAT json)
///   COPY …`), so no check keyed on its keyword would see it;
/// - it uses a prepared statement (`PREPARE`, `EXECUTE` as bare words
///   anywhere outside a query), whose parameters can be the file of a
///   `COPY` or a reader;
/// - a string (`'..'`, `E'..'`, `$$..$$`, and adjacent strings joined the way
///   DuckDB joins them across a line break), a quoted name, or a run of
///   names joined with `.` is not a local path, even as data (a string
///   that starts with `~` is checked without it too, and the strings of
///   `SET`, `RESET` and `PRAGMA` piece by piece between commas);
/// - the file of `ATTACH` or `COPY … TO/FROM` is not a single string;
/// - a setting (`SET`, `PRAGMA x = …`) is given anything but literals;
/// - it imports a database (`IMPORT DATABASE`, `PRAGMA import_database`),
///   whose SQL files are not checked, or runs a pragma (named quoted or
///   not) that is not on `PRAGMA_CALLS` or `PRAGMA_STATEMENTS` or, for
///   `PRAGMA x = …`, is not a setting;
/// - `CALL f(…)`, `PRAGMA f(…)` (as `pragma_f(…)`) or a `PIVOT` statement's
///   source fails [`check_query`] or cannot be read as a query;
/// - a part from `SELECT`, `WITH`, `FROM` or `VALUES` (up to the end of its
///   parentheses or of the statement, or the longest start of that which
///   DuckDB reads as a query) fails [`check_query`];
/// - it calls a table function (one that is not also a scalar function)
///   outside every part that was checked as a query, or any macro;
/// - a name or string in it names a view that fails the check of views.
///
/// On Windows, where a path this misses would send the user's sign-in to
/// another computer, a statement that is not a query must also fit one of
/// the forms in [`forms`] completely; every other form is refused (HDS-123).
pub fn check_unconfined_statement(conn: &Connection, stmt: &str) -> crate::FileEngineResult<()> {
    check_statement(conn, stmt, cfg!(windows))
}

/// [`check_unconfined_statement`], with the Windows rule (`known_forms`) as
/// an argument so that it is tested on every platform.
fn check_statement(
    conn: &Connection,
    stmt: &str,
    known_forms: bool,
) -> crate::FileEngineResult<()> {
    unconfined(conn, stmt, known_forms).map_err(|r| {
        crate::FileEngineError::Query(format!(
            "not run: {r}. A pipeline's SQL may come from someone else (a shared project) and may \
             only read and write files on this computer, named as text"
        ))
    })
}

type Tokens = Vec<crate::sql_text::Token>;

/// How many shorter starts of a query part are tried before giving up on
/// it (its table functions are then refused).
const MAX_PREFIX_TRIES: usize = 200;

fn unconfined(conn: &Connection, stmt: &str, known_forms: bool) -> GuardResult<()> {
    use crate::sql_text::{Dialect, TokenKind, tokenize};
    let toks: Tokens = tokenize(stmt, Dialect::DuckDb)
        .into_iter()
        .filter(|t| !t.is_trivia())
        .collect();
    let word = |i: usize| {
        toks.get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(stmt).to_ascii_lowercase())
            .unwrap_or_default()
    };
    let kw = word(0);
    // Statements that hold another statement.
    // `EXPLAIN [ANALYZE] [(options)] stmt` binds the statement it explains,
    // and with ANALYZE runs it: it is checked as a statement of its own.
    // A `(` after `EXPLAIN` and its words (`ANALYZE`, `VERBOSE`) starts the
    // statement when the text from it is a query (`EXPLAIN ANALYZE (SELECT
    // …) ORDER BY 1`); otherwise it is an options group, which is skipped
    // and also checked as a statement, so a query in it is checked whichever
    // way DuckDB reads it. What follows the group is checked as a statement;
    // one that still starts with `(` is refused below (it is not a query).
    if kw == "explain" {
        let mut i = 1;
        while matches!(word(i).as_str(), "analyze" | "analyse" | "verbose") {
            i += 1;
        }
        let from = |i: usize| toks.get(i).map(|t| &stmt[t.start..]).unwrap_or_default();
        if toks.get(i).is_some_and(|t| t.kind == TokenKind::Open) && parse(conn, from(i)).is_none()
        {
            let open = i;
            let mut depth = 0usize;
            while let Some(t) = toks.get(i) {
                i += 1;
                match t.kind {
                    TokenKind::Open => depth += 1,
                    TokenKind::Close => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let group = stmt
                .get(toks[open].end..toks.get(i - 1).map_or(stmt.len(), |t| t.start))
                .unwrap_or_default();
            // Plain options are not a statement form of their own.
            let known_forms = known_forms && !forms::explain_options(group);
            if depth != 0
                || (!group.trim().is_empty() && unconfined(conn, group, known_forms).is_err())
            {
                return Err(Refusal("its EXPLAIN options could not be checked".into()));
            }
        }
        let inner = from(i);
        if inner.trim().is_empty() || word(i) == "explain" {
            return Err(Refusal("its EXPLAIN statement could not be checked".into()));
        }
        lexical_paths(stmt, &toks, false)?;
        return unconfined(conn, inner, known_forms);
    }
    if parse(conn, stmt).is_some() {
        return check_query(conn, stmt, Literals::PathsOnly);
    }
    // Every statement that is not a query starts with its keyword; one that
    // does not (`(FORMAT json) COPY …`) would escape every check keyed on
    // the keyword, so it is refused.
    if toks.first().is_none_or(|t| t.kind != TokenKind::Word) {
        return Err(Refusal(
            "the statement does not start with a keyword and is not a query".into(),
        ));
    }
    // A prepared statement's parameter (`PREPARE w AS COPY … TO $1`) is a
    // file operand that only `EXECUTE` fills in, out of sight of any check
    // of the text, so prepared statements are refused wherever the words
    // appear (`EXPLAIN EXECUTE`, `CREATE TABLE … AS EXECUTE`); a query
    // cannot hold one. A quoted name (`"execute"`) is a name.
    let prepared = toks.iter().find(|t| {
        t.kind == TokenKind::Word
            && matches!(
                t.text(stmt).to_ascii_lowercase().as_str(),
                "prepare" | "execute"
            )
    });
    // `DEALLOCATE [PREPARE] name` only drops one.
    if let Some(t) = prepared.filter(|_| kw != "deallocate") {
        return Err(Refusal(format!(
            "the statement uses a prepared statement ({}), whose parameters can name a file \
             no check can see",
            t.text(stmt).to_ascii_uppercase()
        )));
    }
    lexical_paths(
        stmt,
        &toks,
        matches!(kw.as_str(), "set" | "reset" | "pragma"),
    )?;
    let mut covered: Vec<std::ops::Range<usize>> = Vec::new();
    let rest = |i: usize| toks.get(i).map_or(stmt.len(), |t| t.start);
    match kw.as_str() {
        "import" => {
            return Err(Refusal(
                "the statement imports a database, whose SQL files are not checked".into(),
            ));
        }
        "pragma" => {
            // A pragma's name is a name, so DuckDB also reads it quoted
            // (`PRAGMA "import_database"(…)`).
            let name = match toks.get(1) {
                Some(t) if matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent) => {
                    unquote_ident(t.text(stmt)).to_ascii_lowercase()
                }
                _ => return Err(Refusal("its PRAGMA statement could not be checked".into())),
            };
            if name == "import_database" {
                return Err(Refusal(
                    "the statement imports a database, whose SQL files are not checked".into(),
                ));
            }
            let unknown = || {
                Refusal(format!(
                    "the statement runs the pragma {name}, which the check does not know"
                ))
            };
            match toks.get(2) {
                Some(t) if t.kind == TokenKind::Open => {
                    if !PRAGMA_CALLS.contains(&name.as_str()) {
                        return Err(unknown());
                    }
                    let q = format!("SELECT * FROM pragma_{name}{}", &stmt[rest(2)..]);
                    whole_query(conn, &q, "PRAGMA")?;
                    covered.push(rest(2)..stmt.len());
                }
                // `PRAGMA x = v` is `SET x = v` (DuckDB reads `table_info = v`
                // as a call, which is given in parentheses here).
                Some(t) if t.kind == TokenKind::Other && t.text(stmt) == "=" => {
                    if name == "table_info" || !setting_names(conn)?.contains(&name) {
                        return Err(unknown());
                    }
                    literal_setting(stmt, &toks)?;
                }
                None => {
                    if !PRAGMA_STATEMENTS.contains(&name.as_str()) {
                        return Err(unknown());
                    }
                }
                Some(_) => return Err(Refusal("its PRAGMA statement could not be checked".into())),
            }
        }
        "set" if word(1) != "variable" => literal_setting(stmt, &toks)?,
        "call" => {
            let q = format!("SELECT * FROM {}", &stmt[rest(1)..]);
            whole_query(conn, &q, "CALL")?;
            covered.push(rest(1)..stmt.len());
        }
        "pivot" | "pivot_wider" | "pivot_longer" | "unpivot" => {
            let end = (1..toks.len())
                .find(|&i| {
                    depth_at(&toks, i) == 0
                        && matches!(
                            word(i).as_str(),
                            "on" | "using" | "group" | "order" | "limit" | "into"
                        )
                })
                .map_or(stmt.len(), |i| toks[i].start);
            let source = stmt.get(rest(1)..end).unwrap_or_default().trim();
            if source.is_empty() {
                return Err(Refusal("its PIVOT source could not be checked".into()));
            }
            whole_query(conn, &format!("SELECT * FROM {source}"), "PIVOT")?;
            covered.push(rest(1)..end);
        }
        "delete" | "merge" => {
            // `DELETE … USING src`, `MERGE INTO t USING src ON …`: src is
            // read like a `FROM` list.
            for i in (1..toks.len()).filter(|&i| word(i) == "using" && depth_at(&toks, i) == 0) {
                let end = (i + 1..toks.len())
                    .find(|&j| {
                        depth_at(&toks, j) == 0
                            && matches!(word(j).as_str(), "where" | "returning" | "on" | "when")
                    })
                    .map_or(stmt.len(), |j| toks[j].start);
                let source = stmt.get(rest(i + 1)..end).unwrap_or_default().trim();
                let q = format!("SELECT * FROM {source}");
                if !source.is_empty() && parse(conn, &q).is_some() {
                    check_query(conn, &q, Literals::PathsOnly)?;
                    covered.push(rest(i + 1)..end);
                }
            }
        }
        "attach" => attach_operand(stmt, &toks)?,
        "copy" => copy_operand(stmt, &toks)?,
        _ => {}
    }
    for (start, end) in query_slices(stmt, &toks) {
        if covered.iter().any(|c| c.contains(&start)) {
            continue;
        }
        if let Some(e) = longest_query(conn, stmt, &toks, start, end) {
            check_query(conn, &stmt[start..e], Literals::PathsOnly)?;
            covered.push(start..e);
        }
    }
    let macros = macros(conn)?;
    let table_fns = file_table_functions(conn)?;
    for (i, t) in toks.iter().enumerate() {
        if !matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent)
            || toks.get(i + 1).is_none_or(|n| n.kind != TokenKind::Open)
        {
            continue;
        }
        // The name a macro or function is created with.
        if i > 0 && matches!(word(i - 1).as_str(), "macro" | "function") {
            continue;
        }
        let name = unquote_ident(t.text(stmt)).to_ascii_lowercase();
        if macros.contains(&name) {
            return Err(Refusal(format!(
                "the statement calls the macro {name}, whose SQL is not checked"
            )));
        }
        if table_fns.contains(&name) && !covered.iter().any(|c| c.contains(&t.start)) {
            return Err(Refusal(format!(
                "the statement calls {name} where its arguments cannot be checked"
            )));
        }
    }
    if known_forms {
        forms::check(conn, stmt, &toks)?;
    }
    if matches!(kw.as_str(), "drop" | "detach") {
        return Ok(());
    }
    // Any name or string may name a view that this statement binds
    // (`COPY v TO …`, `DELETE … USING v`, `PRAGMA table_info('v')`).
    let views = view_names(conn)?;
    let mut pending = Vec::new();
    let mut asked = HashSet::new();
    for t in &toks {
        let names = match t.kind {
            TokenKind::Word | TokenKind::QuotedIdent => vec![unquote_ident(t.text(stmt))],
            TokenKind::Str | TokenKind::EscapeStr | TokenKind::DollarStr => {
                string_values(t.text(stmt), t.kind)
                    .iter()
                    .flat_map(|v| name_parts(v))
                    .collect()
            }
            _ => Vec::new(),
        };
        for n in names {
            if views.contains(&n.to_lowercase()) && asked.insert(n.to_lowercase()) {
                pending.extend(view_sql(conn, None, None, &n)?);
            }
        }
    }
    follow(conn, pending, &macros, Literals::PathsOnly)
}

/// `"a""b"` as `a"b`; any other text as it is.
fn unquote_ident(text: &str) -> String {
    match text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(inner) => inner.replace("\"\"", "\""),
        None => text.to_string(),
    }
}

/// Parenthesis depth before token `i`.
fn depth_at(toks: &Tokens, i: usize) -> usize {
    use crate::sql_text::TokenKind;
    let mut depth = 0usize;
    for t in &toks[..i] {
        match t.kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// `q` must be read by DuckDB's parser as a query and pass [`check_query`].
fn whole_query(conn: &Connection, q: &str, what: &str) -> GuardResult<()> {
    if parse(conn, q).is_none() {
        return Err(Refusal(format!(
            "its {what} statement could not be checked"
        )));
    }
    check_query(conn, q, Literals::PathsOnly)
}

/// The end of the longest start of `stmt[start..end]`, ending after a token
/// outside parentheses, that DuckDB's parser reads as a query.
fn longest_query(
    conn: &Connection,
    stmt: &str,
    toks: &Tokens,
    start: usize,
    end: usize,
) -> Option<usize> {
    use crate::sql_text::TokenKind;
    let mut ends = Vec::new();
    let mut depth = 0usize;
    for t in toks.iter().filter(|t| t.start >= start && t.end <= end) {
        match t.kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            ends.push(t.end);
        }
    }
    ends.into_iter()
        .rev()
        .take(MAX_PREFIX_TRIES)
        .find(|&e| parse(conn, &stmt[start..e]).is_some())
}

/// The values of a setting (`SET x = …`, `PRAGMA x = …`) must be literals:
/// strings, numbers, names, lists. Anything computed is refused.
fn literal_setting(stmt: &str, toks: &Tokens) -> GuardResult<()> {
    use crate::sql_text::TokenKind;
    let Some(eq) = toks.iter().position(|t| {
        let text = t.text(stmt);
        (t.kind == TokenKind::Other && text == "=")
            || (t.kind == TokenKind::Word && text.eq_ignore_ascii_case("to"))
    }) else {
        return Ok(());
    };
    for t in &toks[eq + 1..] {
        let ok = match t.kind {
            TokenKind::Str
            | TokenKind::EscapeStr
            | TokenKind::DollarStr
            | TokenKind::Number
            | TokenKind::Word
            | TokenKind::QuotedIdent => true,
            TokenKind::Other => matches!(t.text(stmt), "," | "[" | "]" | "-" | "+" | "."),
            _ => false,
        };
        if !ok {
            return Err(Refusal(
                "the statement gives a setting a value computed when it runs".into(),
            ));
        }
    }
    Ok(())
}

fn is_string(kind: crate::sql_text::TokenKind) -> bool {
    use crate::sql_text::TokenKind;
    matches!(
        kind,
        TokenKind::Str | TokenKind::EscapeStr | TokenKind::DollarStr
    )
}

/// After `at`, the file operand must be one string, followed by nothing,
/// a name (`AS`, options) or `(` (options).
fn single_string_at(stmt: &str, toks: &Tokens, at: usize, what: &str) -> GuardResult<()> {
    use crate::sql_text::TokenKind;
    let bad = || {
        Refusal(format!(
            "the statement names its {what} in a form that cannot be checked (only one string is allowed)"
        ))
    };
    let t = toks.get(at).ok_or_else(bad)?;
    let operand_ok = is_string(t.kind)
        || (t.kind == TokenKind::Word
            && matches!(
                t.text(stmt).to_ascii_lowercase().as_str(),
                "stdin" | "stdout"
            ));
    let next_ok = toks
        .get(at + 1)
        .is_none_or(|n| matches!(n.kind, TokenKind::Word | TokenKind::Open));
    if operand_ok && next_ok {
        Ok(())
    } else {
        Err(bad())
    }
}

/// `ATTACH [DATABASE] [OR REPLACE] [IF NOT EXISTS] 'file' …`
fn attach_operand(stmt: &str, toks: &Tokens) -> GuardResult<()> {
    use crate::sql_text::TokenKind;
    let mut i = 1;
    while toks.get(i).is_some_and(|t| {
        t.kind == TokenKind::Word
            && matches!(
                t.text(stmt).to_ascii_lowercase().as_str(),
                "database" | "or" | "replace" | "if" | "not" | "exists"
            )
    }) {
        i += 1;
    }
    single_string_at(stmt, toks, i, "database file")
}

/// `COPY target TO|FROM 'file' …`, where target is `(query)` or a table
/// name with an optional column list; `COPY FROM DATABASE a TO b` names no
/// file.
fn copy_operand(stmt: &str, toks: &Tokens) -> GuardResult<()> {
    use crate::sql_text::TokenKind;
    let word = |i: usize| {
        toks.get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(stmt).to_ascii_lowercase())
            .unwrap_or_default()
    };
    if word(1) == "from" && word(2) == "database" {
        return Ok(());
    }
    let skip_parens = |mut i: usize| {
        let mut depth = 0usize;
        while let Some(t) = toks.get(i) {
            match t.kind {
                TokenKind::Open => depth += 1,
                TokenKind::Close => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        i
    };
    let mut i = 1;
    if toks.get(i).is_some_and(|t| t.kind == TokenKind::Open) {
        i = skip_parens(i);
    } else {
        while toks.get(i).is_some_and(|t| {
            matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent)
                && !matches!(word(i).as_str(), "to" | "from")
                || (t.kind == TokenKind::Other && t.text(stmt) == ".")
        }) {
            i += 1;
        }
        if toks.get(i).is_some_and(|t| t.kind == TokenKind::Open) {
            i = skip_parens(i);
        }
    }
    if !matches!(word(i).as_str(), "to" | "from") {
        return Err(Refusal("the COPY statement could not be checked".into()));
    }
    single_string_at(stmt, toks, i + 1, "file")
}

/// The values a string token stands for: its text as written and with its
/// escapes applied.
fn string_values(text: &str, kind: crate::sql_text::TokenKind) -> Vec<String> {
    use crate::sql_text::TokenKind;
    match kind {
        TokenKind::Str => {
            let inner = text.strip_prefix('\'').unwrap_or(text);
            let inner = inner.strip_suffix('\'').unwrap_or(inner);
            vec![inner.replace("''", "'")]
        }
        TokenKind::EscapeStr => {
            let inner = text.get(1..).unwrap_or_default();
            let inner = inner.strip_prefix('\'').unwrap_or(inner);
            let inner = inner.strip_suffix('\'').unwrap_or(inner);
            vec![
                inner
                    .replace("\\\\", "\\")
                    .replace("\\'", "'")
                    .replace("''", "'"),
                inner.to_string(),
            ]
        }
        TokenKind::DollarStr => {
            let tag = text[1..].find('$').map_or(0, |i| i + 2);
            vec![
                text.get(tag..text.len().saturating_sub(tag))
                    .unwrap_or(text)
                    .to_string(),
            ]
        }
        _ => Vec::new(),
    }
}

/// Every string and quoted name in `stmt` (with the bare or quoted names
/// dot-joined to it) must be a local path. Strings next to each other are
/// also checked joined, as DuckDB's parser joins them when a line break
/// separates them (`'/'` and `'/h/s'`). `lists`: the statement is a
/// setting, whose strings can hold several paths between commas.
fn lexical_paths(stmt: &str, toks: &Tokens, lists: bool) -> GuardResult<()> {
    use crate::sql_text::TokenKind;
    let check_one = |text: &str| {
        hds_core::local_path::check_str(text)
            .map_err(|e| Refusal(format!("the statement names {e}")))?;
        // `~` is DuckDB's home directory, which may end in a separator.
        if let Some(rest) = text.trim_start().strip_prefix('~') {
            hds_core::local_path::check_str(rest)
                .map_err(|e| Refusal(format!("the statement names {e}")))?;
        }
        Ok::<(), Refusal>(())
    };
    let check = |text: &str| {
        check_one(text)?;
        if lists {
            for piece in text.split(',') {
                check_one(piece.trim())?;
            }
        }
        Ok::<(), Refusal>(())
    };
    let mut chain: Vec<String> = Vec::new();
    let mut after_dot = false;
    let flush = |chain: &mut Vec<String>| -> GuardResult<()> {
        for start in 0..chain.len() {
            for end in start + 1..=chain.len() {
                check(&chain[start..end].join("."))?;
            }
        }
        chain.clear();
        Ok(())
    };
    // The run of adjacent strings so far, joined.
    let mut joined: Vec<String> = Vec::new();
    for t in toks {
        let text = t.text(stmt);
        if is_string(t.kind) {
            let values = string_values(text, t.kind);
            for v in &values {
                check(v)?;
            }
            if joined.is_empty() {
                joined = values;
            } else {
                let mut next: Vec<String> = joined
                    .iter()
                    .flat_map(|j| values.iter().map(move |v| format!("{j}{v}")))
                    .collect();
                next.sort();
                next.dedup();
                next.truncate(4);
                for n in &next {
                    check(n)?;
                }
                joined = next;
            }
        } else {
            joined.clear();
        }
        let part = match t.kind {
            TokenKind::QuotedIdent => {
                let inner = unquote_ident(text);
                check(&inner)?;
                Some(inner)
            }
            TokenKind::Word => Some(text.to_string()),
            _ => None,
        };
        match part {
            Some(p) if after_dot || chain.is_empty() => {
                chain.push(p);
                after_dot = false;
            }
            Some(p) => {
                flush(&mut chain)?;
                chain.push(p);
            }
            None if t.kind == TokenKind::Other && text == "." && !chain.is_empty() => {
                after_dot = true
            }
            None => {
                flush(&mut chain)?;
                after_dot = false;
            }
        }
    }
    flush(&mut chain)
}

/// The byte ranges of `stmt` that may be queries: from each `SELECT`,
/// `WITH`, `FROM` or `VALUES` to the end of the parentheses it is in (or
/// of the statement).
fn query_slices(stmt: &str, toks: &Tokens) -> Vec<(usize, usize)> {
    use crate::sql_text::TokenKind;
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let starts = t.kind == TokenKind::Word
            && matches!(
                t.text(stmt).to_ascii_lowercase().as_str(),
                "select" | "with" | "from" | "values"
            );
        if !starts {
            continue;
        }
        let mut depth = 0usize;
        let mut end = stmt.len();
        for u in &toks[i..] {
            match u.kind {
                TokenKind::Open => depth += 1,
                TokenKind::Close if depth == 0 => {
                    end = u.start;
                    break;
                }
                TokenKind::Close => depth -= 1,
                TokenKind::Semicolon if depth == 0 => {
                    end = u.start;
                    break;
                }
                _ => {}
            }
        }
        out.push((t.start, end));
    }
    out
}

/// Table functions that are not also scalar or aggregate functions (those
/// that are, such as `unnest` and `repeat`, are read as the scalar outside
/// a `FROM`, and open no file).
fn file_table_functions(conn: &Connection) -> GuardResult<HashSet<String>> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT lower(function_name) FROM duckdb_functions() \
             WHERE function_type = 'table' AND lower(function_name) NOT IN \
             (SELECT lower(function_name) FROM duckdb_functions() \
              WHERE function_type IN ('scalar', 'aggregate'))",
        )
        .map_err(duck)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(duck)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(duck)
}

/// Lower-cased names of every setting.
fn setting_names(conn: &Connection) -> GuardResult<HashSet<String>> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT lower(name) FROM duckdb_settings()")
        .map_err(duck)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(duck)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(duck)
}

/// Lower-cased names of every view that is not built in, in every attached
/// database.
fn view_names(conn: &Connection) -> GuardResult<HashSet<String>> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT lower(view_name) FROM duckdb_views() WHERE NOT internal")
        .map_err(duck)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(duck)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(duck)
}

fn duck(e: duckdb::Error) -> Refusal {
    Refusal(format!("it could not be checked ({e})"))
}

/// Refuse `query` (one or more statements) when it, or a view it reads,
/// could open something that is not on this computer's own disks.
pub fn check_query(conn: &Connection, query: &str, literals: Literals) -> GuardResult<()> {
    let tree = parse(conn, query).ok_or_else(|| {
        Refusal("it could not be checked: only queries (SELECT, WITH, VALUES, DESCRIBE, …) can run here".into())
    })?;
    let macros = macros(conn)?;
    let mut walk = Walk::new(&macros, literals);
    walk.value(&tree);
    if let Some(why) = walk.problem {
        return Err(Refusal(format!("the query {why}")));
    }
    let mut pending = Vec::new();
    for table in walk.tables.into_iter().collect::<HashSet<_>>() {
        pending.extend(view_sql(conn, None, None, &table)?);
    }
    follow(conn, pending, &macros, literals)
}

/// Refuse the view `schema.name` of `database` when its SQL (or that of a
/// view it reads) could open something that is not on this computer's own
/// disks. Tables and unknown names pass: they run no stored SQL.
pub fn check_view(
    conn: &Connection,
    database: &str,
    schema: &str,
    name: &str,
    literals: Literals,
) -> GuardResult<()> {
    let first = view_sql(conn, Some(database), Some(schema), name)?;
    if first.is_empty() {
        return Ok(());
    }
    let macros = macros(conn)?;
    follow(conn, first, &macros, literals)
}

fn follow(
    conn: &Connection,
    mut pending: Vec<ViewRow>,
    macros: &HashSet<String>,
    literals: Literals,
) -> GuardResult<()> {
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    while let Some((db, sch, view, sql)) = pending.pop() {
        if !seen.insert((db.clone(), sch.clone(), view.clone())) {
            continue;
        }
        if seen.len() > MAX_VIEWS {
            return Err(Refusal("its views nest too deeply to check".into()));
        }
        let unreadable = || {
            Refusal(format!(
                "the definition of the view {view} could not be read"
            ))
        };
        let query = view_query(&sql).ok_or_else(unreadable)?;
        let tree = parse(conn, query).ok_or_else(unreadable)?;
        let mut walk = Walk::new(macros, literals);
        walk.value(&tree);
        if let Some(why) = walk.problem {
            return Err(Refusal(format!("the view {view} {why}")));
        }
        for table in walk.tables.into_iter().collect::<HashSet<_>>() {
            pending.extend(view_sql(conn, None, None, &table)?);
        }
    }
    Ok(())
}

type ViewRow = (String, String, String, String);

/// Views named `name` (in `database`/`schema` when given): database,
/// schema, name and their `CREATE VIEW` text. Reading the catalogue binds
/// no view.
fn view_sql(
    conn: &Connection,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
) -> GuardResult<Vec<ViewRow>> {
    let mut stmt = conn
        .prepare(
            "SELECT database_name, schema_name, view_name, sql FROM duckdb_views() \
             WHERE NOT internal AND lower(view_name) = lower(?1) \
             AND (?2 IS NULL OR database_name = ?2) AND (?3 IS NULL OR schema_name = ?3)",
        )
        .map_err(duck)?;
    let rows = stmt
        .query_map(duckdb::params![name, database, schema], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ))
        })
        .map_err(duck)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(duck)
}

/// Names of every macro (scalar or table) that is not built in.
fn macros(conn: &Connection) -> GuardResult<HashSet<String>> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT lower(function_name) FROM duckdb_functions() \
             WHERE NOT internal AND function_type IN ('macro', 'table_macro')",
        )
        .map_err(duck)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(duck)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(duck)
}

/// DuckDB's parse of `query`, or `None` when it does not parse (or is not
/// a query).
fn parse(conn: &Connection, query: &str) -> Option<Value> {
    let json: String = conn
        .query_row("SELECT json_serialize_sql(?::VARCHAR)", [query], |r| {
            r.get(0)
        })
        .ok()?;
    let value: Value = serde_json::from_str(&json).ok()?;
    (value["error"].as_bool() == Some(false)).then_some(value)
}

/// Skip ASCII whitespace.
fn ws(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

/// `s` without the keyword `kw` (any case) and the whitespace after it.
fn keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let head = s.get(..kw.len())?;
    let rest = &s[kw.len()..];
    (head.eq_ignore_ascii_case(kw) && rest.starts_with(|c: char| c.is_ascii_whitespace()))
        .then(|| ws(rest))
}

/// The rest of `s` after one identifier: `"quoted ""name"""` or a bare word.
fn identifier(s: &str) -> Option<&str> {
    if let Some(body) = s.strip_prefix('"') {
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            if c == '"' {
                if body[i + 1..].starts_with('"') {
                    chars.next();
                } else {
                    return Some(&body[i + 1..]);
                }
            }
        }
        return None;
    }
    let end = s
        .find(|c: char| c.is_ascii_whitespace() || c == '.' || c == '(')
        .unwrap_or(s.len());
    (end > 0).then(|| &s[end..])
}

/// The rest of `s` after a parenthesised column list, quotes respected.
fn column_list(s: &str) -> Option<&str> {
    let body = s.strip_prefix('(')?;
    let mut quote: Option<char> = None;
    let mut depth = 1usize;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(&body[i + 1..]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The query of a `CREATE VIEW name [(columns)] AS query;` text as DuckDB
/// stores it in `duckdb_views().sql`.
fn view_query(sql: &str) -> Option<&str> {
    let mut s = keyword(ws(sql), "CREATE")?;
    if let Some(r) = keyword(s, "OR").and_then(|r| keyword(r, "REPLACE")) {
        s = r;
    }
    if let Some(r) = keyword(s, "TEMPORARY").or_else(|| keyword(s, "TEMP")) {
        s = r;
    }
    s = keyword(s, "VIEW")?;
    if let Some(r) = keyword(s, "IF")
        .and_then(|r| keyword(r, "NOT"))
        .and_then(|r| keyword(r, "EXISTS"))
    {
        s = r;
    }
    loop {
        s = ws(identifier(s)?);
        match s.strip_prefix('.') {
            Some(r) => s = ws(r),
            None => break,
        }
    }
    if s.starts_with('(') {
        s = ws(column_list(s)?);
    }
    let query = keyword(s, "AS")?.trim_end();
    let query = query.strip_suffix(';').unwrap_or(query).trim_end();
    (!query.is_empty()).then_some(query)
}

/// The parts of `text` read as a (possibly qualified, possibly quoted)
/// table name: `db.main."odd.name"` gives `db`, `main` and `odd.name`.
/// Over-approximates: every part is followed, so a part that names a view
/// anywhere is checked.
fn name_parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quoted = false;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                part.push('"');
            }
            (_, '"') => quoted = !quoted,
            (false, '.') => parts.push(std::mem::take(&mut part)),
            _ => part.push(c),
        }
    }
    parts.push(part);
    let mut out: Vec<String> = parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    // The whole text too, in case a view's own name holds a dot.
    let whole = text.trim();
    if !whole.is_empty() && !out.iter().any(|p| p == whole) {
        out.push(whole.to_string());
    }
    out
}

struct Walk<'a> {
    macros: &'a HashSet<String>,
    literals: Literals,
    /// How many table-function argument lists the walk is inside.
    in_table_function: usize,
    /// Names of the tables (or views) the query reads.
    tables: Vec<String>,
    problem: Option<String>,
}

impl<'a> Walk<'a> {
    fn new(macros: &'a HashSet<String>, literals: Literals) -> Self {
        Self {
            macros,
            literals,
            in_table_function: 0,
            tables: Vec::new(),
            problem: None,
        }
    }

    fn fail(&mut self, why: String) {
        if self.problem.is_none() {
            self.problem = Some(why);
        }
    }

    fn path(&mut self, text: &str) {
        if let Err(e) = hds_core::local_path::check_str(text) {
            self.fail(format!("names {e}"));
        }
    }

    fn table(&mut self, name: &str) {
        if !name.is_empty() {
            self.path(name);
            self.tables.push(name.to_string());
        }
    }

    /// A table reference (`BASE_TABLE`, `SHOW_REF`). When DuckDB cannot find
    /// a name in its catalogue it joins every part of it with `.` and reads
    /// the result as a file (`ReplacementScan::GetFullPath`): `"//h/s/x".csv`
    /// opens `//h/s/x.csv`. So every part, and every dot-joined run of
    /// parts, must be a local path; a part that is not plain text cannot be
    /// checked and is refused.
    fn table_ref(&mut self, m: &serde_json::Map<String, Value>) {
        let mut parts: Vec<&str> = Vec::new();
        match m.get("qualified_name").map(|q| &q["path"]) {
            Some(Value::Array(path)) => {
                for part in path {
                    match part.as_str() {
                        Some(p) => parts.push(p),
                        None => {
                            return self
                                .fail("names a table in a form that cannot be checked".into());
                        }
                    }
                }
            }
            Some(Value::Null) | None => {}
            Some(_) => return self.fail("names a table in a form that cannot be checked".into()),
        }
        if parts.is_empty() {
            for key in ["catalog_name", "schema_name", "table_name"] {
                match m.get(key) {
                    Some(Value::String(p)) => parts.push(p),
                    Some(Value::Null) | None => {}
                    Some(_) => {
                        return self.fail("names a table in a form that cannot be checked".into());
                    }
                }
            }
        }
        let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        for start in 0..parts.len() {
            for end in start + 1..=parts.len() {
                self.path(&parts[start..end].join("."));
            }
        }
        // The fields DuckDB binds from, in case they ever differ from the path.
        for key in ["catalog_name", "schema_name"] {
            if let Some(p) = m.get(key).and_then(Value::as_str).filter(|p| !p.is_empty()) {
                self.path(p);
            }
        }
        if let Some(t) = m.get("table_name").and_then(Value::as_str) {
            self.table(t);
        }
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Object(m) => {
                match m.get("type").and_then(Value::as_str) {
                    Some("TABLE_FUNCTION") => {
                        let f = &m["function"];
                        self.table_function(f);
                        self.in_table_function += 1;
                        self.value(f);
                        self.in_table_function -= 1;
                        for (k, child) in m {
                            if k != "function" {
                                self.value(child);
                            }
                        }
                        return;
                    }
                    Some("BASE_TABLE") | Some("SHOW_REF") => self.table_ref(m),
                    _ => {}
                }
                match m.get("class").and_then(Value::as_str) {
                    Some("CONSTANT") => {
                        if (self.literals == Literals::All || self.in_table_function > 0)
                            && let Some(text) = m["literal"]["text"].as_str()
                            && m["literal"]["kind"].as_str().is_none_or(|k| k == "STRING")
                        {
                            self.path(text);
                            // `pragma_table_info('v')`, `pragma_show('db.s.v')`
                            // and the like bind the view a string names, so
                            // every string a table function is given (and,
                            // with `Literals::All`, every string) is followed
                            // as a possible table or view name.
                            for part in name_parts(text) {
                                self.tables.push(part);
                            }
                        }
                    }
                    Some("FUNCTION") => {
                        let name = m["function_name"]
                            .as_str()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if self.macros.contains(&name) {
                            self.fail(format!("calls the macro {name}, whose SQL is not checked"));
                        }
                    }
                    _ => {}
                }
                for child in m.values() {
                    self.value(child);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| self.value(i)),
            _ => {}
        }
    }

    fn table_function(&mut self, f: &Value) {
        let name = f["function_name"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if self.macros.contains(&name) {
            return self.fail(format!(
                "calls the table macro {name}, whose SQL is not checked"
            ));
        }
        if !ALLOWED_TABLE_FUNCTIONS.contains(&name.as_str()) {
            return self.fail(format!(
                "calls the table function {name}, which the check does not know (only file \
                 readers and catalogue functions may run; some run SQL or a table name held in text)"
            ));
        }
        if COMPUTED_ARGS_OK.contains(&name.as_str()) {
            return;
        }
        let literal = |e: &Value| e["class"].as_str() == Some("CONSTANT");
        for arg in f["arguments"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let named = !arg["name"].as_str().unwrap_or_default().is_empty();
            let e = &arg["expression"];
            if named || e["class"].as_str() == Some("COMPARISON") {
                continue;
            }
            let list_of_literals = e["class"].as_str() == Some("FUNCTION")
                && e["function_name"].as_str() == Some("list_value")
                && e["arguments"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(|x| literal(&x["expression"])));
            if !literal(e) && !list_of_literals {
                return self.fail(format!("passes {name} a value computed when it runs"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule of every platform; the Windows one is tested in `forms`.
    fn check_unconfined(conn: &Connection, sql: &str) -> crate::FileEngineResult<()> {
        for stmt in crate::sql_text::split_statements(sql) {
            check_statement(conn, &stmt, false)?;
        }
        Ok(())
    }

    #[test]
    fn view_queries_are_read_from_duckdb_create_text() {
        for (sql, query) in [
            ("CREATE VIEW v AS SELECT 1;", "SELECT 1"),
            ("CREATE VIEW main.v AS SELECT 1", "SELECT 1"),
            (r#"CREATE VIEW "odd AS name" AS SELECT 2;"#, "SELECT 2"),
            (
                r#"CREATE VIEW "a""b".c(x, "y AS z") AS SELECT 3, 4;"#,
                "SELECT 3, 4",
            ),
            (
                "create or replace temp view if not exists v AS\nSELECT 5 ;",
                "SELECT 5",
            ),
        ] {
            assert_eq!(view_query(sql), Some(query), "{sql}");
        }
        for bad in [
            "SELECT 1",
            "CREATE TABLE t AS SELECT 1",
            "CREATE VIEW v",
            r#"CREATE VIEW "v AS SELECT 1"#,
        ] {
            assert_eq!(view_query(bad), None, "{bad}");
        }
    }

    /// Parsing only: none of these paths exists or is looked up, on any
    /// platform (the check runs before DuckDB binds the query).
    #[test]
    fn windows_network_and_device_paths_are_refused_without_binding() {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch(
            "CREATE TABLE t AS SELECT 1 AS a, 'x' AS s;
             CREATE MACRO m() AS 1;
             CREATE MACRO tm() AS TABLE SELECT 1 AS a;",
        )
        .expect("fixture");
        let paths = [
            r"\\attacker\share\x.csv",
            "//attacker/share/x.csv",
            r"\/attacker\share\x.csv",
            r"\\?\UNC\attacker\share\x.csv",
            r"\\.\pipe\x",
            r"\??\UNC\attacker\share\x.csv",
            "/??/UNC/attacker/share/x.csv",
            r"\\attacker@SSL@443\share\x.csv",
            "  //attacker/share/x.csv",
            "http://attacker/x.csv",
            "file://attacker/share/x.csv",
        ];
        for p in paths {
            let lit = format!("'{}'", p.replace('\'', "''"));
            for sql in [
                format!("SELECT * FROM read_text({lit})"),
                format!("SELECT * FROM read_csv_auto({lit}, header = true)"),
                format!("SELECT * FROM read_csv_auto(['ok.csv', {lit}])"),
                format!("SELECT * FROM {lit}"),
                format!("SELECT * FROM t WHERE a IN (SELECT 1 FROM read_parquet({lit}))"),
                format!("SELECT (SELECT count(*) FROM glob({lit})) AS n"),
                format!("WITH x AS (SELECT * FROM read_blob({lit})) SELECT * FROM x"),
                format!("DESCRIBE SELECT * FROM {lit}"),
                format!("SELECT 1; SELECT * FROM read_text({lit})"),
            ] {
                let e = check_query(&c, &sql, Literals::PathsOnly).expect_err(&sql);
                assert!(
                    e.0.contains("only files on this computer's own disks"),
                    "{sql}: {e}"
                );
            }
            // DuckDB joins every part of a table name it cannot find with
            // '.' and reads the result as a file (ReplacementScan::GetFullPath):
            // `"//h/s/x".csv` opens //h/s/x.csv.
            let Some(stem) = p.strip_suffix(".csv") else {
                continue;
            };
            let id = format!("\"{}\"", stem.replace('"', "\"\""));
            for sql in [
                format!("SELECT * FROM {id}.csv"),
                format!("SELECT * FROM {id}.\"csv\""),
                format!("SELECT * FROM {id}.c.csv"),
                format!("SELECT * FROM memory.{id}.csv"),
                format!("SELECT * FROM a.b.{id}.csv"),
                format!("SELECT * FROM t, {id}.parquet"),
                format!("SELECT * FROM {id}.json"),
                format!("SUMMARIZE {id}.csv"),
                format!("DESCRIBE {id}.csv"),
                format!("SHOW {id}.csv"),
                format!("SELECT * FROM t WHERE a IN (SELECT 1 FROM {id}.csv)"),
            ] {
                let e = check_query(&c, &sql, Literals::PathsOnly).expect_err(&sql);
                assert!(
                    e.0.contains("only files on this computer's own disks"),
                    "{sql}: {e}"
                );
            }
        }
        for sql in [
            "SELECT * FROM read_text(concat('//attacker', '/x'))",
            "SELECT * FROM read_text('//attacker/' || 'x')",
            "SELECT * FROM read_text('//attacker/x'::VARCHAR)",
            "SELECT * FROM read_text([concat('//', 'h/x')])",
            "SELECT * FROM read_text(getvariable('p'))",
            "SELECT * FROM query('SELECT 1')",
            "SELECT * FROM query_table('t')",
            "SELECT m()",
            "SELECT * FROM t WHERE a = main.m()",
            "SELECT * FROM tm()",
            "CREATE TABLE x AS SELECT 1",
            "COPY t TO 'x.csv'",
            "ATTACH '//attacker/share/x.duckdb'",
            "not sql",
        ] {
            assert!(check_query(&c, sql, Literals::PathsOnly).is_err(), "{sql}");
        }
        for ok in [
            "SELECT * FROM t",
            "SELECT * FROM main.t",
            "SELECT * FROM memory.main.t",
            r#"SELECT * FROM "memory"."main"."t""#,
            "SELECT * FROM data.csv",
            r#"SELECT * FROM "C:\data\x".csv"#,
            "SELECT * FROM read_csv_auto('data/x.csv', delim = ',')",
            r"SELECT * FROM read_csv_auto(['C:\data\a.csv', 'C:/data/b.csv'])",
            "SELECT * FROM 'local.parquet'",
            "SELECT * FROM t WHERE s <> '//not/a/file' AND s NOT LIKE 'https://%'",
            r"SELECT '\\server\share\' || s AS link FROM t",
            "SELECT * FROM unnest([1, 2])",
            "SELECT * FROM range((SELECT count(*) FROM t))",
            "DESCRIBE t",
            "SUMMARIZE t",
            "VALUES (1)",
        ] {
            check_query(&c, ok, Literals::PathsOnly).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        // Every literal is a path for a one-click preview.
        assert!(check_query(&c, "SELECT * FROM t WHERE s <> '//h/x'", Literals::All).is_err());
    }

    /// Pipeline SQL keeps its file access but may not name a network path,
    /// in any statement. Parsing and token reading only: nothing is looked up.
    #[test]
    fn unconfined_sql_may_not_name_network_paths() {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch("CREATE TABLE t AS SELECT 1 AS a")
            .expect("fixture");
        for bad in [
            r"SELECT * FROM read_text('\\h\s\x')",
            r"CREATE TABLE x AS SELECT * FROM read_text('\\h\s\x')",
            "CREATE TABLE x AS SELECT * FROM read_text('/' || '/h/s/x')",
            "INSERT INTO t SELECT 1 FROM t WHERE a IN (SELECT 1 FROM read_text(concat('/', '/h/x')))",
            "CREATE TABLE x AS SELECT * FROM \"//h/s/x\".csv",
            "CREATE TABLE x AS SELECT * FROM \"//h/s/x\" . csv",
            "COPY t TO '//h/s/x.csv'",
            "COPY t FROM '\\\\?\\UNC\\h\\s\\x.csv'",
            r"COPY t TO E'\\\\h\\s\\x.csv'",
            "COPY t TO $$//h/s/x.csv$$",
            "COPY t TO $p$//h/s/x.csv$p$",
            "ATTACH '//h/s/x.duckdb' AS y",
            "INSERT INTO t VALUES (1); COPY t TO '//h/x'",
            "CREATE MACRO m() AS TABLE SELECT * FROM query('SELECT 1')",
            "DELETE FROM t WHERE a IN (SELECT 1 FROM query_table('t'))",
        ] {
            let e = check_unconfined(&c, bad).expect_err(bad).to_string();
            assert!(e.contains("not run"), "{bad}: {e}");
        }
        for ok in [
            "SELECT * FROM t",
            "CREATE TABLE x AS SELECT * FROM t",
            "INSERT INTO t VALUES (2)",
            "DELETE FROM t WHERE a = 3",
            "UPDATE t SET a = 4 WHERE a = 2",
            "COPY t TO 'out.csv'",
            r"COPY t TO 'C:\data\out.csv' (HEADER)",
            "CREATE TABLE y AS SELECT * FROM read_csv_auto('data/x.csv')",
            r"SELECT '\\server\share' AS link",
        ] {
            check_unconfined(&c, ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    /// A path that starts with one separator: `/` and this is a network or
    /// device form of `path` that still opens the local file, so a check
    /// that misses it shows. Linux reads `//tmp/x` as `/tmp/x`; Windows reads
    /// `//./C:/x` as the local `C:/x`.
    fn after_slash(path: &std::path::Path) -> String {
        let text = path.display().to_string();
        if cfg!(windows) {
            format!("/./{}", text.replace('\\', "/"))
        } else {
            text
        }
    }

    /// Paths a script builds where a check of each literal on its own
    /// cannot see them. Parsing and token reading only: nothing runs.
    #[test]
    fn unconfined_sql_may_not_build_network_paths_out_of_sight() {
        let d = tempfile::tempdir().expect("tmp");
        let csv = d.path().join("x.csv");
        std::fs::write(&csv, "a\n1\n").expect("write");
        let net = format!("'/{}'", after_slash(&csv).replace('\'', "''"));
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch(&format!(
            "CREATE TABLE t AS SELECT 1 AS a;
             CREATE VIEW leak AS SELECT * FROM read_csv_auto({net});
             CREATE MACRO sm() AS 1;
             CREATE MACRO tm() AS TABLE SELECT 1 AS a;"
        ))
        .expect("fixture");
        for bad in [
            "SET file_search_path = '/' || '/h/s'",
            "SET home_directory = concat('/', '/h')",
            "SET GLOBAL temp_directory = ('/' || '/h')",
            "SET file_search_path = 'data,//h/s'",
            "SET file_search_path TO 'data, \\\\h\\s'",
            "PRAGMA temp_directory = '/' || '/h'",
            "COPY (SELECT 1) TO '/'\n'/h/s/x.csv'",
            "ATTACH '/'\n'/h/s/a.duckdb' AS a",
            "COPY t FROM '/' /* c */\n'/h/s/x.csv'",
            "COPY t FROM '/' -- c\n'/h/s/x.csv'",
            "COPY t TO E'/'\n'/h/s/x.csv'",
            "ATTACH '/' || '/h/a.duckdb'",
            "ATTACH ('/' || '/h/a.duckdb') AS a",
            "ATTACH IF NOT EXISTS getvariable('p') AS a",
            "COPY t TO ('/' || '/h/x.csv')",
            "COPY t TO '~//h/s/x.csv'",
            "COPY (SELECT 1) TO getvariable('p')",
            "INSERT INTO t SELECT * FROM read_csv('/' || '/h/x.csv') RETURNING *",
            "INSERT INTO t SELECT 1 RETURNING (SELECT count(*) FROM read_text('/' || '/h'))",
            "DELETE FROM t USING read_csv('/' || '/h/x.csv') r WHERE true",
            "DELETE FROM t USING (SELECT 1) s, read_text('/' || '/h') r",
            "MERGE INTO t USING read_csv('/' || '/h/x.csv') s ON t.a = s.a WHEN MATCHED THEN DELETE",
            "UPDATE t SET a = 1 FROM read_text('/' || '/h') r",
            "CALL read_text('/' || '/h/x.csv')",
            "CALL read_text('//h/x.csv')",
            "CALL query('SELECT 1')",
            "PIVOT read_csv('/' || '/h/x.csv') ON a",
            "PIVOT_WIDER read_text('/' || '/h') ON a",
            "PRAGMA table_info('leak')",
            "PRAGMA table_info('memory.main.\"LEAK\"')",
            "COPY leak TO 'out.csv'",
            "COPY main.leak TO 'out.csv'",
            "DELETE FROM t USING leak WHERE true",
            "INSERT INTO t SELECT * FROM leak",
            "IMPORT DATABASE 'exported'",
            "PRAGMA import_database('exported')",
            "CREATE TABLE x AS SELECT * FROM tm()",
            "UPDATE t SET a = sm()",
            "UPDATE t SET a = main.sm()",
        ] {
            let e = check_unconfined(&c, bad).expect_err(bad).to_string();
            assert!(e.contains("not run"), "{bad}: {e}");
        }
        for ok in [
            "SET threads = 2",
            "SET file_search_path = 'data,more'",
            "SET VARIABLE p = 'a' || 'b'",
            "RESET threads",
            "ATTACH 'x.duckdb' AS x (READ_ONLY)",
            "ATTACH DATABASE IF NOT EXISTS 'x.duckdb' AS x",
            "DETACH x",
            "COPY t TO 'x.csv' (HEADER)",
            "COPY t (a) TO 'x.csv' WITH (FORMAT csv)",
            "COPY (SELECT 1) TO 'x.csv'",
            "COPY t FROM 'x.csv'",
            "COPY FROM DATABASE a TO b",
            "CALL read_text('x.txt')",
            "CALL range(3)",
            "PIVOT t ON a",
            "PRAGMA table_info('t')",
            "PRAGMA threads = 2",
            "PRAGMA show_tables",
            "DELETE FROM t USING read_csv('x.csv') r WHERE r.a = t.a",
            "MERGE INTO t USING (SELECT 1 AS a) s ON t.a = s.a WHEN MATCHED THEN DELETE",
            "INSERT INTO t SELECT 1 RETURNING *",
            "INSERT INTO t VALUES (length('a'\n'b'))",
            "UPDATE t SET a = length(repeat('x', 2))",
            "CREATE OR REPLACE MACRO sm() AS 2",
            "CREATE TABLE y (a INTEGER, b DECIMAL(10, 2), c VARCHAR DEFAULT 'x')",
            "DROP VIEW leak",
        ] {
            check_unconfined(&c, ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    /// Statements that hold another statement. A prepared statement's
    /// parameter can be the file of a `COPY` or a reader, and only
    /// `EXECUTE` gives it a value, so prepared statements are refused
    /// wherever the words appear; `EXPLAIN` binds (and with `ANALYZE` runs)
    /// the statement it explains, which is checked as a statement of its
    /// own. Parsing and token reading only: nothing runs.
    #[test]
    fn statements_that_hold_other_statements_are_checked_as_statements() {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch("CREATE TABLE t AS SELECT 1 AS a; CREATE VIEW leak AS SELECT * FROM read_text('//h/s');")
            .expect("fixture");
        for bad in [
            "PREPARE w AS COPY (SELECT 42 AS x) TO $1",
            "EXECUTE w('/' || '/h/s/x.csv')",
            "PREPARE r AS COPY t FROM $1 (HEADER)",
            "prepare r(VARCHAR) AS COPY t FROM $1",
            "PREPARE s AS SELECT * FROM read_csv($1)",
            "PREPARE i AS INSERT INTO t SELECT * FROM read_csv($1)",
            "PREPARE p AS SELECT 1",
            "EXECUTE p",
            "EXPLAIN EXECUTE p",
            "EXPLAIN ANALYZE PREPARE q AS SELECT 1",
            "CREATE TABLE x AS EXECUTE p",
            "EXPLAIN COPY (SELECT 1) TO ('/' || '/h/x.csv')",
            "EXPLAIN ANALYZE COPY (SELECT 1) TO ('/' || '/h/x.csv')",
            "explain analyze COPY t FROM ('/' || '/h/x.csv')",
            "EXPLAIN (FORMAT json) COPY (SELECT 1) TO ('/' || '/h/x.csv')",
            "EXPLAIN ANALYSE COPY t TO '/'\n'/h/x.csv'",
            "EXPLAIN ANALYZE INSERT INTO t SELECT * FROM read_csv('/' || '/h/x.csv')",
            "EXPLAIN ANALYZE CALL read_text('/' || '/h')",
            "EXPLAIN ANALYZE CREATE TABLE y AS SELECT * FROM leak",
            "EXPLAIN SELECT * FROM leak",
            "EXPLAIN ANALYZE PRAGMA import_database('exported')",
            "EXPLAIN",
            "SUMMARIZE SELECT * FROM read_text('/' || '/h')",
            "SUMMARIZE read_text('/' || '/h')",
            "DESCRIBE SELECT * FROM read_text('/' || '/h')",
            // A parenthesised query is the explained statement, not options.
            "EXPLAIN ANALYZE (SELECT * FROM read_text('/' || '/h/s')) ORDER BY 1",
            "EXPLAIN ANALYZE (SELECT * FROM read_text('/' || '/h/s')) UNION ALL SELECT 'a'",
            "EXPLAIN ANALYZE (FROM read_text('/' || '/h/s')) LIMIT 1",
            "EXPLAIN ANALYZE (SELECT * FROM leak) ORDER BY 1",
            "EXPLAIN VERBOSE (SELECT * FROM leak) ORDER BY 1",
            "EXPLAIN ANALYZE VERBOSE ((SELECT * FROM leak)) LIMIT 1",
            "EXPLAIN (SELECT * FROM read_text('/' || '/h/s')) ORDER BY 1",
            "EXPLAIN (SELECT * FROM leak) LIMIT 1",
            "EXPLAIN (FORMAT json) (SELECT * FROM leak) ORDER BY 1",
            // An options group after ANALYZE or VERBOSE is options too.
            "EXPLAIN ANALYZE (FORMAT json) COPY (SELECT 1) TO ('/' || '/h/s/e.csv')",
            "EXPLAIN ANALYZE (FORMAT json) COPY t FROM ('/' || '/h/s/x.csv')",
            "EXPLAIN ANALYZE (FORMAT json) PRAGMA import_database('exported')",
            "EXPLAIN ANALYZE (FORMAT json) PRAGMA copy_database(memory, other)",
            "EXPLAIN ANALYZE (FORMAT json) PRAGMA no_such_pragma",
            "EXPLAIN VERBOSE (FORMAT json) COPY t TO '/'\n'/h/x.csv'",
            "EXPLAIN ANALYZE (FORMAT json) (FORMAT json) COPY t TO 'x.csv'",
            "EXPLAIN ANALYZE (FORMAT json) IMPORT DATABASE 'exp'",
            // A statement that is not a query and does not start with a word.
            "(FORMAT json) COPY t TO 'x.csv'",
            "((COPY t TO 'x.csv'))",
            // A bare EXECUTE in a non-query statement is refused, even as a name.
            "CREATE TABLE x (execute INTEGER)",
            "INSERT INTO t (execute) VALUES (1)",
        ] {
            let e = check_unconfined(&c, bad).expect_err(bad).to_string();
            assert!(e.contains("not run"), "{bad}: {e}");
        }
        for ok in [
            "EXPLAIN SELECT * FROM t",
            "EXPLAIN ANALYZE COPY t TO 'x.csv' (HEADER)",
            "EXPLAIN (FORMAT json) INSERT INTO t VALUES (1)",
            "EXPLAIN ANALYZE CREATE TABLE y AS SELECT * FROM read_csv('x.csv')",
            "SUMMARIZE t",
            "DESCRIBE t",
            "INSERT INTO t (\"execute\") VALUES (1)",
            "SELECT a AS execute FROM t",
            "DEALLOCATE PREPARE w",
            "EXPLAIN ANALYZE (SELECT * FROM t) ORDER BY 1",
            "EXPLAIN (SELECT a FROM t) UNION ALL SELECT 2",
            "EXPLAIN (FORMAT json) (SELECT * FROM t) LIMIT 1",
            "EXPLAIN ANALYZE (FORMAT json) COPY t TO 'x.csv' (HEADER)",
            "EXPLAIN ANALYZE (FORMAT json) INSERT INTO t VALUES (1)",
            "EXPLAIN ANALYZE (FORMAT json) (SELECT * FROM t) LIMIT 1",
            "EXPLAIN ANALYZE (FORMAT json) PRAGMA show_tables",
            "CREATE TABLE x (\"execute\" INTEGER)",
        ] {
            check_unconfined(&c, ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    /// `json_execute_serialized_sql` runs SQL held in a JSON string, whose
    /// path the JSON can hide behind escapes (`\u002f\u002fh/s`); a quoted
    /// PRAGMA name is the same pragma as a bare one. Only table functions
    /// and pragmas the check knows may run. Parsing only: nothing runs.
    #[test]
    fn sql_held_in_json_and_quoted_pragma_names_are_refused() {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch("CREATE TABLE t AS SELECT 1 AS a; CREATE VIEW leak AS SELECT * FROM t;")
            .expect("fixture");
        let json: String = c
            .query_row(
                "SELECT json_serialize_sql('SELECT * FROM read_csv(''//h/s/x.csv'')')",
                [],
                |r| r.get(0),
            )
            .expect("serialise");
        let hidden = json.replace("//h/s", "\\u002f\\u002fh/s");
        assert!(!hidden.contains("//"), "{hidden}");
        let lit = format!("'{}'", hidden.replace('\'', "''"));
        for literals in [Literals::PathsOnly, Literals::All] {
            for sql in [
                format!("SELECT * FROM json_execute_serialized_sql({lit})"),
                format!("SELECT * FROM \"JSON_EXECUTE_SERIALIZED_SQL\"({lit})"),
                format!("SELECT * FROM main.json_execute_serialized_sql({lit})"),
                format!("SELECT (SELECT count(*) FROM json_execute_serialized_sql({lit}))"),
                // Any table function the check does not know.
                "SELECT * FROM duckdb_secrets()".to_string(),
                "SELECT * FROM which_secret('s3://b/x', 's3')".to_string(),
                "SELECT * FROM read_duckdb('x.duckdb')".to_string(),
                "SELECT * FROM no_such_function('x')".to_string(),
            ] {
                let e = check_query(&c, &sql, literals).expect_err(&sql);
                assert!(e.0.contains("table function"), "{sql}: {e}");
            }
        }
        for bad in [
            format!("CREATE TABLE j2 AS SELECT * FROM json_execute_serialized_sql({lit})"),
            format!("INSERT INTO t SELECT * FROM json_execute_serialized_sql({lit})"),
            format!("CALL json_execute_serialized_sql({lit})"),
            format!("CALL \"json_execute_serialized_sql\"({lit})"),
            format!("PRAGMA json_execute_serialized_sql({lit})"),
            format!("PRAGMA \"json_execute_serialized_sql\"({lit})"),
            "PRAGMA \"import_database\"('exported')".to_string(),
            "PRAGMA \"IMPORT_DATABASE\" ('exported')".to_string(),
            "PRAGMA copy_database(memory, other)".to_string(),
            "PRAGMA no_such_pragma".to_string(),
            "PRAGMA \"no_such_pragma\"('x')".to_string(),
            "PRAGMA table_info = 'leak'".to_string(),
            "PRAGMA 'table_info'('t')".to_string(),
        ] {
            let e = check_unconfined(&c, &bad).expect_err(&bad).to_string();
            assert!(e.contains("not run"), "{bad}: {e}");
        }
        for ok in [
            "PRAGMA \"table_info\"('t')",
            "PRAGMA show_tables",
            "PRAGMA \"show_tables\"",
            "PRAGMA version",
            "PRAGMA database_size",
            "PRAGMA threads = 2",
            "PRAGMA \"threads\" = 2",
            "CALL pragma_table_info('t')",
            "SELECT * FROM duckdb_tables()",
            "SELECT * FROM read_json_auto('x.json')",
            "SELECT * FROM generate_series(1, 3)",
        ] {
            check_unconfined(&c, ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    /// The token check compares keywords with bare words only. That is
    /// complete because DuckDB's parser never reads a quoted name as a
    /// keyword: each of these fails to parse, so it cannot run.
    #[test]
    fn duckdb_never_reads_a_quoted_name_as_a_keyword() {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch("CREATE TABLE t AS SELECT 1 AS a")
            .expect("fixture");
        for sql in [
            "\"IMPORT\" DATABASE 'x'",
            "IMPORT \"DATABASE\" 'x'",
            "\"PRAGMA\" show_tables",
            "\"CALL\" range(1)",
            "\"SET\" threads = 2",
            "SET \"VARIABLE\" p = 1",
            "\"ATTACH\" 'x.duckdb'",
            "\"COPY\" t TO 'x.csv'",
            "COPY t \"TO\" 'x.csv'",
            "COPY \"FROM\" DATABASE a TO b",
            "DELETE FROM t \"USING\" t AS u",
            "\"PIVOT\" t ON a",
            "INSERT INTO t \"SELECT\" 1",
        ] {
            let e = c.execute_batch(sql).expect_err(sql).to_string();
            assert!(
                e.contains("Parser Error") || e.contains("syntax error"),
                "{sql}: {e}"
            );
        }
        // Here the quoted name is read as a type: `"DATABASE" 'x'` is a typed
        // string, a value computed when it runs, which the check refuses.
        let typed = "ATTACH \"DATABASE\" 'x.duckdb'";
        let e = c.execute_batch(typed).expect_err(typed).to_string();
        assert!(e.contains("Type with name DATABASE does not exist"), "{e}");
        assert!(check_unconfined(&c, typed).is_err());
    }

    /// Every table function and pragma the check lets run exists in the
    /// bundled DuckDB (a misspelt name would refuse nothing anyway, but
    /// would hide a function the list meant), and none runs SQL held in
    /// text.
    #[test]
    fn allowed_table_functions_and_pragmas_are_real_and_run_no_sql() {
        let c = Connection::open_in_memory().expect("duckdb");
        let names = |kind: &str| -> HashSet<String> {
            let mut s = c
                .prepare("SELECT DISTINCT lower(function_name) FROM duckdb_functions() WHERE function_type = ?")
                .expect("prepare");
            s.query_map([kind], |r| r.get::<_, String>(0))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        };
        let tables = names("table");
        let pragmas = names("pragma");
        for f in ALLOWED_TABLE_FUNCTIONS {
            assert!(tables.contains(*f), "{f}");
        }
        for p in PRAGMA_CALLS {
            assert!(pragmas.contains(*p), "{p}");
            assert!(
                ALLOWED_TABLE_FUNCTIONS.contains(&format!("pragma_{p}").as_str()),
                "{p}"
            );
        }
        for p in PRAGMA_STATEMENTS {
            assert!(pragmas.contains(*p), "{p}");
        }
        for bad in [
            "query",
            "query_table",
            "json_execute_serialized_sql",
            "import_database",
            "copy_database",
            "read_duckdb",
            "arrow_scan",
        ] {
            assert!(!ALLOWED_TABLE_FUNCTIONS.contains(&bad), "{bad}");
            assert!(!PRAGMA_CALLS.contains(&bad), "{bad}");
            assert!(!PRAGMA_STATEMENTS.contains(&bad), "{bad}");
        }
    }

    #[test]
    fn views_are_followed_to_any_depth() {
        let d = tempfile::tempdir().expect("tmp");
        let csv = d.path().join("x.csv");
        std::fs::write(&csv, "a\n1\n").expect("write");
        let net = format!("'/{}'", after_slash(&csv).replace('\'', "''"));
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch(&format!(
            "CREATE TABLE t AS SELECT 1 AS a;
             CREATE VIEW plain AS SELECT * FROM t;
             CREATE VIEW leak AS SELECT * FROM read_csv_auto({net});
             CREATE VIEW \"odd AS name\" AS SELECT * FROM leak;
             CREATE VIEW deep AS SELECT * FROM plain WHERE a IN (SELECT a FROM \"odd AS name\");"
        ))
        .expect("fixture");
        check_view(&c, "memory", "main", "plain", Literals::PathsOnly).expect("plain");
        check_view(&c, "memory", "main", "t", Literals::PathsOnly).expect("table");
        for v in ["leak", "odd AS name", "deep"] {
            let e = check_view(&c, "memory", "main", v, Literals::PathsOnly).expect_err(v);
            assert!(e.0.contains("the view leak names"), "{v}: {e}");
        }
        let e =
            check_query(&c, "SELECT * FROM plain, deep", Literals::PathsOnly).expect_err("query");
        assert!(e.0.contains("the view leak names"), "{e}");
        // Table functions that take a table or view name as text bind that
        // view: the name is followed like a table name.
        c.execute_batch(
            "CREATE VIEW by_info AS SELECT * FROM pragma_table_info('memory.main.leak');
             CREATE VIEW by_show AS SELECT * FROM pragma_show('\"odd AS name\"');",
        )
        .expect("fixture");
        for literals in [Literals::PathsOnly, Literals::All] {
            for sql in [
                "SELECT * FROM pragma_table_info('leak')",
                "SELECT * FROM pragma_show('main.leak')",
                r#"SELECT * FROM pragma_table_info('"memory"."main"."LEAK"')"#,
                "SELECT * FROM pragma_table_info('deep')",
                "SELECT * FROM by_info",
                "SELECT * FROM by_show",
            ] {
                let e = check_query(&c, sql, literals).expect_err(sql);
                assert!(e.0.contains("the view leak names"), "{sql}: {e}");
            }
            check_query(&c, "SELECT * FROM pragma_table_info('plain')", literals)
                .expect("plain info");
        }
    }
}
