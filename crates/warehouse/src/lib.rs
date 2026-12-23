//! Local DuckDB warehouses (ADR-0024).
//!
//! A warehouse is a folder holding one DuckDB database file
//! (`warehouse.duckdb`), its backups (`backups/`), and nothing else. Inside
//! the database:
//!
//! * user schemas hold **managed tables** and **views**;
//! * **external tables** are views over local Parquet, CSV or JSON files
//!   (globs allowed), recorded in the internal `_hds.external` table so the
//!   explorer can show where they point. Dropping one never touches the
//!   files;
//! * `_hds.loads` keeps the history of every load and SCD2 run.
//!
//! Every connection gets [`hds_file_engine::analytics::safe_settings`], so
//! SQL can never install or load an extension (no runtime downloads), and
//! every identifier and literal the crate generates is quoted with
//! [`hds_file_engine::sql_text`]. Loads run in one transaction: a failed load
//! leaves the table exactly as it was.

pub mod backup;
pub mod error;
pub mod load;
pub mod store;
pub mod warehouse;

pub use backup::{BackupInfo, StorageUsage, TableUsage};
pub use error::{WarehouseError, WarehouseResult};
pub use load::{
    FileFormat, LoadInput, LoadMode, LoadRecord, LoadReport, LoadRequest, LoadSource, Scd2Report,
    Scd2Request,
};
pub use store::{WarehouseInfo, WarehouseStore};
pub use warehouse::{
    ColumnInfo, ExportSource, ExternalRequest, Interrupter, ObjectKind, Warehouse, WarehouseObject,
};
