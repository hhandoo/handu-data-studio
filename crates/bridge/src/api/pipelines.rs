//! Pipelines: documents in the project (`pipelines/<id>.hdp.json`), runs
//! started from the app (debug runs), and their history in the app's
//! `runtime.sqlite`. The executor is `hds_runtime` and the activity host
//! `hds_service::RunHost`; in the app, activities on a connection use the
//! connection's open session, and data-quality activities the warehouses
//! the app has open.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use hds_runtime::files;
use hds_runtime::{
    ActivityHost, CancelToken, JobHost, NoObserver, Pipeline, RunStore, ThreadSleeper,
};
use hds_scheduler::{SystemClock, TargetRow};
use hds_service::review::{self, ApprovalStore, ReviewItem, RunApproval};
use hds_service::{ConnWork, Connections, RunHost, WarehouseHandle, WarehouseWork, Warehouses};
use parking_lot::Mutex;

use crate::state;

pub struct PipelineSummaryDto {
    pub id: String,
    pub name: String,
    pub path: String,
    pub activities: u32,
    pub modified: String,
    /// Set when the file could not be read.
    pub error: Option<String>,
}

pub struct PipelineIssueDto {
    /// The activity concerned; none for the pipeline as a whole.
    pub activity: Option<String>,
    pub message: String,
}

pub struct PipelineRunDto {
    pub id: i64,
    pub pipeline_id: String,
    /// The published version the run executed.
    pub version: i64,
    pub resumed_from: Option<i64>,
    pub started_by: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// `running`, `succeeded`, `failed`, `cancelled` or `interrupted`.
    pub status: String,
    pub message: String,
}

/// One attempt of an activity (attempt 0: the activity did not run).
pub struct ActivityAttemptDto {
    pub activity_id: String,
    pub attempt: u32,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub message: String,
    /// A small JSON value (rows written, statements run…).
    pub output_json: String,
}

/// An activity the person must approve before it runs (security scan F37,
/// C3, C15): it changes a database, runs on Local DuckDB, or writes outside
/// the project.
pub struct RunReviewItemDto {
    /// The pipeline it belongs to (the run's own, or one the run calls).
    pub pipeline_id: String,
    pub activity_id: String,
    pub activity_name: String,
    /// The connection's name, or "Local DuckDB".
    pub target: String,
    /// What it does, in words ("changes the database (DELETE, DROP)").
    pub message: String,
    /// What an approval of it records.
    pub fingerprint: String,
}

pub(crate) fn pipelines_dir() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep pipelines")?;
    Ok(p.root().join("pipelines"))
}

fn open_project_root() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to run its recipes and data-quality rules")?;
    Ok(p.root().to_path_buf())
}

/// A pipeline the editor sent. Pins (an embedded child pipeline, input
/// digests, a source commit) are dropped: only a schedule sets them, from
/// the project's files, when it is saved (F4).
fn parse(json: &str) -> Result<Pipeline> {
    let mut p = Pipeline::from_json(json).map_err(anyhow::Error::msg)?;
    p.clear_pins();
    Ok(p)
}

fn new_id() -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("p{}", &hex[..12])
}

static STORE: Mutex<Option<Arc<RunStore>>> = Mutex::new(None);

/// This app process's name in the scheduler lease and on the runs it
/// carries out (`app:<pid>:<random>`).
pub(crate) fn process_holder() -> &'static str {
    static HOLDER: OnceLock<String> = OnceLock::new();
    HOLDER.get_or_init(|| {
        format!(
            "app:{}:{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        )
    })
}

/// The app's `runtime.sqlite`, opened (and migrated, backup first) on first use.
pub(crate) fn store() -> Result<Arc<RunStore>> {
    let mut guard = STORE.lock();
    if let Some(s) = guard.as_ref() {
        return Ok(s.clone());
    }
    let st = state::get()?;
    let s = Arc::new(RunStore::open_as(
        &st.paths.data_dir.join("runtime.sqlite"),
        &st.paths.backups_dir(),
        Arc::new(SystemClock),
        process_holder(),
    )?);
    *guard = Some(s.clone());
    Ok(s)
}

/// Cancel tokens of the runs in progress, by run id.
fn active() -> &'static Mutex<HashMap<i64, CancelToken>> {
    static ACTIVE: OnceLock<Mutex<HashMap<i64, CancelToken>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

// ---- documents --------------------------------------------------------------------------

