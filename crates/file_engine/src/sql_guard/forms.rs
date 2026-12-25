//! The statements a pipeline's local SQL may use on Windows (HDS-123).
//!
//! DuckDB gives a parse tree for queries only, so the token check in the
//! parent module can refuse the forms it knows to be unsafe but cannot show
//! that there is no other. On Windows a missed form can send the user's
//! sign-in hash to a network share, so there the rule is turned round: a
//! statement that is not a query runs only when all of it, to its last
//! token, fits one of the forms below. Every part that can hold an
//! expression or a source is read by DuckDB's parser as a query and passes
//! [`check_query`]; the other parts are names, plain strings (checked as
//! paths by the parent) and fixed keywords. Anything else is refused.
//!
//! This check comes after the parent's, never instead of it.

use super::*;
use crate::sql_text::TokenKind;

/// Settings that name no file, folder or address. Path settings are left
/// out: with `file_search_path = '/'` the harmless-looking `h/s/x.csv`
/// becomes `//h/s/x.csv`.
const SETTINGS: &[&str] = &[
    "threads",
    "worker_threads",
    "memory_limit",
    "max_memory",
    "timezone",
    "calendar",
    "default_order",
    "default_null_order",
    "null_order",
    "default_collation",
    "preserve_insertion_order",
    "enable_progress_bar",
    "enable_object_cache",
    "integer_division",
    "ieee_floating_point_ops",
    "schema",
];

fn unknown() -> Refusal {
    Refusal(
        "this form of statement is not one that can be checked fully on Windows, where a missed \
         network path would send your sign-in to another computer"
            .into(),
    )
}

struct Cursor<'a> {
    conn: &'a Connection,
    stmt: &'a str,
    toks: &'a Tokens,
    i: usize,
}

/// Whether `stmt`, which is not a query, fits a known form completely.
pub(super) fn check(conn: &Connection, stmt: &str, toks: &Tokens) -> GuardResult<()> {
    let mut c = Cursor {
        conn,
        stmt,
        toks,
        i: 0,
    };
    match c.next_word().as_str() {
        "create" => c.create(),
        "insert" => c.insert(),
        "update" => c.update(),
        "delete" => c.delete(),
        "truncate" => {
            c.eat("table");
            c.name()?;
            c.end()
        }
        "copy" => c.copy(),
        "attach" => c.attach(),
        "detach" => {
            c.eat("database");
            c.eat_all(&["if", "exists"])?;
            c.name()?;
            c.end()
        }
        "use" => {
            c.name()?;
            c.end()
        }
        "drop" => c.drop(),
        "alter" => c.alter(),
        "set" => c.set(),
        "reset" => {
            c.setting_name()?;
            c.end()
        }
        "pragma" => c.pragma(),
        // The parent has read all of a CALL as a query.
        "call" => Ok(()),
        // The parent has read the source as a query, and refuses table
        // functions and macros after it.
        "pivot" | "pivot_wider" | "unpivot" => {
            c.i = c.until(&["on"], false);
            c.need("on")?;
            c.no_queries()
        }
        "begin" | "commit" | "rollback" | "abort" | "end" => {
            c.eat("transaction");
            c.end()
        }
        "checkpoint" | "analyze" | "vacuum" => c.end(),
        _ => Err(unknown()),
    }
}

