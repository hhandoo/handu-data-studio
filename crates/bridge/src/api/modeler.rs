//! Data Modeler API. Models cross the boundary as JSON documents (the
//! `hds_modeler::DataModel` format): the app edits them, the engine checks,
//! stores and turns them into SQL.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use hds_modeler::{DataModel, Dialect};

use crate::api::connections::with_conn;
use crate::state;

pub struct ModelSummaryDto {
    pub id: String,
    pub name: String,
    pub entities: u32,
    pub relationships: u32,
    pub modified: String,
    /// Set when the file could not be read.
    pub error: Option<String>,
}

pub struct ModelVersionDto {
    pub path: String,
    pub label: String,
    pub saved_at: String,
}

pub struct ModelIssueDto {
    /// `error` or `warning`.
    pub severity: String,
    pub code: String,
    pub message: String,
    pub entity_id: Option<String>,
    pub column_id: Option<String>,
    pub relationship_id: Option<String>,
}

pub struct DdlResultDto {
    /// The script, or `None` when errors block generation.
    pub ddl: Option<String>,
    pub issues: Vec<ModelIssueDto>,
}

pub struct RelationshipSuggestionDto {
    pub parent_id: String,
    pub child_id: String,
    pub parent_column_id: String,
    pub child_column_id: String,
    /// `one_to_one` or `one_to_many`.
    pub cardinality: String,
    pub reason: String,
}

pub struct ReverseResultDto {
    pub model_json: String,
    /// Tables left out because the import limit was reached.
    pub truncated: u32,
    /// Foreign keys whose referenced table was not part of the import.
    pub unresolved_foreign_keys: Vec<String>,
}

pub struct MigrationStepDto {
    pub sql: String,
    pub summary: String,
    /// Dropping a table or column, or narrowing a type, can lose data.
    pub destructive: bool,
}

pub struct MigrationPlanDto {
    /// Statements to run, in order. Empty when the database already matches
    /// or when `issues` block the comparison.
    pub steps: Vec<MigrationStepDto>,
    /// Differences that are not turned into SQL, with the reason.
    pub manual: Vec<String>,
    /// The steps as one script, destructive ones marked with comments.
    pub script: String,
    /// Validation errors of the model that block the comparison.
    pub issues: Vec<ModelIssueDto>,
}

fn parse(json: &str) -> Result<DataModel> {
    serde_json::from_str(json).context("the model document is not valid")
}

fn to_json(model: &DataModel) -> Result<String> {
    Ok(serde_json::to_string(model)?)
}

/// `<project>/models`, for the open project.
fn models_dir() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep data models")?;
    Ok(p.root().join("models"))
}

fn issue(i: hds_modeler::Issue) -> ModelIssueDto {
    ModelIssueDto {
        severity: match i.severity {
            hds_modeler::Severity::Error => "error".into(),
            hds_modeler::Severity::Warning => "warning".into(),
        },
        code: i.code,
        message: i.message,
        entity_id: i.entity,
        column_id: i.column,
        relationship_id: i.relationship,
    }
}

/// A new model id: random, short and safe as a file name.
fn new_model_id() -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("m{}", &hex[..12])
}

// ---- files --------------------------------------------------------------------------------

pub fn list_models() -> Result<Vec<ModelSummaryDto>> {
    let dir = models_dir()?;
    Ok(hds_modeler::list_models(&dir)?
        .into_iter()
        .map(|s| ModelSummaryDto {
            id: s.id,
            name: s.name,
            entities: s.entities as u32,
            relationships: s.relationships as u32,
            modified: s.modified,
            error: s.error,
        })
        .collect())
}

/// A new, empty physical model saved in the project.
pub fn create_model(name: String, dialect: String) -> Result<String> {
    let dialect = Dialect::from_token(&dialect).context("unknown SQL dialect")?;
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "the model needs a name");
    let model = DataModel::new(new_model_id(), name, dialect);
    hds_modeler::save_model(&models_dir()?, &model)?;
    to_json(&model)
}

pub fn load_model(id: String) -> Result<String> {
    let dir = models_dir()?;
    to_json(&hds_modeler::load_model(&hds_modeler::model_path(
        &dir, &id,
    )?)?)
}

pub fn save_model(model_json: String) -> Result<()> {
    let model = parse(&model_json)?;
    hds_modeler::save_model(&models_dir()?, &model)?;
    Ok(())
}

