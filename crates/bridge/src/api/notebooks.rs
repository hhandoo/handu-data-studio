//! Notebooks: Python interpreters and environments, `.ipynb` files in the
//! project's `notebooks/` folder with trust (D13), Jupyter kernels, cell
//! runs streamed to the UI, SQL cells run in a warehouse, and the requests
//! of the `hds` Python SDK. The kernel work is `hds_kernel`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure, Context, Result};
use hds_file_engine::sql_refs::{read_refs, Relation, SqlDialect, SqlRefs};
use hds_governance::catalog::keys;
use hds_governance::lineage::Direction;
use hds_kernel::env::EnvStore;
use hds_kernel::sdk::{self, SdkRequest};
use hds_kernel::{
    python, CellType, ExecStatus, ExecuteHandler, Kernel, KernelError, KernelSpec, Notebook,
    Output, OutputCollector, PythonInfo, TrustStore,
};
use hds_warehouse::{ExportSource, FileFormat, LoadMode, LoadRequest, LoadSource};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use crate::api::lineage;
use crate::api::warehouse::open_warehouse;
use crate::frb_generated::StreamSink;
use crate::state;

const PREF_PYTHON: &str = "python.interpreter";
const NOTEBOOKS: &str = "notebooks";
const HISTORY: &str = ".history";
/// Rows of a SQL cell kept in the notebook.
const SQL_CELL_ROWS: usize = 1000;
/// Rows of a SQL cell shown as text.
const SQL_TEXT_ROWS: usize = 50;
/// Outputs are sent to the UI at most this often while a cell runs.
const EMIT_EVERY: Duration = Duration::from_millis(100);

// ---- DTOs -------------------------------------------------------------------------------

pub struct PythonStatusDto {
    /// `configured` (chosen by the user), `bundled`, `development`
    /// (`HDS_PYTHON`) or `none`.
    pub source: String,
    pub executable: Option<String>,
    pub version: Option<String>,
    pub ipykernel: Option<String>,
    pub pyarrow: Option<String>,
    pub pandas: Option<String>,
    /// Why notebooks cannot run, when they cannot.
    pub problem: Option<String>,
    /// The most memory a kernel may use, in MiB.
    pub memory_limit_mb: Option<u64>,
    /// The most processor time a kernel may use, in seconds.
    pub cpu_limit_secs: Option<u64>,
    /// Whether this operating system enforces those limits.
    pub limits_enforced: bool,
    /// Whether kernels started now are cut off from the network (D14):
    /// the preference or offline mode.
    pub network_blocked: bool,
    /// The "block network access" preference on its own.
    pub network_block_setting: bool,
    /// Whether this operating system can enforce the block. Where it
    /// cannot, kernels that must be cut off are not started.
    pub network_block_available: bool,
}

pub struct PythonEnvDto {
    pub name: String,
    pub path: String,
    pub version: Option<String>,
    pub ipykernel: Option<String>,
    pub problem: Option<String>,
}

pub struct PythonPackageDto {
    pub name: String,
    pub version: String,
    /// Installed in the environment itself, not seen from the base Python.
    pub local: bool,
}

pub struct NotebookSummaryDto {
    /// Relative to the project, e.g. `notebooks/clean.ipynb`.
    pub path: String,
    pub name: String,
    pub cells: u32,
    pub modified: String,
    pub error: Option<String>,
}

pub struct NotebookCellDto {
    pub id: String,
    /// `code`, `sql`, `markdown` or `raw`.
    pub cell_type: String,
    pub source: String,
    pub execution_count: Option<i64>,
    /// The nbformat outputs, as a JSON array.
    pub outputs_json: String,
    /// The cell's metadata, as a JSON object, kept as it was.
    pub metadata_json: String,
}

pub struct NotebookDocDto {
    pub path: String,
    pub cells: Vec<NotebookCellDto>,
    /// The notebook's metadata, as a JSON object.
    pub metadata_json: String,
    /// The code may run: the app made it, or the user trusted it after review.
    pub trusted: bool,
    /// The warehouse SQL cells and `hds` calls use (`metadata.hds.warehouse`).
    pub warehouse: Option<String>,
    /// The environment its kernel uses (`metadata.hds.environment`).
    pub environment: Option<String>,
    /// The code fingerprint of the notebook as the app last read or wrote
    /// it for this editor (open, create, import, save). The editor sends it
    /// back with each save: a save keeps trust only when it is the trusted
    /// file's fingerprint (F16), so content the editor holds from an
    /// untrusted version is never trusted by saving it.
    pub fingerprint: String,
}

/// What a save did.
pub struct NotebookSavedDto {
    /// The saved notebook may run.
    pub trusted: bool,
    /// The saved notebook's code fingerprint: the editor's
    /// [`NotebookDocDto::fingerprint`] from now on.
    pub fingerprint: String,
}

pub struct KernelDto {
    pub id: i64,
    pub notebook: String,
    pub environment: Option<String>,
    pub python: String,
    pub python_version: String,
    pub pid: i64,
}

pub struct CellEventDto {
    /// `outputs` (the cell's outputs so far), `input` (the cell waits for
    /// `kernel_input_reply`) or `done`.
    pub kind: String,
    pub outputs_json: Option<String>,
    pub prompt: Option<String>,
    pub password: bool,
    /// For `done`: `ok`, `error` or `aborted`.
    pub status: Option<String>,
    pub execution_count: Option<i64>,
    pub elapsed_ms: Option<i64>,
    /// For `done`: values recorded with `hds.output`, as a JSON object.
    pub run_outputs_json: Option<String>,
    /// For `done`: why the run stopped, when the kernel failed.
    pub message: Option<String>,
}

pub struct SqlCellResultDto {
    pub outputs_json: String,
    pub ok: bool,
    pub elapsed_ms: i64,
}

// ---- Python -------------------------------------------------------------------------------

fn env_store() -> Result<EnvStore> {
    Ok(EnvStore::new(
        state::get()?.paths.data_dir.join("python-envs"),
    ))
}

