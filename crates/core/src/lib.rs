//! Shared primitives for handuFORGE.
//!
//! This crate has no knowledge of Flutter, databases or file formats. It
//! defines the identity of the application, the location of user data, the
//! network policy that every network-capable subsystem must consult, the
//! local-path rule for paths named by shared content ([`local_path`]), the
//! guarded file access used for project folders ([`fs_guard`]), and the
//! local logging setup.

pub mod error;
pub mod fs_guard;
pub mod identity;
pub mod local_path;
pub mod logging;
pub mod network;
pub mod paths;

pub use error::{CoreError, CoreResult};
pub use identity::{APP_ID, APP_NAME, APP_VERSION, COMPANY, TAGLINE};
pub use network::{NetworkPolicy, NetworkPurpose};
pub use paths::AppPaths;
