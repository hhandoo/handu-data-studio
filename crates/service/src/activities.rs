//! The activity host: carries out the SQL, Copy, Run-recipe, Data
//! quality and Notebook activities of one pipeline run. The app (debug runs, and
//! scheduled runs while it leads) and the background runtime use the same
//! host; they differ only in where database connections and warehouses
//! come from ([`Connections`], [`Warehouses`]).
//!
//! Activities on Local DuckDB share one DuckDB session for the run, created
//! on first use and closed with the host. Cancelling the run interrupts the
//! running DuckDB query or cancels the connection's running statement.
//!
//! A host of a run from the editor carries out activities that change a
//! database, run on Local DuckDB or write outside the project only when the
//! person approved them ([`RunApproval`], [`crate::review`]). Every host
//! refuses files on network shares, and a Copy query that writes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hds_connectors::{
    ConnectionConfig, Connector, ConnectorError, ConnectorResult, ObjectPath, RowSink,
    select_all_sql,
};
use hds_file_engine::FileEngineError;
use hds_file_engine::analytics::{AnalyticsSession, InterruptHandle};
use hds_file_engine::cells::ColumnMeta;
use hds_file_engine::export::{ExportFormat, ExportOutcome};
use hds_file_engine::stage::Stager;
use hds_prep::{PrepError, Recipe, TableReader, TableSource};
use hds_runtime::{Activity, ActivityContext, ActivityHost, ActivityKind, Pipeline};
use hds_warehouse::{FileFormat as WhFormat, LoadMode, LoadRequest, LoadSource};
use parking_lot::Mutex;

use crate::quality::{InUse, RunSources, Warehouses, run_checks, verdict};
use crate::review::{self, RunApproval};

/// Work to do on a connection's connector.
pub type ConnWork<'a> =
    dyn FnMut(&mut dyn Connector, &ConnectionConfig) -> ConnectorResult<serde_json::Value> + 'a;

/// Where a run's database connections come from.
pub trait Connections: Send + Sync {
    /// Run `work` on connection `id`. The message of an error names the
    /// connection and, where it helps, what to do.
    fn with_conn(&self, id: &str, work: &mut ConnWork<'_>) -> Result<serde_json::Value, String>;
    /// Cancel what runs on connection `id` now (from another thread).
    fn cancel(&self, id: &str);
    /// The id of the connection named `name` (data-quality rules name
    /// their table's connection). The message of an error says what to do.
    fn id_named(&self, name: &str) -> Result<String, String>;
    /// Close what the run opened (called once, when the run ends).
    fn close(&self) {}
}

/// A run's private DuckDB session.
struct Local {
    analytics: Mutex<AnalyticsSession>,
    interrupt: Arc<InterruptHandle>,
}

/// Carries out the activities of one run.
pub struct RunHost {
    connections: Arc<dyn Connections>,
    warehouses: Arc<dyn Warehouses>,
    /// The folder of the project the pipeline belongs to (its recipes and
    /// data-quality rules), or why there is none.
    project: Result<PathBuf, String>,
    /// Where notebook activities find Python; `None` where they cannot run.
    notebooks: Option<crate::notebook::NotebookSetup>,
    /// Which activities that need approval it carries out.
    approval: RunApproval,
    local: Mutex<Option<Arc<Local>>>,
}

impl RunHost {
    pub fn new(
        connections: Arc<dyn Connections>,
        warehouses: Arc<dyn Warehouses>,
        project: Result<PathBuf, String>,
    ) -> Self {
        Self {
            connections,
            warehouses,
            project,
            notebooks: None,
            approval: RunApproval::Pinned,
            local: Mutex::new(None),
        }
    }

    /// Carry out only the activities `approval` allows of those that need
    /// approval (see [`crate::review`]). Without this call the host carries
    /// out everything ([`RunApproval::Pinned`]); the app's and the runtime's
    /// hosts always make it.
    pub fn with_approval(mut self, approval: RunApproval) -> Self {
        self.approval = approval;
        self
    }

    /// Refuse an activity that needs approval it does not have, and any
    /// file it names that is not on this computer's own disks.
    fn check_allowed(&self, a: &Activity) -> Result<(), String> {
        match &a.kind {
            ActivityKind::Copy { dest, .. } | ActivityKind::RunRecipe { dest, .. } => {
                review::check_local_path("destination", dest)?;
            }
            ActivityKind::WarehouseLoad { source, .. } => {
                review::check_local_path("source", source)?;
            }
            _ => {}
        }
        let needs = review::needs_without_connection(&a.kind, self.project.as_deref().ok());
        if !needs.is_empty() && !self.approval.allows(&review::fingerprint(&a.kind)) {
            return Err(not_approved(a, &needs));
        }
        Ok(())
    }

