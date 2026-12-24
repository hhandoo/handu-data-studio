//! The DAG executor.
//!
//! - An activity starts once every dependency has ended in a way its
//!   condition accepts ([`Condition`]). As soon as one dependency ends in a
//!   way its condition does not accept, the activity is **skipped**.
//! - Up to `max_parallel` activities run at once, in pipeline order among
//!   those ready.
//! - A failed or timed-out attempt is retried as its [`RetryPolicy`] says,
//!   after a delay that grows by its backoff.
//! - A timeout or a cancelled run signals the attempt's [`CancelToken`]. The
//!   executor waits a short grace period for the activity to stop, then
//!   gives up on it and moves on.
//! - The run **fails** when an activity failed and no activity handles that
//!   failure (depends on it with `failed` or `completed`), as with a
//!   try/catch. It is **cancelled** when it was cancelled before finishing.
//!
//! [`RetryPolicy`]: crate::pipeline::RetryPolicy

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::pipeline::{Activity, ActivityKind, Condition, Pipeline};
use crate::validate::{Issue, validate};

/// A cancellation signal shared by a run and its attempts. An attempt's
/// token is cancelled with the run, or on its own when it times out.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    run: Arc<AtomicBool>,
    own: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        let flag = Arc::new(AtomicBool::new(false));
        Self {
            run: flag.clone(),
            own: flag,
        }
    }

    /// A token cancelled with this one, or on its own.
    pub fn child(&self) -> Self {
        Self {
            run: self.run.clone(),
            own: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.own.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.run.load(Ordering::SeqCst) || self.own.load(Ordering::SeqCst)
    }

    fn run_cancelled(&self) -> bool {
        self.run.load(Ordering::SeqCst)
    }
}

/// What an activity is given when it runs.
#[derive(Debug, Clone)]
pub struct ActivityContext {
    /// The id of the pipeline being run.
    pub pipeline_id: String,
    pub run_id: i64,
    pub attempt: u32,
    /// Cancelled when the run is cancelled or the attempt timed out; hosts
    /// must check it and stop.
    pub cancel: CancelToken,
    /// The run variables as they were when the attempt started.
    pub variables: BTreeMap<String, serde_json::Value>,
}

/// Carries out the activities that need connections, sessions or files
/// (`sql`, `copy`, `run_recipe`, `data_quality`, `notebook`). The output is a small JSON value (rows
/// written, statements run…), recorded with the attempt; never result rows.
pub trait ActivityHost: Send + Sync {
    fn run(&self, activity: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String>;

    /// Pipeline `id` of the run's project, for Execute pipeline activities
    /// run from the editor (scheduled runs carry a pinned copy).
    fn pipeline(&self, id: &str) -> Result<crate::Pipeline, String> {
        Err(format!(
            "pipeline {id} cannot be read here: this host runs no other pipelines"
        ))
    }
}

/// How deep Execute pipeline activities may nest.
pub const MAX_PIPELINE_DEPTH: usize = 8;

/// Waits (retry delays, `wait` activities). Returns false when the token
/// was cancelled before the time was up.
pub trait Sleeper: Send + Sync {
    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> bool;
}

/// Sleeps in short steps so a cancellation is noticed quickly.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> bool {
        let end = Instant::now() + duration;
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let now = Instant::now();
            if now >= end {
                return true;
            }
            std::thread::sleep((end - now).min(Duration::from_millis(50)));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Skipped,
    Cancelled,
    /// Not run because it is disabled; counts as succeeded.
    Disabled,
    /// Not run because it succeeded in the run being resumed; counts as
    /// succeeded, with that run's output.
    Reused,
}

