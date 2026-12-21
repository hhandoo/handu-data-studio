use hds_file_engine::FileEngineError;

/// Errors from warehouse operations. Messages are written for the person
/// using the app; they never contain row data.
#[derive(Debug, thiserror::Error)]
pub enum WarehouseError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0} was not found")]
    NotFound(String),
    #[error("{0} already exists")]
    Exists(String),
    #[error("{0}")]
    Engine(String),
    #[error("the operation was cancelled")]
    Cancelled,
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

pub type WarehouseResult<T> = Result<T, WarehouseError>;

impl WarehouseError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        WarehouseError::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}

impl From<duckdb::Error> for WarehouseError {
    fn from(e: duckdb::Error) -> Self {
        FileEngineError::from(e).into()
    }
}

impl From<FileEngineError> for WarehouseError {
    fn from(e: FileEngineError) -> Self {
        match e {
            FileEngineError::Cancelled => WarehouseError::Cancelled,
            other => WarehouseError::Engine(other.to_string()),
        }
    }
}
