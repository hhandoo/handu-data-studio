//! The notebook activity of a pipeline run (ADR-0035): every code cell of
//! a trusted project notebook, run top to bottom in a fresh kernel.
//!
//! - Only a notebook the user trusted runs, with the code and parameters
//!   they trusted (D13). A scheduled run also refuses a notebook whose
//!   fingerprint changed since the schedule was saved ([`pin_notebooks`]).
//! - The kernel runs in the notebook's Python environment (or the base
//!   interpreter), from the notebook's folder, and is stopped when the
//!   activity ends, however it ends. Cancelling or timing out stops it.
//! - The `hds` SDK works as in the app: `hds.table`, `hds.sql` and
//!   `hds.write` go through the run's warehouses (read-only in the
//!   background runtime), `hds.params` gives the notebook's parameters with
//!   the activity's values over them, and `hds.output` sets the activity's
//!   output. A cell that asks for typed input gets an empty answer and the
//!   activity fails: nobody is there to answer.
//! - Cell outputs are not written back to the notebook file and are not
//!   kept: only the number of cells run, the `hds.output` values and, on
//!   failure, the error name and message.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hds_kernel::env::EnvStore;
use hds_kernel::sdk::{self, SdkRequest};
use hds_kernel::{
    CellType, ExecStatus, ExecuteHandler, Kernel, KernelLimits, KernelSpec, Notebook, Output,
    OutputCollector, SparkRuntime, TrustStore,
};
use hds_metadata::AppStore;
use hds_runtime::{ActivityContext, notebook_path_ok, script_path_ok};
use hds_warehouse::{ExportSource, FileFormat, LoadMode, LoadRequest, LoadSource};
use serde_json::{Map, Value, json};

use crate::quality::{WarehouseHandle, Warehouses};

/// Preference: the base Python interpreter (the app's own key).
pub const PREF_PYTHON: &str = "python.interpreter";
/// The most `hds.output` text one activity keeps, as JSON.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
/// How long a kernel may take to start.
const STARTUP: Duration = Duration::from_secs(60);

/// Where notebook runs find Python, the SDK and the trust records.
#[derive(Debug, Clone)]
pub struct NotebookSetup {
    /// The app's data folder.
    pub data_dir: PathBuf,
    /// The base interpreter, or why there is none.
    pub base_python: Result<PathBuf, String>,
    /// Limits on every kernel (D14), set in Notebooks > Python.
    pub limits: KernelLimits,
    /// The bundled JRE and Spark, if this build has them (ADR-0053).
    pub spark: Option<SparkRuntime>,
}

/// Preferences: kernel memory (MiB) and processor time (seconds) limits.
pub const PREF_LIMIT_MEMORY: &str = "python.limit.memory_mb";
pub const PREF_LIMIT_CPU: &str = "python.limit.cpu_secs";
/// Preference: Python kernels and scripts may not reach the network (D14),
/// even when the app is online. Offline mode blocks it too.
pub const PREF_BLOCK_NETWORK: &str = "python.block_network";

/// The limits kept in the app's preferences. Python is cut off from the
/// network when [`PREF_BLOCK_NETWORK`] is set or offline mode is on; a
/// preference that cannot be read counts as blocked.
pub fn kernel_limits(store: &AppStore) -> KernelLimits {
    let read = |key: &str| store.get_pref::<u64>(key).ok().flatten().filter(|v| *v > 0);
    let blocked = store
        .get_pref::<bool>(PREF_BLOCK_NETWORK)
        .map(|v| v.unwrap_or(false))
        .unwrap_or(true);
    let offline = store
        .get_pref::<hds_core::network::NetworkSettings>(crate::unattended::PREF_NETWORK)
        .map(|v| v.unwrap_or_default().offline_mode)
        .unwrap_or(true);
    KernelLimits {
        memory_mb: read(PREF_LIMIT_MEMORY),
        cpu_secs: read(PREF_LIMIT_CPU),
        block_network: blocked || offline,
    }
}

