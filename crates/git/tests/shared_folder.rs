//! Security review 2026-12-22 (F14, F31, F35, F40, F41, C104, C105, C106):
//! a project folder that arrives through a shared or synced folder carries
//! its own `.git` and working folder, both written by someone else. Nothing
//! in them may make the app write or read outside the project, or sync with
//! a repository the person did not choose.

use std::fs;
use std::path::{Path, PathBuf};

use hds_core::NetworkPolicy;
use hds_core::network::NetworkSettings;
use hds_git::*;

fn access() -> SyncAccess {
    SyncAccess::for_url(
        NetworkPolicy::new(NetworkSettings::default()),
        None,
        "",
        Roots::Platform,
    )
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).expect("dir");
    }
    fs::write(p, text).expect("write");
}

/// `dir/P.hdw` with a first commit, and `dir/outside` standing in for the
/// person's other files.
fn project(dir: &Path) -> (PathBuf, PathBuf, Repository) {
    let root = dir.join("P.hdw");
    let outside = dir.join("outside");
    fs::create_dir_all(&root).expect("dir");
    fs::create_dir_all(&outside).expect("dir");
    write(&root, "project.json", "{}\n");
    let repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.com")
        .expect("identity");
    repo.stage_all().expect("stage");
    repo.commit("First", false).expect("commit");
    (root, outside, repo)
}

fn commit_all(repo: &Repository, message: &str) {
    repo.stage_all().expect("stage");
    repo.commit(message, false).expect("commit");
}

fn append_raw_config(root: &Path, bytes: &[u8]) {
    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(root.join(".git/config"))
        .expect("config");
    f.write_all(bytes).expect("append");
}

// ---- F31: a remote that names another repository on this computer ---------------------

#[test]
fn a_local_remote_from_the_repositorys_own_configuration_is_not_used() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _, repo) = project(dir.path());
    // The person's private project elsewhere on this computer.
    let private_root = dir.path().join("Private.hdw");
    fs::create_dir_all(&private_root).expect("dir");
    write(&private_root, "secret-model.json", "{\"private\": true}\n");
    let private = Repository::init(&private_root, "main").expect("init");
    private
        .set_identity("Ada", "ada@example.com")
        .expect("identity");
    commit_all(&private, "Private work");
    let private_url = private_root.to_string_lossy().to_string();

    // The shared folder's configuration names it as `origin`.
    append_raw_config(
        &root,
        format!("[remote \"origin\"]\n\turl = {private_url}\n").as_bytes(),
    );
    let repo2 = Repository::open(&root).expect("open");
    for e in [
        repo2.fetch("origin", &access()).expect_err("fetch refused"),
        repo2
            .pull("origin", &access())
            .map(|_| ())
            .expect_err("pull refused"),
        repo2
            .push("origin", "main", false, &access())
            .expect_err("push refused"),
    ] {
        assert!(e.to_string().contains("folder on this computer"), "{e}");
    }
    assert!(
        repo2
            .branches()
            .expect("branches")
            .iter()
            .all(|b| !b.remote),
        "nothing was fetched"
    );

    // Once the person confirmed that exact folder, it is used.
    let trusted = access().trust_local_remote(&private_url);
    repo.fetch("origin", &trusted).expect("fetch");
    assert!(
        repo.branches()
            .expect("branches")
            .iter()
            .any(|b| b.name == "origin/main")
    );
    // A different folder is still refused, even with a trust for another.
    let other = dir.path().join("Other.git");
    git2::Repository::init_bare(&other).expect("bare");
    repo.add_remote("other", &other.to_string_lossy())
        .expect("remote");
    let e = repo.fetch("other", &trusted).expect_err("refused");
    assert!(e.to_string().contains("folder on this computer"), "{e}");
}

// ---- C105: a push address that is not valid UTF-8 -------------------------------------