pub fn list_pipelines() -> Result<Vec<PipelineSummaryDto>> {
    Ok(files::list_pipelines(&pipelines_dir()?)?
        .into_iter()
        .map(|s| PipelineSummaryDto {
            id: s.id,
            name: s.name,
            path: s.path,
            activities: u32::try_from(s.activities).unwrap_or(u32::MAX),
            modified: s.modified,
            error: s.error,
        })
        .collect())
}

/// A new, empty pipeline saved in the project.
pub fn create_pipeline(name: String) -> Result<String> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "the pipeline needs a name");
    let p = Pipeline::new(new_id(), name);
    files::save_pipeline(&pipelines_dir()?, &p)?;
    Ok(serde_json::to_string(&p)?)
}

pub fn load_pipeline(id: String) -> Result<String> {
    let dir = pipelines_dir()?;
    Ok(serde_json::to_string(&files::load_pipeline(
        &files::pipeline_path(&dir, &id)?,
    )?)?)
}

pub fn save_pipeline(pipeline_json: String) -> Result<()> {
    files::save_pipeline(&pipelines_dir()?, &parse(&pipeline_json)?)?;
    Ok(())
}

/// Move the pipeline's file into the project's history. Its runs stay in
/// the run history.
pub fn delete_pipeline(id: String) -> Result<()> {
    files::delete_pipeline(&pipelines_dir()?, &id)?;
    Ok(())
}

pub fn import_pipeline_file(path: String) -> Result<String> {
    let p = files::import_pipeline(&pipelines_dir()?, &PathBuf::from(path))?;
    Ok(serde_json::to_string(&p)?)
}

pub fn export_pipeline_file(pipeline_json: String, path: String) -> Result<()> {
    files::export_pipeline(&parse(&pipeline_json)?, &PathBuf::from(path))?;
    Ok(())
}

/// Every problem that stops the pipeline from being published or run.
pub fn validate_pipeline(pipeline_json: String) -> Result<Vec<PipelineIssueDto>> {
    Ok(hds_runtime::validate(&parse(&pipeline_json)?)
        .into_iter()
        .map(|i| PipelineIssueDto {
            activity: i.activity,
            message: i.message,
        })
        .collect())
}

// ---- approvals --------------------------------------------------------------------------

fn approvals() -> Result<ApprovalStore> {
    Ok(ApprovalStore::in_data_dir(&state::get()?.paths.data_dir))
}

/// The connection's name for the review, or its id when it is not saved.
fn target_label(connection_id: &str) -> String {
    if connection_id.is_empty() {
        return "Local DuckDB".into();
    }
    state::get()
        .ok()
        .and_then(|st| st.store.lock().get_connection(connection_id).ok())
        .map(|c| c.name)
        .unwrap_or_else(|| format!("connection {connection_id}"))
}

/// Whether the open session of `connection_id` is read-only (it refuses
/// data changes itself). A run from the editor uses that session.
fn open_read_only(connection_id: &str) -> bool {
    state::get()
        .ok()
        .and_then(|st| {
            st.sessions
                .lock()
                .get(connection_id)
                .map(|s| s.config.read_only)
        })
        .unwrap_or(false)
}

/// Whether every connection a scheduled run may use for `connection_id`
/// refuses data changes: the saved profile (the background runtime opens
/// it) and, when one is open, the app's session (runs the app leads use
/// it). The saved profile can change later; the run then checks again
/// ([`RunApproval::recorded`]).
pub(crate) fn scheduled_read_only(connection_id: &str) -> bool {
    let Ok(st) = state::get() else {
        return false;
    };
    let saved = st
        .store
        .lock()
        .get_connection(connection_id)
        .ok()
        .and_then(|p| hds_connectors::profiles::profile_config(&p).ok())
        .is_some_and(|c| c.read_only);
    let open = st
        .sessions
        .lock()
        .get(connection_id)
        .is_none_or(|s| s.config.read_only);
    saved && open
}

/// The items of `items` not approved yet, as DTOs. `read_only` says whether
/// the connection the run would use refuses data changes on its own.
pub(crate) fn unapproved(
    items: Vec<ReviewItem>,
    read_only: &dyn Fn(&str) -> bool,
) -> Result<Vec<RunReviewItemDto>> {
    let approved = approvals()?.load().map_err(anyhow::Error::msg)?;
    Ok(items
        .into_iter()
        .filter(|i| !approved.contains(&i.fingerprint))
        .filter_map(|mut i| {
            if read_only(&i.connection_id) {
                i.needs
                    .retain(|n| !matches!(n, review::Need::ChangesData(_)));
            }
            (!i.needs.is_empty()).then(|| RunReviewItemDto {
                message: i.describe(),
                target: target_label(&i.connection_id),
                pipeline_id: i.pipeline_id,
                activity_id: i.activity_id,
                activity_name: i.activity_name,
                fingerprint: i.fingerprint,
            })
        })
        .collect())
}

