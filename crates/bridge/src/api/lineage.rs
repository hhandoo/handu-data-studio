//! Lineage (Phase 9, ADR-0030): DTOs and calls over
//! `hds_governance::lineage`.
//!
//! The graph is built from what the open project and this computer hold:
//! the project's pipeline, recipe and model files, the local warehouses,
//! the run history, what notebooks were seen to read and write, the
//! catalogue and saved connections (by name; nothing is opened). It is kept
//! until something changes it or the person asks again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::{SecondsFormat, Utc};
use hds_connectors::{ConnectionConfig, Driver};
use hds_governance::catalog::{CatalogFiles, Inventory};
use hds_governance::lineage::{
    self, around, observed, ConnInfo, Direction, Engine, LineageGraph, LineageInputs,
    WarehouseFacts,
};
use hds_warehouse::WarehouseStore;
use parking_lot::Mutex;

use crate::state;

// ---- DTOs ---------------------------------------------------------------------------------

pub struct LineageNodeDto {
    pub key: String,
    /// An asset kind token, or `run_table`.
    pub kind: String,
    pub name: String,
    pub location: String,
    /// Pipelines, recipes and notebooks.
    pub process: bool,
    pub catalogued: bool,
    pub missing: bool,
    pub columns: Vec<String>,
    /// What is missing from its lineage, and why.
    pub notes: Vec<String>,
    /// Negative upstream, positive downstream, 0 for the focus.
    pub depth: i32,
    pub more_upstream: bool,
    pub more_downstream: bool,
}

pub struct LineageViaDto {
    /// `observed`, `declared` or `inferred`.
    pub evidence: String,
    pub text: String,
}

pub struct LineageEdgeDto {
    pub from: String,
    pub to: String,
    pub evidence: String,
    pub via: Vec<LineageViaDto>,
    pub observed_at: Option<String>,
}

pub struct LineageColumnDto {
    pub from: String,
    pub from_column: String,
    pub to: String,
    pub to_column: String,
    pub direct: bool,
    pub evidence: String,
    pub via: String,
}

pub struct LineageGraphDto {
    pub focus: String,
    pub nodes: Vec<LineageNodeDto>,
    pub edges: Vec<LineageEdgeDto>,
    pub columns: Vec<LineageColumnDto>,
    /// More nodes were reachable than are shown.
    pub truncated: bool,
    /// What could not be read at all.
    pub notes: Vec<String>,
    /// When the graph was built.
    pub built_at: String,
}

pub struct LineageDeclaredDto {
    pub key: String,
    pub upstream: Vec<String>,
    pub downstream: Vec<String>,
}

// ---- the graph ------------------------------------------------------------------------------

struct Cached {
    project: PathBuf,
    graph: LineageGraph,
    built_at: String,
}

fn cache() -> &'static Mutex<Option<Cached>> {
    static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Drops the built graph: the next request builds it again.
pub(crate) fn invalidate() {
    *cache().lock() = None;
}

/// How many loads of each warehouse are read.
const LOADS_PER_WAREHOUSE: usize = 500;
/// The most nodes a graph shows.
const MAX_NODES: usize = 150;

fn connections() -> Result<HashMap<String, ConnInfo>> {
    let st = state::get()?;
    let list = st.store.lock().list_connections()?;
    let mut out = HashMap::new();
    for c in list {
        let Ok(cfg) = serde_json::from_value::<ConnectionConfig>(c.config.clone()) else {
            continue;
        };
        let engine = match cfg.driver {
            Driver::Postgres => Engine::Postgres,
            Driver::MySql | Driver::MariaDb => Engine::Mysql,
            Driver::Sqlite => Engine::Sqlite,
            Driver::DuckDb => Engine::Duckdb,
        };
        let default_database = match cfg.driver {
            Driver::Sqlite => "main".to_string(),
            Driver::DuckDb => std::path::Path::new(&cfg.file_path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "memory".into()),
            _ => cfg.database.clone(),
        };
        out.insert(
            c.id,
            ConnInfo {
                name: c.name,
                engine,
                default_database,
            },
        );
    }
    Ok(out)
}

fn warehouses() -> Result<Vec<WarehouseFacts>> {
    let st = state::get()?;
    let store = WarehouseStore::new(st.paths.data_dir.join("warehouses"));
    let mut out = Vec::new();
    for info in store.list().map_err(|e| anyhow!(e.to_string()))? {
        let failed = |e: String| WarehouseFacts {
            name: info.name.clone(),
            error: Some(e),
            ..WarehouseFacts::default()
        };
        let ow = match crate::api::warehouse::open_warehouse(&info.name) {
            Ok(ow) => ow,
            Err(e) => {
                out.push(failed(e.to_string()));
                continue;
            }
        };
        let Some(wh) = ow.warehouse.try_lock_for(Duration::from_secs(2)) else {
            out.push(failed("busy with other work; refresh again later".into()));
            continue;
        };
        out.push(lineage::warehouse_facts(
            &info.name,
            &wh,
            LOADS_PER_WAREHOUSE,
        ));
    }
    Ok(out)
}

