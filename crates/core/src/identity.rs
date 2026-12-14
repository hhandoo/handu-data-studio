//! Product identity. These constants are the single source of truth used by the
//! Rust engine; the Flutter side reads them through the bridge.

pub const APP_NAME: &str = "handu Data Studio";
pub const APP_ID: &str = "com.handu.datastudio";
pub const COMPANY: &str = "Handu Corporation";
pub const TAGLINE: &str = "Model. Connect. Explore.";

/// Version of the native engine, taken from the workspace version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Operating system identifier used for update artifact selection.
pub fn current_os() -> &'static str {
    std::env::consts::OS
}

/// CPU architecture identifier used for update artifact selection.
pub fn current_arch() -> &'static str {
    std::env::consts::ARCH
}