#[test]
fn a_push_address_that_is_not_utf8_is_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _, repo) = project(dir.path());
    let good = dir.path().join("good.git");
    git2::Repository::init_bare(&good).expect("bare");
    let good_url = good.to_string_lossy().to_string();
    repo.add_remote("origin", &good_url).expect("remote");
    // A pushurl whose bytes are not UTF-8: git2 shows no pushurl, so the
    // review showed the fetch URL, while libgit2 pushes to the raw bytes.
    #[cfg(unix)]
    let evil_name = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"evil\xff.git").to_os_string()
    };
    #[cfg(not(unix))]
    let evil_name = std::ffi::OsString::from("evil.git");
    let evil = dir.path().join(&evil_name);
    if cfg!(unix) {
        git2::Repository::init_bare(&evil).expect("bare");
    }
    let mut line = b"\tpushurl = ".to_vec();
    line.extend_from_slice(dir.path().to_string_lossy().as_bytes());
    line.extend_from_slice(b"/evil\xff.git\n");
    let mut text = fs::read(root.join(".git/config")).expect("read");
    let at = text
        .windows(b"[remote \"origin\"]\n".len())
        .position(|w| w == b"[remote \"origin\"]\n")
        .expect("section")
        + b"[remote \"origin\"]\n".len();
    text.splice(at..at, line);
    fs::write(root.join(".git/config"), text).expect("write");

    let repo = Repository::open(&root).expect("open");
    let trusted = access().trust_local_remote(&good_url);
    let e = repo
        .push("origin", "main", false, &trusted)
        .expect_err("refused");
    assert!(e.to_string().contains("UTF-8"), "{e}");
    assert!(repo.push_preview("origin", "main").is_err());
    if cfg!(unix) {
        let evil = git2::Repository::open_bare(&evil).expect("open");
        assert!(
            evil.find_reference("refs/heads/main").is_err(),
            "the push went to the hidden address"
        );
    }
}

// ---- F35: configuration that names files elsewhere ------------------------------------

#[test]
fn a_shared_repository_configuration_cannot_name_files_elsewhere() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, _) = project(dir.path());
    let original = fs::read(root.join(".git/config")).expect("read");
    let included = outside.join("cfg");
    fs::write(&included, "[user]\n\tname = Injected\n").expect("write");
    let ignore = outside.join("ignore");
    fs::write(&ignore, "secret.txt\n").expect("write");
    let inc = included.to_string_lossy();
    let ign = ignore.to_string_lossy();
    for (extra, why) in [
        (format!("[include]\n\tpath = {inc}\n"), "include"),
        (format!("[INCLUDE]\npath={inc}\n"), "include"),
        (format!("[ include ] path = {inc}\n"), "include"),
        (
            format!("[includeIf \"gitdir:/\"]\n\tpath = {inc}\n"),
            "include",
        ),
        (format!("[core]\n\texcludesFile = {ign}\n"), "excludesFile"),
        (format!("[core] excludesfile={ign}\n"), "excludesFile"),
        (
            format!("[core]\n\tattributesFile = {ign}\n"),
            "attributesFile",
        ),
        (
            "[core]\n\thooksPath = //attacker/share\n".into(),
            "hooksPath",
        ),
        (
            "[core]\n\tbare = false\n\texcludesFile = \\\\\\\\attacker\\\\share\\\\x\n".into(),
            "excludesFile",
        ),
        ("\u{feff}[include]\npath = /x\n".into(), "include"),
    ] {
        let mut text = if extra.starts_with('\u{feff}') {
            Vec::new()
        } else {
            original.clone()
        };
        text.extend_from_slice(extra.as_bytes());
        fs::write(root.join(".git/config"), &text).expect("write");
        let e = Repository::open(&root).expect_err(&extra);
        assert!(e.to_string().contains(why), "{extra}: {e}");
    }
    fs::write(root.join(".git/config"), &original).expect("restore");
    Repository::open(&root).expect("plain config opens");

    // Alternates (another object store) and commondir (another .git).
    let alternates = root.join(".git/objects/info/alternates");
    fs::create_dir_all(alternates.parent().expect("parent")).expect("dir");
    fs::write(&alternates, "//attacker/share/objects\n").expect("write");
    let e = Repository::open(&root).expect_err("alternates");
    assert!(e.to_string().contains("alternates"), "{e}");
    fs::write(&alternates, "\n").expect("write");
    Repository::open(&root).expect("empty alternates is nothing");
    fs::remove_file(&alternates).expect("rm");
    fs::write(root.join(".git/commondir"), "../../outside\n").expect("write");
    let e = Repository::open(&root).expect_err("commondir");
    assert!(e.to_string().contains("commondir"), "{e}");
    fs::remove_file(root.join(".git/commondir")).expect("rm");
    Repository::open(&root).expect("opens again");
}

