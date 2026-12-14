//! Shared primitives for handu Data Studio.
//!
//! This crate has no knowledge of Flutter, databases or file formats. It
//! defines the identity of the application, the location of user data, the
//! network policy that every network-capable subsystem must consult, and the
//! local logging setup.

pub mod error;
pub mod identity;
pub mod logging;
pub mod network;
pub mod paths;

pub use error::{CoreError, CoreResult};
pub use identity::{APP_ID, APP_NAME, APP_VERSION, COMPANY, TAGLINE};
pub use network::{NetworkPolicy, NetworkPurpose};
pub use paths::AppPaths;
