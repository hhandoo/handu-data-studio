use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("{path} is not a handu Data Studio project (missing project.json)")]
    NotAProject { path: String },

    #[error("a file or folder already exists at {path}; choose another location")]
    AlreadyExists { path: String },

    #[error("cannot copy the project into its own folder ({path}); choose another location")]
    DestinationInsideProject { path: String },

    #[error("project manifest at {path} is invalid: {reason}")]
    InvalidManifest { path: String, reason: String },

    #[error(
        "this project uses format version {found}, but this application supports up to \
         {supported}. Upgrade the application to open it."
    )]
    NewerFormat { found: u32, supported: u32 },

    #[error("project name must not be empty")]
    EmptyName,

    #[error("not found: {0}")]
    NotFound(String),

    #[error(transparent)]
    Metadata(#[from] hds_metadata::MetadataError),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("serialisation error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type ProjectResult<T> = Result<T, ProjectError>;

impl ProjectError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        ProjectError::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}