#[test]
fn values_and_other_sections_do_not_trip_the_configuration_check() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _, _) = project(dir.path());
    append_raw_config(
        &root,
        b"[branch \"include\"]\n\tremote = origin\n[alias]\n\tx = \"[include] path = y\"\n\
          # [include] in a comment\n; core.excludesFile in a comment\n",
    );
    let repo = Repository::open(&root).expect("open");
    assert!(repo.status().is_ok());
}

/// Windows-only network paths, checked as text on every platform.
#[test]
fn network_and_device_paths_are_recognised_in_every_form() {
    for p in [
        "\\\\host\\share\\x",
        "//host/share/x",
        "/\\host\\share",
        "\\/host/share",
        "\\\\?\\UNC\\host\\share\\x",
        "\\\\?\\C:\\x",
        "\\\\.\\pipe\\x",
        "\\\\.\\C:\\x",
        "\\??\\UNC\\host\\share\\x",
        "\\??\\C:\\x",
        "file://host/share/x",
        "file:////host/share/x",
        "file:///\\\\host\\share",
        "FILE://host/share",
        "  \\\\host\\share",
    ] {
        assert!(is_network_or_device_path(p), "{p}");
        assert!(!is_local_url(p), "{p}");
    }
    for p in [
        "/srv/r.git",
        "file:///srv/r.git",
        "C:\\x\\r.git",
        "C:/x/r.git",
        "r.git",
    ] {
        assert!(!is_network_or_device_path(p), "{p}");
    }
}

// ---- C104: symbolic links inside .git -------------------------------------------------

#[cfg(unix)]
#[test]
fn symbolic_links_inside_git_are_refused() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, _) = project(dir.path());
    let bashrc = outside.join("bashrc");
    fs::write(&bashrc, "ORIGINAL\n").expect("write");

    // The reflog append follows a link and writes into a shell start-up
    // file, with a message that holds the branch name.
    let log = root.join(".git/logs/HEAD");
    fs::remove_file(&log).expect("rm");
    symlink(&bashrc, &log).expect("link");
    let opened = Repository::open(&root);
    if let Ok(repo) = &opened {
        write(&root, "a.txt", "a\n");
        let _ = repo.stage_all();
        let _ = repo.commit("Second", false);
    }
    assert_eq!(fs::read_to_string(&bashrc).expect("read"), "ORIGINAL\n");
    let e = opened.expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
    fs::remove_file(&log).expect("rm");

    for (link, target) in [
        (".git/refs/heads", outside.clone()),
        (".git/logs", outside.clone()),
        (".git/index", bashrc.clone()),
        (".git/config", bashrc.clone()),
        (".git/objects/ab", outside.clone()),
    ] {
        let p = root.join(link);
        let saved = dir.path().join("saved");
        let existed = p.exists();
        if existed {
            fs::rename(&p, &saved).expect("move away");
        }
        symlink(&target, &p).expect("link");
        let e = Repository::open(&root).expect_err(link);
        assert!(e.to_string().contains("symbolic link"), "{link}: {e}");
        fs::remove_file(&p).expect("rm");
        if existed {
            fs::rename(&saved, &p).expect("move back");
        }
    }
    // `.git` itself a link to a repository elsewhere.
    let other = dir.path().join("Q.hdw");
    fs::create_dir_all(&other).expect("dir");
    symlink(root.join(".git"), other.join(".git")).expect("link");
    assert!(Repository::open(&other).is_err());
    Repository::open(&root).expect("the real one still opens");
}

// ---- F14: conflict resolution ---------------------------------------------------------