impl NotebookSetup {
    /// The base interpreter as the app chooses it: the one set in
    /// Notebooks > Python, then a bundled one next to `exe`, then
    /// `HDS_PYTHON` (development). The system is never searched.
    pub fn from_app_settings(data_dir: PathBuf, store: &AppStore, exe: Option<&Path>) -> Self {
        let configured = store
            .get_pref::<String>(PREF_PYTHON)
            .ok()
            .flatten()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let base_python = configured
            .or_else(|| exe.and_then(hds_kernel::python::bundled_candidate))
            .or_else(|| {
                std::env::var_os("HDS_PYTHON")
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
            })
            .ok_or_else(|| {
                "no Python is set up: choose a Python 3 interpreter with ipykernel in \
                 Notebooks > Python"
                    .to_string()
            });
        Self {
            data_dir,
            base_python,
            limits: kernel_limits(store),
            spark: SparkRuntime::find(exe),
        }
    }

    /// What a kernel needs for `hds.spark()`: where the bundled JRE and
    /// Spark are, or why Spark is refused (ADR-0053).
    fn spark_env(&self) -> Result<Vec<(String, String)>, String> {
        let Some(spark) = &self.spark else {
            return Ok(vec![]);
        };
        if self.limits.block_network {
            return Ok(hds_kernel::spark::refused_env(
                hds_kernel::spark::REFUSED_NETWORK_BLOCKED,
            ));
        }
        let scratch = self.data_dir.join("spark");
        hds_kernel::create_private_dir(&scratch).map_err(|e| e.to_string())?;
        Ok(spark.kernel_env(&scratch))
    }

    pub fn trust_store(&self) -> TrustStore {
        TrustStore::new(self.data_dir.join("trusted-notebooks.json"))
    }

    /// The kernel for `notebook` in `environment` (or the base Python).
    pub fn kernel_spec(
        &self,
        notebook: &Path,
        environment: Option<&str>,
    ) -> Result<KernelSpec, String> {
        let python = match environment {
            Some(env) => EnvStore::new(self.data_dir.join("python-envs"))
                .interpreter(env)
                .map_err(|e| format!("Python environment {env}: {e}"))?,
            None => self.base_python.clone()?,
        };
        let runtime_dir = self.data_dir.join("kernels");
        let sdk_dir = sdk::install(&self.data_dir.join("python-sdk")).map_err(|e| e.to_string())?;
        Ok(KernelSpec {
            env: self.spark_env()?,
            python,
            cwd: notebook
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| runtime_dir.clone()),
            runtime_dir,
            pythonpath: vec![sdk_dir],
            startup_timeout: STARTUP,
            limits: self.limits,
        })
    }
}

fn hds_meta<'a>(nb: &'a Notebook, key: &str) -> Option<&'a Value> {
    nb.metadata.get("hds").and_then(|h| h.get(key))
}

/// Read a project notebook, checking its path first.
pub fn read_notebook(project: &Path, rel: &str) -> Result<(PathBuf, Notebook), String> {
    if !notebook_path_ok(rel) {
        return Err(format!("{rel:?} is not a notebook of this project"));
    }
    let path = project.join(rel);
    // No link below the project folder is followed (F29): a linked notebook
    // would run in the link's folder with the trust of its target.
    hds_core::fs_guard::check_within(project, &path).map_err(|e| format!("notebook {rel}: {e}"))?;
    let nb = Notebook::read(&path).map_err(|e| format!("notebook {rel}: {e}"))?;
    Ok((path, nb))
}

/// What one notebook activity carries out.
pub struct NotebookRun<'a> {
    pub setup: &'a NotebookSetup,
    pub project: &'a Path,
    pub notebook: &'a str,
    pub parameters: &'a Map<String, Value>,
    pub fingerprint: &'a str,
    pub warehouses: Arc<dyn Warehouses>,
}

