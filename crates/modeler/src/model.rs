//! The model document stored in a project's `models/<id>.hdm.json`.
//!
//! Relationships point from the **parent** (the "one" side, whose key is
//! referenced) to the **child** (the side that holds the foreign key). For
//! one-to-many the child is the "many" side. Many-to-many relationships have
//! no column pairs: they are logical and must be resolved into a bridge table
//! ([`crate::resolve_many_to_many`]) before DDL can be generated.

use serde::{Deserialize, Serialize};

/// Version of the on-disk format written by this build. Readers accept this
/// version and older ones; newer files are refused rather than mangled.
pub const MODEL_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataModel {
    pub format_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: ModelKind,
    /// Target SQL dialect for DDL and type checks.
    #[serde(default)]
    pub dialect: Dialect,
    #[serde(default)]
    pub entities: Vec<Entity>,
    #[serde(default)]
    pub relationships: Vec<Relationship>,
}

impl DataModel {
    pub fn new(id: impl Into<String>, name: impl Into<String>, dialect: Dialect) -> Self {
        Self {
            format_version: MODEL_FORMAT_VERSION,
            id: id.into(),
            name: name.into(),
            description: String::new(),
            kind: ModelKind::Physical,
            dialect,
            entities: Vec::new(),
            relationships: Vec::new(),
        }
    }

    pub fn entity(&self, id: &str) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id == id)
    }

    pub fn entity_by_name(&self, schema: Option<&str>, name: &str) -> Option<&Entity> {
        let matches = |e: &&Entity| e.name.eq_ignore_ascii_case(name);
        match schema {
            Some(s) => self
                .entities
                .iter()
                .filter(matches)
                .find(|e| {
                    e.schema
                        .as_deref()
                        .is_some_and(|es| es.eq_ignore_ascii_case(s))
                })
                .or_else(|| self.entities.iter().find(matches)),
            None => self.entities.iter().find(matches),
        }
    }

    /// A fresh id that no entity, column or relationship uses yet.
    pub fn fresh_id(&self, prefix: &str) -> String {
        let mut n = self.entities.len() + self.relationships.len() + 1;
        loop {
            let id = format!("{prefix}{n}");
            let taken = self
                .entities
                .iter()
                .any(|e| e.id == id || e.columns.iter().any(|c| c.id == id))
                || self.relationships.iter().any(|r| r.id == id);
            if !taken {
                return id;
            }
            n += 1;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    /// Business entities; many-to-many relationships allowed, no DDL.
    Logical,
    /// Tables for one dialect; DDL can be generated.
    #[default]
    Physical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    #[default]
    Sqlite,
    Postgres,
    Mysql,
    Duckdb,
}

impl Dialect {
    pub fn from_token(token: &str) -> Option<Dialect> {
        match token {
            "sqlite" => Some(Dialect::Sqlite),
            "postgres" | "postgresql" => Some(Dialect::Postgres),
            "mysql" | "mariadb" => Some(Dialect::Mysql),
            "duckdb" => Some(Dialect::Duckdb),
            _ => None,
        }
    }

    pub fn token(self) -> &'static str {
        match self {
            Dialect::Sqlite => "sqlite",
            Dialect::Postgres => "postgres",
            Dialect::Mysql => "mysql",
            Dialect::Duckdb => "duckdb",
        }
    }

    pub fn from_driver(driver: hds_connectors::Driver) -> Dialect {
        use hds_connectors::Driver;
        match driver {
            Driver::Sqlite => Dialect::Sqlite,
            Driver::Postgres => Dialect::Postgres,
            Driver::MySql | Driver::MariaDb => Dialect::Mysql,
            Driver::DuckDb => Dialect::Duckdb,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityRole {
    #[default]
    Table,
    Fact,
    Dimension,
    Bridge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub schema: Option<String>,
    #[serde(default)]
    pub role: EntityRole,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub position: Point,
}

impl Entity {
    pub fn column(&self, id: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.id == id)
    }

    pub fn column_by_name(&self, name: &str) -> Option<&Column> {
        self.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn primary_key(&self) -> Vec<&Column> {
        self.columns.iter().filter(|c| c.primary_key).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub id: String,
    pub name: String,
    /// A portable type (`integer`, `varchar(50)`, `decimal(10,2)`, …, see
    /// [`crate::types`]) or a dialect-specific one, passed through.
    pub data_type: String,
    #[serde(default = "yes")]
    pub nullable: bool,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub unique: bool,
    /// SQL default expression, written as it should appear after `DEFAULT`.
    #[serde(default)]
    pub default_value: Option<String>,
    /// Calculated column: a generated-column expression.
    #[serde(default)]
    pub expression: Option<String>,
    #[serde(default)]
    pub description: String,
}

fn yes() -> bool {
    true
}

impl Column {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        data_type: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            primary_key: false,
            unique: false,
            default_value: None,
            expression: None,
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cardinality {
    OneToOne,
    OneToMany,
    ManyToMany,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefAction {
    #[default]
    NoAction,
    Restrict,
    Cascade,
    SetNull,
}

impl RefAction {
    pub fn sql(self) -> Option<&'static str> {
        match self {
            RefAction::NoAction => None,
            RefAction::Restrict => Some("RESTRICT"),
            RefAction::Cascade => Some("CASCADE"),
            RefAction::SetNull => Some("SET NULL"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnPair {
    /// Column of the parent entity (part of its key).
    pub parent: String,
    /// Column of the child entity (the foreign key).
    pub child: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub parent: String,
    pub child: String,
    pub cardinality: Cardinality,
    #[serde(default)]
    pub columns: Vec<ColumnPair>,
    #[serde(default)]
    pub on_delete: RefAction,
}