impl ActivityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
            Self::Disabled => "disabled",
            Self::Reused => "reused",
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }

    fn succeeded(self) -> bool {
        matches!(self, Self::Succeeded | Self::Disabled | Self::Reused)
    }

    fn failed(self) -> bool {
        matches!(self, Self::Failed | Self::TimedOut)
    }

    fn satisfies(self, condition: Condition) -> bool {
        match condition {
            Condition::Succeeded => self.succeeded(),
            Condition::Failed => self.failed(),
            Condition::Completed => self.succeeded() || self.failed(),
            Condition::Skipped => self == Self::Skipped,
            // Decided with the output, in `readiness`.
            Condition::True | Condition::False => self.succeeded(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Succeeded,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// What happened during a run, in order, for history and live monitors.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    AttemptStarted {
        activity: String,
        attempt: u32,
    },
    AttemptFinished {
        activity: String,
        attempt: u32,
        status: ActivityStatus,
        message: String,
        output: serde_json::Value,
    },
    /// Skipped, disabled, reused or cancelled before starting.
    NotRun {
        activity: String,
        status: ActivityStatus,
        message: String,
        output: serde_json::Value,
    },
    VariableSet {
        variable: String,
        value: serde_json::Value,
    },
}

pub trait RunObserver: Send + Sync {
    fn event(&self, event: &RunEvent);
}

/// Ignores events.
pub struct NoObserver;

impl RunObserver for NoObserver {
    fn event(&self, _: &RunEvent) {}
}

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Shown to activities as [`ActivityContext::run_id`].
    pub run_id: i64,
    /// Outputs of activities that succeeded in the run being resumed; they
    /// are not run again.
    pub reuse: BTreeMap<String, serde_json::Value>,
    /// Starting values that replace the pipeline's.
    pub variables: BTreeMap<String, serde_json::Value>,
    /// How long a timed-out or cancelled attempt may take to stop before it
    /// is given up on. Defaults to 5 seconds.
    pub grace: Option<Duration>,
    /// A run a schedule started: only then may an Execute pipeline, For
    /// each or Until activity run the child copy the schedule pinned when
    /// it was saved. Any other run refuses a document that carries one
    /// (F4).
    pub scheduled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActivityResult {
    pub status: ActivityStatus,
    pub attempts: u32,
    pub message: String,
    pub output: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunOutcome {
    pub status: RunStatus,
    /// The first unhandled failure, or why the run was cancelled.
    pub message: String,
    pub activities: BTreeMap<String, ActivityResult>,
    pub variables: BTreeMap<String, serde_json::Value>,
}

struct Shared {
    host: Arc<dyn ActivityHost>,
    sleeper: Arc<dyn Sleeper>,
    observer: Arc<dyn RunObserver>,
    grace: Duration,
    pipeline_id: String,
    run_id: i64,
    /// The pipelines this run is inside of, outermost first, ending with
    /// this one: an Execute pipeline activity may not call one of them.
    chain: Vec<String>,
    /// [`RunOptions::scheduled`].
    scheduled: bool,
}

/// Run `pipeline` to the end. Refuses a pipeline with validation issues.
pub fn execute(
    pipeline: &Pipeline,
    host: Arc<dyn ActivityHost>,
    sleeper: Arc<dyn Sleeper>,
    observer: Arc<dyn RunObserver>,
    cancel: &CancelToken,
    options: RunOptions,
) -> Result<RunOutcome, Vec<Issue>> {
    execute_in(
        pipeline,
        host,
        sleeper,
        observer,
        cancel,
        options,
        Vec::new(),
    )
}

fn execute_in(
    pipeline: &Pipeline,
    host: Arc<dyn ActivityHost>,
    sleeper: Arc<dyn Sleeper>,
    observer: Arc<dyn RunObserver>,
    cancel: &CancelToken,
    options: RunOptions,
    mut chain: Vec<String>,
) -> Result<RunOutcome, Vec<Issue>> {
    chain.push(pipeline.id.clone());
    let issues = validate(pipeline);
    if !issues.is_empty() {
        return Err(issues);
    }
    let shared = Arc::new(Shared {
        host,
        sleeper,
        observer,
        grace: options.grace.unwrap_or(Duration::from_secs(5)),
        pipeline_id: pipeline.id.clone(),
        run_id: options.run_id,
        chain,
        scheduled: options.scheduled,
    });
    let mut variables = pipeline.variables.clone();
    for (k, v) in options.variables {
        if variables.contains_key(&k) {
            variables.insert(k, v);
        }
    }
    let mut results: BTreeMap<String, ActivityResult> = pipeline
        .activities
        .iter()
        .map(|a| {
            (
                a.id.clone(),
                ActivityResult {
                    status: ActivityStatus::Pending,
                    attempts: 0,
                    message: String::new(),
                    output: serde_json::Value::Null,
                },
            )
        })
        .collect();
    let (tx, rx) = mpsc::channel::<(String, ActivityResult)>();
    let mut running = 0usize;
    let limit = pipeline.max_parallel.max(1) as usize;

    loop {
        // Decide what can start, what is skipped and what must wait.
        let mut progressed = true;
        while progressed {
            progressed = false;
            for a in &pipeline.activities {
                if results[&a.id].status != ActivityStatus::Pending {
                    continue;
                }
                let not_run =
                    |status: ActivityStatus, message: String, output: serde_json::Value| {
                        ActivityResult {
                            status,
                            attempts: 0,
                            message,
                            output,
                        }
                    };
                let decided = if cancel.is_cancelled() {
                    Some(not_run(
                        ActivityStatus::Cancelled,
                        "the run was cancelled".into(),
                        serde_json::Value::Null,
                    ))
                } else {
                    match readiness(a, &results) {
                        Readiness::Wait => None,
                        Readiness::Skip(why) => Some(not_run(
                            ActivityStatus::Skipped,
                            why,
                            serde_json::Value::Null,
                        )),
                        Readiness::Ready if !a.enabled => Some(not_run(
                            ActivityStatus::Disabled,
                            "disabled".into(),
                            serde_json::Value::Null,
                        )),
                        Readiness::Ready => options.reuse.get(&a.id).map(|out| {
                            not_run(
                                ActivityStatus::Reused,
                                "succeeded in the run being resumed".into(),
                                out.clone(),
                            )
                        }),
                    }
                };
                if let Some(r) = decided {
                    shared.observer.event(&RunEvent::NotRun {
                        activity: a.id.clone(),
                        status: r.status,
                        message: r.message.clone(),
                        output: r.output.clone(),
                    });
                    results.insert(a.id.clone(), r);
                    progressed = true;
                }
            }
        }
        for a in &pipeline.activities {
            if running >= limit || cancel.is_cancelled() {
                break;
            }
            if results[&a.id].status == ActivityStatus::Pending
                && matches!(readiness(a, &results), Readiness::Ready)
            {
                if let Some(r) = results.get_mut(&a.id) {
                    r.status = ActivityStatus::Running;
                }
                running += 1;
                if let ActivityKind::If {
                    reference,
                    op,
                    value,
                } = &a.kind
                {
                    // Decided here, from what the run knows now: no thread.
                    let outputs: BTreeMap<String, serde_json::Value> = results
                        .iter()
                        .filter(|(_, r)| r.status.succeeded())
                        .map(|(k, r)| (k.clone(), r.output.clone()))
                        .collect();
                    let r = test_if(&shared, a, reference, *op, value, &variables, &outputs);
                    let _ = tx.send((a.id.clone(), r));
                    continue;
                }
                // A ForEach activity reads its list from the run as it is now.
                let outputs: Arc<BTreeMap<String, serde_json::Value>> =
                    Arc::new(if matches!(a.kind, ActivityKind::ForEach { .. }) {
                        results
                            .iter()
                            .filter(|(_, r)| r.status.succeeded())
                            .map(|(k, r)| (k.clone(), r.output.clone()))
                            .collect()
                    } else {
                        BTreeMap::new()
                    });
                let (shared, tx, activity, vars, cancel) = (
                    shared.clone(),
                    tx.clone(),
                    a.clone(),
                    variables.clone(),
                    cancel.clone(),
                );
                std::thread::spawn(move || {
                    let r = run_activity(&shared, &activity, &vars, &outputs, &cancel);
                    let _ = tx.send((activity.id, r));
                });
            }
        }
        if running == 0 {
            break;
        }
        // Wait for an activity to end.
        let Ok((id, r)) = rx.recv() else { break };
        running -= 1;
        if r.status == ActivityStatus::Succeeded
            && let Some(Activity {
                kind: ActivityKind::SetVariable { variable, .. },
                ..
            }) = pipeline.activity(&id)
        {
            variables.insert(variable.clone(), r.output.clone());
            shared.observer.event(&RunEvent::VariableSet {
                variable: variable.clone(),
                value: r.output.clone(),
            });
        }
        results.insert(id, r);
    }

    let unhandled = pipeline.activities.iter().find(|a| {
        results[&a.id].status.failed()
            && !pipeline.activities.iter().any(|b| {
                b.depends_on.iter().any(|d| {
                    d.activity == a.id
                        && matches!(d.condition, Condition::Failed | Condition::Completed)
                })
            })
    });
    let (status, message) = if cancel.is_cancelled()
        && results
            .values()
            .any(|r| r.status == ActivityStatus::Cancelled)
    {
        (RunStatus::Cancelled, "the run was cancelled".to_string())
    } else if let Some(a) = unhandled {
        (
            RunStatus::Failed,
            format!("{}: {}", a.id, results[&a.id].message),
        )
    } else {
        (RunStatus::Succeeded, String::new())
    };
    Ok(RunOutcome {
        status,
        message,
        activities: results,
        variables,
    })
}

enum Readiness {
    Ready,
    Wait,
    Skip(String),
}

fn readiness(a: &Activity, results: &BTreeMap<String, ActivityResult>) -> Readiness {
    let mut waiting = false;
    for d in &a.depends_on {
        let status = results
            .get(&d.activity)
            .map(|r| r.status)
            .unwrap_or(ActivityStatus::Pending);
        if !status.is_terminal() {
            waiting = true;
        } else if let (Condition::True | Condition::False, true) = (d.condition, status.succeeded())
        {
            let want = d.condition == Condition::True;
            let found = results
                .get(&d.activity)
                .and_then(|r| r.output.get("result"))
                .and_then(serde_json::Value::as_bool);
            if found != Some(want) {
                return Readiness::Skip(match found {
                    Some(b) => format!(
                        "\"{}\" found its test {b}, and this activity runs when it is {want}",
                        d.activity
                    ),
                    None => format!(
                        "\"{}\" did not test anything (it is disabled), and this activity runs when it is {want}",
                        d.activity
                    ),
                });
            }
        } else if !status.satisfies(d.condition) {
            return Readiness::Skip(format!(
                "\"{}\" ended {}, and this activity runs when it has {}",
                d.activity,
                status.as_str().replace('_', " "),
                match d.condition {
                    Condition::Succeeded => "succeeded",
                    Condition::Failed => "failed",
                    Condition::Completed => "completed",
                    Condition::Skipped => "been skipped",
                    Condition::True => "found its test true",
                    Condition::False => "found its test false",
                }
            ));
        }
    }
    if waiting {
        Readiness::Wait
    } else {
        Readiness::Ready
    }
}

/// Run a child pipeline to the end, through the same host. Its outcome is
/// returned whatever it is; [`finish_child`] turns it into the activity's.
fn run_child(
    shared: &Shared,
    id: &str,
    parameters: &serde_json::Map<String, serde_json::Value>,
    pinned: Option<&Pipeline>,
    ctx: &ActivityContext,
) -> Result<RunOutcome, String> {
    if shared.chain.iter().any(|c| c == id) {
        return Err(format!(
            "pipeline {id} is already running in this run ({} → {id}); a pipeline cannot run itself",
            shared.chain.join(" → ")
        ));
    }
    if shared.chain.len() >= MAX_PIPELINE_DEPTH {
        return Err(format!(
            "pipelines may run other pipelines at most {MAX_PIPELINE_DEPTH} deep"
        ));
    }
    let child = match pinned {
        Some(p) if shared.scheduled => p.clone(),
        // An embedded copy outside a scheduled run came with the document
        // (a shared or pulled file), not from a schedule: it is never run
        // in place of the child file the person can review (F4).
        Some(_) => {
            return Err(format!(
                "this pipeline carries an embedded copy of pipeline {id}, which only a schedule \
                 may run; open the pipeline again (the copy is dropped when it is read) and run \
                 it from there"
            ));
        }
        None => shared.host.pipeline(id)?,
    };
    if child.id != id {
        return Err(format!(
            "the file of pipeline {id} holds pipeline {}",
            child.id
        ));
    }
    for name in parameters.keys() {
        if !child.variables.contains_key(name) {
            return Err(format!("pipeline {id} has no variable \"{name}\""));
        }
    }
    let options = RunOptions {
        run_id: shared.run_id,
        variables: parameters.clone().into_iter().collect(),
        grace: Some(shared.grace),
        scheduled: shared.scheduled,
        ..RunOptions::default()
    };
    execute_in(
        &child,
        shared.host.clone(),
        shared.sleeper.clone(),
        Arc::new(NoObserver),
        &ctx.cancel,
        options,
        shared.chain.clone(),
    )
    .map_err(|issues| {
        let first: Vec<String> = issues.iter().take(3).map(ToString::to_string).collect();
        format!("pipeline {id} has problems: {}", first.join("; "))
    })
}

/// How a child run ended, as a summary, or why it did not succeed.
fn finish_child(id: &str, out: RunOutcome) -> Result<serde_json::Value, String> {
    let summary = serde_json::json!({
        "pipeline": id,
        "status": out.status.as_str(),
        "activities": out
            .activities
            .iter()
            .map(|(k, r)| (k.clone(), serde_json::json!(r.status.as_str())))
            .collect::<serde_json::Map<_, _>>(),
        "variables": out.variables,
    });
    match out.status {
        RunStatus::Succeeded => Ok(summary),
        RunStatus::Cancelled => Err("stopped".into()),
        RunStatus::Failed => Err(format!("pipeline {id} failed: {}", out.message)),
    }
}

struct ForEachSpec<'a> {
    items: &'a str,
    id: &'a str,
    item_variable: &'a str,
    parameters: &'a serde_json::Map<String, serde_json::Value>,
    parallel: u32,
    pinned: Option<&'a Pipeline>,
}

/// Run the child once per item, up to `parallel` at a time. After a run
/// fails or the attempt is stopped, no further item starts.
fn for_each(
    shared: &Shared,
    spec: ForEachSpec<'_>,
    outputs: &BTreeMap<String, serde_json::Value>,
    ctx: &ActivityContext,
) -> Result<serde_json::Value, String> {
    use crate::validate::{MAX_FOR_EACH_ITEMS, MAX_FOR_EACH_PARALLEL};
    let reference = crate::condition::parse_reference(spec.items)?;
    let list = match crate::condition::resolve(&reference, &ctx.variables, outputs) {
        Some(serde_json::Value::Array(list)) => list.clone(),
        Some(serde_json::Value::Null) | None => {
            return Err(format!("{} has no value", spec.items));
        }
        Some(other) => {
            return Err(format!(
                "{} is {}, not a list",
                spec.items,
                crate::condition::kind_of(other)
            ));
        }
    };
    if list.len() > MAX_FOR_EACH_ITEMS {
        return Err(format!(
            "{} has {} items; a ForEach activity goes through at most {MAX_FOR_EACH_ITEMS}",
            spec.items,
            list.len()
        ));
    }
    let workers = spec.parallel.clamp(1, MAX_FOR_EACH_PARALLEL) as usize;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let ended: std::sync::Mutex<Vec<(usize, Result<(), String>)>> =
        std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers.min(list.len().max(1)) {
            scope.spawn(|| {
                loop {
                    if stop.load(Ordering::SeqCst) || ctx.cancel.is_cancelled() {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(item) = list.get(i) else { return };
                    let mut parameters = spec.parameters.clone();
                    parameters.insert(spec.item_variable.to_string(), item.clone());
                    let r = run_child(shared, spec.id, &parameters, spec.pinned, ctx)
                        .and_then(|out| finish_child(spec.id, out))
                        .map(|_| ());
                    if r.is_err() {
                        stop.store(true, Ordering::SeqCst);
                    }
                    if let Ok(mut e) = ended.lock() {
                        e.push((i, r));
                    }
                }
            });
        }
    });
    let mut ended = ended
        .into_inner()
        .map_err(|_| "a ForEach run stopped unexpectedly")?;
    ended.sort_by_key(|(i, _)| *i);
    if let Some((i, Err(e))) = ended.iter().find(|(_, r)| r.is_err()) {
        // A stop is reported as one, whichever item noticed it first.
        if e == "stopped" || ctx.cancel.is_cancelled() {
            return Err("stopped".into());
        }
        return Err(format!("item {} of {}: {e}", i + 1, list.len()));
    }
    if ctx.cancel.is_cancelled() {
        return Err("stopped".into());
    }
    Ok(serde_json::json!({
        "pipeline": spec.id,
        "items": list.len(),
        "succeeded": ended.len(),
    }))
}