impl Cursor<'_> {
    fn word_at(&self, i: usize) -> String {
        self.toks
            .get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(self.stmt).to_ascii_lowercase())
            .unwrap_or_default()
    }

    fn next_word(&mut self) -> String {
        let w = self.word_at(self.i);
        self.i += 1;
        w
    }

    fn is_symbol(&self, symbol: &str) -> bool {
        self.toks
            .get(self.i)
            .is_some_and(|t| t.kind == TokenKind::Other && t.text(self.stmt) == symbol)
    }

    fn is_open(&self) -> bool {
        self.toks
            .get(self.i)
            .is_some_and(|t| t.kind == TokenKind::Open)
    }

    fn at_end(&self) -> bool {
        self.toks[self.i.min(self.toks.len())..]
            .iter()
            .all(|t| t.kind == TokenKind::Semicolon)
    }

    fn end(&self) -> GuardResult<()> {
        if self.at_end() {
            Ok(())
        } else {
            Err(unknown())
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        let found = self.word_at(self.i) == word;
        self.i += usize::from(found);
        found
    }

    fn need(&mut self, word: &str) -> GuardResult<()> {
        if self.eat(word) {
            Ok(())
        } else {
            Err(unknown())
        }
    }

    fn eat_symbol(&mut self, symbol: &str) -> bool {
        let found = self.is_symbol(symbol);
        self.i += usize::from(found);
        found
    }

    /// All of `words` when the first is there, or none.
    fn eat_all(&mut self, words: &[&str]) -> GuardResult<bool> {
        if !words.first().is_some_and(|w| self.eat(w)) {
            return Ok(false);
        }
        for w in &words[1..] {
            self.need(w)?;
        }
        Ok(true)
    }

    /// `a`, `a.b` or `a.b.c`, quoted or not.
    fn name(&mut self) -> GuardResult<()> {
        loop {
            match self.toks.get(self.i) {
                Some(t) if matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent) => {
                    self.i += 1;
                }
                _ => return Err(unknown()),
            }
            if !self.eat_symbol(".") {
                return Ok(());
            }
        }
    }

    /// `(a, b)` when it is there.
    fn names_in_parens(&mut self) -> GuardResult<()> {
        if !self.is_open() {
            return Ok(());
        }
        self.i += 1;
        loop {
            self.name()?;
            if !self.eat_symbol(",") {
                break;
            }
        }
        self.close()
    }

    fn close(&mut self) -> GuardResult<()> {
        match self.toks.get(self.i) {
            Some(t) if t.kind == TokenKind::Close => {
                self.i += 1;
                Ok(())
            }
            _ => Err(unknown()),
        }
    }

    /// The one string that names a file. A root on its own is refused: the
    /// names DuckDB adds after it would make a network path.
    fn file(&mut self) -> GuardResult<()> {
        let t = self
            .toks
            .get(self.i)
            .filter(|t| is_string(t.kind))
            .ok_or_else(unknown)?;
        for v in string_values(t.text(self.stmt), t.kind) {
            if v.trim().trim_matches(['/', '\\']).is_empty() {
                return Err(Refusal("the statement names no file".into()));
            }
        }
        self.i += 1;
        Ok(())
    }

    fn text(&self, from: usize, to: usize) -> &str {
        let start = self.toks.get(from).map_or(self.stmt.len(), |t| t.start);
        let end = if to > from {
            self.toks.get(to - 1).map_or(self.stmt.len(), |t| t.end)
        } else {
            start
        };
        &self.stmt[start..end]
    }

    /// The first token from here, outside parentheses, that is one of
    /// `words` (or a comma, when asked for), or the end of the statement.
    fn until(&self, words: &[&str], comma: bool) -> usize {
        let mut depth = 0usize;
        for (i, t) in self.toks.iter().enumerate().skip(self.i) {
            match t.kind {
                TokenKind::Open => depth += 1,
                TokenKind::Close => depth = depth.saturating_sub(1),
                TokenKind::Semicolon => return i,
                TokenKind::Word if depth == 0 && words.contains(&self.word_at(i).as_str()) => {
                    return i;
                }
                TokenKind::Other if comma && depth == 0 && t.text(self.stmt) == "," => {
                    return i;
                }
                _ => {}
            }
        }
        self.toks.len()
    }

    /// Everything from here up to token `to`, after `prefix`, is a query
    /// that passes the check.
    fn query(&mut self, prefix: &str, to: usize) -> GuardResult<()> {
        let body = self.text(self.i, to);
        if body.trim().is_empty() {
            return Err(unknown());
        }
        whole_query(self.conn, &format!("{prefix}{body}"), "changing")?;
        self.i = to;
        Ok(())
    }

    fn rest_is_query(&mut self, prefix: &str) -> GuardResult<()> {
        let to = self.until(&[], false);
        self.query(prefix, to)?;
        self.end()
    }

    /// `a = expression, b = expression`, up to one of `stop`.
    fn assignments(&mut self, stop: &[&str]) -> GuardResult<()> {
        loop {
            self.name()?;
            if !self.eat_symbol("=") {
                return Err(unknown());
            }
            let to = self.until(stop, true);
            self.query("SELECT ", to)?;
            if !self.eat_symbol(",") {
                return Ok(());
            }
        }
    }

    /// `WHERE …` and `RETURNING …`, then the end.
    fn where_and_returning(&mut self) -> GuardResult<()> {
        if self.eat("where") {
            let to = self.until(&["returning"], false);
            self.query("SELECT 1 WHERE ", to)?;
        }
        if self.eat("returning") {
            return self.rest_is_query("SELECT ");
        }
        self.end()
    }

    /// Column definitions, or the options of `COPY` and `ATTACH`, in
    /// parentheses: names, types and plain values, never a query or an
    /// expression with operators.
    fn plain_list(&mut self) -> GuardResult<()> {
        if !self.is_open() {
            return Err(unknown());
        }
        let mut depth = 0usize;
        while let Some(t) = self.toks.get(self.i) {
            let ok = match t.kind {
                TokenKind::Open => {
                    depth += 1;
                    true
                }
                TokenKind::Close => {
                    depth = depth.saturating_sub(1);
                    true
                }
                TokenKind::Word => !matches!(
                    self.word_at(self.i).as_str(),
                    "select" | "from" | "with" | "values" | "table" | "check" | "using" | "as"
                ),
                TokenKind::QuotedIdent | TokenKind::Number => true,
                k if is_string(k) => true,
                TokenKind::Other => matches!(
                    t.text(self.stmt),
                    "," | "." | "-" | "[" | "]" | "{" | "}" | ":" | "*"
                ),
                _ => false,
            };
            if !ok {
                return Err(unknown());
            }
            self.i += 1;
            if depth == 0 {
                return Ok(());
            }
        }
        Err(unknown())
    }

    /// The rest holds no query.
    fn no_queries(&self) -> GuardResult<()> {
        for i in self.i..self.toks.len() {
            if matches!(
                self.word_at(i).as_str(),
                "select" | "from" | "with" | "values" | "table" | "pivot" | "unpivot"
            ) {
                return Err(unknown());
            }
        }
        Ok(())
    }

    fn create(&mut self) -> GuardResult<()> {
        self.eat_all(&["or", "replace"])?;
        let _ = self.eat("temp") || self.eat("temporary");
        let unique = self.eat("unique");
        let kind = self.next_word();
        self.eat_all(&["if", "not", "exists"])?;
        self.name()?;
        match kind.as_str() {
            "schema" if !unique => self.end(),
            "index" => {
                self.need("on")?;
                self.name()?;
                self.names_in_parens()?;
                self.end()
            }
            "view" if !unique => {
                self.names_in_parens()?;
                self.need("as")?;
                self.rest_is_query("")
            }
            "table" if !unique => {
                if self.eat("as") {
                    return self.rest_is_query("");
                }
                self.plain_list()?;
                self.end()
            }
            _ => Err(unknown()),
        }
    }

    fn insert(&mut self) -> GuardResult<()> {
        if self.eat("or") && !(self.eat("replace") || self.eat("ignore")) {
            return Err(unknown());
        }
        self.need("into")?;
        self.name()?;
        self.eat_all(&["by", "name"])?;
        if self.eat_all(&["default", "values"])? {
            return self.end();
        }
        // `(a, b)` before the source, unless the parentheses hold a query.
        if self.is_open()
            && !matches!(
                self.word_at(self.i + 1).as_str(),
                "select" | "with" | "from" | "values"
            )
        {
            self.names_in_parens()?;
        }
        let start = self.toks.get(self.i).map(|t| t.start).ok_or_else(unknown)?;
        let end = longest_query(self.conn, self.stmt, self.toks, start, self.stmt.len())
            .ok_or_else(unknown)?;
        check_query(self.conn, &self.stmt[start..end], Literals::PathsOnly)?;
        self.i = self
            .toks
            .iter()
            .position(|t| t.start >= end)
            .unwrap_or(self.toks.len());
        if self.eat_all(&["on", "conflict"])? {
            self.names_in_parens()?;
            self.need("do")?;
            if !self.eat("nothing") {
                self.need("update")?;
                self.need("set")?;
                self.assignments(&["where", "returning"])?;
            }
        }
        self.where_and_returning()
    }

    fn update(&mut self) -> GuardResult<()> {
        self.name()?;
        if self.eat("as") {
            self.name()?;
        }
        self.need("set")?;
        self.assignments(&["from", "where", "returning"])?;
        if self.eat("from") {
            let to = self.until(&["where", "returning"], false);
            self.query("SELECT * FROM ", to)?;
        }
        self.where_and_returning()
    }

    fn delete(&mut self) -> GuardResult<()> {
        self.need("from")?;
        self.name()?;
        if self.eat("as") {
            self.name()?;
        }
        if self.eat("using") {
            let to = self.until(&["where", "returning"], false);
            self.query("SELECT * FROM ", to)?;
        }
        self.where_and_returning()
    }

    fn copy(&mut self) -> GuardResult<()> {
        if self.is_open() {
            let open = self.i;
            let close = (open + 1..=self.toks.len())
                .find(|&i| depth_at(self.toks, i) == depth_at(self.toks, open))
                .ok_or_else(unknown)?;
            self.query("", close)?;
            self.need("to")?;
        } else if self.eat("from") {
            // COPY FROM DATABASE copies views, which other statements read.
            return Err(unknown());
        } else {
            self.name()?;
            self.names_in_parens()?;
            if !self.eat("to") {
                self.need("from")?;
            }
        }
        self.file()?;
        self.eat("with");
        if self.is_open() {
            self.plain_list()?;
        }
        self.end()
    }

    fn attach(&mut self) -> GuardResult<()> {
        self.eat_all(&["or", "replace"])?;
        self.eat("database");
        self.eat_all(&["if", "not", "exists"])?;
        self.file()?;
        if self.eat("as") {
            self.name()?;
        }
        if self.is_open() {
            self.plain_list()?;
        }
        self.end()
    }

    fn drop(&mut self) -> GuardResult<()> {
        match self.next_word().as_str() {
            "table" | "view" | "schema" | "index" | "sequence" | "type" => {}
            "macro" | "function" => {
                self.eat("table");
            }
            _ => return Err(unknown()),
        }
        self.eat_all(&["if", "exists"])?;
        self.name()?;
        let _ = self.eat("cascade") || self.eat("restrict");
        self.end()
    }

    fn alter(&mut self) -> GuardResult<()> {
        self.need("table")?;
        self.eat_all(&["if", "exists"])?;
        self.name()?;
        match self.next_word().as_str() {
            "rename" => {
                if !self.eat("to") {
                    self.eat("column");
                    self.name()?;
                    self.need("to")?;
                }
                self.name()?;
            }
            "drop" => {
                self.eat("column");
                self.eat_all(&["if", "exists"])?;
                self.name()?;
            }
            "add" => {
                self.eat("column");
                self.eat_all(&["if", "not", "exists"])?;
                self.name()?;
                // The type: a name, with its size.
                self.name()?;
                if self.is_open() {
                    self.plain_list()?;
                }
            }
            _ => return Err(unknown()),
        }
        self.end()
    }

    fn setting_name(&mut self) -> GuardResult<()> {
        let _ = self.eat("global") || self.eat("session") || self.eat("local");
        let name = self
            .toks
            .get(self.i)
            .filter(|t| matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent))
            .map(|t| unquote_ident(t.text(self.stmt)).to_ascii_lowercase())
            .ok_or_else(unknown)?;
        if !SETTINGS.contains(&name.as_str()) {
            return Err(Refusal(format!(
                "the statement changes the setting {name}, which is not allowed on Windows"
            )));
        }
        self.i += 1;
        Ok(())
    }

    fn set(&mut self) -> GuardResult<()> {
        if self.eat("variable") {
            self.name()?;
            if !self.eat_symbol("=") {
                self.need("to")?;
            }
            return self.rest_is_query("SELECT ");
        }
        self.setting_name()?;
        self.value()
    }

    /// `= literal`; the parent has checked that the value is one.
    fn value(&mut self) -> GuardResult<()> {
        if self.eat_symbol("=") || self.eat("to") {
            Ok(())
        } else {
            Err(unknown())
        }
    }

    fn pragma(&mut self) -> GuardResult<()> {
        self.i += 1;
        if !self.is_symbol("=") {
            // With arguments or without any: on the parent's fixed lists,
            // and read as a query.
            return Ok(());
        }
        self.i -= 1;
        self.setting_name()?;
        self.value()
    }
}