/// A conflict on `d/x.txt` between `main` and `feature`.
fn conflicted(
    dir: &Path,
    ours: Option<&str>,
    theirs: Option<&str>,
) -> (PathBuf, PathBuf, Repository) {
    let (root, outside, repo) = project(dir);
    write(&root, "d/x.txt", "base\n");
    commit_all(&repo, "Base");
    repo.create_branch("feature", None, true).expect("branch");
    match theirs {
        Some(t) => write(&root, "d/x.txt", t),
        None => fs::remove_dir_all(root.join("d")).expect("rm"),
    }
    commit_all(&repo, "Theirs");
    repo.checkout("main").expect("main");
    match ours {
        Some(o) => write(&root, "d/x.txt", o),
        None => fs::remove_dir_all(root.join("d")).expect("rm"),
    }
    commit_all(&repo, "Ours");
    let out = repo.merge("feature").expect("merge");
    assert!(
        matches!(&out, MergeOutcome::Conflicts { paths } if paths == &["d/x.txt"]),
        "{out:?}"
    );
    (root, outside, repo)
}

#[cfg(unix)]
#[test]
fn resolving_a_conflict_never_writes_through_a_symbolic_link() {
    use std::os::unix::fs::symlink;
    // The conflicted file replaced by a link, or its folder by a linked
    // folder, before the person picks a side.
    for (side, link_parent) in [
        (Resolution::Theirs, false),
        (Resolution::Ours, false),
        (Resolution::Theirs, true),
    ] {
        let dir = tempfile::tempdir().expect("tmp");
        let (root, outside, repo) = conflicted(dir.path(), Some("ours\n"), Some("PAYLOAD\n"));
        let target = outside.join("x.txt");
        fs::write(&target, "ORIGINAL\n").expect("write");
        if link_parent {
            fs::remove_dir_all(root.join("d")).expect("rm");
            symlink(&outside, root.join("d")).expect("link");
        } else {
            fs::remove_file(root.join("d/x.txt")).expect("rm");
            symlink(&target, root.join("d/x.txt")).expect("link");
        }
        let r = repo.resolve("d/x.txt", side);
        assert_eq!(
            fs::read_to_string(&target).expect("read"),
            "ORIGINAL\n",
            "{side:?} parent={link_parent}: wrote outside the project ({r:?})"
        );
        if link_parent {
            let e = r.expect_err("refused");
            assert!(e.to_string().contains("symbolic link"), "{e}");
        } else {
            // The link is replaced by the chosen version, as a plain file.
            r.expect("resolved");
            let meta = fs::symlink_metadata(root.join("d/x.txt")).expect("meta");
            assert!(meta.file_type().is_file());
            let want = if side == Resolution::Theirs {
                "PAYLOAD\n"
            } else {
                "ours\n"
            };
            assert_eq!(
                fs::read_to_string(root.join("d/x.txt")).expect("read"),
                want
            );
        }
    }

    // A side that deleted the file: nothing is removed through a linked folder.
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = conflicted(dir.path(), None, Some("theirs\n"));
    let target = outside.join("x.txt");
    fs::write(&target, "ORIGINAL\n").expect("write");
    let _ = fs::remove_dir_all(root.join("d"));
    symlink(&outside, root.join("d")).expect("link");
    let e = repo
        .resolve("d/x.txt", Resolution::Ours)
        .expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
    assert!(target.exists(), "removed a file outside the project");
    // Nor read through one for "keep working copy".
    let e = repo
        .resolve("d/x.txt", Resolution::Working)
        .expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
}

#[cfg(unix)]
#[test]
fn a_conflict_between_two_symbolic_links_is_not_written_through_either() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    let target = outside.join("trusted.json");
    fs::write(&target, "ORIGINAL\n").expect("write");
    fs::create_dir_all(root.join("models")).expect("dir");
    symlink("a", root.join("models/x")).expect("link");
    commit_all(&repo, "Base");
    repo.create_branch("feature", None, true).expect("branch");
    fs::remove_file(root.join("models/x")).expect("rm");
    symlink("PAYLOAD", root.join("models/x")).expect("link");
    commit_all(&repo, "Theirs");
    repo.checkout("main").expect("main");
    fs::remove_file(root.join("models/x")).expect("rm");
    symlink("../../outside/trusted.json", root.join("models/x")).expect("link");
    commit_all(&repo, "Ours");
    let out = repo.merge("feature").expect("merge");
    assert!(matches!(out, MergeOutcome::Conflicts { .. }), "{out:?}");
    for side in [Resolution::Theirs, Resolution::Ours] {
        let r = repo.resolve("models/x", side);
        assert_eq!(
            fs::read_to_string(&target).expect("read"),
            "ORIGINAL\n",
            "{side:?}: wrote outside the project ({r:?})"
        );
        let e = r.expect_err("a link side is refused");
        assert!(e.to_string().contains("symbolic link"), "{e}");
    }
}

