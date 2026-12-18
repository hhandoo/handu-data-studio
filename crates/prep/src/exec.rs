//! Running recipes in a DuckDB session: the columns after every step,
//! bounded previews, row counts and full runs to a file.
//!
//! Every function compiles the recipe with [`crate::compile`] and runs the
//! resulting single query. A preview and a full run of the same step run
//! the same text; the preview only adds `LIMIT`.

use std::path::Path;

use hds_file_engine::analytics::{AnalyticsSession, QueryOutcome};
use hds_file_engine::export::{ExportFormat, ExportOutcome};
use serde::{Deserialize, Serialize};

use crate::compile::{CompileError, Plan, compile, compile_source};
use crate::recipe::{Recipe, StepKind};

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

/// Check every step and report the columns after each, without reading
/// any rows (DuckDB only binds the query). Index 0 is the source.
pub fn analyze(session: &AnalyticsSession, recipe: &Recipe) -> Vec<StepState> {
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
    let mut out = session.run(&p.preview_sql(limit), limit)?;
    // `run` reports whether more rows existed beyond `limit`; with
    // `LIMIT limit + 1` that is exactly "the full result is longer".
    out.result.rows.truncate(limit);
    Ok(out)
}

/// The number of rows at `at`, counting the full result.
pub fn count_rows(session: &AnalyticsSession, recipe: &Recipe, at: At) -> Result<u64, PrepError> {
    let p = plan(recipe, at)?;
    let out = session.run(&p.count_sql(), 1)?;
    out.result
        .rows
        .first()
        .and_then(|r| r.first())
        .and_then(|v| v.as_deref())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| PrepError::Engine("the row count could not be read".into()))
}

/// Run the whole recipe and write every row to `dest`. An existing file is
/// only replaced when `overwrite` is true (see [`ExportOutcome`]).
pub fn run_to_file(
    session: &AnalyticsSession,
    recipe: &Recipe,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
) -> Result<ExportOutcome, PrepError> {
    let p = plan(recipe, At::End)?;
    Ok(session.export(&p.sql(), dest, format, overwrite)?)
}
