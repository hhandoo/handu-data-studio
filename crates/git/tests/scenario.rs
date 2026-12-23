//! Version control end to end against a local bare repository: two people
//! share a project, edit it, merge, resolve a conflict and stash, while the
//! scanner and the network policy guard what leaves the machine.

use std::fs;
use std::path::Path;

use hds_core::NetworkPolicy;
use hds_core::network::NetworkSettings;
use hds_git::*;

fn access(offline: bool) -> SyncAccess {
    SyncAccess {
        policy: NetworkPolicy::new(NetworkSettings {
            offline_mode: offline,
            ..Default::default()
        }),
        token: None,
        token_host: None,
        roots: Roots::Platform,
        local_remotes: Vec::new(),
    }
}

/// A checked-out file's text with line endings as committed. Git for Windows
/// sets `core.autocrlf=true` in its system configuration, which libgit2
/// reads, so a checkout there writes CRLF (HDS-106).
fn read_text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path)
        .expect("read")
        .replace("\r\n", "\n")
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).expect("dir");
    }
    fs::write(p, text).expect("write");
}

fn notebook(cells: &[(&str, &str)]) -> String {
    let cells: Vec<_> = cells
        .iter()
        .map(|(id, src)| {
            serde_json::json!({"id": id, "cell_type": "code", "metadata": {}, "source": src, "outputs": [], "execution_count": null})
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    }))
    .expect("json")
}

fn paths(s: &[FileStatus]) -> Vec<(&str, Option<Change>, Option<Change>)> {
    s.iter()
        .map(|f| (f.path.as_str(), f.staged, f.unstaged))
        .collect()
}