impl NotebookRun<'_> {
    pub fn run(&self, ctx: &ActivityContext) -> Result<Value, String> {
        let rel = self.notebook;
        let (path, nb) = read_notebook(self.project, rel)?;
        let trusted = self
            .setup
            .trust_store()
            .is_trusted(&path, &nb)
            .map_err(|e| e.to_string())?;
        if !trusted {
            return Err(format!(
                "notebook {rel} is not trusted (it was changed outside the app, or never \
                 reviewed): open it, review its code and choose Trust"
            ));
        }
        if !self.fingerprint.is_empty() && self.fingerprint != nb.code_fingerprint() {
            return Err(format!(
                "notebook {rel} changed since this schedule was saved (for example by a Git \
                 pull); review it and save the schedule again to run the new version"
            ));
        }
        let mut params = match hds_meta(&nb, "parameters") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        for (k, v) in self.parameters {
            params.insert(k.clone(), v.clone());
        }
        let warehouse = hds_meta(&nb, "warehouse")
            .and_then(Value::as_str)
            .map(str::to_string);
        let environment = hds_meta(&nb, "environment").and_then(Value::as_str);
        let spec = self.setup.kernel_spec(&path, environment)?;
        let cells: Vec<(usize, &str)> = nb
            .cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.cell_type == CellType::Code && !c.source.trim().is_empty())
            .map(|(i, c)| (i, c.source.as_str()))
            .collect();
        let (cells_run, outputs) = run_cells(
            self.setup,
            spec,
            ctx,
            Headless::new(self.warehouses.clone(), warehouse, Value::Object(params)).emitting(
                &self.setup.data_dir,
                &ctx.pipeline_id,
                rel,
            ),
            &cells,
            |i| format!("cell {} of {rel}", i + 1),
        )?;
        Ok(json!({ "cells": cells_run, "outputs": outputs }))
    }
}

/// The largest Python script a pipeline runs.
pub const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;

/// A script as the trust store sees it: one code cell. The same text
/// always has the same fingerprint.
///
/// Line endings are made LF first: a Git checkout on Windows writes CRLF
/// (Git for Windows sets `core.autocrlf=true`), while a script exported from
/// a pinned commit keeps the committed LF. Python reads both the same, so
/// the script's fingerprint must not depend on them (HDS-106).
pub fn script_notebook(text: &str) -> Notebook {
    let mut nb = Notebook::new();
    let text = text.replace("\r\n", "\n");
    nb.cells = vec![hds_kernel::Cell::new(CellType::Code, &text)];
    nb
}

/// Read a project Python script, checking its path and size first.
pub fn read_script(project: &Path, rel: &str) -> Result<(PathBuf, String), String> {
    if !script_path_ok(rel) {
        return Err(format!("{rel:?} is not a Python script of this project"));
    }
    let path = project.join(rel);
    // A regular file of the project itself, no link followed (F29), read
    // with a bound on the handle.
    let bytes = hds_core::fs_guard::read_regular_bounded_within(project, &path, MAX_SCRIPT_BYTES)
        .map_err(|e| format!("script {rel}: {e}"))?
        .ok_or_else(|| {
            format!(
                "script {rel} is larger than {} KiB",
                MAX_SCRIPT_BYTES / 1024
            )
        })?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("script {rel}: stream did not contain valid UTF-8"))?;
    Ok((path, text))
}

/// What one Python script activity carries out (the script runs as one
/// cell; trust and pinning work as for notebooks).
pub struct ScriptRun<'a> {
    pub setup: &'a NotebookSetup,
    pub project: &'a Path,
    pub script: &'a str,
    pub parameters: &'a Map<String, Value>,
    pub warehouse: &'a str,
    pub environment: &'a str,
    pub fingerprint: &'a str,
    pub warehouses: Arc<dyn Warehouses>,
    /// Start a local Spark session with this many worker threads (0: one
    /// per processor) before the script (a Spark activity, ADR-0053).
    pub spark_cores: Option<u32>,
}