/// The interpreter notebooks use when no environment is chosen, and where
/// it came from. The system is never searched.
fn base_python() -> (String, Option<Result<PythonInfo, String>>) {
    let configured = state::get()
        .ok()
        .and_then(|st| {
            st.store
                .lock()
                .get_pref::<String>(PREF_PYTHON)
                .ok()
                .flatten()
        })
        .filter(|p| !p.is_empty());
    if let Some(p) = configured {
        return (
            "configured".into(),
            Some(python::probe(Path::new(&p)).map_err(|e| e.to_string())),
        );
    }
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|exe| python::bundled_candidate(&exe))
    {
        return (
            "bundled".into(),
            Some(python::probe(&p).map_err(|e| e.to_string())),
        );
    }
    if let Some(p) = std::env::var_os("HDS_PYTHON").filter(|p| !p.is_empty()) {
        return (
            "development".into(),
            Some(python::probe(Path::new(&p)).map_err(|e| e.to_string())),
        );
    }
    ("none".into(), None)
}

fn require_base_python() -> Result<PythonInfo> {
    match base_python().1 {
        Some(Ok(info)) => Ok(info),
        Some(Err(e)) => Err(anyhow!(e)),
        None => Err(anyhow!(
            "no Python is set up: choose a Python 3 interpreter with ipykernel in Notebooks > Python"
        )),
    }
}

pub fn python_status() -> Result<PythonStatusDto> {
    let (source, probed) = base_python();
    let limits = hds_service::notebook::kernel_limits(&state::get()?.store.lock());
    let mut status = match probed {
        None => PythonStatusDto {
            source,
            executable: None,
            version: None,
            ipykernel: None,
            pyarrow: None,
            pandas: None,
            memory_limit_mb: None,
            cpu_limit_secs: None,
            limits_enforced: false,
            network_blocked: false,
            network_block_setting: false,
            network_block_available: false,
            problem: Some(
                "Python is not bundled with this build yet. Choose a Python 3 interpreter that has ipykernel installed."
                    .into(),
            ),
        },
        Some(Err(e)) => PythonStatusDto {
            source,
            executable: None,
            version: None,
            ipykernel: None,
            pyarrow: None,
            pandas: None,
            memory_limit_mb: None,
            cpu_limit_secs: None,
            limits_enforced: false,
            network_blocked: false,
            network_block_setting: false,
            network_block_available: false,
            problem: Some(e),
        },
        Some(Ok(i)) => PythonStatusDto {
            source,
            executable: Some(i.executable.display().to_string()),
            version: Some(i.version.clone()),
            problem: (!i.can_run_kernels()).then(|| {
                "ipykernel is not installed in this Python, so notebooks cannot run".to_string()
            }),
            ipykernel: i.ipykernel,
            pyarrow: i.pyarrow,
            pandas: i.pandas,
            memory_limit_mb: None,
            cpu_limit_secs: None,
            limits_enforced: false,
            network_blocked: false,
            network_block_setting: false,
            network_block_available: false,
        },
    };
    status.memory_limit_mb = limits.memory_mb;
    status.cpu_limit_secs = limits.cpu_secs;
    status.limits_enforced = hds_kernel::LIMITS_ENFORCED;
    status.network_blocked = limits.block_network;
    status.network_block_setting = network_block_setting(&state::get()?.store.lock());
    status.network_block_available = hds_kernel::NETWORK_BLOCK_AVAILABLE;
    Ok(status)
}

