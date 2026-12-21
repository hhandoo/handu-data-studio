//! Scheduled jobs: the scheduler ([`hds_scheduler::Scheduler`]) and the
//! pipeline executor joined together.
//!
//! A trigger is saved with a **target**: a published, immutable version of a
//! pipeline (a snapshot). Editing the pipeline afterwards does not change
//! what the trigger runs until the trigger is saved again.
//!
//! [`JobService::step`] evaluates the triggers (one scheduler tick) and then
//! dispatches queued execution requests, oldest first, within two limits: a
//! global number of runs at once and each trigger's `max_concurrent`.
//! Requests that cannot start wait in the queue. Each dispatched request
//! becomes one pipeline run, linked to it by `pipeline_runs.request_id`,
//! and the request ends `succeeded`, `failed` or `cancelled` with its run.
//!
//! [`JobService::start_loop`] calls `step` on a background thread, waking at
//! the next due occurrence (at most every 30 seconds, sooner when poked).
//! On start, and every minute while leading, runs of processes that
//! stopped are marked interrupted ([`RunStore::recover_orphans`]) and the
//! requests they leave `dispatched` are marked failed. Runs of a live
//! process (the app while the background runtime leads, or the other way
//! round) are left to that process.
//!
//! A service can **defer** to another process ([`JobService::set_defer`]):
//! while the check says so, it does not lead, and it gives the lease up as
//! soon as it has no run in progress. The app defers to the background
//! runtime while that runs.
//!
//! **Event triggers** are detected here, in each step, by the process that
//! holds the lease, and recorded with [`Ledger::commit_events`] (once per
//! event key, in one transaction with their requests):
//!
//! - *app start* (`start:<instant>`): once, at the first step after the app
//!   started the loop.
//! - *pipeline finished* (`run:<run id>`): runs of the upstream pipeline that
//!   finished with the chosen outcome since the trigger was last evaluated.
//!   Chains that would loop are refused when the trigger is saved.
//! - *file arrival* (`file:<path>:<size>:<mtime>`): the watched folder is
//!   scanned every few seconds; a file counts once its size and time have
//!   not changed for the trigger's settle time. Files already there when the
//!   trigger starts watching are recorded as skipped, not run.
//! - *data quality* (`quality:<quality run id>`): data-quality runs of the
//!   trigger's project, recorded since it was last evaluated, in which a
//!   chosen table's rules did not hold. They are read through
//!   [`QualityRuns`] ([`JobService::set_quality_runs`]). Runs recorded by a
//!   pipeline run that a data-quality trigger started, directly or through
//!   pipeline-finished triggers, are recorded as skipped: remediation does
//!   not start remediation again.
//!
//! Events of a turned-off trigger are not detected; turning it on again
//! starts from then.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use hds_scheduler::{
    Clock, Committed, DetectedEvent, EventRow, HistoryRow, Ledger, LedgerError, Occurrence,
    Schedule, Scheduler, SchedulerConfig, SqlConditionOn, TargetRow, TickReport, TriggerDefinition,
    TriggerRow, UpstreamOutcome, fmt_time,
};
use parking_lot::{Condvar, Mutex};
use sha2::{Digest, Sha256};

use crate::exec::{ActivityHost, CancelToken, NoObserver, RunStatus, Sleeper};
use crate::pipeline::Pipeline;
use crate::store::{RunStore, StoreError};
use crate::watch::{self, FilePattern, ScanError};

/// Longest time between two scheduler ticks of the loop.
pub const MAX_WAKE: StdDuration = StdDuration::from_secs(30);

/// How often the leader looks for runs of stopped processes.
const RECOVERY_EVERY: StdDuration = StdDuration::from_secs(60);

/// Most runs started by schedules at once, by default.
pub const DEFAULT_GLOBAL_LIMIT: usize = 2;

/// How often watched folders are scanned.
pub const FILE_POLL_SECS: i64 = 5;

/// Most arrived files of one trigger turned into runs per step; the rest
/// wait for the next step.
pub const MAX_EVENT_RUNS: usize = 100;

/// Where a custom event raised by a run of pipeline `pipeline_id` comes
/// from, as kept in the history; a notebook or script may follow in
/// brackets. A trigger never starts its own pipeline for such an event.
pub fn event_source_of_pipeline(pipeline_id: &str) -> String {
    format!("from a run of pipeline {pipeline_id}")
}

/// Most data-quality runs read in one step.
const QUALITY_PAGE: usize = 1_000;

/// How far back the cause of a pipeline run is followed through
/// pipeline-finished triggers; a longer chain counts as remediation.
const MAX_CAUSE_CHAIN: usize = 32;

/// Upstream runs finished this recently are looked at again in the next
/// step, so a run whose end was being written during a step is not missed
/// (event keys keep it from counting twice).
const UPSTREAM_OVERLAP_SECS: i64 = 60;

/// Most finished upstream runs read in one step. Runs finish only while the
/// app runs, so between two steps there are a handful at most.
const UPSTREAM_PAGE: usize = 10_000;

const OUTSIDE_PERIOD: &str = "outside the trigger's active period";

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error(transparent)]
    Ledger(#[from] LedgerError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Invalid(String),
}

pub type JobResult<T> = Result<T, JobError>;

/// Provides the activity host for a scheduled run, and is told when the run
/// has finished (to close sessions it opened).
pub trait JobHost: Send + Sync {
    fn host_for(&self, run_id: i64, target: &TargetRow) -> Arc<dyn ActivityHost>;
    fn finished(&self, run_id: i64);
}

/// One data-quality run of a project, for data-quality triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityRun {
    pub id: i64,
    pub finished_at: DateTime<Utc>,
    /// The pipeline run whose data-quality activity recorded it, if one did.
    pub pipeline_run: Option<i64>,
    /// (table key, `failed` or `warning`) of the rules that did not hold.
    pub broken: Vec<(String, String)>,
}

/// Reads the data-quality runs of a project (kept in the project, so this
/// crate does not read them itself).
pub trait QualityRuns: Send + Sync {
    /// Runs of the project at `project` that finished after `since`, oldest
    /// first, at most `limit`. The message of an error says what to do.
    fn finished_since(
        &self,
        project: &Path,
        since: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<QualityRun>, String>;
}

/// Runs the query of a SQL-condition trigger (ADR-0043). It lives where
/// connections are (the app or the background runtime), so this crate does
/// not open them itself.
pub trait ConditionProbe: Send + Sync {
    /// The first column of the first row of `sql` (one query that reads) on
    /// connection `connection_id` of the project at `project`, as text;
    /// `None` for no row or NULL. The message of an error says what to do.
    fn first_value(
        &self,
        project: &Path,
        connection_id: &str,
        database: &str,
        sql: &str,
    ) -> Result<Option<String>, String>;
}

/// Whether a condition's value counts as true: anything but nothing, an
/// empty text, NULL, 0, false, f, no or off (any case, spaces around).
pub fn condition_holds(value: Option<&str>) -> bool {
    let Some(v) = value else {
        return false;
    };
    let v = v.trim().to_ascii_lowercase();
    if v.is_empty() || matches!(v.as_str(), "false" | "f" | "no" | "off" | "null") {
        return false;
    }
    !v.parse::<f64>().is_ok_and(|n| n == 0.0)
}

/// One SQL-condition trigger being checked.
struct SqlWatch {
    /// Fingerprint of what is checked; a change starts afresh.
    sig: String,
    started: Option<DateTime<Utc>>,
    running: Option<JoinHandle<Result<Option<String>, String>>>,
    /// What the last check found (holds, value fingerprint); `None` until
    /// read from the ledger, `Some(None)` when nothing was found yet.
    known: Option<Option<(bool, String)>>,
}

/// A trigger with what it starts and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggerInfo {
    pub trigger: TriggerRow,
    pub target: Option<TargetRow>,
    /// The published version number of the pinned snapshot.
    pub version: Option<i64>,
    /// The Git commit the pinned snapshot was read from (empty when it was
    /// read from the working folder).
    pub source_commit: String,
    /// When it is next due (none when disabled, ended or never again).
    pub next_run: Option<DateTime<Utc>>,
    /// The most recent occurrence and its outcome.
    pub last: Option<HistoryRow>,
    /// Runs of this trigger in progress.
    pub running: usize,
    /// For a file-arrival trigger: why its folder cannot be watched now;
    /// for a data-quality trigger: why results cannot be read now.
    pub problem: Option<String>,
}

