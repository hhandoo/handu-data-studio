use thiserror::Error;

#[derive(Debug, Error)]
pub enum MetadataError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error(
        "the {set} database at {path} has schema version {found}, but this version of the \
         application only understands up to {supported}. Upgrade the application to open it; \
         the file was not modified."
    )]
    NewerSchema {
        set: String,
        path: String,
        found: u32,
        supported: u32,
    },

    #[error(
        "the {set} database at {path} has schema version {found}, older than this version of \
         the application uses ({supported}); open it in the application once to upgrade it. \
         The file was not modified."
    )]
    OlderSchema {
        set: String,
        path: String,
        found: u32,
        supported: u32,
    },

    #[error(
        "migrating the {set} database from version {from} to {to} failed: {reason}. \
         Your data was not changed{backup_note}."
    )]
    MigrationFailed {
        set: String,
        from: u32,
        to: u32,
        reason: String,
        backup_note: String,
    },

    #[error("integrity check failed for {path}: {details}")]
    Integrity { path: String, details: String },

    #[error("{0}")]
    Invalid(String),

    #[error("{0} was not found")]
    NotFound(String),

    #[error("serialisation error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type MetadataResult<T> = Result<T, MetadataError>;

impl MetadataError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        MetadataError::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}