/// Whether `group`, the text between the parentheses after `EXPLAIN`, holds
/// only options that name nothing: `FORMAT json`, `ANALYZE`, `VERBOSE`, as
/// bare words separated by commas. No quotes, comments or other names.
pub(super) fn explain_options(group: &str) -> bool {
    group.split(',').all(|option| {
        let mut words = option.split_whitespace();
        let name = words.next().unwrap_or_default().to_ascii_lowercase();
        matches!(name.as_str(), "format" | "analyze" | "analyse" | "verbose")
            && words
                .next()
                .is_none_or(|v| v.bytes().all(|b| b.is_ascii_alphabetic()))
            && words.next().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::super::check_statement;
    use super::*;

    fn fixture() -> Connection {
        let c = Connection::open_in_memory().expect("duckdb");
        c.execute_batch(
            "CREATE TABLE t AS SELECT 1 AS a, 2 AS b;
             CREATE VIEW leak AS SELECT * FROM read_text('//h/s/x');",
        )
        .expect("fixture");
        c
    }

    #[test]
    fn known_forms_run_on_windows() {
        let c = fixture();
        for ok in [
            "SELECT * FROM t",
            "EXPLAIN SELECT * FROM t",
            "EXPLAIN (FORMAT json) SELECT * FROM t",
            "EXPLAIN ANALYZE (FORMAT json) COPY (SELECT 1) TO 'x.csv'",
            "EXPLAIN (ANALYZE, FORMAT json) INSERT INTO t VALUES (1, 2)",
            "CREATE TABLE x AS SELECT * FROM t",
            "CREATE OR REPLACE TEMP TABLE x AS FROM read_csv_auto('data/x.csv')",
            "CREATE TABLE IF NOT EXISTS main.x (a INTEGER PRIMARY KEY, b DECIMAL(10, 2), c VARCHAR DEFAULT 'x', d INTEGER[])",
            "CREATE VIEW v (x) AS SELECT a FROM t",
            "CREATE SCHEMA IF NOT EXISTS s",
            "CREATE UNIQUE INDEX i ON t (a, b)",
            "INSERT INTO t VALUES (2, 3)",
            "INSERT INTO t (a, b) SELECT a, b FROM t WHERE a > 1",
            "INSERT INTO t BY NAME SELECT 1 AS a",
            "INSERT INTO t (SELECT 1, 2)",
            "INSERT INTO t DEFAULT VALUES",
            "INSERT INTO t SELECT 1, 2 RETURNING *",
            "INSERT INTO t VALUES (1, 2) ON CONFLICT DO NOTHING",
            "INSERT INTO t VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b = excluded.b, a = 3 WHERE a > 0",
            "UPDATE t SET a = 4, b = coalesce(b, 0) + 1 WHERE a = 2",
            "UPDATE t SET a = s.a FROM (SELECT 1 AS a) s WHERE t.a = s.a RETURNING t.a",
            "DELETE FROM t",
            "DELETE FROM t WHERE a = 3;",
            "DELETE FROM t USING read_csv('x.csv') r WHERE r.a = t.a",
            "TRUNCATE t",
            "COPY t TO 'x.csv' (HEADER, DELIMITER '|')",
            r"COPY t (a) TO 'C:\data\x.csv' WITH (FORMAT csv)",
            "COPY (SELECT a FROM t) TO 'x.parquet' (FORMAT parquet)",
            "COPY t FROM 'x.csv'",
            "ATTACH DATABASE IF NOT EXISTS 'x.duckdb' AS x (READ_ONLY)",
            "DETACH x",
            "USE main",
            "DROP TABLE IF EXISTS t CASCADE",
            "ALTER TABLE t ADD COLUMN c VARCHAR",
            "ALTER TABLE t RENAME COLUMN a TO z",
            "ALTER TABLE t DROP COLUMN b",
            "SET threads = 2",
            "SET GLOBAL memory_limit = '1GB'",
            "SET VARIABLE p = 'a' || 'b'",
            "RESET threads",
            "PRAGMA threads = 2",
            "PRAGMA show_tables",
            "PRAGMA table_info('t')",
            "CALL range(3)",
            "PIVOT t ON a USING sum(b)",
            "UNPIVOT t ON a, b INTO NAME n VALUE v",
            "BEGIN TRANSACTION",
            "COMMIT",
        ] {
            check_statement(&c, ok, true).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    #[test]
    fn every_other_form_is_refused_on_windows() {
        let c = fixture();
        for bad in [
            // Safe or not, these are not on the list.
            "COPY FROM DATABASE a TO b",
            "CREATE MACRO m() AS 1",
            "CREATE TYPE mood AS ENUM ('a')",
            "MERGE INTO t USING (SELECT 1 AS a) s ON t.a = s.a WHEN MATCHED THEN DELETE",
            "COMMENT ON TABLE t IS 'x'",
            "EXPORT DATABASE 'x'",
            "INSTALL httpfs",
            "LOAD 'x.duckdb_extension'",
            "SOMETHING NEW 'x.csv'",
            // Text after a known form.
            "DROP TABLE t SOMETHING 'x'",
            "COPY t TO 'x.csv' SOMETHING NEW",
            "ATTACH 'x.duckdb' AS x SOMETHING NEW",
            "TRUNCATE t WITH 'x'",
            "USE main SOMETHING",
            "CREATE TABLE x (a INTEGER) WITH (file 'x')",
            "CREATE TABLE x (a INTEGER CHECK (a IN (SELECT 1 FROM t)))",
            // Settings that hold paths.
            "SET file_search_path = '/'",
            "SET file_search_path = 'data'",
            "SET home_directory = 'x'",
            "SET temp_directory = 'x'",
            "SET extension_directory = 'x'",
            "PRAGMA temp_directory = 'x'",
            "RESET file_search_path",
            // A root, to which DuckDB adds names.
            "COPY t TO '/' (PARTITION_BY (a))",
            r"COPY t TO '\'",
            // Network paths, in each part a form can hold.
            "COPY t TO '//h/s/x.csv'",
            "ATTACH '//h/s/x.duckdb' AS y",
            "CREATE VIEW v AS SELECT * FROM read_text('//h/s/x')",
            "INSERT INTO t VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b = (SELECT 1 FROM read_text('/' || '/h'))",
            "UPDATE t SET a = (SELECT count(*) FROM read_text(concat('/', '/h')))",
            "UPDATE t SET a = 1 FROM leak",
            "DELETE FROM t WHERE a IN (SELECT 1 FROM leak)",
            "DELETE FROM t RETURNING (SELECT count(*) FROM read_text('/' || '/h'))",
            "SET VARIABLE p = (SELECT content FROM read_text('/' || '/h'))",
            "COPY leak TO 'out.csv'",
            "EXPLAIN COPY t TO 'x.csv' SOMETHING NEW",
            "EXPLAIN (FORMAT '//h/s/x') COPY t TO 'x.csv'",
            "EXPLAIN (FROM leak) COPY t TO 'x.csv'",
            "EXPLAIN (FORMAT json, x leak) COPY t TO 'x.csv'",
            "EXPLAIN ANALYZE (FORMAT json) COPY t TO ('/' || '/h/s/x.csv')",
            "EXPLAIN ANALYZE (FORMAT json) COPY t TO 'x.csv' SOMETHING NEW",
            "PIVOT t ON a IN (SELECT 1 FROM t)",
            "PIVOT leak ON content",
        ] {
            assert!(check_statement(&c, bad, true).is_err(), "{bad}");
        }
    }
}
