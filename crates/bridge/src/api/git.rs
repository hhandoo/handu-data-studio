//! Source control for the open project (Phase 8): status, diffs, commits,
//! branches, merges, stashes, remotes and sync with a review before push.
//!
//! The repository is the open project's folder. Network use (HTTPS remotes)
//! happens only inside the sync functions the person calls, and each request
//! asks the network policy for `GitSync`, which offline mode refuses. Tokens
//! for HTTPS hosts live in the OS vault or the encrypted credential file and
//! are never logged or returned. Remote addresses are not logged either.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use hds_credentials::{CredentialError, CredentialRef, Secret};
use hds_git::{
    CellDiff, CellStatus, Change, CommitInfo, FileDiff, Finding, GitError, Hunk, MergeOutcome,
    Repository, Resolution, Roots, SyncAccess,
};
use serde::{Deserialize, Serialize};

use crate::api::connections::{file_vault, store_for};
use crate::state::{self, AppState};

/// Preference key: HTTPS host → where its token is kept.
const PREF_GIT_TOKENS: &str = "git_tokens";

/// Preference key: project folder → remotes that are folders on this
/// computer which the person added or cloned from in the app. Only those are
/// synced with: a local remote that a shared project's own `.git/config`
/// names could be another of the person's repositories (F31).
const PREF_GIT_LOCAL_REMOTES: &str = "git_local_remotes";

fn project_key(root: &std::path::Path) -> String {
    std::fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .display()
        .to_string()
}

fn local_remotes(st: &AppState) -> Result<BTreeMap<String, std::collections::BTreeSet<String>>> {
    Ok(st
        .store
        .lock()
        .get_pref(PREF_GIT_LOCAL_REMOTES)?
        .unwrap_or_default())
}

/// Remember that the person chose the folder `url` as a remote of the
/// project in `root`.
fn trust_local_remote(root: &std::path::Path, url: &str) -> Result<()> {
    if !hds_git::is_local_url(url) {
        return Ok(());
    }
    let st = state::get()?;
    let mut all = local_remotes(st)?;
    all.entry(project_key(root))
        .or_default()
        .insert(url.trim().to_string());
    st.store.lock().set_pref(PREF_GIT_LOCAL_REMOTES, &all)?;
    Ok(())
}

pub struct GitStatusDto {
    /// The open project's folder is a Git repository.
    pub is_repository: bool,
    pub root: String,
    pub branch: Option<String>,
    pub head_commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// `clean`, `merge`, `rebase`…
    pub state: String,
    pub identity_name: Option<String>,
    pub identity_email: Option<String>,
    pub files: Vec<GitFileDto>,
    pub remotes: Vec<GitRemoteDto>,
}

pub struct GitFileDto {
    pub path: String,
    /// `added`, `modified`, `deleted`, `renamed`, `type_changed`, `untracked`.
    pub staged: Option<String>,
    pub unstaged: Option<String>,
    pub conflicted: bool,
}

pub struct GitRemoteDto {
    pub name: String,
    pub url: String,
    pub local: bool,
    /// A token is saved for this remote's host.
    pub has_token: bool,
}