fn build_graph() -> Result<Cached> {
    let st = state::get()?;
    let connections = connections()?;
    let facts = warehouses()?;
    let runs = crate::api::pipelines::store().ok();
    let staging = st.paths.data_dir.join("kernels");
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to see its lineage")?;
    let entries = Inventory::new(p.database()).entries()?;
    let annotations = CatalogFiles::new(p.root()).annotations()?;
    let seen = observed::list(p.database())?;
    let mut graph = lineage::build(&LineageInputs {
        project_root: p.root(),
        entries: &entries,
        annotations: &annotations,
        connections: &connections,
        warehouses: &facts,
        runs: runs.as_deref(),
        observed: &seen,
        staging_dir: Some(&staging),
    });
    if runs.is_none() {
        graph
            .notes
            .push("The run history could not be opened: pipeline runs are not shown".into());
    }
    Ok(Cached {
        project: p.root().to_path_buf(),
        graph,
        built_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    })
}

fn current_project() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    Ok(guard
        .as_ref()
        .context("open or create a project to see its lineage")?
        .root()
        .to_path_buf())
}

/// The lineage around `focus`: `up` steps upstream and `down` downstream
/// (each 0 to 10). `rebuild` reads everything again; otherwise the graph
/// built last for this project is used.
pub fn lineage_graph(focus: String, up: u32, down: u32, rebuild: bool) -> Result<LineageGraphDto> {
    let project = current_project()?;
    let mut guard = cache().lock();
    let stale = rebuild || guard.as_ref().is_none_or(|c| c.project != project);
    if stale {
        *guard = Some(build_graph()?);
    }
    let c = guard.as_ref().context("the lineage graph was not built")?;
    let f = around(&c.graph, &focus, up.min(10), down.min(10), MAX_NODES).ok_or_else(|| {
        anyhow!("nothing is known about where this comes from or goes; it has no lineage yet")
    })?;
    Ok(LineageGraphDto {
        focus: f.focus,
        nodes: f
            .nodes
            .into_iter()
            .map(|n| LineageNodeDto {
                key: n.node.key,
                kind: n.node.kind,
                name: n.node.name,
                location: n.node.location,
                process: n.node.process,
                catalogued: n.node.catalogued,
                missing: n.node.missing,
                columns: n.node.columns,
                notes: n.node.notes,
                depth: n.depth,
                more_upstream: n.more_upstream,
                more_downstream: n.more_downstream,
            })
            .collect(),
        edges: f
            .edges
            .into_iter()
            .map(|e| LineageEdgeDto {
                from: e.from,
                to: e.to,
                evidence: e.evidence.token().into(),
                via: e
                    .via
                    .into_iter()
                    .map(|(ev, text)| LineageViaDto {
                        evidence: ev.token().into(),
                        text,
                    })
                    .collect(),
                observed_at: e.observed_at,
            })
            .collect(),
        columns: f
            .columns
            .into_iter()
            .map(|c| LineageColumnDto {
                from: c.from,
                from_column: c.from_column,
                to: c.to,
                to_column: c.to_column,
                direct: c.direct,
                evidence: c.evidence.token().into(),
                via: c.via,
            })
            .collect(),
        truncated: f.truncated,
        notes: f.notes,
        built_at: c.built_at.clone(),
    })
}

/// The lineage people declared for `key`.
pub fn lineage_declared(key: String) -> Result<LineageDeclaredDto> {
    let root = current_project()?;
    let ann = CatalogFiles::new(&root)
        .annotation(&key)?
        .unwrap_or_default();
    Ok(LineageDeclaredDto {
        key,
        upstream: ann.upstream,
        downstream: ann.downstream,
    })
}

/// Declares what `key` comes from and what it feeds, replacing what was
/// declared before. Other notes about it are kept.
pub fn lineage_declare(
    key: String,
    upstream: Vec<String>,
    downstream: Vec<String>,
) -> Result<LineageDeclaredDto> {
    let root = current_project()?;
    CatalogFiles::new(&root).save_lineage(&key, &upstream, &downstream, Utc::now())?;
    invalidate();
    lineage_declared(key)
}

/// Records what a notebook read or wrote through `hds` (called while a
/// cell runs). A failure is logged and does not fail the cell.
pub(crate) fn observe(notebook: &str, direction: Direction, asset: &str, detail: &str) {
    let result = (|| -> Result<()> {
        let st = state::get()?;
        let guard = st.project.lock();
        let p = guard.as_ref().context("no project is open")?;
        observed::record(
            p.database(),
            &hds_governance::catalog::keys::notebook(notebook),
            direction,
            asset,
            detail,
            Utc::now(),
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => invalidate(),
        Err(e) => tracing::warn!(error = %e, "a notebook's lineage was not recorded"),
    }
}
