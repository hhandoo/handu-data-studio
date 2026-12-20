//! Lineage: where data comes from and where it goes (ADR-0030).
//!
//! The graph is built on request from what the project and this computer
//! already hold; nothing is collected in the background. Every link says
//! how it is known:
//!
//! - **observed:** the app itself did it and recorded it: a warehouse load
//!   read a file or tables, a pipeline run wrote its output file, a
//!   notebook read or wrote through the `hds` module;
//! - **declared:** a definition the app runs says so without parsing SQL
//!   (a recipe's input, a run-recipe activity's output, an external table's
//!   files), or a person declared it in the catalogue;
//! - **inferred:** read from SQL text (a view, a SQL activity, a copy
//!   activity's query, a load's query) or matched by name (a data model
//!   table and a database table).
//!
//! What cannot be known is said, not guessed: a node carries notes when
//! some of its lineage is missing (SQL the parser did not understand, a
//! notebook whose Python is not read and that has not run, a load whose
//! query was not recorded).

pub mod build;
pub mod graph;
pub mod observed;

use serde::{Deserialize, Serialize};

pub use build::{
    ConnInfo, Engine, ExternalDef, LineageInputs, ViewDef, WarehouseFacts, build, file_key,
    warehouse_facts,
};
pub use graph::{FocusedGraph, FocusedNode, around};
pub use observed::{Direction, Observation};

/// How a link is known. Ordered from weakest to strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Inferred,
    Declared,
    Observed,
}

impl Evidence {
    pub fn token(self) -> &'static str {
        match self {
            Evidence::Inferred => "inferred",
            Evidence::Declared => "declared",
            Evidence::Observed => "observed",
        }
    }
}

/// Something data is kept in, or something that moves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub key: String,
    /// An asset kind token (`warehouse_table`, `pipeline`…), or
    /// `run_table` for a table that lives only in a pipeline run.
    pub kind: String,
    pub name: String,
    pub location: String,
    /// Pipelines, recipes and notebooks: they move data.
    pub process: bool,
    /// Listed in this computer's catalogue.
    pub catalogued: bool,
    /// Catalogued, but not found when its source was last read.
    pub missing: bool,
    /// Its columns, where the catalogue knows them.
    pub columns: Vec<String>,
    /// What is missing from its lineage, and why.
    pub notes: Vec<String>,
}

/// `from` flows into `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    /// The strongest evidence among `via`.
    pub evidence: Evidence,
    /// What says so, one entry per source, with its evidence.
    pub via: Vec<(Evidence, String)>,
    /// The last time the app saw it happen.
    pub observed_at: Option<String>,
}

/// Column `from_column` of `from` flows into `to_column` of `to`. `*` on
/// both sides: every column, by the same name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ColumnFlow {
    pub from: String,
    pub from_column: String,
    pub to: String,
    pub to_column: String,
    /// Copied as it is (not computed).
    pub direct: bool,
    pub evidence: Evidence,
    pub via: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineageGraph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub columns: Vec<ColumnFlow>,
    /// What could not be read at all (a warehouse, the run history).
    pub notes: Vec<String>,
}

impl LineageGraph {
    pub fn node(&self, key: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.key == key)
    }
}