/// Moves the model into its history (recoverable), see `hds_modeler::delete_model`.
pub fn delete_model(id: String) -> Result<()> {
    hds_modeler::delete_model(&models_dir()?, &id)?;
    Ok(())
}

pub fn save_model_version(model_json: String, label: String) -> Result<()> {
    let model = parse(&model_json)?;
    hds_modeler::save_version(&models_dir()?, &model, &label)?;
    Ok(())
}

pub fn list_model_versions(id: String) -> Result<Vec<ModelVersionDto>> {
    Ok(hds_modeler::list_versions(&models_dir()?, &id)?
        .into_iter()
        .map(|v| ModelVersionDto {
            path: v.path,
            label: v.label,
            saved_at: v.saved_at,
        })
        .collect())
}

pub fn load_model_version(path: String) -> Result<String> {
    to_json(&hds_modeler::load_version(
        &models_dir()?,
        Path::new(&path),
    )?)
}

pub fn import_model_file(path: String) -> Result<String> {
    to_json(&hds_modeler::import_model(
        &models_dir()?,
        Path::new(&path),
    )?)
}

/// Write the model to `path`; refuses to replace an existing file.
pub fn export_model_file(model_json: String, path: String) -> Result<()> {
    hds_modeler::export_model(&parse(&model_json)?, Path::new(&path))?;
    Ok(())
}

// ---- analysis -----------------------------------------------------------------------------

pub fn validate_model(model_json: String) -> Result<Vec<ModelIssueDto>> {
    Ok(hds_modeler::validate(&parse(&model_json)?)
        .into_iter()
        .map(issue)
        .collect())
}

pub fn generate_model_ddl(model_json: String) -> Result<DdlResultDto> {
    let model = parse(&model_json)?;
    let warnings: Vec<ModelIssueDto> = hds_modeler::validate(&model)
        .into_iter()
        .filter(|i| i.severity == hds_modeler::Severity::Warning)
        .map(issue)
        .collect();
    Ok(match hds_modeler::generate_ddl(&model) {
        Ok(ddl) => DdlResultDto {
            ddl: Some(ddl),
            issues: warnings,
        },
        Err(errors) => DdlResultDto {
            ddl: None,
            issues: errors.into_iter().map(issue).collect(),
        },
    })
}

pub fn suggest_model_relationships(model_json: String) -> Result<Vec<RelationshipSuggestionDto>> {
    Ok(hds_modeler::suggest_relationships(&parse(&model_json)?)
        .into_iter()
        .map(|s| RelationshipSuggestionDto {
            parent_id: s.parent,
            child_id: s.child,
            parent_column_id: s.parent_column,
            child_column_id: s.child_column,
            cardinality: match s.cardinality {
                hds_modeler::Cardinality::OneToOne => "one_to_one".into(),
                _ => "one_to_many".into(),
            },
            reason: s.reason,
        })
        .collect())
}

pub fn auto_layout_model(model_json: String) -> Result<String> {
    let mut model = parse(&model_json)?;
    hds_modeler::auto_layout(&mut model);
    to_json(&model)
}

pub fn resolve_model_many_to_many(model_json: String, relationship_id: String) -> Result<String> {
    let mut model = parse(&model_json)?;
    hds_modeler::resolve_many_to_many(&mut model, &relationship_id)?;
    to_json(&model)
}

/// Import tables, keys and foreign keys of an open connection into a new
/// model (saved in the project).
pub fn reverse_engineer_model(
    connection_id: String,
    database: String,
    schema: Option<String>,
    name: String,
) -> Result<ReverseResultDto> {
    let dir = models_dir()?;
    let id = new_model_id();
    let name = if name.trim().is_empty() {
        database.clone()
    } else {
        name.trim().to_string()
    };
    let result = with_conn(&connection_id, |c, _| {
        hds_modeler::reverse_engineer(c, &database, schema.as_deref(), None, &id, &name)
    })?;
    hds_modeler::save_model(&dir, &result.model)?;
    Ok(ReverseResultDto {
        model_json: to_json(&result.model)?,
        truncated: result.truncated as u32,
        unresolved_foreign_keys: result.unresolved_foreign_keys,
    })
}