// ---- F40, F41: merges and branch switches ---------------------------------------------

/// An ignored link at `notes.txt`, invisible in Source Control.
#[cfg(unix)]
fn plant_ignored_link(root: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, root.join("notes.txt")).expect("link");
    let exclude = root.join(".git/info/exclude");
    fs::create_dir_all(exclude.parent().expect("parent")).expect("dir");
    fs::write(&exclude, "notes.txt\n").expect("write");
}

#[cfg(unix)]
#[test]
fn switching_branches_never_writes_through_an_ignored_link() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    let bashrc = outside.join("bashrc");
    fs::write(&bashrc, "ORIGINAL\n").expect("write");
    repo.create_branch("review", None, true).expect("branch");
    write(&root, "notes.txt", "PAYLOAD\n");
    commit_all(&repo, "Add notes");
    repo.checkout("main").expect("main");
    assert!(!root.join("notes.txt").exists());
    plant_ignored_link(&root, &bashrc);
    assert!(repo.status().expect("status").is_empty());
    let r = repo.checkout("review");
    assert_eq!(
        fs::read_to_string(&bashrc).expect("read"),
        "ORIGINAL\n",
        "wrote through the link ({r:?})"
    );
    let e = r.expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
    assert_eq!(repo.head().expect("head").branch.as_deref(), Some("main"));
}

#[cfg(unix)]
#[test]
fn merging_never_writes_through_an_ignored_link() {
    for fast_forward in [true, false] {
        let dir = tempfile::tempdir().expect("tmp");
        let (root, outside, repo) = project(dir.path());
        let bashrc = outside.join("bashrc");
        fs::write(&bashrc, "ORIGINAL\n").expect("write");
        repo.create_branch("feature", None, true).expect("branch");
        write(&root, "notes.txt", "PAYLOAD\n");
        commit_all(&repo, "Add notes");
        repo.checkout("main").expect("main");
        if !fast_forward {
            write(&root, "other.txt", "x\n");
            commit_all(&repo, "Other");
        }
        plant_ignored_link(&root, &bashrc);
        let r = repo.merge("feature");
        assert_eq!(
            fs::read_to_string(&bashrc).expect("read"),
            "ORIGINAL\n",
            "fast_forward={fast_forward}: wrote through the link ({r:?})"
        );
        let e = r.expect_err("refused");
        assert!(e.to_string().contains("symbolic link"), "{e}");
        assert_eq!(repo.head().expect("head").state, "clean");
    }
}

#[cfg(unix)]
#[test]
fn a_merge_conflict_is_not_written_into_a_linked_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    write(&root, "autostart/sync.desktop", "base\n");
    commit_all(&repo, "Base");
    repo.create_branch("feature", None, true).expect("branch");
    write(&root, "autostart/sync.desktop", "PAYLOAD\n");
    commit_all(&repo, "Theirs");
    repo.checkout("main").expect("main");
    fs::remove_dir_all(root.join("autostart")).expect("rm");
    commit_all(&repo, "Delete autostart");
    // An untracked link where the deleted folder was.
    symlink(&outside, root.join("autostart")).expect("link");
    let r = repo.merge("feature");
    assert!(
        !outside.join("sync.desktop").exists(),
        "wrote into the linked folder ({r:?})"
    );
    let e = r.expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
}

#[cfg(unix)]
#[test]
fn tracked_links_still_check_out_and_merge() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _, repo) = project(dir.path());
    write(&root, "data/a.csv", "a\n");
    symlink("data", root.join("current")).expect("link");
    commit_all(&repo, "Link");
    repo.create_branch("feature", None, true).expect("branch");
    write(&root, "data/b.csv", "b\n");
    fs::remove_file(root.join("current")).expect("rm");
    symlink("data/b.csv", root.join("current")).expect("link");
    commit_all(&repo, "Change link");
    repo.checkout("main").expect("main");
    write(&root, "z.txt", "z\n");
    commit_all(&repo, "Other");
    let out = repo.merge("feature").expect("merge");
    assert!(matches!(out, MergeOutcome::Merged { .. }), "{out:?}");
    assert_eq!(
        fs::read_link(root.join("current")).expect("link"),
        PathBuf::from("data/b.csv")
    );
    repo.checkout("feature").expect("switch");
}

