//! SQLite metadata storage.
//!
//! Two databases use this crate:
//!
//! * the **application database** (`app.sqlite` in the user data directory):
//!   preferences, recent projects, update state, connection profiles;
//! * the **project database** (`metadata.sqlite` inside each `.hdw` project):
//!   saved queries, query history, datasets, models (see `hds-project`).
//!
//! Both are upgraded with [`migrate::open_and_migrate`], which backs up the
//! existing file, applies pending migrations in one transaction, validates the
//! result and restores the backup when validation fails.

pub mod app_store;
pub mod audit;
pub mod connections;
pub mod error;
pub mod migrate;

pub use app_store::{AppStore, RecentProject};
pub use audit::{AuditEntry, AuditEvent, AuditFilter, AuditOutcome, AuditVerification};
pub use connections::{ConnectionFolder, StoredConnection};
pub use error::{MetadataError, MetadataResult};
pub use migrate::{Migration, MigrationReport, MigrationSet, open_and_migrate, open_current};
