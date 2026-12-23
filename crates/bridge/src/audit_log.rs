//! Writing the audit log from bridge calls (see `hds_metadata::audit`).
//!
//! Entries name what was done and to what: never SQL text, values, paths of
//! secrets, passwords or tokens. A failure to write an entry is logged as a
//! warning and does not change the result of the call it describes.

use crate::state;
use hds_metadata::{AuditEvent, AuditOutcome};

pub(crate) fn write(event: AuditEvent) {
    let Ok(st) = state::get() else {
        return;
    };
    if let Err(e) = st.store.lock().audit(&event) {
        tracing::warn!(error = %e, category = %event.category, "could not write the audit log");
    }
}

/// Record `result` of an action and hand it back unchanged.
pub(crate) fn record<T>(
    category: &str,
    action: &str,
    target: &str,
    detail: impl Into<String>,
    result: anyhow::Result<T>,
) -> anyhow::Result<T> {
    let outcome = if result.is_ok() {
        AuditOutcome::Ok
    } else {
        AuditOutcome::Failed
    };
    write(
        AuditEvent::new(category, action, target)
            .outcome(outcome)
            .detail(detail),
    );
    result
}

/// A connection's name for the log, or its id when it has none (any more).
pub(crate) fn connection_name(id: &str) -> String {
    state::get()
        .ok()
        .and_then(|st| st.store.lock().get_connection(id).ok().map(|c| c.name))
        .unwrap_or_else(|| id.to_string())
}

/// The last part of a path, for the log.
pub(crate) fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A URL without any user name, password or token, query or fragment.
pub(crate) fn redact_url(url: &str) -> String {
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (format!("{s}://"), r),
        None => (String::new(), url),
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let path = path.split(['?', '#']).next().unwrap_or("");
    format!("{scheme}{host}{path}")
}

/// The kinds of data- or structure-changing statements in `sql`, sorted and
/// without repeats, or empty when it only reads. Only keywords from a fixed
/// list are kept.
///
/// The text is read with the lexical rules of every engine (DuckDB,
/// PostgreSQL, MySQL/MariaDB, SQLite), and the kinds of all readings are
/// kept: whichever engine runs it, a statement that one set of rules would
/// hide behind a comment or a quote still gets an entry. A statement counts
/// as reading only when its first keyword is known to read and nothing in it
/// changes data (a data-changing `WITH`, `EXPLAIN ANALYZE`, `SELECT … INTO`);
/// every other statement is recorded by its first keyword (inside MySQL's
/// `/*!…*/` code too) when that is one of [`STATEMENT_KEYWORDS`], and as
/// `OTHER` otherwise, so a word that is not a keyword (text pasted by
/// mistake) never reaches the log.
/// First keywords of statements that change data, structure, settings or
/// state, across DuckDB, PostgreSQL, MySQL/MariaDB and SQLite: the only
/// words [`changing_kinds`] writes to the log as they are.
const STATEMENT_KEYWORDS: &[&str] = &[
    "alter",
    "analyse",
    "analyze",
    "attach",
    "backup",
    "binlog",
    "cache",
    "call",
    "change",
    "checkpoint",
    "checksum",
    "close",
    "cluster",
    "comment",
    "copy",
    "create",
    "deallocate",
    "declare",
    "delete",
    "detach",
    "discard",
    "do",
    "drop",
    "execute",
    "export",
    "fetch",
    "flush",
    "force",
    "get",
    "grant",
    "handler",
    "import",
    "insert",
    "install",
    "kill",
    "listen",
    "load",
    "lock",
    "merge",
    "move",
    "notify",
    "optimize",
    "pragma",
    "prepare",
    "purge",
    "reassign",
    "refresh",
    "reindex",
    "rename",
    "repair",
    "replace",
    "reset",
    "restart",
    "revoke",
    "security",
    "set",
    "shutdown",
    "signal",
    "resignal",
    "truncate",
    "uninstall",
    "unlisten",
    "unlock",
    "update",
    "upsert",
    "vacuum",
    "xa",
];