/// What the service is doing, for the status bar and the page banner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobStatus {
    /// The background loop is running.
    pub looping: bool,
    /// This process holds the scheduler lease (another instance does not).
    pub leader: bool,
    pub running: usize,
    pub queued: usize,
    pub last_tick: Option<DateTime<Utc>>,
    pub next_wake: Option<DateTime<Utc>>,
    /// Why the last step failed, if it did.
    pub last_error: Option<String>,
    /// The service defers to another process (the background runtime).
    pub deferred: bool,
}

/// What one step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepReport {
    pub tick: TickReport,
    /// (request id, run id) started.
    pub started: Vec<(i64, i64)>,
    /// Requests that could not start and were ended, with why.
    pub dropped: Vec<(i64, String)>,
    /// (trigger id, event key) of events queued to run in this step.
    pub detected: Vec<(String, String)>,
}

struct Running {
    trigger_id: String,
    run_id: i64,
    cancel: CancelToken,
}

/// A file seen with this size and time since `since`.
struct Pending {
    size: u64,
    modified_ms: i64,
    since: DateTime<Utc>,
}

/// What the service remembers between scans of one file-arrival trigger.
#[derive(Default)]
struct WatchState {
    /// Folder, pattern and depth the state is for.
    sig: String,
    /// Event keys already in the ledger.
    known: Option<HashSet<String>>,
    pending: HashMap<String, Pending>,
    problem: Option<String>,
    truncated_noted: bool,
}

#[derive(Default)]
struct Wake {
    stop: bool,
    poke: bool,
}

pub struct JobService {
    sched: Mutex<Scheduler<Arc<dyn Clock>>>,
    store: Arc<RunStore>,
    host: Arc<dyn JobHost>,
    sleeper: Arc<dyn Sleeper>,
    global_limit: usize,
    running: Mutex<HashMap<i64, Running>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    status: Mutex<JobStatus>,
    wake: Mutex<Wake>,
    wake_cv: Condvar,
    finished_cv: Condvar,
    loop_thread: Mutex<Option<JoinHandle<()>>>,
    recovered: AtomicBool,
    /// When the app started the loop, until the next step handles it.
    startup: Mutex<Option<DateTime<Utc>>>,
    watch: Mutex<HashMap<String, WatchState>>,
    /// Whether to stand back for another process now.
    defer: Mutex<Option<DeferCheck>>,
    /// Whether starting the loop counts as an app start.
    counts_own_start: AtomicBool,
    /// Set by [`JobService::drain`]: start nothing new, as when deferring.
    draining: AtomicBool,
    last_recovery: Mutex<Option<Instant>>,
    /// Where data-quality triggers read results.
    quality: Mutex<Option<Arc<dyn QualityRuns>>>,
    /// Where SQL-condition triggers run their queries.
    conditions: Mutex<Option<Arc<dyn ConditionProbe>>>,
    /// Where login triggers read sessions (ADR-0045).
    logins: Mutex<Option<Arc<dyn crate::sessions::LoginSessions>>>,
    /// When the computer last woke, until resume triggers have seen it.
    resumed: Mutex<Option<(DateTime<Utc>, StdDuration)>>,
    sql_watch: Mutex<HashMap<String, SqlWatch>>,
}

/// Says whether a service should stand back now (see [`JobService::set_defer`]).
pub type DeferCheck = Box<dyn Fn() -> bool + Send + Sync>;

fn started_by(trigger: &str, key: &str) -> String {
    let what = match key.split(':').next() {
        Some("manual") => "run now",
        Some("start") => "app start",
        Some("run") => "pipeline finished",
        Some("file") => "file arrival",
        Some("quality") => "data quality",
        Some("sql") => "SQL condition",
        Some("event") => "event",
        Some("login") => "login",
        Some("resume") => "wake from sleep",
        _ => "schedule",
    };
    format!("{what}: {trigger}")
}

fn in_active_period(def: &TriggerDefinition, now: DateTime<Utc>) -> bool {
    def.active_from.is_none_or(|a| now >= a) && def.active_until.is_none_or(|u| now <= u)
}

/// What an event trigger watches; a change means its evaluation restarts.
fn event_source(schedule: &Schedule) -> Option<String> {
    match schedule {
        Schedule::PipelineFinished {
            pipeline_id,
            on,
            include_manual,
        } => Some(format!(
            "run\u{1f}{pipeline_id}\u{1f}{on:?}\u{1f}{include_manual}"
        )),
        Schedule::FileArrival {
            folder,
            pattern,
            recursive,
            ..
        } => Some(format!(
            "file\u{1f}{folder}\u{1f}{pattern}\u{1f}{recursive}"
        )),
        Schedule::QualityResult { asset, on } => Some(format!("quality\u{1f}{asset}\u{1f}{on:?}")),
        Schedule::SqlCondition {
            connection_id,
            database,
            sql,
            on,
            ..
        } => Some(format!(
            "sql\u{1f}{connection_id}\u{1f}{database}\u{1f}{sql}\u{1f}{on:?}"
        )),
        Schedule::CustomEvent { name } => Some(format!("event\u{1f}{name}")),
        Schedule::Login { remote } => Some(format!("login\u{1f}{remote}")),
        _ => None,
    }
}

impl JobService {
    /// `ledger` and `store` must be on the same `runtime.sqlite`.
    pub fn new(
        ledger: Ledger,
        store: Arc<RunStore>,
        clock: Arc<dyn Clock>,
        holder: impl Into<String>,
        host: Arc<dyn JobHost>,
        sleeper: Arc<dyn Sleeper>,
        global_limit: usize,
    ) -> Self {
        Self {
            sched: Mutex::new(Scheduler::new(ledger, clock, SchedulerConfig::new(holder))),
            store,
            host,
            sleeper,
            global_limit: global_limit.max(1),
            running: Mutex::new(HashMap::new()),
            threads: Mutex::new(Vec::new()),
            status: Mutex::new(JobStatus::default()),
            wake: Mutex::new(Wake::default()),
            wake_cv: Condvar::new(),
            finished_cv: Condvar::new(),
            loop_thread: Mutex::new(None),
            recovered: AtomicBool::new(false),
            startup: Mutex::new(None),
            watch: Mutex::new(HashMap::new()),
            defer: Mutex::new(None),
            counts_own_start: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            last_recovery: Mutex::new(None),
            quality: Mutex::new(None),
            conditions: Mutex::new(None),
            logins: Mutex::new(None),
            resumed: Mutex::new(None),
            sql_watch: Mutex::new(HashMap::new()),
        }
    }

    /// Where data-quality triggers read results; without it they report
    /// that results cannot be read here.
    pub fn set_quality_runs(&self, runs: Option<Arc<dyn QualityRuns>>) {
        *self.quality.lock() = runs;
    }

    /// Stand back while `check` returns true: do not lead, and give the
    /// lease up once no run of this service is in progress. Called at each
    /// step, so it must be quick.
    pub fn set_defer(&self, check: Option<DeferCheck>) {
        *self.defer.lock() = check;
    }

    /// Drain before an upgrade or a stop: start no new run from now on
    /// (another process may lead instead, as when deferring), and wait up to
    /// `timeout` for the runs in progress to end. Returns whether they all
    /// ended. Draining lasts for the rest of this service's life.
    pub fn drain(&self, timeout: StdDuration) -> bool {
        self.draining.store(true, Ordering::SeqCst);
        self.poke();
        let deadline = Instant::now() + timeout;
        let mut running = self.running.lock();
        while !running.is_empty() {
            if self
                .finished_cv
                .wait_until(&mut running, deadline)
                .timed_out()
            {
                break;
            }
        }
        running.is_empty()
    }

