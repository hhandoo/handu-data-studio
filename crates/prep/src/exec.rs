//! Running recipes in a DuckDB session: the columns after every step,
//! bounded previews, row counts and full runs to a file.
//!
//! Every function compiles the recipe with [`crate::compile`] and runs the
//! resulting single query. A preview and a full run of the same step run
//! the same text; the preview only adds `LIMIT`.
//!
//! A recipe may come from someone else (a pulled project, a shared folder),
//! and its SQL steps and calculated columns are SQL its author wrote. So
//! the query never runs in the caller's session itself but in that
//! session's confined session ([`AnalyticsSession::confined`]), whose
//! DuckDB can open only the recipe's own file sources: a step that reads
//! any other file is refused by DuckDB. Before DuckDB binds the query the
//! confined session checks it ([`hds_file_engine::sql_guard`]): a network
//! share, device path or URL, a path built when the query runs, `query()`
//! and macros are refused with this app's message, because DuckDB would
//! look such a path up (on Windows an SMB sign-in) before refusing it
//! (HDS-088).
//! Sheets and database tables are loaded into that same confined session.

use std::path::{Path, PathBuf};

use hds_file_engine::analytics::{AnalyticsSession, ConfinedSession, QueryOutcome};
use hds_file_engine::export::{ExportFormat, ExportOptions, ExportOutcome};
use serde::{Deserialize, Serialize};

use crate::compile::{
    CompileError, Plan, compile, compile_source, file_kind, is_spreadsheet, stage_key,
};
use crate::recipe::{Recipe, Source, StepKind, TableSource};
use hds_file_engine::cells::ColumnMeta;
use hds_file_engine::spreadsheet::Workbook;
use hds_file_engine::stage::Stager;

#[derive(Debug, thiserror::Error)]
pub enum PrepError {
    #[error("{0}")]
    Compile(#[from] CompileError),
    #[error("{0}")]
    Engine(String),
    #[error("cancelled")]
    Cancelled,
}

impl From<hds_file_engine::FileEngineError> for PrepError {
    fn from(e: hds_file_engine::FileEngineError) -> Self {
        match e {
            hds_file_engine::FileEngineError::Cancelled => PrepError::Cancelled,
            other => PrepError::Engine(short_error(&other.to_string())),
        }
    }
}

/// DuckDB errors quote the (long, generated) query after `LINE n:`; that is
/// noise next to a step, so only the explanation is kept.
pub fn short_error(message: &str) -> String {
    let cut = message.find("\nLINE ").unwrap_or(message.len());
    message[..cut].trim().to_string()
}

/// Which point of the recipe to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// The input source, before any step.
    Source,
    /// After step `i` (counted from 0).
    Step(usize),
    /// After the last step.
    End,
}

pub fn plan(recipe: &Recipe, at: At) -> Result<Plan, CompileError> {
    match at {
        At::Source => compile_source(recipe),
        At::Step(i) => compile(recipe, Some(i)),
        At::End => compile(recipe, None),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
}

/// The state after the source (index 0) or after a step (index `i + 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepState {
    pub columns: Vec<ColumnInfo>,
    pub error: Option<String>,
    /// An earlier step failed, so this one was not checked.
    pub blocked: bool,
}

