//! Pipelines: documents in the project (`pipelines/<id>.hdp.json`), runs
//! started from the app (debug runs), and their history in the app's
//! `runtime.sqlite`. The executor is `hds_runtime`. This module holds
//! only the activity host, which carries out SQL, Copy and Run-recipe
//! activities through the open connections and DuckDB sessions.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use hds_file_engine::export::{ExportFormat, ExportOutcome};
use hds_file_engine::FileEngineError;
use hds_runtime::files;
use hds_runtime::{
    Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken, JobHost, NoObserver,
    Pipeline, RunStore, ThreadSleeper,
};
use hds_scheduler::{SystemClock, TargetRow};
use parking_lot::Mutex;

use crate::state;

/// DuckDB sessions of pipeline runs are numbered from here (Explorer
/// consoles from 1, SQL Studio from 2^20, recipes from 2^21).
const RUN_SESSION_BASE: i64 = 1 << 23;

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

pub(crate) fn pipelines_dir() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep pipelines")?;
    Ok(p.root().join("pipelines"))
}

fn open_project_recipes_dir() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to run its recipes")?;
    Ok(p.root().join("recipes"))
}

fn parse(json: &str) -> Result<Pipeline> {
    Pipeline::from_json(json).map_err(anyhow::Error::msg)
}

fn new_id() -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("p{}", &hex[..12])
}

static STORE: Mutex<Option<Arc<RunStore>>> = Mutex::new(None);

