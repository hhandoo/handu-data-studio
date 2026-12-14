//! Lexical SQL helpers: statement splitting and identifier quoting.
//!
//! The splitter understands single/double quotes (with doubled-quote escapes),
//! `--` and `/* */` comments, and `$tag$` dollar quoting, which covers DuckDB,
//! PostgreSQL, SQLite and MySQL scripts well enough to find statement
//! boundaries. It does not parse SQL.

/// Quote an identifier for DuckDB/PostgreSQL-style SQL.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quote a string literal.
pub fn quote_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Split a script into statements (without trailing semicolons). Empty
/// statements and statements containing only comments are dropped.
pub fn split_statements(sql: &str) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    let mut has_code = false;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\'' | '"' | '`' => {
                let q = c;
                cur.push(c);
                has_code = true;
                i += 1;
                while i < chars.len() {
                    cur.push(chars[i]);
                    if chars[i] == q {
                        if chars.get(i + 1) == Some(&q) {
                            cur.push(q);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            '-' if next == Some('-') => {
                while i < chars.len() && chars[i] != '\n' {
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            '/' if next == Some('*') => {
                cur.push_str("/*");
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    cur.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    cur.push_str("*/");
                    i += 2;
                }
            }
            '$' => {
                // $tag$ ... $tag$ (tag may be empty)
                let mut j = i + 1;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '$' {
                    let tag: String = chars[i..=j].iter().collect();
                    cur.push_str(&tag);
                    has_code = true;
                    i = j + 1;
                    let rest: String = chars[i..].iter().collect();
                    if let Some(end) = rest.find(&tag) {
                        cur.push_str(&rest[..end + tag.len()]);
                        i += rest[..end + tag.len()].chars().count();
                    } else {
                        cur.push_str(&rest);
                        i = chars.len();
                    }
                } else {
                    cur.push(c);
                    has_code = true;
                    i += 1;
                }
            }
            ';' => {
                if has_code {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
                has_code = false;
                i += 1;
            }
            _ => {
                if !c.is_whitespace() {
                    has_code = true;
                }
                cur.push(c);
                i += 1;
            }
        }
    }
    if has_code {
        out.push(cur.trim().to_string());
    }
    out
}

/// First keyword of a statement, lower-cased, skipping comments and `(`.
pub fn leading_keyword(stmt: &str) -> String {
    let mut s = stmt.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest
                .split_once('\n')
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest
                .split_once("*/")
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else if let Some(rest) = s.strip_prefix('(') {
            s = rest.trim_start();
        } else {
            break;
        }
    }
    s.chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Whether the statement produces rows and can safely be wrapped in a
/// `SELECT * FROM (...) LIMIT n` to bound memory.
pub fn is_row_returning(stmt: &str) -> bool {
    matches!(
        leading_keyword(stmt).as_str(),
        "select" | "with" | "from" | "values" | "table"
    )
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

    #[test]
    fn keywords() {
        assert_eq!(leading_keyword("  -- c\n /* d */ (SELECT 1)"), "select");
        assert!(is_row_returning("WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(is_row_returning("FROM 'x.parquet'"));
        assert!(!is_row_returning("CREATE TABLE t AS SELECT 1"));
        assert!(!is_row_returning("DESCRIBE t"));
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_literal("o'neil"), "'o''neil'");
    }
}
