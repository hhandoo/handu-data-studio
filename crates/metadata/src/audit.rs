//! The audit log: an append-only record, kept per computer in `app.sqlite`,
//! of the consequential things done in the app (connections changed, data
//! changed, Git pushed, schedules saved, approvals and trust given, updates
//! installed, network settings changed).
//!
//! An entry names what was done, to what and how it ended. It never holds SQL
//! text, data values, passwords, tokens or connection settings: callers pass
//! kinds and names, and every field is bounded and stripped of control
//! characters here.
//!
//! Each entry stores the SHA-256 of the previous entry and its own, so
//! [`AppStore::audit_verify`] finds an entry that was edited, inserted or
//! removed in the middle. The table also refuses `UPDATE` and `DELETE`. This
//! catches corruption and edits by tools that do not know the chain; it does
//! not stop someone who controls this user account from rewriting the whole
//! chain, or from cutting entries off its end.

use crate::app_store::AppStore;
use crate::error::MetadataResult;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The hash before the first entry.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

const MAX_FIELD_CHARS: usize = 200;
const MAX_DETAIL_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    Refused,
    Failed,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

/// What a caller records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    /// `connections`, `sql`, `git`, `schedules`, `quality`, `notebooks`,
    /// `warehouse`, `updates`, `settings`, `projects`.
    pub category: String,
    /// What was done, in a few words: `saved`, `deleted`, `pushed`.
    pub action: String,
    /// What it was done to, by name: a connection, a branch, a file.
    pub target: String,
    pub outcome: AuditOutcome,
    /// A short, secret-free note: kinds of statement, a commit id.
    pub detail: String,
    /// Who did it: `app` for the person at the computer, or the schedule.
    pub actor: String,
}

impl AuditEvent {
    pub fn new(category: &str, action: &str, target: &str) -> Self {
        Self {
            category: category.into(),
            action: action.into(),
            target: target.into(),
            outcome: AuditOutcome::Ok,
            detail: String::new(),
            actor: "app".into(),
        }
    }

    pub fn outcome(mut self, outcome: AuditOutcome) -> Self {
        self.outcome = outcome;
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = actor.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub occurred_at: String,
    pub category: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    pub detail: String,
    pub actor: String,
    pub hash: String,
}

/// Which entries to list: newest first, `before_id` pages back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    pub category: Option<String>,
    /// Matched against action, target and detail, case-insensitively.
    pub text: Option<String>,
    pub before_id: Option<i64>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditVerification {
    pub entries: u64,
    /// The first entry whose chain does not hold, if any.
    pub first_broken_id: Option<i64>,
}

/// Bounded, single-line text: control characters (line breaks, escapes,
/// direction overrides) become spaces, so an entry reads as one line.
fn clean(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .map(|c| {
            if c.is_control()
                || ('\u{202a}'..='\u{202e}').contains(&c)
                || ('\u{2066}'..='\u{2069}').contains(&c)
            {
                ' '
            } else {
                c
            }
        })
        .take(max)
        .collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out.trim().to_string()
}

fn entry_hash(prev: &str, id: i64, fields: [&str; 7]) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(id.to_le_bytes());
    for f in fields {
        // Length-prefixed, so no two different entries hash alike.
        h.update((f.len() as u64).to_le_bytes());
        h.update(f.as_bytes());
    }
    hex::encode(h.finalize())
}