/// The app's `runtime.sqlite`, opened (and migrated, backup first) on first use.
pub(crate) fn store() -> Result<Arc<RunStore>> {
    let mut guard = STORE.lock();
    if let Some(s) = guard.as_ref() {
        return Ok(s.clone());
    }
    let st = state::get()?;
    let s = Arc::new(RunStore::open(
        &st.paths.data_dir.join("runtime.sqlite"),
        &st.paths.backups_dir(),
        Arc::new(SystemClock),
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
    let cancel = CancelToken::new();
    active().lock().insert(run_id, cancel.clone());
    std::thread::Builder::new()
        .name(format!("pipeline-run-{run_id}"))
        .spawn(move || {
            let host = Arc::new(AppHost::new(run_id));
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

/// Carries out SQL, Copy and Run-recipe activities of one run. Activities
/// on a connection use its open session; activities on Local DuckDB share
/// one DuckDB session for the run, closed when the run ends.
/// Recipes are read from `project` (the project a trigger was saved in) or,
/// for debug runs, from the open project.
struct AppHost {
    session: i64,
    project: Option<PathBuf>,
}

impl AppHost {
    fn new(run_id: i64) -> Self {
        Self {
            session: RUN_SESSION_BASE + run_id,
            project: None,
        }
    }

    fn close(&self) {
        close_run_session(self.session);
    }

    fn recipes_dir(&self) -> Result<PathBuf> {
        match &self.project {
            Some(root) => Ok(root.join("recipes")),
            None => open_project_recipes_dir(),
        }
    }

    fn local(&self) -> Result<Arc<state::SqlSession>, String> {
        state::get()
            .and_then(|st| Ok(st.sql_sessions.get_or_create(self.session)?))
            .map_err(|e| format!("{e:#}"))
    }
}

/// Run `work`, calling `stop` once if `ctx` is cancelled before it returns.
fn watched<T>(
    ctx: &ActivityContext,
    stop: impl Fn() + Send + 'static,
    work: impl FnOnce() -> T,
) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let (d, token) = (done.clone(), ctx.cancel.clone());
    let watcher = std::thread::spawn(move || {
        while !d.load(Ordering::SeqCst) {
            if token.is_cancelled() {
                stop();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let out = work();
    done.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    out
}

fn format_of(token: &str) -> Result<ExportFormat, String> {
    match token {
        "csv" => Ok(ExportFormat::Csv),
        "jsonl" => Ok(ExportFormat::JsonLines),
        "parquet" => Ok(ExportFormat::Parquet),
        other => Err(format!("\"{other}\" is not a file format")),
    }
}

fn written(out: ExportOutcome) -> Result<serde_json::Value, String> {
    if out.already_exists {
        return Err(format!(
            "{} already exists; turn on Replace to overwrite it",
            out.path
        ));
    }
    Ok(serde_json::json!({ "rows": out.rows, "path": out.path }))
}

fn connection_error(id: &str, e: anyhow::Error) -> String {
    let text = format!("{e:#}");
    if text.contains("connection is not open") {
        format!("connection {id} is not open; connect it before running the pipeline")
    } else {
        text
    }
}

impl ActivityHost for AppHost {
    fn run(&self, a: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String> {
        if ctx.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        match &a.kind {
            ActivityKind::Sql {
                connection_id,
                database,
                sql,
            } if !connection_id.is_empty() => {
                let id = connection_id.clone();
                let stop_id = id.clone();
                let db = (!database.is_empty()).then(|| database.clone());
                let out = watched(
                    ctx,
                    move || {
                        let _ = crate::api::connections::cancel_connection_work(stop_id.clone());
                    },
                    || {
                        crate::api::connections::with_conn(&id, |c, cfg| {
                            hds_connectors::execute_with_timeout(
                                c,
                                db.as_deref(),
                                sql,
                                1,
                                cfg.query_timeout_secs,
                            )
                        })
                    },
                )
                .map_err(|e| connection_error(&id, e))?;
                Ok(serde_json::json!({
                    "statements": out.statements_executed,
                    "rows_affected": out.rows_affected,
                }))
            }
            ActivityKind::Sql { sql, .. } => {
                let console = self.local()?;
                let interrupt = console.interrupt.clone();
                let out = watched(
                    ctx,
                    move || interrupt.interrupt(),
                    || console.analytics.lock().run(sql, 1),
                )
                .map_err(|e| e.to_string())?;
                Ok(serde_json::json!({ "statements": out.statements_executed }))
            }
            ActivityKind::Copy {
                connection_id,
                database,
                sql,
                dest,
                format,
                overwrite,
            } => {
                let format = format_of(format)?;
                let dest = PathBuf::from(dest);
                if connection_id.is_empty() {
                    let console = self.local()?;
                    let interrupt = console.interrupt.clone();
                    let out = watched(
                        ctx,
                        move || interrupt.interrupt(),
                        || {
                            console
                                .analytics
                                .lock()
                                .export(sql, &dest, format, *overwrite)
                        },
                    )
                    .map_err(|e| match e {
                        FileEngineError::Cancelled => "cancelled".to_string(),
                        other => other.to_string(),
                    })?;
                    written(out)
                } else {
                    let id = connection_id.clone();
                    let stop_id = id.clone();
                    let db = (!database.is_empty()).then(|| database.clone());
                    let out = watched(
                        ctx,
                        move || {
                            let _ =
                                crate::api::connections::cancel_connection_work(stop_id.clone());
                        },
                        || {
                            crate::api::connections::with_conn(&id, |c, _| {
                                hds_connectors::export_query(
                                    c,
                                    db.as_deref(),
                                    sql,
                                    &dest,
                                    format,
                                    *overwrite,
                                )
                            })
                        },
                    )
                    .map_err(|e| connection_error(&id, e))?;
                    written(out)
                }
            }
            ActivityKind::RunRecipe {
                recipe_id,
                dest,
                format,
                overwrite,
            } => {
                let format = format_of(format)?;
                let dir = self.recipes_dir().map_err(|e| format!("{e:#}"))?;
                let recipe = hds_prep::recipe_path(&dir, recipe_id)
                    .and_then(|p| hds_prep::load_recipe(&p))
                    .map_err(|e| format!("recipe {recipe_id}: {e}"))?;
                let console = self.local()?;
                let interrupt = console.interrupt.clone();
                let dest = PathBuf::from(dest);
                let out = watched(
                    ctx,
                    move || interrupt.interrupt(),
                    || {
                        let analytics = console.analytics.lock();
                        crate::api::prep::stage_for_run(&analytics, &recipe).and_then(|_| {
                            hds_prep::run_to_file(&analytics, &recipe, &dest, format, *overwrite)
                        })
                    },
                )
                .map_err(|e| e.to_string())?;
                written(out)
            }
            ActivityKind::Wait { .. }
            | ActivityKind::SetVariable { .. }
            | ActivityKind::Fail { .. } => {
                Err("this activity is carried out by the executor".into())
            }
        }
    }
}

fn close_run_session(session: i64) {
    if let Ok(st) = state::get() {
        st.sql_sessions.remove(session);
    }
}

/// Activity hosts for runs started by schedules.
pub(crate) struct ScheduledHosts;

impl JobHost for ScheduledHosts {
    fn host_for(&self, run_id: i64, target: &TargetRow) -> Arc<dyn ActivityHost> {
        Arc::new(AppHost {
            session: RUN_SESSION_BASE + run_id,
            project: Some(PathBuf::from(&target.project_path)),
        })
    }

    fn finished(&self, run_id: i64) {
        close_run_session(RUN_SESSION_BASE + run_id);
    }
}