/// What a run of this pipeline from the editor needs the person to approve
/// first, including in the pipelines it runs; empty when nothing.
pub fn pipeline_run_review(pipeline_json: String) -> Result<Vec<RunReviewItemDto>> {
    let pipeline = parse(&pipeline_json)?;
    let root = open_project_root().ok();
    let load = |id: &str| match &root {
        Some(r) => hds_service::project_pipeline(r, id),
        None => Err("no project".to_string()),
    };
    unapproved(
        review::review(&pipeline, root.as_deref(), &load),
        &open_read_only,
    )
}

/// Record that the person approved these activities (fingerprints from
/// [`pipeline_run_review`] or the schedule review).
pub fn approve_pipeline_activities(fingerprints: Vec<String>) -> Result<()> {
    let n = fingerprints.len();
    crate::audit_log::record(
        "pipelines",
        "approved pipeline activities",
        "",
        format!("{n} activities"),
        approvals()?
            .approve(&fingerprints)
            .map_err(anyhow::Error::msg),
    )
}

// ---- runs -------------------------------------------------------------------------------

/// Publish the pipeline as it is (a new version only if it changed) and
/// start a run of that version in the background. With `resume_from`, the
/// activities that succeeded in that run are reused. Returns the run id;
/// follow it with [`pipeline_runs`] and [`pipeline_run_attempts`].
pub fn start_pipeline_run(pipeline_json: String, resume_from: Option<i64>) -> Result<i64> {
    let pipeline = parse(&pipeline_json)?;
    let store = store()?;
    let snapshot = store.publish(&pipeline)?;
    let prepared = store.prepare_run(snapshot.id, "debug run", resume_from)?;
    let run_id = prepared.run_id;
    // Recipes and quality rules of a debug run come from the open project.
    let project = open_project_root().map_err(|e| format!("{e:#}"));
    // Only what the person approved (pipeline_run_review) runs.
    let approved = approvals()?.load().map_err(anyhow::Error::msg)?;
    let cancel = CancelToken::new();
    active().lock().insert(run_id, cancel.clone());
    std::thread::Builder::new()
        .name(format!("pipeline-run-{run_id}"))
        .spawn(move || {
            let host = Arc::new(app_host(project).with_approval(RunApproval::Listed(approved)));
            let result = store.execute_prepared(
                prepared,
                host.clone(),
                Arc::new(ThreadSleeper),
                Arc::new(NoObserver),
                &cancel,
            );
            host.close();
            active().lock().remove(&run_id);
            crate::api::scheduler::poke_scheduler();
            if let Err(e) = result {
                tracing::warn!(run_id, "pipeline run ended with an error: {e}");
            }
        })
        .context("could not start the run")?;
    Ok(run_id)
}

/// Ask a run in progress to stop (a debug run or one a schedule started).
/// Running activities are cancelled.
pub fn cancel_pipeline_run(run_id: i64) -> Result<()> {
    if let Some(c) = active().lock().get(&run_id) {
        c.cancel();
        return Ok(());
    }
    crate::api::scheduler::cancel_scheduled_run(run_id);
    Ok(())
}

fn time(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339()
}

/// The newest runs of a pipeline, newest first.
pub fn pipeline_runs(pipeline_id: String, limit: u32) -> Result<Vec<PipelineRunDto>> {
    Ok(store()?
        .runs(&pipeline_id, limit.clamp(1, 1000))?
        .into_iter()
        .map(|r| PipelineRunDto {
            id: r.id,
            pipeline_id: r.pipeline_id,
            version: r.version,
            resumed_from: r.resumed_from,
            started_by: r.started_by,
            started_at: time(r.started_at),
            finished_at: r.finished_at.map(time),
            status: r.status,
            message: r.message,
        })
        .collect())
}

/// Every attempt of a run, in the order they started (for the run
/// monitor's table and timeline).
pub fn pipeline_run_attempts(run_id: i64) -> Result<Vec<ActivityAttemptDto>> {
    Ok(store()?
        .attempts(run_id)?
        .into_iter()
        .map(|a| ActivityAttemptDto {
            activity_id: a.activity_id,
            attempt: a.attempt,
            status: a.status,
            started_at: time(a.started_at),
            finished_at: a.finished_at.map(time),
            message: a.message,
            output_json: a.output.to_string(),
        })
        .collect())
}

