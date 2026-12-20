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
//! On start, requests a previous process left `dispatched` are marked
//! failed; [`RunStore::open`] marks their runs interrupted.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use hds_scheduler::{
    Clock, EventRow, HistoryRow, Ledger, LedgerError, Occurrence, Schedule, Scheduler,
    SchedulerConfig, TargetRow, TickReport, TriggerDefinition, TriggerRow,
};
use parking_lot::{Condvar, Mutex};

use crate::exec::{ActivityHost, CancelToken, NoObserver, RunStatus, Sleeper};
use crate::pipeline::Pipeline;
use crate::store::{RunStore, StoreError};

/// Longest time between two scheduler ticks of the loop.
pub const MAX_WAKE: StdDuration = StdDuration::from_secs(30);

/// Most runs started by schedules at once, by default.
pub const DEFAULT_GLOBAL_LIMIT: usize = 2;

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

/// A trigger with what it starts and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggerInfo {
    pub trigger: TriggerRow,
    pub target: Option<TargetRow>,
    /// The published version number of the pinned snapshot.
    pub version: Option<i64>,
    /// When it is next due (none when disabled, ended or never again).
    pub next_run: Option<DateTime<Utc>>,
    /// The most recent occurrence and its outcome.
    pub last: Option<HistoryRow>,
    /// Runs of this trigger in progress.
    pub running: usize,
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
}

/// What one step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepReport {
    pub tick: TickReport,
    /// (request id, run id) started.
    pub started: Vec<(i64, i64)>,
    /// Requests that could not start and were ended, with why.
    pub dropped: Vec<(i64, String)>,
}

struct Running {
    trigger_id: String,
    run_id: i64,
    cancel: CancelToken,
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
}

fn started_by(trigger: &str, key: &str) -> String {
    if key.starts_with("manual:") {
        format!("run now: {trigger}")
    } else {
        format!("schedule: {trigger}")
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
        }
    }

    fn now(&self) -> DateTime<Utc> {
        self.sched.lock().clock().now()
    }

    // ---- the loop --------------------------------------------------------------------

    /// Mark requests a previous process left running as failed. Call once
    /// before the first step. Returns how many.
    pub fn recover(&self) -> JobResult<usize> {
        let mut s = self.sched.lock();
        let now = s.clock().now();
        Ok(s.ledger_mut().fail_abandoned(now)?)
    }

    /// Evaluate the triggers and start what is queued, within the limits.
    pub fn step(self: &Arc<Self>) -> JobResult<StepReport> {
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
            self.dispatch(&mut report)?;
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
            let deadline = Instant::now() + wait;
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
        let snapshot = self.store.publish(pipeline)?;
        let target = TargetRow {
            pipeline_id: pipeline.id.clone(),
            snapshot_id: snapshot.id,
            project_path: project_path.to_string(),
            max_concurrent,
        };
        let mut s = self.sched.lock();
        let now = s.clock().now();
        s.ledger_mut()
            .save_trigger(id, name, def, enabled, &target, now)?;
        Ok(snapshot.version)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> JobResult<()> {
        let s = self.sched.lock();
        let now = s.clock().now();
        s.ledger().set_enabled(id, enabled, now)?;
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
        let mut out = Vec::new();
        for t in s.ledger().triggers(false)? {
            let target = s.ledger().target(&t.id)?;
            let version = match &target {
                Some(tg) => self.store.snapshot(tg.snapshot_id).ok().map(|s| s.version),
                None => None,
            };
            let next_run = if t.enabled { next_due(&t, now) } else { None };
            let last = s.ledger().history(&t.id, 1)?.into_iter().next();
            let n = running.values().filter(|r| r.trigger_id == t.id).count();
            out.push(TriggerInfo {
                trigger: t,
                target,
                version,
                next_run,
                last,
                running: n,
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
