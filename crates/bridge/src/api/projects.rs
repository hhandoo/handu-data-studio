//! Project management: create/open/close, recent projects, integrity,
//! backups, saved queries and query history.

use crate::state;
use anyhow::{Context, Result};
use hds_project::{IntegrityIssue, Project};
use std::path::PathBuf;

pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: String,
    pub updated_at: String,
    pub migration_note: String,
}

pub struct RecentProjectDto {
    pub path: String,
    pub name: String,
    pub last_opened_at: String,
    pub exists: bool,
}

pub struct SavedQueryDto {
    pub id: String,
    pub name: String,
    pub sql: String,
    pub target: String,
    pub updated_at: String,
}

pub struct HistoryEntryDto {
    pub id: i64,
    pub sql: String,
    pub target: String,
    pub started_at: String,
    pub duration_ms: i64,
    pub row_count: Option<i64>,
    pub status: String,
    pub error: Option<String>,
}

pub struct DatasetRefDto {
    pub id: String,
    pub name: String,
    pub source_path: String,
    pub format: String,
}

fn summary(p: &Project) -> ProjectSummary {
    let m = p.manifest();
    let r = p.migration_report();
    ProjectSummary {
        id: m.id.clone(),
        name: m.name.clone(),
        path: p.root().display().to_string(),
        created_at: m.created_at.clone(),
        updated_at: m.updated_at.clone(),
        migration_note: match &r.backup_path {
            Some(b) => format!(
                "Project metadata upgraded from v{} to v{}; backup at {}",
                r.from_version,
                r.to_version,
                b.display()
            ),
            None => String::new(),
        },
    }
}

fn with_project<T>(f: impl FnOnce(&Project) -> Result<T>) -> Result<T> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard.as_ref().context("no project is open")?;
    f(p)
}

/// Create a project at `parent_dir/<name>.hdw` and open it.
pub fn create_project(parent_dir: String, name: String) -> Result<ProjectSummary> {
    let st = state::get()?;
    let file_stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    anyhow::ensure!(
        !file_stem.trim_matches('-').is_empty(),
        "project name must contain letters or digits"
    );
    let p = Project::create(&PathBuf::from(parent_dir).join(&file_stem), &name)?;
    st.store
        .lock()
        .touch_recent_project(&p.root().display().to_string(), &p.manifest().name)?;
    let s = summary(&p);
    *st.project.lock() = Some(p);
    Ok(s)
}

pub fn open_project(path: String) -> Result<ProjectSummary> {
    let st = state::get()?;
    let p = Project::open(&PathBuf::from(&path))?;
    st.store
        .lock()
        .touch_recent_project(&p.root().display().to_string(), &p.manifest().name)?;
    let s = summary(&p);
    *st.project.lock() = Some(p);
    Ok(s)
}

pub fn close_project() -> Result<()> {
    *state::get()?.project.lock() = None;
    Ok(())
}

pub fn current_project() -> Result<Option<ProjectSummary>> {
    Ok(state::get()?.project.lock().as_ref().map(summary))
}

pub fn rename_project(name: String) -> Result<ProjectSummary> {
    let st = state::get()?;
    let mut guard = st.project.lock();
    let p = guard.as_mut().context("no project is open")?;
    p.rename(&name)?;
    st.store
        .lock()
        .touch_recent_project(&p.root().display().to_string(), &p.manifest().name)?;
    Ok(summary(p))
}

pub fn recent_projects() -> Result<Vec<RecentProjectDto>> {
    Ok(state::get()?
        .store
        .lock()
        .recent_projects(20)?
        .into_iter()
        .map(|r| RecentProjectDto {
            exists: PathBuf::from(&r.path).join("project.json").is_file(),
            path: r.path,
            name: r.name,
            last_opened_at: r.last_opened_at,
        })
        .collect())
}

/// Remove from the recent list only. The project folder is never deleted.
pub fn forget_recent_project(path: String) -> Result<()> {
    state::get()?.store.lock().forget_recent_project(&path)?;
    Ok(())
}

/// Human-readable integrity problems; empty when the project is healthy.
pub fn check_project_integrity() -> Result<Vec<String>> {
    with_project(|p| {
        Ok(p.check_integrity()?
            .issues
            .into_iter()
            .map(|i| match i {
                IntegrityIssue::MissingDirectory(d) => format!("Folder '{d}' is missing"),
                IntegrityIssue::DatabaseCorrupt(e) => format!("Metadata database problem: {e}"),
                IntegrityIssue::MissingDatasetSource { dataset, path } => {
                    format!("Dataset '{dataset}' points to a missing file: {path}")
                }
                IntegrityIssue::NonLocalDatasetSource { dataset, path } => format!(
                    "Dataset '{dataset}' points to a network share, device or URL, which was not \
                     opened: {path}"
                ),
            })
            .collect())
    })
}