fn network_block_setting(store: &hds_metadata::AppStore) -> bool {
    store
        .get_pref::<bool>(hds_service::notebook::PREF_BLOCK_NETWORK)
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// Cut Python kernels and scripts off from the network even when the app
/// is online (offline mode always does). Applies to kernels started
/// afterwards, in the editor and in pipeline runs.
pub fn python_set_block_network(blocked: bool) -> Result<PythonStatusDto> {
    crate::audit_log::record(
        "settings",
        if blocked {
            "blocked network access for Python"
        } else {
            "allowed network access for Python"
        },
        "python",
        "",
        python_set_block_network_unaudited(blocked),
    )
}

fn python_set_block_network_unaudited(blocked: bool) -> Result<PythonStatusDto> {
    state::get()?
        .store
        .lock()
        .set_pref(hds_service::notebook::PREF_BLOCK_NETWORK, &blocked)?;
    python_status()
}

/// The most memory (MiB) and processor time (seconds) a kernel may use;
/// `None` for no limit. Applies to kernels started afterwards, in the
/// editor and in pipeline runs.
pub fn python_set_limits(memory_mb: Option<u64>, cpu_secs: Option<u64>) -> Result<PythonStatusDto> {
    let detail = format!(
        "memory {}, processor time {}",
        memory_mb.map_or("none".into(), |m| format!("{m} MiB")),
        cpu_secs.map_or("none".into(), |c| format!("{c} s"))
    );
    crate::audit_log::record(
        "settings",
        "changed the Python kernel limits",
        "python",
        &detail,
        python_set_limits_unaudited(memory_mb, cpu_secs),
    )
}

fn python_set_limits_unaudited(
    memory_mb: Option<u64>,
    cpu_secs: Option<u64>,
) -> Result<PythonStatusDto> {
    if let Some(m) = memory_mb {
        ensure!(
            (512..=4 * 1024 * 1024).contains(&m),
            "a kernel memory limit must be between 512 MiB and 4 TiB"
        );
    }
    if let Some(c) = cpu_secs {
        ensure!(
            (10..=30 * 24 * 3600).contains(&c),
            "a processor time limit must be between 10 seconds and 30 days"
        );
    }
    let st = state::get()?;
    let store = st.store.lock();
    store.set_pref(
        hds_service::notebook::PREF_LIMIT_MEMORY,
        &memory_mb.unwrap_or(0),
    )?;
    store.set_pref(
        hds_service::notebook::PREF_LIMIT_CPU,
        &cpu_secs.unwrap_or(0),
    )?;
    drop(store);
    python_status()
}

/// Use `path` as the base interpreter (checked first), or clear the choice.
pub fn python_set_interpreter(path: Option<String>) -> Result<PythonStatusDto> {
    let st = state::get()?;
    match path {
        Some(p) => {
            let info = python::probe(Path::new(&p)).map_err(|e| anyhow!(e.to_string()))?;
            st.store
                .lock()
                .set_pref(PREF_PYTHON, &info.executable.display().to_string())?;
        }
        // An empty value means no choice.
        None => st.store.lock().set_pref(PREF_PYTHON, &String::new())?,
    }
    python_status()
}

fn env_dto(e: hds_kernel::EnvInfo) -> PythonEnvDto {
    PythonEnvDto {
        name: e.name,
        path: e.path.display().to_string(),
        version: e.python.as_ref().map(|p| p.version.clone()),
        ipykernel: e.python.as_ref().and_then(|p| p.ipykernel.clone()),
        problem: e.problem,
    }
}

pub fn python_envs() -> Result<Vec<PythonEnvDto>> {
    Ok(env_store()?.list()?.into_iter().map(env_dto).collect())
}

/// A new environment from the base interpreter. With `inherit`, packages
/// of the base (such as ipykernel) are available in it.
pub fn python_env_create(name: String, inherit: bool) -> Result<PythonEnvDto> {
    let base = require_base_python()?;
    Ok(env_dto(env_store()?.create(
        name.trim(),
        &base.executable,
        inherit,
    )?))
}

pub fn python_env_packages(name: String) -> Result<Vec<PythonPackageDto>> {
    Ok(env_store()?
        .packages(&name)?
        .into_iter()
        .map(|p| PythonPackageDto {
            name: p.name,
            version: p.version,
            local: p.local,
        })
        .collect())
}

/// Install wheel files, or a requirements file resolved from local
/// folders. Nothing is downloaded.
pub fn python_env_install(
    name: String,
    wheels: Vec<String>,
    requirements: Option<String>,
    find_links: Vec<String>,
) -> Result<String> {
    let target = name.clone();
    let detail = format!("{} files", wheels.len());
    crate::audit_log::record(
        "notebooks",
        "installed Python packages",
        &target,
        detail,
        python_env_install_unaudited(name, wheels, requirements, find_links),
    )
}

fn python_env_install_unaudited(
    name: String,
    wheels: Vec<String>,
    requirements: Option<String>,
    find_links: Vec<String>,
) -> Result<String> {
    let wheels: Vec<PathBuf> = wheels.into_iter().map(PathBuf::from).collect();
    let links: Vec<PathBuf> = find_links.into_iter().map(PathBuf::from).collect();
    Ok(env_store()?.install_offline(
        &name,
        &wheels,
        requirements.as_deref().map(Path::new),
        &links,
    )?)
}

pub fn python_env_uninstall(name: String, package: String) -> Result<()> {
    let target = name.clone();
    let detail = package.clone();
    crate::audit_log::record(
        "notebooks",
        "removed a Python package",
        &target,
        detail,
        python_env_uninstall_unaudited(name, package),
    )
}

fn python_env_uninstall_unaudited(name: String, package: String) -> Result<()> {
    Ok(env_store()?.uninstall(&name, &package)?)
}

/// Write `name==version` lines for the environment's own packages to `path`.
pub fn python_env_export(name: String, path: String) -> Result<()> {
    let text = env_store()?.export_requirements(&name)?;
    std::fs::write(&path, text).with_context(|| format!("could not write {path}"))?;
    Ok(())
}

/// Move the environment aside (to `.deleted/`); nothing is erased.
pub fn python_env_retire(name: String) -> Result<String> {
    Ok(env_store()?.retire(&name)?.display().to_string())
}

// ---- notebook files -----------------------------------------------------------------------

fn project_root() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep notebooks")?;
    Ok(p.root().to_path_buf())
}

fn trust_store() -> Result<TrustStore> {
    Ok(TrustStore::new(
        state::get()?.paths.data_dir.join("trusted-notebooks.json"),
    ))
}

/// A project-relative notebook path, checked to stay inside `notebooks/`.
/// No component below the project folder may be a symbolic link (or
/// junction): a linked `notebooks/` would have creates, saves and imports
/// write outside the project (C79), and a linked notebook would run in the
/// link's folder with the trust of its target (F29).
fn resolve(rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    let ok = p.extension().is_some_and(|e| e == "ipynb")
        && p.components().next() == Some(Component::Normal(NOTEBOOKS.as_ref()))
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && !p.components().any(|c| c.as_os_str() == HISTORY);
    ensure!(ok, "{rel:?} is not a notebook in this project");
    let root = project_root()?;
    let path = root.join(p);
    hds_core::fs_guard::check_within(&root, &path).map_err(|e| anyhow!("{rel}: {e}"))?;
    Ok(path)
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn validate_notebook_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.chars().count() <= 100
        && !name.starts_with(['.', '-', ' '])
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " -_.".contains(c));
    ensure!(
        ok,
        "{name:?} is not a valid notebook name: use letters, digits, spaces, '-', '_' or '.'"
    );
    Ok(())
}

pub fn notebooks_list() -> Result<Vec<NotebookSummaryDto>> {
    let root = project_root()?;
    let dir = root.join(NOTEBOOKS);
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| dir.display().to_string()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // Links are not followed: a notebook is a file of the project.
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if path.extension().is_none_or(|e| e != "ipynb") || !is_file {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
            .unwrap_or_default();
        let (cells, error) = match Notebook::read(&path) {
            Ok(nb) => (u32::try_from(nb.cells.len()).unwrap_or(u32::MAX), None),
            Err(e) => (0, Some(e.to_string())),
        };
        out.push(NotebookSummaryDto {
            name: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: relative(&root, &path),
            cells,
            modified,
            error,
        });
    }
    out.sort_by_key(|n| n.name.to_lowercase());
    Ok(out)
}

