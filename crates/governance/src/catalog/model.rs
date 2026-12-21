//! What the catalogue lists: assets, their columns, and how they are named.

use serde::{Deserialize, Serialize};

/// The kinds of asset the catalogue knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    WarehouseTable,
    WarehouseView,
    /// A warehouse view over local files.
    WarehouseExternal,
    /// A table in a database reached through a saved connection.
    DbTable,
    DbView,
    /// A file kept in the project's dataset list.
    File,
    Pipeline,
    Notebook,
    Recipe,
    /// A table designed in a data model (not necessarily created anywhere).
    ModelTable,
}

pub const ALL_KINDS: [AssetKind; 10] = [
    AssetKind::WarehouseTable,
    AssetKind::WarehouseView,
    AssetKind::WarehouseExternal,
    AssetKind::DbTable,
    AssetKind::DbView,
    AssetKind::File,
    AssetKind::Pipeline,
    AssetKind::Notebook,
    AssetKind::Recipe,
    AssetKind::ModelTable,
];

impl AssetKind {
    pub fn token(self) -> &'static str {
        match self {
            AssetKind::WarehouseTable => "warehouse_table",
            AssetKind::WarehouseView => "warehouse_view",
            AssetKind::WarehouseExternal => "warehouse_external",
            AssetKind::DbTable => "db_table",
            AssetKind::DbView => "db_view",
            AssetKind::File => "file",
            AssetKind::Pipeline => "pipeline",
            AssetKind::Notebook => "notebook",
            AssetKind::Recipe => "recipe",
            AssetKind::ModelTable => "model_table",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        ALL_KINDS.into_iter().find(|k| k.token() == token)
    }

    /// Kinds whose columns are known, so their schema can drift.
    pub fn has_columns(self) -> bool {
        matches!(
            self,
            AssetKind::WarehouseTable
                | AssetKind::WarehouseView
                | AssetKind::WarehouseExternal
                | AssetKind::DbTable
                | AssetKind::DbView
                | AssetKind::ModelTable
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub data_type: String,
    /// `None` when the source does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    /// A description the source itself holds (a data model's column
    /// description). The catalogue's own description is an annotation.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl Column {
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            nullable: None,
            description: String::new(),
        }
    }
}

/// One asset as a source reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// Stable, portable identity; see [`keys`].
    pub key: String,
    pub kind: AssetKind,
    pub name: String,
    /// What was read to find it: `project`, `warehouse:<name>` or
    /// `connection:<name>/<database>`. A scan of a source marks the source's
    /// assets it no longer finds as missing.
    pub source: String,
    /// Where it is, for people: `warehouse sales · main`, a file path…
    pub location: String,
    /// A short note: a file's format, a pipeline's activity count…
    pub detail: String,
    /// A description the source itself holds (a model table's description).
    pub description: String,
    pub columns: Vec<Column>,
    pub row_estimate: Option<i64>,
}

/// Asset keys: `<scheme>:<segment>/<segment>…`.
///
/// Keys name things the way they are named wherever the project goes:
/// warehouses and connections by name, project files by their path in the
/// project. A connection renamed on one computer therefore shows its tables
/// as new there; the annotations stay with the old key until moved.
///
/// Segments are escaped (`%` → `%25`, `/` → `%2F`), except the single path
/// segment of files and notebooks, whose slashes are kept so the key reads
/// like the path.
pub mod keys {
    fn esc(s: &str) -> String {
        s.replace('%', "%25").replace('/', "%2F")
    }

    pub fn warehouse(warehouse: &str, schema: &str, object: &str) -> String {
        format!(
            "warehouse:{}/{}/{}",
            esc(warehouse),
            esc(schema),
            esc(object)
        )
    }

    /// `schema` is empty for engines without schemas.
    pub fn connection(connection: &str, database: &str, schema: &str, object: &str) -> String {
        format!(
            "connection:{}/{}/{}/{}",
            esc(connection),
            esc(database),
            esc(schema),
            esc(object)
        )
    }

    pub fn file(path: &str) -> String {
        format!("file:{}", path.replace('\\', "/"))
    }

    pub fn pipeline(id: &str) -> String {
        format!("pipeline:{}", esc(id))
    }

    pub fn notebook(path: &str) -> String {
        format!("notebook:{}", path.replace('\\', "/"))
    }

    pub fn recipe(id: &str) -> String {
        format!("recipe:{}", esc(id))
    }

    pub fn model_table(model_id: &str, table: &str) -> String {
        format!("model:{}/{}", esc(model_id), esc(table))
    }

    /// A table that lives only in one pipeline run's own DuckDB session
    /// (lineage only; never catalogued).
    pub fn run_table(pipeline_id: &str, table: &str) -> String {
        format!("run:{}/{}", esc(pipeline_id), esc(table))
    }

    /// The scheme and unescaped segments of a key made here.
    pub fn split(key: &str) -> Option<(&str, Vec<String>)> {
        let (scheme, rest) = key.split_once(':')?;
        let parts = match scheme {
            "file" | "notebook" => vec![rest.to_string()],
            _ => rest
                .split('/')
                .map(|s| s.replace("%2F", "/").replace("%25", "%"))
                .collect(),
        };
        Some((scheme, parts))
    }

    pub fn warehouse_source(warehouse: &str) -> String {
        format!("warehouse:{warehouse}")
    }

    pub fn connection_source(connection: &str, database: &str) -> String {
        format!("connection:{}/{}", esc(connection), esc(database))
    }

    pub const PROJECT_SOURCE: &str = "project";

    /// Checks a key that came from outside (the UI, a catalogue file).
    pub fn check(key: &str) -> Result<(), String> {
        let Some((scheme, rest)) = key.split_once(':') else {
            return Err(format!("{key:?} is not a catalogue key"));
        };
        let known = matches!(
            scheme,
            "warehouse" | "connection" | "file" | "pipeline" | "notebook" | "recipe" | "model"
        );
        if !known || rest.is_empty() {
            return Err(format!("{key:?} is not a catalogue key"));
        }
        if key.len() > 1024 || key.chars().any(char::is_control) {
            return Err(
                "catalogue keys are at most 1024 characters, without control characters".into(),
            );
        }
        Ok(())
    }
}