    /// Whether the first [`JobService::start_loop`] records an app start
    /// (true by default). The background runtime turns it off: it is told
    /// of app starts by the app.
    pub fn set_counts_own_start(&self, counts: bool) {
        self.counts_own_start.store(counts, Ordering::SeqCst);
    }

    fn now(&self) -> DateTime<Utc> {
        self.sched.lock().clock().now()
    }

    // ---- the loop --------------------------------------------------------------------

    /// Mark the runs of stopped processes interrupted and the requests they
    /// leave as failed. Called before the first step and every minute while
    /// leading. Returns how many requests were failed.
    pub fn recover(&self) -> JobResult<usize> {
        self.store.recover_orphans()?;
        let mut s = self.sched.lock();
        let now = s.clock().now();
        let n = s.ledger_mut().fail_abandoned(now)?;
        *self.last_recovery.lock() = Some(Instant::now());
        Ok(n)
    }

    fn deferring(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
            || self.defer.lock().as_ref().is_some_and(|check| check())
    }

    /// One step while deferring: lead nothing, and give the lease up once
    /// idle (with runs in progress it is not renewed, so it lapses).
    fn stand_back(&self) -> JobResult<StepReport> {
        let running = self.running.lock().len();
        if running == 0 {
            let _ = self.sched.lock().shutdown();
        }
        // The other process counts app starts; this one's would be lost.
        self.startup.lock().take();
        let queued = self.sched.lock().ledger().requests("queued", 10_000)?.len();
        let now = self.now();
        let mut st = self.status.lock();
        st.leader = false;
        st.deferred = true;
        st.last_tick = Some(now);
        st.next_wake = None;
        st.running = running;
        st.queued = queued;
        st.last_error = None;
        Ok(StepReport::default())
    }

    /// Evaluate the triggers and start what is queued, within the limits.
    pub fn step(self: &Arc<Self>) -> JobResult<StepReport> {
        if self.deferring() {
            return self.stand_back();
        }
        let tick = self.sched.lock().tick();
        let tick = match tick {
            Ok(t) => t,
            Err(e) => {
                self.status.lock().last_error = Some(e.to_string());
                return Err(e.into());
            }
        };
        let mut report = StepReport {
            tick,
            ..Default::default()
        };
        if report.tick.leader {
            let due = self
                .last_recovery
                .lock()
                .is_none_or(|t| t.elapsed() >= RECOVERY_EVERY);
            if due {
                self.recover()?;
            }
            self.detect(&mut report)?;
            if report.tick.leader {
                self.dispatch(&mut report)?;
            }
        } else {
            // Another instance runs the schedules; it had its own start.
            self.startup.lock().take();
        }
        let queued = self.sched.lock().ledger().requests("queued", 10_000)?.len();
        let now = self.now();
        let running = self.running.lock().len();
        let mut st = self.status.lock();
        st.leader = report.tick.leader;
        st.last_tick = Some(now);
        st.next_wake = report.tick.next_wake;
        st.running = running;
        st.queued = queued;
        st.last_error = None;
        st.deferred = false;
        Ok(report)
    }

    fn dispatch(self: &Arc<Self>, report: &mut StepReport) -> JobResult<()> {
        let queued = self.sched.lock().ledger().requests("queued", 10_000)?;
        for req in queued {
            if self.running.lock().len() >= self.global_limit {
                break;
            }
            let (trigger, target) = {
                let s = self.sched.lock();
                let trigger = match s.ledger().trigger(&req.trigger_id) {
                    Ok(t) => Some(t),
                    Err(LedgerError::NoTrigger(_)) => None,
                    Err(e) => return Err(e.into()),
                };
                (trigger, s.ledger().target(&req.trigger_id)?)
            };
            let manual = req.occurrence_key.starts_with("manual:");
            let drop = match (&trigger, &target) {
                (None, _) => Some(("cancelled", "the trigger was removed".to_string())),
                (Some(t), _) if !t.enabled && !manual => {
                    Some(("cancelled", "the trigger is turned off".to_string()))
                }
                (Some(_), None) => Some((
                    "failed",
                    "the trigger has no pipeline to run; edit and save it".to_string(),
                )),
                _ => None,
            };
            if let Some((state, why)) = drop {
                self.end_request(req.id, "queued", state, &req.trigger_id, &why)?;
                report.dropped.push((req.id, why));
                continue;
            }
            let (Some(trigger), Some(target)) = (trigger, target) else {
                continue;
            };
            let of_trigger = self
                .running
                .lock()
                .values()
                .filter(|r| r.trigger_id == trigger.id)
                .count();
            if of_trigger >= target.max_concurrent as usize {
                // Waits until a run of this trigger ends.
                continue;
            }
            if !self
                .sched
                .lock()
                .ledger()
                .transition_request(req.id, "queued", "dispatched")?
            {
                continue;
            }
            let prepared = match self.store.prepare_request_run(
                target.snapshot_id,
                &started_by(&trigger.name, &req.occurrence_key),
                req.id,
            ) {
                Ok(p) => p,
                Err(e) => {
                    let why = format!("the run could not start: {e}");
                    self.end_request(req.id, "dispatched", "failed", &trigger.id, &why)?;
                    report.dropped.push((req.id, why));
                    continue;
                }
            };
            let run_id = prepared.run_id;
            let cancel = CancelToken::new();
            self.running.lock().insert(
                req.id,
                Running {
                    trigger_id: trigger.id.clone(),
                    run_id,
                    cancel: cancel.clone(),
                },
            );
            let me = self.clone();
            let request_id = req.id;
            let spawned = std::thread::Builder::new()
                .name(format!("scheduled-run-{run_id}"))
                .spawn(move || {
                    let host = me.host.host_for(run_id, &target);
                    let result = me.store.execute_prepared(
                        prepared,
                        host,
                        me.sleeper.clone(),
                        Arc::new(NoObserver),
                        &cancel,
                    );
                    me.host.finished(run_id);
                    let state = match &result {
                        Ok(o) => match o.status {
                            RunStatus::Succeeded => "succeeded",
                            RunStatus::Failed => "failed",
                            RunStatus::Cancelled => "cancelled",
                        },
                        Err(_) => "failed",
                    };
                    {
                        let s = me.sched.lock();
                        let ok = s
                            .ledger()
                            .transition_request(request_id, "dispatched", state);
                        if let Err(e) = ok {
                            let _ = s.ledger().record_event(
                                Some(&trigger.id),
                                "error",
                                &format!("run request {request_id} could not be closed: {e}"),
                                s.clock().now(),
                            );
                        }
                    }
                    me.running.lock().remove(&request_id);
                    me.finished_cv.notify_all();
                    me.poke();
                });
            match spawned {
                Ok(h) => {
                    let mut threads = self.threads.lock();
                    threads.retain(|t| !t.is_finished());
                    threads.push(h);
                    report.started.push((req.id, run_id));
                }
                Err(e) => {
                    self.running.lock().remove(&req.id);
                    let why = format!("the run could not start: {e}");
                    let _ = self.store.fail_run(run_id, &why);
                    self.end_request(req.id, "dispatched", "failed", &req.trigger_id, &why)?;
                    report.dropped.push((req.id, why));
                }
            }
        }
        Ok(())
    }

    fn end_request(
        &self,
        id: i64,
        from: &str,
        to: &str,
        trigger: &str,
        why: &str,
    ) -> JobResult<()> {
        let s = self.sched.lock();
        if s.ledger().transition_request(id, from, to)? {
            let trigger = s.ledger().trigger(trigger).ok().map(|t| t.id);
            s.ledger().record_event(
                trigger.as_deref(),
                if to == "cancelled" {
                    "request_cancelled"
                } else {
                    "request_failed"
                },
                &format!("run request {id} {to}: {why}"),
                s.clock().now(),
            )?;
        }
        Ok(())
    }

    /// Record that the app started, for app-start triggers: the next step
    /// that holds the lease starts them. [`JobService::start_loop`] calls
    /// this on its first start in a process, unless turned off with
    /// [`JobService::set_counts_own_start`].
    pub fn note_app_start(&self) {
        *self.startup.lock() = Some(self.now());
    }