fn hds_meta(nb: &Notebook, key: &str) -> Option<String> {
    nb.metadata
        .get("hds")
        .and_then(|h| h.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn doc(rel: &str, nb: &Notebook, trusted: bool) -> NotebookDocDto {
    NotebookDocDto {
        path: rel.to_string(),
        cells: nb
            .cells
            .iter()
            .map(|c| NotebookCellDto {
                id: c.id.clone(),
                cell_type: c.cell_type.as_str().into(),
                source: c.source.clone(),
                execution_count: c.execution_count,
                outputs_json: Value::Array(c.outputs.clone()).to_string(),
                metadata_json: Value::Object(c.metadata.clone()).to_string(),
            })
            .collect(),
        metadata_json: Value::Object(nb.metadata.clone()).to_string(),
        trusted,
        warehouse: hds_meta(nb, "warehouse"),
        environment: hds_meta(nb, "environment"),
        fingerprint: nb.code_fingerprint(),
    }
}

fn parse_object(json: &str, what: &str) -> Result<Map<String, Value>> {
    match serde_json::from_str(json) {
        Ok(Value::Object(m)) => Ok(m),
        _ => bail!("{what} is not a JSON object"),
    }
}

fn from_doc(d: &NotebookDocDto) -> Result<Notebook> {
    let mut metadata = parse_object(&d.metadata_json, "the notebook metadata")?;
    let mut hds = metadata
        .get("hds")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, value) in [("warehouse", &d.warehouse), ("environment", &d.environment)] {
        match value {
            Some(v) => hds.insert(key.into(), json!(v)),
            None => hds.remove(key),
        };
    }
    if hds.is_empty() {
        metadata.remove("hds");
    } else {
        metadata.insert("hds".into(), Value::Object(hds));
    }
    let mut cells = Vec::with_capacity(d.cells.len());
    for c in &d.cells {
        let cell_type = CellType::parse(&c.cell_type)?;
        let mut meta = parse_object(&c.metadata_json, "cell metadata")?;
        let mut hds = meta
            .get("hds")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if cell_type == CellType::Sql {
            hds.insert("language".into(), json!("sql"));
        } else {
            hds.remove("language");
        }
        if hds.is_empty() {
            meta.remove("hds");
        } else {
            meta.insert("hds".into(), Value::Object(hds));
        }
        let outputs = match serde_json::from_str(&c.outputs_json) {
            Ok(Value::Array(a)) => a,
            _ => bail!("the outputs of a cell are not a JSON array"),
        };
        cells.push(hds_kernel::Cell {
            id: c.id.clone(),
            cell_type,
            source: c.source.clone(),
            metadata: meta,
            execution_count: c.execution_count,
            outputs,
            attachments: None,
        });
    }
    // Attachments of markdown cells are kept from the file.
    let mut nb = Notebook { cells, metadata };
    if let Ok(old) = Notebook::read(&resolve(&d.path)?) {
        for c in nb.cells.iter_mut() {
            if let Some(o) = old.cell(&c.id) {
                c.attachments = o.attachments.clone();
            }
        }
    }
    Ok(nb)
}

/// A new notebook in `notebooks/`, trusted because the app made it.
pub fn notebook_create(name: String) -> Result<NotebookDocDto> {
    let name = name.trim();
    validate_notebook_name(name)?;
    let rel = format!("{NOTEBOOKS}/{name}.ipynb");
    let path = resolve(&rel)?;
    ensure!(!path.exists(), "a notebook named {name:?} already exists");
    let nb = Notebook::new();
    nb.write(&path)?;
    trust_store()?.trust(&path, &nb)?;
    Ok(doc(&rel, &nb, true))
}

pub fn notebook_open(path: String) -> Result<NotebookDocDto> {
    let p = resolve(&path)?;
    let nb = Notebook::read(&p)?;
    let trusted = trust_store()?.is_trusted(&p, &nb)?;
    Ok(doc(&path, &nb, trusted))
}

/// Save the notebook. It stays trusted only if what the editor started
/// from is the trusted file it replaces: the file on disk is trusted, the
/// editor showed it as trusted, and the editor's
/// [`NotebookDocDto::fingerprint`] is that file's (F16). Editing an
/// untrusted notebook, or content the editor still holds from a version
/// that was not trusted (say, before a branch switch), does not make it
/// trusted; the person reviews it and chooses Trust.
pub fn notebook_save(notebook: NotebookDocDto) -> Result<NotebookSavedDto> {
    let path = resolve(&notebook.path)?;
    let nb = from_doc(&notebook)?;
    let trust = trust_store()?;
    let keeps_trust = match Notebook::read(&path) {
        Ok(old) => keeps_trust(&notebook, &old, trust.is_trusted(&path, &old)?),
        Err(_) => false,
    };
    nb.write(&path)?;
    if keeps_trust {
        trust.trust(&path, &nb)?;
    }
    Ok(NotebookSavedDto {
        trusted: keeps_trust,
        fingerprint: nb.code_fingerprint(),
    })
}

/// Whether a save of `editor` over `on_disk` keeps trust (F16).
fn keeps_trust(editor: &NotebookDocDto, on_disk: &Notebook, disk_trusted: bool) -> bool {
    disk_trusted && editor.trusted && editor.fingerprint == on_disk.code_fingerprint()
}

/// The user reviewed the notebook's code and allows it to run. `notebook`
/// is what was shown to them: the file on disk is trusted only if its code
/// and parameters are the same, so a change that arrived meanwhile (a Git
/// pull, another editor) is not trusted unseen.
pub fn notebook_trust(notebook: NotebookDocDto) -> Result<()> {
    let target = notebook.path.clone();
    crate::audit_log::record(
        "notebooks",
        "trusted a notebook",
        &target,
        "",
        notebook_trust_unaudited(notebook),
    )
}

fn notebook_trust_unaudited(notebook: NotebookDocDto) -> Result<()> {
    let p = resolve(&notebook.path)?;
    let shown = from_doc(&notebook)?;
    let on_disk = Notebook::read(&p)?;
    if shown.code_fingerprint() != on_disk.code_fingerprint() {
        bail!(
            "the notebook changed on disk since it was shown: reopen it and review it again \
             before trusting it"
        );
    }
    trust_store()?.trust(&p, &on_disk)?;
    Ok(())
}

/// Copy an `.ipynb` file into the project. It is not trusted until reviewed.
pub fn notebook_import(source: String) -> Result<NotebookDocDto> {
    let target = crate::audit_log::file_name(&source);
    crate::audit_log::record(
        "notebooks",
        "imported a notebook",
        &target,
        "",
        notebook_import_unaudited(source),
    )
}

fn notebook_import_unaudited(source: String) -> Result<NotebookDocDto> {
    let src = PathBuf::from(&source);
    let nb = Notebook::read(&src)?;
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "notebook".into());
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches(['.', '-', ' ']).to_string();
    let base = if clean.is_empty() {
        "notebook".into()
    } else {
        clean
    };
    let mut name = base.clone();
    let mut n = 1;
    while resolve(&format!("{NOTEBOOKS}/{name}.ipynb"))?.exists() {
        n += 1;
        name = format!("{base} {n}");
    }
    let rel = format!("{NOTEBOOKS}/{name}.ipynb");
    let dest = resolve(&rel)?;
    nb.write(&dest)?;
    trust_store()?.forget(&dest)?;
    Ok(doc(&rel, &nb, false))
}