pub struct GitDiffLineDto {
    /// `+`, `-` or ` `.
    pub kind: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

pub struct GitHunkDto {
    pub header: String,
    pub lines: Vec<GitDiffLineDto>,
}

pub struct GitCellDto {
    /// `added`, `removed`, `modified`, `unchanged`.
    pub status: String,
    pub old_index: Option<u32>,
    pub new_index: Option<u32>,
    pub cell_type: String,
    pub hunks: Vec<GitHunkDto>,
    pub outputs_changed: bool,
}

pub struct GitDiffDto {
    /// `text`, `notebook`, `binary` or `too_large`.
    pub kind: String,
    pub hunks: Vec<GitHunkDto>,
    pub added: u32,
    pub removed: u32,
    pub cells: Vec<GitCellDto>,
    pub metadata_changed: bool,
    pub old_size: u64,
    pub new_size: u64,
}

pub struct GitFindingDto {
    pub path: String,
    pub line: Option<u32>,
    pub rule: String,
    pub message: String,
    pub blocking: bool,
}

pub struct GitCommitDto {
    pub id: String,
    pub short_id: String,
    pub summary: String,
    pub message: String,
    pub author: String,
    pub email: String,
    pub time: String,
    pub parents: Vec<String>,
}

/// A commit, or the findings that stopped it.
pub struct GitCommitResultDto {
    pub commit: Option<GitCommitDto>,
    pub findings: Vec<GitFindingDto>,
}

pub struct GitChangedFileDto {
    pub path: String,
    pub change: String,
}

pub struct GitBranchDto {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    pub commit: String,
    pub summary: String,
    pub time: String,
}

pub struct GitMergeDto {
    /// `up_to_date`, `fast_forward`, `merged` or `conflicts`.
    pub outcome: String,
    pub commit: Option<String>,
    pub conflicts: Vec<String>,
}

pub struct GitConflictDto {
    pub path: String,
    pub ancestor: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub binary: bool,
}

pub struct GitStashDto {
    pub index: u32,
    pub message: String,
    pub commit: String,
}

/// What a push would send: the transmission review.
pub struct GitPushPreviewDto {
    pub remote: String,
    pub url: String,
    pub branch: String,
    pub new_branch: bool,
    pub commits: Vec<GitCommitDto>,
    pub files: Vec<GitChangedFileDto>,
    pub findings: Vec<GitFindingDto>,
    /// Commits on the remote that are not here (the push would be refused).
    pub behind: u32,
    /// Offline mode is on: the push cannot run.
    pub blocked_offline: bool,
}

pub struct GitPushResultDto {
    pub pushed: bool,
    pub findings: Vec<GitFindingDto>,
}

// ---- conversions ----------------------------------------------------------------------

fn change(c: Change) -> String {
    match c {
        Change::Added => "added",
        Change::Modified => "modified",
        Change::Deleted => "deleted",
        Change::Renamed => "renamed",
        Change::TypeChanged => "type_changed",
        Change::Untracked => "untracked",
    }
    .into()
}

fn hunks(h: Vec<Hunk>) -> Vec<GitHunkDto> {
    h.into_iter()
        .map(|h| GitHunkDto {
            header: h.header,
            lines: h
                .lines
                .into_iter()
                .map(|l| GitDiffLineDto {
                    kind: l.kind.to_string(),
                    old_line: l.old_line,
                    new_line: l.new_line,
                    text: l.text,
                })
                .collect(),
        })
        .collect()
}

fn cell(c: CellDiff) -> GitCellDto {
    GitCellDto {
        status: match c.status {
            CellStatus::Added => "added",
            CellStatus::Removed => "removed",
            CellStatus::Modified => "modified",
            CellStatus::Unchanged => "unchanged",
        }
        .into(),
        old_index: c.old_index,
        new_index: c.new_index,
        cell_type: c.cell_type,
        hunks: hunks(c.hunks),
        outputs_changed: c.outputs_changed,
    }
}

fn diff(d: FileDiff) -> GitDiffDto {
    let mut out = GitDiffDto {
        kind: String::new(),
        hunks: vec![],
        added: 0,
        removed: 0,
        cells: vec![],
        metadata_changed: false,
        old_size: 0,
        new_size: 0,
    };
    match d {
        FileDiff::Text {
            hunks: h,
            added,
            removed,
        } => {
            out.kind = "text".into();
            out.hunks = hunks(h);
            out.added = added;
            out.removed = removed;
        }
        FileDiff::Notebook {
            cells,
            metadata_changed,
        } => {
            out.kind = "notebook".into();
            out.cells = cells.into_iter().map(cell).collect();
            out.metadata_changed = metadata_changed;
        }
        FileDiff::Binary { old_size, new_size } => {
            out.kind = "binary".into();
            out.old_size = old_size;
            out.new_size = new_size;
        }
        FileDiff::TooLarge { old_size, new_size } => {
            out.kind = "too_large".into();
            out.old_size = old_size;
            out.new_size = new_size;
        }
    }
    out
}

fn finding(f: Finding) -> GitFindingDto {
    GitFindingDto {
        path: f.path,
        line: f.line,
        rule: f.rule,
        message: f.message,
        blocking: f.blocking,
    }
}

fn commit_dto(c: CommitInfo) -> GitCommitDto {
    GitCommitDto {
        id: c.id,
        short_id: c.short_id,
        summary: c.summary,
        message: c.message,
        author: c.author,
        email: c.email,
        time: c.time.to_rfc3339(),
        parents: c.parents,
    }
}

fn merge_dto(m: MergeOutcome) -> GitMergeDto {
    match m {
        MergeOutcome::UpToDate => GitMergeDto {
            outcome: "up_to_date".into(),
            commit: None,
            conflicts: vec![],
        },
        MergeOutcome::FastForward { commit } => GitMergeDto {
            outcome: "fast_forward".into(),
            commit: Some(commit),
            conflicts: vec![],
        },
        MergeOutcome::Merged { commit } => GitMergeDto {
            outcome: "merged".into(),
            commit: Some(commit),
            conflicts: vec![],
        },
        MergeOutcome::Conflicts { paths } => GitMergeDto {
            outcome: "conflicts".into(),
            commit: None,
            conflicts: paths,
        },
    }
}

fn err(e: GitError) -> anyhow::Error {
    anyhow!("{e}")
}

// ---- repository and access ------------------------------------------------------------

fn project_root() -> Result<PathBuf> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to use source control")?;
    Ok(p.root().to_path_buf())
}

