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
        // What a trigger starts (a pinned pipeline version), and removal
        // that keeps the trigger's history.
        Migration {
            version: 3,
            name: "trigger targets",
            sql: "
            ALTER TABLE triggers ADD COLUMN deleted_at TEXT;
            CREATE TABLE trigger_targets (
                trigger_id TEXT PRIMARY KEY REFERENCES triggers(id),
                kind TEXT NOT NULL CHECK (kind IN ('pipeline')),
                pipeline_id TEXT NOT NULL,
                snapshot_id INTEGER NOT NULL REFERENCES pipeline_snapshots(id),
                project_path TEXT NOT NULL,
                max_concurrent INTEGER NOT NULL DEFAULT 1 CHECK (max_concurrent BETWEEN 1 AND 16)
            );
        ",
        },
        // Which process carries out a run (the app or the background
        // runtime), so one process never takes another's live run for a
        // crashed one.
        Migration {
            version: 4,
            name: "run hosts",
            sql: "
            ALTER TABLE pipeline_runs ADD COLUMN host TEXT;
            CREATE INDEX pipeline_runs_running ON pipeline_runs (status) WHERE status = 'running';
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

/// A custom event raised by name (ADR-0044).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaisedEvent {
    pub id: i64,
    pub at: DateTime<Utc>,
    /// Where it was raised from, such as "from the app".
    pub source: String,
}

/// What one committed evaluation wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    /// Keys of occurrences newly queued to run.
    pub queued: Vec<String>,
    /// Occurrences that were already in the ledger.
    pub duplicates: usize,
}

/// An event the runtime detected for an event trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedEvent {
    /// Stable identity within the trigger (`start:…`, `run:…`, `file:…`).
    pub key: String,
    /// When the event happened.
    pub at: DateTime<Utc>,
    /// Queue a run (true) or record it as skipped.
    pub run: bool,
    pub reason: String,
}

/// A finished pipeline run, for upstream-completion triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedRun {
    pub id: i64,
    pub status: String,
    pub finished_at: DateTime<Utc>,
    /// Started by a trigger (it has an execution request).
    pub by_trigger: bool,
}

/// What a trigger starts: a pinned (published) version of a pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRow {
    pub pipeline_id: String,
    /// The published snapshot the trigger runs (`pipeline_snapshots.id`).
    pub snapshot_id: i64,
    /// The project folder the pipeline belongs to (recipes are read from it).
    pub project_path: String,
    /// Most runs of this trigger at once (1–16).
    pub max_concurrent: u32,
}