struct UntilSpec<'a> {
    id: &'a str,
    parameters: &'a serde_json::Map<String, serde_json::Value>,
    reference: &'a str,
    op: crate::condition::CompareOp,
    value: &'a serde_json::Value,
    max_iterations: u32,
    delay: Duration,
    pinned: Option<&'a Pipeline>,
}

/// Run the child until the test of how it ended holds.
fn until(
    shared: &Shared,
    spec: UntilSpec<'_>,
    ctx: &ActivityContext,
) -> Result<serde_json::Value, String> {
    let reference = crate::condition::parse_reference(spec.reference)?;
    let mut parameters = spec.parameters.clone();
    let max = spec
        .max_iterations
        .clamp(1, crate::validate::MAX_UNTIL_ITERATIONS);
    for iteration in 1..=max {
        if iteration > 1 && !spec.delay.is_zero() && !shared.sleeper.sleep(spec.delay, &ctx.cancel)
        {
            return Err("stopped".into());
        }
        if ctx.cancel.is_cancelled() {
            return Err("stopped".into());
        }
        let out = run_child(shared, spec.id, &parameters, spec.pinned, ctx)?;
        let outputs: BTreeMap<String, serde_json::Value> = out
            .activities
            .iter()
            .filter(|(_, r)| r.status.succeeded())
            .map(|(k, r)| (k.clone(), r.output.clone()))
            .collect();
        let variables = out.variables.clone();
        finish_child(spec.id, out).map_err(|e| format!("run {iteration}: {e}"))?;
        let left = crate::condition::resolve(&reference, &variables, &outputs);
        let done = crate::condition::compare(left, spec.op, spec.value)
            .map_err(|e| format!("run {iteration}: {e}"))?;
        if done {
            return Ok(serde_json::json!({
                "pipeline": spec.id,
                "iterations": iteration,
                "variables": variables,
            }));
        }
        parameters = variables.into_iter().collect();
    }
    Err(format!(
        "the test still did not hold after {max} run{}",
        if max == 1 { "" } else { "s" }
    ))
}