    /// Let this host run notebook activities.
    pub fn with_notebooks(mut self, setup: crate::notebook::NotebookSetup) -> Self {
        self.notebooks = Some(setup);
        self
    }

    fn project(&self) -> Result<&Path, String> {
        self.project.as_deref().map_err(Clone::clone)
    }

    /// Release the run's DuckDB session and connections. Interrupts a query
    /// still running in the session.
    pub fn close(&self) {
        if let Some(l) = self.local.lock().take() {
            l.interrupt.interrupt();
        }
        self.connections.close();
    }

    fn local(&self) -> Result<Arc<Local>, String> {
        let mut slot = self.local.lock();
        if let Some(l) = slot.as_ref() {
            return Ok(l.clone());
        }
        let analytics = AnalyticsSession::new().map_err(|e| e.to_string())?;
        let l = Arc::new(Local {
            interrupt: analytics.interrupt_handle(),
            analytics: Mutex::new(analytics),
        });
        *slot = Some(l.clone());
        Ok(l)
    }

    fn on_connection<T>(
        &self,
        ctx: &ActivityContext,
        id: &str,
        mut work: impl FnMut(&mut dyn Connector, &ConnectionConfig) -> ConnectorResult<T>,
        to_json: impl Fn(T) -> serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let conns = self.connections.clone();
        let stop_id = id.to_string();
        watched(
            ctx,
            move || conns.cancel(&stop_id),
            || {
                self.connections
                    .with_conn(id, &mut |c, cfg| work(c, cfg).map(&to_json))
            },
        )
    }
}

fn not_approved(a: &Activity, needs: &[review::Need]) -> String {
    format!(
        "activity {} {} and was not approved: run the pipeline from the editor and confirm it, \
         or, for a schedule, open it and save it again to review it",
        if a.name.is_empty() { &a.id } else { &a.name },
        needs
            .iter()
            .map(review::Need::describe)
            .collect::<Vec<_>>()
            .join("; ")
    )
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

fn written_json(out: ExportOutcome) -> serde_json::Value {
    serde_json::json!({
        "rows": out.rows,
        "path": out.path,
        "already_exists": out.already_exists,
    })
}

/// Reads a recipe's table sources through the run's connections.
struct ConnectionTables<'h>(&'h dyn Connections);

struct StagerSink<'s, 'a>(&'s mut Stager<'a>);

impl RowSink for StagerSink<'_, '_> {
    fn columns(&mut self, columns: &[ColumnMeta]) -> ConnectorResult<()> {
        Ok(self.0.columns(columns)?)
    }
    fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()> {
        Ok(self.0.row(row)?)
    }
}

impl TableReader for ConnectionTables<'_> {
    fn read(&mut self, table: &TableSource, into: &mut Stager<'_>) -> Result<(), PrepError> {
        let object = ObjectPath {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        };
        let mut cancelled = false;
        let res = self.0.with_conn(&table.connection_id, &mut |c, _| {
            let sql = select_all_sql(c.driver(), &object);
            match c.stream_query(Some(&table.database), &sql, &mut StagerSink(into)) {
                Err(ConnectorError::Cancelled) => {
                    cancelled = true;
                    Err(ConnectorError::Cancelled)
                }
                other => other.map(|_| serde_json::Value::Null),
            }
        });
        match res {
            Ok(_) => Ok(()),
            Err(_) if cancelled => Err(PrepError::Cancelled),
            Err(e) => Err(PrepError::Engine(e)),
        }
    }
}

/// Load a recipe's sheets and tables into `analytics` before it runs.
pub fn stage_for_run(
    analytics: &AnalyticsSession,
    recipe: &Recipe,
    connections: &dyn Connections,
) -> Result<(), PrepError> {
    hds_prep::stage_sources(analytics, recipe, &mut ConnectionTables(connections), false)
        .map(|_| ())
}

/// The file an activity writes. A pipeline file can come from someone else,
/// and creating `\\host\share\x` on Windows is an SMB sign-in that sends
/// the user's hash to `host` (HDS-088), so it must be on this computer's own
/// disks; it is checked before any filesystem call.
fn local_dest(dest: &str) -> Result<PathBuf, String> {
    let dest = PathBuf::from(dest);
    hds_file_engine::check_local_path(&dest).map_err(|e| format!("not written: {e}"))?;
    Ok(dest)
}

