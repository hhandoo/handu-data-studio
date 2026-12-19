//! Data Preparation API. Recipes cross the boundary as JSON documents (the
//! `hds_prep::Recipe` format): the app edits them, the engine stores them,
//! checks them and runs them.
//!
//! Previews, counts and runs use a SQL session of the caller's choosing
//! (`session`, as for SQL consoles), so `cancel_sql(session)` stops them and
//! `close_sql_session(session)` releases it. They are not recorded in the
//! project's query history: the user did not write that SQL.
//!
//! Spreadsheet sheets and database tables are loaded into that session
//! before a recipe runs ([`hds_prep::stage_sources`]); a table is read
//! through its connection, which must be open.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use hds_connectors::{select_all_sql, ObjectPath, RowSink};
use hds_file_engine::cells::ColumnMeta;
use hds_file_engine::stage::Stager;
use hds_prep::{At, PrepError, Recipe, Source, TableReader, TableSource};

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

/// A source the recipe loads into its session before running.
pub struct StagedSourceDto {
    pub name: String,
    pub rows: i64,
    /// Columns kept as text because a value did not convert to their type.
    pub text_columns: Vec<String>,
}

/// Reads table sources through the open connections.
struct ConnectionTables;

struct StagerSink<'s, 'a>(&'s mut Stager<'a>);

impl RowSink for StagerSink<'_, '_> {
    fn columns(&mut self, columns: &[ColumnMeta]) -> hds_connectors::ConnectorResult<()> {
        Ok(self.0.columns(columns)?)
    }
    fn row(&mut self, row: &[Option<String>]) -> hds_connectors::ConnectorResult<()> {
        Ok(self.0.row(row)?)
    }
}

impl TableReader for ConnectionTables {
    fn read(&mut self, table: &TableSource, into: &mut Stager<'_>) -> Result<(), PrepError> {
        let object = ObjectPath {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        };
        crate::api::connections::with_conn(&table.connection_id, |c, _| {
            let sql = select_all_sql(c.driver(), &object);
            c.stream_query(Some(&table.database), &sql, &mut StagerSink(into))
        })
        .map(|_| ())
        .map_err(
            |e| match e.downcast_ref::<hds_connectors::ConnectorError>() {
                Some(hds_connectors::ConnectorError::Cancelled) => PrepError::Cancelled,
                _ => PrepError::Engine(format!("{e:#}")),
            },
        )
    }
}

/// Load the recipe's sheets and tables into the session if needed.
fn stage(
    analytics: &hds_file_engine::analytics::AnalyticsSession,
    recipe: &Recipe,
    reload_tables: bool,
) -> Result<Vec<hds_prep::StagedSource>, PrepError> {
    hds_prep::stage_sources(analytics, recipe, &mut ConnectionTables, reload_tables)
}

/// Load a recipe's sheets and tables before a pipeline runs it.
pub(crate) fn stage_for_run(
    analytics: &hds_file_engine::analytics::AnalyticsSession,
    recipe: &Recipe,
) -> Result<(), PrepError> {
    stage(analytics, recipe, false).map(|_| ())
}

/// A source for `path`: a file DuckDB reads as a table, or a sheet of a
/// spreadsheet (`sheet`, or the first one).
fn file_source(path: String, sheet: Option<String>) -> Result<Source> {
    let file = PathBuf::from(&path);
    let kind = hds_file_engine::detect(&file)?.kind;
    if hds_prep::compile::is_spreadsheet(kind) {
        let names = hds_file_engine::spreadsheet::Workbook::open(&file)?.sheet_names();
        let sheet = match sheet.filter(|s| !s.is_empty()) {
            Some(s) => {
                anyhow::ensure!(names.contains(&s), "the workbook has no sheet {s:?}");
                s
            }
            None => names
                .first()
                .cloned()
                .context("the workbook has no sheets")?,
        };
        return Ok(Source {
            id: String::new(),
            name: if names.len() > 1 {
                format!("{} · {sheet}", stem(&file))
            } else {
                stem(&file)
            },
            path,
            sheet,
            ..Default::default()
        });
    }
    hds_file_engine::tabular::reader_sql(&file, kind).context(
        "Data Preparation reads CSV, TSV, Parquet, JSON, JSON Lines and spreadsheet (Excel, OpenDocument) files",
    )?;
    Ok(Source {
        id: String::new(),
        name: stem(&file),
        path,
        ..Default::default()
    })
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

/// A new recipe reading `source_json` (from [`new_recipe_source`] or
/// [`new_recipe_table_source`]), saved in the project.
pub fn create_recipe(name: String, source_json: String) -> Result<String> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "the recipe needs a name");
    let mut source: Source =
        serde_json::from_str(&source_json).context("the source is not valid")?;
    source.id = "input".into();
    let recipe = Recipe::new(new_id("r"), name, source);
    hds_prep::save_recipe(&recipes_dir()?, &recipe)?;
    to_json(&recipe)
}

/// The sheets of a spreadsheet file, in workbook order; empty for other
/// files.
pub fn recipe_source_sheets(path: String) -> Result<Vec<String>> {
    let file = PathBuf::from(&path);
    let kind = hds_file_engine::detect(&file)?.kind;
    if !hds_prep::compile::is_spreadsheet(kind) {
        return Ok(Vec::new());
    }
    Ok(hds_file_engine::spreadsheet::Workbook::open(&file)?.sheet_names())
}