    // ---- events ----------------------------------------------------------------------

    fn detect(self: &Arc<Self>, report: &mut StepReport) -> JobResult<()> {
        let (triggers, holder, now) = {
            let s = self.sched.lock();
            (
                s.ledger().triggers(true)?,
                s.holder().to_string(),
                s.clock().now(),
            )
        };
        let startup = self.startup.lock().take();
        let resumed = self.resumed.lock().take();
        let mut watched = HashSet::new();
        for t in &triggers {
            if !report.tick.leader {
                break;
            }
            match &t.definition.schedule {
                Schedule::AppStart => {
                    if let Some(at) = startup {
                        let active = in_active_period(&t.definition, at);
                        let e = DetectedEvent {
                            key: format!("start:{}", fmt_time(at)),
                            at,
                            run: active,
                            reason: if active {
                                "the app started".into()
                            } else {
                                format!("the app started; {OUTSIDE_PERIOD}")
                            },
                        };
                        self.commit(&holder, &t.id, &[e], at, None, now, report)?;
                    }
                }
                Schedule::PipelineFinished {
                    pipeline_id,
                    on,
                    include_manual,
                } => self.detect_upstream(
                    &holder,
                    t,
                    pipeline_id,
                    *on,
                    *include_manual,
                    now,
                    report,
                )?,
                Schedule::FileArrival {
                    folder,
                    pattern,
                    stable_secs,
                    recursive,
                } => {
                    watched.insert(t.id.clone());
                    self.detect_files(
                        &holder,
                        t,
                        (folder, pattern, *recursive),
                        *stable_secs,
                        now,
                        report,
                    )?;
                }
                Schedule::QualityResult { asset, on } => {
                    watched.insert(t.id.clone());
                    self.detect_quality(&holder, t, asset, on.statuses(), now, report)?;
                }
                Schedule::SqlCondition { .. } => {
                    watched.insert(t.id.clone());
                    self.detect_sql(&holder, t, now, report)?;
                }
                Schedule::CustomEvent { name } => {
                    self.detect_custom(&holder, t, name, now, report)?;
                }
                Schedule::Resume => {
                    if let Some((at, asleep)) = resumed {
                        let active = in_active_period(&t.definition, at);
                        let what = format!(
                            "the computer woke after about {} asleep",
                            crate::sessions::describe_span(asleep)
                        );
                        let e = DetectedEvent {
                            key: format!("resume:{}", fmt_time(at)),
                            at,
                            run: active,
                            reason: if active {
                                what
                            } else {
                                format!("{what}; {OUTSIDE_PERIOD}")
                            },
                        };
                        self.commit(&holder, &t.id, &[e], at, None, now, report)?;
                    }
                }
                Schedule::Login { remote } => {
                    watched.insert(t.id.clone());
                    self.detect_logins(&holder, t, *remote, now, report)?;
                }
                _ => {}
            }
        }
        self.watch.lock().retain(|id, _| watched.contains(id));
        self.sql_watch.lock().retain(|id, _| watched.contains(id));
        Ok(())
    }

    /// Where login triggers read this user's sessions; `None` (the default,
    /// and on systems without a reader) reports that logins cannot be seen.
    pub fn set_login_sessions(&self, sessions: Option<Arc<dyn crate::sessions::LoginSessions>>) {
        *self.logins.lock() = sessions;
    }

    /// Record that the computer woke at `at` after sleeping `asleep`, for
    /// resume triggers. The loop notes it when the wall clock moved further
    /// than the monotonic clock between two looks.
    pub fn note_resume(&self, at: DateTime<Utc>, asleep: StdDuration) {
        *self.resumed.lock() = Some((at, asleep));
    }

    /// Start runs for this user's login sessions that began since the
    /// trigger was last evaluated.
    fn detect_logins(
        &self,
        holder: &str,
        t: &TriggerRow,
        remote: bool,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let poll = now + Duration::seconds(FILE_POLL_SECS);
        report.tick.next_wake = Some(report.tick.next_wake.map_or(poll, |w| w.min(poll)));
        let Some(source) = self.logins.lock().clone() else {
            self.note_problem(
                &t.id,
                Some("logins cannot be seen on this system yet".into()),
                now,
            );
            return Ok(());
        };
        let sessions = match source.sessions() {
            Ok(s) => s,
            Err(e) => {
                self.note_problem(&t.id, Some(e), now);
                return Ok(());
            }
        };
        self.note_problem(&t.id, None, now);
        let since = t
            .last_evaluated_at
            .map_or(t.created_at, |l| l.max(t.created_at));
        let events: Vec<DetectedEvent> = sessions
            .into_iter()
            .filter(|s| s.started_at > since && s.started_at <= now && (remote || !s.remote))
            .map(|s| {
                let active = in_active_period(&t.definition, s.started_at);
                let what = format!(
                    "you logged in ({}session {})",
                    if s.remote { "remote " } else { "" },
                    s.id
                );
                DetectedEvent {
                    key: format!("login:{}:{}", s.id, s.started_at.timestamp_micros()),
                    at: s.started_at,
                    run: active,
                    reason: if active {
                        what
                    } else {
                        format!("{what}; {OUTSIDE_PERIOD}")
                    },
                }
            })
            .collect();
        if events.is_empty() && now - since < Duration::hours(1) {
            return Ok(());
        }
        self.commit(holder, &t.id, &events, now, None, now, report)?;
        Ok(())
    }

    /// Raise the custom event `name` (ADR-0044); `source` says from where,
    /// such as "from the app", or [`event_source_of_pipeline`] for a run.
    /// Triggers waiting for it start at the next
    /// step of whichever process leads; this one is woken now.
    pub fn raise_event(&self, name: &str, source: &str) -> JobResult<i64> {
        hds_scheduler::check_event_name(name).map_err(|e| JobError::Invalid(e.into()))?;
        let id = {
            let s = self.sched.lock();
            s.ledger().raise_event(name, source, s.clock().now())?
        };
        self.poke();
        Ok(id)
    }

    /// Start runs for custom events raised since the trigger was last
    /// evaluated. Another process may raise them, so the leader also looks
    /// every few seconds.
    fn detect_custom(
        &self,
        holder: &str,
        t: &TriggerRow,
        name: &str,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let poll = now + Duration::seconds(FILE_POLL_SECS);
        report.tick.next_wake = Some(report.tick.next_wake.map_or(poll, |w| w.min(poll)));
        let since = t
            .last_evaluated_at
            .map_or(t.created_at, |l| l.max(t.created_at));
        let raised = self
            .sched
            .lock()
            .ledger()
            .raised_events(name, since, UPSTREAM_PAGE)?;
        let page_end = (raised.len() >= UPSTREAM_PAGE)
            .then(|| raised.last().map(|e| e.at))
            .flatten();
        // An event raised by a run of the pipeline this trigger starts would
        // start it again, and again: such events are recorded, not run.
        let own = self
            .sched
            .lock()
            .ledger()
            .target(&t.id)?
            .map(|tg| event_source_of_pipeline(&tg.pipeline_id));
        let events: Vec<DetectedEvent> = raised
            .into_iter()
            .map(|e| {
                let active = in_active_period(&t.definition, e.at);
                let what = format!("the event \"{name}\" was raised {}", e.source);
                let looped = own.as_ref().is_some_and(|own| {
                    e.source == *own || e.source.starts_with(&format!("{own} ("))
                });
                DetectedEvent {
                    key: format!("event:{}", e.id),
                    at: e.at,
                    run: active && !looped,
                    reason: if looped {
                        format!(
                            "{what}; not started, because a run of this pipeline raised it and \
                             starting it again would repeat without end"
                        )
                    } else if active {
                        what
                    } else {
                        format!("{what}; {OUTSIDE_PERIOD}")
                    },
                }
            })
            .collect();
        let until = page_end.unwrap_or(now - Duration::seconds(UPSTREAM_OVERLAP_SECS));
        if events.is_empty() && until - since < Duration::hours(1) {
            return Ok(());
        }
        self.commit(holder, &t.id, &events, until.max(since), None, now, report)?;
        if page_end.is_some() {
            report.tick.next_wake = Some(now);
        }
        Ok(())
    }

