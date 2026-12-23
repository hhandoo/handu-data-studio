//! Version control for projects (IMPLEMENTATION_PLAN.md D12, ADR-0023).
//!
//! libgit2 (vendored, no TLS) does the Git work on this machine; it never
//! runs hooks. Remotes are local folders or `https://` addresses. Every
//! network request goes through [`transport`], which asks the network policy
//! and only works while a sync the person started is in progress. Commits
//! and pushes are checked by the [`scan`] module first.

pub mod device;
mod diff;
mod error;
mod repo;
pub mod scan;
mod shared;
mod transport;

pub use diff::{CellDiff, CellStatus, DiffLine, FileDiff, Hunk, diff_contents, line_hunks};
pub use error::{GitError, GitResult};
pub use repo::{
    BranchInfo, Change, ChangedFile, CommitInfo, ConflictVersions, DEFAULT_GITIGNORE, FileStatus,
    HeadInfo, MergeOutcome, PullOutcome, PushPreview, RemoteInfo, Repository, Resolution,
    StashInfo, is_local_url, is_network_or_device_path,
};
pub use scan::{Finding, scan_file};
pub use transport::{Roots, SyncAccess, url_host};