/// Columns the step reads from its input, for clear "no such column"
/// messages before DuckDB is asked.
fn input_columns(kind: &StepKind) -> Vec<&str> {
    let names: Vec<&str> = match kind {
        StepKind::Select { columns }
        | StepKind::Remove { columns }
        | StepKind::Distinct { columns }
        | StepKind::FillNull { columns, .. }
        | StepKind::DropNulls { columns }
        | StepKind::Unpivot { columns, .. } => columns.iter().map(String::as_str).collect(),
        StepKind::Rename { renames } => renames.iter().map(|r| r.from.as_str()).collect(),
        StepKind::Cast { column, .. }
        | StepKind::Text { column, .. }
        | StepKind::Date { column, .. }
        | StepKind::ReplaceValues { column, .. } => vec![column.as_str()],
        StepKind::Filter { conditions, .. } => {
            conditions.iter().map(|c| c.column.as_str()).collect()
        }
        StepKind::Sort { keys } => keys.iter().map(|k| k.column.as_str()).collect(),
        StepKind::Conditional { rules, .. } => rules.iter().map(|r| r.column.as_str()).collect(),
        StepKind::GroupBy { keys, aggregations } => keys
            .iter()
            .map(String::as_str)
            .chain(aggregations.iter().map(|a| a.column.as_str()))
            .collect(),
        StepKind::Pivot {
            column,
            value,
            group_by,
            ..
        } => [column.as_str(), value.as_str()]
            .into_iter()
            .chain(group_by.iter().map(String::as_str))
            .collect(),
        StepKind::Join { on, .. } => on.iter().map(|k| k.left.as_str()).collect(),
        StepKind::Window {
            column,
            partition_by,
            order_by,
            ..
        } => std::iter::once(column.as_str())
            .chain(partition_by.iter().map(String::as_str))
            .chain(order_by.iter().map(|k| k.column.as_str()))
            .collect(),
        StepKind::Union { .. } | StepKind::Calculated { .. } | StepKind::Sql { .. } => Vec::new(),
    };
    names.into_iter().filter(|c| !c.is_empty()).collect()
}

fn describe(session: &AnalyticsSession, plan: &Plan) -> Result<Vec<ColumnInfo>, PrepError> {
    let out = session.run(&plan.describe_sql(), 100_000)?;
    let name = out
        .result
        .columns
        .iter()
        .position(|c| c.name == "column_name");
    let ty = out
        .result
        .columns
        .iter()
        .position(|c| c.name == "column_type");
    let (Some(name), Some(ty)) = (name, ty) else {
        return Err(PrepError::Engine(
            "DESCRIBE returned an unexpected shape".into(),
        ));
    };
    Ok(out
        .result
        .rows
        .iter()
        .map(|r| ColumnInfo {
            name: r[name].clone().unwrap_or_default(),
            data_type: r[ty].clone().unwrap_or_default(),
        })
        .collect())
}

// ---- staging sheets and database tables -----------------------------------------------------

/// Reads a database table into a [`Stager`]: the caller (the bridge) goes
/// through the connection's connector.
pub trait TableReader {
    fn read(&mut self, table: &TableSource, into: &mut Stager<'_>) -> Result<(), PrepError>;
}

/// A source loaded by [`stage_sources`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedSource {
    pub name: String,
    pub rows: u64,
    /// Columns kept as text because a value did not convert to their type.
    pub text_columns: Vec<String>,
}

/// The input and the sources that enabled steps use.
fn used_sources(recipe: &Recipe) -> Vec<&Source> {
    let mut out = vec![&recipe.input];
    for step in recipe.steps.iter().filter(|s| s.enabled) {
        let ids: Vec<&str> = match &step.kind {
            StepKind::Union { sources, .. } => sources.iter().map(String::as_str).collect(),
            StepKind::Join { source, .. } => vec![source.as_str()],
            _ => continue,
        };
        for id in ids {
            if let Some(s) = recipe.sources.iter().find(|s| s.id == id)
                && !out.iter().any(|o| o.id == s.id)
            {
                out.push(s);
            }
        }
    }
    out
}

/// The files the recipe names as sources: the only files its query may open.
pub fn recipe_files(recipe: &Recipe) -> Vec<PathBuf> {
    std::iter::once(&recipe.input)
        .chain(&recipe.sources)
        .filter(|s| s.table.is_none() && !s.path.is_empty())
        .map(|s| PathBuf::from(&s.path))
        .collect()
}

/// The confined session of `session` for `recipe` (see the module notes).
fn confined<'a>(
    session: &'a AnalyticsSession,
    recipe: &Recipe,
) -> Result<ConfinedSession<'a>, PrepError> {
    Ok(session.confined(&recipe_files(recipe))?)
}