#[test]
fn two_people_share_a_project_through_a_bare_repository() {
    let dir = tempfile::tempdir().expect("tmp");
    let bare = dir.path().join("shared.git");
    git2::Repository::init_bare(&bare).expect("bare");
    let bare_url = bare.to_string_lossy().to_string();

    // Ada starts version control in her project.
    let ada_root = dir.path().join("ada/Sales.hdw");
    fs::create_dir_all(&ada_root).expect("dir");
    write(&ada_root, "project.json", "{\"name\": \"Sales\"}\n");
    write(&ada_root, "metadata.sqlite", "local only");
    write(&ada_root, "models/sales.json", "{\"tables\": []}\n");
    write(
        &ada_root,
        "notebooks/explore.ipynb",
        &notebook(&[("c1", "df = load()\n"), ("c2", "df.head()\n")]),
    );
    let ada = Repository::init(&ada_root, "main").expect("init");
    assert!(ada_root.join(".gitignore").exists());
    let head = ada.head().expect("head");
    assert_eq!((head.branch.as_deref(), head.commit), (Some("main"), None));
    // The project database is ignored by default.
    let st = ada.status().expect("status");
    assert!(st.iter().all(|f| f.path != "metadata.sqlite"), "{st:?}");
    assert!(st.iter().all(|f| f.unstaged == Some(Change::Untracked)));

    // No identity yet: the commit is refused with a clear message.
    ada.stage_all().expect("stage");
    if ada.identity().is_none() {
        let e = ada.commit("First", false).expect_err("no identity");
        assert!(e.to_string().contains("name and email"), "{e}");
    }
    ada.set_identity("Ada", "ada@example.com")
        .expect("identity");
    assert!(ada.commit("  ", false).is_err());
    let first = ada
        .commit("Start the sales project", false)
        .expect("commit");
    assert_eq!(first.author, "Ada");
    assert!(ada.status().expect("status").is_empty());
    assert!(
        matches!(ada.commit("again", false), Err(GitError::Invalid(m)) if m.contains("nothing is staged"))
    );

    // Push to the shared repository, after reviewing what goes.
    ada.add_remote("origin", &bare_url).expect("remote");
    assert!(ada.remotes().expect("remotes")[0].local);
    let preview = ada.push_preview("origin", "main").expect("preview");
    assert!(preview.new_branch);
    assert_eq!(preview.commits.len(), 1);
    assert_eq!(
        preview
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec![
            ".gitignore",
            "models/sales.json",
            "notebooks/explore.ipynb",
            "project.json"
        ]
    );
    assert!(preview.findings.is_empty());
    // Offline mode does not stop a push to a folder on this computer.
    ada.push(
        "origin",
        "main",
        false,
        &access(true).trust_local_remote(&bare_url),
    )
    .expect("push");
    let h = ada.head().expect("head");
    assert_eq!(
        (h.upstream.as_deref(), h.ahead, h.behind),
        (Some("origin/main"), 0, 0)
    );

    // Grace clones it and changes the notebook.
    let grace_root = dir.path().join("grace/Sales.hdw");
    let grace = Repository::clone_from(&bare_url, &grace_root, &access(false)).expect("clone");
    grace
        .set_identity("Grace", "grace@example.com")
        .expect("identity");
    write(
        &grace_root,
        "notebooks/explore.ipynb",
        &notebook(&[
            ("c1", "df = load()\n"),
            ("c2", "df.tail()\n"),
            ("c3", "plot(df)\n"),
        ]),
    );
    let st = grace.status().expect("status");
    assert_eq!(
        paths(&st),
        vec![("notebooks/explore.ipynb", None, Some(Change::Modified))]
    );
    let FileDiff::Notebook { cells, .. } = grace
        .diff_file("notebooks/explore.ipynb", false)
        .expect("diff")
    else {
        panic!("a notebook diff")
    };
    let status: Vec<_> = cells.iter().map(|c| c.status.clone()).collect();
    assert_eq!(
        status,
        vec![
            CellStatus::Unchanged,
            CellStatus::Modified,
            CellStatus::Added
        ]
    );
    grace
        .stage(&["notebooks/explore.ipynb".into()])
        .expect("stage");
    assert!(matches!(
        grace
            .diff_file("notebooks/explore.ipynb", true)
            .expect("diff"),
        FileDiff::Notebook { .. }
    ));
    let second = grace
        .commit("Look at the tail and plot", false)
        .expect("commit");
    grace
        .push(
            "origin",
            "main",
            false,
            &access(false).trust_local_remote(&bare_url),
        )
        .expect("push");

    // Ada pulls: a fast-forward, and the history shows the notebook change.
    let pulled = ada
        .pull("origin", &access(false).trust_local_remote(&bare_url))
        .expect("pull");
    assert_eq!(
        pulled.merge,
        MergeOutcome::FastForward {
            commit: second.id.clone()
        }
    );
    let log = ada.log(None, 0, 10).expect("log");
    assert_eq!(
        log.iter().map(|c| c.summary.as_str()).collect::<Vec<_>>(),
        vec!["Look at the tail and plot", "Start the sales project"]
    );
    assert_eq!(
        ada.commit_files(&second.id).expect("files")[0].change,
        Change::Modified
    );
    assert!(matches!(
        ada.commit_diff(&second.id, "notebooks/explore.ipynb")
            .expect("diff"),
        FileDiff::Notebook { .. }
    ));

    // Both change the same model line: Ada's push is refused until she pulls,
    // and the pull stops with a conflict she resolves.
    write(
        &grace_root,
        "models/sales.json",
        "{\"tables\": [\"orders\"]}\n",
    );
    grace.stage(&["models/sales.json".into()]).expect("stage");
    grace.commit("Add orders", false).expect("commit");
    grace
        .push(
            "origin",
            "main",
            false,
            &access(false).trust_local_remote(&bare_url),
        )
        .expect("push");

    write(
        &ada_root,
        "models/sales.json",
        "{\"tables\": [\"customers\"]}\n",
    );
    ada.stage(&["models/sales.json".into()]).expect("stage");
    ada.commit("Add customers", false).expect("commit");
    let e = ada
        .push(
            "origin",
            "main",
            false,
            &access(false).trust_local_remote(&bare_url),
        )
        .expect_err("behind");
    assert!(
        e.to_string().contains("pull first") || e.to_string().contains("refused"),
        "{e}"
    );
    let pulled = ada
        .pull("origin", &access(false).trust_local_remote(&bare_url))
        .expect("pull");
    let MergeOutcome::Conflicts { paths } = pulled.merge else {
        panic!("a conflict, got {pulled:?}")
    };
    assert_eq!(paths, vec!["models/sales.json".to_string()]);
    assert_eq!(ada.head().expect("head").state, "merge");
    let st = ada.status().expect("status");
    assert!(
        st.iter()
            .any(|f| f.path == "models/sales.json" && f.conflicted)
    );
    let v = ada.conflict("models/sales.json").expect("versions");
    assert!(v.ours.as_deref().is_some_and(|t| t.contains("customers")));
    assert!(v.theirs.as_deref().is_some_and(|t| t.contains("orders")));
    assert!(ada.commit("too early", false).is_err());
    // Keeping the file with markers in it is refused.
    assert!(
        ada.resolve("models/sales.json", Resolution::Working)
            .is_err()
    );
    write(
        &ada_root,
        "models/sales.json",
        "{\"tables\": [\"customers\", \"orders\"]}\n",
    );
    ada.resolve("models/sales.json", Resolution::Working)
        .expect("resolve");
    let merge = ada
        .commit("Merge Grace's orders", false)
        .expect("merge commit");
    assert_eq!(merge.parents.len(), 2);
    assert_eq!(ada.head().expect("head").state, "clean");
    ada.push(
        "origin",
        "main",
        false,
        &access(false).trust_local_remote(&bare_url),
    )
    .expect("push after merge");

    // Grace takes theirs on the next conflict instead, then aborts another.
    let p = grace
        .pull("origin", &access(false).trust_local_remote(&bare_url))
        .expect("pull");
    assert!(matches!(p.merge, MergeOutcome::FastForward { .. }));
    assert_eq!(
        read_text(grace_root.join("models/sales.json")),
        "{\"tables\": [\"customers\", \"orders\"]}\n"
    );

    // Branches: a feature branch merged back with a merge commit.
    grace
        .create_branch("feature/cleanup", None, true)
        .expect("branch");
    assert!(grace.create_branch("feature/cleanup", None, false).is_err());
    assert!(grace.create_branch("bad name..", None, false).is_err());
    write(&grace_root, "queries/top.sql", "select 1;\n");
    grace.stage(&["queries/top.sql".into()]).expect("stage");
    grace.commit("Add a query", false).expect("commit");
    grace.checkout("main").expect("checkout main");
    assert!(!grace_root.join("queries/top.sql").exists());
    write(&grace_root, "README.md", "Sales\n");
    grace.stage(&["README.md".into()]).expect("stage");
    grace.commit("Readme", false).expect("commit");
    let e = grace
        .delete_branch("feature/cleanup", false)
        .expect_err("unmerged");
    assert!(e.to_string().contains("not on the current branch"), "{e}");
    assert!(matches!(
        grace.merge("feature/cleanup").expect("merge"),
        MergeOutcome::Merged { .. }
    ));
    assert!(grace_root.join("queries/top.sql").exists());
    grace
        .delete_branch("feature/cleanup", false)
        .expect("delete merged");
    assert!(
        grace
            .branches()
            .expect("branches")
            .iter()
            .any(|b| b.remote && b.name == "origin/main")
    );

    // Abort: a conflicting merge is given up and the files are as before.
    grace
        .create_branch("other", Some("HEAD~2"), false)
        .expect("branch");
    grace.checkout("other").expect("checkout");
    write(&grace_root, "README.md", "Other\n");
    grace.stage(&["README.md".into()]).expect("stage");
    grace.commit("Other readme", false).expect("commit");
    grace.checkout("main").expect("main");
    assert!(matches!(
        grace.merge("other").expect("merge"),
        MergeOutcome::Conflicts { .. }
    ));
    grace.abort_merge().expect("abort");
    assert_eq!(read_text(grace_root.join("README.md")), "Sales\n");
    assert_eq!(grace.head().expect("head").state, "clean");
}

