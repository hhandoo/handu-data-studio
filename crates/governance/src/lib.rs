//! Governance for handu Data Studio (Phase 9).
//!
//! The first part is the data catalogue ([`catalog`], ADR-0029): one
//! searchable list of the warehouse tables, connection tables and project
//! files a project works with, with what people say about them
//! (descriptions, owners, tags, classifications, sensitive-data flags,
//! retention, glossary terms) kept in the project, and schema drift seen
//! between scans.
//!
//! The second is lineage ([`lineage`], ADR-0030): a graph of where data
//! comes from and where it goes, built from what the project already
//! holds (pipeline definitions and runs, recipes, warehouse loads, views
//! and external tables, data models, what notebooks were seen to read and
//! write, and links people declare in the catalogue). Every edge says how
//! it is known: observed, declared or inferred from SQL text. Data quality
//! and the audit log follow in later slices.
//!
//! Nothing here uses the network by itself: connections are read only
//! through a session the person opened, when they ask for a scan.

pub mod catalog;
pub mod error;
pub mod lineage;

pub use error::{GovernanceError, GovernanceResult};
