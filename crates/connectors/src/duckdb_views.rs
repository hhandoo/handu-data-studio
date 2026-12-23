//! What a DuckDB view reads, checked before the Connection Manager
//! previews it.
//!
//! A DuckDB file can come from someone else, and a view is SQL its author
//! wrote, which runs when the view is opened. A view can name a network
//! share in a file reader (`read_csv('\\host\share\x.csv')`, `FROM
//! '//host/share/x.csv'`): on Windows opening it signs in to `host` with the
//! user's hash (HDS-088). A connection is a full DuckDB session, where SQL
//! the user types may read files, so its file access is not turned off;
//! instead a preview (one click, no SQL typed) first reads the view's
//! definition with DuckDB's own parser and refuses it when:
//!
//! - a string literal or a table name in it is not a local path
//!   ([`hds_core::local_path`]);
//! - a table function's positional argument is not a literal (or a list of
//!   literals), so the path is only known when it runs;
//! - it calls `query`/`query_table` (SQL or a name held in a string) or a
//!   table macro;
//! - a view it reads fails the same check (views are followed to any
//!   depth), or the definition cannot be read.
//!
//! Views over local files keep working, as DuckDB documents.

use crate::{ConnectorError, ConnectorResult};
use duckdb::Connection;
use serde_json::Value;
use std::collections::HashSet;

/// Views are followed this deep before the check gives up (and refuses).
const MAX_VIEWS: usize = 256;

fn refused(name: &str, why: &str) -> ConnectorError {
    ConnectorError::Query(format!(
        "{name} is not previewed: {why}. The view may come from someone else's file; only views \
         that read tables or files on this computer are previewed"
    ))
}

/// Refuse to preview `schema.name` of `database` when it is a view whose
/// SQL (or that of a view it reads) can reach beyond this computer's disks.
/// Tables and unknown names pass: they run no stored SQL.
pub(crate) fn check_preview(
    conn: &Connection,
    database: &str,
    schema: &str,
    name: &str,
) -> ConnectorResult<()> {
    let first = view_sql(conn, Some(database), Some(schema), name)?;
    if first.is_empty() {
        return Ok(());
    }
    let macros = table_macros(conn)?;
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    let mut pending = first;
    while let Some((db, sch, view, sql)) = pending.pop() {
        if !seen.insert((db.clone(), sch.clone(), view.clone())) {
            continue;
        }
        if seen.len() > MAX_VIEWS {
            return Err(refused(name, "its views nest too deeply to check"));
        }
        let query = view_query(&sql)
            .ok_or_else(|| refused(name, &format!("the definition of {view} could not be read")))?;
        let tree = parse(conn, query)
            .ok_or_else(|| refused(name, &format!("the definition of {view} could not be read")))?;
        let mut walk = Walk {
            macros: &macros,
            tables: Vec::new(),
            problem: None,
        };
        walk.value(&tree);
        if let Some(why) = walk.problem {
            return Err(refused(name, &format!("{view} {why}")));
        }
        for table in walk.tables {
            pending.extend(view_sql(conn, None, None, &table)?);
        }
    }
    Ok(())
}

type ViewRow = (String, String, String, String);

/// Views named `name` (in `database`/`schema` when given): database,
/// schema, name and their `CREATE VIEW` text.
fn view_sql(
    conn: &Connection,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
) -> ConnectorResult<Vec<ViewRow>> {
    let err = |e: duckdb::Error| ConnectorError::Query(e.to_string());
    let mut stmt = conn
        .prepare(
            "SELECT database_name, schema_name, view_name, sql FROM duckdb_views() \
             WHERE NOT internal AND lower(view_name) = lower(?1) \
             AND (?2 IS NULL OR database_name = ?2) AND (?3 IS NULL OR schema_name = ?3)",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map(duckdb::params![name, database, schema], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ))
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn table_macros(conn: &Connection) -> ConnectorResult<HashSet<String>> {
    let err = |e: duckdb::Error| ConnectorError::Query(e.to_string());
    let mut stmt = conn
        .prepare("SELECT DISTINCT lower(function_name) FROM duckdb_functions() WHERE function_type = 'table_macro'")
        .map_err(err)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(err)
}

/// DuckDB's parse of one query, or `None` when it does not parse.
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

struct Walk<'a> {
    macros: &'a HashSet<String>,
    /// Names of the tables (or views) the query reads.
    tables: Vec<String>,
    problem: Option<String>,
}

impl Walk<'_> {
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

    fn value(&mut self, v: &Value) {
        match v {
            Value::Object(m) => {
                match m.get("type").and_then(Value::as_str) {
                    Some("TABLE_FUNCTION") => self.table_function(&m["function"]),
                    Some("BASE_TABLE") => {
                        if let Some(t) = m.get("table_name").and_then(Value::as_str) {
                            self.path(t);
                            self.tables.push(t.to_string());
                        }
                    }
                    _ => {}
                }
                if m.get("class").and_then(Value::as_str) == Some("CONSTANT")
                    && let Some(text) = m["literal"]["text"].as_str()
                {
                    self.path(text);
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
        if matches!(name.as_str(), "query" | "query_table") {
            return self.fail(format!("runs SQL or a table name held in text ({name})"));
        }
        if self.macros.contains(&name) {
            return self.fail(format!("calls the table macro {name}"));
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
}