/// Load the spreadsheet sheets and database tables the recipe uses into
/// `session`, unless they are loaded already. A sheet is loaded again when
/// its file changed. A database table is a copy taken when it is first
/// used; `reload_tables` takes a new one. File sources need nothing.
pub fn stage_sources(
    session: &AnalyticsSession,
    recipe: &Recipe,
    tables: &mut dyn TableReader,
    reload_tables: bool,
) -> Result<Vec<StagedSource>, PrepError> {
    let session = &*confined(session, recipe)?;
    let mut loaded = Vec::new();
    for source in used_sources(recipe) {
        let key = stage_key(recipe, source);
        let named = |e: PrepError| match e {
            PrepError::Engine(m) => PrepError::Engine(format!("{}: {m}", source.name)),
            other => other,
        };
        let outcome = if let Some(table) = &source.table {
            let fingerprint = format!(
                "table\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
                table.connection_id,
                table.database,
                table.schema.as_deref().unwrap_or(""),
                table.name
            );
            if !reload_tables && session.is_staged(&key, &fingerprint)? {
                continue;
            }
            let mut stager = session.stage(&key);
            tables.read(table, &mut stager).map_err(named)?;
            stager.finish(&fingerprint)?
        } else {
            let kind = file_kind(source).map_err(PrepError::Engine)?;
            if !is_spreadsheet(kind) {
                continue;
            }
            let path = Path::new(&source.path);
            hds_file_engine::check_local_path(path)
                .map_err(|e| PrepError::Engine(format!("{}: {e}", source.name)))?;
            let meta = std::fs::metadata(path)
                .map_err(|e| PrepError::Engine(format!("{}: {e}", source.name)))?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let fingerprint = format!(
                "sheet\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{modified}",
                source.path,
                source.sheet,
                meta.len()
            );
            if session.is_staged(&key, &fingerprint)? {
                continue;
            }
            stage_sheet(session, &key, source)
                .map_err(PrepError::from)
                .map_err(named)?
                .finish(&fingerprint)?
        };
        loaded.push(StagedSource {
            name: source.name.clone(),
            rows: outcome.rows,
            text_columns: outcome.text_columns,
        });
    }
    Ok(loaded)
}

/// The sheet's rows in a stager, ready to finish. The first row holds the
/// column names; column types are inferred from the cells.
fn stage_sheet<'a>(
    session: &'a AnalyticsSession,
    key: &str,
    source: &Source,
) -> hds_file_engine::FileEngineResult<Stager<'a>> {
    let mut book = Workbook::open(Path::new(&source.path))?;
    let names = book.sheet_names();
    let sheet = if source.sheet.is_empty() {
        names.first().cloned().ok_or_else(|| {
            hds_file_engine::FileEngineError::Spreadsheet("the workbook has no sheets".into())
        })?
    } else if names.contains(&source.sheet) {
        source.sheet.clone()
    } else {
        return Err(hds_file_engine::FileEngineError::Spreadsheet(format!(
            "the workbook has no sheet {:?}",
            source.sheet
        )));
    };
    // A page holds at most 10,000 rows: read every page, so a large sheet is
    // never cut short without a word (HDS-089).
    let page = book.page(&sheet, 0, u32::MAX, true)?;
    let columns: Vec<ColumnMeta> = page
        .headers
        .iter()
        .zip(
            page.inferred_types
                .iter()
                .map(String::as_str)
                .chain(std::iter::repeat("")),
        )
        .map(|(h, t)| ColumnMeta {
            name: h.clone(),
            data_type: t.to_string(),
        })
        .collect();
    let mut stager = session.stage(key);
    stager.columns(&columns)?;
    for row in &page.rows {
        stager.row(row)?;
    }
    let mut offset = page.rows.len() as u64;
    while offset < page.total_rows {
        let next = book.page(&sheet, offset, u32::MAX, true)?;
        if next.rows.is_empty() {
            break;
        }
        for row in &next.rows {
            stager.row(row)?;
        }
        offset += next.rows.len() as u64;
    }
    Ok(stager)
}

/// The states [`analyze`] would report when the sources could not be
/// loaded: the error on the source, and every step blocked.
pub fn source_failed(recipe: &Recipe, message: String) -> Vec<StepState> {
    let mut out = vec![StepState {
        columns: Vec::new(),
        error: Some(message),
        blocked: false,
    }];
    out.extend(recipe.steps.iter().map(|_| StepState {
        columns: Vec::new(),
        error: None,
        blocked: true,
    }));
    out
}