impl ScriptRun<'_> {
    pub fn run(&self, ctx: &ActivityContext) -> Result<Value, String> {
        let rel = self.script;
        let (path, text) = read_script(self.project, rel)?;
        let nb = script_notebook(&text);
        let trusted = self
            .setup
            .trust_store()
            .is_trusted(&path, &nb)
            .map_err(|e| e.to_string())?;
        if !trusted {
            return Err(format!(
                "script {rel} is not trusted (it is new, or changed since it was reviewed): \
                 review its code in the activity and choose Trust"
            ));
        }
        if !self.fingerprint.is_empty() && self.fingerprint != nb.code_fingerprint() {
            return Err(format!(
                "script {rel} changed since this schedule was saved (for example by a Git \
                 pull); review it and save the schedule again to run the new version"
            ));
        }
        let environment = Some(self.environment).filter(|e| !e.is_empty());
        let spec = self.setup.kernel_spec(&path, environment)?;
        let warehouse = Some(self.warehouse.to_string()).filter(|w| !w.is_empty());
        // A Spark activity starts Spark first, so a missing or refused Spark
        // is reported before any of the script runs.
        let start = self.spark_cores.map(|cores| {
            let cores = if cores == 0 {
                "None".to_string()
            } else {
                cores.to_string()
            };
            format!("import hds as _hds\n_hds.spark(cores={cores})\ndel _hds\n")
        });
        let mut cells: Vec<(usize, &str)> = Vec::new();
        if let Some(start) = &start {
            cells.push((usize::MAX, start.as_str()));
        }
        cells.push((0, text.as_str()));
        let (_, outputs) = run_cells(
            self.setup,
            spec,
            ctx,
            Headless::new(
                self.warehouses.clone(),
                warehouse,
                Value::Object(self.parameters.clone()),
            )
            .emitting(&self.setup.data_dir, &ctx.pipeline_id, rel),
            &cells,
            |i| {
                if i == usize::MAX {
                    "starting Spark".to_string()
                } else {
                    rel.to_string()
                }
            },
        )?;
        Ok(json!({ "outputs": outputs }))
    }
}

/// Loads the rule's table as `df` for `check(df)`.
const QUALITY_LOAD: &str =
    "import hds as _hds_sdk\n_hds_quality_df = _hds_sdk.table(_HDS_TABLE)\ndel _HDS_TABLE\n";

/// Calls the rule's `check(df)` and reports what it found through
/// `hds.output`, with a sample small enough for a run record.
const QUALITY_EVALUATE: &str = r#"import json as _hds_json
import pandas as _hds_pd
_hds_r = check(_hds_quality_df.copy())
_hds_why = "check(df) must return the rows that break the rule (a DataFrame), a True/False Series (True where a row breaks it), or a count"
if _hds_r is None or isinstance(_hds_r, bool):
    raise TypeError(_hds_why)
if isinstance(_hds_r, _hds_pd.Series):
    if _hds_r.dtype != bool:
        raise TypeError(_hds_why)
    _hds_r = _hds_quality_df[_hds_r.reindex(_hds_quality_df.index, fill_value=False)]
if isinstance(_hds_r, _hds_pd.DataFrame):
    _hds_failed = len(_hds_r)
    def _hds_cell(v):
        try:
            if v is None or bool(_hds_pd.isna(v)):
                return None
        except (TypeError, ValueError):
            pass
        return str(v)[:200]
    _hds_head = _hds_r.iloc[:20, :50]
    _hds_sample = {
        "columns": [str(c) for c in _hds_head.columns],
        "rows": [[_hds_cell(v) for v in row] for row in _hds_head.itertuples(index=False, name=None)],
    }
    while _hds_sample["rows"] and len(_hds_json.dumps(_hds_sample)) > 40000:
        _hds_sample["rows"].pop()
elif hasattr(_hds_r, "__index__"):
    _hds_failed = int(_hds_r)
    _hds_sample = None
else:
    raise TypeError(_hds_why)
if _hds_failed < 0:
    raise ValueError("check(df) returned a negative count")
_hds_sdk.output(hds_quality={"checked": len(_hds_quality_df), "failed": _hds_failed, "sample": _hds_sample})
"#;

