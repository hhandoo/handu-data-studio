//! Governance for handu Data Studio (Phase 9).
//!
//! The first part is the data catalogue ([`catalog`], ADR-0029): one
//! searchable list of the warehouse tables, connection tables and project
//! files a project works with, with what people say about them
//! (descriptions, owners, tags, classifications, sensitive-data flags,
//! retention, glossary terms) kept in the project, and schema drift seen
//! between scans. Lineage, data quality and the audit log follow in later
//! slices.
//!
//! Nothing here uses the network by itself: connections are read only
//! through a session the person opened, when they ask for a scan.

pub mod catalog;
pub mod error;

pub use error::{GovernanceError, GovernanceResult};