#[test]
fn stashes_discards_and_unstaging() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("P.hdw");
    fs::create_dir_all(&root).expect("dir");
    write(&root, "a.sql", "select 1;\n");
    let mut repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.com")
        .expect("identity");
    repo.stage_all().expect("stage");
    repo.commit("First", false).expect("commit");

    write(&root, "a.sql", "select 2;\n");
    write(&root, "b.sql", "select 3;\n");
    repo.stage(&["a.sql".into()]).expect("stage");
    let FileDiff::Text { added, removed, .. } = repo.diff_file("a.sql", true).expect("diff") else {
        panic!("text")
    };
    assert_eq!((added, removed), (1, 1));
    repo.unstage(&["a.sql".into()]).expect("unstage");
    assert_eq!(
        paths(&repo.status().expect("status")),
        vec![
            ("a.sql", None, Some(Change::Modified)),
            ("b.sql", None, Some(Change::Untracked))
        ]
    );

    // Discard never deletes untracked files.
    assert!(repo.discard(&["b.sql".into()]).is_err());
    assert!(repo.discard(&["../outside".into()]).is_err());

    repo.stash_save("work in progress", true).expect("stash");
    assert!(repo.status().expect("status").is_empty());
    let stashes = repo.stashes().expect("list");
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.contains("work in progress"));
    repo.stash_apply(0, true).expect("pop");
    assert!(repo.stashes().expect("list").is_empty());
    assert_eq!(read_text(root.join("a.sql")), "select 2;\n");
    assert!(root.join("b.sql").exists());

    // Two stashes: the newer is index 0; dropping it keeps the older.
    write(&root, "a.sql", "select 4;\n");
    repo.stash_save("first", false).expect("stash");
    write(&root, "a.sql", "select 5;\n");
    repo.stash_save("second", false).expect("stash");
    let list = repo.stashes().expect("list");
    assert_eq!(list.len(), 2);
    assert!(list[0].message.contains("second"));
    repo.stash_drop(0).expect("drop");
    let list = repo.stashes().expect("list");
    assert_eq!(list.len(), 1);
    assert!(list[0].message.contains("first"));
    repo.stash_apply(0, false).expect("apply keeps it");
    assert_eq!(repo.stashes().expect("list").len(), 1);
    assert_eq!(read_text(root.join("a.sql")), "select 4;\n");
    assert!(repo.stash_drop(5).is_err());

    repo.discard(&["a.sql".into()]).expect("discard");
    assert_eq!(read_text(root.join("a.sql")), "select 1;\n");
    assert!(
        matches!(repo.stash_save("", false), Err(GitError::Invalid(m)) if m.contains("no changes"))
    );
}