/// Runs an approved Python data-quality rule (ADR-0048) against a warehouse
/// table in a fresh kernel, with the app's kernel limits and network
/// block. `code` defines `check(df)`.
pub fn run_python_rule(
    setup: &NotebookSetup,
    warehouses: Arc<dyn Warehouses>,
    warehouse: &str,
    table: &str,
    code: &str,
    ctx: &ActivityContext,
) -> Result<hds_governance::quality::PythonFound, String> {
    let anchor = setup.data_dir.join("kernels").join("quality-rule.py");
    let spec = setup.kernel_spec(&anchor, None)?;
    let name = serde_json::to_string(table).map_err(|e| e.to_string())?;
    let load = format!("_HDS_TABLE = {name}\n{QUALITY_LOAD}");
    let (_, outputs) = run_cells(
        setup,
        spec,
        ctx,
        Headless::new(warehouses, Some(warehouse.to_string()), json!({})),
        &[(0, load.as_str()), (1, code), (2, QUALITY_EVALUATE)],
        |i| match i {
            0 => "reading the table".to_string(),
            1 => "the rule's code".to_string(),
            _ => "check(df)".to_string(),
        },
    )?;
    let found = outputs
        .get("hds_quality")
        .ok_or("check(df) reported nothing")?;
    let count = |k: &str| {
        found
            .get(k)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("check(df) reported no {k} count"))
    };
    let sample = match found.get("sample") {
        Some(Value::Object(s)) => {
            let text = |v: &Value| v.as_str().map(str::to_string);
            Some(hds_governance::quality::Sample {
                columns: s
                    .get("columns")
                    .and_then(Value::as_array)
                    .map(|c| c.iter().filter_map(text).collect())
                    .unwrap_or_default(),
                rows: s
                    .get("rows")
                    .and_then(Value::as_array)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(Value::as_array)
                            .map(|r| r.iter().map(text).collect())
                            .collect()
                    })
                    .unwrap_or_default(),
                counted: false,
            })
        }
        _ => None,
    };
    Ok(hds_governance::quality::PythonFound {
        checked: count("checked")?,
        failed: count("failed")?,
        sample,
    })
}

/// Run `cells` in order in a fresh kernel, stopped afterwards. `place`
/// names a cell in messages. Returns the cells run and the `hds.output`
/// values.
fn run_cells(
    setup: &NotebookSetup,
    spec: KernelSpec,
    ctx: &ActivityContext,
    mut handler: Headless,
    cells: &[(usize, &str)],
    place: impl Fn(usize) -> String,
) -> Result<(u64, Value), String> {
    let stage = setup.data_dir.join("kernels").join(format!(
        "run-{}-{}",
        ctx.run_id,
        uuid::Uuid::new_v4().simple()
    ));
    hds_kernel::create_private_dir(&stage).map_err(|e| e.to_string())?;
    let _cleanup = RemoveOnDrop(stage.clone());
    handler.stage = stage;

    if ctx.cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    let kernel = Arc::new(Kernel::start(spec).map_err(|e| start_error(&e.to_string()))?);
    let _stop = StopOnDrop(kernel.clone());
    let mut cells_run = 0u64;
    for (i, source) in cells {
        if ctx.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        handler.collector = OutputCollector::new();
        let k = kernel.clone();
        let outcome = watch(ctx, &kernel, || k.execute(source, &mut handler));
        let outcome = match outcome {
            Ok(o) => o,
            Err(_) if ctx.cancel.is_cancelled() => return Err("cancelled".into()),
            Err(e) => return Err(format!("{}: {e}", place(*i))),
        };
        cells_run += 1;
        if handler.asked_input {
            return Err(format!(
                "{} asked for input, which a pipeline run cannot give; use a parameter \
                 (hds.params()) instead",
                place(*i)
            ));
        }
        match outcome.status {
            ExecStatus::Ok => {}
            ExecStatus::Error | ExecStatus::Aborted => {
                return Err(format!(
                    "{} failed: {}",
                    place(*i),
                    error_text(handler.collector.outputs())
                ));
            }
        }
    }
    Ok((
        cells_run,
        Value::Object(std::mem::take(&mut handler.outputs)),
    ))
}

