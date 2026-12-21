//! Lexical SQL helpers: tokenizing, statement splitting and identifier quoting.
//!
//! The tokenizer follows each engine's own lexical rules closely enough to
//! find statement boundaries and the first keyword of a statement. It does
//! not parse SQL. Where the rules differ, they are:
//!
//! | | DuckDB, PostgreSQL | MySQL, MariaDB | SQLite |
//! | --- | --- | --- | --- |
//! | `'…'` | doubled `''` | doubled `''` and `\'` | doubled `''` |
//! | `"…"` | name | string, like `'…'` | name |
//! | `` `…` ``, `[…]` | operators | `` `…` `` name | names |
//! | `E'…'` | backslash escapes | – | – |
//! | `$tag$…$tag$` | text | – | – |
//! | `/* */` | nested | not nested; `/*!…*/` is code | not nested |
//! | `--` | comment | comment only before a space | comment |
//! | `#` | operator | comment | operator |
//!
//! Guards that must not be fooled by a lexical difference also ask the
//! engine itself ([`crate::analytics::check_single_statement`] for DuckDB,
//! and a server-side prepare for PostgreSQL and MySQL).

/// The SQL dialect whose lexical rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialect {
    #[default]
    DuckDb,
    Postgres,
    MySql,
    Sqlite,
}

impl Dialect {
    fn nested_comments(self) -> bool {
        matches!(self, Dialect::DuckDb | Dialect::Postgres)
    }

    fn pg_like(self) -> bool {
        matches!(self, Dialect::DuckDb | Dialect::Postgres)
    }
}

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Space,
    LineComment,
    BlockComment,
    /// A string literal: `'…'` (and `"…"` on MySQL).
    Str,
    /// `E'…'` on DuckDB and PostgreSQL: backslash escapes apply.
    EscapeStr,
    /// `$tag$…$tag$` on DuckDB and PostgreSQL.
    DollarStr,
    /// A quoted name: `"…"`, `` `…` `` or `[…]` as the dialect allows.
    QuotedIdent,
    /// A keyword or bare name.
    Word,
    Number,
    Semicolon,
    Open,
    Close,
    /// Any other character, including MySQL's `/*!` and `*/` around
    /// executable comments (their content is code).
    Other,
}

/// A token: its kind, its byte range in the text, and whether a quote or
/// comment that it opens is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
    pub closed: bool,
}

impl Token {
    pub fn text<'a>(&self, sql: &'a str) -> &'a str {
        &sql[self.start..self.end]
    }

    /// Spaces and comments.
    pub fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Space | TokenKind::LineComment | TokenKind::BlockComment
        )
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || (!c.is_ascii() && !c.is_whitespace())
}

fn is_ident_cont(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || (!c.is_ascii() && !c.is_whitespace())
}