/// The one attempt of an If activity.
fn test_if(
    shared: &Shared,
    a: &Activity,
    reference: &str,
    op: crate::condition::CompareOp,
    value: &serde_json::Value,
    variables: &BTreeMap<String, serde_json::Value>,
    outputs: &BTreeMap<String, serde_json::Value>,
) -> ActivityResult {
    shared.observer.event(&RunEvent::AttemptStarted {
        activity: a.id.clone(),
        attempt: 1,
    });
    let outcome = crate::condition::parse_reference(reference).and_then(|r| {
        let left = crate::condition::resolve(&r, variables, outputs);
        crate::condition::compare(left, op, value)
    });
    let (status, message, output) = match outcome {
        Ok(b) => (
            ActivityStatus::Succeeded,
            format!("the test is {b}"),
            serde_json::json!({ "result": b }),
        ),
        Err(e) => (ActivityStatus::Failed, e, serde_json::Value::Null),
    };
    shared.observer.event(&RunEvent::AttemptFinished {
        activity: a.id.clone(),
        attempt: 1,
        status,
        message: message.clone(),
        output: output.clone(),
    });
    ActivityResult {
        status,
        attempts: 1,
        message,
        output,
    }
}

/// Every attempt of one activity, with retries.
fn run_activity(
    shared: &Arc<Shared>,
    a: &Activity,
    variables: &BTreeMap<String, serde_json::Value>,
    outputs: &Arc<BTreeMap<String, serde_json::Value>>,
    run_cancel: &CancelToken,
) -> ActivityResult {
    let attempts = 1 + a.retry.count;
    let mut last = ActivityResult {
        status: ActivityStatus::Cancelled,
        attempts: 0,
        message: "the run was cancelled".into(),
        output: serde_json::Value::Null,
    };
    for attempt in 1..=attempts {
        let delay = a.retry.delay_before(attempt);
        if !delay.is_zero() && !shared.sleeper.sleep(delay, run_cancel) {
            return ActivityResult {
                attempts: attempt - 1,
                ..last_cancelled(last)
            };
        }
        if run_cancel.is_cancelled() {
            return ActivityResult {
                attempts: attempt - 1,
                ..last_cancelled(last)
            };
        }
        shared.observer.event(&RunEvent::AttemptStarted {
            activity: a.id.clone(),
            attempt,
        });
        let token = run_cancel.child();
        let ctx = ActivityContext {
            pipeline_id: shared.pipeline_id.clone(),
            run_id: shared.run_id,
            attempt,
            cancel: token.clone(),
            variables: variables.clone(),
        };
        let (status, message, output) = attempt_once(shared, a, ctx, outputs, &token);
        shared.observer.event(&RunEvent::AttemptFinished {
            activity: a.id.clone(),
            attempt,
            status,
            message: message.clone(),
            output: output.clone(),
        });
        last = ActivityResult {
            status,
            attempts: attempt,
            message,
            output,
        };
        if !status.failed() {
            break;
        }
    }
    last
}

