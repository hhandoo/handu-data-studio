//! flutter_rust_bridge boundary.
//!
//! Everything in [`api`] is exposed to Dart. The API layer is intentionally
//! thin: it converts between plain data-transfer types (defined here, so the
//! engine crates never depend on FRB) and calls into the engine crates.
//! Business logic lives in the engine crates, not here and not in Flutter.

pub mod api;
mod audit_log;
mod build_info;
mod frb_generated;
pub mod state;