fn repo() -> Result<Repository> {
    let root = project_root()?;
    Repository::open(&root).map_err(|e| match e {
        GitError::NotARepository => {
            anyhow!("this project is not under version control yet; start it in Source Control")
        }
        other => err(other),
    })
}

/// `https://user@Host:443/x` → `host` (see [`hds_git::url_host`]).
fn host_of(url: &str) -> Option<String> {
    hds_git::url_host(url)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TokenEntry {
    credential_ref: String,
    store: String,
}

fn token_entries(st: &AppState) -> Result<BTreeMap<String, TokenEntry>> {
    Ok(st
        .store
        .lock()
        .get_pref(PREF_GIT_TOKENS)?
        .unwrap_or_default())
}

fn token_for(st: &AppState, url: &str) -> Result<Option<String>> {
    let Some(host) = host_of(url) else {
        return Ok(None);
    };
    let Some(entry) = token_entries(st)?.remove(&host) else {
        return Ok(None);
    };
    let key = CredentialRef::from_raw(entry.credential_ref);
    let got = match entry.store.as_str() {
        "file" => match file_vault(st)? {
            Some(v) if !v.is_unlocked() => bail!(
                "the token for {host} is in the encrypted credential file; unlock it in the Connection Manager first"
            ),
            Some(v) => hds_credentials::SecretStore::get(v.as_ref(), &key),
            None => Err(CredentialError::NotFound),
        },
        kind => store_for(st, kind)?.get(&key),
    };
    match got {
        Ok(s) => Ok(Some(s.expose().to_string())),
        Err(CredentialError::NotFound) => Ok(None),
        Err(e) => Err(anyhow!("could not read the token for {host}: {e}")),
    }
}

/// Access for syncing with `url`: the token saved for its host, which the
/// transport then sends to that host only.
fn access_for(url: &str) -> Result<SyncAccess> {
    let st = state::get()?;
    Ok(SyncAccess::for_url(
        st.policy.clone(),
        token_for(st, url)?,
        url,
        Roots::Platform,
    ))
}

/// [`access_for`] for a remote of the open project, with the folders on
/// this computer the person chose as its remotes.
fn project_access_for(r: &Repository, url: &str) -> Result<SyncAccess> {
    let mut access = access_for(url)?;
    if let Some(trusted) = local_remotes(state::get()?)?.remove(&project_key(r.root())) {
        access.local_remotes.extend(trusted);
    }
    Ok(access)
}

fn remote_url(r: &Repository, remote: &str) -> Result<String> {
    r.remotes()
        .map_err(err)?
        .into_iter()
        .find(|x| x.name == remote)
        .map(|x| x.url)
        .ok_or_else(|| anyhow!("there is no remote named `{remote}`"))
}

// ---- status and setup -----------------------------------------------------------------

/// Version control state of the open project.
pub fn git_status() -> Result<GitStatusDto> {
    let st = state::get()?;
    let root = project_root()?;
    let Ok(r) = Repository::open(&root) else {
        return Ok(GitStatusDto {
            is_repository: false,
            root: root.display().to_string(),
            branch: None,
            head_commit: None,
            upstream: None,
            ahead: 0,
            behind: 0,
            state: "none".into(),
            identity_name: None,
            identity_email: None,
            files: vec![],
            remotes: vec![],
        });
    };
    let head = r.head().map_err(err)?;
    let identity = r.identity();
    let tokens = token_entries(st)?;
    Ok(GitStatusDto {
        is_repository: true,
        root: root.display().to_string(),
        branch: head.branch,
        head_commit: head.commit,
        upstream: head.upstream,
        ahead: head.ahead,
        behind: head.behind,
        state: head.state,
        identity_name: identity.as_ref().map(|i| i.0.clone()),
        identity_email: identity.map(|i| i.1),
        files: r
            .status()
            .map_err(err)?
            .into_iter()
            .map(|f| GitFileDto {
                path: f.path,
                staged: f.staged.map(change),
                unstaged: f.unstaged.map(change),
                conflicted: f.conflicted,
            })
            .collect(),
        remotes: r
            .remotes()
            .map_err(err)?
            .into_iter()
            .map(|x| GitRemoteDto {
                has_token: host_of(&x.url).is_some_and(|h| tokens.contains_key(&h)),
                name: x.name,
                url: x.url,
                local: x.local,
            })
            .collect(),
    })
}

/// Start version control in the open project (writes a `.gitignore` that
/// keeps local history, backups and secrets out, if there is none).
pub fn git_init(branch: String) -> Result<GitStatusDto> {
    let root = project_root()?;
    let branch = if branch.trim().is_empty() {
        "main".to_string()
    } else {
        branch.trim().to_string()
    };
    Repository::init(&root, &branch).map_err(err)?;
    tracing::info!("version control started for the open project");
    git_status()
}

/// Name and email for commits in this repository.
pub fn git_set_identity(name: String, email: String) -> Result<()> {
    repo()?.set_identity(&name, &email).map_err(err)
}

// ---- changes --------------------------------------------------------------------------

pub fn git_stage(paths: Vec<String>) -> Result<()> {
    repo()?.stage(&paths).map_err(err)
}

pub fn git_stage_all() -> Result<()> {
    repo()?.stage_all().map_err(err)
}

pub fn git_unstage(paths: Vec<String>) -> Result<()> {
    repo()?.unstage(&paths).map_err(err)
}

/// Throw away unstaged changes to tracked files (the UI confirms first).
/// Untracked files are never deleted.
pub fn git_discard(paths: Vec<String>) -> Result<()> {
    let target = format!("{} files", paths.len());
    crate::audit_log::record(
        "git",
        "discarded changes",
        &target,
        "",
        git_discard_unaudited(paths),
    )
}

fn git_discard_unaudited(paths: Vec<String>) -> Result<()> {
    repo()?.discard(&paths).map_err(err)
}

pub fn git_diff(path: String, staged: bool) -> Result<GitDiffDto> {
    Ok(diff(repo()?.diff_file(&path, staged).map_err(err)?))
}

/// What the secret scanner finds in the staged files.
pub fn git_scan_staged() -> Result<Vec<GitFindingDto>> {
    Ok(repo()?
        .scan_staged()
        .map_err(err)?
        .into_iter()
        .map(finding)
        .collect())
}

/// Commit the staged files. Blocking findings stop the commit; warnings stop
/// it unless `accept_warnings`. Either way the findings are returned.
pub fn git_commit(message: String, accept_warnings: bool) -> Result<GitCommitResultDto> {
    let detail = if accept_warnings {
        "secret-scan warnings accepted"
    } else {
        ""
    };
    crate::audit_log::record(
        "git",
        "committed",
        "",
        detail,
        git_commit_unaudited(message, accept_warnings),
    )
}

fn git_commit_unaudited(message: String, accept_warnings: bool) -> Result<GitCommitResultDto> {
    match repo()?.commit(&message, accept_warnings) {
        Ok(c) => Ok(GitCommitResultDto {
            commit: Some(commit_dto(c)),
            findings: vec![],
        }),
        Err(GitError::Findings(f)) => Ok(GitCommitResultDto {
            commit: None,
            findings: f.into_iter().map(finding).collect(),
        }),
        Err(e) => Err(err(e)),
    }
}

// ---- history --------------------------------------------------------------------------

pub fn git_log(rev: Option<String>, skip: u32, limit: u32) -> Result<Vec<GitCommitDto>> {
    Ok(repo()?
        .log(rev.as_deref(), skip as usize, limit.min(500) as usize)
        .map_err(err)?
        .into_iter()
        .map(commit_dto)
        .collect())
}

pub fn git_commit_files(id: String) -> Result<Vec<GitChangedFileDto>> {
    Ok(repo()?
        .commit_files(&id)
        .map_err(err)?
        .into_iter()
        .map(|f| GitChangedFileDto {
            path: f.path,
            change: change(f.change),
        })
        .collect())
}

pub fn git_commit_diff(id: String, path: String) -> Result<GitDiffDto> {
    Ok(diff(repo()?.commit_diff(&id, &path).map_err(err)?))
}

// ---- branches and merges --------------------------------------------------------------

pub fn git_branches() -> Result<Vec<GitBranchDto>> {
    Ok(repo()?
        .branches()
        .map_err(err)?
        .into_iter()
        .map(|b| GitBranchDto {
            name: b.name,
            remote: b.remote,
            current: b.current,
            upstream: b.upstream,
            commit: b.commit,
            summary: b.summary,
            time: b.time.to_rfc3339(),
        })
        .collect())
}

pub fn git_create_branch(name: String, from: Option<String>, checkout: bool) -> Result<()> {
    repo()?
        .create_branch(&name, from.as_deref(), checkout)
        .map_err(err)
}

/// Switch branch. Refused when it would overwrite uncommitted changes.
pub fn git_checkout(name: String) -> Result<()> {
    let target = name.clone();
    crate::audit_log::record(
        "git",
        "checked out",
        &target,
        "",
        git_checkout_unaudited(name),
    )
}

fn git_checkout_unaudited(name: String) -> Result<()> {
    repo()?.checkout(&name).map_err(err)
}

/// Delete a local branch. Unmerged branches need `force` (the UI confirms).
pub fn git_delete_branch(name: String, force: bool) -> Result<()> {
    let target = name.clone();
    let detail = if force { "forced" } else { "" };
    crate::audit_log::record(
        "git",
        "deleted a branch",
        &target,
        detail,
        git_delete_branch_unaudited(name, force),
    )
}

fn git_delete_branch_unaudited(name: String, force: bool) -> Result<()> {
    repo()?.delete_branch(&name, force).map_err(err)
}

pub fn git_merge(branch: String) -> Result<GitMergeDto> {
    let target = branch.clone();
    crate::audit_log::record("git", "merged", &target, "", git_merge_unaudited(branch))
}

fn git_merge_unaudited(branch: String) -> Result<GitMergeDto> {
    Ok(merge_dto(repo()?.merge(&branch).map_err(err)?))
}

pub fn git_conflict(path: String) -> Result<GitConflictDto> {
    let c = repo()?.conflict(&path).map_err(err)?;
    Ok(GitConflictDto {
        path: c.path,
        ancestor: c.ancestor,
        ours: c.ours,
        theirs: c.theirs,
        binary: c.binary,
    })
}

/// Resolve a conflict: `ours`, `theirs`, or `working` (the file as edited).
pub fn git_resolve(path: String, how: String) -> Result<()> {
    let target = path.clone();
    let detail = how.clone();
    crate::audit_log::record(
        "git",
        "resolved a conflict",
        &target,
        detail,
        git_resolve_unaudited(path, how),
    )
}

fn git_resolve_unaudited(path: String, how: String) -> Result<()> {
    let how = match how.as_str() {
        "ours" => Resolution::Ours,
        "theirs" => Resolution::Theirs,
        "working" => Resolution::Working,
        other => bail!("unknown resolution `{other}`"),
    };
    repo()?.resolve(&path, how).map_err(err)
}

/// Give up a merge in progress (the UI confirms: merged changes are lost).
pub fn git_abort_merge() -> Result<()> {
    crate::audit_log::record(
        "git",
        "aborted a merge",
        "",
        "",
        git_abort_merge_unaudited(),
    )
}

fn git_abort_merge_unaudited() -> Result<()> {
    repo()?.abort_merge().map_err(err)
}

// ---- stashes --------------------------------------------------------------------------

pub fn git_stashes() -> Result<Vec<GitStashDto>> {
    Ok(repo()?
        .stashes()
        .map_err(err)?
        .into_iter()
        .map(|s| GitStashDto {
            index: s.index as u32,
            message: s.message,
            commit: s.commit,
        })
        .collect())
}

pub fn git_stash_save(message: String, include_untracked: bool) -> Result<()> {
    repo()?.stash_save(&message, include_untracked).map_err(err)
}

pub fn git_stash_apply(index: u32, pop: bool) -> Result<()> {
    repo()?.stash_apply(index as usize, pop).map_err(err)
}

/// Delete a stash (the UI confirms).
pub fn git_stash_drop(index: u32) -> Result<()> {
    let target = format!("stash {index}");
    crate::audit_log::record(
        "git",
        "dropped a stash",
        &target,
        "",
        git_stash_drop_unaudited(index),
    )
}

fn git_stash_drop_unaudited(index: u32) -> Result<()> {
    repo()?.stash_drop(index as usize).map_err(err)
}

// ---- remotes and tokens ---------------------------------------------------------------

/// Add a remote: an `https://` address or a folder on this computer.
pub fn git_add_remote(name: String, url: String) -> Result<()> {
    let r = repo()?;
    r.add_remote(&name, &url).map_err(err)?;
    trust_local_remote(r.root(), &url)
}

pub fn git_remove_remote(name: String) -> Result<()> {
    let target = name.clone();
    crate::audit_log::record(
        "git",
        "removed a remote",
        &target,
        "",
        git_remove_remote_unaudited(name),
    )
}

fn git_remove_remote_unaudited(name: String) -> Result<()> {
    repo()?.remove_remote(&name).map_err(err)
}

/// Save a token for the HTTPS host of `url` in `store` (`os` or `file`),
/// replacing any earlier one. The token is never shown again.
pub fn git_set_token(url: String, token: String, store: String) -> Result<()> {
    let target = crate::audit_log::redact_url(&url);
    let detail = store.clone();
    crate::audit_log::record(
        "git",
        "saved an access token",
        &target,
        detail,
        git_set_token_unaudited(url, token, store),
    )
}

pub(crate) fn git_set_token_unaudited(url: String, token: String, store: String) -> Result<()> {
    let st = state::get()?;
    let host = host_of(&url).context("tokens are for https:// remotes")?;
    if token.trim().is_empty() {
        bail!("the token is empty");
    }
    let target = store_for(st, &store)?;
    let key = CredentialRef::generate();
    target.put(&key, &Secret::new(token.trim().to_string()))?;
    let mut entries = token_entries(st)?;
    let old = entries.insert(
        host.clone(),
        TokenEntry {
            credential_ref: key.as_str().to_string(),
            store,
        },
    );
    st.store.lock().set_pref(PREF_GIT_TOKENS, &entries)?;
    if let Some(old) = old {
        delete_token(st, &old);
    }
    tracing::info!("a Git token was saved");
    Ok(())
}

/// Forget the token for the HTTPS host of `url`.
pub fn git_forget_token(url: String) -> Result<()> {
    let target = crate::audit_log::redact_url(&url);
    crate::audit_log::record(
        "git",
        "removed an access token",
        &target,
        "",
        git_forget_token_unaudited(url),
    )
}

fn git_forget_token_unaudited(url: String) -> Result<()> {
    let st = state::get()?;
    let host = host_of(&url).context("tokens are for https:// remotes")?;
    let mut entries = token_entries(st)?;
    if let Some(old) = entries.remove(&host) {
        st.store.lock().set_pref(PREF_GIT_TOKENS, &entries)?;
        delete_token(st, &old);
    }
    Ok(())
}

fn delete_token(st: &AppState, e: &TokenEntry) {
    let key = CredentialRef::from_raw(e.credential_ref.clone());
    let res = store_for(st, &e.store).and_then(|s| Ok(s.delete(&key)?));
    if let Err(e) = res {
        tracing::warn!(error = %e, "could not remove an old Git token from the vault");
    }
}

// ---- sync -----------------------------------------------------------------------------

/// Copy a repository into `dest` (a new or empty folder). The caller opens
/// it as a project afterwards.
pub fn git_clone(url: String, dest: String) -> Result<String> {
    let target = crate::audit_log::redact_url(&url);
    crate::audit_log::record("git", "cloned", &target, "", git_clone_unaudited(url, dest))
}

fn git_clone_unaudited(url: String, dest: String) -> Result<String> {
    let access = access_for(&url)?;
    let dest = PathBuf::from(dest);
    let cloned = Repository::clone_from(&url, &dest, &access).map_err(err)?;
    trust_local_remote(cloned.root(), &url)?;
    tracing::info!("a repository was cloned");
    Ok(dest.display().to_string())
}

pub fn git_fetch(remote: String) -> Result<()> {
    let r = repo()?;
    let access = project_access_for(&r, &remote_url(&r, &remote)?)?;
    r.fetch(&remote, &access).map_err(err)
}

pub fn git_pull(remote: String) -> Result<GitMergeDto> {
    let target = remote.clone();
    crate::audit_log::record("git", "pulled", &target, "", git_pull_unaudited(remote))
}

fn git_pull_unaudited(remote: String) -> Result<GitMergeDto> {
    let r = repo()?;
    let access = project_access_for(&r, &remote_url(&r, &remote)?)?;
    let out = r.pull(&remote, &access).map_err(err)?;
    Ok(merge_dto(out.merge))
}

/// Everything a push would send, for the person to review first.
pub fn git_push_preview(remote: String, branch: String) -> Result<GitPushPreviewDto> {
    let st = state::get()?;
    let p = repo()?.push_preview(&remote, &branch).map_err(err)?;
    let blocked_offline = !hds_git::is_local_url(&p.url)
        && st.policy.check(hds_core::NetworkPurpose::GitSync).is_err();
    Ok(GitPushPreviewDto {
        remote: p.remote,
        url: p.url,
        branch: p.branch,
        new_branch: p.new_branch,
        commits: p.commits.into_iter().map(commit_dto).collect(),
        files: p
            .files
            .into_iter()
            .map(|f| GitChangedFileDto {
                path: f.path,
                change: change(f.change),
            })
            .collect(),
        findings: p.findings.into_iter().map(finding).collect(),
        behind: p.behind,
        blocked_offline,
    })
}

/// Push after the review. Findings stop it as for commits.
pub fn git_push(remote: String, branch: String, accept_warnings: bool) -> Result<GitPushResultDto> {
    let target = format!("{remote}/{branch}");
    let detail = if accept_warnings {
        "secret-scan warnings accepted"
    } else {
        ""
    };
    crate::audit_log::record(
        "git",
        "pushed",
        &target,
        detail,
        git_push_unaudited(remote, branch, accept_warnings),
    )
}

fn git_push_unaudited(
    remote: String,
    branch: String,
    accept_warnings: bool,
) -> Result<GitPushResultDto> {
    let r = repo()?;
    // The token is chosen by where the push goes, which can differ from
    // where fetches go (`pushurl`, `pushInsteadOf`).
    let access = project_access_for(&r, &r.push_url(&remote).map_err(err)?)?;
    match r.push(&remote, &branch, accept_warnings, &access) {
        Ok(()) => {
            tracing::info!("a Git push finished");
            Ok(GitPushResultDto {
                pushed: true,
                findings: vec![],
            })
        }
        Err(GitError::Findings(f)) => Ok(GitPushResultDto {
            pushed: false,
            findings: f.into_iter().map(finding).collect(),
        }),
        Err(e) => Err(err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn hosts_are_taken_from_https_urls_only() {
        assert_eq!(
            host_of("https://bob@GitHub.com/a/b.git").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            host_of("https://git.example.com:8443/r").as_deref(),
            Some("git.example.com:8443")
        );
        assert_eq!(host_of("/home/me/repo.git"), None);
        assert_eq!(host_of("http://example.com/r"), None);
    }
}

// ---- GitHub sign-in (device flow, ADR-0050) ---------------------------------------------

/// The OAuth app this build signs in with: set at build time by whoever
/// publishes the build (`HDS_GITHUB_OAUTH_CLIENT_ID`). A client id is not a
/// secret. Without one, sign-in is not offered.
const GITHUB_CLIENT_ID: Option<&str> = option_env!("HDS_GITHUB_OAUTH_CLIENT_ID");

/// What the person needs to sign in: enter `user_code` at `verification_uri`.
pub struct GithubSignInDto {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in_secs: u32,
    pub interval_secs: u32,
}

/// Where a sign-in stands: `pending`, `signed_in`, `denied` or `expired`,
/// and how long to wait before asking again.
pub struct GithubSignInPollDto {
    pub state: String,
    pub interval_secs: u32,
}

struct PendingSignIn {
    flow: hds_git::device::DeviceFlow,
    device_code: String,
    expires: std::time::Instant,
    interval: std::time::Duration,
}

static SIGN_IN: parking_lot::Mutex<Option<PendingSignIn>> = parking_lot::Mutex::new(None);

/// Whether this build can sign in to GitHub.
#[flutter_rust_bridge::frb(sync)]
pub fn git_github_sign_in_available() -> bool {
    GITHUB_CLIENT_ID.is_some_and(|c| !c.trim().is_empty())
}

/// Start signing in to GitHub. Replaces a sign-in already under way.
pub fn git_github_start_sign_in() -> Result<GithubSignInDto> {
    let client = GITHUB_CLIENT_ID.unwrap_or_default();
    start_sign_in_with(hds_git::device::GITHUB, client, Roots::Platform)
}

/// [`git_github_start_sign_in`] against another server: for tests.
#[flutter_rust_bridge::frb(ignore)]
pub fn start_sign_in_with(base: &str, client: &str, roots: Roots) -> Result<GithubSignInDto> {
    let st = state::get()?;
    let flow =
        hds_git::device::DeviceFlow::new(base, client, st.policy.clone(), roots).map_err(err)?;
    let code = flow.start().map_err(err)?;
    let dto = GithubSignInDto {
        user_code: code.user_code.clone(),
        verification_uri: code.verification_uri.clone(),
        expires_in_secs: code.expires_in.as_secs() as u32,
        interval_secs: code.interval.as_secs() as u32,
    };
    *SIGN_IN.lock() = Some(PendingSignIn {
        flow,
        device_code: code.device_code,
        expires: std::time::Instant::now() + code.expires_in,
        interval: code.interval,
    });
    Ok(dto)
}

/// Ask GitHub whether the code was entered. Once signed in, the token is
/// saved for `github.com` in `store` (`os` or `file`), as a pasted one is.
pub fn git_github_poll_sign_in(store: String) -> Result<GithubSignInPollDto> {
    // Checked before anything is sent: the token must be storable.
    let st = state::get()?;
    store_for(st, &store)?;
    let mut guard = SIGN_IN.lock();
    let Some(p) = guard.as_mut() else {
        bail!("start signing in first");
    };
    if std::time::Instant::now() >= p.expires {
        *guard = None;
        return Ok(poll_dto("expired", 0));
    }
    use hds_git::device::Poll;
    match p.flow.poll(&p.device_code) {
        Ok(Poll::Pending) => Ok(poll_dto("pending", p.interval.as_secs())),
        Ok(Poll::SlowDown(d)) => {
            p.interval = d;
            Ok(poll_dto("pending", d.as_secs()))
        }
        Ok(Poll::Denied) => {
            *guard = None;
            Ok(poll_dto("denied", 0))
        }
        Ok(Poll::Expired) => {
            *guard = None;
            Ok(poll_dto("expired", 0))
        }
        Ok(Poll::Token(token)) => {
            *guard = None;
            drop(guard);
            crate::audit_log::record(
                "git",
                "signed in to GitHub",
                "https://github.com/",
                store.clone(),
                git_set_token_unaudited("https://github.com/".into(), token, store),
            )?;
            Ok(poll_dto("signed_in", 0))
        }
        Err(e) => {
            *guard = None;
            Err(err(e))
        }
    }
}

fn poll_dto(state: &str, interval: u64) -> GithubSignInPollDto {
    GithubSignInPollDto {
        state: state.into(),
        interval_secs: interval as u32,
    }
}

/// Stop a sign-in under way (nothing is sent).
pub fn git_github_cancel_sign_in() {
    *SIGN_IN.lock() = None;
}