/// Move the notebook to `notebooks/.history/`; nothing is erased.
pub fn notebook_delete(path: String) -> Result<String> {
    let target = path.clone();
    crate::audit_log::record(
        "notebooks",
        "deleted a notebook",
        &target,
        "",
        notebook_delete_unaudited(path),
    )
}

fn notebook_delete_unaudited(path: String) -> Result<String> {
    let p = resolve(&path)?;
    ensure!(p.is_file(), "{path} was not found");
    let root = project_root()?;
    let hist = root.join(NOTEBOOKS).join(HISTORY);
    // A linked notebooks/.history is refused, not followed (F47).
    hds_core::fs_guard::create_dir_all_within(&root, &hist).map_err(|e| anyhow!(e))?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dest = hist.join(format!("{stem}-{stamp}.ipynb"));
    // Forgotten while the file is still there: the trust store keys files
    // by their canonical path, which a moved file no longer has (on macOS
    // and Windows it differs from the path as written).
    trust_store()?.forget(&p)?;
    hds_core::fs_guard::rename_within(&root, &p, &dest)?;
    Ok(relative(&root, &dest))
}

// ---- kernels -----------------------------------------------------------------------------

struct KernelEntry {
    notebook: String,
    environment: Option<String>,
    kernel: Mutex<Arc<Kernel>>,
    /// Where the running cell waits for the answer to `input()`.
    pending_input: Mutex<Option<mpsc::Sender<String>>>,
    stage: PathBuf,
}

fn kernels() -> &'static Mutex<HashMap<i64, Arc<KernelEntry>>> {
    static KERNELS: OnceLock<Mutex<HashMap<i64, Arc<KernelEntry>>>> = OnceLock::new();
    KERNELS.get_or_init(Default::default)
}

fn entry(id: i64) -> Result<Arc<KernelEntry>> {
    kernels()
        .lock()
        .get(&id)
        .cloned()
        .ok_or_else(|| anyhow!("that kernel is no longer running"))
}

/// Where notebook runs (the editor's kernels and pipeline activities)
/// find Python, the SDK and the trust records.
pub(crate) fn notebook_setup() -> Result<hds_service::NotebookSetup> {
    Ok(hds_service::NotebookSetup {
        data_dir: state::get()?.paths.data_dir.clone(),
        base_python: require_base_python()
            .map(|p| p.executable)
            .map_err(|e| e.to_string()),
        limits: hds_service::notebook::kernel_limits(&state::get()?.store.lock()),
        spark: hds_kernel::SparkRuntime::find(std::env::current_exe().ok().as_deref()),
    })
}

fn kernel_spec(notebook: &Path, environment: Option<&str>) -> Result<KernelSpec> {
    let setup = notebook_setup()?;
    if environment.is_none() {
        // The base interpreter's own message (none set up, or unusable).
        setup.base_python.clone().map_err(|e| anyhow!(e))?;
    }
    setup
        .kernel_spec(notebook, environment)
        .map_err(|e| anyhow!(e))
}