impl AppStore {
    /// Append an entry and return its id. Safe to call from two processes:
    /// the read of the last hash and the insert share one write transaction.
    pub fn audit(&mut self, event: &AuditEvent) -> MetadataResult<i64> {
        let category = clean(&event.category, 40);
        let action = clean(&event.action, MAX_FIELD_CHARS);
        let target = clean(&event.target, MAX_FIELD_CHARS);
        let outcome = event.outcome.as_str();
        let detail = clean(&event.detail, MAX_DETAIL_CHARS);
        let actor = clean(&event.actor, MAX_FIELD_CHARS);
        let occurred_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<(i64, String)> = tx
            .query_row(
                "SELECT id, hash FROM audit_log ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (id, prev) = match last {
            Some((id, hash)) => (id + 1, hash),
            None => (1, GENESIS.to_string()),
        };
        let hash = entry_hash(
            &prev,
            id,
            [
                &occurred_at,
                &category,
                &action,
                &target,
                outcome,
                &detail,
                &actor,
            ],
        );
        tx.execute(
            "INSERT INTO audit_log (id, occurred_at, category, action, target, outcome, detail, actor, prev_hash, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![id, occurred_at, category, action, target, outcome, detail, actor, prev, hash],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn audit_list(&self, filter: &AuditFilter) -> MetadataResult<Vec<AuditEntry>> {
        let limit = filter.limit.clamp(1, 1000);
        let text = filter
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| {
                format!(
                    "%{}%",
                    t.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
        let mut stmt = self.conn.prepare(
            "SELECT id, occurred_at, category, action, target, outcome, detail, actor, hash
             FROM audit_log
             WHERE (?1 IS NULL OR category = ?1)
               AND (?2 IS NULL OR action LIKE ?2 ESCAPE '\\' OR target LIKE ?2 ESCAPE '\\' OR detail LIKE ?2 ESCAPE '\\')
               AND (?3 IS NULL OR id < ?3)
             ORDER BY id DESC LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(
                params![filter.category, text, filter.before_id, limit],
                |r| {
                    Ok(AuditEntry {
                        id: r.get(0)?,
                        occurred_at: r.get(1)?,
                        category: r.get(2)?,
                        action: r.get(3)?,
                        target: r.get(4)?,
                        outcome: r.get(5)?,
                        detail: r.get(6)?,
                        actor: r.get(7)?,
                        hash: r.get(8)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Walk the whole chain from the first entry.
    pub fn audit_verify(&self) -> MetadataResult<AuditVerification> {
        let mut stmt = self.conn.prepare(
            "SELECT id, occurred_at, category, action, target, outcome, detail, actor, prev_hash, hash
             FROM audit_log ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        let mut prev = GENESIS.to_string();
        let mut expected_id = 1i64;
        let mut entries = 0u64;
        while let Some(r) = rows.next()? {
            entries += 1;
            let id: i64 = r.get(0)?;
            let fields: [String; 7] = [
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ];
            let stored_prev: String = r.get(8)?;
            let stored: String = r.get(9)?;
            let computed = entry_hash(&prev, id, fields.each_ref().map(String::as_str));
            if id != expected_id || stored_prev != prev || stored != computed {
                return Ok(AuditVerification {
                    entries,
                    first_broken_id: Some(id),
                });
            }
            prev = stored;
            expected_id = id + 1;
        }
        Ok(AuditVerification {
            entries,
            first_broken_id: None,
        })
    }

    /// Every entry, oldest first, as JSON Lines (for export).
    pub fn audit_export_jsonl(&self, out: &mut dyn std::io::Write) -> MetadataResult<u64> {
        let mut stmt = self.conn.prepare(
            "SELECT id, occurred_at, category, action, target, outcome, detail, actor, hash
             FROM audit_log ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        let mut n = 0u64;
        while let Some(r) = rows.next()? {
            let e = AuditEntry {
                id: r.get(0)?,
                occurred_at: r.get(1)?,
                category: r.get(2)?,
                action: r.get(3)?,
                target: r.get(4)?,
                outcome: r.get(5)?,
                detail: r.get(6)?,
                actor: r.get(7)?,
                hash: r.get(8)?,
            };
            serde_json::to_writer(&mut *out, &e)?;
            out.write_all(b"\n")
                .map_err(|e| crate::error::MetadataError::io("audit export", e))?;
            n += 1;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn store(dir: &std::path::Path) -> AppStore {
        AppStore::open(&dir.join("app.sqlite"), dir)
            .expect("open")
            .0
    }

    #[test]
    fn entries_chain_and_list_newest_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut s = store(dir.path());
        assert_eq!(
            s.audit_verify().expect("verify"),
            AuditVerification {
                entries: 0,
                first_broken_id: None
            }
        );
        s.audit(
            &AuditEvent::new("connections", "saved", "Sales DB").detail("read-only turned off"),
        )
        .expect("a");
        s.audit(
            &AuditEvent::new("sql", "ran data-changing statements", "Sales DB")
                .detail("DELETE")
                .outcome(AuditOutcome::Failed),
        )
        .expect("b");
        s.audit(&AuditEvent::new("git", "pushed", "main").detail("3 commits"))
            .expect("c");
        let all = s
            .audit_list(&AuditFilter {
                limit: 10,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(all.iter().map(|e| e.id).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(all[1].outcome, "failed");
        let sql = s
            .audit_list(&AuditFilter {
                category: Some("sql".into()),
                limit: 10,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(sql.len(), 1);
        let found = s
            .audit_list(&AuditFilter {
                text: Some("READ-ONLY".into()),
                limit: 10,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(found.iter().map(|e| e.id).collect::<Vec<_>>(), [1]);
        let wildcard = s
            .audit_list(&AuditFilter {
                text: Some("%".into()),
                limit: 10,
                ..Default::default()
            })
            .expect("list");
        assert!(wildcard.is_empty(), "% is matched literally");
        let page = s
            .audit_list(&AuditFilter {
                before_id: Some(3),
                limit: 1,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(page[0].id, 2);
        assert_eq!(
            s.audit_verify().expect("verify"),
            AuditVerification {
                entries: 3,
                first_broken_id: None
            }
        );
        let mut out = Vec::new();
        assert_eq!(s.audit_export_jsonl(&mut out).expect("export"), 3);
        let first: AuditEntry = serde_json::from_str(
            std::str::from_utf8(&out)
                .expect("utf8")
                .lines()
                .next()
                .expect("line"),
        )
        .expect("json");
        assert_eq!(first.target, "Sales DB");
    }

    #[test]
    fn the_log_cannot_be_changed_and_tampering_is_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.sqlite");
        {
            let mut s = store(dir.path());
            for t in ["a", "b", "c"] {
                s.audit(&AuditEvent::new("settings", "changed", t))
                    .expect("audit");
            }
            let e = s
                .connection()
                .execute("UPDATE audit_log SET target = 'x' WHERE id = 2", [])
                .expect_err("append-only");
            assert!(e.to_string().contains("append-only"));
            assert!(s.connection().execute("DELETE FROM audit_log", []).is_err());
        }
        // A tool that drops the guard and edits an entry is caught.
        let c = Connection::open(&path).expect("open");
        c.execute_batch(
            "DROP TRIGGER audit_log_no_update;
             UPDATE audit_log SET target = 'edited' WHERE id = 2;",
        )
        .expect("tamper");
        drop(c);
        let s = store(dir.path());
        assert_eq!(s.audit_verify().expect("verify").first_broken_id, Some(2));
    }

    #[test]
    fn a_removed_entry_is_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.sqlite");
        {
            let mut s = store(dir.path());
            for t in ["a", "b", "c"] {
                s.audit(&AuditEvent::new("settings", "changed", t))
                    .expect("audit");
            }
        }
        let c = Connection::open(&path).expect("open");
        c.execute_batch(
            "DROP TRIGGER audit_log_no_delete;
             DELETE FROM audit_log WHERE id = 2;",
        )
        .expect("tamper");
        drop(c);
        assert_eq!(
            store(dir.path())
                .audit_verify()
                .expect("verify")
                .first_broken_id,
            Some(3)
        );
    }

    #[test]
    fn fields_are_one_bounded_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut s = store(dir.path());
        let long = "x".repeat(2000);
        s.audit(&AuditEvent::new("sql", "ran\nDROP TABLE fake;", "db\u{202e}gpj.exe").detail(long))
            .expect("audit");
        let e = &s
            .audit_list(&AuditFilter {
                limit: 1,
                ..Default::default()
            })
            .expect("list")[0];
        assert!(!e.action.contains('\n'));
        assert!(!e.target.contains('\u{202e}'));
        assert_eq!(e.detail.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(e.detail.ends_with('…'));
    }

    #[test]
    fn upgrading_from_version_2_keeps_connections_and_preferences() {
        use crate::migrate::{MigrationSet, open_and_migrate};
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.sqlite");
        let v2 = MigrationSet {
            name: "app",
            migrations: &crate::app_store::APP_MIGRATIONS.migrations[..2],
        };
        {
            let (c, _) = open_and_migrate(&path, &v2, dir.path()).expect("v2");
            c.execute(
                "INSERT INTO preferences (key, value, updated_at) VALUES ('theme', '\"dark\"', 'now')",
                [],
            )
            .expect("pref");
            c.execute(
                "INSERT INTO connections (id, name, driver, config, created_at, updated_at)
                 VALUES ('c1', 'Sales', 'postgres', '{}', 'now', 'now')",
                [],
            )
            .expect("connection");
        }
        let (mut s, report) = AppStore::open(&path, &dir.path().join("backups")).expect("upgrade");
        assert_eq!((report.from_version, report.to_version), (2, 3));
        assert!(report.backup_path.is_some());
        assert_eq!(
            s.get_pref::<String>("theme").expect("pref").as_deref(),
            Some("dark")
        );
        let name: String = s
            .connection()
            .query_row("SELECT name FROM connections WHERE id = 'c1'", [], |r| {
                r.get(0)
            })
            .expect("kept");
        assert_eq!(name, "Sales");
        s.audit(&AuditEvent::new("settings", "changed", "theme"))
            .expect("audit works");
    }
}
