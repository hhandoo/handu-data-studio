//! Data Modeler engine: the model document, validation, DDL generation per
//! dialect, reverse engineering from a live connection, relationship
//! suggestions, many-to-many bridge resolution, automatic layout and model
//! files. The desktop app edits models; everything that decides whether a
//! model is correct or what SQL it produces lives here.

mod ddl;
mod diff;
mod layout;
mod model;
mod reverse;
mod store;
mod suggest;
pub mod types;
mod validate;

pub use ddl::{fk_cycle, generate as generate_ddl, quote};
pub use diff::{DiffOptions, MigrationPlan, MigrationStep, diff};
pub use layout::{CARD_HEADER, CARD_PADDING, CARD_ROW, CARD_WIDTH, GRID, auto_layout, card_height};
pub use model::*;
pub use reverse::{MAX_TABLES, ReverseResult, build_model, reverse_engineer};
pub use store::{
    EXTENSION, ModelSummary, StoreError, StoreResult, VersionSummary, delete_model, export_model,
    import_model, is_safe_id, list_models, list_versions, load_model, load_version, model_path,
    save_model, save_version,
};
pub use suggest::{BridgeError, Suggestion, resolve_many_to_many, suggest_relationships};
pub use validate::{Issue, Severity, fragment_problem, has_errors, validate};

#[cfg(test)]
pub(crate) mod tests_support {
    use crate::model::*;

    /// customers (1) — (N) orders, SQLite.
    pub fn shop() -> DataModel {
        let mut m = DataModel::new("m1", "Shop", Dialect::Sqlite);
        let mut id = Column::new("c1", "id", "integer");
        id.primary_key = true;
        id.nullable = false;
        m.entities.push(Entity {
            id: "e1".into(),
            name: "customers".into(),
            schema: None,
            role: EntityRole::Dimension,
            description: String::new(),
            columns: vec![id.clone(), Column::new("c2", "name", "varchar(80)")],
            position: Point::default(),
        });
        let mut oid = id.clone();
        oid.id = "c3".into();
        m.entities.push(Entity {
            id: "e2".into(),
            name: "orders".into(),
            schema: None,
            role: EntityRole::Fact,
            description: String::new(),
            columns: vec![
                oid,
                Column::new("c4", "customer_id", "integer"),
                Column::new("c5", "total", "decimal(10,2)"),
            ],
            position: Point::default(),
        });
        m.relationships.push(Relationship {
            id: "r1".into(),
            name: String::new(),
            parent: "e1".into(),
            child: "e2".into(),
            cardinality: Cardinality::OneToMany,
            columns: vec![ColumnPair {
                parent: "c1".into(),
                child: "c4".into(),
            }],
            on_delete: RefAction::NoAction,
        });
        m
    }
}