fn start_error(text: &str) -> String {
    if text.contains("No module named ipykernel") {
        "ipykernel is not installed in this Python environment, so its notebooks cannot run".into()
    } else {
        text.to_string()
    }
}

/// The error a failed cell showed: its name and message, one bounded line.
pub fn error_text(outputs: &[Value]) -> String {
    let err = outputs
        .iter()
        .rev()
        .find(|o| o.get("output_type").and_then(Value::as_str) == Some("error"));
    let text = match err {
        Some(e) => {
            let name = e.get("ename").and_then(Value::as_str).unwrap_or("Error");
            let value = e.get("evalue").and_then(Value::as_str).unwrap_or("");
            if value.is_empty() {
                name.to_string()
            } else {
                format!("{name}: {value}")
            }
        }
        None => "the cell did not complete".to_string(),
    };
    let one_line: String = hds_kernel::output::strip_ansi(&text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if one_line.chars().count() > 500 {
        format!("{}…", one_line.chars().take(500).collect::<String>())
    } else {
        one_line
    }
}

/// Run `work`; a cancellation (or time-out) meanwhile stops the kernel, so
/// the cell ends at once, on every platform.
fn watch<T>(ctx: &ActivityContext, kernel: &Arc<Kernel>, work: impl FnOnce() -> T) -> T {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (d, token, k) = (done.clone(), ctx.cancel.clone(), kernel.clone());
    let watcher = std::thread::spawn(move || {
        while !d.load(std::sync::atomic::Ordering::SeqCst) {
            if token.is_cancelled() {
                k.shutdown(Duration::from_secs(2));
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let out = work();
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = watcher.join();
    out
}

struct StopOnDrop(Arc<Kernel>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.shutdown(Duration::from_secs(5));
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        // Only files staged between the run and its kernel live here.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Headless {
    warehouses: Arc<dyn Warehouses>,
    warehouse: Option<String>,
    params: Value,
    stage: PathBuf,
    outputs: Map<String, Value>,
    asked_input: bool,
    collector: OutputCollector,
    /// Where `hds.emit` raises events, and the source it records; `None`
    /// where events cannot be raised (quality rules).
    events: Option<(PathBuf, String)>,
}

fn split_name(name: &str) -> (String, String) {
    match name.split_once('.') {
        Some((s, t)) => (s.to_string(), t.to_string()),
        None => ("main".to_string(), name.to_string()),
    }
}

impl Headless {
    fn new(warehouses: Arc<dyn Warehouses>, warehouse: Option<String>, params: Value) -> Self {
        Self {
            warehouses,
            warehouse,
            params,
            stage: PathBuf::new(),
            outputs: Map::new(),
            asked_input: false,
            collector: OutputCollector::new(),
            events: None,
        }
    }

    /// Let `hds.emit` raise events in the schedules of `data_dir`, as
    /// raised by a run of `pipeline_id` from `place`.
    fn emitting(mut self, data_dir: &Path, pipeline_id: &str, place: &str) -> Self {
        let source = format!(
            "{} ({place})",
            hds_runtime::event_source_of_pipeline(pipeline_id)
        );
        self.events = Some((data_dir.to_path_buf(), source));
        self
    }

    fn warehouse(&self, asked: Option<String>) -> Result<Arc<dyn WarehouseHandle>, String> {
        let name = asked.or_else(|| self.warehouse.clone()).ok_or_else(|| {
            "this notebook has no warehouse: choose one in the notebook toolbar or pass \
             warehouse="
                .to_string()
        })?;
        self.warehouses.open(&name)
    }

    fn stage_file(&self) -> PathBuf {
        self.stage
            .join(format!("{}.parquet", uuid::Uuid::new_v4().simple()))
    }

    fn export(&self, wh: Option<String>, source: ExportSource) -> Result<Value, String> {
        let w = self.warehouse(wh)?;
        let dest = self.stage_file();
        w.with(&mut |w| {
            w.export_parquet(&source, &dest)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })?;
        Ok(json!(dest.display().to_string()))
    }

    fn handle(&mut self, req: SdkRequest) -> Result<Value, String> {
        match req {
            SdkRequest::Table {
                name,
                warehouse,
                limit,
            } => {
                let (schema, name) = split_name(&name);
                self.export(
                    warehouse,
                    ExportSource::Table {
                        schema,
                        name,
                        limit,
                    },
                )
            }
            SdkRequest::Sql { sql, warehouse } => self.export(warehouse, ExportSource::Query(sql)),
            SdkRequest::Stage => Ok(json!(self.stage_file().display().to_string())),
            SdkRequest::Write {
                path,
                table,
                warehouse,
                mode,
            } => {
                let file = PathBuf::from(&path);
                let inside = file.parent() == Some(self.stage.as_path()) && file.is_file();
                if !inside {
                    return Err("hds.write can only load files it staged itself".into());
                }
                let mode = match mode.as_str() {
                    "replace" => LoadMode::Replace,
                    "append" => LoadMode::Append,
                    other => return Err(format!("unknown write mode {other:?}")),
                };
                let (schema, name) = split_name(&table);
                let w = self.warehouse(warehouse)?;
                let req = LoadRequest {
                    schema,
                    table: name,
                    source: LoadSource::File {
                        path: path.clone(),
                        format: FileFormat::Parquet,
                    },
                    mode,
                    create_if_missing: true,
                };
                let mut rows = 0i64;
                let res = w.with(&mut |w| {
                    rows = w.load(&req).map_err(|e| e.to_string())?.rows_inserted;
                    Ok(())
                });
                let _ = std::fs::remove_file(&file);
                res.map(|_| json!(rows))
            }
            SdkRequest::Params => Ok(self.params.clone()),
            SdkRequest::Emit { event } => {
                let (data_dir, source) = self
                    .events
                    .as_ref()
                    .ok_or("hds.emit cannot be used in a data-quality rule")?;
                crate::events::raise(data_dir, &event, source).map(|(id, _)| json!(id))
            }
            SdkRequest::Output { values } => {
                let Value::Object(m) = values else {
                    return Err("hds.output takes named values".into());
                };
                let mut next = self.outputs.clone();
                next.extend(m);
                if Value::Object(next.clone()).to_string().len() > MAX_OUTPUT_BYTES {
                    return Err(format!(
                        "hds.output values are too large for a run record (at most {} KiB)",
                        MAX_OUTPUT_BYTES / 1024
                    ));
                }
                self.outputs = next;
                Ok(Value::Null)
            }
        }
    }
}

impl ExecuteHandler for Headless {
    fn output(&mut self, o: Output) {
        // Kept only to report the error of a failed cell.
        self.collector.apply(o);
    }

    fn input(&mut self, prompt: &str, _password: bool) -> String {
        if let Some(req) = sdk::parse_prompt(prompt) {
            return match req.map_err(|e| e.to_string()).and_then(|r| self.handle(r)) {
                Ok(v) => sdk::reply_ok(v),
                Err(e) => sdk::reply_err(&e),
            };
        }
        self.asked_input = true;
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F29: a pipeline's notebook or script that is a symbolic link, or sits
    /// in a linked folder, is refused rather than run in the link's folder
    /// with the trust of its target.
    #[cfg(unix)]
    #[test]
    fn linked_notebooks_and_scripts_are_refused() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tmp");
        let elsewhere = dir.path().join("Sales");
        std::fs::create_dir_all(&elsewhere).expect("mkdir");
        Notebook::new()
            .write(&elsewhere.join("Forecast.ipynb"))
            .expect("write");
        std::fs::write(elsewhere.join("job.py"), "print(1)\n").expect("write");

        let project = dir.path().join("clone.hdw");
        std::fs::create_dir_all(project.join("notebooks")).expect("mkdir");
        std::fs::create_dir_all(project.join("scripts")).expect("mkdir");
        symlink(
            elsewhere.join("Forecast.ipynb"),
            project.join("notebooks").join("Forecast.ipynb"),
        )
        .expect("link");
        symlink(
            elsewhere.join("job.py"),
            project.join("scripts").join("job.py"),
        )
        .expect("link");
        symlink(&elsewhere, project.join("scripts").join("lib")).expect("link");
        assert!(read_notebook(&project, "notebooks/Forecast.ipynb").is_err());
        assert!(read_script(&project, "scripts/job.py").is_err());
        assert!(read_script(&project, "scripts/lib/job.py").is_err());

        // The same files, not linked, are read.
        std::fs::remove_file(project.join("scripts").join("job.py")).expect("unlink");
        std::fs::write(project.join("scripts").join("job.py"), "print(1)\n").expect("write");
        assert_eq!(
            read_script(&project, "scripts/job.py").expect("read").1,
            "print(1)\n"
        );
    }

    /// HDS-106: the same script with CRLF line endings (a Git checkout on
    /// Windows) has the same fingerprint; a change to its code does not.
    #[test]
    fn line_endings_do_not_change_a_script_fingerprint() {
        let lf = script_notebook("x = 1\nprint(x)\n").code_fingerprint();
        let crlf = script_notebook("x = 1\r\nprint(x)\r\n").code_fingerprint();
        assert_eq!(lf, crlf);
        assert_ne!(lf, script_notebook("x = 2\nprint(x)\n").code_fingerprint());
    }

    #[test]
    fn kernel_limits_come_from_the_app_preferences() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b"))
            .expect("store")
            .0;
        let setup = NotebookSetup::from_app_settings(dir.path().into(), &store, None);
        assert!(setup.limits.is_none());
        store.set_pref(PREF_LIMIT_MEMORY, &2048u64).expect("pref");
        store.set_pref(PREF_LIMIT_CPU, &0u64).expect("pref");
        let setup = NotebookSetup::from_app_settings(dir.path().into(), &store, None);
        assert_eq!(
            setup.limits,
            KernelLimits {
                memory_mb: Some(2048),
                cpu_secs: None,
                block_network: false,
            }
        );
        let spec = NotebookSetup {
            base_python: Ok(PathBuf::from("/usr/bin/python3")),
            ..setup
        }
        .kernel_spec(&dir.path().join("n.ipynb"), None)
        .expect("spec");
        assert_eq!(spec.limits.memory_mb, Some(2048));

        // Offline mode, or the preference on its own, cuts Python off.
        let offline = hds_core::network::NetworkSettings {
            offline_mode: true,
            ..Default::default()
        };
        store
            .set_pref(crate::unattended::PREF_NETWORK, &offline)
            .expect("pref");
        assert!(kernel_limits(&store).block_network);
        store
            .set_pref(
                crate::unattended::PREF_NETWORK,
                &hds_core::network::NetworkSettings::default(),
            )
            .expect("pref");
        assert!(!kernel_limits(&store).block_network);
        store.set_pref(PREF_BLOCK_NETWORK, &true).expect("pref");
        assert!(kernel_limits(&store).block_network);
    }

    #[test]
    fn a_failed_cell_is_told_in_one_bounded_line() {
        let outs = vec![
            json!({"output_type": "stream", "name": "stdout", "text": "hello"}),
            json!({"output_type": "error", "ename": "ValueError", "evalue": "bad\nvalue \u{1b}[31mred\u{1b}[0m", "traceback": []}),
        ];
        assert_eq!(error_text(&outs), "ValueError: bad value red");
        let long = vec![json!({"output_type": "error", "ename": "E", "evalue": "x".repeat(900)})];
        assert_eq!(error_text(&long).chars().count(), 501);
        assert_eq!(error_text(&[]), "the cell did not complete");
    }
}
