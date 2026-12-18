//! Data Preparation API. Recipes cross the boundary as JSON documents (the
//! `hds_prep::Recipe` format): the app edits them, the engine stores them,
//! checks them and runs them.
//!
//! Previews, counts and runs use a SQL session of the caller's choosing
//! (`session`, as for SQL consoles), so `cancel_sql(session)` stops them and
//! `close_sql_session(session)` releases it. They are not recorded in the
//! project's query history: the user did not write that SQL.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use hds_prep::{At, PrepError, Recipe, Source};

use crate::api::explorer::{rowset, ExportFormatDto, ExportResultDto, RowSetDto, SqlResultDto};
use crate::state;

pub struct RecipeSummaryDto {
    pub id: String,
    pub name: String,
    /// The input source's name.
    pub input: String,
    pub steps: u32,
    pub modified: String,
    /// Set when the file could not be read.
    pub error: Option<String>,
}

pub struct PrepColumnDto {
    pub name: String,
    pub data_type: String,
}

/// The state after the source (index 0) or after step `i` (index `i + 1`).
pub struct PrepStepStateDto {
    pub columns: Vec<PrepColumnDto>,
    pub error: Option<String>,
    /// An earlier step failed, so this one was not checked.
    pub blocked: bool,
}

fn parse(json: &str) -> Result<Recipe> {
    serde_json::from_str(json).context("the recipe document is not valid")
}

fn to_json(recipe: &Recipe) -> Result<String> {
    Ok(serde_json::to_string(recipe)?)
}

/// `<project>/recipes`, for the open project.
fn recipes_dir() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep data preparation recipes")?;
    Ok(p.root().join("recipes"))
}

/// `-1` is the source; `0..` are steps.
fn at(step: i32) -> At {
    if step < 0 {
        At::Source
    } else {
        At::Step(step as usize)
    }
}

/// A random id that is short and safe as a file name.
fn new_id(prefix: &str) -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}{}", &hex[..12])
}

/// The file's name without its extension, for labels.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn session(session: i64) -> Result<std::sync::Arc<crate::state::SqlSession>> {
    Ok(state::get()?.sql_sessions.get_or_create(session)?)
}

fn engine_error(e: PrepError) -> anyhow::Error {
    anyhow::anyhow!(e.to_string())
}

// ---- files --------------------------------------------------------------------------------

pub fn list_recipes() -> Result<Vec<RecipeSummaryDto>> {
    Ok(hds_prep::list_recipes(&recipes_dir()?)?
        .into_iter()
        .map(|s| RecipeSummaryDto {
            id: s.id,
            name: s.name,
            input: s.input,
            steps: s.steps as u32,
            modified: s.modified,
            error: s.error,
        })
        .collect())
}

/// A new recipe reading `path`, saved in the project. The file must be one
/// DuckDB reads as a table (CSV, TSV, Parquet, JSON, JSON Lines).
pub fn create_recipe(name: String, path: String) -> Result<String> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "the recipe needs a name");
    let file = PathBuf::from(&path);
    let kind = hds_file_engine::detect(&file)?.kind;
    hds_file_engine::tabular::reader_sql(&file, kind)
        .context("Data Preparation reads CSV, TSV, Parquet, JSON and JSON Lines files")?;
    let recipe = Recipe::new(
        new_id("r"),
        name,
        Source {
            id: "input".into(),
            name: stem(&file),
            path,
            format: String::new(),
        },
    );
    hds_prep::save_recipe(&recipes_dir()?, &recipe)?;
    to_json(&recipe)
}

/// A source entry for `path`, for join and union steps; the caller adds it
/// to the recipe.
pub fn new_recipe_source(path: String) -> Result<String> {
    let file = PathBuf::from(&path);
    let kind = hds_file_engine::detect(&file)?.kind;
    hds_file_engine::tabular::reader_sql(&file, kind)
        .context("Data Preparation reads CSV, TSV, Parquet, JSON and JSON Lines files")?;
    Ok(serde_json::to_string(&Source {
        id: new_id("s"),
        name: stem(&file),
        path,
        format: String::new(),
    })?)
}

pub fn load_recipe(id: String) -> Result<String> {
    let dir = recipes_dir()?;
    to_json(&hds_prep::load_recipe(&hds_prep::recipe_path(&dir, &id)?)?)
}

pub fn save_recipe(recipe_json: String) -> Result<()> {
    hds_prep::save_recipe(&recipes_dir()?, &parse(&recipe_json)?)?;
    Ok(())
}

/// Moves the recipe to the project's history folder; nothing is destroyed.
pub fn delete_recipe(id: String) -> Result<()> {
    hds_prep::delete_recipe(&recipes_dir()?, &id)?;
    Ok(())
}

pub fn import_recipe_file(path: String) -> Result<String> {
    to_json(&hds_prep::import_recipe(
        &recipes_dir()?,
        &PathBuf::from(path),
    )?)
}

