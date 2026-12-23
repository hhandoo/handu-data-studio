//! The background runtime, `hds-runtime` (ADR-0028): schedules and event
//! triggers that run while the app is closed.
//!
//! - [`activities`]: the activity host of one run, shared with the app.
//! - [`quality`]: its data-quality activity, and the warehouses a run
//!   reads.
//! - [`notebook`]: its notebook activity (a trusted notebook in a fresh
//!   kernel).
//! - [`unattended`]: connections a run opens without the app (only those
//!   the user allowed; passwords from the OS vault only).
//! - [`review`]: what a run from the editor carries out only once the
//!   person approved it.
//! - [`ipc`]: the local socket and its JSON-RPC methods.
//! - [`systemd`]: starting the runtime with the OS on Linux.
//! - [`daemon`]: the process itself.

pub mod activities;
pub mod conditions;
pub mod daemon;
pub mod events;
pub mod ipc;
pub mod notebook;
pub mod quality;
pub mod review;
pub mod systemd;
pub mod unattended;

pub use activities::{
    ConnWork, Connections, PINNED_FOLDERS, RunHost, pin_inputs, pin_inputs_at_commit,
    project_pipeline,
};
pub use conditions::SqlConditions;
pub use ipc::{Client, IpcError, RuntimeDir};
pub use notebook::NotebookSetup;
pub use quality::{RunWarehouses, WarehouseHandle, WarehouseWork, Warehouses};
pub use review::{ApprovalStore, ReviewItem, RunApproval};
pub use systemd::{ServiceStatus, StartMode, SystemdUser};
pub use unattended::{
    PREF_UNATTENDED, UnattendedConnections, allowed_connections, set_connection_allowed,
};

/// The runtime binary's file name on this platform.
pub const BINARY_NAME: &str = if cfg!(windows) {
    "hds-runtime.exe"
} else {
    "hds-runtime"
};