impl ActivityHost for RunHost {
    fn pipeline(&self, id: &str) -> Result<Pipeline, String> {
        project_pipeline(self.project()?, id)
    }

    fn run(&self, a: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String> {
        if ctx.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        self.check_allowed(a)?;
        match &a.kind {
            ActivityKind::Sql {
                connection_id,
                database,
                sql,
            } if !connection_id.is_empty() => {
                let db = (!database.is_empty()).then(|| database.clone());
                let approved = self.approval.allows(&review::fingerprint(&a.kind));
                self.on_connection(
                    ctx,
                    connection_id,
                    |c, cfg| {
                        // Data changes on a writable connection need the
                        // person's approval (HDS-081); a read-only one
                        // refuses them itself.
                        if !approved && !cfg.read_only {
                            let kinds = review::data_changes(sql, &[c.driver()]);
                            if !kinds.is_empty() {
                                return Err(ConnectorError::Unsupported(not_approved(
                                    a,
                                    &[review::Need::ChangesData(kinds)],
                                )));
                            }
                        }
                        hds_connectors::execute_with_timeout(
                            c,
                            db.as_deref(),
                            sql,
                            1,
                            cfg.query_timeout_secs,
                        )
                    },
                    |out| {
                        serde_json::json!({
                            "statements": out.statements_executed,
                            "rows_affected": out.rows_affected,
                        })
                    },
                )
            }
            ActivityKind::Sql { sql, .. } => {
                let local = self.local()?;
                let interrupt = local.interrupt.clone();
                let out = watched(
                    ctx,
                    move || interrupt.interrupt(),
                    || local.analytics.lock().run_unconfined(sql, 1),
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
                let dest = local_dest(dest)?;
                if connection_id.is_empty() {
                    let local = self.local()?;
                    let interrupt = local.interrupt.clone();
                    let out = watched(
                        ctx,
                        move || interrupt.interrupt(),
                        || {
                            let analytics = local.analytics.lock();
                            analytics.check_unconfined(sql)?;
                            analytics.export(sql, &dest, format, *overwrite)
                        },
                    )
                    .map_err(|e| match e {
                        FileEngineError::Cancelled => "cancelled".to_string(),
                        other => other.to_string(),
                    })?;
                    written(out)
                } else {
                    let db = (!database.is_empty()).then(|| database.clone());
                    let out = self.on_connection(
                        ctx,
                        connection_id,
                        |c, _| {
                            review::check_copy_reads(sql, c.driver())
                                .map_err(ConnectorError::ReadOnly)?;
                            // The database refuses changes too, where it
                            // can (a function that writes passes the check).
                            hds_connectors::export_query_read_only(
                                c,
                                db.as_deref(),
                                sql,
                                &dest,
                                format,
                                *overwrite,
                            )
                        },
                        written_json,
                    )?;
                    if out["already_exists"].as_bool() == Some(true) {
                        return Err(format!(
                            "{} already exists; turn on Replace to overwrite it",
                            out["path"].as_str().unwrap_or_default()
                        ));
                    }
                    Ok(serde_json::json!({ "rows": out["rows"], "path": out["path"] }))
                }
            }
            ActivityKind::RunRecipe {
                recipe_id,
                dest,
                format,
                overwrite,
                recipe_sha256,
            } => {
                let format = format_of(format)?;
                let dir = self.project()?.join("recipes");
                let (recipe, digest) = hds_prep::recipe_path(&dir, recipe_id)
                    .and_then(|p| hds_prep::load_recipe_with_digest(&p))
                    .map_err(|e| format!("recipe {recipe_id}: {e}"))?;
                if !recipe_sha256.is_empty() && *recipe_sha256 != digest {
                    return Err(format!(
                        "recipe {recipe_id} changed since this schedule was saved (for example \
                         by a Git pull); review it and save the schedule again to run the new \
                         version"
                    ));
                }
                let local = self.local()?;
                let interrupt = local.interrupt.clone();
                let conns = self.connections.clone();
                let dest = local_dest(dest)?;
                let out = watched(
                    ctx,
                    move || interrupt.interrupt(),
                    || {
                        let analytics = local.analytics.lock();
                        stage_for_run(&analytics, &recipe, conns.as_ref()).and_then(|_| {
                            hds_prep::run_to_file(&analytics, &recipe, &dest, format, *overwrite)
                        })
                    },
                )
                .map_err(|e| e.to_string())?;
                written(out)
            }
            ActivityKind::DataQuality {
                asset,
                rule_ids,
                fail_on,
            } => {
                let root = self.project()?;
                let in_use = Arc::new(InUse::default());
                let (stop_in, conns) = (in_use.clone(), self.connections.clone());
                let checks = watched(
                    ctx,
                    move || stop_in.interrupt(conns.as_ref()),
                    || {
                        let mut sources = RunSources::new(
                            self.connections.clone(),
                            self.warehouses.clone(),
                            in_use,
                        );
                        sources.python = self.notebooks.clone().map(|n| (n, ctx.clone()));
                        run_checks(root, asset, rule_ids, &mut sources, ctx)
                    },
                )?;
                verdict(&checks, *fail_on)
            }
            ActivityKind::WarehouseLoad {
                warehouse,
                schema,
                table,
                source,
                format,
                mode,
                watermark,
                keys,
                delete_missing,
            } => {
                let mode = match mode.as_str() {
                    "replace" => LoadMode::Replace,
                    "append" => LoadMode::Append,
                    "incremental" => LoadMode::Incremental {
                        watermark: watermark.clone(),
                    },
                    "merge" => LoadMode::Merge {
                        keys: keys.clone(),
                        delete_missing: *delete_missing,
                    },
                    other => return Err(format!("\"{other}\" is not a load mode")),
                };
                let format = match format.as_str() {
                    "csv" => WhFormat::Csv,
                    "jsonl" => WhFormat::Json,
                    "parquet" => WhFormat::Parquet,
                    other => return Err(format!("\"{other}\" is not a file format")),
                };
                let req = LoadRequest {
                    schema: schema.clone(),
                    table: table.clone(),
                    source: LoadSource::File {
                        path: source.clone(),
                        format,
                    },
                    mode,
                    create_if_missing: true,
                };
                let handle = self.warehouses.open_writable(warehouse)?;
                let mut report = None;
                let h = handle.clone();
                watched(
                    ctx,
                    move || h.interrupt(),
                    || {
                        handle.with(&mut |w| {
                            report = Some(w.load(&req).map_err(|e| e.to_string())?);
                            Ok(())
                        })
                    },
                )?;
                let r = report.ok_or("the load did not report")?;
                Ok(serde_json::json!({
                    "rows_inserted": r.rows_inserted,
                    "rows_updated": r.rows_updated,
                    "rows_deleted": r.rows_deleted,
                    "created": r.created,
                }))
            }
            ActivityKind::Notebook {
                notebook,
                parameters,
                notebook_fingerprint,
            } => {
                let setup = self
                    .notebooks
                    .as_ref()
                    .ok_or("notebook activities cannot run here")?;
                crate::notebook::NotebookRun {
                    setup,
                    project: self.project()?,
                    notebook,
                    parameters,
                    fingerprint: notebook_fingerprint,
                    warehouses: self.warehouses.clone(),
                }
                .run(ctx)
            }
            ActivityKind::Python {
                script,
                parameters,
                warehouse,
                environment,
                script_fingerprint,
            } => {
                let setup = self
                    .notebooks
                    .as_ref()
                    .ok_or("Python script activities cannot run here")?;
                crate::notebook::ScriptRun {
                    setup,
                    project: self.project()?,
                    script,
                    parameters,
                    warehouse,
                    environment,
                    fingerprint: script_fingerprint,
                    warehouses: self.warehouses.clone(),
                    spark_cores: None,
                }
                .run(ctx)
            }
            ActivityKind::Spark {
                script,
                cores,
                parameters,
                warehouse,
                environment,
                script_fingerprint,
            } => {
                let setup = self
                    .notebooks
                    .as_ref()
                    .ok_or("Spark activities cannot run here")?;
                crate::notebook::ScriptRun {
                    setup,
                    project: self.project()?,
                    script,
                    parameters,
                    warehouse,
                    environment,
                    fingerprint: script_fingerprint,
                    warehouses: self.warehouses.clone(),
                    spark_cores: Some(*cores),
                }
                .run(ctx)
            }
            ActivityKind::If { .. }
            | ActivityKind::ExecutePipeline { .. }
            | ActivityKind::ForEach { .. }
            | ActivityKind::Until { .. }
            | ActivityKind::Wait { .. }
            | ActivityKind::SetVariable { .. }
            | ActivityKind::Fail { .. } => {
                Err("this activity is carried out by the executor".into())
            }
        }
    }
}

/// Pin what a scheduled run of `pipeline` reads from the project: each
/// recipe's SHA-256 and each notebook's code fingerprint go into its
/// activity, so the run refuses a recipe or notebook that changed after the
/// schedule was saved. Called when a schedule is saved.
pub fn pin_inputs(pipeline: &Pipeline, project_root: &Path) -> Result<Pipeline, String> {
    pin_within(pipeline, project_root, &mut vec![pipeline.id.clone()])
}

/// The project folders a scheduled run reads from a pinned commit.
pub const PINNED_FOLDERS: [&str; 4] = ["pipelines", "recipes", "notebooks", "scripts"];

/// Read pipeline `pipeline_id` as Git commit `commit` of the project holds
/// it, and pin its inputs (recipes, notebooks, scripts and called
/// pipelines) to their content in that commit (ADR-0049). The result
/// records the commit's full id in `source_commit`. A scheduled run then
/// uses the commit's pipeline, and refuses an input whose working copy no
/// longer matches the commit.
pub fn pin_inputs_at_commit(
    project_root: &Path,
    pipeline_id: &str,
    commit: &str,
) -> Result<Pipeline, String> {
    let repo = hds_git::Repository::open(project_root).map_err(|e| e.to_string())?;
    let tmp = tempfile::tempdir().map_err(|e| format!("a temporary folder: {e}"))?;
    let info = repo
        .export_commit(commit, &PINNED_FOLDERS, tmp.path())
        .map_err(|e| e.to_string())?;
    let mut pipeline = project_pipeline(tmp.path(), pipeline_id)
        .map_err(|e| format!("commit {}: {e}", info.short_id))?;
    pipeline.source_commit = info.id;
    pin_inputs(&pipeline, tmp.path()).map_err(|e| format!("commit {}: {e}", info.short_id))
}

/// Read pipeline `id` of the project at `project_root`.
pub fn project_pipeline(project_root: &Path, id: &str) -> Result<Pipeline, String> {
    let dir = project_root.join("pipelines");
    hds_runtime::files::pipeline_path(&dir, id)
        .and_then(|p| hds_runtime::files::load_pipeline(&p))
        .map_err(|e| format!("pipeline {id}: {e}"))
}

fn pin_within(
    pipeline: &Pipeline,
    project_root: &Path,
    chain: &mut Vec<String>,
) -> Result<Pipeline, String> {
    let mut pinned = pipeline.clone();
    let dir = project_root.join("recipes");
    for activity in &mut pinned.activities {
        match &mut activity.kind {
            ActivityKind::RunRecipe {
                recipe_id,
                recipe_sha256,
                ..
            } => {
                let (_, digest) = hds_prep::recipe_path(&dir, recipe_id)
                    .and_then(|p| hds_prep::load_recipe_with_digest(&p))
                    .map_err(|e| format!("recipe {recipe_id}: {e}"))?;
                *recipe_sha256 = digest;
            }
            ActivityKind::Notebook {
                notebook,
                notebook_fingerprint,
                ..
            } => {
                let (_, nb) = crate::notebook::read_notebook(project_root, notebook)?;
                *notebook_fingerprint = nb.code_fingerprint();
            }
            ActivityKind::Python {
                script,
                script_fingerprint,
                ..
            }
            | ActivityKind::Spark {
                script,
                script_fingerprint,
                ..
            } => {
                let (_, text) = crate::notebook::read_script(project_root, script)?;
                *script_fingerprint = crate::notebook::script_notebook(&text).code_fingerprint();
            }
            kind => {
                if let Some((pipeline_id, copy)) = kind.pinned_child_mut() {
                    let pipeline_id = pipeline_id.to_string();
                    if chain.contains(&pipeline_id) {
                        return Err(format!(
                            "pipeline {pipeline_id} would run itself ({} → {pipeline_id})",
                            chain.join(" → ")
                        ));
                    }
                    if chain.len() >= hds_runtime::MAX_PIPELINE_DEPTH {
                        return Err(format!(
                            "pipelines may run other pipelines at most {} deep",
                            hds_runtime::MAX_PIPELINE_DEPTH
                        ));
                    }
                    let child = project_pipeline(project_root, &pipeline_id)?;
                    chain.push(pipeline_id);
                    let child = pin_within(&child, project_root, chain)?;
                    chain.pop();
                    *copy = Some(Box::new(child));
                }
            }
        }
    }
    Ok(pinned)
}