/// Split `sql` into tokens. Unclosed quotes and comments run to the end of
/// the text and are marked `closed: false`.
pub fn tokenize(sql: &str, dialect: Dialect) -> Vec<Token> {
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let n = chars.len();
    let at = |i: usize| chars.get(i).map(|&(_, c)| c);
    let pos = |i: usize| chars.get(i).map(|&(p, _)| p).unwrap_or(sql.len());
    let mut out = Vec::new();
    let mut i = 0;
    let mut in_exec_comment = false;
    while i < n {
        let c = chars[i].1;
        let next = at(i + 1);
        let start = i;
        let mut closed = true;
        let kind = if c.is_whitespace() {
            while at(i).is_some_and(char::is_whitespace) {
                i += 1;
            }
            TokenKind::Space
        } else if (c == '-'
            && next == Some('-')
            && (dialect != Dialect::MySql
                || at(i + 2).is_none_or(|c| c.is_whitespace() || c.is_control())))
            || (c == '#' && dialect == Dialect::MySql)
        {
            while at(i).is_some_and(|c| c != '\n') {
                i += 1;
            }
            TokenKind::LineComment
        } else if c == '/' && next == Some('*') {
            if dialect == Dialect::MySql && at(i + 2) == Some('!') {
                // Executable comment: `/*!` and an optional version, then code.
                i += 3;
                while at(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
                in_exec_comment = true;
                TokenKind::Other
            } else {
                i += 2;
                let mut depth = 1;
                closed = false;
                while i < n {
                    if at(i) == Some('*') && at(i + 1) == Some('/') {
                        i += 2;
                        depth -= 1;
                        if depth == 0 {
                            closed = true;
                            break;
                        }
                    } else if dialect.nested_comments()
                        && at(i) == Some('/')
                        && at(i + 1) == Some('*')
                    {
                        i += 2;
                        depth += 1;
                    } else {
                        i += 1;
                    }
                }
                TokenKind::BlockComment
            }
        } else if c == '*' && next == Some('/') && in_exec_comment {
            in_exec_comment = false;
            i += 2;
            TokenKind::Other
        } else if c == '\'' || (c == '"' && dialect == Dialect::MySql) {
            let backslash = dialect == Dialect::MySql;
            closed = scan_quoted(&chars, &mut i, c, backslash);
            TokenKind::Str
        } else if c == '"' || (c == '`' && matches!(dialect, Dialect::MySql | Dialect::Sqlite)) {
            closed = scan_quoted(&chars, &mut i, c, false);
            TokenKind::QuotedIdent
        } else if c == '[' && dialect == Dialect::Sqlite {
            i += 1;
            closed = false;
            while i < n {
                i += 1;
                if at(i - 1) == Some(']') {
                    closed = true;
                    break;
                }
            }
            TokenKind::QuotedIdent
        } else if c == '$' && dialect.pg_like() && dollar_tag_len(&chars, i).is_some() {
            let tag_len = dollar_tag_len(&chars, i).unwrap_or(2);
            let tag: Vec<char> = chars[i..i + tag_len].iter().map(|&(_, c)| c).collect();
            i += tag_len;
            closed = false;
            while i < n {
                if chars[i].1 == '$'
                    && i + tag_len <= n
                    && chars[i..i + tag_len]
                        .iter()
                        .map(|&(_, c)| c)
                        .eq(tag.iter().copied())
                {
                    i += tag_len;
                    closed = true;
                    break;
                }
                i += 1;
            }
            TokenKind::DollarStr
        } else if is_ident_start(c) {
            while at(i).is_some_and(is_ident_cont) {
                i += 1;
            }
            if dialect.pg_like() && i == start + 1 && matches!(c, 'e' | 'E') && at(i) == Some('\'')
            {
                closed = scan_quoted(&chars, &mut i, '\'', true);
                TokenKind::EscapeStr
            } else {
                TokenKind::Word
            }
        } else if c.is_ascii_digit() {
            while at(i).is_some_and(|c| c.is_ascii_digit() || c == '_') {
                i += 1;
            }
            if at(i) == Some('.') && at(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                i += 1;
                while at(i).is_some_and(|c| c.is_ascii_digit() || c == '_') {
                    i += 1;
                }
            }
            // An exponent only when digits follow; otherwise `1E'…'` is the
            // number 1 followed by an escape string, as the engines read it.
            if matches!(at(i), Some('e' | 'E')) {
                let digits_at = if matches!(at(i + 1), Some('+' | '-')) {
                    i + 2
                } else {
                    i + 1
                };
                if at(digits_at).is_some_and(|c| c.is_ascii_digit()) {
                    i = digits_at;
                    while at(i).is_some_and(|c| c.is_ascii_digit()) {
                        i += 1;
                    }
                }
            }
            TokenKind::Number
        } else {
            i += 1;
            match c {
                ';' => TokenKind::Semicolon,
                '(' => TokenKind::Open,
                ')' => TokenKind::Close,
                _ => TokenKind::Other,
            }
        };
        out.push(Token {
            kind,
            start: pos(start),
            end: pos(i),
            closed,
        });
    }
    out
}

/// Scan a quoted token starting at `chars[*i] == q`. A doubled quote is an
/// escaped quote; with `backslash`, `\` escapes the next character.
fn scan_quoted(chars: &[(usize, char)], i: &mut usize, q: char, backslash: bool) -> bool {
    // Skip a prefix such as `E` that the caller already consumed.
    while chars.get(*i).is_some_and(|&(_, c)| c != q) {
        *i += 1;
    }
    *i += 1;
    while let Some(&(_, c)) = chars.get(*i) {
        *i += 1;
        if backslash && c == '\\' {
            *i += 1;
        } else if c == q {
            if chars.get(*i).map(|&(_, c)| c) == Some(q) {
                *i += 1;
            } else {
                return true;
            }
        }
    }
    *i = (*i).min(chars.len());
    false
}

/// Length in characters of a `$tag$` opener at `i`, if there is one. The tag
/// is empty or a name that does not start with a digit (`$1` is a parameter).
fn dollar_tag_len(chars: &[(usize, char)], i: usize) -> Option<usize> {
    let mut j = i + 1;
    if let Some(&(_, c)) = chars.get(j)
        && is_ident_start(c)
    {
        j += 1;
        while chars
            .get(j)
            .is_some_and(|&(_, c)| c.is_alphanumeric() || c == '_' || !c.is_ascii())
        {
            j += 1;
        }
    }
    (chars.get(j).map(|&(_, c)| c) == Some('$')).then_some(j + 1 - i)
}

/// Quote an identifier for DuckDB/PostgreSQL-style SQL.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quote a string literal.
pub fn quote_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Split a DuckDB script into statements; see [`split_statements_in`].
pub fn split_statements(sql: &str) -> Vec<String> {
    split_statements_in(sql, Dialect::DuckDb)
}

/// Split a script into statements (without trailing semicolons), following
/// `dialect`'s lexical rules. Empty statements and statements containing
/// only comments are dropped.
pub fn split_statements_in(sql: &str, dialect: Dialect) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut has_code = false;
    for t in tokenize(sql, dialect) {
        if t.kind == TokenKind::Semicolon {
            if has_code {
                out.push(sql[from..t.start].trim().to_string());
            }
            from = t.end;
            has_code = false;
        } else if !t.is_trivia() {
            has_code = true;
        }
    }
    if has_code {
        out.push(sql[from..].trim().to_string());
    }
    out
}

