//! Local structured logging. Logs are written to rotating files in the user's
//! log directory and are never transmitted anywhere.
//!
//! Never log secrets: credential values must be wrapped in
//! [`Redacted`] (or simply not passed to the logger).

use crate::error::{CoreError, CoreResult};
use std::path::Path;
use std::sync::OnceLock;
use tracing_appender::non_blocking::WorkerGuard;

static GUARD: OnceLock<WorkerGuard> = OnceLock::new();

/// Initialise file logging once per process. Later calls are no-ops.
pub fn init_file_logging(log_dir: &Path) -> CoreResult<()> {
    init_named_file_logging(log_dir, "handu-data-studio")
}

/// [`init_file_logging`] into files named `<prefix>.<date>.log` (the
/// background runtime keeps its own files beside the app's).
pub fn init_named_file_logging(log_dir: &Path, prefix: &str) -> CoreResult<()> {
    if GUARD.get().is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(log_dir).map_err(|e| CoreError::io(log_dir, e))?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix("log")
        .max_log_files(14)
        .build(log_dir)
        .map_err(|e| CoreError::Logging(e.to_string()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = tracing_subscriber::EnvFilter::try_from_env("HDS_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let result = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .json()
        .try_init();
    // Another subscriber may already be installed (e.g. in tests); keep going.
    if result.is_ok() {
        let _ = GUARD.set(guard);
    }
    Ok(())
}

/// Wrapper whose `Debug`/`Display` never reveal the inner value.
pub struct Redacted<T>(pub T);

impl<T> std::fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl<T> std::fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_hides_value() {
        let r = Redacted("hunter2");
        assert_eq!(format!("{r:?} {r}"), "<redacted> <redacted>");
    }
}