// ---- the activity host ------------------------------------------------------------------

/// The app's open connections: an activity on a connection runs on the
/// connection's open session (the app never opens one for a run).
pub(crate) struct OpenSessions;

impl Connections for OpenSessions {
    fn with_conn(&self, id: &str, work: &mut ConnWork<'_>) -> Result<serde_json::Value, String> {
        crate::api::connections::with_conn(id, |c, cfg| work(c, cfg)).map_err(|e| {
            let text = format!("{e:#}");
            if text.contains("connection is not open") {
                format!("connection {id} is not open; connect it before running the pipeline")
            } else {
                text
            }
        })
    }

    fn cancel(&self, id: &str) {
        let _ = crate::api::connections::cancel_connection_work(id.to_string());
    }

    fn id_named(&self, name: &str) -> Result<String, String> {
        let ids: Vec<String> = crate::api::quality::profiles_named(name)
            .map_err(|e| format!("{e:#}"))?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let open: Vec<&String> = {
            let st = state::get().map_err(|e| format!("{e:#}"))?;
            let sessions = st.sessions.lock();
            ids.iter().filter(|id| sessions.contains_key(*id)).collect()
        };
        match (open.as_slice(), ids.as_slice()) {
            ([id], _) => Ok((*id).clone()),
            ([], []) => Err(format!("there is no saved connection named \"{name}\"")),
            ([], _) => Err(format!(
                "connect to \"{name}\" before running the pipeline; the app checks only open connections"
            )),
            _ => Err(format!(
                "more than one open connection is named \"{name}\"; close all but one"
            )),
        }
    }
}

/// How long a data-quality activity waits for a warehouse busy with other
/// work in the app.
const WAREHOUSE_WAIT: Duration = Duration::from_secs(30);

/// The warehouses the app has open (opened on first use, as when browsing).
pub(crate) struct AppWarehouses;

struct AppWarehouse {
    name: String,
    open: Arc<state::OpenWarehouse>,
}

impl WarehouseHandle for AppWarehouse {
    fn with(&self, work: &mut WarehouseWork<'_>) -> Result<(), String> {
        let wh = self
            .open
            .warehouse
            .try_lock_for(WAREHOUSE_WAIT)
            .ok_or_else(|| {
                format!(
                    "the warehouse {} is busy with other work; run the pipeline again later",
                    self.name
                )
            })?;
        work(&wh)
    }

    fn interrupt(&self) {
        self.open.interrupter.interrupt();
    }
}

impl Warehouses for AppWarehouses {
    fn open(&self, name: &str) -> Result<Arc<dyn WarehouseHandle>, String> {
        let open = crate::api::warehouse::open_warehouse(name)
            .map_err(|e| format!("the warehouse {name} could not be opened: {e:#}"))?;
        Ok(Arc::new(AppWarehouse {
            name: name.to_string(),
            open,
        }))
    }
}

/// Activity hosts for runs started by schedules while the app leads.
/// The activity host of a run in the app: its open connections, its open
/// warehouses, and notebooks when Python is set up.
fn app_host(project: Result<PathBuf, String>) -> RunHost {
    let host = RunHost::new(Arc::new(OpenSessions), Arc::new(AppWarehouses), project);
    match crate::api::notebooks::notebook_setup() {
        Ok(setup) => host.with_notebooks(setup),
        Err(_) => host,
    }
}

/// Recipes and data-quality rules are read from the project the trigger
/// was saved in.
#[derive(Default)]
pub(crate) struct ScheduledHosts {
    runs: Mutex<HashMap<i64, Arc<RunHost>>>,
}

impl JobHost for ScheduledHosts {
    fn host_for(&self, run_id: i64, target: &TargetRow) -> Arc<dyn ActivityHost> {
        // Only what was approved when the schedule was saved.
        let approval = match approvals() {
            Ok(store) => RunApproval::recorded(&store),
            Err(_) => RunApproval::Listed(Default::default()),
        };
        let host =
            Arc::new(app_host(Ok(PathBuf::from(&target.project_path))).with_approval(approval));
        self.runs.lock().insert(run_id, host.clone());
        host
    }

    fn finished(&self, run_id: i64) {
        if let Some(h) = self.runs.lock().remove(&run_id) {
            h.close();
        }
    }
}
