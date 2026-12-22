//! Product identity. These constants are the single source of truth used by the
//! Rust engine; the Flutter side reads them through the bridge.

pub const APP_NAME: &str = "handuFORGE";
/// Application id: the Linux GTK application id and Wayland app_id (and so
/// the desktop entry's name), the macOS and iOS bundle id, the Android
/// application id and the credential vault's service name. It changed from
/// `com.handu.datastudio` with ADR-0057; saved credentials are read from the
/// old name too ([`LEGACY_APP_ID`]).
pub const APP_ID: &str = "com.handu.handuforge";
/// The application id before the rename to handuFORGE (ADR-0055, ADR-0057).
pub const LEGACY_APP_ID: &str = "com.handu.datastudio";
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
