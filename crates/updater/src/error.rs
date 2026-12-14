use thiserror::Error;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error(
        "the update source is not configured in this build (GitHub owner/repository \
         placeholders were not replaced)"
    )]
    NotConfigured,

    #[error(
        "this build has no update verification key, so downloaded updates cannot be \
         verified and will not be installed"
    )]
    NoVerificationKey,

    #[error(transparent)]
    Network(#[from] hds_core::CoreError),

    #[error("could not reach GitHub: {0}")]
    Http(String),

    #[error("GitHub returned HTTP {status} for {url}")]
    HttpStatus { status: u16, url: String },

    #[error("GitHub rate limit reached; try again after {reset_at}")]
    RateLimited { reset_at: String },

    #[error("release metadata is malformed: {0}")]
    MalformedRelease(String),

    #[error("{0} is not a valid semantic version")]
    InvalidVersion(String),

    #[error("checksum manifest is malformed: {0}")]
    MalformedManifest(String),

    #[error("the checksum manifest signature is invalid; the update was rejected")]
    BadSignature,

    #[error("{0} is not listed in the signed checksum manifest; the update was rejected")]
    NotInManifest(String),

    #[error(
        "checksum mismatch for {file}: expected {expected}, got {actual}; the corrupted \
         download was deleted"
    )]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("download size mismatch for {file}: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        file: String,
        expected: u64,
        actual: u64,
    },

    #[error("{0}")]
    Unsupported(String),

    #[error("installer could not be started: {0}")]
    InstallerLaunch(String),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

pub type UpdaterResult<T> = Result<T, UpdaterError>;

impl UpdaterError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        UpdaterError::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }
}