fn kernel_dto(id: i64, e: &KernelEntry) -> KernelDto {
    let k = e.kernel.lock().clone();
    KernelDto {
        id,
        notebook: e.notebook.clone(),
        environment: e.environment.clone(),
        python: k.spec().python.display().to_string(),
        python_version: k
            .info()
            .pointer("/language_info/version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        pid: i64::from(k.pid()),
    }
}

fn start_error(e: KernelError) -> anyhow::Error {
    let text = e.to_string();
    if text.contains("No module named ipykernel") {
        anyhow!(
            "ipykernel is not installed in this Python environment, so its notebooks cannot run"
        )
    } else {
        anyhow!(text)
    }
}

/// Start a kernel for the notebook, in `environment` or the base Python.
pub fn kernel_start(notebook: String, environment: Option<String>) -> Result<KernelDto> {
    let path = resolve(&notebook)?;
    // A kernel runs code from the notebook's folder; only for trusted ones.
    notebook_trusted(&notebook)?;
    let spec = kernel_spec(&path, environment.as_deref())?;
    let kernel = Kernel::start(spec).map_err(start_error)?;
    let st = state::get()?;
    let id = st.next_id();
    let stage = st
        .paths
        .data_dir
        .join("kernels")
        .join(format!("stage-{id}"));
    hds_kernel::create_private_dir(&stage).map_err(|e| anyhow!(e.to_string()))?;
    let e = Arc::new(KernelEntry {
        notebook,
        environment,
        kernel: Mutex::new(Arc::new(kernel)),
        pending_input: Mutex::new(None),
        stage,
    });
    let dto = kernel_dto(id, &e);
    kernels().lock().insert(id, e);
    Ok(dto)
}

/// Stop the kernel and start a fresh one; all variables are lost.
pub fn kernel_restart(id: i64) -> Result<KernelDto> {
    let e = entry(id)?;
    let spec = e.kernel.lock().spec().clone();
    e.pending_input.lock().take();
    e.kernel.lock().shutdown(Duration::from_secs(5));
    let fresh = Kernel::start(spec).map_err(start_error)?;
    *e.kernel.lock() = Arc::new(fresh);
    Ok(kernel_dto(id, &e))
}

pub fn kernel_interrupt(id: i64) -> Result<()> {
    let e = entry(id)?;
    // A cell waiting for input gets an empty answer after the interrupt.
    let k = e.kernel.lock().clone();
    k.interrupt().map_err(|e| anyhow!(e.to_string()))?;
    e.pending_input.lock().take();
    Ok(())
}

pub fn kernel_shutdown(id: i64) -> Result<()> {
    let Some(e) = kernels().lock().remove(&id) else {
        return Ok(());
    };
    e.pending_input.lock().take();
    e.kernel.lock().shutdown(Duration::from_secs(5));
    // The staging folder only holds files handed between the app and this kernel.
    let _ = std::fs::remove_dir_all(&e.stage);
    Ok(())
}

/// Whether the kernel process is still running. A kernel that stopped
/// stays registered until it is restarted or shut down.
pub fn kernel_alive(id: i64) -> Result<bool> {
    let k = entry(id)?.kernel.lock().clone();
    Ok(k.is_alive())
}

/// The answer to the `input()` the running cell waits for.
pub fn kernel_input_reply(id: i64, value: String) -> Result<()> {
    let e = entry(id)?;
    let tx = e
        .pending_input
        .lock()
        .take()
        .context("the cell is not waiting for input")?;
    tx.send(value)
        .map_err(|_| anyhow!("the cell is no longer waiting for input"))
}

fn notebook_trusted(rel: &str) -> Result<()> {
    let p = resolve(rel)?;
    let nb = Notebook::read(&p)?;
    ensure!(
        trust_store()?.is_trusted(&p, &nb)?,
        "this notebook was not made in this app or was changed outside it: review its code and choose Trust before running it"
    );
    Ok(())
}

struct CellRun<'a> {
    emit: &'a mut dyn FnMut(CellEventDto),
    entry: &'a KernelEntry,
    warehouse: Option<String>,
    params: Value,
    collector: OutputCollector,
    last_emit: Instant,
    dirty: bool,
    run_outputs: Map<String, Value>,
}

impl CellRun<'_> {
    fn emit_outputs(&mut self) {
        (self.emit)(CellEventDto {
            kind: "outputs".into(),
            outputs_json: Some(Value::Array(self.collector.outputs().to_vec()).to_string()),
            prompt: None,
            password: false,
            status: None,
            execution_count: None,
            elapsed_ms: None,
            run_outputs_json: None,
            message: None,
        });
        self.last_emit = Instant::now();
        self.dirty = false;
    }

    fn warehouse(&self, asked: Option<String>) -> Result<String> {
        asked.or_else(|| self.warehouse.clone()).context(
            "this notebook has no warehouse: choose one in the notebook toolbar or pass warehouse=",
        )
    }

    fn handle(&mut self, req: SdkRequest) -> Result<Value> {
        match req {
            SdkRequest::Table {
                name,
                warehouse,
                limit,
            } => {
                let (schema, table) = split_name(&name);
                let wh = self.warehouse(warehouse)?;
                let w = open_warehouse(&wh)?;
                let dest = self.stage_file();
                w.warehouse.lock().export_parquet(
                    &ExportSource::Table {
                        schema: schema.clone(),
                        name: table.clone(),
                        limit,
                    },
                    &dest,
                )?;
                lineage::observe(
                    &self.entry.notebook,
                    Direction::Read,
                    &keys::warehouse(&wh, &schema, &table),
                    "hds.table",
                );
                Ok(json!(dest.display().to_string()))
            }
            SdkRequest::Sql { sql, warehouse } => {
                let wh = self.warehouse(warehouse)?;
                let w = open_warehouse(&wh)?;
                let dest = self.stage_file();
                // What the query reads, from its text; the text itself is
                // not kept.
                let refs = read_refs(&sql, SqlDialect::Duckdb);
                w.warehouse
                    .lock()
                    .export_parquet(&ExportSource::Query(sql), &dest)?;
                observe_sql(&self.entry.notebook, &wh, &refs, "hds.sql");
                Ok(json!(dest.display().to_string()))
            }
            SdkRequest::Stage => Ok(json!(self.stage_file().display().to_string())),
            SdkRequest::Write {
                path,
                table,
                warehouse,
                mode,
            } => {
                let file = PathBuf::from(&path);
                let inside = file.parent() == Some(self.entry.stage.as_path()) && file.is_file();
                ensure!(inside, "hds.write can only load files it staged itself");
                let mode = match mode.as_str() {
                    "replace" => LoadMode::Replace,
                    "append" => LoadMode::Append,
                    other => bail!("unknown write mode {other:?}"),
                };
                let (schema, name) = split_name(&table);
                let wh = self.warehouse(warehouse)?;
                let w = open_warehouse(&wh)?;
                let mode_label = match mode {
                    LoadMode::Replace => "replace",
                    _ => "append",
                };
                let report = w.warehouse.lock().load(&LoadRequest {
                    schema: schema.clone(),
                    table: name.clone(),
                    source: LoadSource::File {
                        path: path.clone(),
                        format: FileFormat::Parquet,
                    },
                    mode,
                    create_if_missing: true,
                });
                // The staged copy is not needed once loaded (or refused).
                let _ = std::fs::remove_file(&file);
                let rows = report?.rows_inserted;
                lineage::observe(
                    &self.entry.notebook,
                    Direction::Write,
                    &keys::warehouse(&wh, &schema, &name),
                    &format!("hds.write ({mode_label})"),
                );
                Ok(json!(rows))
            }
            SdkRequest::Params => Ok(self.params.clone()),
            SdkRequest::Emit { event } => {
                let source = format!("from notebook {}", self.entry.notebook);
                Ok(json!(crate::api::scheduler::raise_event_from(
                    &event, &source
                )?))
            }
            SdkRequest::Output { values } => {
                let Value::Object(m) = values else {
                    bail!("hds.output takes named values");
                };
                self.run_outputs.extend(m);
                Ok(Value::Null)
            }
        }
    }

    fn stage_file(&self) -> PathBuf {
        self.entry
            .stage
            .join(format!("{}.parquet", uuid::Uuid::new_v4().simple()))
    }
}