/// A source entry for a file (`sheet` picks a spreadsheet's sheet; the
/// first when empty). The caller adds it to a recipe or creates one with it.
pub fn new_recipe_source(path: String, sheet: Option<String>) -> Result<String> {
    let mut source = file_source(path, sheet)?;
    source.id = new_id("s");
    Ok(serde_json::to_string(&source)?)
}

/// A source entry for a table or view of a connection profile. Its rows are
/// read when the recipe first runs, while the connection is open.
pub fn new_recipe_table_source(
    connection_id: String,
    database: String,
    schema: Option<String>,
    table: String,
) -> Result<String> {
    anyhow::ensure!(!table.trim().is_empty(), "choose a table");
    Ok(serde_json::to_string(&Source {
        id: new_id("s"),
        name: table.clone(),
        table: Some(TableSource {
            connection_id,
            database,
            schema: schema.filter(|s| !s.is_empty()),
            name: table,
        }),
        ..Default::default()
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
        match stage(&analytics, &recipe, false) {
            Ok(_) => hds_prep::analyze(&analytics, &recipe),
            Err(e) => hds_prep::source_failed(&recipe, e.to_string()),
        }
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
        stage(&analytics, &recipe, false).and_then(|_| {
            hds_prep::preview(
                &analytics,
                &recipe,
                at(step),
                limit.clamp(1, 10_000) as usize,
            )
        })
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
        stage(&analytics, &recipe, false)
            .and_then(|_| hds_prep::count_rows(&analytics, &recipe, at(step)))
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
    let sql = hds_prep::plan(&recipe, at)?.sql();
    // Sheets and tables are copies in the recipe's session: say so, since
    // the query names them by their copy.
    let mut notes = String::new();
    for source in std::iter::once(&recipe.input).chain(&recipe.sources) {
        let staged = source.table.is_some()
            || hds_prep::compile::file_kind(source).is_ok_and(hds_prep::compile::is_spreadsheet);
        let table =
            hds_file_engine::stage::table_name(&hds_prep::compile::stage_key(&recipe, source));
        if staged && sql.contains(&table) {
            notes.push_str(&format!(
                "-- {table} is Data Preparation's copy of {}; it exists only while the recipe is open.\n",
                source.name.replace('\n', " ")
            ));
        }
    }
    Ok(format!("{notes}{sql}"))
}

/// Load the recipe's database tables again (and any sheet whose file
/// changed), so the next preview or run sees their current rows.
pub fn prep_reload_sources(session_id: i64, recipe_json: String) -> Result<Vec<StagedSourceDto>> {
    let recipe = parse(&recipe_json)?;
    let console = session(session_id)?;
    let loaded = {
        let analytics = console.analytics.lock();
        stage(&analytics, &recipe, true)
    };
    Ok(loaded
        .map_err(engine_error)?
        .into_iter()
        .map(|s| StagedSourceDto {
            name: s.name,
            rows: s.rows as i64,
            text_columns: s.text_columns,
        })
        .collect())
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
        stage(&analytics, &recipe, false).and_then(|_| {
            hds_prep::run_to_file(
                &analytics,
                &recipe,
                &PathBuf::from(dest),
                crate::api::explorer::export_format(format),
                overwrite,
            )
        })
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
    fn table_and_file_sources_and_the_notes_on_copies() {
        let dir = tempfile::tempdir().expect("tmp");
        let csv = dir.path().join("t.csv");
        std::fs::write(&csv, "a,b\n1,2\n").expect("write");
        let path = csv.display().to_string();
        assert!(recipe_source_sheets(path.clone())
            .expect("sheets")
            .is_empty());
        let file: Source =
            serde_json::from_str(&new_recipe_source(path, None).expect("file")).expect("json");
        assert_eq!(file.name, "t");
        assert!(file.sheet.is_empty() && file.table.is_none());
        let other = dir.path().join("notes.txt");
        std::fs::write(&other, "hello").expect("write");
        assert!(new_recipe_source(other.display().to_string(), None).is_err());

        let json = new_recipe_table_source(
            "c1".into(),
            "app".into(),
            Some(String::new()),
            "accounts".into(),
        )
        .expect("table");
        let table: Source = serde_json::from_str(&json).expect("json");
        assert_eq!(table.name, "accounts");
        let t = table.table.clone().expect("table source");
        assert_eq!(
            (t.connection_id.as_str(), t.database.as_str(), t.schema),
            ("c1", "app", None)
        );
        assert!(new_recipe_table_source("c1".into(), "app".into(), None, " ".into()).is_err());

        let mut recipe = Recipe::new("r1", "T", file);
        recipe.sources.push(table);
        recipe.steps.push(hds_prep::Step {
            id: "s1".into(),
            enabled: true,
            kind: hds_prep::StepKind::Union {
                sources: vec![recipe.sources[0].id.clone()],
                distinct: false,
            },
        });
        let sql = prep_sql(to_json(&recipe).expect("json"), i32::MAX).expect("sql");
        assert!(sql.starts_with("-- hds_stage_r1_s"), "{sql}");
        assert!(sql.contains("copy of accounts"), "{sql}");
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
                ..Default::default()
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