    /// Where SQL-condition triggers run their queries; `None` (the default)
    /// reports that conditions cannot be checked by this process.
    pub fn set_condition_probe(&self, probe: Option<Arc<dyn ConditionProbe>>) {
        *self.conditions.lock() = probe;
    }

    /// Check a SQL-condition trigger when due. The query runs on its own
    /// thread; what it found is handled at the next step after it ends. The
    /// value itself is never stored: only whether it held and a SHA-256
    /// fingerprint, in a `sql_state` event.
    fn detect_sql(
        self: &Arc<Self>,
        holder: &str,
        t: &TriggerRow,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let Schedule::SqlCondition {
            connection_id,
            database,
            sql,
            every_secs,
            on,
        } = &t.definition.schedule
        else {
            return Ok(());
        };
        let Some(probe) = self.conditions.lock().clone() else {
            self.note_problem(
                &t.id,
                Some("SQL conditions cannot be checked by this process".into()),
                now,
            );
            return Ok(());
        };
        let Some(target) = self.sched.lock().ledger().target(&t.id)? else {
            return Ok(());
        };
        let sig = hex::encode(Sha256::digest(
            event_source(&t.definition.schedule)
                .unwrap_or_default()
                .as_bytes(),
        ));
        let every = Duration::seconds(i64::try_from(*every_secs).unwrap_or(i64::MAX));
        let mut map = self.sql_watch.lock();
        let w = map.entry(t.id.clone()).or_insert_with(|| SqlWatch {
            sig: sig.clone(),
            started: None,
            running: None,
            known: None,
        });
        if w.sig != sig {
            // What is checked changed: start afresh (a running check of the
            // old query is let finish and ignored).
            *w = SqlWatch {
                sig: sig.clone(),
                started: None,
                running: None,
                known: Some(None),
            };
        }
        if w.running.as_ref().is_some_and(|h| !h.is_finished()) {
            return Ok(());
        }
        if let Some(h) = w.running.take() {
            let at = w.started.unwrap_or(now);
            let found = h
                .join()
                .unwrap_or_else(|_| Err("the check stopped unexpectedly".into()));
            match found {
                Err(e) => self.note_problem(&t.id, Some(e), now),
                Ok(value) => {
                    self.note_problem(&t.id, None, now);
                    let holds = condition_holds(value.as_deref());
                    let print = hex::encode(Sha256::digest(
                        value.as_deref().map_or(b"\0null".to_vec(), |v| {
                            [b"v".as_slice(), v.as_bytes()].concat()
                        }),
                    ));
                    let known = match w.known.clone() {
                        Some(k) => k,
                        None => self
                            .sched
                            .lock()
                            .ledger()
                            .latest_event(&t.id, "sql_state")?
                            .and_then(|e| {
                                let mut parts = e.detail.split(' ');
                                match (parts.next(), parts.next(), parts.next()) {
                                    (Some(s), Some(h), Some(p)) if s == sig => {
                                        Some((h == "1", p.to_string()))
                                    }
                                    _ => None,
                                }
                            }),
                    };
                    let fire = match (&known, on) {
                        (None, _) => false,
                        (Some((held, _)), SqlConditionOn::BecomesTrue) => holds && !held,
                        (Some((_, before)), SqlConditionOn::Changes) => *before != print,
                    };
                    let state = format!("{sig} {} {print}", u8::from(holds));
                    let changed = known.as_ref() != Some(&(holds, print.clone()));
                    w.known = Some(Some((holds, print)));
                    drop(map);
                    if fire {
                        let active = in_active_period(&t.definition, at);
                        let what = match on {
                            SqlConditionOn::BecomesTrue => "the condition became true",
                            SqlConditionOn::Changes => "the condition's value changed",
                        };
                        let e = DetectedEvent {
                            key: format!("sql:{}", fmt_time(at)),
                            at,
                            run: active,
                            reason: if active {
                                what.to_string()
                            } else {
                                format!("{what}; {OUTSIDE_PERIOD}")
                            },
                        };
                        self.commit(
                            holder,
                            &t.id,
                            &[e],
                            at,
                            Some(("sql_state", &state)),
                            now,
                            report,
                        )?;
                    } else if changed {
                        self.sched.lock().ledger().record_event(
                            Some(&t.id),
                            "sql_state",
                            &state,
                            now,
                        )?;
                    }
                    map = self.sql_watch.lock();
                }
            }
        }
        let Some(w) = map.get_mut(&t.id) else {
            return Ok(());
        };
        let due = w.started.is_none_or(|s| now - s >= every);
        if due {
            w.started = Some(now);
            let (project, conn, db, query) = (
                PathBuf::from(&target.project_path),
                connection_id.clone(),
                database.clone(),
                sql.clone(),
            );
            match std::thread::Builder::new()
                .name("hds-sql-condition".into())
                .spawn(move || probe.first_value(&project, &conn, &db, &query))
            {
                Ok(h) => w.running = Some(h),
                Err(e) => {
                    drop(map);
                    self.note_problem(
                        &t.id,
                        Some(format!("the condition could not be checked: {e}")),
                        now,
                    );
                    return Ok(());
                }
            }
        }
        let next = w.started.unwrap_or(now) + every;
        report.tick.next_wake = Some(report.tick.next_wake.map_or(next, |n| n.min(next)));
        Ok(())
    }

