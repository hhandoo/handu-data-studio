//! The portable `.hdw` project format.
//!
//! ```text
//! sales-platform.hdw/
//!   project.json        manifest (format version, id, name, timestamps)
//!   metadata.sqlite     project metadata (datasets, queries, history, ...)
//!   models/ diagrams/ queries/ documentation/ history/ assets/
//! ```
//!
//! A project contains no credentials. Connection definitions reference
//! credentials by an opaque key resolved through the OS vault on each machine.

mod error;
mod manifest;
mod project;
mod queries;

pub use error::{ProjectError, ProjectResult};
pub use manifest::{FORMAT_VERSION, ProjectManifest};
pub use project::{IntegrityIssue, IntegrityReport, PROJECT_EXTENSION, Project};
pub use queries::{Dataset, QueryHistoryEntry, SavedQuery};
