//! Data quality (ADR-0031): rules about warehouse and connection tables,
//! checked by reading queries, with results and their history kept on
//! this computer.
//!
//! - [`rules`]: the rules, kept in the project as `catalog/quality.json`
//!   so they travel with it (and through Git);
//! - [`sql`]: the queries each kind of check runs, quoted for each
//!   database;
//! - [`check`]: running checks against a warehouse or an open connection;
//! - [`store`]: results, history, scorecards and approvals of custom SQL,
//!   in the project database.
//!
//! Checks only read. Nothing connects by itself: a connection table is
//! checked only through a session the person opened.

pub mod check;
pub mod rules;
pub mod sql;
pub mod store;

pub use check::{
    Checked, ConnectionSource, MASKED, Outcome, QualitySource, RuleRun, RunReport, Sample, Sources,
    Status, WarehouseSource, check_rules, dialect_of, evaluate, mask_sample, record, run_rules,
};
pub use rules::{Check, ExpectedColumn, KINDS, QualityFiles, Rule, Severity, Threshold, ValueType};
pub use sql::Location;
pub use store::{Scorecard, StoredResult, TrendPoint};
