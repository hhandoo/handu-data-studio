use crate::scan::Finding;

/// Errors from version control. Messages are written for the person using
/// the app and never contain file contents or credentials.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("this project is not under version control")]
    NotARepository,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Git(String),
    #[error("{0}")]
    Network(String),
    /// The scanner found something that must not be committed or pushed.
    #[error("{}", describe_findings(.0))]
    Findings(Vec<Finding>),
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

fn describe_findings(f: &[Finding]) -> String {
    let blocking = f.iter().filter(|x| x.blocking).count();
    if blocking > 0 {
        format!(
            "{blocking} problem{} must be fixed first (see the scanner results)",
            if blocking == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "{} possible secret{} found; review them and confirm to continue",
            f.len(),
            if f.len() == 1 { "" } else { "s" }
        )
    }
}

impl From<git2::Error> for GitError {
    fn from(e: git2::Error) -> Self {
        GitError::Git(e.message().to_string())
    }
}

impl GitError {
    pub(crate) fn io(path: &std::path::Path, source: std::io::Error) -> Self {
        GitError::Io {
            path: path.display().to_string(),
            source,
        }
    }
}

pub type GitResult<T> = Result<T, GitError>;
