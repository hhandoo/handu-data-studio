use thiserror::Error;

#[derive(Debug, Error)]
pub enum FileEngineError {
    #[error("file not found: {0}")]
    NotFound(String),

    #[error("{kind} files cannot be opened as a table")]
    NotTabular { kind: String },

    #[error("{0}")]
    Unsupported(String),

    #[error("{0}")]
    Query(String),

    #[error("the query was cancelled")]
    Cancelled,

    #[error("unknown column {0:?}")]
    UnknownColumn(String),

    #[error("could not read workbook: {0}")]
    Spreadsheet(String),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

pub type FileEngineResult<T> = Result<T, FileEngineError>;

impl FileEngineError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        FileEngineError::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}

impl From<duckdb::Error> for FileEngineError {
    fn from(e: duckdb::Error) -> Self {
        let msg = e.to_string();
        if msg.contains("INTERRUPT") || msg.to_ascii_lowercase().contains("interrupted") {
            FileEngineError::Cancelled
        } else {
            FileEngineError::Query(msg)
        }
    }
}
