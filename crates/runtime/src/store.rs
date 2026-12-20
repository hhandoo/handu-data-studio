//! Published snapshots and run history in `runtime.sqlite`.
//!
//! - Publishing stores an immutable copy of the pipeline document with a
//!   version number and a SHA-256 of its canonical JSON. Publishing an
//!   unchanged pipeline returns the existing snapshot.
//! - Runs always execute a snapshot, never the document being edited.
//! - Every attempt is written as it starts and ends (the checkpoint a
//!   resumed run reads), so a crash loses at most the attempt in progress.
//! - Runs left `running` by a crash are marked `interrupted` when the store
//!   is opened.
//!
//! Activity messages and outputs are stored; SQL text and result rows are
//! not.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use hds_metadata::open_and_migrate;
use hds_scheduler::{Clock, RUNTIME_MIGRATIONS, fmt_time, parse_time};
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::exec::{
    ActivityHost, ActivityStatus, CancelToken, RunEvent, RunObserver, RunOptions, RunOutcome,
    Sleeper, execute,
};
use crate::pipeline::{Activity, Pipeline};
use crate::validate::validate;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Metadata(#[from] hds_metadata::MetadataError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Ledger(#[from] hds_scheduler::LedgerError),
    #[error("the pipeline cannot be published: {0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub id: i64,
    pub pipeline_id: String,
    pub version: i64,
    pub content_hash: String,
    pub published_at: DateTime<Utc>,
    pub pipeline: Pipeline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub id: i64,
    pub snapshot_id: i64,
    pub pipeline_id: String,
    pub version: i64,
    pub resumed_from: Option<i64>,
    pub started_by: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// `running`, `succeeded`, `failed`, `cancelled` or `interrupted`.
    pub status: String,
    pub message: String,
}

/// One attempt of one activity (or one activity that did not run, with
/// attempt 0), for the run monitor and its timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptRow {
    pub activity_id: String,
    pub attempt: u32,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub message: String,
    pub output: serde_json::Value,
}

/// The SHA-256 of a pipeline's canonical JSON, without its canvas layout,
/// and the canonical JSON of the whole document.
pub fn content_hash(p: &Pipeline) -> StoreResult<(String, String)> {
    // serde_json maps keep keys sorted (no preserve_order feature), so the
    // same document always serialises to the same text.
    let json = serde_json::to_string(&serde_json::to_value(p)?)?;
    let mut runnable = p.clone();
    runnable.layout.clear();
    let hashed = serde_json::to_string(&serde_json::to_value(&runnable)?)?;
    Ok((hex::encode(Sha256::digest(hashed.as_bytes())), json))
}

pub struct RunStore {
    conn: Mutex<Connection>,
    clock: Arc<dyn Clock>,
}