fn last_cancelled(last: ActivityResult) -> ActivityResult {
    ActivityResult {
        status: ActivityStatus::Cancelled,
        message: "the run was cancelled".into(),
        output: serde_json::Value::Null,
        ..last
    }
}

/// One attempt, in its own thread so a timeout can give up on it.
fn attempt_once(
    shared: &Arc<Shared>,
    a: &Activity,
    ctx: ActivityContext,
    outputs: &Arc<BTreeMap<String, serde_json::Value>>,
    token: &CancelToken,
) -> (ActivityStatus, String, serde_json::Value) {
    let (tx, rx) = mpsc::channel();
    {
        let (shared, a, outputs) = (shared.clone(), a.clone(), outputs.clone());
        std::thread::spawn(move || {
            let r = match &a.kind {
                ActivityKind::Wait { seconds } => {
                    if shared
                        .sleeper
                        .sleep(Duration::from_secs(*seconds), &ctx.cancel)
                    {
                        Ok(serde_json::json!({ "waited_secs": seconds }))
                    } else {
                        Err("stopped".to_string())
                    }
                }
                ActivityKind::SetVariable { value, .. } => Ok(value.clone()),
                ActivityKind::Fail { message } => Err(message.clone()),
                ActivityKind::If { .. } => Err("an If activity is decided by the run".into()),
                ActivityKind::ExecutePipeline {
                    pipeline_id,
                    parameters,
                    pinned,
                } => run_child(&shared, pipeline_id, parameters, pinned.as_deref(), &ctx)
                    .and_then(|out| finish_child(pipeline_id, out)),
                ActivityKind::ForEach {
                    items,
                    pipeline_id,
                    item_variable,
                    parameters,
                    parallel,
                    pinned,
                } => for_each(
                    &shared,
                    ForEachSpec {
                        items,
                        id: pipeline_id,
                        item_variable,
                        parameters,
                        parallel: *parallel,
                        pinned: pinned.as_deref(),
                    },
                    &outputs,
                    &ctx,
                ),
                ActivityKind::Until {
                    pipeline_id,
                    parameters,
                    reference,
                    op,
                    value,
                    max_iterations,
                    delay_secs,
                    pinned,
                } => until(
                    &shared,
                    UntilSpec {
                        id: pipeline_id,
                        parameters,
                        reference,
                        op: *op,
                        value,
                        max_iterations: *max_iterations,
                        delay: Duration::from_secs(*delay_secs),
                        pinned: pinned.as_deref(),
                    },
                    &ctx,
                ),
                ActivityKind::Sql { .. }
                | ActivityKind::Copy { .. }
                | ActivityKind::RunRecipe { .. }
                | ActivityKind::DataQuality { .. }
                | ActivityKind::WarehouseLoad { .. }
                | ActivityKind::Notebook { .. }
                | ActivityKind::Python { .. }
                | ActivityKind::Spark { .. } => shared.host.run(&a, &ctx),
            };
            let _ = tx.send(r);
        });
    }
    let deadline = a
        .timeout_secs
        .map(|s| Instant::now() + Duration::from_secs(s));
    let mut stop: Option<(ActivityStatus, String, Instant)> = None;
    loop {
        let now = Instant::now();
        let mut wait = Duration::from_millis(50);
        if let Some((_, _, give_up)) = &stop {
            if now >= *give_up {
                let (status, message, _) =
                    stop.unwrap_or((ActivityStatus::Cancelled, String::new(), now));
                return (status, message, serde_json::Value::Null);
            }
            wait = wait.min(*give_up - now);
        } else if let Some(d) = deadline {
            if now >= d {
                token.cancel();
                let secs = a.timeout_secs.unwrap_or_default();
                stop = Some((
                    ActivityStatus::TimedOut,
                    format!("timed out after {secs} s"),
                    now + shared.grace,
                ));
                continue;
            }
            wait = wait.min(d - now);
        }
        if stop.is_none() && token.run_cancelled() {
            stop = Some((
                ActivityStatus::Cancelled,
                "the run was cancelled".into(),
                now + shared.grace,
            ));
        }
        match rx.recv_timeout(wait) {
            Ok(r) => {
                if let Some((status, message, _)) = stop {
                    return (status, message, serde_json::Value::Null);
                }
                // The activity saw the signal before this loop did.
                if r.is_err() && token.run_cancelled() {
                    return (
                        ActivityStatus::Cancelled,
                        "the run was cancelled".into(),
                        serde_json::Value::Null,
                    );
                }
                return match r {
                    Ok(out) => (ActivityStatus::Succeeded, String::new(), out),
                    Err(e) => (ActivityStatus::Failed, e, serde_json::Value::Null),
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return (
                    ActivityStatus::Failed,
                    "the activity stopped unexpectedly".into(),
                    serde_json::Value::Null,
                );
            }
        }
    }
}
