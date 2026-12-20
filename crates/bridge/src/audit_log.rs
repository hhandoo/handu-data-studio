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
/// without repeats, or empty when it only reads. Only keywords are kept.
pub(crate) fn changing_kinds(sql: &str) -> String {
    const CHANGING: &[&str] = &[
        "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "REPLACE", "DROP", "TRUNCATE", "ALTER",
        "CREATE", "RENAME", "GRANT", "REVOKE", "COPY", "CALL", "EXEC", "EXECUTE", "DO", "LOAD",
        "ATTACH", "DETACH", "VACUUM", "REINDEX", "CLUSTER", "COMMENT", "SET", "LOCK",
    ];
    let mut kinds: Vec<String> = hds_file_engine::sql_text::split_statements(sql)
        .iter()
        .map(|s| hds_file_engine::sql_text::leading_keyword(s).to_ascii_uppercase())
        .filter(|k| CHANGING.contains(&k.as_str()))
        .collect();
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
    }
}
