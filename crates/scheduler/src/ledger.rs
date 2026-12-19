//! The durable scheduler state in `runtime.sqlite`: triggers, the scheduler
//! lease, the occurrence ledger and execution requests.
//!
//! - `occurrences` has `UNIQUE(trigger_id, occurrence_key)`, so an
//!   occurrence is recorded once however often it is computed.
//! - An occurrence, its execution request and the trigger's
//!   `last_evaluated_at` are written in **one** transaction: a crash between
//!   detecting an occurrence and queuing its run loses nothing and
//!   duplicates nothing.
//! - Every evaluation write first checks that the writer still holds the
//!   **lease** (a single row with an expiry), so two dispatchers can never
//!   both queue work.
//!
//! The database is opened through the backup-first migration engine
//! (`hds_metadata::migrate`), in WAL mode with a busy timeout.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use hds_metadata::{Migration, MigrationSet, open_and_migrate};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::policy::{Plan, TriggerDefinition};

/// Every table of `runtime.sqlite`, the scheduler's and the pipeline runs'.
pub static RUNTIME_MIGRATIONS: MigrationSet = MigrationSet {
    name: "runtime",
    migrations: &[
        Migration {
            version: 1,
            name: "scheduler ledger",
            sql: "
            CREATE TABLE scheduler_lease (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                holder TEXT NOT NULL,
                acquired_at TEXT NOT NULL,
                expires_at TEXT NOT NULL
            );
            CREATE TABLE triggers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                definition TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_evaluated_at TEXT
            );
            CREATE TABLE occurrences (
                id INTEGER PRIMARY KEY,
                trigger_id TEXT NOT NULL REFERENCES triggers(id),
                occurrence_key TEXT NOT NULL,
                scheduled_for TEXT NOT NULL,
                window_start TEXT,
                window_end TEXT,
                detected_at TEXT NOT NULL,
                decision TEXT NOT NULL CHECK (decision IN ('run', 'skipped')),
                reason TEXT NOT NULL,
                UNIQUE (trigger_id, occurrence_key)
            );
            CREATE INDEX occurrences_by_trigger ON occurrences (trigger_id, scheduled_for);
            CREATE TABLE execution_requests (
                id INTEGER PRIMARY KEY,
                occurrence_id INTEGER NOT NULL UNIQUE REFERENCES occurrences(id),
                trigger_id TEXT NOT NULL REFERENCES triggers(id),
                created_at TEXT NOT NULL,
                state TEXT NOT NULL DEFAULT 'queued'
                    CHECK (state IN ('queued', 'dispatched', 'succeeded', 'failed', 'cancelled'))
            );
            CREATE INDEX execution_requests_by_state ON execution_requests (state, id);
            CREATE TABLE scheduler_events (
                id INTEGER PRIMARY KEY,
                trigger_id TEXT REFERENCES triggers(id),
                at TEXT NOT NULL,
                kind TEXT NOT NULL,
                detail TEXT NOT NULL
            );
            CREATE INDEX scheduler_events_by_trigger ON scheduler_events (trigger_id, id);
        ",
        },
        // Pipeline snapshots and run history, written by `hds-runtime`. They
        // share this file so a run and the request that started it can be
        // updated in one transaction.
        Migration {
            version: 2,
            name: "pipeline runs",
            sql: "
            CREATE TABLE pipeline_snapshots (
                id INTEGER PRIMARY KEY,
                pipeline_id TEXT NOT NULL,
                version INTEGER NOT NULL,
                content_hash TEXT NOT NULL,
                document TEXT NOT NULL,
                published_at TEXT NOT NULL,
                UNIQUE (pipeline_id, version),
                UNIQUE (pipeline_id, content_hash)
            );
            CREATE TABLE pipeline_runs (
                id INTEGER PRIMARY KEY,
                snapshot_id INTEGER NOT NULL REFERENCES pipeline_snapshots(id),
                pipeline_id TEXT NOT NULL,
                resumed_from INTEGER REFERENCES pipeline_runs(id),
                request_id INTEGER REFERENCES execution_requests(id),
                started_by TEXT NOT NULL,
                started_at TEXT NOT NULL,
                finished_at TEXT,
                status TEXT NOT NULL CHECK (status IN
                    ('running', 'succeeded', 'failed', 'cancelled', 'interrupted')),
                message TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX pipeline_runs_by_pipeline ON pipeline_runs (pipeline_id, id);
            CREATE TABLE activity_runs (
                id INTEGER PRIMARY KEY,
                run_id INTEGER NOT NULL REFERENCES pipeline_runs(id),
                activity_id TEXT NOT NULL,
                attempt INTEGER NOT NULL,
                status TEXT NOT NULL,
                started_at TEXT NOT NULL,
                finished_at TEXT,
                message TEXT NOT NULL DEFAULT '',
                output TEXT NOT NULL DEFAULT 'null',
                UNIQUE (run_id, activity_id, attempt)
            );
            CREATE INDEX activity_runs_by_run ON activity_runs (run_id, id);
        ",
        },
    ],
};

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error(transparent)]
    Metadata(#[from] hds_metadata::MetadataError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("trigger definition is not valid: {0}")]
    Definition(#[from] serde_json::Error),
    #[error("stored time \"{0}\" is not valid")]
    Time(String),
    #[error("no trigger \"{0}\"")]
    NoTrigger(String),
    #[error("the scheduler lease is held by another process")]
    LeaseLost,
}

pub type LedgerResult<T> = Result<T, LedgerError>;

/// Fixed-width UTC text, so string order is time order.
pub fn fmt_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn parse_time(s: &str) -> LedgerResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| LedgerError::Time(s.to_string()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct TriggerRow {
    pub id: String,
    pub name: String,
    pub definition: TriggerDefinition,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_evaluated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub holder: String,
    pub acquired_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccurrenceRow {
    pub trigger_id: String,
    pub key: String,
    pub scheduled_for: DateTime<Utc>,
    pub detected_at: DateTime<Utc>,
    /// `run` or `skipped`.
    pub decision: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRow {
    pub id: i64,
    pub trigger_id: String,
    pub occurrence_key: String,
    pub scheduled_for: DateTime<Utc>,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub trigger_id: Option<String>,
    pub at: DateTime<Utc>,
    pub kind: String,
    pub detail: String,
}

/// What one committed evaluation wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    /// Keys of occurrences newly queued to run.
    pub queued: Vec<String>,
    /// Occurrences that were already in the ledger.
    pub duplicates: usize,
}

pub struct Ledger {
    conn: Connection,
}

impl Ledger {
    /// Open (creating or migrating) `runtime.sqlite`. Pending migrations of
    /// an existing database are preceded by a backup in `backup_dir`.
    pub fn open(path: &Path, backup_dir: &Path) -> LedgerResult<Self> {
        let (conn, _) = open_and_migrate(path, &RUNTIME_MIGRATIONS, backup_dir)?;
        Ok(Self { conn })
    }

    // ---- triggers ------------------------------------------------------------------

    /// Create or update a trigger. Updating keeps its evaluation progress, so
    /// changing a schedule never re-runs occurrences that were already decided.
    pub fn upsert_trigger(
        &self,
        id: &str,
        name: &str,
        def: &TriggerDefinition,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> LedgerResult<()> {
        let json = serde_json::to_string(def)?;
        let now = fmt_time(now);
        self.conn.execute(
            "INSERT INTO triggers (id, name, definition, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (id) DO UPDATE SET name = ?2, definition = ?3, enabled = ?4, updated_at = ?5",
            params![id, name, json, enabled, now],
        )?;
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool, now: DateTime<Utc>) -> LedgerResult<()> {
        let n = self.conn.execute(
            "UPDATE triggers SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, enabled, fmt_time(now)],
        )?;
        if n == 0 {
            return Err(LedgerError::NoTrigger(id.to_string()));
        }
        Ok(())
    }

    pub fn triggers(&self, enabled_only: bool) -> LedgerResult<Vec<TriggerRow>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, definition, enabled, created_at, last_evaluated_at FROM triggers
             WHERE ?1 = 0 OR enabled = 1 ORDER BY id",
        )?;
        let rows = st.query_map(params![enabled_only], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, def, enabled, created, last) = row?;
            out.push(TriggerRow {
                id,
                name,
                definition: serde_json::from_str(&def)?,
                enabled,
                created_at: parse_time(&created)?,
                last_evaluated_at: last.as_deref().map(parse_time).transpose()?,
            });
        }
        Ok(out)
    }

    pub fn trigger(&self, id: &str) -> LedgerResult<TriggerRow> {
        self.triggers(false)?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| LedgerError::NoTrigger(id.to_string()))
    }

    // ---- lease ---------------------------------------------------------------------

    /// Take or renew the lease for `holder` until `now + ttl`. Fails (false)
    /// while another holder's lease has not expired.
    pub fn acquire_lease(
        &mut self,
        holder: &str,
        now: DateTime<Utc>,
        ttl: Duration,
    ) -> LedgerResult<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(String, String, String)> = tx
            .query_row(
                "SELECT holder, acquired_at, expires_at FROM scheduler_lease WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let acquired_at = match &current {
            Some((h, acquired, expires)) => {
                if h != holder && parse_time(expires)? > now {
                    return Ok(false);
                }
                if h == holder {
                    acquired.clone()
                } else {
                    fmt_time(now)
                }
            }
            None => fmt_time(now),
        };
        tx.execute(
            "INSERT INTO scheduler_lease (id, holder, acquired_at, expires_at) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET holder = ?1, acquired_at = ?2, expires_at = ?3",
            params![holder, acquired_at, fmt_time(now + ttl)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Give the lease up (on clean shutdown) so another process can take it
    /// at once.
    pub fn release_lease(&self, holder: &str) -> LedgerResult<()> {
        self.conn.execute(
            "DELETE FROM scheduler_lease WHERE id = 1 AND holder = ?1",
            params![holder],
        )?;
        Ok(())
    }

    pub fn lease(&self) -> LedgerResult<Option<Lease>> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT holder, acquired_at, expires_at FROM scheduler_lease WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(holder, a, e)| {
            Ok(Lease {
                holder,
                acquired_at: parse_time(&a)?,
                expires_at: parse_time(&e)?,
            })
        })
        .transpose()
    }

    // ---- evaluation ---------------------------------------------------------------

    /// Record an evaluation of `trigger_id` atomically: occurrences to run
    /// (with their execution requests), skipped ones, a summary event, and
    /// the new `last_evaluated_at`. Refused unless `holder` holds an
    /// unexpired lease.
    pub fn commit_plan(
        &mut self,
        holder: &str,
        trigger_id: &str,
        plan: &Plan,
        now: DateTime<Utc>,
    ) -> LedgerResult<Committed> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lease: Option<(String, String)> = tx
            .query_row(
                "SELECT holder, expires_at FROM scheduler_lease WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match lease {
            Some((h, expires)) if h == holder && parse_time(&expires)? > now => {}
            _ => return Err(LedgerError::LeaseLost),
        }
        let detected = fmt_time(now);
        let mut out = Committed::default();
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO occurrences
                 (trigger_id, occurrence_key, scheduled_for, window_start, window_end, detected_at, decision, reason)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            let mut request = tx.prepare(
                "INSERT INTO execution_requests (occurrence_id, trigger_id, created_at) VALUES (?1, ?2, ?3)",
            )?;
            for (i, o) in plan.run.iter().enumerate() {
                let reason = if i < plan.missed_runs {
                    "missed; run by the missed-run policy"
                } else {
                    "due"
                };
                let n = insert.execute(params![
                    trigger_id,
                    o.key,
                    fmt_time(o.scheduled_for),
                    o.window.map(|w| fmt_time(w.0)),
                    o.window.map(|w| fmt_time(w.1)),
                    detected,
                    "run",
                    reason,
                ])?;
                if n == 0 {
                    out.duplicates += 1;
                    continue;
                }
                request.execute(params![tx.last_insert_rowid(), trigger_id, detected])?;
                out.queued.push(o.key.clone());
            }
            for o in &plan.skipped {
                let n = insert.execute(params![
                    trigger_id,
                    o.key,
                    fmt_time(o.scheduled_for),
                    o.window.map(|w| fmt_time(w.0)),
                    o.window.map(|w| fmt_time(w.1)),
                    detected,
                    "skipped",
                    "missed; skipped by the missed-run policy",
                ])?;
                if n == 0 {
                    out.duplicates += 1;
                }
            }
        }
        if let Some((first, last)) = plan.skipped_range {
            tx.execute(
                "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (?1, ?2, 'missed_skipped', ?3)",
                params![
                    trigger_id,
                    detected,
                    format!(
                        "{} missed occurrence(s) between {} and {} skipped by the missed-run policy",
                        plan.skipped_total,
                        fmt_time(first),
                        fmt_time(last)
                    )
                ],
            )?;
        }
        let n = tx.execute(
            "UPDATE triggers SET last_evaluated_at = ?2
             WHERE id = ?1 AND (last_evaluated_at IS NULL OR last_evaluated_at < ?2)",
            params![trigger_id, fmt_time(plan.evaluated_until)],
        )?;
        if n == 0
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM triggers WHERE id = ?1)",
                params![trigger_id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(LedgerError::NoTrigger(trigger_id.to_string()));
        }
        tx.commit()?;
        Ok(out)
    }

    /// Record a notable scheduler event (clock change, invalid definition, …).
    pub fn record_event(
        &self,
        trigger_id: Option<&str>,
        kind: &str,
        detail: &str,
        now: DateTime<Utc>,
    ) -> LedgerResult<()> {
        self.conn.execute(
            "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (?1, ?2, ?3, ?4)",
            params![trigger_id, fmt_time(now), kind, detail],
        )?;
        Ok(())
    }

    // ---- reading -----------------------------------------------------------------

    /// The trigger's most recent occurrences, newest first.
    pub fn occurrences(&self, trigger_id: &str, limit: usize) -> LedgerResult<Vec<OccurrenceRow>> {
        let mut st = self.conn.prepare(
            "SELECT trigger_id, occurrence_key, scheduled_for, detected_at, decision, reason FROM occurrences
             WHERE trigger_id = ?1 ORDER BY scheduled_for DESC, id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![trigger_id, limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (trigger_id, key, s, d, decision, reason) = row?;
            out.push(OccurrenceRow {
                trigger_id,
                key,
                scheduled_for: parse_time(&s)?,
                detected_at: parse_time(&d)?,
                decision,
                reason,
            });
        }
        Ok(out)
    }

    /// Execution requests in `state`, oldest first.
    pub fn requests(&self, state: &str, limit: usize) -> LedgerResult<Vec<RequestRow>> {
        let mut st = self.conn.prepare(
            "SELECT r.id, r.trigger_id, o.occurrence_key, o.scheduled_for, r.state
             FROM execution_requests r JOIN occurrences o ON o.id = r.occurrence_id
             WHERE r.state = ?1 ORDER BY r.id LIMIT ?2",
        )?;
        let rows = st.query_map(params![state, limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, trigger_id, occurrence_key, s, state) = row?;
            out.push(RequestRow {
                id,
                trigger_id,
                occurrence_key,
                scheduled_for: parse_time(&s)?,
                state,
            });
        }
        Ok(out)
    }

    /// Move a request from `from` to `to` state. Returns false if it was not
    /// in `from` (another worker took it, or it was already finished).
    pub fn transition_request(&self, id: i64, from: &str, to: &str) -> LedgerResult<bool> {
        let n = self.conn.execute(
            "UPDATE execution_requests SET state = ?3 WHERE id = ?1 AND state = ?2",
            params![id, from, to],
        )?;
        Ok(n == 1)
    }

    pub fn events(&self, trigger_id: Option<&str>, limit: usize) -> LedgerResult<Vec<EventRow>> {
        let mut st = self.conn.prepare(
            "SELECT trigger_id, at, kind, detail FROM scheduler_events
             WHERE ?1 IS NULL OR trigger_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![trigger_id, limit as i64], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (trigger_id, at, kind, detail) = row?;
            out.push(EventRow {
                trigger_id,
                at: parse_time(&at)?,
                kind,
                detail,
            });
        }
        Ok(out)
    }
}
