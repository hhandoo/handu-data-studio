//! The data catalogue (ADR-0029).
//!
//! - [`model`]: assets and their keys.
//! - [`harvest`]: reading assets from warehouses, connections and the
//!   project's files.
//! - [`inventory`]: what this computer found, with schema drift, in the
//!   project database.
//! - [`annotations`]: descriptions, owners, tags, classifications,
//!   sensitive-data flags, retention and the glossary, in the project's
//!   `catalog/` folder.
//! - [`search`]: searching all of it.
//! - [`suggest`]: sensitive-data hints from column names.
//! - [`drift`]: comparing columns.

pub mod annotations;
pub mod drift;
pub mod harvest;
pub mod inventory;
pub mod model;
pub mod search;
pub mod suggest;

pub use annotations::{
    ALL_SENSITIVITIES, Annotation, CatalogFiles, Classification, ColumnAnnotation, Retention,
    Sensitivity, Term, term_id,
};
pub use drift::ColumnChange;
pub use harvest::Harvest;
pub use inventory::{DriftEvent, Entry, Inventory, ScanRecord, ScanReport, SourceScan};
pub use model::{ALL_KINDS, Asset, AssetKind, Column, keys};
pub use search::{Facets, Filter, Hit, SearchResult, facets, name_from_key, search};
pub use suggest::Suggestion;
