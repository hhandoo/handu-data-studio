//! Local file and dataset engine.
//!
//! * [`format`] detects what a file is (magic bytes first, extension second)
//!   and which viewer suits it. Not every file is forced into a table.
//! * [`tabular`] opens CSV, TSV, Parquet, JSON and JSON Lines through DuckDB,
//!   which scans files lazily: pages, counts, sorts, filters and profiles are
//!   computed by DuckDB without loading the whole file into memory.
//! * [`analytics`] runs ad-hoc SQL over local files (`read_parquet(...)`,
//!   `read_csv_auto(...)`) with row caps and cancellation.
//! * [`database`] browses SQLite and DuckDB database files read-only.
//! * [`confined`] opens DuckDB sessions that can open only the files they
//!   were given, for SQL that comes from someone else (stored views of a
//!   DuckDB file, recipe steps).
//! * [`sql_guard`] checks, before DuckDB binds it, that such SQL names no
//!   network share, device or URL (DuckDB looks a path up before its
//!   allowlist refuses it).
//! * [`export`] writes results to CSV, Parquet or JSON Lines without ever
//!   replacing an existing file unless the caller confirmed it.
//! * [`spreadsheet`] reads XLSX / XLS / ODS workbooks with calamine.
//! * [`sql_refs`] reads what SQL text reads and writes (for lineage), without
//!   running it.
//! * [`text`] pages through text and log files by byte offset.
//!
//! DuckDB is configured so that it never installs or loads extensions at
//! runtime: Parquet and JSON support are compiled in, and
//! `autoinstall_known_extensions` / `autoload_known_extensions` are off.

pub mod analytics;
pub mod cells;
pub mod confined;
pub mod database;
pub mod error;
pub mod export;
pub mod format;
pub mod spreadsheet;
pub mod sql_guard;
pub mod sql_refs;
pub mod sql_text;
pub mod stage;
pub mod tabular;
pub mod text;

pub use error::{FileEngineError, FileEngineResult};
pub use format::{FileKind, ViewerKind, check_local_path, detect};