/// Write the recipe to a file outside the project. Never replaces a file.
pub fn export_recipe_file(recipe_json: String, path: String) -> Result<()> {
    hds_prep::export_recipe(&parse(&recipe_json)?, &PathBuf::from(path))?;
    Ok(())
}

// ---- running ------------------------------------------------------------------------------

/// Check every step: the columns after each one, and the first failure.
/// Reads no rows.
pub fn prep_analyze(session_id: i64, recipe_json: String) -> Result<Vec<PrepStepStateDto>> {
    let recipe = parse(&recipe_json)?;
    let console = session(session_id)?;
    let states = {
        let analytics = console.analytics.lock();
        hds_prep::analyze(&analytics, &recipe)
    };
    Ok(states
        .into_iter()
        .map(|s| PrepStepStateDto {
            columns: s
                .columns
                .into_iter()
                .map(|c| PrepColumnDto {
                    name: c.name,
                    data_type: c.data_type,
                })
                .collect(),
            error: s.error,
            blocked: s.blocked,
        })
        .collect())
}

/// At most `limit` rows after `step` (-1: the source).
pub fn prep_preview(
    session_id: i64,
    recipe_json: String,
    step: i32,
    limit: u32,
) -> Result<SqlResultDto> {
    let recipe = parse(&recipe_json)?;
    let console = session(session_id)?;
    let result = {
        let analytics = console.analytics.lock();
        hds_prep::preview(
            &analytics,
            &recipe,
            at(step),
            limit.clamp(1, 10_000) as usize,
        )
    };
    match result {
        Ok(out) => Ok(SqlResultDto {
            truncated: out.truncated,
            statements_executed: 1,
            elapsed_ms: out.elapsed_ms as i64,
            result: rowset(out.result),
            cancelled: false,
        }),
        Err(PrepError::Cancelled) => Ok(SqlResultDto {
            result: RowSetDto {
                columns: vec![],
                rows: vec![],
            },
            truncated: false,
            statements_executed: 0,
            elapsed_ms: 0,
            cancelled: true,
        }),
        Err(e) => Err(engine_error(e)),
    }
}

/// The number of rows after `step` (-1: the source), counting all of them.
pub fn prep_count(session_id: i64, recipe_json: String, step: i32) -> Result<i64> {
    let recipe = parse(&recipe_json)?;
    let console = session(session_id)?;
    let n = {
        let analytics = console.analytics.lock();
        hds_prep::count_rows(&analytics, &recipe, at(step))
    };
    n.map(|n| n as i64).map_err(engine_error)
}

/// The query for the recipe up to `step` (-1: the source; `i32::MAX` or
/// any index past the end: the whole recipe), to open in SQL Studio.
pub fn prep_sql(recipe_json: String, step: i32) -> Result<String> {
    let recipe = parse(&recipe_json)?;
    let at = if step >= recipe.steps.len() as i32 {
        At::End
    } else {
        at(step)
    };
    Ok(hds_prep::plan(&recipe, at)?.sql())
}

/// Run the whole recipe and write every row to `dest`. An existing file is
/// replaced only with `overwrite` (after the user confirmed).
pub fn prep_run_to_file(
    session_id: i64,
    recipe_json: String,
    dest: String,
    format: ExportFormatDto,
    overwrite: bool,
) -> Result<ExportResultDto> {
    let recipe = parse(&recipe_json)?;
    let console = session(session_id)?;
    let out = {
        let analytics = console.analytics.lock();
        hds_prep::run_to_file(
            &analytics,
            &recipe,
            &PathBuf::from(dest),
            crate::api::explorer::export_format(format),
            overwrite,
        )
    };
    let out = out.map_err(|e| match e {
        PrepError::Cancelled => anyhow::anyhow!("the run was cancelled"),
        other => engine_error(other),
    })?;
    Ok(crate::api::explorer::export_result(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_addressed_from_minus_one() {
        assert_eq!(at(-1), At::Source);
        assert_eq!(at(0), At::Step(0));
        assert_eq!(at(4), At::Step(4));
    }

    #[test]
    fn sql_for_the_whole_recipe_or_a_step() {
        let dir = tempfile::tempdir().expect("tmp");
        let csv = dir.path().join("t.csv");
        std::fs::write(&csv, "a,b\n1,2\n").expect("write");
        let mut recipe = Recipe::new(
            "r1",
            "T",
            Source {
                id: "input".into(),
                name: "t".into(),
                path: csv.display().to_string(),
                format: String::new(),
            },
        );
        recipe.steps.push(hds_prep::Step {
            id: "s1".into(),
            enabled: true,
            kind: hds_prep::StepKind::Remove {
                columns: vec!["b".into()],
            },
        });
        let json = to_json(&recipe).expect("json");
        let whole = prep_sql(json.clone(), i32::MAX).expect("sql");
        assert!(whole.ends_with("SELECT * FROM \"step_1\""));
        let source = prep_sql(json, -1).expect("sql");
        assert!(source.ends_with("SELECT * FROM \"src_0\""));
    }
}