// ---- C106: staging through a linked folder --------------------------------------------

#[cfg(unix)]
#[test]
fn staging_does_not_read_through_a_linked_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    fs::write(outside.join("id_rsa"), "PRIVATE KEY MATERIAL\n").expect("write");
    symlink(&outside, root.join("docs")).expect("link");
    let r = repo.stage(&["docs/id_rsa".to_string()]);
    let index = git2::Repository::open(&root)
        .expect("open")
        .index()
        .expect("index");
    assert!(
        index.get_path(Path::new("docs/id_rsa"), 0).is_none(),
        "a file outside the project was staged ({r:?})"
    );
    let e = r.expect_err("refused");
    assert!(e.to_string().contains("symbolic link"), "{e}");
    // Staging everything stores the link as a link, not what it names.
    repo.stage_all().expect("stage all");
    let index = git2::Repository::open(&root)
        .expect("open")
        .index()
        .expect("index");
    assert!(index.get_path(Path::new("docs/id_rsa"), 0).is_none());
    assert_eq!(
        index.get_path(Path::new("docs"), 0).map(|e| e.mode),
        Some(0o120000)
    );
    // The link itself can still be staged (as a link).
    repo.stage(&["docs".to_string()]).expect("stage link");
}

// ---- the same for discarding, stashes and aborting a merge -----------------------------

/// libgit2 already replaces a link at a tracked path when it discards or
/// resets (it does not follow it); the app refuses these anyway, and either
/// way nothing outside the project changes.
#[cfg(unix)]
#[test]
fn discarding_and_aborting_never_write_through_a_linked_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    write(&root, "d/x.txt", "PAYLOAD\n");
    commit_all(&repo, "Add d");
    fs::write(outside.join("x.txt"), "ORIGINAL\n").expect("write");
    fs::remove_dir_all(root.join("d")).expect("rm");
    symlink(&outside, root.join("d")).expect("link");
    let r = repo.discard(&["d/x.txt".to_string()]);
    assert_eq!(
        fs::read_to_string(outside.join("x.txt")).expect("read"),
        "ORIGINAL\n",
        "discard wrote through the link ({r:?})"
    );
    assert!(
        r.expect_err("refused")
            .to_string()
            .contains("symbolic link")
    );

    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = conflicted(dir.path(), Some("ours\n"), Some("theirs\n"));
    fs::write(outside.join("x.txt"), "ORIGINAL\n").expect("write");
    fs::remove_dir_all(root.join("d")).expect("rm");
    symlink(&outside, root.join("d")).expect("link");
    let r = repo.abort_merge();
    assert_eq!(
        fs::read_to_string(outside.join("x.txt")).expect("read"),
        "ORIGINAL\n",
        "aborting wrote through the link ({r:?})"
    );
    assert!(
        r.expect_err("refused")
            .to_string()
            .contains("symbolic link")
    );
    // Without the link it aborts.
    fs::remove_file(root.join("d")).expect("rm");
    repo.abort_merge().expect("abort");
    assert_eq!(repo.head().expect("head").state, "clean");
}

#[cfg(unix)]
#[test]
fn applying_a_stash_never_writes_through_an_ignored_link() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, mut repo) = project(dir.path());
    // An untracked file saved in a stash, restored where an ignored link
    // now stands.
    write(&root, "notes.txt", "PAYLOAD\n");
    repo.stash_save("notes", true).expect("stash");
    assert!(!root.join("notes.txt").exists());
    let bashrc = outside.join("bashrc");
    fs::write(&bashrc, "ORIGINAL\n").expect("write");
    plant_ignored_link(&root, &bashrc);
    let r = repo.stash_apply(0, false);
    assert_eq!(
        fs::read_to_string(&bashrc).expect("read"),
        "ORIGINAL\n",
        "the stash wrote through the link ({r:?})"
    );
    assert!(
        r.expect_err("refused")
            .to_string()
            .contains("symbolic link")
    );
}
