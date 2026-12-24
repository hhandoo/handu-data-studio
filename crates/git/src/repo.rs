//! A project folder under version control.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone, Utc};
use git2::{
    BranchType, DiffOptions, IndexAddOption, MergeAnalysis, ObjectType, Oid, Repository as Git2,
    RepositoryInitOptions, RepositoryState, Signature, Sort, StatusOptions, build::CheckoutBuilder,
};
use serde::{Deserialize, Serialize};

use crate::diff::{FileDiff, diff_contents};
use crate::error::{GitError, GitResult};
use crate::scan::{Finding, scan_file};
use crate::shared::{check_git_dir, check_gitmodules_text, check_nested_repo, link_error};
use crate::transport::{SyncAccess, with_sync};

/// What a new repository ignores. Written only when the project has no
/// `.gitignore` yet; the person can change it afterwards.
pub const DEFAULT_GITIGNORE: &str = "\
# handuFORGE: kept out of version control by default.
# Project-local history, backups and caches.
history/
.history/
backups/
*.tmp
# The project database holds query history and dataset bookmarks for this
# machine. Models, recipes, pipelines and notebooks are plain files.
metadata.sqlite
metadata.sqlite-wal
metadata.sqlite-shm
# Secrets never belong in a repository.
.env
.env.*
!.env.example
*.key
*.p12
*.pfx
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
    TypeChanged,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatus {
    pub path: String,
    /// Staged change (index against HEAD).
    pub staged: Option<Change>,
    /// Unstaged change (working folder against the index).
    pub unstaged: Option<Change>,
    pub conflicted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadInfo {
    /// The current branch, or `None` when HEAD is detached.
    pub branch: Option<String>,
    /// The commit HEAD points to; `None` before the first commit.
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// `clean`, `merge`, `revert`, `cherry-pick`, `rebase` or `other`.
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub id: String,
    pub short_id: String,
    pub summary: String,
    pub message: String,
    pub author: String,
    pub email: String,
    pub time: DateTime<Utc>,
    pub parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    pub commit: String,
    pub summary: String,
    pub time: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeOutcome {
    UpToDate,
    FastForward {
        commit: String,
    },
    Merged {
        commit: String,
    },
    /// The merge stopped with conflicts; resolve them, then commit.
    Conflicts {
        paths: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictVersions {
    pub path: String,
    pub ancestor: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    /// One of the sides is not text.
    pub binary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// Keep the current branch's version.
    Ours,
    /// Take the merged branch's version.
    Theirs,
    /// Keep the file as edited in the working folder.
    Working,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashInfo {
    pub index: usize,
    pub message: String,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfo {
    pub name: String,
    pub url: String,
    /// The URL is a local path or `file://`: syncing it uses no network.
    pub local: bool,
}

/// What a push would send, for the person to review first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushPreview {
    pub remote: String,
    pub url: String,
    pub branch: String,
    /// The branch does not exist on the remote (as of the last fetch).
    pub new_branch: bool,
    pub commits: Vec<CommitInfo>,
    pub files: Vec<ChangedFile>,
    pub findings: Vec<Finding>,
    /// Commits on the remote branch that this branch does not have (as of
    /// the last fetch): the push would be refused; pull first.
    pub behind: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullOutcome {
    pub fetched: bool,
    pub merge: MergeOutcome,
}

fn time_of(t: git2::Time) -> DateTime<Utc> {
    Utc.timestamp_opt(t.seconds(), 0)
        .single()
        .unwrap_or_else(Utc::now)
}

fn info(c: &git2::Commit<'_>) -> CommitInfo {
    let id = c.id().to_string();
    CommitInfo {
        short_id: id.chars().take(8).collect(),
        id,
        summary: c.summary().unwrap_or_default().to_string(),
        message: c.message().unwrap_or_default().to_string(),
        author: c.author().name().unwrap_or_default().to_string(),
        email: c.author().email().unwrap_or_default().to_string(),
        time: time_of(c.time()),
        parents: c.parent_ids().map(|p| p.to_string()).collect(),
    }
}

fn change_of(d: git2::Delta) -> Change {
    match d {
        git2::Delta::Added | git2::Delta::Copied => Change::Added,
        git2::Delta::Deleted => Change::Deleted,
        git2::Delta::Renamed => Change::Renamed,
        git2::Delta::Typechange => Change::TypeChanged,
        git2::Delta::Untracked => Change::Untracked,
        _ => Change::Modified,
    }
}

/// Whether a remote URL is on this machine: `file:///…` or an absolute
/// path. A network share or Windows device path (see
/// [`is_network_or_device_path`]) is not local: reaching it is network access
/// that the network policy does not see, so it is refused (see
/// [`check_remote_url`]).
pub fn is_local_url(url: &str) -> bool {
    let url = url.trim();
    if is_network_or_device_path(url) {
        return false;
    }
    url.starts_with("file:///") || Path::new(url).is_absolute()
}

/// Whether `path` (a path or a `file:` URL) names a Windows network share or
/// device, in any of the forms Windows accepts: `\\host\share`,
/// `//host/share`, mixed separators, `\\?\UNC\…`, `\\?\…`, `\\.\…`,
/// `\??\…`, and `file://host/…`, `file:////host/…`. Opening one on Windows
/// can send the person's sign-in hash to that host. Checked as text, so it
/// behaves the same on every platform.
pub fn is_network_or_device_path(path: &str) -> bool {
    let p = path.trim();
    let b = p.as_bytes();
    let sep = |c: u8| c == b'/' || c == b'\\';
    if b.len() >= 2 && sep(b[0]) && sep(b[1]) {
        return true;
    }
    if b.len() >= 4 && sep(b[0]) && &b[1..3] == b"??" && sep(b[3]) {
        return true;
    }
    if let Some(scheme) = p.get(..7)
        && scheme.eq_ignore_ascii_case("file://")
    {
        let rest = &p[7..];
        // `file://host/…` names a host; `file:///…` is a path, which may
        // itself be a share (`file:////host/…`).
        return !rest.starts_with('/') || is_network_or_device_path(rest);
    }
    false
}

fn check_remote_url(url: &str) -> GitResult<()> {
    let u = url.trim();
    if is_network_or_device_path(u) {
        return Err(GitError::Invalid(
            "network shares are not supported as remotes; use an https:// address or a folder on \
             this computer"
                .into(),
        ));
    }
    if u.get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        let authority = u[8..].split(['/', '?', '#']).next().unwrap_or_default();
        if let Some((userinfo, _)) = authority.rsplit_once('@')
            && userinfo.contains(':')
        {
            return Err(GitError::Invalid(
                "do not put a password in the address; add a token instead".into(),
            ));
        }
        if crate::url_host(u).is_none() {
            return Err(GitError::Invalid("the address has no host".into()));
        }
        return Ok(());
    }
    if is_local_url(u) {
        return Ok(());
    }
    if u.starts_with("http://") {
        return Err(GitError::Invalid(
            "plain HTTP remotes are not allowed; use an https:// address".into(),
        ));
    }
    Err(GitError::Invalid(
        "use an https:// address or a folder on this computer (SSH remotes are not supported yet)"
            .into(),
    ))
}

/// A remote's address as text; one that is not UTF-8 is refused.
fn utf8_url(remote: &str, bytes: &[u8]) -> GitResult<String> {
    std::str::from_utf8(bytes).map(str::to_string).map_err(|_| {
        GitError::Invalid(format!(
            "the address of remote \"{remote}\" is not valid UTF-8; it is not used"
        ))
    })
}

/// Put `bytes` at `full` without following a symbolic link there: they are
/// written to a new file next to it, which then replaces whatever is at
/// `full` (a link is replaced, not followed). `here` is what is at `full`
/// now; a regular file's permissions are kept.
fn replace_file(full: &Path, here: Option<&std::fs::Metadata>, bytes: &[u8]) -> GitResult<()> {
    use std::io::Write;
    let (Some(dir), Some(name)) = (full.parent(), full.file_name()) else {
        return Err(GitError::Invalid(format!(
            "{} is not a file",
            full.display()
        )));
    };
    let mut n = 0u32;
    let (tmp, mut file) = loop {
        let tmp = dir.join(format!(
            ".{}.hds-resolve-{}-{n}.tmp",
            name.to_string_lossy(),
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(GitError::io(&tmp, e)),
        }
    };
    let written = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Some(m) = here.filter(|m| m.is_file()) {
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        std::fs::rename(&tmp, full)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(GitError::io(full, e));
    }
    Ok(())
}

pub struct Repository {
    git: Git2,
    root: PathBuf,
}

impl std::fmt::Debug for Repository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repository")
            .field("root", &self.root)
            .finish()
    }
}

impl Repository {
    /// Open the repository whose working folder is exactly `root`. A
    /// repository in a parent folder is not used.
    pub fn open(root: &Path) -> GitResult<Self> {
        // `.git` must be a folder in `root`: a `.git` file can point to a
        // repository anywhere. Its contents may come from someone else (a
        // shared folder): links inside it, and configuration that names
        // files elsewhere, are refused before libgit2 reads any of it.
        if !root.join(".git").is_dir() {
            return Err(GitError::NotARepository);
        }
        check_git_dir(root)?;
        // Open exactly `root/.git`. `Git2::open(root)` would try `root`
        // itself as the Git folder when `root/.git` is not a repository, and
        // read `HEAD`, `config` and `logs` from the project folder, where
        // none of the checks above apply.
        let dot_git = root.join(".git");
        let git = Git2::open_ext(
            &dot_git,
            git2::RepositoryOpenFlags::NO_SEARCH | git2::RepositoryOpenFlags::NO_DOTGIT,
            std::iter::empty::<&std::ffi::OsStr>(),
        )
        .map_err(|e| {
            if e.code() == git2::ErrorCode::NotFound {
                GitError::NotARepository
            } else {
                e.into()
            }
        })?;
        let canonical = |p: &Path| std::fs::canonicalize(p).ok();
        if canonical(git.path()).is_none() || canonical(git.path()) != canonical(&dot_git) {
            return Err(GitError::NotARepository);
        }
        if git.is_bare() {
            return Err(GitError::Invalid(
                "a bare repository has no working folder".into(),
            ));
        }
        // `core.worktree` in a shared repository's configuration could make
        // checkouts and merges write outside the project.
        let same = |a: &Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(root).ok();
        if !git.workdir().is_some_and(same) {
            return Err(GitError::Invalid(
                "this repository's working folder is not the project folder (core.worktree); \
                 it is not opened"
                    .into(),
            ));
        }
        let repo = Self {
            git,
            root: root.to_path_buf(),
        };
        repo.check_submodules()?;
        Ok(repo)
    }

    /// libgit2 opens the repository of every submodule (a gitlink in the
    /// index or in HEAD) for status, diffs and checkouts, and reads
    /// `.gitmodules` as configuration. Both come from the shared folder too,
    /// so they get the checks of the project's own `.git` first.
    fn check_submodules(&self) -> GitResult<()> {
        let mut links = BTreeSet::new();
        let index = self.git.index()?;
        for e in index.iter() {
            if e.mode == 0o160000 {
                links.insert(PathBuf::from(String::from_utf8_lossy(&e.path).into_owned()));
            }
        }
        if let Some(e) = index.get_path(Path::new(".gitmodules"), 0) {
            check_gitmodules_text(self.git.find_blob(e.id)?.content())?;
        }
        if let Some(tree) = self.head_tree() {
            if let Some(e) = tree.get_name(".gitmodules")
                && let Ok(blob) = self.git.find_blob(e.id())
            {
                check_gitmodules_text(blob.content())?;
            }
            tree.walk(git2::TreeWalkMode::PreOrder, |dir, e| {
                if e.filemode() == 0o160000 {
                    links.insert(PathBuf::from(format!(
                        "{dir}{}",
                        String::from_utf8_lossy(e.name_bytes())
                    )));
                }
                git2::TreeWalkResult::Ok
            })?;
        }
        for rel in &links {
            check_nested_repo(&self.root, rel)?;
        }
        Ok(())
    }

    pub fn is_repository(root: &Path) -> bool {
        root.join(".git").exists()
    }

    /// Start version control in `root` on `branch`, with a default
    /// `.gitignore` if there is none. Nothing is committed.
    pub fn init(root: &Path, branch: &str) -> GitResult<Self> {
        if Self::is_repository(root) {
            return Self::open(root);
        }
        if !git2::Branch::name_is_valid(branch)? {
            return Err(GitError::Invalid(format!(
                "\"{branch}\" is not a valid branch name"
            )));
        }
        let mut opts = RepositoryInitOptions::new();
        opts.initial_head(branch).mkdir(false).no_reinit(true);
        let git = Git2::init_opts(root, &opts)?;
        let ignore = root.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, DEFAULT_GITIGNORE).map_err(|e| GitError::io(&ignore, e))?;
        }
        Ok(Self {
            git,
            root: root.to_path_buf(),
        })
    }

    /// Copy a repository into `dest` (which must not exist or be empty)
    /// and check out its default branch.
    pub fn clone_from(url: &str, dest: &Path, access: &SyncAccess) -> GitResult<Self> {
        check_remote_url(url)?;
        let run =
            || -> GitResult<Git2> { Ok(git2::build::RepoBuilder::new().clone(url.trim(), dest)?) };
        let git = if is_local_url(url) {
            run()?
        } else {
            with_sync(access.clone(), run).map_err(|e| match e {
                GitError::Git(m) => GitError::Network(m),
                other => other,
            })?
        };
        let repo = Self {
            git,
            root: dest.to_path_buf(),
        };
        // A shared repository whose HEAD names a branch it does not have
        // (a bare repository created with another default) leaves nothing
        // checked out: pick `main`, then `master`, then the first branch.
        if repo.git.head().is_err() {
            let remote: Vec<String> = repo
                .branches()?
                .into_iter()
                .filter(|b| b.remote && !b.name.ends_with("/HEAD"))
                .map(|b| b.name)
                .collect();
            let pick = ["origin/main", "origin/master"]
                .iter()
                .find(|n| remote.iter().any(|r| r == *n))
                .map(|n| n.to_string())
                .or_else(|| remote.first().cloned());
            if let Some(name) = pick {
                repo.checkout(&name)?;
            }
        }
        Ok(repo)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // ---- identity ---------------------------------------------------------------------

    /// The name and email commits are made with (repository, then global
    /// configuration).
    pub fn identity(&self) -> Option<(String, String)> {
        let sig = self.git.signature().ok()?;
        Some((sig.name()?.to_string(), sig.email()?.to_string()))
    }

    /// Set the name and email for commits in this repository only.
    pub fn set_identity(&self, name: &str, email: &str) -> GitResult<()> {
        let (name, email) = (name.trim(), email.trim());
        if name.is_empty() || !email.contains('@') {
            return Err(GitError::Invalid(
                "enter a name and an email address for commits".into(),
            ));
        }
        let mut cfg = self.git.config()?;
        cfg.set_str("user.name", name)?;
        cfg.set_str("user.email", email)?;
        Ok(())
    }

    fn signature(&self) -> GitResult<Signature<'static>> {
        self.git
            .signature()
            .map_err(|_| GitError::Invalid("set your name and email for commits first".into()))
    }

    // ---- status -----------------------------------------------------------------------

    pub fn head(&self) -> GitResult<HeadInfo> {
        let state = match self.git.state() {
            RepositoryState::Clean => "clean",
            RepositoryState::Merge => "merge",
            RepositoryState::Revert | RepositoryState::RevertSequence => "revert",
            RepositoryState::CherryPick | RepositoryState::CherryPickSequence => "cherry-pick",
            RepositoryState::Rebase
            | RepositoryState::RebaseInteractive
            | RepositoryState::RebaseMerge => "rebase",
            _ => "other",
        }
        .to_string();
        let head = match self.git.head() {
            Ok(h) => h,
            Err(e) if e.code() == git2::ErrorCode::UnbornBranch => {
                let branch = self
                    .git
                    .find_reference("HEAD")
                    .ok()
                    .and_then(|r| r.symbolic_target().map(str::to_string))
                    .map(|t| t.trim_start_matches("refs/heads/").to_string());
                return Ok(HeadInfo {
                    branch,
                    commit: None,
                    upstream: None,
                    ahead: 0,
                    behind: 0,
                    state,
                });
            }
            Err(e) => return Err(e.into()),
        };
        let commit = head.target().map(|o| o.to_string());
        let branch = if head.is_branch() {
            head.shorthand().map(str::to_string)
        } else {
            None
        };
        let (mut upstream, mut ahead, mut behind) = (None, 0, 0);
        if let Some(name) = &branch
            && let Ok(b) = self.git.find_branch(name, BranchType::Local)
            && let Ok(up) = b.upstream()
        {
            upstream = up.name().ok().flatten().map(str::to_string);
            if let (Some(l), Some(r)) = (head.target(), up.get().target()) {
                let (a, b) = self.git.graph_ahead_behind(l, r)?;
                ahead = u32::try_from(a).unwrap_or(u32::MAX);
                behind = u32::try_from(b).unwrap_or(u32::MAX);
            }
        }
        Ok(HeadInfo {
            branch,
            commit,
            upstream,
            ahead,
            behind,
            state,
        })
    }

    pub fn status(&self) -> GitResult<Vec<FileStatus>> {
        let mut opts = StatusOptions::new();
        opts.include_untracked(true)
            .recurse_untracked_dirs(true)
            .renames_head_to_index(true)
            .include_ignored(false)
            // Submodules are not shown: their repositories are only checked
            // at open (see `check_submodules`), never followed further.
            .exclude_submodules(true);
        let statuses = self.git.statuses(Some(&mut opts))?;
        let mut out = Vec::new();
        for e in statuses.iter() {
            let s = e.status();
            let Some(path) = e
                .head_to_index()
                .and_then(|d| d.new_file().path())
                .or_else(|| e.index_to_workdir().and_then(|d| d.new_file().path()))
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .or_else(|| e.path().map(str::to_string))
            else {
                continue;
            };
            let staged = if s.is_index_new() {
                Some(Change::Added)
            } else if s.is_index_modified() {
                Some(Change::Modified)
            } else if s.is_index_deleted() {
                Some(Change::Deleted)
            } else if s.is_index_renamed() {
                Some(Change::Renamed)
            } else if s.is_index_typechange() {
                Some(Change::TypeChanged)
            } else {
                None
            };
            let unstaged = if s.is_wt_new() {
                Some(Change::Untracked)
            } else if s.is_wt_modified() {
                Some(Change::Modified)
            } else if s.is_wt_deleted() {
                Some(Change::Deleted)
            } else if s.is_wt_renamed() {
                Some(Change::Renamed)
            } else if s.is_wt_typechange() {
                Some(Change::TypeChanged)
            } else {
                None
            };
            out.push(FileStatus {
                path,
                staged,
                unstaged,
                conflicted: s.is_conflicted(),
            });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    // ---- staging ----------------------------------------------------------------------

    fn rel(&self, path: &str) -> GitResult<PathBuf> {
        let p = Path::new(path);
        if p.is_absolute()
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(GitError::Invalid(format!(
                "\"{path}\" is not inside the project"
            )));
        }
        Ok(p.to_path_buf())
    }

    /// Refuse when a folder on the way to `rel` in the working folder is a
    /// symbolic link (the last component may be one).
    fn refuse_linked_folders(&self, rel: &Path, what: &str) -> GitResult<()> {
        let mut cur = PathBuf::new();
        let parts: Vec<_> = rel.components().collect();
        for (i, c) in parts.iter().enumerate() {
            cur.push(c);
            if i + 1 == parts.len() {
                break;
            }
            match std::fs::symlink_metadata(self.root.join(&cur)) {
                Ok(m) if m.file_type().is_symlink() => return Err(link_error(&cur, what)),
                Ok(m) if m.is_dir() => {}
                _ => break,
            }
        }
        Ok(())
    }

    /// Refuse a checkout, merge, stash or reset that would write `paths`
    /// when a folder on the way to one of them is a symbolic link, or the
    /// path itself is a link that the index does not track as one (an
    /// untracked or ignored link planted in a shared folder). libgit2 would
    /// write through either, outside the project. Links that Git tracks are
    /// replaced by libgit2, not followed.
    fn refuse_links_on_write(&self, paths: &BTreeSet<PathBuf>, what: &str) -> GitResult<()> {
        let index = self.git.index()?;
        for rel in paths {
            let mut cur = PathBuf::new();
            let parts: Vec<_> = rel.components().collect();
            for (i, c) in parts.iter().enumerate() {
                let std::path::Component::Normal(name) = c else {
                    return Err(GitError::Invalid(format!(
                        "unsafe path {} in the commit",
                        rel.display()
                    )));
                };
                cur.push(name);
                let Ok(meta) = std::fs::symlink_metadata(self.root.join(&cur)) else {
                    break;
                };
                let last = i + 1 == parts.len();
                if meta.file_type().is_symlink() {
                    let tracked =
                        last && index.get_path(&cur, 0).is_some_and(|e| e.mode == 0o120000);
                    if !tracked {
                        return Err(link_error(&cur, what));
                    }
                    break;
                }
                if !meta.is_dir() {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Every path whose entry differs between two trees (either may be
    /// missing), old and new names alike. A `.gitmodules` or a submodule
    /// that the change brings in is checked first.
    fn paths_between(
        &self,
        old: Option<&git2::Tree<'_>>,
        new: Option<&git2::Tree<'_>>,
    ) -> GitResult<BTreeSet<PathBuf>> {
        let diff = self.git.diff_tree_to_tree(old, new, None)?;
        let mut out = BTreeSet::new();
        for d in diff.deltas() {
            // A `.gitmodules` that the operation writes is read by libgit2
            // as configuration right away.
            let n = d.new_file();
            if n.exists()
                && n.path() == Some(Path::new(".gitmodules"))
                && let Ok(blob) = self.git.find_blob(n.id())
            {
                check_gitmodules_text(blob.content())?;
            }
            // A submodule that the operation checks out: libgit2 opens the
            // repository at that path (one planted there by someone else).
            if n.exists()
                && n.mode() == git2::FileMode::Commit
                && let Some(p) = n.path()
            {
                check_nested_repo(&self.root, p)?;
            }
            for f in [d.old_file(), d.new_file()] {
                if let Some(p) = f.path() {
                    out.insert(p.to_path_buf());
                }
            }
        }
        Ok(out)
    }

    /// Stage files (adds, changes and deletions). Staging a conflicted file
    /// marks it resolved.
    pub fn stage(&self, paths: &[String]) -> GitResult<()> {
        let mut index = self.git.index()?;
        for p in paths {
            let rel = self.rel(p)?;
            // libgit2 reads `a/b` through a linked folder `a`: a file outside
            // the project would be committed and pushed.
            self.refuse_linked_folders(&rel, "staging")?;
            if std::fs::symlink_metadata(self.root.join(&rel)).is_ok() {
                index.add_path(&rel)?;
            } else {
                index.remove_path(&rel)?;
            }
        }
        index.write()?;
        Ok(())
    }

    pub fn stage_all(&self) -> GitResult<()> {
        let mut index = self.git.index()?;
        index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"].iter(), None)?;
        index.write()?;
        Ok(())
    }

    pub fn unstage(&self, paths: &[String]) -> GitResult<()> {
        let rels: Vec<PathBuf> = paths
            .iter()
            .map(|p| self.rel(p))
            .collect::<GitResult<_>>()?;
        match self.git.head() {
            Ok(head) => {
                let obj = head.peel(ObjectType::Commit)?;
                self.git.reset_default(Some(&obj), rels.iter())?;
            }
            Err(_) => {
                let mut index = self.git.index()?;
                for r in &rels {
                    index.remove_path(r)?;
                }
                index.write()?;
            }
        }
        Ok(())
    }

    /// Throw away unstaged changes to tracked files (back to the staged or
    /// committed version). Untracked files are never deleted here. The
    /// caller asks the person first.
    pub fn discard(&self, paths: &[String]) -> GitResult<()> {
        let index = self.git.index()?;
        let mut co = CheckoutBuilder::new();
        co.force().overwrite_ignored(false);
        let mut any = false;
        let mut targets = BTreeSet::new();
        for p in paths {
            let rel = self.rel(p)?;
            if index.get_path(&rel, 0).is_none() {
                return Err(GitError::Invalid(format!(
                    "\"{p}\" is not tracked; delete it yourself if you do not want it"
                )));
            }
            targets.insert(rel.clone());
            co.path(rel);
            any = true;
        }
        if any {
            self.refuse_links_on_write(&targets, "discarding changes")?;
            self.git.checkout_index(None, Some(&mut co))?;
        }
        Ok(())
    }

    // ---- content ----------------------------------------------------------------------

    fn blob_at(&self, tree: Option<&git2::Tree<'_>>, path: &str) -> GitResult<Option<Vec<u8>>> {
        let Some(tree) = tree else { return Ok(None) };
        match tree.get_path(Path::new(path)) {
            Ok(entry) => Ok(entry
                .to_object(&self.git)?
                .as_blob()
                .map(|b| b.content().to_vec())),
            Err(_) => Ok(None),
        }
    }

    fn head_tree(&self) -> Option<git2::Tree<'_>> {
        self.git.head().ok()?.peel_to_tree().ok()
    }

    fn index_blob(&self, path: &str) -> GitResult<Option<Vec<u8>>> {
        let index = self.git.index()?;
        match index.get_path(Path::new(path), 0) {
            Some(e) => Ok(Some(self.git.find_blob(e.id)?.content().to_vec())),
            None => Ok(None),
        }
    }

    fn worktree_bytes(&self, path: &str) -> GitResult<Option<Vec<u8>>> {
        let full = self.root.join(self.rel(path)?);
        match std::fs::read(&full) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(GitError::io(&full, e)),
        }
    }

    /// The staged change (`staged`) or the unstaged one of a file.
    pub fn diff_file(&self, path: &str, staged: bool) -> GitResult<FileDiff> {
        let (old, new) = if staged {
            (
                self.blob_at(self.head_tree().as_ref(), path)?,
                self.index_blob(path)?,
            )
        } else {
            (self.index_blob(path)?, self.worktree_bytes(path)?)
        };
        Ok(diff_contents(path, old.as_deref(), new.as_deref()))
    }

    // ---- commits ----------------------------------------------------------------------

    /// What a commit of the staged changes would contain, checked by the
    /// scanner.
    pub fn scan_staged(&self) -> GitResult<Vec<Finding>> {
        let index = self.git.index()?;
        let head = self.head_tree();
        let diff = self
            .git
            .diff_tree_to_index(head.as_ref(), Some(&index), None)?;
        let mut out = Vec::new();
        for d in diff.deltas() {
            if d.status() == git2::Delta::Deleted {
                continue;
            }
            let Some(path) = d
                .new_file()
                .path()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
            else {
                continue;
            };
            let blob = self.git.find_blob(d.new_file().id()).ok();
            out.extend(scan_file(&path, blob.as_ref().map(|b| b.content())));
        }
        Ok(out)
    }

    /// Commit the staged changes. Blocking scanner findings always stop it;
    /// other findings stop it unless `accept_warnings`. During a merge the
    /// merged branch becomes the second parent.
    pub fn commit(&self, message: &str, accept_warnings: bool) -> GitResult<CommitInfo> {
        let message = message.trim();
        if message.is_empty() {
            return Err(GitError::Invalid("write a commit message".into()));
        }
        let mut index = self.git.index()?;
        if index.has_conflicts() {
            return Err(GitError::Invalid(
                "resolve the conflicts before committing".into(),
            ));
        }
        let merging = self.git.state() == RepositoryState::Merge;
        let findings = self.scan_staged()?;
        if findings.iter().any(|f| f.blocking) || (!findings.is_empty() && !accept_warnings) {
            return Err(GitError::Findings(findings));
        }
        let sig = self.signature()?;
        let tree_id = index.write_tree()?;
        let tree = self.git.find_tree(tree_id)?;
        let mut parents = Vec::new();
        if let Ok(head) = self.git.head() {
            parents.push(head.peel_to_commit()?);
        }
        if merging {
            let file = self.git.path().join("MERGE_HEAD");
            let heads = std::fs::read_to_string(&file).map_err(|e| GitError::io(&file, e))?;
            for line in heads.lines().filter(|l| !l.trim().is_empty()) {
                parents.push(self.git.find_commit(Oid::from_str(line.trim())?)?);
            }
        } else if parents.first().is_some_and(|p| p.tree_id() == tree_id)
            || (parents.is_empty() && tree.is_empty())
        {
            return Err(GitError::Invalid("nothing is staged".into()));
        }
        let refs: Vec<&git2::Commit<'_>> = parents.iter().collect();
        let id = self
            .git
            .commit(Some("HEAD"), &sig, &sig, message, &tree, &refs)?;
        if merging {
            self.git.cleanup_state()?;
        }
        Ok(info(&self.git.find_commit(id)?))
    }

    /// Commits reachable from `rev` (default HEAD), newest first.
    pub fn log(&self, rev: Option<&str>, skip: usize, limit: usize) -> GitResult<Vec<CommitInfo>> {
        let mut walk = self.git.revwalk()?;
        walk.set_sorting(Sort::TIME | Sort::TOPOLOGICAL)?;
        match rev {
            Some(r) => walk.push(self.git.revparse_single(r)?.peel_to_commit()?.id())?,
            None => match self.git.head() {
                Ok(h) => walk.push(h.peel_to_commit()?.id())?,
                Err(_) => return Ok(Vec::new()),
            },
        }
        let mut out = Vec::new();
        for id in walk.skip(skip).take(limit) {
            out.push(info(&self.git.find_commit(id?)?));
        }
        Ok(out)
    }

    fn commit_by_id(&self, id: &str) -> GitResult<git2::Commit<'_>> {
        Ok(self.git.revparse_single(id)?.peel_to_commit()?)
    }

    fn changes_between(
        &self,
        old: Option<&git2::Tree<'_>>,
        new: Option<&git2::Tree<'_>>,
    ) -> GitResult<Vec<ChangedFile>> {
        let mut opts = DiffOptions::new();
        let mut diff = self.git.diff_tree_to_tree(old, new, Some(&mut opts))?;
        diff.find_similar(None)?;
        Ok(diff
            .deltas()
            .filter_map(|d| {
                let path = d.new_file().path().or_else(|| d.old_file().path())?;
                Some(ChangedFile {
                    path: path.to_string_lossy().replace('\\', "/"),
                    change: change_of(d.status()),
                })
            })
            .collect())
    }

    /// Files a commit changed, against its first parent.
    pub fn commit_files(&self, id: &str) -> GitResult<Vec<ChangedFile>> {
        let c = self.commit_by_id(id)?;
        let parent = c.parent(0).ok().map(|p| p.tree()).transpose()?;
        self.changes_between(parent.as_ref(), Some(&c.tree()?))
    }

    /// How a commit changed one file.
    pub fn commit_diff(&self, id: &str, path: &str) -> GitResult<FileDiff> {
        let c = self.commit_by_id(id)?;
        let parent = c.parent(0).ok().map(|p| p.tree()).transpose()?;
        let old = self.blob_at(parent.as_ref(), path)?;
        let new = self.blob_at(Some(&c.tree()?), path)?;
        Ok(diff_contents(path, old.as_deref(), new.as_deref()))
    }

    /// Write the files that commit `rev` holds under `folders` (top-level
    /// folder names such as `pipelines`) into `dest`, and return the commit's
    /// full id. Only regular files are written: symbolic links and submodules
    /// in the commit are skipped, and every path stays inside `dest`.
    pub fn export_commit(&self, rev: &str, folders: &[&str], dest: &Path) -> GitResult<CommitInfo> {
        let rev = rev.trim();
        if rev.is_empty() || rev.starts_with('-') {
            return Err(GitError::Invalid("name a commit".into()));
        }
        let commit = self
            .commit_by_id(rev)
            .map_err(|_| GitError::Invalid(format!("no commit {rev} in this project")))?;
        let tree = commit.tree()?;
        for folder in folders {
            let Ok(entry) = tree.get_path(Path::new(folder)) else {
                continue;
            };
            let Some(sub) = entry.to_object(&self.git)?.as_tree().cloned() else {
                continue;
            };
            let mut failure: Option<GitError> = None;
            sub.walk(git2::TreeWalkMode::PreOrder, |parent, e| {
                if e.kind() != Some(git2::ObjectType::Blob) || e.filemode() == 0o120000 {
                    return git2::TreeWalkResult::Ok;
                }
                let Some(name) = e.name() else {
                    return git2::TreeWalkResult::Ok;
                };
                let rel = Path::new(folder).join(parent).join(name);
                if !rel
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    failure = Some(GitError::Invalid(format!(
                        "unsafe path {} in the commit",
                        rel.display()
                    )));
                    return git2::TreeWalkResult::Abort;
                }
                let out = dest.join(&rel);
                let written = (|| -> GitResult<()> {
                    let blob = self.git.find_blob(e.id())?;
                    if let Some(dir) = out.parent() {
                        std::fs::create_dir_all(dir).map_err(|err| GitError::io(dir, err))?;
                    }
                    std::fs::write(&out, blob.content()).map_err(|err| GitError::io(&out, err))
                })();
                match written {
                    Ok(()) => git2::TreeWalkResult::Ok,
                    Err(err) => {
                        failure = Some(err);
                        git2::TreeWalkResult::Abort
                    }
                }
            })
            .or_else(|e| if failure.is_some() { Ok(()) } else { Err(e) })?;
            if let Some(err) = failure {
                return Err(err);
            }
        }
        Ok(info(&commit))
    }

    // ---- branches ---------------------------------------------------------------------

    pub fn branches(&self) -> GitResult<Vec<BranchInfo>> {
        let current = self.head()?.branch;
        let mut out = Vec::new();
        for b in self.git.branches(None)? {
            let (b, kind) = b?;
            let Some(name) = b.name()?.map(str::to_string) else {
                continue;
            };
            if kind == BranchType::Remote && name.ends_with("/HEAD") {
                continue;
            }
            let Ok(c) = b.get().peel_to_commit() else {
                continue;
            };
            out.push(BranchInfo {
                current: kind == BranchType::Local && current.as_deref() == Some(name.as_str()),
                upstream: b
                    .upstream()
                    .ok()
                    .and_then(|u| u.name().ok().flatten().map(str::to_string)),
                remote: kind == BranchType::Remote,
                commit: c.id().to_string(),
                summary: c.summary().unwrap_or_default().to_string(),
                time: time_of(c.time()),
                name,
            });
        }
        out.sort_by(|a, b| (a.remote, &a.name).cmp(&(b.remote, &b.name)));
        Ok(out)
    }

    pub fn create_branch(&self, name: &str, from: Option<&str>, checkout: bool) -> GitResult<()> {
        if !git2::Branch::name_is_valid(name)? {
            return Err(GitError::Invalid(format!(
                "\"{name}\" is not a valid branch name"
            )));
        }
        let target = match from {
            Some(r) => self.commit_by_id(r)?,
            None => self
                .git
                .head()
                .map_err(|_| GitError::Invalid("make a first commit before branching".into()))?
                .peel_to_commit()?,
        };
        self.git.branch(name, &target, false).map_err(|e| {
            if e.code() == git2::ErrorCode::Exists {
                GitError::Invalid(format!("a branch named \"{name}\" already exists"))
            } else {
                e.into()
            }
        })?;
        if checkout {
            self.checkout(name)?;
        }
        Ok(())
    }

    /// Switch to a local branch. A remote branch (`origin/x`) gets a local
    /// branch `x` that tracks it. Refused when local changes would be
    /// overwritten.
    pub fn checkout(&self, name: &str) -> GitResult<()> {
        if self.git.state() != RepositoryState::Clean {
            return Err(GitError::Invalid(
                "finish or abort the merge before switching branches".into(),
            ));
        }
        let local = match self.git.find_branch(name, BranchType::Local) {
            Ok(b) => b,
            Err(_) => {
                let remote = self
                    .git
                    .find_branch(name, BranchType::Remote)
                    .map_err(|_| {
                        GitError::Invalid(format!("there is no branch named \"{name}\""))
                    })?;
                let short = name.split_once('/').map(|(_, b)| b).unwrap_or(name);
                let c = remote.get().peel_to_commit()?;
                let mut b = self.git.branch(short, &c, false)?;
                b.set_upstream(Some(name))?;
                b
            }
        };
        let refname = local
            .get()
            .name()
            .ok_or_else(|| GitError::Invalid("branch name is not UTF-8".into()))?
            .to_string();
        let tree = local.get().peel_to_tree()?;
        let writes = self.paths_between(self.head_tree().as_ref(), Some(&tree))?;
        self.refuse_links_on_write(&writes, "switching branches")?;
        let mut co = CheckoutBuilder::new();
        // An ignored file at a path the branch has is kept, not overwritten.
        co.safe().overwrite_ignored(false);
        self.git
            .checkout_tree(tree.as_object(), Some(&mut co))
            .map_err(|e| {
                if e.code() == git2::ErrorCode::Conflict {
                    GitError::Invalid(
                        "your changes to some files (or ignored files) would be overwritten; commit, \
                         stash or move them first"
                            .into(),
                    )
                } else {
                    e.into()
                }
            })?;
        self.git.set_head(&refname)?;
        Ok(())
    }

    /// Delete a local branch. One whose commits are not on the current
    /// branch is refused unless `force` (the caller asks first).
    pub fn delete_branch(&self, name: &str, force: bool) -> GitResult<()> {
        let mut b = self
            .git
            .find_branch(name, BranchType::Local)
            .map_err(|_| GitError::Invalid(format!("there is no branch named \"{name}\"")))?;
        if b.is_head() {
            return Err(GitError::Invalid("switch to another branch first".into()));
        }
        if !force
            && let (Ok(head), Some(tip)) = (self.git.head(), b.get().target())
            && let Some(h) = head.target()
            && !self.git.graph_descendant_of(h, tip)?
            && h != tip
        {
            return Err(GitError::Invalid(format!(
                "\"{name}\" has commits that are not on the current branch"
            )));
        }
        b.delete()?;
        Ok(())
    }

    // ---- merging ----------------------------------------------------------------------

    fn has_tracked_changes(&self) -> GitResult<bool> {
        Ok(self
            .status()?
            .iter()
            .any(|f| f.staged.is_some() || matches!(f.unstaged, Some(c) if c != Change::Untracked)))
    }

    /// Merge a branch (local or remote-tracking) into the current one.
    pub fn merge(&self, branch: &str) -> GitResult<MergeOutcome> {
        if self.git.state() != RepositoryState::Clean {
            return Err(GitError::Invalid("a merge is already in progress".into()));
        }
        if self.has_tracked_changes()? {
            return Err(GitError::Invalid(
                "commit or stash your changes before merging".into(),
            ));
        }
        let reference = self
            .git
            .find_branch(branch, BranchType::Local)
            .or_else(|_| self.git.find_branch(branch, BranchType::Remote))
            .map_err(|_| GitError::Invalid(format!("there is no branch named \"{branch}\"")))?
            .into_reference();
        let theirs = self.git.reference_to_annotated_commit(&reference)?;
        let (analysis, _) = self.git.merge_analysis(&[&theirs])?;
        if analysis.contains(MergeAnalysis::ANALYSIS_UP_TO_DATE) {
            return Ok(MergeOutcome::UpToDate);
        }
        if analysis.contains(MergeAnalysis::ANALYSIS_FASTFORWARD)
            || analysis.contains(MergeAnalysis::ANALYSIS_UNBORN)
        {
            let target = self.git.find_commit(theirs.id())?;
            let writes = self.paths_between(self.head_tree().as_ref(), Some(&target.tree()?))?;
            self.refuse_links_on_write(&writes, "the merge")?;
            let mut co = CheckoutBuilder::new();
            co.safe().overwrite_ignored(false);
            self.git.checkout_tree(target.as_object(), Some(&mut co))?;
            match self.git.head() {
                Ok(mut head) => {
                    head.set_target(theirs.id(), &format!("merge {branch}: fast-forward"))?;
                }
                Err(_) => {
                    let head_ref = self
                        .git
                        .find_reference("HEAD")?
                        .symbolic_target()
                        .unwrap_or("refs/heads/main")
                        .to_string();
                    self.git
                        .reference(&head_ref, theirs.id(), true, "initial fast-forward")?;
                }
            }
            return Ok(MergeOutcome::FastForward {
                commit: theirs.id().to_string(),
            });
        }
        // A merge writes only where the merged branch differs from this one
        // (conflicted files included).
        let their_tree = self.git.find_commit(theirs.id())?.tree()?;
        let writes = self.paths_between(self.head_tree().as_ref(), Some(&their_tree))?;
        self.refuse_links_on_write(&writes, "the merge")?;
        let mut co = CheckoutBuilder::new();
        co.safe()
            .allow_conflicts(true)
            .conflict_style_merge(true)
            .overwrite_ignored(false);
        self.git.merge(&[&theirs], None, Some(&mut co))?;
        let index = self.git.index()?;
        if index.has_conflicts() {
            let mut paths = BTreeSet::new();
            for c in index.conflicts()? {
                let c = c?;
                for e in [c.our, c.their, c.ancestor].into_iter().flatten() {
                    paths.insert(String::from_utf8_lossy(&e.path).replace('\\', "/"));
                }
            }
            return Ok(MergeOutcome::Conflicts {
                paths: paths.into_iter().collect(),
            });
        }
        let c = self.commit(&format!("Merge branch '{branch}'"), true)?;
        Ok(MergeOutcome::Merged { commit: c.id })
    }

    pub fn conflict(&self, path: &str) -> GitResult<ConflictVersions> {
        let index = self.git.index()?;
        let want = path.replace('\\', "/");
        for c in index.conflicts()? {
            let c = c?;
            let p = [&c.our, &c.their, &c.ancestor]
                .into_iter()
                .flatten()
                .map(|e| String::from_utf8_lossy(&e.path).replace('\\', "/"))
                .next();
            if p.as_deref() != Some(want.as_str()) {
                continue;
            }
            let mut binary = false;
            let mut text = |e: &Option<git2::IndexEntry>| -> GitResult<Option<String>> {
                let Some(e) = e else { return Ok(None) };
                let blob = self.git.find_blob(e.id)?;
                if blob.is_binary() {
                    binary = true;
                    return Ok(None);
                }
                Ok(Some(String::from_utf8_lossy(blob.content()).into_owned()))
            };
            let (ancestor, ours, theirs) = (text(&c.ancestor)?, text(&c.our)?, text(&c.their)?);
            return Ok(ConflictVersions {
                path: want,
                ancestor,
                ours,
                theirs,
                binary,
            });
        }
        Err(GitError::Invalid(format!("\"{path}\" has no conflict")))
    }

    /// Resolve a conflicted file and stage the result. Nothing is written,
    /// removed or read through a symbolic link: a link at the file's path is
    /// replaced by the chosen version, a linked folder on the way is
    /// refused, and so is a version that is itself a link.
    pub fn resolve(&self, path: &str, how: Resolution) -> GitResult<()> {
        let rel = self.rel(path)?;
        self.refuse_linked_folders(&rel, "resolving the conflict")?;
        let full = self.root.join(&rel);
        let here = std::fs::symlink_metadata(&full).ok();
        if how != Resolution::Working {
            let index = self.git.index()?;
            let mut chosen: Option<Option<git2::IndexEntry>> = None;
            for c in index.conflicts()? {
                let c = c?;
                let p = [&c.our, &c.their, &c.ancestor]
                    .into_iter()
                    .flatten()
                    .map(|e| String::from_utf8_lossy(&e.path).replace('\\', "/"))
                    .next();
                if p.as_deref() == Some(path) {
                    chosen = Some(if how == Resolution::Ours {
                        c.our
                    } else {
                        c.their
                    });
                }
            }
            let Some(side) = chosen else {
                return Err(GitError::Invalid(format!("\"{path}\" has no conflict")));
            };
            match side {
                Some(e) if e.mode == 0o120000 => {
                    return Err(GitError::Invalid(format!(
                        "that version of \"{path}\" is a symbolic link; resolve this conflict \
                         with Git outside handuFORGE"
                    )));
                }
                Some(e) => {
                    let blob = self.git.find_blob(e.id)?;
                    replace_file(&full, here.as_ref(), blob.content())?;
                }
                None => {
                    // Removing a link removes the link, not what it names.
                    if here.as_ref().is_some_and(|m| !m.is_dir()) {
                        std::fs::remove_file(&full).map_err(|e| GitError::io(&full, e))?;
                    }
                }
            }
        } else if here.as_ref().is_some_and(|m| m.is_file()) {
            let text = std::fs::read(&full).map_err(|e| GitError::io(&full, e))?;
            if String::from_utf8_lossy(&text)
                .lines()
                .any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> "))
            {
                return Err(GitError::Invalid(format!(
                    "\"{path}\" still has conflict markers"
                )));
            }
        }
        self.stage(&[path.to_string()])
    }

    /// Give up a merge in progress: the branch and files go back to how
    /// they were before it. The caller asks the person first.
    pub fn abort_merge(&self) -> GitResult<()> {
        if self.git.state() != RepositoryState::Merge {
            return Err(GitError::Invalid("no merge is in progress".into()));
        }
        let head = self.git.head()?.peel(ObjectType::Commit)?;
        let head_tree = self.head_tree();
        let index = self.git.index()?;
        let diff = self
            .git
            .diff_tree_to_index(head_tree.as_ref(), Some(&index), None)?;
        let mut writes = BTreeSet::new();
        for d in diff.deltas() {
            for f in [d.old_file(), d.new_file()] {
                if let Some(p) = f.path() {
                    writes.insert(p.to_path_buf());
                }
            }
        }
        for c in index.conflicts()? {
            let c = c?;
            for e in [c.our, c.their, c.ancestor].into_iter().flatten() {
                writes.insert(PathBuf::from(String::from_utf8_lossy(&e.path).into_owned()));
            }
        }
        self.refuse_links_on_write(&writes, "aborting the merge")?;
        let mut co = CheckoutBuilder::new();
        co.force().overwrite_ignored(false);
        self.git
            .reset(&head, git2::ResetType::Hard, Some(&mut co))?;
        self.git.cleanup_state()?;
        Ok(())
    }

    // ---- stashes ----------------------------------------------------------------------

    pub fn stash_save(&mut self, message: &str, include_untracked: bool) -> GitResult<()> {
        let sig = self.signature()?;
        let mut flags = git2::StashFlags::DEFAULT;
        if include_untracked {
            flags |= git2::StashFlags::INCLUDE_UNTRACKED;
        }
        let msg = message.trim();
        self.git
            .stash_save2(&sig, (!msg.is_empty()).then_some(msg), Some(flags))
            .map_err(|e| {
                if e.code() == git2::ErrorCode::NotFound {
                    GitError::Invalid("there are no changes to stash".into())
                } else {
                    e.into()
                }
            })?;
        Ok(())
    }

    pub fn stashes(&mut self) -> GitResult<Vec<StashInfo>> {
        let mut out = Vec::new();
        self.git.stash_foreach(|i, msg, id| {
            out.push(StashInfo {
                index: i,
                message: msg.to_string(),
                commit: id.to_string(),
            });
            true
        })?;
        Ok(out)
    }

    /// Apply a stash; with `pop` it is dropped when it applied cleanly.
    pub fn stash_apply(&mut self, index: usize, pop: bool) -> GitResult<()> {
        let mut ids = Vec::new();
        self.git.stash_foreach(|i, _, id| {
            if i == index {
                ids.push(*id);
            }
            true
        })?;
        if let Some(id) = ids.first() {
            let stash = self.git.find_commit(*id)?;
            let head_tree = self.head_tree();
            let mut writes = self.paths_between(head_tree.as_ref(), Some(&stash.tree()?))?;
            // Untracked files saved with the stash are in its third parent.
            if let Ok(untracked) = stash.parent(2) {
                writes.extend(self.paths_between(None, Some(&untracked.tree()?))?);
            }
            self.refuse_links_on_write(&writes, "applying the stash")?;
        }
        let mut opts = git2::StashApplyOptions::new();
        let mut co = CheckoutBuilder::new();
        co.safe().overwrite_ignored(false);
        opts.checkout_options(co);
        let r = if pop {
            self.git.stash_pop(index, Some(&mut opts))
        } else {
            self.git.stash_apply(index, Some(&mut opts))
        };
        r.map_err(|e| {
            if e.code() == git2::ErrorCode::Conflict {
                GitError::Invalid(
                    "the stash would overwrite your changes; commit or stash them first".into(),
                )
            } else {
                e.into()
            }
        })?;
        Ok(())
    }

    /// Delete a stash. The caller asks the person first.
    pub fn stash_drop(&mut self, index: usize) -> GitResult<()> {
        self.git.stash_drop(index)?;
        Ok(())
    }

    // ---- remotes ----------------------------------------------------------------------

    pub fn remotes(&self) -> GitResult<Vec<RemoteInfo>> {
        let mut out = Vec::new();
        for name in self.git.remotes()?.iter().flatten() {
            let r = self.git.find_remote(name)?;
            let url = r.url().unwrap_or_default().to_string();
            out.push(RemoteInfo {
                name: name.to_string(),
                local: is_local_url(&url),
                url,
            });
        }
        Ok(out)
    }

    pub fn add_remote(&self, name: &str, url: &str) -> GitResult<()> {
        check_remote_url(url)?;
        self.git.remote(name.trim(), url.trim()).map_err(|e| {
            if e.code() == git2::ErrorCode::Exists {
                GitError::Invalid(format!("a remote named \"{name}\" already exists"))
            } else {
                e.into()
            }
        })?;
        Ok(())
    }

    pub fn remove_remote(&self, name: &str) -> GitResult<()> {
        self.git.remote_delete(name)?;
        Ok(())
    }

    fn remote_url(&self, name: &str) -> GitResult<String> {
        let r = self
            .git
            .find_remote(name)
            .map_err(|_| GitError::Invalid(format!("there is no remote named \"{name}\"")))?;
        utf8_url(name, r.url_bytes())
    }

    /// The address a push to `name` goes to: its `pushurl` if it has one,
    /// else its URL, after any `insteadOf`/`pushInsteadOf` rewriting in the
    /// repository's configuration (as libgit2 applies it).
    pub fn push_url(&self, name: &str) -> GitResult<String> {
        let r = self
            .git
            .find_remote(name)
            .map_err(|_| GitError::Invalid(format!("there is no remote named \"{name}\"")))?;
        // The bytes libgit2 pushes to, not git2's UTF-8 view of them: a
        // `pushurl` that is not UTF-8 reads as absent there, which would show
        // (and check) the fetch URL while the push goes elsewhere.
        utf8_url(name, r.pushurl_bytes().unwrap_or(r.url_bytes()))
    }

    /// Run a remote operation: local remotes need no network; others go
    /// through the HTTPS transport with `access`. `push` picks the push
    /// address, which is the one checked. A local remote must be one the
    /// person added or confirmed ([`SyncAccess::local_remotes`]): one that a
    /// shared project's own configuration names could be another of their
    /// repositories, which a fetch would copy into the shared folder.
    fn remote_op<T>(
        &self,
        remote: &str,
        push: bool,
        access: &SyncAccess,
        f: impl FnOnce(&mut git2::Remote<'_>) -> GitResult<T>,
    ) -> GitResult<T> {
        let url = if push {
            self.push_url(remote)?
        } else {
            self.remote_url(remote)?
        };
        check_remote_url(&url)?;
        let mut r = self.git.find_remote(remote)?;
        // libgit2 uses the remote it loaded now: it must name what was checked.
        let used = if push {
            r.pushurl_bytes().unwrap_or(r.url_bytes())
        } else {
            r.url_bytes()
        };
        if used != url.as_bytes() {
            return Err(GitError::Invalid(format!(
                "the address of remote \"{remote}\" changed while it was checked; try again"
            )));
        }
        if is_local_url(&url) {
            if !access.local_remotes.iter().any(|u| u == url.trim()) {
                return Err(GitError::Invalid(format!(
                    "remote \"{remote}\" is a folder on this computer that you have not added \
                     or confirmed here (it may come from a shared project's own Git settings); \
                     check its address, then remove it and add it again in Source Control to use it"
                )));
            }
            f(&mut r)
        } else {
            with_sync(access.clone(), || f(&mut r)).map_err(|e| match e {
                GitError::Git(m) => GitError::Network(m),
                other => other,
            })
        }
    }

    /// Fetch every branch of a remote into its remote-tracking branches.
    pub fn fetch(&self, remote: &str, access: &SyncAccess) -> GitResult<()> {
        self.remote_op(remote, false, access, |r| {
            let mut opts = git2::FetchOptions::new();
            opts.prune(git2::FetchPrune::On)
                .download_tags(git2::AutotagOption::None);
            let refspec = format!("+refs/heads/*:refs/remotes/{remote}/*");
            r.fetch(&[refspec.as_str()], Some(&mut opts), None)?;
            Ok(())
        })
    }

    /// Fetch, then merge the current branch's upstream (or
    /// `<remote>/<branch>`).
    pub fn pull(&self, remote: &str, access: &SyncAccess) -> GitResult<PullOutcome> {
        let head = self.head()?;
        let branch = head
            .branch
            .clone()
            .ok_or_else(|| GitError::Invalid("switch to a branch before pulling".into()))?;
        self.fetch(remote, access)?;
        let upstream = head
            .upstream
            .unwrap_or_else(|| format!("{remote}/{branch}"));
        if self.git.find_branch(&upstream, BranchType::Remote).is_err() {
            return Err(GitError::Invalid(format!(
                "the remote has no branch \"{branch}\" yet; push it first"
            )));
        }
        let merge = self.merge(&upstream)?;
        if head.commit.is_none()
            && let Ok(mut b) = self.git.find_branch(&branch, BranchType::Local)
        {
            b.set_upstream(Some(&upstream))?;
        }
        Ok(PullOutcome {
            fetched: true,
            merge,
        })
    }

    /// What pushing `branch` to `remote` would send, as of the last fetch,
    /// with the scanner's findings over the files it changes.
    pub fn push_preview(&self, remote: &str, branch: &str) -> GitResult<PushPreview> {
        let url = self.push_url(remote)?;
        let local = self
            .git
            .find_branch(branch, BranchType::Local)
            .map_err(|_| GitError::Invalid(format!("there is no branch named \"{branch}\"")))?;
        let tip = local.get().peel_to_commit()?;
        let tracking = self
            .git
            .find_branch(&format!("{remote}/{branch}"), BranchType::Remote)
            .ok()
            .and_then(|b| b.get().peel_to_commit().ok());
        let mut walk = self.git.revwalk()?;
        walk.set_sorting(Sort::TIME | Sort::TOPOLOGICAL)?;
        walk.push(tip.id())?;
        let mut behind = 0;
        if let Some(t) = &tracking {
            walk.hide(t.id())?;
            behind = self.git.graph_ahead_behind(tip.id(), t.id())?.1;
        }
        let mut commits = Vec::new();
        let mut findings: Vec<Finding> = Vec::new();
        for id in walk {
            let commit = self.git.find_commit(id?)?;
            // Every commit sent is scanned, not only the end result: a secret
            // added in one commit and removed in the next is still pushed.
            let tree = commit.tree()?;
            let parent = commit.parent(0).ok().map(|p| p.tree()).transpose()?;
            for f in self.changes_between(parent.as_ref(), Some(&tree))? {
                if f.change == Change::Deleted {
                    continue;
                }
                let content = self.blob_at(Some(&tree), &f.path)?;
                for finding in scan_file(&f.path, content.as_deref()) {
                    if !findings.contains(&finding) {
                        findings.push(finding);
                    }
                }
            }
            commits.push(info(&commit));
        }
        let base_tree = tracking.as_ref().map(|t| t.tree()).transpose()?;
        let new_tree = tip.tree()?;
        let files = self.changes_between(base_tree.as_ref(), Some(&new_tree))?;
        Ok(PushPreview {
            remote: remote.to_string(),
            url,
            branch: branch.to_string(),
            new_branch: tracking.is_none(),
            commits,
            files,
            findings,
            behind: u32::try_from(behind).unwrap_or(u32::MAX),
        })
    }

    /// Push `branch` after the person reviewed [`Repository::push_preview`].
    /// Never forces. Blocking findings stop it; others need
    /// `accept_warnings`. The branch tracks the remote branch afterwards.
    pub fn push(
        &self,
        remote: &str,
        branch: &str,
        accept_warnings: bool,
        access: &SyncAccess,
    ) -> GitResult<()> {
        let preview = self.push_preview(remote, branch)?;
        if preview.findings.iter().any(|f| f.blocking)
            || (!preview.findings.is_empty() && !accept_warnings)
        {
            return Err(GitError::Findings(preview.findings));
        }
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        self.remote_op(remote, true, access, |r| {
            let mut rejected: Option<String> = None;
            {
                let mut cb = git2::RemoteCallbacks::new();
                cb.push_update_reference(|_, status| {
                    if let Some(s) = status {
                        rejected = Some(s.to_string());
                    }
                    Ok(())
                });
                let mut opts = git2::PushOptions::new();
                opts.remote_callbacks(cb);
                r.push(&[refspec.as_str()], Some(&mut opts)).map_err(|e| {
                    if e.message().contains("non-fastforwardable")
                        || e.code() == git2::ErrorCode::NotFastForward
                    {
                        GitError::Invalid(
                            "the remote has commits you do not have; pull first".into(),
                        )
                    } else {
                        e.into()
                    }
                })?;
            }
            if let Some(reason) = rejected {
                return Err(GitError::Invalid(format!(
                    "the remote refused the push: {reason}"
                )));
            }
            Ok(())
        })?;
        // Record what the remote now has, and track it.
        if let Ok(tip) = self
            .git
            .find_branch(branch, BranchType::Local)
            .and_then(|b| b.get().peel_to_commit())
        {
            self.git.reference(
                &format!("refs/remotes/{remote}/{branch}"),
                tip.id(),
                true,
                "push",
            )?;
        }
        if let Ok(mut b) = self.git.find_branch(branch, BranchType::Local) {
            b.set_upstream(Some(&format!("{remote}/{branch}")))?;
        }
        Ok(())
    }
}