    /// Commit events; `None` when the lease was lost (detection stops) or
    /// the trigger was removed meanwhile.
    #[allow(clippy::too_many_arguments)]
    fn commit(
        &self,
        holder: &str,
        id: &str,
        events: &[DetectedEvent],
        until: DateTime<Utc>,
        summary: Option<(&str, &str)>,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<Option<Committed>> {
        let mut s = self.sched.lock();
        match s
            .ledger_mut()
            .commit_events(holder, id, events, until, summary, now)
        {
            Ok(c) => {
                report
                    .detected
                    .extend(c.queued.iter().map(|k| (id.to_string(), k.clone())));
                Ok(Some(c))
            }
            Err(LedgerError::LeaseLost) => {
                report.tick.leader = false;
                Ok(None)
            }
            Err(LedgerError::NoTrigger(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn detect_upstream(
        &self,
        holder: &str,
        t: &TriggerRow,
        pipeline_id: &str,
        on: UpstreamOutcome,
        include_manual: bool,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let since = t
            .last_evaluated_at
            .map_or(t.created_at, |l| l.max(t.created_at));
        let runs = self.sched.lock().ledger().finished_runs(
            pipeline_id,
            since,
            on.statuses(),
            include_manual,
            UPSTREAM_PAGE,
        )?;
        // A full page (only after a very long gap): continue after its last
        // run in the next step.
        let page_end = (runs.len() >= UPSTREAM_PAGE)
            .then(|| runs.last().map(|r| r.finished_at))
            .flatten();
        let mut events = Vec::new();
        for r in runs {
            let active = in_active_period(&t.definition, r.finished_at);
            let what = format!("run {} of the pipeline it waits for {}", r.id, r.status);
            events.push(DetectedEvent {
                key: format!("run:{}", r.id),
                at: r.finished_at,
                run: active,
                reason: if active {
                    what
                } else {
                    format!("{what}; {OUTSIDE_PERIOD}")
                },
            });
        }
        let until = page_end.unwrap_or(now - Duration::seconds(UPSTREAM_OVERLAP_SECS));
        if events.is_empty() && until - since < Duration::hours(1) {
            return Ok(());
        }
        self.commit(holder, &t.id, &events, until, None, now, report)?;
        if page_end.is_some() {
            report.tick.next_wake = Some(now);
        }
        Ok(())
    }

    /// Whether pipeline run `run_id` was started by a data-quality trigger,
    /// directly or through pipeline-finished triggers.
    fn remediation(&self, run_id: i64) -> JobResult<bool> {
        let s = self.sched.lock();
        let mut id = run_id;
        for _ in 0..MAX_CAUSE_CHAIN {
            let Some((_, key)) = s.ledger().run_cause(id)? else {
                return Ok(false);
            };
            if key.starts_with("quality:") {
                return Ok(true);
            }
            match key.strip_prefix("run:").and_then(|r| r.parse::<i64>().ok()) {
                Some(upstream) => id = upstream,
                None => return Ok(false),
            }
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn detect_quality(
        &self,
        holder: &str,
        t: &TriggerRow,
        asset: &str,
        statuses: &[&str],
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let source = self.quality.lock().clone();
        let Some(source) = source else {
            self.note_problem(
                &t.id,
                Some("data-quality results cannot be read by this process".into()),
                now,
            );
            return Ok(());
        };
        let Some(target) = self.sched.lock().ledger().target(&t.id)? else {
            return Ok(());
        };
        let since = t
            .last_evaluated_at
            .map_or(t.created_at, |l| l.max(t.created_at));
        let runs = match source.finished_since(Path::new(&target.project_path), since, QUALITY_PAGE)
        {
            Ok(r) => {
                self.note_problem(&t.id, None, now);
                r
            }
            Err(e) => {
                self.note_problem(&t.id, Some(e), now);
                return Ok(());
            }
        };
        let page_end = (runs.len() >= QUALITY_PAGE)
            .then(|| runs.last().map(|r| r.finished_at))
            .flatten();
        let mut events = Vec::new();
        for r in runs {
            let mut tables: Vec<&str> = r
                .broken
                .iter()
                .filter(|(a, st)| {
                    (asset.is_empty() || a == asset) && statuses.contains(&st.as_str())
                })
                .map(|(a, _)| a.as_str())
                .collect();
            tables.sort_unstable();
            tables.dedup();
            if tables.is_empty() {
                continue;
            }
            let what = format!(
                "quality run {} found rules that do not hold on {}",
                r.id,
                tables
                    .iter()
                    .map(|a| table_name(a))
                    .collect::<Vec<String>>()
                    .join(", ")
            );
            let looped = match r.pipeline_run {
                Some(run) => self.remediation(run)?,
                None => false,
            };
            let active = in_active_period(&t.definition, r.finished_at);
            events.push(DetectedEvent {
                key: format!("quality:{}", r.id),
                at: r.finished_at,
                run: active && !looped,
                reason: if looped {
                    format!(
                        "{what}; it was checked by a run a data-quality trigger started, which does not start remediation again"
                    )
                } else if active {
                    what
                } else {
                    format!("{what}; {OUTSIDE_PERIOD}")
                },
            });
        }
        let until = page_end.unwrap_or(now - Duration::seconds(UPSTREAM_OVERLAP_SECS));
        if events.is_empty() && until - since < Duration::hours(1) {
            return Ok(());
        }
        self.commit(holder, &t.id, &events, until, None, now, report)?;
        if page_end.is_some() {
            report.tick.next_wake = Some(now);
        }
        Ok(())
    }

    fn note_problem(&self, id: &str, problem: Option<String>, now: DateTime<Utc>) {
        let changed = {
            let mut w = self.watch.lock();
            let st = w.entry(id.to_string()).or_default();
            if st.problem == problem {
                false
            } else {
                st.problem = problem.clone();
                true
            }
        };
        if changed {
            let (kind, detail) = match &problem {
                Some(p) => ("watch_problem", p.clone()),
                None => ("watch_ok", "it can be checked again".to_string()),
            };
            let _ = self
                .sched
                .lock()
                .ledger()
                .record_event(Some(id), kind, &detail, now);
        }
    }

    fn detect_files(
        &self,
        holder: &str,
        t: &TriggerRow,
        (folder, pattern, recursive): (&str, &str, bool),
        stable_secs: u64,
        now: DateTime<Utc>,
        report: &mut StepReport,
    ) -> JobResult<()> {
        let poll = now + Duration::seconds(FILE_POLL_SECS);
        report.tick.next_wake = Some(report.tick.next_wake.map_or(poll, |w| w.min(poll)));
        let matcher = match FilePattern::new(pattern) {
            Ok(m) => m,
            Err(why) => {
                self.note_problem(&t.id, Some(why), now);
                return Ok(());
            }
        };
        let sig = event_source(&t.definition.schedule).unwrap_or_default();
        let need_known = {
            let mut w = self.watch.lock();
            let st = w.entry(t.id.clone()).or_default();
            if st.sig != sig {
                *st = WatchState {
                    sig,
                    ..WatchState::default()
                };
            }
            st.known.is_none()
        };
        if need_known {
            let keys = self.sched.lock().ledger().occurrence_keys(&t.id, "file:")?;
            if let Some(st) = self.watch.lock().get_mut(&t.id) {
                st.known = Some(keys);
            }
        }
        let baseline = t.last_evaluated_at.is_none();
        // The folder is read with no lock held.
        let scan = match watch::scan(Path::new(folder), &matcher, recursive) {
            Ok(scan) => scan,
            Err(ScanError::Missing) if baseline => {
                self.note_problem(&t.id, Some("the folder does not exist yet".into()), now);
                let detail = format!(
                    "watching {folder} for {pattern}; the folder does not exist yet, so every matching file that appears in it will start a run"
                );
                self.commit(
                    holder,
                    &t.id,
                    &[],
                    now,
                    Some(("watching", &detail)),
                    now,
                    report,
                )?;
                return Ok(());
            }
            Err(e) => {
                self.note_problem(&t.id, Some(e.to_string()), now);
                return Ok(());
            }
        };
        self.note_problem(&t.id, None, now);
        let settle = Duration::seconds(stable_secs.min(i64::MAX as u64) as i64);
        let active = in_active_period(&t.definition, now);
        let mut events = Vec::new();
        let mut more = false;
        let mut truncated_now = false;
        {
            let mut w = self.watch.lock();
            let Some(st) = w.get_mut(&t.id) else {
                return Ok(());
            };
            if scan.truncated && !st.truncated_noted {
                st.truncated_noted = true;
                truncated_now = true;
            }
            let known = st.known.get_or_insert_with(HashSet::new);
            let mut present = HashSet::new();
            for f in &scan.files {
                present.insert(f.rel.clone());
                let key = f.key();
                if known.contains(&key) {
                    st.pending.remove(&f.rel);
                    continue;
                }
                if baseline {
                    events.push(DetectedEvent {
                        key,
                        at: now,
                        run: false,
                        reason: format!(
                            "{} was already in the folder when the trigger started watching",
                            f.rel
                        ),
                    });
                    continue;
                }
                let since = match st.pending.get(&f.rel) {
                    Some(p) if p.size == f.size && p.modified_ms == f.modified_ms => p.since,
                    _ => {
                        st.pending.insert(
                            f.rel.clone(),
                            Pending {
                                size: f.size,
                                modified_ms: f.modified_ms,
                                since: now,
                            },
                        );
                        now
                    }
                };
                if now - since < settle {
                    let due = since + settle;
                    report.tick.next_wake = Some(report.tick.next_wake.map_or(due, |w| w.min(due)));
                    continue;
                }
                if events.len() >= MAX_EVENT_RUNS {
                    more = true;
                    continue;
                }
                st.pending.remove(&f.rel);
                let what = format!("{} arrived ({} bytes)", f.rel, f.size);
                events.push(DetectedEvent {
                    key,
                    at: now,
                    run: active,
                    reason: if active {
                        what
                    } else {
                        format!("{what}; {OUTSIDE_PERIOD}")
                    },
                });
            }
            st.pending.retain(|rel, _| present.contains(rel));
        }
        if truncated_now {
            let _ = self.sched.lock().ledger().record_event(
                Some(&t.id),
                "watch_truncated",
                &format!(
                    "the folder holds more than {} matching files; only the first {} by path are watched",
                    watch::MAX_SCAN_FILES,
                    watch::MAX_SCAN_FILES
                ),
                now,
            );
        }
        if more {
            report.tick.next_wake = Some(now);
        }
        if !baseline && events.is_empty() {
            return Ok(());
        }
        let detail = format!(
            "watching {folder} for {pattern}; {} file(s) already there will not start runs",
            events.len()
        );
        let summary = baseline.then_some(("watching", detail.as_str()));
        if self
            .commit(holder, &t.id, &events, now, summary, now, report)?
            .is_some()
            && let Some(st) = self.watch.lock().get_mut(&t.id)
            && let Some(known) = st.known.as_mut()
        {
            known.extend(events.into_iter().map(|e| e.key));
        }
        Ok(())
    }

    /// Wake the loop now (a run was queued or finished).
    pub fn poke(&self) {
        self.wake.lock().poke = true;
        self.wake_cv.notify_all();
    }

    /// Start the background loop (no-op if it runs). Marks abandoned
    /// requests failed first.
    pub fn start_loop(self: &Arc<Self>) -> JobResult<()> {
        let mut slot = self.loop_thread.lock();
        if slot.as_ref().is_some_and(|h| !h.is_finished()) {
            return Ok(());
        }
        // Requests left dispatched by an earlier process; on a later start in
        // this process, dispatched requests are this process's own runs.
        if !self.recovered.swap(true, Ordering::SeqCst) {
            self.recover()?;
            if self.counts_own_start.load(Ordering::SeqCst) {
                self.note_app_start();
            }
        }
        *self.wake.lock() = Wake::default();
        let me = self.clone();
        let handle = std::thread::Builder::new()
            .name("scheduler".into())
            .spawn(move || me.run_loop())
            .map_err(|e| JobError::Invalid(format!("the scheduler could not start: {e}")))?;
        *slot = Some(handle);
        self.status.lock().looping = true;
        Ok(())
    }

    fn run_loop(self: Arc<Self>) {
        loop {
            if self.wake.lock().stop {
                break;
            }
            let next = match self.step() {
                Ok(r) => r.tick.next_wake,
                Err(e) => {
                    self.status.lock().last_error = Some(e.to_string());
                    None
                }
            };
            let wait = next
                .map(|t| (t - self.now()).to_std().unwrap_or(StdDuration::ZERO))
                .unwrap_or(MAX_WAKE)
                .clamp(StdDuration::from_millis(200), MAX_WAKE);
            let (wall, mono) = (self.now(), Instant::now());
            let deadline = mono + wait;
            let mut w = self.wake.lock();
            while !w.stop && !w.poke {
                if self.wake_cv.wait_until(&mut w, deadline).timed_out() {
                    break;
                }
            }
            w.poke = false;
            if w.stop {
                break;
            }
            drop(w);
            let now = self.now();
            if let Some(asleep) = crate::sessions::slept(now - wall, mono.elapsed()) {
                self.note_resume(now, asleep);
            }
        }
        self.status.lock().looping = false;
    }

    /// Stop the loop, cancel runs in progress and wait up to `grace` for
    /// them to end, then give the lease up. Runs still going after that are
    /// recorded as interrupted when the store is next opened.
    pub fn stop(&self, grace: StdDuration) {
        self.wake.lock().stop = true;
        self.wake_cv.notify_all();
        if let Some(h) = self.loop_thread.lock().take() {
            let _ = h.join();
        }
        for r in self.running.lock().values() {
            r.cancel.cancel();
        }
        let deadline = Instant::now() + grace;
        let mut running = self.running.lock();
        while !running.is_empty() {
            if self
                .finished_cv
                .wait_until(&mut running, deadline)
                .timed_out()
            {
                break;
            }
        }
        drop(running);
        let _ = self.sched.lock().shutdown();
        let mut st = self.status.lock();
        st.looping = false;
        st.leader = false;
    }

    /// Wait (in tests) until no run is in progress, or `timeout`.
    pub fn wait_idle(&self, timeout: StdDuration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut running = self.running.lock();
        while !running.is_empty() {
            if self
                .finished_cv
                .wait_until(&mut running, deadline)
                .timed_out()
            {
                return running.is_empty();
            }
        }
        true
    }

    /// Wait (in tests) until no SQL condition check is running, or
    /// `timeout`, so the next step handles what they found.
    pub fn wait_condition_checks(&self, timeout: StdDuration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let busy = self
                .sql_watch
                .lock()
                .values()
                .any(|w| w.running.as_ref().is_some_and(|h| !h.is_finished()));
            if !busy {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(StdDuration::from_millis(5));
        }
    }

    pub fn status(&self) -> JobStatus {
        let running = self.running.lock().len();
        let mut st = self.status.lock().clone();
        st.running = running;
        st
    }

    // ---- triggers ---------------------------------------------------------------------

    /// Create or update trigger `id`: check the schedule, publish `pipeline`
    /// as it is (a new version only if it changed) and pin that version.
    #[allow(clippy::too_many_arguments)]
    pub fn save_trigger(
        &self,
        id: &str,
        name: &str,
        def: &TriggerDefinition,
        enabled: bool,
        pipeline: &Pipeline,
        project_path: &str,
        max_concurrent: u32,
    ) -> JobResult<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(JobError::Invalid("give the trigger a name".into()));
        }
        def.schedule
            .compile()
            .map_err(|e| JobError::Invalid(e.to_string()))?;
        hds_scheduler::compile_windows(&def.maintenance).map_err(JobError::Invalid)?;
        if !def.maintenance.is_empty() && def.schedule.is_event() {
            return Err(JobError::Invalid(
                "maintenance windows apply to timed schedules only".into(),
            ));
        }
        if let (Some(a), Some(b)) = (def.active_from, def.active_until)
            && b <= a
        {
            return Err(JobError::Invalid(
                "the end of the active period must be after its start".into(),
            ));
        }
        if !(1..=16).contains(&max_concurrent) {
            return Err(JobError::Invalid(
                "runs at once must be between 1 and 16".into(),
            ));
        }
        match &def.schedule {
            Schedule::FileArrival {
                folder, pattern, ..
            } => {
                if !Path::new(folder.trim()).is_absolute() {
                    return Err(JobError::Invalid(
                        "choose the folder to watch by its full path".into(),
                    ));
                }
                FilePattern::new(pattern).map_err(JobError::Invalid)?;
            }
            Schedule::PipelineFinished { pipeline_id, .. } => {
                self.check_chain(id, pipeline_id, &pipeline.id)?;
            }
            _ => {}
        }
        let snapshot = self.store.publish(pipeline)?;
        let target = TargetRow {
            pipeline_id: pipeline.id.clone(),
            snapshot_id: snapshot.id,
            project_path: project_path.to_string(),
            max_concurrent,
        };
        let mut s = self.sched.lock();
        let now = s.clock().now();
        let before = s
            .ledger()
            .trigger(id)
            .ok()
            .and_then(|t| event_source(&t.definition.schedule));
        s.ledger_mut()
            .save_trigger(id, name, def, enabled, &target, now)?;
        let after = event_source(&def.schedule);
        if after.is_some() && after != before {
            // It watches something new: events from before do not count.
            Self::restart_events(s.ledger(), id, &def.schedule, now)?;
            self.watch.lock().remove(id);
        }
        Ok(snapshot.version)
    }

    /// Start an event trigger's detection afresh from `now`: upstream runs
    /// and data-quality runs that finished before do not count, and files
    /// already in the folder are noted, not run.
    fn restart_events(
        ledger: &Ledger,
        id: &str,
        schedule: &Schedule,
        now: DateTime<Utc>,
    ) -> JobResult<()> {
        match schedule {
            Schedule::PipelineFinished { .. }
            | Schedule::QualityResult { .. }
            | Schedule::CustomEvent { .. }
            | Schedule::Login { .. } => ledger.restart_evaluation(id, Some(now))?,
            Schedule::FileArrival { .. } | Schedule::SqlCondition { .. } => {
                ledger.restart_evaluation(id, None)?
            }
            _ => {}
        }
        Ok(())
    }

    /// Refuse an upstream-completion trigger that would make runs start
    /// each other in a loop.
    fn check_chain(&self, id: &str, upstream: &str, target: &str) -> JobResult<()> {
        if upstream == target {
            return Err(JobError::Invalid(
                "a pipeline cannot be started by its own runs finishing; choose another pipeline to wait for".into(),
            ));
        }
        let s = self.sched.lock();
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for t in s.ledger().triggers(false)? {
            if t.id == id {
                continue;
            }
            if let Schedule::PipelineFinished { pipeline_id, .. } = &t.definition.schedule
                && let Some(tg) = s.ledger().target(&t.id)?
            {
                edges
                    .entry(pipeline_id.clone())
                    .or_default()
                    .push(tg.pipeline_id);
            }
        }
        // Does a run of `target` lead, through other triggers, to `upstream`?
        let mut seen = HashSet::new();
        let mut stack = vec![target.to_string()];
        while let Some(p) = stack.pop() {
            if p == upstream {
                return Err(JobError::Invalid(
                    "other triggers already start the pipeline to wait for when this one finishes; this would make runs start each other in a loop".into(),
                ));
            }
            if seen.insert(p.clone())
                && let Some(next) = edges.get(&p)
            {
                stack.extend(next.iter().cloned());
            }
        }
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> JobResult<()> {
        let s = self.sched.lock();
        let now = s.clock().now();
        let was = s.ledger().trigger(id)?;
        s.ledger().set_enabled(id, enabled, now)?;
        if enabled && !was.enabled {
            // Events while it was off do not count.
            Self::restart_events(s.ledger(), id, &was.definition.schedule, now)?;
            self.watch.lock().remove(id);
        }
        s.ledger().record_event(
            Some(id),
            if enabled { "enabled" } else { "disabled" },
            if enabled {
                "the trigger was turned on"
            } else {
                "the trigger was turned off; queued scheduled runs are cancelled"
            },
            now,
        )?;
        Ok(())
    }

    /// Remove the trigger (its history stays), cancel its queued requests
    /// and its runs in progress.
    pub fn delete_trigger(&self, id: &str) -> JobResult<()> {
        {
            let mut s = self.sched.lock();
            let now = s.clock().now();
            s.ledger_mut().delete_trigger(id, now)?;
        }
        for r in self.running.lock().values() {
            if r.trigger_id == id {
                r.cancel.cancel();
            }
        }
        Ok(())
    }

    /// Queue a run of the trigger now, outside its schedule. Works on a
    /// turned-off trigger too (to try it before turning it on).
    pub fn run_now(&self, id: &str) -> JobResult<i64> {
        let request = {
            let mut s = self.sched.lock();
            let now = s.clock().now();
            if s.ledger().target(id)?.is_none() {
                return Err(JobError::Invalid(
                    "the trigger has no pipeline to run; edit and save it".into(),
                ));
            }
            s.ledger_mut().queue_manual(id, now, "run now, by you")?
        };
        self.poke();
        Ok(request)
    }

    /// Cancel the runs of a trigger that are in progress.
    pub fn cancel_runs(&self, id: &str) -> usize {
        let running = self.running.lock();
        let mut n = 0;
        for r in running.values().filter(|r| r.trigger_id == id) {
            r.cancel.cancel();
            n += 1;
        }
        n
    }

    /// Cancel one scheduled run in progress. False if it is not one.
    pub fn cancel_run(&self, run_id: i64) -> bool {
        let running = self.running.lock();
        match running.values().find(|r| r.run_id == run_id) {
            Some(r) => {
                r.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Run ids in progress, by trigger id.
    pub fn running_runs(&self) -> Vec<(String, i64)> {
        self.running
            .lock()
            .values()
            .map(|r| (r.trigger_id.clone(), r.run_id))
            .collect()
    }

    pub fn triggers(&self) -> JobResult<Vec<TriggerInfo>> {
        let s = self.sched.lock();
        let now = s.clock().now();
        let running = self.running.lock();
        let watch = self.watch.lock();
        let mut out = Vec::new();
        for t in s.ledger().triggers(false)? {
            let target = s.ledger().target(&t.id)?;
            let snap = target
                .as_ref()
                .and_then(|tg| self.store.snapshot(tg.snapshot_id).ok());
            let version = snap.as_ref().map(|s| s.version);
            let source_commit = snap.map(|s| s.pipeline.source_commit).unwrap_or_default();
            let next_run = if t.enabled { next_due(&t, now) } else { None };
            let last = s.ledger().history(&t.id, 1)?.into_iter().next();
            let n = running.values().filter(|r| r.trigger_id == t.id).count();
            let problem = if t.enabled {
                watch.get(&t.id).and_then(|w| w.problem.clone())
            } else {
                None
            };
            out.push(TriggerInfo {
                trigger: t,
                target,
                version,
                source_commit,
                next_run,
                last,
                running: n,
                problem,
            });
        }
        Ok(out)
    }

    pub fn history(&self, id: &str, limit: usize) -> JobResult<Vec<HistoryRow>> {
        Ok(self
            .sched
            .lock()
            .ledger()
            .history(id, limit.clamp(1, 1000))?)
    }

    pub fn events(&self, id: Option<&str>, limit: usize) -> JobResult<Vec<EventRow>> {
        Ok(self
            .sched
            .lock()
            .ledger()
            .events(id, limit.clamp(1, 1000))?)
    }

    pub fn now_utc(&self) -> DateTime<Utc> {
        self.now()
    }
}

/// A table's name from its catalogue key: the part after the last `/`,
/// with the escapes of catalogue keys undone.
fn table_name(key: &str) -> String {
    key.rsplit('/')
        .next()
        .unwrap_or(key)
        .replace("%2F", "/")
        .replace("%25", "%")
}

/// When a trigger is next due after `now`, within its active period.
pub fn next_due(t: &TriggerRow, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let from = t.last_evaluated_at.unwrap_or(now).max(now).max(
        t.definition
            .active_from
            .map(|a| a - Duration::seconds(1))
            .unwrap_or(now),
    );
    preview(&t.definition, from, 1)
        .ok()?
        .into_iter()
        .next()
        .map(|o| o.scheduled_for)
}

/// The next `count` occurrences of a definition after `after`, within its
/// active period (for the editor's preview).
/// Most occurrences [`calendar`] lists for one trigger.
pub const CALENDAR_MAX_PER_TRIGGER: usize = 500;

/// Occurrences of a timed definition with `from < at <= until`, within its
/// active period, at most `max`, each with what a maintenance window does
/// to it. Event triggers have none.
pub fn calendar(
    def: &TriggerDefinition,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    max: usize,
) -> Result<Vec<(Occurrence, Option<String>)>, String> {
    if def.schedule.is_event() {
        return Ok(Vec::new());
    }
    let compiled = def.schedule.compile().map_err(|e| e.to_string())?;
    let windows = hds_scheduler::compile_windows(&def.maintenance)?;
    let after = def
        .active_from
        .map_or(from, |a| from.max(a - Duration::milliseconds(1)));
    let until = def.active_until.map_or(until, |u| until.min(u));
    let mut out = Vec::new();
    compiled.scan(after, until, &mut |o| {
        if out.len() == max {
            return false;
        }
        let note = hds_scheduler::maintenance::note_at(&windows, o.scheduled_for);
        out.push((o, note));
        true
    });
    Ok(out)
}

pub fn preview(
    def: &TriggerDefinition,
    after: DateTime<Utc>,
    count: usize,
) -> Result<Vec<Occurrence>, String> {
    let compiled = def.schedule.compile().map_err(|e| e.to_string())?;
    let mut after = after;
    if let Some(a) = def.active_from
        && a > after
    {
        after = a - Duration::seconds(1);
    }
    let horizon = match &def.schedule {
        Schedule::OneTime { .. } => Duration::days(366 * 100),
        _ => Duration::days(400),
    };
    let mut out = Vec::new();
    while out.len() < count.min(100) {
        let Some(o) = compiled.next_after(after, horizon) else {
            break;
        };
        if def.active_until.is_some_and(|u| o.scheduled_for > u) {
            break;
        }
        after = o.scheduled_for;
        out.push(o);
    }
    Ok(out)
}