fn split_name(name: &str) -> (String, String) {
    match name.split_once('.') {
        Some((s, t)) => (s.to_string(), t.to_string()),
        None => ("main".to_string(), name.to_string()),
    }
}

impl ExecuteHandler for CellRun<'_> {
    fn output(&mut self, o: Output) {
        if self.collector.apply(o) {
            self.dirty = true;
        }
        if self.dirty && self.last_emit.elapsed() >= EMIT_EVERY {
            self.emit_outputs();
        }
    }

    fn input(&mut self, prompt: &str, password: bool) -> String {
        if let Some(req) = sdk::parse_prompt(prompt) {
            return match req
                .map_err(anyhow::Error::from)
                .and_then(|r| self.handle(r))
            {
                Ok(v) => sdk::reply_ok(v),
                Err(e) => sdk::reply_err(&e.to_string()),
            };
        }
        if self.dirty {
            self.emit_outputs();
        }
        let (tx, rx) = mpsc::channel();
        *self.entry.pending_input.lock() = Some(tx);
        (self.emit)(CellEventDto {
            kind: "input".into(),
            outputs_json: None,
            prompt: Some(prompt.to_string()),
            password,
            status: None,
            execution_count: None,
            elapsed_ms: None,
            run_outputs_json: None,
            message: None,
        });
        // Interrupt and shutdown drop the sender: the answer is then empty,
        // and the interrupt stops the cell.
        rx.recv().unwrap_or_default()
    }
}

/// Run a code cell, streaming its outputs. The notebook must be trusted.
/// `params_json` is the object `hds.params()` returns.
pub fn kernel_execute(
    id: i64,
    code: String,
    warehouse: Option<String>,
    params_json: String,
    sink: StreamSink<CellEventDto>,
) -> Result<()> {
    kernel_execute_with(id, code, warehouse, params_json, &mut |ev| {
        // The UI may have gone away; the run still completes.
        let _ = sink.add(ev);
    })
}

/// `kernel_execute` with events passed to `emit` (used by tests).
#[flutter_rust_bridge::frb(ignore)]
pub fn kernel_execute_with(
    id: i64,
    code: String,
    warehouse: Option<String>,
    params_json: String,
    emit: &mut dyn FnMut(CellEventDto),
) -> Result<()> {
    let e = entry(id)?;
    notebook_trusted(&e.notebook)?;
    let params: Value = serde_json::from_str(&params_json).unwrap_or_else(|_| json!({}));
    let kernel = e.kernel.lock().clone();
    let mut run = CellRun {
        emit,
        entry: &e,
        warehouse,
        params,
        collector: OutputCollector::new(),
        last_emit: Instant::now(),
        dirty: false,
        run_outputs: Map::new(),
    };
    let result = kernel.execute(&code, &mut run);
    e.pending_input.lock().take();
    let run_outputs = std::mem::take(&mut run.run_outputs);
    let CellRun {
        emit, collector, ..
    } = run;
    let outputs = collector.into_outputs();
    let (status, count, elapsed, message) = match result {
        Ok(o) => (
            match o.status {
                ExecStatus::Ok => "ok",
                ExecStatus::Error => "error",
                ExecStatus::Aborted => "aborted",
            },
            o.execution_count,
            Some(i64::try_from(o.elapsed.as_millis()).unwrap_or(i64::MAX)),
            None,
        ),
        Err(err) => ("error", None, None, Some(err.to_string())),
    };
    emit(CellEventDto {
        kind: "done".into(),
        outputs_json: Some(Value::Array(outputs).to_string()),
        prompt: None,
        password: false,
        status: Some(status.into()),
        execution_count: count,
        elapsed_ms: elapsed,
        run_outputs_json: Some(Value::Object(run_outputs).to_string()),
        message,
    });
    Ok(())
}

// ---- SQL cells ---------------------------------------------------------------------------