#[test]
fn the_scanner_stops_secrets_at_commit_and_push() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("P.hdw");
    fs::create_dir_all(&root).expect("dir");
    let repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.com")
        .expect("identity");
    write(&root, "keys/deploy.key", "secret");
    write(
        &root,
        "config.yaml",
        &format!("token: ghp_{}\n", "x".repeat(36)),
    );
    repo.stage(&["keys/deploy.key".into(), "config.yaml".into()])
        .expect("stage");
    let Err(GitError::Findings(f)) = repo.commit("Add config", true) else {
        panic!("blocked")
    };
    assert_eq!(f.len(), 2);
    assert!(f.iter().all(|x| x.blocking));
    assert!(f.iter().all(|x| !x.message.contains("ghp_")));

    // A warning needs confirmation.
    repo.unstage(&["keys/deploy.key".into(), "config.yaml".into()])
        .expect("unstage");
    write(&root, "conn.txt", "postgres://bob:pw123456@db/x\n");
    repo.stage(&["conn.txt".into()]).expect("stage");
    let Err(GitError::Findings(f)) = repo.commit("Add conn", false) else {
        panic!("warned")
    };
    assert!(!f[0].blocking);
    repo.commit("Add conn", true).expect("accepted");

    // The push review shows the same warning, and the push needs it accepted.
    let bare = dir.path().join("b.git");
    git2::Repository::init_bare(&bare).expect("bare");
    repo.add_remote("origin", &bare.to_string_lossy())
        .expect("remote");
    let preview = repo.push_preview("origin", "main").expect("preview");
    assert_eq!(preview.findings.len(), 1);
    assert!(matches!(
        repo.push(
            "origin",
            "main",
            false,
            &access(false).trust_local_remote(&bare.to_string_lossy())
        ),
        Err(GitError::Findings(_))
    ));
    repo.push(
        "origin",
        "main",
        true,
        &access(false).trust_local_remote(&bare.to_string_lossy()),
    )
    .expect("push");
}