/// Compare the model with the tables of an open connection and return the
/// statements that would make the database match it. Nothing is run here:
/// the app shows the plan and runs it only after the user confirms.
pub fn diff_model_with_connection(
    model_json: String,
    connection_id: String,
    database: String,
    schema: Option<String>,
    drop_missing_tables: bool,
) -> Result<MigrationPlanDto> {
    let model = parse(&model_json)?;
    let live = with_conn(&connection_id, |c, _| {
        let dialect = Dialect::from_driver(c.driver());
        if dialect != model.dialect {
            return Ok(Err(anyhow::anyhow!(
                "this model is for {} but the connection is {}; change the model's dialect first",
                model.dialect.token(),
                dialect.token()
            )));
        }
        hds_modeler::reverse_engineer(c, &database, schema.as_deref(), None, "live", "live").map(Ok)
    })??;
    plan_dto(&model, &live, drop_missing_tables)
}

fn plan_dto(
    model: &DataModel,
    live: &hds_modeler::ReverseResult,
    drop_missing_tables: bool,
) -> Result<MigrationPlanDto> {
    let opts = hds_modeler::DiffOptions {
        // Without the whole catalogue, a table missing from the import is not
        // proof that the model dropped it.
        drop_missing_tables: drop_missing_tables && live.truncated == 0,
    };
    match hds_modeler::diff(model, &live.model, opts) {
        Ok(mut plan) => {
            if drop_missing_tables && live.truncated > 0 {
                plan.manual.push(format!(
                    "{} tables were not read (import limit), so no table is dropped",
                    live.truncated
                ));
            }
            Ok(MigrationPlanDto {
                script: plan.script(),
                steps: plan
                    .steps
                    .into_iter()
                    .map(|s| MigrationStepDto {
                        sql: s.sql,
                        summary: s.summary,
                        destructive: s.destructive,
                    })
                    .collect(),
                manual: plan.manual,
                issues: Vec::new(),
            })
        }
        Err(issues) => Ok(MigrationPlanDto {
            steps: Vec::new(),
            manual: Vec::new(),
            script: String::new(),
            issues: issues.into_iter().map(issue).collect(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_safe_file_names() {
        for _ in 0..5 {
            let id = new_model_id();
            assert!(hds_modeler::is_safe_id(&id), "{id}");
            assert_eq!(id.len(), 13);
        }
    }

    #[test]
    fn ddl_reports_errors_instead_of_failing() {
        let mut m = DataModel::new("m1", "x", Dialect::Postgres);
        m.entities.push(hds_modeler::Entity {
            id: "e1".into(),
            name: "t".into(),
            schema: None,
            role: hds_modeler::EntityRole::Table,
            description: String::new(),
            columns: vec![hds_modeler::Column::new("c1", "a", "int; drop")],
            position: Default::default(),
        });
        let out = generate_model_ddl(to_json(&m).expect("json")).expect("result");
        assert!(out.ddl.is_none());
        assert!(out.issues.iter().any(|i| i.code == "invalid_type"));
        m.entities[0].columns[0].data_type = "integer".into();
        let out = generate_model_ddl(to_json(&m).expect("json")).expect("result");
        assert!(out.ddl.is_some_and(|d| d.contains("CREATE TABLE \"t\"")));
        assert_eq!(
            out.issues[0].code, "no_primary_key",
            "warnings are passed along"
        );
    }

    #[test]
    fn plans_report_blocking_issues_and_never_drop_on_a_partial_import() {
        let mut m = DataModel::new("m1", "x", Dialect::Sqlite);
        m.entities.push(hds_modeler::Entity {
            id: "e1".into(),
            name: "t".into(),
            schema: None,
            role: hds_modeler::EntityRole::Table,
            description: String::new(),
            columns: vec![hds_modeler::Column {
                primary_key: true,
                nullable: false,
                ..hds_modeler::Column::new("c1", "id", "integer")
            }],
            position: Default::default(),
        });
        let mut extra = m.clone();
        extra.entities[0].name = "old".into();
        let live = hds_modeler::ReverseResult {
            model: extra,
            truncated: 3,
            unresolved_foreign_keys: Vec::new(),
        };
        let plan = plan_dto(&m, &live, true).expect("plan");
        assert!(plan.steps.iter().all(|s| !s.sql.starts_with("DROP TABLE")));
        assert!(
            plan.manual.iter().any(|x| x.contains("import limit")),
            "{:?}",
            plan.manual
        );
        assert!(
            plan.script.contains("CREATE TABLE \"t\""),
            "{}",
            plan.script
        );

        m.entities[0].columns[0].data_type = "int; drop".into();
        let plan = plan_dto(&m, &live, false).expect("plan");
        assert!(plan.steps.is_empty());
        assert!(plan.issues.iter().any(|i| i.code == "invalid_type"));
    }
}