impl RunStore {
    /// Open (creating or migrating) `runtime.sqlite`, and mark runs a crash
    /// left running as interrupted.
    pub fn open(path: &Path, backup_dir: &Path, clock: Arc<dyn Clock>) -> StoreResult<Self> {
        let (conn, _) = open_and_migrate(path, &RUNTIME_MIGRATIONS, backup_dir)?;
        let now = fmt_time(clock.now());
        conn.execute(
            "UPDATE activity_runs SET status = 'interrupted', finished_at = ?1
             WHERE finished_at IS NULL",
            params![now],
        )?;
        conn.execute(
            "UPDATE pipeline_runs SET status = 'interrupted', finished_at = ?1,
                 message = 'the runtime stopped before the run finished'
             WHERE status = 'running'",
            params![now],
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            clock,
        })
    }

    // ---- snapshots -----------------------------------------------------------------

    /// Publish `p` as a new immutable version, or return the existing
    /// snapshot of the same content. Refuses a pipeline with issues.
    pub fn publish(&self, p: &Pipeline) -> StoreResult<Snapshot> {
        let issues = validate(p);
        if !issues.is_empty() {
            let list: Vec<String> = issues.iter().map(ToString::to_string).collect();
            return Err(StoreError::Invalid(list.join("; ")));
        }
        let (hash, json) = content_hash(p)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM pipeline_snapshots WHERE pipeline_id = ?1 AND content_hash = ?2",
                params![p.id, hash],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                let version: i64 = tx.query_row(
                    "SELECT coalesce(max(version), 0) + 1 FROM pipeline_snapshots WHERE pipeline_id = ?1",
                    params![p.id],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO pipeline_snapshots (pipeline_id, version, content_hash, document, published_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![p.id, version, hash, json, fmt_time(self.clock.now())],
                )?;
                tx.last_insert_rowid()
            }
        };
        tx.commit()?;
        drop(conn);
        self.snapshot(id)
    }

    pub fn snapshot(&self, id: i64) -> StoreResult<Snapshot> {
        let conn = self.conn.lock();
        let row = conn
            .query_row(
                "SELECT id, pipeline_id, version, content_hash, published_at, document
                 FROM pipeline_snapshots WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("no published version {id}")))?;
        Ok(Snapshot {
            id: row.0,
            pipeline_id: row.1,
            version: row.2,
            content_hash: row.3,
            published_at: parse_time(&row.4)?,
            pipeline: serde_json::from_str(&row.5)?,
        })
    }

    /// The newest published version of a pipeline.
    pub fn latest_snapshot(&self, pipeline_id: &str) -> StoreResult<Option<Snapshot>> {
        let id: Option<i64> = self
            .conn
            .lock()
            .query_row(
                "SELECT id FROM pipeline_snapshots WHERE pipeline_id = ?1 ORDER BY version DESC LIMIT 1",
                params![pipeline_id],
                |r| r.get(0),
            )
            .optional()?;
        id.map(|id| self.snapshot(id)).transpose()
    }

    // ---- runs ----------------------------------------------------------------------

    /// Record the start of a run of `snapshot_id`. `resumed_from` names a
    /// failed or interrupted run whose succeeded activities are reused.
    pub fn start_run(
        &self,
        snapshot_id: i64,
        started_by: &str,
        resumed_from: Option<i64>,
    ) -> StoreResult<i64> {
        self.start_run_for(snapshot_id, started_by, resumed_from, None)
    }

    fn start_run_for(
        &self,
        snapshot_id: i64,
        started_by: &str,
        resumed_from: Option<i64>,
        request_id: Option<i64>,
    ) -> StoreResult<i64> {
        let conn = self.conn.lock();
        let pipeline_id: String = conn
            .query_row(
                "SELECT pipeline_id FROM pipeline_snapshots WHERE id = ?1",
                params![snapshot_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("no published version {snapshot_id}")))?;
        conn.execute(
            "INSERT INTO pipeline_runs (snapshot_id, pipeline_id, resumed_from, request_id, started_by, started_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running')",
            params![snapshot_id, pipeline_id, resumed_from, request_id, started_by, fmt_time(self.clock.now())],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_run(&self, run_id: i64, outcome: &RunOutcome) -> StoreResult<()> {
        self.conn.lock().execute(
            "UPDATE pipeline_runs SET status = ?2, message = ?3, finished_at = ?4 WHERE id = ?1",
            params![
                run_id,
                outcome.status.as_str(),
                outcome.message,
                fmt_time(self.clock.now())
            ],
        )?;
        Ok(())
    }

    /// A run the executor refused or could not start.
    pub fn fail_run(&self, run_id: i64, message: &str) -> StoreResult<()> {
        self.conn.lock().execute(
            "UPDATE pipeline_runs SET status = 'failed', message = ?2, finished_at = ?3 WHERE id = ?1",
            params![run_id, message, fmt_time(self.clock.now())],
        )?;
        Ok(())
    }

    pub fn run(&self, run_id: i64) -> StoreResult<RunRow> {
        self.runs_where("r.id = ?1", params![run_id], 1)?
            .pop()
            .ok_or_else(|| StoreError::NotFound(format!("no run {run_id}")))
    }

    /// The newest runs of a pipeline, newest first.
    pub fn runs(&self, pipeline_id: &str, limit: u32) -> StoreResult<Vec<RunRow>> {
        self.runs_where("r.pipeline_id = ?1", params![pipeline_id], limit)
    }

    fn runs_where(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
        limit: u32,
    ) -> StoreResult<Vec<RunRow>> {
        let conn = self.conn.lock();
        let sql = format!(
            "SELECT r.id, r.snapshot_id, r.pipeline_id, s.version, r.resumed_from, r.started_by,
                    r.started_at, r.finished_at, r.status, r.message
             FROM pipeline_runs r JOIN pipeline_snapshots s ON s.id = r.snapshot_id
             WHERE {filter} ORDER BY r.id DESC LIMIT {limit}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(args, |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let r = row?;
            out.push(RunRow {
                id: r.0,
                snapshot_id: r.1,
                pipeline_id: r.2,
                version: r.3,
                resumed_from: r.4,
                started_by: r.5,
                started_at: parse_time(&r.6)?,
                finished_at: r.7.as_deref().map(parse_time).transpose()?,
                status: r.8,
                message: r.9,
            });
        }
        Ok(out)
    }

    /// Every attempt of a run, in the order they started.
    pub fn attempts(&self, run_id: i64) -> StoreResult<Vec<AttemptRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT activity_id, attempt, status, started_at, finished_at, message, output
             FROM activity_runs WHERE run_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![run_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let r = row?;
            out.push(AttemptRow {
                activity_id: r.0,
                attempt: r.1,
                status: r.2,
                started_at: parse_time(&r.3)?,
                finished_at: r.4.as_deref().map(parse_time).transpose()?,
                message: r.5,
                output: serde_json::from_str(&r.6)?,
            });
        }
        Ok(out)
    }

    /// Outputs of the activities that succeeded (or were reused) in a run,
    /// for resuming it. Only failed, cancelled or interrupted runs resume.
    pub fn checkpoint(&self, run_id: i64) -> StoreResult<BTreeMap<String, serde_json::Value>> {
        let run = self.run(run_id)?;
        if !matches!(run.status.as_str(), "failed" | "cancelled" | "interrupted") {
            return Err(StoreError::Invalid(format!(
                "only a failed, cancelled or interrupted run can be resumed; run {run_id} is {}",
                run.status
            )));
        }
        Ok(self
            .attempts(run_id)?
            .into_iter()
            .filter(|a| a.status == "succeeded" || a.status == "reused")
            .map(|a| (a.activity_id, a.output))
            .collect())
    }

    fn record(&self, run_id: i64, event: &RunEvent) -> StoreResult<()> {
        let conn = self.conn.lock();
        let now = fmt_time(self.clock.now());
        match event {
            RunEvent::AttemptStarted { activity, attempt } => {
                conn.execute(
                    "INSERT INTO activity_runs (run_id, activity_id, attempt, status, started_at)
                     VALUES (?1, ?2, ?3, 'running', ?4)",
                    params![run_id, activity, attempt, now],
                )?;
            }
            RunEvent::AttemptFinished {
                activity,
                attempt,
                status,
                message,
                output,
            } => {
                conn.execute(
                    "UPDATE activity_runs SET status = ?4, message = ?5, output = ?6, finished_at = ?7
                     WHERE run_id = ?1 AND activity_id = ?2 AND attempt = ?3",
                    params![
                        run_id,
                        activity,
                        attempt,
                        status.as_str(),
                        message,
                        serde_json::to_string(output)?,
                        now
                    ],
                )?;
            }
            RunEvent::NotRun {
                activity,
                status,
                message,
                output,
            } => {
                conn.execute(
                    "INSERT INTO activity_runs (run_id, activity_id, attempt, status, started_at, finished_at, message, output)
                     VALUES (?1, ?2, 0, ?3, ?4, ?4, ?5, ?6)",
                    params![run_id, activity, status.as_str(), now, message, serde_json::to_string(output)?],
                )?;
            }
            RunEvent::VariableSet { .. } => {}
        }
        Ok(())
    }

    /// An observer that writes a run's events here as they happen, then
    /// passes them on to `next`.
    pub fn recorder(self: &Arc<Self>, run_id: i64, next: Arc<dyn RunObserver>) -> Arc<Recorder> {
        Arc::new(Recorder {
            store: self.clone(),
            run_id,
            next,
            errors: Mutex::new(Vec::new()),
        })
    }

    /// Record the start of a run of a published snapshot and gather what
    /// it needs; [`RunStore::execute_prepared`] then runs it. With
    /// `resume_from`, the activities that succeeded in that run (of the
    /// same pipeline) are reused rather than run again.
    pub fn prepare_run(
        &self,
        snapshot_id: i64,
        started_by: &str,
        resume_from: Option<i64>,
    ) -> StoreResult<PreparedRun> {
        let snapshot = self.snapshot(snapshot_id)?;
        let reuse = match resume_from {
            Some(prev) => {
                let earlier = self.run(prev)?;
                if earlier.pipeline_id != snapshot.pipeline_id {
                    return Err(StoreError::Invalid(format!(
                        "run {prev} is of another pipeline and cannot be resumed with this one"
                    )));
                }
                let before = self.snapshot(earlier.snapshot_id)?;
                reusable(&before.pipeline, &snapshot.pipeline, self.checkpoint(prev)?)
            }
            None => BTreeMap::new(),
        };
        let run_id = self.start_run(snapshot_id, started_by, resume_from)?;
        Ok(PreparedRun {
            run_id,
            snapshot,
            reuse,
        })
    }

    /// Record the start of a run of `snapshot_id` for the scheduler's
    /// execution request `request_id`, so the run and the occurrence that
    /// caused it can be joined in the trigger's history.
    pub fn prepare_request_run(
        &self,
        snapshot_id: i64,
        started_by: &str,
        request_id: i64,
    ) -> StoreResult<PreparedRun> {
        let snapshot = self.snapshot(snapshot_id)?;
        let run_id = self.start_run_for(snapshot_id, started_by, None, Some(request_id))?;
        Ok(PreparedRun {
            run_id,
            snapshot,
            reuse: BTreeMap::new(),
        })
    }

    /// Execute a prepared run with its events written as they happen, and
    /// record the outcome.
    pub fn execute_prepared(
        self: &Arc<Self>,
        run: PreparedRun,
        host: Arc<dyn ActivityHost>,
        sleeper: Arc<dyn Sleeper>,
        observer: Arc<dyn RunObserver>,
        cancel: &CancelToken,
    ) -> StoreResult<RunOutcome> {
        let recorder = self.recorder(run.run_id, observer);
        let options = RunOptions {
            run_id: run.run_id,
            reuse: run.reuse,
            ..Default::default()
        };
        match execute(
            &run.snapshot.pipeline,
            host,
            sleeper,
            recorder.clone(),
            cancel,
            options,
        ) {
            Ok(mut outcome) => {
                let errors = recorder.errors();
                if !errors.is_empty() {
                    let note = format!(
                        "part of the run history could not be written: {}",
                        errors.join("; ")
                    );
                    outcome.message = if outcome.message.is_empty() {
                        note
                    } else {
                        format!("{}; {note}", outcome.message)
                    };
                }
                self.finish_run(run.run_id, &outcome)?;
                Ok(outcome)
            }
            Err(issues) => {
                let list: Vec<String> = issues.iter().map(ToString::to_string).collect();
                let message = list.join("; ");
                self.fail_run(run.run_id, &message)?;
                Err(StoreError::Invalid(message))
            }
        }
    }

    /// [`RunStore::prepare_run`] then [`RunStore::execute_prepared`].
    #[allow(clippy::too_many_arguments)]
    pub fn run_snapshot(
        self: &Arc<Self>,
        snapshot_id: i64,
        started_by: &str,
        resume_from: Option<i64>,
        host: Arc<dyn ActivityHost>,
        sleeper: Arc<dyn Sleeper>,
        observer: Arc<dyn RunObserver>,
        cancel: &CancelToken,
    ) -> StoreResult<(i64, RunOutcome)> {
        let run = self.prepare_run(snapshot_id, started_by, resume_from)?;
        let id = run.run_id;
        Ok((
            id,
            self.execute_prepared(run, host, sleeper, observer, cancel)?,
        ))
    }
}

/// A run that has been recorded as started and is ready to execute.
#[derive(Debug, Clone)]
pub struct PreparedRun {
    pub run_id: i64,
    pub snapshot: Snapshot,
    pub reuse: BTreeMap<String, serde_json::Value>,
}

/// Writes a run's events to the store as they happen.
pub struct Recorder {
    store: Arc<RunStore>,
    run_id: i64,
    next: Arc<dyn RunObserver>,
    errors: Mutex<Vec<String>>,
}

impl Recorder {
    /// Events that could not be written.
    pub fn errors(&self) -> Vec<String> {
        self.errors.lock().clone()
    }
}

impl RunObserver for Recorder {
    fn event(&self, event: &RunEvent) {
        if let Err(e) = self.store.record(self.run_id, event) {
            // History must not stop a run, but the failure is not hidden:
            // it is reported in the run's message.
            self.errors.lock().push(e.to_string());
        }
        self.next.event(event);
    }
}

impl ActivityStatus {
    /// Parse a stored status.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "timed_out" => Self::TimedOut,
            "skipped" => Self::Skipped,
            "cancelled" => Self::Cancelled,
            "disabled" => Self::Disabled,
            "reused" => Self::Reused,
            _ => return None,
        })
    }
}

