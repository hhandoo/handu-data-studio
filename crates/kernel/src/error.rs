use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NoPython(String),
    /// A Python command failed; the message holds the end of its error output.
    #[error("{0}")]
    Python(String),
    #[error("the kernel did not start: {0}")]
    Start(String),
    #[error("the kernel stopped unexpectedly ({0}); restart it to continue")]
    Died(String),
    #[error("the kernel is not running; start or restart it")]
    NotRunning,
    #[error("timed out {0}")]
    Timeout(String),
    #[error("kernel protocol error: {0}")]
    Protocol(String),
    #[error("not a valid notebook: {0}")]
    Notebook(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0} already exists")]
    Exists(String),
    #[error("{0} was not found")]
    NotFound(String),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl KernelError {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}

impl From<zeromq::ZmqError> for KernelError {
    fn from(e: zeromq::ZmqError) -> Self {
        Self::Protocol(e.to_string())
    }
}

pub type KernelResult<T> = Result<T, KernelError>;