fn table_text(columns: &[String], rows: &[Vec<Option<String>>], total: usize) -> String {
    let shown = &rows[..rows.len().min(SQL_TEXT_ROWS)];
    let cell = |v: &Option<String>| v.clone().unwrap_or_else(|| "NULL".into());
    let mut widths: Vec<usize> = columns.iter().map(|c| c.chars().count()).collect();
    for r in shown {
        for (i, v) in r.iter().enumerate() {
            if let Some(w) = widths.get_mut(i) {
                *w = (*w).max(cell(v).chars().count().min(40));
            }
        }
    }
    let fmt_row = |vals: Vec<String>| -> String {
        vals.iter()
            .zip(&widths)
            .map(|(v, w)| {
                let v: String = v.chars().take(40).collect();
                format!("{v:<w$}", w = *w)
            })
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let mut out = vec![fmt_row(columns.to_vec())];
    out.push(fmt_row(widths.iter().map(|w| "-".repeat(*w)).collect()));
    for r in shown {
        out.push(fmt_row(r.iter().map(cell).collect()));
    }
    if total > shown.len() {
        out.push(format!("… {} rows in all", total));
    }
    out.join("\n")
}

/// Records for lineage the warehouse tables and files that SQL run by
/// `notebook` on warehouse `wh` read and wrote, as read from its text.
fn observe_sql(notebook: &str, wh: &str, refs: &SqlRefs, detail: &str) {
    let key = |rel: &Relation| match rel.parts.as_slice() {
        [name] => Some(keys::warehouse(wh, "main", name)),
        [.., schema, name] => Some(keys::warehouse(wh, schema, name)),
        [] => None,
    };
    for (rels, direction) in [
        (refs.reads(), Direction::Read),
        (refs.writes(), Direction::Write),
    ] {
        for k in rels.iter().filter_map(key) {
            lineage::observe(notebook, direction, &k, detail);
        }
    }
    if let Ok(root) = project_root() {
        for (files, direction) in [
            (refs.files_read(), Direction::Read),
            (refs.files_written(), Direction::Write),
        ] {
            for f in files {
                let k = hds_governance::lineage::file_key(&root, &f);
                lineage::observe(notebook, direction, &k, detail);
            }
        }
    }
}

/// Run a SQL cell in the notebook's warehouse. Results are kept as a
/// table (up to 1,000 rows) and as text. The notebook must be trusted.
pub fn notebook_run_sql(
    notebook: String,
    warehouse: Option<String>,
    sql: String,
) -> Result<SqlCellResultDto> {
    notebook_trusted(&notebook)?;
    let name = warehouse.context(
        "this notebook has no warehouse: choose one in the notebook toolbar to run SQL cells",
    )?;
    let started = Instant::now();
    let w = open_warehouse(&name)?;
    // What the cell reads and writes, from its text (not kept).
    let refs = read_refs(&sql, SqlDialect::Duckdb);
    let result = w.warehouse.lock().query(&sql, SQL_CELL_ROWS);
    if result.is_ok() {
        observe_sql(&notebook, &name, &refs, "SQL cell");
    }
    let elapsed_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let outputs = match result {
        Ok(q) => {
            let columns: Vec<String> = q.result.columns.iter().map(|c| c.name.clone()).collect();
            let fields: Vec<Value> = q
                .result
                .columns
                .iter()
                .map(|c| json!({"name": c.name, "type": "string", "hds_type": c.data_type}))
                .collect();
            let data: Vec<Value> = q
                .result
                .rows
                .iter()
                .map(|r| {
                    Value::Object(
                        columns
                            .iter()
                            .zip(r)
                            .map(|(c, v)| (c.clone(), v.clone().map_or(Value::Null, Value::String)))
                            .collect(),
                    )
                })
                .collect();
            let n = q.result.rows.len();
            let mut text = table_text(&columns, &q.result.rows, n);
            if q.truncated {
                text.push_str(&format!("\n(first {SQL_CELL_ROWS} rows kept)"));
            }
            if columns.is_empty() {
                text = format!("{} statement(s) run", q.statements_executed);
            }
            vec![json!({
                "output_type": "execute_result",
                "execution_count": null,
                "data": {
                    "text/plain": text,
                    "application/vnd.dataresource+json": {"schema": {"fields": fields}, "data": data},
                },
                "metadata": {"hds": {"truncated": q.truncated, "rows": n}},
            })]
        }
        Err(e) => vec![json!({
            "output_type": "error",
            "ename": "SQL error",
            "evalue": e.to_string(),
            "traceback": [],
        })],
    };
    let ok = outputs[0]["output_type"] != "error";
    Ok(SqlCellResultDto {
        outputs_json: Value::Array(outputs).to_string(),
        ok,
        elapsed_ms,
    })
}

/// A Python script of the project, for the Python script activity.
pub struct ScriptSummaryDto {
    /// Relative to the project, e.g. `scripts/clean.py`.
    pub path: String,
    pub size: u64,
}

/// A script's text as it is on disk, and whether it may run.
pub struct ScriptDocDto {
    pub path: String,
    pub text: String,
    pub trusted: bool,
}

/// The project's Python scripts (`scripts/…/*.py`), hidden folders left out.
pub fn scripts_list() -> Result<Vec<ScriptSummaryDto>> {
    let root = project_root()?;
    let mut out = Vec::new();
    let mut todo = vec![(root.join("scripts"), 0usize)];
    while let Some((dir, depth)) = todo.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| dir.display().to_string()),
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            // Links are not followed: a script is a file of the project.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth < 8 {
                todo.push((path, depth + 1));
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "py") {
                let rel = relative(&root, &path);
                if hds_runtime::script_path_ok(&rel) {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
                    out.push(ScriptSummaryDto { path: rel, size });
                }
            }
            if out.len() >= 2000 {
                break;
            }
        }
    }
    out.sort_by_key(|s| s.path.to_lowercase());
    Ok(out)
}

/// The script's text for review.
pub fn script_open(path: String) -> Result<ScriptDocDto> {
    let root = project_root()?;
    let (file, text) = hds_service::notebook::read_script(&root, &path).map_err(|e| anyhow!(e))?;
    let trusted =
        trust_store()?.is_trusted(&file, &hds_service::notebook::script_notebook(&text))?;
    Ok(ScriptDocDto {
        path,
        text,
        trusted,
    })
}

/// The user reviewed `shown` and allows the script to run. The file is
/// trusted only if it still holds exactly that text.
pub fn script_trust(path: String, shown: String) -> Result<()> {
    let target = path.clone();
    crate::audit_log::record(
        "notebooks",
        "trusted a Python script",
        &target,
        "",
        script_trust_unaudited(path, shown),
    )
}

fn script_trust_unaudited(path: String, shown: String) -> Result<()> {
    let root = project_root()?;
    let (file, text) = hds_service::notebook::read_script(&root, &path).map_err(|e| anyhow!(e))?;
    if text != shown {
        bail!(
            "the script changed on disk since it was shown: open it again and review it before \
             trusting it"
        );
    }
    trust_store()?.trust(&file, &hds_service::notebook::script_notebook(&text))?;
    Ok(())
}
