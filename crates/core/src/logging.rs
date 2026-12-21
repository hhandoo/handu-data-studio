//! Local structured logging. Logs are written to rotating files in the user's
//! log directory and are never transmitted anywhere.
//!
//! Never log secrets: credential values must be wrapped in
//! [`Redacted`] (or simply not passed to the logger).

use crate::error::{CoreError, CoreResult};
use std::path::Path;
use std::sync::OnceLock;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{EnvFilter, FilterFn};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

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
    crate::paths::create_private_dir(log_dir)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix("log")
        .max_log_files(14)
        .build(log_dir)
        .map_err(|e| CoreError::Logging(e.to_string()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let level = EnvFilter::try_from_env("HDS_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let result = tracing_subscriber::registry()
        .with(layer(writer, level))
        .try_init();
    // Another subscriber may already be installed (e.g. in tests); keep going.
    if result.is_ok() {
        let _ = GUARD.set(guard);
    }
    Ok(())
}

/// Libraries whose detailed records can carry SQL text, server notices
/// (which may quote data), host names or headers. Whatever `HDS_LOG` asks
/// for, only their warnings and errors are written.
const QUIET_TARGETS: &[&str] = &[
    "tokio_postgres",
    "postgres",
    "mysql",
    "mysql_common",
    "rustls",
    "ureq",
    "ureq_proto",
    "hyper",
    "h2",
    "git2",
    "duckdb",
    "rusqlite",
    "zmq",
    "zeromq",
];

fn is_quiet(target: &str) -> bool {
    QUIET_TARGETS.iter().any(|q| {
        target
            .strip_prefix(q)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    })
}

/// The file layer: JSON records at `HDS_LOG` (default `info`), with the
/// libraries in [`QUIET_TARGETS`] held to warnings. Records from the `log`
/// crate are filtered by their own target as well.
fn layer<S, W>(writer: W, level: EnvFilter) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    let quiet = FilterFn::new(|m: &tracing::Metadata<'_>| {
        !is_quiet(m.target()) || *m.level() <= tracing::Level::WARN
    });
    tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .json()
        .with_filter(level)
        .with_filter(quiet)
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

    #[derive(Clone, Default)]
    struct Buffer(std::sync::Arc<parking_lot::Mutex<Vec<u8>>>);

    impl std::io::Write for Buffer {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'w> MakeWriter<'w> for Buffer {
        type Writer = Buffer;
        fn make_writer(&'w self) -> Buffer {
            self.clone()
        }
    }

    #[test]
    fn database_libraries_write_warnings_only_even_when_asked_for_more() {
        let _ = tracing_log::LogTracer::init();
        let buf = Buffer::default();
        let subscriber =
            tracing_subscriber::registry().with(layer(buf.clone(), EnvFilter::new("trace")));
        tracing::subscriber::with_default(subscriber, || {
            // What tokio-postgres writes through the `log` crate.
            log::debug!(target: "tokio_postgres::query", "executing statement: SELECT secret_sql");
            log::info!(target: "tokio_postgres::connection", "NOTICE: row 42 has value hunter2");
            log::warn!(target: "tokio_postgres::connection", "connection ended badly");
            tracing::debug!(target: "mysql_common::proto", "query text SELECT other_secret");
            tracing::debug!(target: "hds_connectors", "our own detail");
            tracing::info!(target: "tokio_postgresql_lookalike", "not a quiet target");
        });
        let out = String::from_utf8(buf.0.lock().clone()).expect("utf8");
        assert!(!out.contains("secret_sql"), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        assert!(!out.contains("other_secret"), "{out}");
        assert!(out.contains("connection ended badly"), "{out}");
        assert!(out.contains("our own detail"), "{out}");
        assert!(out.contains("not a quiet target"), "{out}");
    }

    #[test]
    fn redacted_hides_value() {
        let r = Redacted("hunter2");
        assert_eq!(format!("{r:?} {r}"), "<redacted> <redacted>");
    }
}