/// Check every step and report the columns after each, without reading
/// any rows (DuckDB only binds the query). Index 0 is the source.
pub fn analyze(session: &AnalyticsSession, recipe: &Recipe) -> Vec<StepState> {
    let session = match confined(session, recipe) {
        Ok(s) => s,
        Err(e) => return source_failed(recipe, e.to_string()),
    };
    let session = &*session;
    let mut out = Vec::with_capacity(recipe.steps.len() + 1);
    let source = plan(recipe, At::Source)
        .map_err(PrepError::from)
        .and_then(|p| describe(session, &p));
    let mut failed = source.is_err();
    let mut current = match source {
        Ok(cols) => {
            out.push(StepState {
                columns: cols.clone(),
                error: None,
                blocked: false,
            });
            cols
        }
        Err(e) => {
            out.push(StepState {
                columns: Vec::new(),
                error: Some(e.to_string()),
                blocked: false,
            });
            Vec::new()
        }
    };
    for (i, step) in recipe.steps.iter().enumerate() {
        if failed {
            out.push(StepState {
                columns: Vec::new(),
                error: None,
                blocked: true,
            });
            continue;
        }
        if !step.enabled {
            out.push(StepState {
                columns: current.clone(),
                error: None,
                blocked: false,
            });
            continue;
        }
        let missing = input_columns(&step.kind)
            .into_iter()
            .find(|c| !current.iter().any(|k| k.name.eq_ignore_ascii_case(c)));
        let result = match missing {
            Some(c) => Err(PrepError::Engine(format!(
                "there is no column {c:?} at this point (an earlier step may have renamed or removed it)"
            ))),
            None => plan(recipe, At::Step(i))
                .map_err(PrepError::from)
                .and_then(|p| describe(session, &p)),
        };
        match result {
            Ok(cols) => {
                current = cols.clone();
                out.push(StepState {
                    columns: cols,
                    error: None,
                    blocked: false,
                });
            }
            Err(e) => {
                failed = true;
                out.push(StepState {
                    columns: Vec::new(),
                    error: Some(e.to_string()),
                    blocked: false,
                });
            }
        }
    }
    out
}

/// At most `limit` rows at `at`; `truncated` says whether there were more.
pub fn preview(
    session: &AnalyticsSession,
    recipe: &Recipe,
    at: At,
    limit: usize,
) -> Result<QueryOutcome, PrepError> {
    let limit = limit.max(1);
    let p = plan(recipe, at)?;
    let session = confined(session, recipe)?;
    let mut out = session.run(&p.preview_sql(limit), limit)?;
    // `run` reports whether more rows existed beyond `limit`; with
    // `LIMIT limit + 1` that is exactly "the full result is longer".
    out.result.rows.truncate(limit);
    Ok(out)
}

/// The number of rows at `at`, counting the full result.
pub fn count_rows(session: &AnalyticsSession, recipe: &Recipe, at: At) -> Result<u64, PrepError> {
    let p = plan(recipe, at)?;
    let out = confined(session, recipe)?.run(&p.count_sql(), 1)?;
    out.result
        .rows
        .first()
        .and_then(|r| r.first())
        .and_then(|v| v.as_deref())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| PrepError::Engine("the row count could not be read".into()))
}

/// Run the whole recipe and write every row to `dest`. An existing file is
/// only replaced when `overwrite` is true (see [`ExportOutcome`]). Formulas
/// in CSV text cells are neutralised (see [`run_to_file_with`]).
pub fn run_to_file(
    session: &AnalyticsSession,
    recipe: &Recipe,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
) -> Result<ExportOutcome, PrepError> {
    run_to_file_with(
        session,
        recipe,
        dest,
        format,
        overwrite,
        ExportOptions::default(),
    )
}

/// [`run_to_file`] with explicit [`ExportOptions`].
pub fn run_to_file_with(
    session: &AnalyticsSession,
    recipe: &Recipe,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
    options: ExportOptions,
) -> Result<ExportOutcome, PrepError> {
    let p = plan(recipe, At::End)?;
    Ok(confined(session, recipe)?.export_with(&p.sql(), dest, format, overwrite, options)?)
}