/// What a resumed run may take from an earlier one: the outputs of the
/// activities that succeeded then, are unchanged since (what they do and
/// what they depend on; names, retries and timeouts do not count), and whose
/// upstream activities are reused too. If the pipeline's variables changed,
/// nothing is reused.
fn reusable(
    before: &Pipeline,
    now: &Pipeline,
    outputs: BTreeMap<String, serde_json::Value>,
) -> BTreeMap<String, serde_json::Value> {
    if before.variables != now.variables {
        return BTreeMap::new();
    }
    let same = |a: &Activity| {
        before
            .activities
            .iter()
            .find(|b| b.id == a.id)
            .is_some_and(|b| {
                b.kind == a.kind && b.depends_on == a.depends_on && b.enabled == a.enabled
            })
    };
    let mut keep: BTreeMap<String, serde_json::Value> = outputs
        .into_iter()
        .filter(|(id, _)| now.activities.iter().any(|a| &a.id == id && same(a)))
        .collect();
    // Drop anything downstream of an activity that runs again.
    loop {
        let stale: Vec<String> = now
            .activities
            .iter()
            .filter(|a| keep.contains_key(&a.id))
            .filter(|a| {
                a.depends_on.iter().any(|d| {
                    !keep.contains_key(&d.activity)
                        && now
                            .activities
                            .iter()
                            .any(|x| x.id == d.activity && x.enabled)
                })
            })
            .map(|a| a.id.clone())
            .collect();
        if stale.is_empty() {
            return keep;
        }
        for id in stale {
            keep.remove(&id);
        }
    }
}