/// Back up the open project into the application's backups folder.
pub fn backup_project() -> Result<String> {
    let st = state::get()?;
    let dest = st.paths.backups_dir().join("projects");
    with_project(|p| Ok(p.backup(&dest)?.display().to_string()))
}

/// Copy the open project to a new location ("Save As") and switch to it.
pub fn save_project_as(dest_path: String) -> Result<ProjectSummary> {
    let mut dest = PathBuf::from(dest_path);
    if dest.extension().and_then(|e| e.to_str()) != Some(hds_project::PROJECT_EXTENSION) {
        dest.set_extension(hds_project::PROJECT_EXTENSION);
    }
    let new_root = with_project(|p| Ok(p.copy_to(&dest)?))?;
    open_project(new_root.display().to_string())
}

// ---- saved queries & history ---------------------------------------------

/// History/saved-query target of the DuckDB console sessions.
pub(crate) const LOCAL_DUCKDB_TARGET: &str = "local-duckdb";

pub fn list_saved_queries() -> Result<Vec<SavedQueryDto>> {
    with_project(|p| {
        Ok(p.saved_queries()?
            .into_iter()
            .map(|q| SavedQueryDto {
                id: q.id,
                name: q.name,
                sql: q.sql,
                target: q.target,
                updated_at: q.updated_at,
            })
            .collect())
    })
}

/// Save a query. `target` is `local-duckdb` or a connection id.
pub fn save_query(name: String, sql: String, target: String) -> Result<SavedQueryDto> {
    with_project(|p| {
        let target = if target.trim().is_empty() {
            LOCAL_DUCKDB_TARGET
        } else {
            target.trim()
        };
        let q = p.save_query(&name, &sql, target)?;
        Ok(SavedQueryDto {
            id: q.id,
            name: q.name,
            sql: q.sql,
            target: q.target,
            updated_at: q.updated_at,
        })
    })
}

pub fn update_saved_query(id: String, name: String, sql: String) -> Result<()> {
    with_project(|p| Ok(p.update_query(&id, &name, &sql)?))
}

pub fn delete_saved_query(id: String) -> Result<()> {
    with_project(|p| Ok(p.delete_query(&id)?))
}

pub fn query_history(limit: u32) -> Result<Vec<HistoryEntryDto>> {
    with_project(|p| {
        Ok(p.history(limit)?
            .into_iter()
            .map(|h| HistoryEntryDto {
                id: h.id,
                sql: h.sql,
                target: h.target,
                started_at: h.started_at,
                duration_ms: h.duration_ms,
                row_count: h.row_count,
                status: h.status,
                error: h.error,
            })
            .collect())
    })
}

/// Delete all query history of the open project (saved queries are kept).
/// Returns how many entries were removed.
pub fn clear_query_history() -> Result<u32> {
    with_project(|p| Ok(p.clear_history()? as u32))
}

pub fn list_project_datasets() -> Result<Vec<DatasetRefDto>> {
    with_project(|p| {
        Ok(p.datasets()?
            .into_iter()
            .map(|d| DatasetRefDto {
                id: d.id,
                name: d.name,
                source_path: d.source_path,
                format: d.format,
            })
            .collect())
    })
}

pub fn remove_project_dataset(id: String) -> Result<()> {
    with_project(|p| Ok(p.remove_dataset(&id)?))
}

/// Record history when a project is open; silently skipped otherwise
/// (history is a project feature). Errors are logged, not surfaced, so a
/// history write failure never masks the query's own result.
pub(crate) fn record_history_if_open(
    sql: &str,
    target: &str,
    started_at: &str,
    duration_ms: i64,
    row_count: Option<i64>,
    status: &str,
    error: Option<&str>,
) {
    let Ok(st) = state::get() else { return };
    if let Some(p) = st.project.lock().as_ref() {
        if let Err(e) = p.record_history(
            sql,
            target,
            started_at,
            duration_ms,
            row_count,
            status,
            error,
        ) {
            tracing::warn!(error = %e, "failed to record query history");
        }
    }
}

pub(crate) fn register_dataset_if_open(name: &str, path: &str, format: &str) {
    let Ok(st) = state::get() else { return };
    if let Some(p) = st.project.lock().as_ref() {
        if let Err(e) = p.add_dataset(name, path, format) {
            tracing::warn!(error = %e, "failed to register dataset in project");
        }
    }
}