/// First keyword of a DuckDB statement; see [`leading_keyword_in`].
pub fn leading_keyword(stmt: &str) -> String {
    leading_keyword_in(stmt, Dialect::DuckDb)
}

/// First keyword of a statement, lower-cased, skipping comments and `(`.
/// Empty when the statement does not start with a word (for example with
/// MySQL's `/*!` executable comment).
pub fn leading_keyword_in(stmt: &str, dialect: Dialect) -> String {
    leading_word(stmt, dialect)
        .map(|t| {
            t.text(stmt)
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

/// The token of the first keyword, after comments and `(`.
pub fn leading_word(stmt: &str, dialect: Dialect) -> Option<Token> {
    tokenize(stmt, dialect)
        .into_iter()
        .find(|t| !t.is_trivia() && t.kind != TokenKind::Open)
        .filter(|t| t.kind == TokenKind::Word)
}

/// Whether the statement produces rows and can safely be wrapped in a
/// `SELECT * FROM (...) LIMIT n` to bound memory.
pub fn is_row_returning(stmt: &str) -> bool {
    matches!(
        leading_keyword(stmt).as_str(),
        "select" | "with" | "from" | "values" | "table"
    )
}

/// The lower-cased words of a statement in order, skipping spaces and
/// comments but not the code inside MySQL executable comments.
pub fn words_in(stmt: &str, dialect: Dialect) -> Vec<String> {
    tokenize(stmt, dialect)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| t.text(stmt).to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_respecting_quotes_and_comments() {
        let sql = "SELECT ';' AS a; -- comment; here\nSELECT \"x;y\" FROM t /* ; */;\n\n;  SELECT $$a;b$$";
        let parts = split_statements(sql);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(parts[0], "SELECT ';' AS a");
        assert!(parts[1].ends_with("/* ; */"));
        assert_eq!(parts[2], "SELECT $$a;b$$");
    }

    #[test]
    fn comment_only_statements_are_dropped() {
        assert!(split_statements("-- nothing\n;/* x */;").is_empty());
        assert_eq!(split_statements("select 1").len(), 1);
        assert_eq!(
            split_statements("select 'it''s;fine'")[0],
            "select 'it''s;fine'"
        );
    }

    /// Payloads from the security audit: each hides statements from a
    /// splitter that does not read SQL the way the engine does.
    #[test]
    fn duckdb_and_postgres_rules() {
        // Nested comments: the `'` and `;` are inside the comment.
        let nested = "SELECT 1 AS a /* /* */ ' */ ; COPY (SELECT 'x') TO 'f'; SELECT 2";
        assert_eq!(split_statements(nested).len(), 3);
        assert_eq!(split_statements_in(nested, Dialect::Postgres).len(), 3);
        // SQLite and MySQL do not nest: the first `*/` closes the comment.
        assert_eq!(
            split_statements_in("SELECT 1 /* /* */ ; SELECT 2", Dialect::Sqlite).len(),
            2
        );
        // E-strings take backslash escapes, also straight after a number.
        let e = "SELECT E'\\''; COMMIT; BEGIN READ WRITE; DROP TABLE t; COMMIT; -- '";
        assert_eq!(split_statements_in(e, Dialect::Postgres).len(), 5);
        // After a number too: DuckDB reads one statement (one string) here,
        // where a reader without E-strings sees a hidden DROP.
        let after_number = "SELECT 1E'\\'; DROP TABLE t; --'";
        assert_eq!(split_statements(after_number).len(), 1);
        assert_eq!(split_statements_in(after_number, Dialect::Sqlite).len(), 2);
        // A real exponent is a number, and `name'…'` is not an E-string.
        assert_eq!(split_statements("SELECT 1e5, abe'x\\'; SELECT 2").len(), 2);
        // `$1` is a parameter, not a dollar quote.
        assert_eq!(split_statements("SELECT $1; SELECT $2").len(), 2);
        assert_eq!(split_statements("SELECT $tag$ ; $x$ ; $tag$").len(), 1);
    }

    #[test]
    fn mysql_rules() {
        let m = |s| split_statements_in(s, Dialect::MySql);
        // Backslash escapes in strings.
        let payload =
            "SELECT 'a\\''; COMMIT; SET SESSION TRANSACTION READ WRITE; DROP TABLE t; -- '";
        assert_eq!(m(payload).len(), 4);
        assert_eq!(
            split_statements(payload).len(),
            1,
            "standard SQL reads one string"
        );
        // `#` comments, and `--` only before a space.
        assert_eq!(m("SELECT 1 # ; hidden\n; SELECT 2").len(), 2);
        assert_eq!(m("SELECT 1--1; SELECT 2").len(), 2);
        // Double quotes are strings; backticks are names.
        assert_eq!(m("SELECT \"a\\\";\" ; SELECT `x;y`").len(), 2);
        // Executable comments are code: their `;` splits and they are no keyword.
        assert_eq!(m("/*!50000 SELECT 1; DROP TABLE t */").len(), 2);
        assert_eq!(
            leading_keyword_in("/*!50000 DROP TABLE t */", Dialect::MySql),
            ""
        );
        assert_eq!(
            leading_keyword_in("/* x */ # y\n SELECT 1", Dialect::MySql),
            "select"
        );
        assert!(
            words_in("SELECT 1 INTO/**/OUTFILE 'f'", Dialect::MySql)
                .contains(&"outfile".to_string())
        );
    }

    #[test]
    fn sqlite_rules() {
        let s = |q| split_statements_in(q, Dialect::Sqlite);
        assert_eq!(s("SELECT [a;b], `c;d` FROM t; SELECT 2").len(), 2);
        assert_eq!(s("SELECT 'a\\'; SELECT 2").len(), 2, "no backslash escapes");
    }

    #[test]
    fn tokens_report_unclosed_text() {
        for (sql, d) in [
            ("SELECT 'x", Dialect::DuckDb),
            ("SELECT /* /* */", Dialect::DuckDb),
            ("SELECT $a$ x", Dialect::Postgres),
            ("SELECT `x", Dialect::MySql),
            ("SELECT [x", Dialect::Sqlite),
            ("SELECT E'\\'", Dialect::DuckDb),
        ] {
            let tokens = tokenize(sql, d);
            assert!(tokens.iter().any(|t| !t.closed), "{sql}");
            assert_eq!(tokens.last().map(|t| t.end), Some(sql.len()), "{sql}");
        }
        let t = tokenize("SELECT 'é' -- ü", Dialect::DuckDb);
        assert!(t.iter().all(|t| t.closed));
        assert_eq!(
            t.iter()
                .map(|t| t.text("SELECT 'é' -- ü"))
                .collect::<String>(),
            "SELECT 'é' -- ü"
        );
    }

    #[test]
    fn keywords() {
        assert_eq!(leading_keyword("  -- c\n /* d */ (SELECT 1)"), "select");
        assert_eq!(leading_keyword("/* /* */ */ DROP TABLE t"), "drop");
        assert_eq!(
            leading_keyword("/*€*/WITH a AS (SELECT 1) SELECT 1"),
            "with"
        );
        assert!(is_row_returning("WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(is_row_returning("FROM 'x.parquet'"));
        assert!(!is_row_returning("CREATE TABLE t AS SELECT 1"));
        assert!(!is_row_returning("DESCRIBE t"));
        assert!(!is_row_returning("/* /* */ SELECT */ DROP TABLE t"));
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_literal("o'neil"), "'o''neil'");
    }
}
