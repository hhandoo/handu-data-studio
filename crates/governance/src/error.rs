use thiserror::Error;

#[derive(Debug, Error)]
pub enum GovernanceError {
    /// The request itself is wrong; the message says how, in words a person
    /// can act on.
    #[error("{0}")]
    Invalid(String),
    /// A glossary term that assets still use.
    #[error("the term \"{term}\" is still used by {} asset(s); remove it from them first", .assets.len())]
    TermInUse { term: String, assets: Vec<String> },
    /// A catalogue file written by a newer app.
    #[error(
        "{file} was written by a newer version of handu Data Studio (format {found}, this app reads up to {supported}); it is left unchanged"
    )]
    NewerFormat {
        file: String,
        found: u32,
        supported: u32,
    },
    #[error("{file} is not a valid catalogue file: {message}")]
    Format { file: String, message: String },
    /// A source (warehouse, connection) could not be read.
    #[error("{source_name}: {message}")]
    Source {
        source_name: String,
        message: String,
    },
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("project database: {0}")]
    Db(#[from] rusqlite::Error),
}

impl GovernanceError {
    pub(crate) fn io(path: &std::path::Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            source,
        }
    }
}

pub type GovernanceResult<T> = Result<T, GovernanceError>;