#[test]
fn remote_addresses_and_the_network_policy() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("P.hdw");
    fs::create_dir_all(&root).expect("dir");
    let repo = Repository::init(&root, "main").expect("init");
    for (url, why) in [
        ("http://example.com/r.git", "plain HTTP"),
        ("git@github.com:a/b.git", "SSH"),
        ("https://bob:secret@example.com/r.git", "password"),
    ] {
        let e = repo.add_remote("x", url).expect_err(url);
        assert!(e.to_string().contains(why), "{url}: {e}");
    }
    // Offline mode stops an https fetch before any connection is made.
    repo.add_remote("origin", "https://git.invalid/r.git")
        .expect("remote");
    assert!(!repo.remotes().expect("remotes")[0].local);
    let e = repo.fetch("origin", &access(true)).expect_err("offline");
    assert!(matches!(e, GitError::Network(_)), "{e:?}");
    assert!(e.to_string().contains("offline mode"), "{e}");
    let e = Repository::clone_from(
        "https://git.invalid/r.git",
        &dir.path().join("c"),
        &access(true),
    )
    .expect_err("offline clone");
    assert!(e.to_string().contains("offline mode"), "{e}");
    // A repository in a parent folder is not used.
    let inner = root.join("sub");
    fs::create_dir_all(&inner).expect("dir");
    assert!(matches!(
        Repository::open(&inner),
        Err(GitError::NotARepository)
    ));
}

#[cfg(unix)]
#[test]
fn repository_hooks_never_run() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("P.hdw");
    fs::create_dir_all(&root).expect("dir");
    let repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.com")
        .expect("identity");
    let marker = dir.path().join("hook-ran");
    for hook in [
        "pre-commit",
        "commit-msg",
        "post-commit",
        "pre-push",
        "post-checkout",
        "post-merge",
    ] {
        let p = root.join(".git/hooks").join(hook);
        fs::write(
            &p,
            format!("#!/bin/sh\necho {hook} >> '{}'\n", marker.display()),
        )
        .expect("hook");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    write(&root, "a.sql", "select 1;\n");
    repo.stage_all().expect("stage");
    repo.commit("First", false).expect("commit");
    repo.create_branch("b", None, true).expect("branch");
    repo.checkout("main").expect("checkout");
    repo.merge("b").expect("merge");
    let bare = dir.path().join("b.git");
    git2::Repository::init_bare(&bare).expect("bare");
    repo.add_remote("origin", &bare.to_string_lossy())
        .expect("remote");
    repo.push(
        "origin",
        "main",
        false,
        &access(false).trust_local_remote(&bare.to_string_lossy()),
    )
    .expect("push");
    assert!(!marker.exists(), "a hook ran");
}

#[test]
fn a_commit_exports_the_folders_it_holds() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("p");
    fs::create_dir_all(&root).expect("dir");
    let repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.invalid")
        .expect("who");
    write(&root, "pipelines/a.json", "{\"v\":1}");
    write(&root, "scripts/nested/s.py", "print(1)");
    write(&root, "secret.txt", "not exported");
    repo.stage_all().expect("stage");
    let first = repo.commit("first", false).expect("commit");
    write(&root, "pipelines/a.json", "{\"v\":2}");
    repo.stage_all().expect("stage");
    repo.commit("second", false).expect("commit");

    let out = dir.path().join("out");
    let got = repo
        .export_commit(&first.short_id, &["pipelines", "scripts", "recipes"], &out)
        .expect("export");
    assert_eq!(got.id, first.id);
    assert_eq!(
        fs::read_to_string(out.join("pipelines/a.json")).expect("read"),
        "{\"v\":1}"
    );
    assert_eq!(
        fs::read_to_string(out.join("scripts/nested/s.py")).expect("read"),
        "print(1)"
    );
    assert!(!out.join("secret.txt").exists(), "only the named folders");
    assert!(
        !out.join("recipes").exists(),
        "a folder the commit lacks is skipped"
    );

    for bad in ["", "-x", "0000000000000000000000000000000000000000", "nope"] {
        let e = repo
            .export_commit(bad, &["pipelines"], &out)
            .expect_err(bad);
        assert!(matches!(e, GitError::Invalid(_)), "{bad}: {e}");
    }
}