pub(crate) fn changing_kinds(sql: &str) -> String {
    use hds_file_engine::sql_text::{leading_keyword_in, split_statements_in, words_in, Dialect};
    const READS: &[&str] = &[
        "select",
        "with",
        "values",
        "table",
        "from",
        "show",
        "describe",
        "desc",
        "explain",
        "use",
        "begin",
        "start",
        "commit",
        "end",
        "rollback",
        "abort",
        "savepoint",
        "release",
        "summarize",
    ];
    const CHANGES: &[&str] = &["insert", "update", "delete", "merge"];
    let mut kinds: Vec<String> = Vec::new();
    for dialect in [
        Dialect::DuckDb,
        Dialect::Postgres,
        Dialect::MySql,
        Dialect::Sqlite,
    ] {
        for stmt in split_statements_in(sql, dialect) {
            let kw = leading_keyword_in(&stmt, dialect);
            let words = words_in(&stmt, dialect);
            let named = |w: &str| {
                let w = w.to_ascii_lowercase();
                if STATEMENT_KEYWORDS.contains(&w.as_str()) || READS.contains(&w.as_str()) {
                    w.to_ascii_uppercase()
                } else {
                    "OTHER".to_string()
                }
            };
            let kind = match kw.as_str() {
                // MySQL's `/*!…*/` code: its first word, if it has one.
                "" => words
                    .first()
                    .map_or_else(|| "OTHER".to_string(), |w| named(w)),
                "with" if words.iter().any(|w| CHANGES.contains(&w.as_str())) => "WITH".into(),
                "explain" if words.iter().any(|w| w == "analyze" || w == "analyse") => {
                    "EXPLAIN ANALYZE".into()
                }
                "select" if words.iter().any(|w| w == "into") => "SELECT INTO".into(),
                k if READS.contains(&k) => continue,
                k => named(k),
            };
            kinds.push(kind);
        }
    }
    kinds.sort();
    kinds.dedup();
    kinds.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_lose_credentials() {
        assert_eq!(
            redact_url("https://user:ghp_secret@github.com/acme/repo.git?x=1#y"),
            "https://github.com/acme/repo.git"
        );
        assert_eq!(redact_url("/srv/git/repo.git"), "/srv/git/repo.git");
        assert_eq!(file_name("/home/a/exports/conns.hdsx"), "conns.hdsx");
    }

    #[test]
    fn only_statement_kinds_are_kept() {
        assert_eq!(changing_kinds("SELECT 1; select 2"), "");
        assert_eq!(
            changing_kinds("delete from t where secret = 'x'; DROP TABLE u; delete from v"),
            "DELETE, DROP"
        );
        // A leading word that is not a statement keyword (text pasted by
        // mistake, a word inside `/*!…*/`) is never logged.
        for sql in [
            "Hunter2 is the password",
            "/*!hunter2 */",
            "/*!50000 Hunter2 */",
            "customers_2026; DROP TABLE t",
        ] {
            let kinds = changing_kinds(sql);
            assert!(
                !kinds.to_ascii_lowercase().contains("hunter"),
                "{sql}: {kinds}"
            );
            assert!(
                !kinds.to_ascii_lowercase().contains("customers"),
                "{sql}: {kinds}"
            );
            assert!(kinds.split(", ").any(|k| k == "OTHER"), "{sql}: {kinds}");
        }
        assert_eq!(changing_kinds("Hunter2 is the password"), "OTHER");
        assert_eq!(
            changing_kinds("vacuum; grant all on t to u"),
            "GRANT, VACUUM"
        );
    }

    /// F55: the kinds are read the way every engine reads the text, so a
    /// statement one engine hides from another still gets an entry.
    #[test]
    fn changes_hidden_by_lexical_differences_are_recorded() {
        for (sql, kind) in [
            // MySQL: backslash escapes end the string early.
            ("SELECT 'x\\''; DELETE FROM orders; -- '", "DELETE"),
            // MySQL and MariaDB run executable comments.
            ("/*!50000 DROP TABLE t */", "DROP"),
            ("SELECT 1 /*M! ; DROP TABLE t */", "DROP"),
            // DuckDB and PostgreSQL end -- comments at a carriage return.
            ("SELECT 1 --\r; DROP TABLE t", "DROP"),
            // Statements that change data behind a reading keyword.
            (
                "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
                "WITH",
            ),
            ("EXPLAIN ANALYZE DELETE FROM t", "EXPLAIN ANALYZE"),
            ("SELECT * INTO new_table FROM t", "SELECT INTO"),
            ("PREPARE p AS DELETE FROM t", "PREPARE"),
        ] {
            let kinds = changing_kinds(sql);
            assert!(
                kinds.split(", ").any(|k| k == kind),
                "{sql:?}: {kinds:?} lacks {kind}"
            );
        }
        for sql in [
            "SELECT 1; select 2",
            "SHOW TABLES",
            "EXPLAIN SELECT 1",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "DESCRIBE t",
            "SELECT 'DELETE FROM t'",
        ] {
            assert_eq!(changing_kinds(sql), "", "{sql}");
        }
    }
}