/// One line of a trigger's history: an occurrence, what was decided, and
/// the request and run it led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub key: String,
    pub scheduled_for: DateTime<Utc>,
    pub detected_at: DateTime<Utc>,
    /// `run` or `skipped`.
    pub decision: String,
    pub reason: String,
    pub request_id: Option<i64>,
    /// `queued`, `dispatched`, `succeeded`, `failed` or `cancelled`.
    pub request_state: Option<String>,
    pub run_id: Option<i64>,
    pub run_status: Option<String>,
    pub run_message: Option<String>,
    pub run_started_at: Option<DateTime<Utc>>,
    pub run_finished_at: Option<DateTime<Utc>>,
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

    /// Create or update a trigger and what it starts, in one transaction.
    pub fn save_trigger(
        &mut self,
        id: &str,
        name: &str,
        def: &TriggerDefinition,
        enabled: bool,
        target: &TargetRow,
        now: DateTime<Utc>,
    ) -> LedgerResult<()> {
        let json = serde_json::to_string(def)?;
        let at = fmt_time(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM triggers WHERE id = ?1 AND deleted_at IS NOT NULL)",
            params![id],
            |r| r.get(0),
        )?;
        if deleted {
            return Err(LedgerError::NoTrigger(id.to_string()));
        }
        tx.execute(
            "INSERT INTO triggers (id, name, definition, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (id) DO UPDATE SET name = ?2, definition = ?3, enabled = ?4, updated_at = ?5",
            params![id, name, json, enabled, at],
        )?;
        tx.execute(
            "INSERT INTO trigger_targets (trigger_id, kind, pipeline_id, snapshot_id, project_path, max_concurrent)
             VALUES (?1, 'pipeline', ?2, ?3, ?4, ?5)
             ON CONFLICT (trigger_id) DO UPDATE SET
                 pipeline_id = ?2, snapshot_id = ?3, project_path = ?4, max_concurrent = ?5",
            params![
                id,
                target.pipeline_id,
                target.snapshot_id,
                target.project_path,
                target.max_concurrent.clamp(1, 16)
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// What `trigger_id` starts, if it was saved with a target.
    pub fn target(&self, trigger_id: &str) -> LedgerResult<Option<TargetRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT pipeline_id, snapshot_id, project_path, max_concurrent FROM trigger_targets
                 WHERE trigger_id = ?1",
                params![trigger_id],
                |r| {
                    Ok(TargetRow {
                        pipeline_id: r.get(0)?,
                        snapshot_id: r.get(1)?,
                        project_path: r.get(2)?,
                        max_concurrent: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool, now: DateTime<Utc>) -> LedgerResult<()> {
        let n = self.conn.execute(
            "UPDATE triggers SET enabled = ?2, updated_at = ?3 WHERE id = ?1 AND deleted_at IS NULL",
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
             WHERE deleted_at IS NULL AND (?1 = 0 OR enabled = 1) ORDER BY id",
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

    /// Remove a trigger from scheduling. Its occurrences, events and runs
    /// stay, so its history can still be read; requests still queued are
    /// cancelled in the same transaction.
    pub fn delete_trigger(&mut self, id: &str, now: DateTime<Utc>) -> LedgerResult<()> {
        let at = fmt_time(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "UPDATE triggers SET deleted_at = ?2, enabled = 0, updated_at = ?2
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, at],
        )?;
        if n == 0 {
            return Err(LedgerError::NoTrigger(id.to_string()));
        }
        let cancelled = tx.execute(
            "UPDATE execution_requests SET state = 'cancelled' WHERE trigger_id = ?1 AND state = 'queued'",
            params![id],
        )?;
        tx.execute(
            "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (?1, ?2, 'removed', ?3)",
            params![
                id,
                at,
                format!("the trigger was removed; {cancelled} queued run(s) cancelled")
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Queue a run of `trigger_id` now, outside its schedule ("run now").
    /// It is recorded as an occurrence like any other, with `reason`, so it
    /// shows in the trigger's history. Returns the request id.
    pub fn queue_manual(
        &mut self,
        trigger_id: &str,
        now: DateTime<Utc>,
        reason: &str,
    ) -> LedgerResult<i64> {
        let at = fmt_time(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM triggers WHERE id = ?1 AND deleted_at IS NULL)",
            params![trigger_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(LedgerError::NoTrigger(trigger_id.to_string()));
        }
        // Two manual runs in the same instant still get distinct keys.
        let seq: i64 = tx.query_row(
            "SELECT COUNT(*) FROM occurrences WHERE trigger_id = ?1 AND occurrence_key LIKE 'manual:%'",
            params![trigger_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO occurrences
             (trigger_id, occurrence_key, scheduled_for, detected_at, decision, reason)
             VALUES (?1, ?2, ?3, ?3, 'run', ?4)",
            params![trigger_id, format!("manual:{}:{}", at, seq + 1), at, reason],
        )?;
        tx.execute(
            "INSERT INTO execution_requests (occurrence_id, trigger_id, created_at) VALUES (?1, ?2, ?3)",
            params![tx.last_insert_rowid(), trigger_id, at],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    /// Requests left `dispatched` with no run in progress (the process that
    /// carried them out stopped) are marked failed, with an event each.
    /// Mark the runs of stopped processes interrupted first; a request whose
    /// run is still `running` belongs to a live process and is kept.
    /// Returns how many.
    pub fn fail_abandoned(&mut self, now: DateTime<Utc>) -> LedgerResult<usize> {
        let at = fmt_time(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids: Vec<(i64, String)> = {
            let mut st = tx.prepare(
                "SELECT id, trigger_id FROM execution_requests r WHERE state = 'dispatched'
                   AND NOT EXISTS (SELECT 1 FROM pipeline_runs p
                                   WHERE p.request_id = r.id AND p.status = 'running')
                 ORDER BY id",
            )?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        for (id, trigger) in &ids {
            tx.execute(
                "UPDATE execution_requests SET state = 'failed' WHERE id = ?1",
                params![id],
            )?;
            tx.execute(
                "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (?1, ?2, 'abandoned', ?3)",
                params![
                    trigger,
                    at,
                    format!("run request {id} was running when the scheduler stopped; marked failed")
                ],
            )?;
        }
        tx.commit()?;
        Ok(ids.len())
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
                let reason = match plan.held_by.get(&o.key) {
                    Some(w) => format!("held by {w}; run by the missed-run policy when it ended"),
                    None if i < plan.missed_runs => "missed; run by the missed-run policy".into(),
                    None => "due".to_string(),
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
                let reason = match plan.held_by.get(&o.key) {
                    Some(w) => {
                        format!("held by {w}; skipped by the missed-run policy when it ended")
                    }
                    None => "missed; skipped by the missed-run policy".into(),
                };
                let n = insert.execute(params![
                    trigger_id,
                    o.key,
                    fmt_time(o.scheduled_for),
                    o.window.map(|w| fmt_time(w.0)),
                    o.window.map(|w| fmt_time(w.1)),
                    detected,
                    "skipped",
                    reason,
                ])?;
                if n == 0 {
                    out.duplicates += 1;
                }
            }
            for (o, w) in &plan.in_window {
                let n = insert.execute(params![
                    trigger_id,
                    o.key,
                    fmt_time(o.scheduled_for),
                    o.window.map(|w| fmt_time(w.0)),
                    o.window.map(|w| fmt_time(w.1)),
                    detected,
                    "skipped",
                    format!("due in {w}, which skips runs"),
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

    /// Record detected events of an event trigger atomically, as
    /// [`Ledger::commit_plan`] does for timed ones: occurrences (once per
    /// key), execution requests for those to run, an optional summary event
    /// and the trigger's new `last_evaluated_at`. Refused unless `holder`
    /// holds an unexpired lease.
    pub fn commit_events(
        &mut self,
        holder: &str,
        trigger_id: &str,
        events: &[DetectedEvent],
        evaluated_until: DateTime<Utc>,
        summary: Option<(&str, &str)>,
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
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM triggers WHERE id = ?1 AND deleted_at IS NULL)",
            params![trigger_id],
            |r| r.get(0),
        )?;
        if !live {
            return Err(LedgerError::NoTrigger(trigger_id.to_string()));
        }
        let detected = fmt_time(now);
        let mut out = Committed::default();
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO occurrences
                 (trigger_id, occurrence_key, scheduled_for, detected_at, decision, reason)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut request = tx.prepare(
                "INSERT INTO execution_requests (occurrence_id, trigger_id, created_at) VALUES (?1, ?2, ?3)",
            )?;
            for e in events {
                let n = insert.execute(params![
                    trigger_id,
                    e.key,
                    fmt_time(e.at),
                    detected,
                    if e.run { "run" } else { "skipped" },
                    e.reason,
                ])?;
                if n == 0 {
                    out.duplicates += 1;
                    continue;
                }
                if e.run {
                    request.execute(params![tx.last_insert_rowid(), trigger_id, detected])?;
                    out.queued.push(e.key.clone());
                }
            }
        }
        if let Some((kind, detail)) = summary {
            tx.execute(
                "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (?1, ?2, ?3, ?4)",
                params![trigger_id, detected, kind, detail],
            )?;
        }
        tx.execute(
            "UPDATE triggers SET last_evaluated_at = ?2
             WHERE id = ?1 AND (last_evaluated_at IS NULL OR last_evaluated_at < ?2)",
            params![trigger_id, fmt_time(evaluated_until)],
        )?;
        tx.commit()?;
        Ok(out)
    }

    /// Set where the trigger's evaluation stands (`None`: as if never
    /// evaluated). Used when an event trigger starts watching something new,
    /// so events from before do not count.
    pub fn restart_evaluation(&self, id: &str, at: Option<DateTime<Utc>>) -> LedgerResult<()> {
        let n = self.conn.execute(
            "UPDATE triggers SET last_evaluated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, at.map(fmt_time)],
        )?;
        if n == 0 {
            return Err(LedgerError::NoTrigger(id.to_string()));
        }
        Ok(())
    }

    /// Runs of `pipeline_id` that finished after `since` with one of
    /// `statuses`, oldest first, at most `limit`. Unless `include_manual`,
    /// only runs started by a trigger (with an execution request).
    pub fn finished_runs(
        &self,
        pipeline_id: &str,
        since: DateTime<Utc>,
        statuses: &[&str],
        include_manual: bool,
        limit: usize,
    ) -> LedgerResult<Vec<FinishedRun>> {
        let mut st = self.conn.prepare(
            "SELECT id, status, finished_at, request_id IS NOT NULL FROM pipeline_runs
             WHERE pipeline_id = ?1 AND finished_at IS NOT NULL AND finished_at > ?2
               AND instr(?3, ',' || status || ',') > 0
               AND (?4 OR request_id IS NOT NULL)
             ORDER BY finished_at, id LIMIT ?5",
        )?;
        let wanted = format!(",{},", statuses.join(","));
        let rows = st.query_map(
            params![
                pipeline_id,
                fmt_time(since),
                wanted,
                include_manual,
                limit as i64
            ],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (id, status, finished, by_trigger) = row?;
            out.push(FinishedRun {
                id,
                status,
                finished_at: parse_time(&finished)?,
                by_trigger,
            });
        }
        Ok(out)
    }

    /// What started pipeline run `run_id`: the trigger and the key of its
    /// occurrence, or none for a run started by hand (or not found).
    pub fn run_cause(&self, run_id: i64) -> LedgerResult<Option<(String, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT r.trigger_id, o.occurrence_key FROM pipeline_runs p
                 JOIN execution_requests r ON r.id = p.request_id
                 JOIN occurrences o ON o.id = r.occurrence_id
                 WHERE p.id = ?1",
                params![run_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?)
    }

    /// The occurrence keys of a trigger that start with `prefix`.
    pub fn occurrence_keys(
        &self,
        trigger_id: &str,
        prefix: &str,
    ) -> LedgerResult<std::collections::HashSet<String>> {
        let mut st = self.conn.prepare(
            "SELECT occurrence_key FROM occurrences
             WHERE trigger_id = ?1 AND substr(occurrence_key, 1, length(?2)) = ?2",
        )?;
        let rows = st.query_map(params![trigger_id, prefix], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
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

    /// The trigger's most recent occurrences with the request and run each
    /// led to, newest first: the answer to "why did (or didn't) it run?".
    pub fn history(&self, trigger_id: &str, limit: usize) -> LedgerResult<Vec<HistoryRow>> {
        let mut st = self.conn.prepare(
            "SELECT o.occurrence_key, o.scheduled_for, o.detected_at, o.decision, o.reason,
                    r.id, r.state, p.id, p.status, p.message, p.started_at, p.finished_at
             FROM occurrences o
             LEFT JOIN execution_requests r ON r.occurrence_id = o.id
             LEFT JOIN pipeline_runs p ON p.request_id = r.id
             WHERE o.trigger_id = ?1
             ORDER BY o.detected_at DESC, o.id DESC LIMIT ?2",
        )?;
        type Raw = (
            String,
            String,
            String,
            String,
            String,
            Option<i64>,
            Option<String>,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows = st.query_map(
            params![trigger_id, limit as i64],
            |r| -> rusqlite::Result<Raw> {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (key, s, d, decision, reason, rid, rstate, pid, pstatus, pmsg, pstart, pend) = row?;
            out.push(HistoryRow {
                key,
                scheduled_for: parse_time(&s)?,
                detected_at: parse_time(&d)?,
                decision,
                reason,
                request_id: rid,
                request_state: rstate,
                run_id: pid,
                run_status: pstatus,
                run_message: pmsg,
                run_started_at: pstart.as_deref().map(parse_time).transpose()?,
                run_finished_at: pend.as_deref().map(parse_time).transpose()?,
            });
        }
        Ok(out)
    }

    /// The trigger a request belongs to and the occurrence key, whatever its state.
    pub fn request(&self, id: i64) -> LedgerResult<Option<RequestRow>> {
        let row: Option<(i64, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT r.id, r.trigger_id, o.occurrence_key, o.scheduled_for, r.state
                 FROM execution_requests r JOIN occurrences o ON o.id = r.occurrence_id
                 WHERE r.id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        row.map(|(id, trigger_id, occurrence_key, s, state)| {
            Ok(RequestRow {
                id,
                trigger_id,
                occurrence_key,
                scheduled_for: parse_time(&s)?,
                state,
            })
        })
        .transpose()
    }

    /// Record that the custom event `name` was raised, `source` saying from
    /// where ("from the app"). Kept in `scheduler_events` as
    /// `custom_event` with the detail `<name> raised <source>`, so it shows
    /// in the history. The name is checked by the caller.
    pub fn raise_event(&self, name: &str, source: &str, now: DateTime<Utc>) -> LedgerResult<i64> {
        self.conn.execute(
            "INSERT INTO scheduler_events (trigger_id, at, kind, detail) VALUES (NULL, ?1, 'custom_event', ?2)",
            params![fmt_time(now), format!("{name} raised {source}")],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Custom events called `name` raised after `since`, oldest first.
    pub fn raised_events(
        &self,
        name: &str,
        since: DateTime<Utc>,
        limit: usize,
    ) -> LedgerResult<Vec<RaisedEvent>> {
        let mut st = self.conn.prepare(
            "SELECT id, at, detail FROM scheduler_events
             WHERE kind = 'custom_event' AND trigger_id IS NULL AND at > ?2
               AND substr(detail, 1, length(?1) + 8) = ?1 || ' raised '
             ORDER BY at, id LIMIT ?3",
        )?;
        let rows = st.query_map(params![name, fmt_time(since), limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let prefix = format!("{name} raised ");
        rows.map(|r| {
            let (id, at, detail) = r?;
            Ok(RaisedEvent {
                id,
                at: parse_time(&at)?,
                source: detail.strip_prefix(&prefix).unwrap_or("").to_string(),
            })
        })
        .collect()
    }

    /// The newest event of `kind` about trigger `trigger_id`.
    pub fn latest_event(&self, trigger_id: &str, kind: &str) -> LedgerResult<Option<EventRow>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT at, detail FROM scheduler_events
                 WHERE trigger_id = ?1 AND kind = ?2 ORDER BY id DESC LIMIT 1",
                params![trigger_id, kind],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(at, detail)| {
            Ok(EventRow {
                trigger_id: Some(trigger_id.to_string()),
                at: parse_time(&at)?,
                kind: kind.to_string(),
                detail,
            })
        })
        .transpose()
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
