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

/// `text` as a value in a Git configuration file, where a backslash (in
/// Windows paths) starts an escape.
fn config_value(text: &str) -> String {
    text.replace('\\', "\\\\")
}

/// `path` with forward slashes, as Git writes paths on Windows too.
fn forward(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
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
        format!(
            "[remote \"origin\"]\n\turl = {}\n",
            config_value(&private_url)
        )
        .as_bytes(),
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
    // macOS file systems refuse such a folder name, so there the address is
    // only in the configuration, as on Windows.
    #[cfg(target_os = "linux")]
    let evil_name = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"evil\xff.git").to_os_string()
    };
    #[cfg(not(target_os = "linux"))]
    let evil_name = std::ffi::OsString::from("evil.git");
    let evil = dir.path().join(&evil_name);
    if cfg!(target_os = "linux") {
        git2::Repository::init_bare(&evil).expect("bare");
    }
    let mut line = b"\tpushurl = ".to_vec();
    line.extend_from_slice(config_value(&dir.path().to_string_lossy()).as_bytes());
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
    if cfg!(target_os = "linux") {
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
    let inc = config_value(&included.to_string_lossy());
    let ign = config_value(&ignore.to_string_lossy());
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
        // A value continued with a trailing backslash swallows the next
        // line, so "[alias]" below is part of a core value and the key after
        // it is still a core key (review of F35).
        (
            format!("[core]\n\tfoo = a\\\n[alias]\n\texcludesFile = {ign}\n"),
            "excludesFile",
        ),
        (
            format!("[core]\n\tfoo = \"a ; \\\n[alias] b\"\n\tattributesFile = {ign}\n"),
            "attributesFile",
        ),
        (
            format!("[core]\n\tfoo = a\\\n# comment\n\n[alias]\n\texcludesFile = {ign}\n"),
            "excludesFile",
        ),
        // A second header on the same line.
        (
            format!("[alias] [core] excludesFile = {ign}\n"),
            "excludesFile",
        ),
        // Relative to the app's working folder, not the project.
        ("[core]\n\texcludesFile = ignore\n".into(), "excludesFile"),
        ("[core]\n\texcludesFile = ~/ignore\n".into(), "excludesFile"),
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

    // libgit2 itself reads the continued forms above as core settings, so
    // these are real ways around a line-by-line check, not only odd text.
    for extra in [
        format!("[core]\n\tfoo = a\\\n[alias]\n\texcludesFile = {ign}\n"),
        format!("[core]\n\tfoo = \"a ; \\\n[alias] b\"\n\texcludesFile = {ign}\n"),
        format!("[alias] [core] excludesFile = {ign}\n"),
    ] {
        let file = outside.join("probe-config");
        fs::write(&file, &extra).expect("write");
        let cfg = git2::Config::open(&file).expect("libgit2 parses it");
        assert_eq!(
            cfg.get_string("core.excludesfile")
                .expect("core key")
                .as_str(),
            ignore.to_string_lossy(),
            "{extra}"
        );
    }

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

/// A person's own repository keeps opening with settings that name nothing
/// outside the project: hook tools write `core.hooksPath` (which libgit2
/// never reads), an ignore or attributes file may sit inside the project,
/// and aliases may run over several lines.
#[test]
fn settings_that_stay_inside_the_project_still_open() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _outside, _) = project(dir.path());
    write(&root, "secret.txt", "s\n");
    write(&root, "tools/ignore", "secret.txt\n");
    let ign = root.join("tools/ignore");
    append_raw_config(
        &root,
        format!(
            "[core]\n\thooksPath = .husky\n\texcludesFile = {}\n\tattributesFile = {}\n             [alias]\n\tlg = log \\\n\t\t--oneline\n",
            forward(&ign),
            forward(&root.join("tools/attributes"))
        )
        .as_bytes(),
    );
    let repo = Repository::open(&root).expect("open");
    let status = repo.status().expect("status");
    assert!(
        !status.iter().any(|f| f.path == "secret.txt"),
        "the ignore file inside the project is used: {status:?}"
    );

    // The same file reached through a linked folder in the project is not.
    #[cfg(unix)]
    {
        let original = fs::read(root.join(".git/config")).expect("read");
        fs::write(_outside.join("ignore"), "secret.txt\n").expect("write");
        std::os::unix::fs::symlink(&_outside, root.join("linked")).expect("link");
        let mut text = original.clone();
        text.extend_from_slice(
            format!(
                "[core]\n\texcludesFile = {}\n",
                root.join("linked/ignore").display()
            )
            .as_bytes(),
        );
        fs::write(root.join(".git/config"), &text).expect("write");
        let e = Repository::open(&root).expect_err("linked");
        assert!(e.to_string().contains("excludesFile"), "{e}");
    }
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
#[cfg(unix)]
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

// ---- F35 (review): core.worktree and nested repositories ------------------------------

/// A named pipe at `path`, and a thread that records whether anything opens
/// it for reading before [`Tripwire::release`]. libgit2 opening a file that a
/// shared configuration names (on Windows, a network share that receives the
/// person's sign-in hash) is what these tests must rule out.
#[cfg(unix)]
struct Tripwire {
    path: PathBuf,
    releasing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<bool>>,
}

#[cfg(unix)]
impl Tripwire {
    fn new(path: PathBuf) -> Self {
        use std::sync::atomic::Ordering;
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        let releasing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = releasing.clone();
        let p = path.clone();
        let thread = std::thread::spawn(move || {
            use std::io::Write;
            let mut touched = false;
            loop {
                // Blocks until someone opens the pipe for reading.
                let mut f = fs::OpenOptions::new()
                    .write(true)
                    .open(&p)
                    .expect("open fifo");
                if flag.load(Ordering::SeqCst) {
                    return touched;
                }
                touched = true;
                let _ = f.write_all(b"\n");
            }
        });
        Self {
            path,
            releasing,
            thread: Some(thread),
        }
    }

    /// True when something other than this call opened the pipe.
    fn release(mut self) -> bool {
        self.releasing
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // Opening a FIFO for reading and writing never blocks (Linux) and
        // lets the writer's open return, whether the writer is already
        // waiting or gets there later. The end stays open until it has.
        let _held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .expect("open fifo");
        self.thread.take().expect("thread").join().expect("join")
    }
}

/// Record `sub` (a repository with one commit) as a gitlink in `root`'s
/// index and commit it, as `git submodule add` would.
#[cfg(unix)]
fn add_gitlink(root: &Path, repo: &Repository) -> String {
    let sub_root = root.join("sub");
    fs::create_dir_all(&sub_root).expect("dir");
    write(&sub_root, "a.txt", "a\n");
    let sub = Repository::init(&sub_root, "main").expect("init sub");
    sub.set_identity("Ada", "ada@example.com")
        .expect("identity");
    commit_all(&sub, "Sub");
    let id = sub.head().expect("head").commit.expect("commit");
    let g = git2::Repository::open(root).expect("git2");
    let mut index = g.index().expect("index");
    index
        .add(&git2::IndexEntry {
            ctime: git2::IndexTime::new(0, 0),
            mtime: git2::IndexTime::new(0, 0),
            dev: 0,
            ino: 0,
            mode: 0o160000,
            uid: 0,
            gid: 0,
            file_size: 0,
            id: git2::Oid::from_str(&id).expect("oid"),
            flags: 0,
            flags_extended: 0,
            path: b"sub".to_vec(),
        })
        .expect("add gitlink");
    index.write().expect("write index");
    let tree = g
        .find_tree(index.write_tree().expect("tree"))
        .expect("tree");
    let parent = g.head().expect("head").peel_to_commit().expect("parent");
    let sig = git2::Signature::now("Ada", "ada@example.com").expect("sig");
    g.commit(Some("HEAD"), &sig, &sig, "Add sub", &tree, &[&parent])
        .expect("commit");
    let _ = repo;
    id
}

#[test]
fn a_shared_core_worktree_is_refused_before_git_reads_it() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, _) = project(dir.path());
    let original = fs::read(root.join(".git/config")).expect("read");
    let other = config_value(&outside.to_string_lossy());
    for value in [
        other.as_str(),
        "\\\\\\\\attacker\\\\share",
        "//attacker/share",
        "../../outside",
        "",
    ] {
        let mut text = original.clone();
        text.extend_from_slice(format!("[core]\n\tworktree = {value}\n").as_bytes());
        fs::write(root.join(".git/config"), &text).expect("write");
        let e = Repository::open(&root).expect_err(value);
        // Refused by the text check, before libgit2 resolves the path.
        assert!(e.to_string().contains("sets core.worktree"), "{value}: {e}");
    }
    // Hidden behind a continued value or a second header on one line.
    for extra in [
        format!("[core]\n\tfoo = a\\\n[alias]\n\tworktree = {other}\n"),
        format!("[alias] [core] worktree = {other}\n"),
        "[core]\n\tworktree = ..\\\n/../outside\n".to_string(),
    ] {
        let mut text = original.clone();
        text.extend_from_slice(extra.as_bytes());
        fs::write(root.join(".git/config"), &text).expect("write");
        let e = Repository::open(&root).expect_err(&extra);
        assert!(e.to_string().contains("sets core.worktree"), "{extra}: {e}");
    }
    // The project folder itself, relative to `.git` or absolute, is fine.
    for value in ["..", config_value(&root.to_string_lossy()).as_str()] {
        let mut text = original.clone();
        text.extend_from_slice(format!("[core]\n\tworktree = {value}\n").as_bytes());
        fs::write(root.join(".git/config"), &text).expect("write");
        Repository::open(&root).expect(value);
    }
}

#[cfg(unix)]
#[test]
fn a_nested_repository_cannot_make_git_read_files_elsewhere() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    let sub_config = root.join("sub/.git/config");
    let clean = fs::read(&sub_config).expect("read");
    Repository::open(&root)
        .expect("a plain submodule opens")
        .status()
        .expect("status");

    // 1. The nested repository's configuration includes another file.
    let wire = Tripwire::new(outside.join("include-pipe"));
    let mut text = clean.clone();
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(&sub_config, &text).expect("write");
    // Touch a file so that status has to look into the submodule.
    write(&root, "sub/a.txt", "changed\n");
    let r = Repository::open(&root).and_then(|r| r.status());
    let touched = wire.release();
    assert!(
        !touched,
        "libgit2 read the file the nested configuration names"
    );
    let e = r.expect_err("nested include");
    assert!(e.to_string().contains("sub/.git/config"), "{e}");
    fs::write(&sub_config, &clean).expect("restore");

    // 2. A nested core.worktree elsewhere.
    let mut text = clean.clone();
    text.extend_from_slice(format!("[core]\n\tworktree = {}\n", outside.display()).as_bytes());
    fs::write(&sub_config, &text).expect("write");
    let e = Repository::open(&root).expect_err("nested worktree");
    assert!(e.to_string().contains("core.worktree"), "{e}");
    fs::write(&sub_config, &clean).expect("restore");

    // 3. A `.git` file that points the submodule at a folder elsewhere.
    fs::rename(root.join("sub/.git"), outside.join("subgit")).expect("move");
    let wire = Tripwire::new(outside.join("gitdir-pipe"));
    let mut text = clean.clone();
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(outside.join("subgit/config"), &text).expect("write");
    for pointer in [
        format!("gitdir: {}\n", outside.join("subgit").display()),
        "gitdir: ../../outside/subgit\n".to_string(),
        "gitdir: \\\\attacker\\share\\x\n".to_string(),
    ] {
        fs::write(root.join("sub/.git"), &pointer).expect("write");
        let r = Repository::open(&root).and_then(|r| r.status());
        assert!(r.is_err(), "{pointer}");
    }
    assert!(!wire.release(), "libgit2 followed the .git file");
    fs::remove_file(root.join("sub/.git")).expect("rm");

    // 4. A symbolic link at the submodule path or its `.git`.
    std::os::unix::fs::symlink(outside.join("subgit"), root.join("sub/.git")).expect("link");
    assert!(Repository::open(&root).is_err());
    fs::remove_file(root.join("sub/.git")).expect("rm");
    fs::remove_dir_all(root.join("sub")).expect("rm");
    fs::create_dir_all(outside.join("subdir")).expect("dir");
    fs::rename(outside.join("subgit"), outside.join("subdir/.git")).expect("move");
    std::os::unix::fs::symlink(outside.join("subdir"), root.join("sub")).expect("link");
    assert!(Repository::open(&root).is_err());
    fs::remove_file(root.join("sub")).expect("rm");
}

#[cfg(unix)]
#[test]
fn submodules_kept_inside_git_modules_are_checked_too() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    // As `git submodule absorbgitdirs` leaves it.
    fs::create_dir_all(root.join(".git/modules")).expect("dir");
    fs::rename(root.join("sub/.git"), root.join(".git/modules/sub")).expect("move");
    fs::write(root.join("sub/.git"), "gitdir: ../.git/modules/sub\n").expect("write");
    let module_config = root.join(".git/modules/sub/config");
    let mut clean = fs::read(&module_config).expect("read");
    clean.extend_from_slice(b"[core]\n\tworktree = ../../../sub\n");
    fs::write(&module_config, &clean).expect("write");
    write(&root, "sub/a.txt", "changed\n");
    let status = Repository::open(&root)
        .expect("an absorbed submodule opens")
        .status()
        .expect("status");
    assert!(status.iter().all(|s| s.path != "sub/a.txt"), "{status:?}");

    let wire = Tripwire::new(outside.join("modules-pipe"));
    let mut text = clean.clone();
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(&module_config, &text).expect("write");
    let r = Repository::open(&root).and_then(|r| r.status());
    assert!(
        !wire.release(),
        "libgit2 read the file .git/modules/sub/config names"
    );
    let e = r.expect_err("module include");
    assert!(e.to_string().contains(".git/modules/sub/config"), "{e}");

    let mut text = clean.clone();
    text.extend_from_slice(format!("[core]\n\tworktree = {}\n", outside.display()).as_bytes());
    fs::write(&module_config, &text).expect("write");
    assert!(Repository::open(&root).is_err());
    fs::write(&module_config, &clean).expect("restore");

    // `.gitmodules` is read as configuration as well.
    let wire = Tripwire::new(outside.join("gitmodules-pipe"));
    write(
        &root,
        ".gitmodules",
        &format!(
            "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n[include]\n\tpath = {}\n",
            wire.path.display()
        ),
    );
    let r = Repository::open(&root).and_then(|r| r.status());
    assert!(!wire.release(), "libgit2 read the file .gitmodules names");
    assert!(r.is_err());
    fs::remove_file(root.join(".gitmodules")).expect("rm");
    Repository::open(&root).expect("opens again");
}

#[cfg(unix)]
#[test]
fn switching_to_a_branch_with_a_planted_nested_repository_is_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    repo.create_branch("review", None, true).expect("branch");
    add_gitlink(&root, &repo);
    repo.checkout("main").expect("back to main");
    // An untracked nested repository at `sub` on main, planted by someone
    // else, where the review branch has a gitlink.
    let _ = fs::remove_dir_all(root.join("sub"));
    fs::create_dir_all(root.join("sub")).expect("dir");
    Repository::init(&root.join("sub"), "main").expect("init");
    let sub_config = root.join("sub/.git/config");
    let wire = Tripwire::new(outside.join("checkout-pipe"));
    let mut text = fs::read(&sub_config).expect("read");
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(&sub_config, &text).expect("write");
    let r = Repository::open(&root).and_then(|r| {
        r.status()?;
        r.checkout("review")
    });
    assert!(
        !wire.release(),
        "libgit2 read the file the nested configuration names"
    );
    let e = r.expect_err("checkout");
    assert!(e.to_string().contains("sub/.git/config"), "{e}");
}

/// libgit2 opens a working folder by trying `root/.git` first and, when
/// that is not a repository, `root` itself as the Git folder. A shared
/// project folder can hold an empty `.git` and keep `HEAD`, `objects`,
/// `refs` and `config` in the project folder itself, out of reach of the
/// checks on `.git`. Only `root/.git` may be opened.
#[cfg(unix)]
#[test]
fn the_project_folder_itself_is_never_used_as_the_git_folder() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    drop(repo);
    write(&root, "secret.txt", "s\n");
    // Move the repository files out of `.git` into the project folder.
    for e in fs::read_dir(root.join(".git")).expect("read") {
        let e = e.expect("entry");
        fs::rename(e.path(), root.join(e.file_name())).expect("move");
    }
    let ignore = outside.join("ignore");
    fs::write(&ignore, "secret.txt\n").expect("write");
    let wire = Tripwire::new(outside.join("include-pipe"));
    let mut cfg = fs::read_to_string(root.join("config")).expect("config");
    cfg.push_str(&format!(
        "[core]\n\tbare = false\n\tworktree = .\n\texcludesFile = {}\n[include]\n\tpath = {}\n",
        ignore.display(),
        wire.path.display()
    ));
    fs::write(root.join("config"), cfg).expect("write");
    fs::remove_file(root.join("logs/HEAD")).expect("rm");
    std::os::unix::fs::symlink(outside.join("log"), root.join("logs/HEAD")).expect("link");

    // `.git` empty, and `.git` with only some of a repository's files.
    for partial in [&[][..], &["HEAD"][..], &["objects", "refs"][..]] {
        fs::remove_dir_all(root.join(".git")).expect("rm");
        fs::create_dir(root.join(".git")).expect("dir");
        for name in partial {
            if *name == "HEAD" {
                write(&root, ".git/HEAD", "ref: refs/heads/main\n");
            } else {
                fs::create_dir(root.join(".git").join(name)).expect("dir");
            }
        }
        let r = Repository::open(&root);
        assert!(
            r.is_err(),
            "the project folder was opened as the Git folder ({partial:?})"
        );
        assert!(
            !outside.join("log").exists(),
            "a reflog was written outside the project"
        );
    }
    assert!(
        !wire.release(),
        "libgit2 read the file the project folder's config includes"
    );
}

/// A submodule's repository is opened the same way: libgit2 tries
/// `sub/.git/.git` before `sub/.git`. A repository hidden there escapes the
/// checks on `sub/.git`.
#[cfg(unix)]
#[test]
fn a_repository_hidden_inside_a_git_folder_is_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    drop(repo);
    let sub_git = root.join("sub/.git");
    let clean = fs::read(sub_git.join("config")).expect("read");
    // A copy of the submodule's repository at sub/.git/.git, with an include.
    let hidden = outside.join("hidden");
    let status = std::process::Command::new("cp")
        .arg("-a")
        .arg(&sub_git)
        .arg(&hidden)
        .status()
        .expect("cp");
    assert!(status.success());
    fs::write(hidden.join("hidden-marker"), "").expect("write");
    fs::rename(&hidden, sub_git.join(".git")).expect("move");
    // libgit2 itself (git_submodule_open) opens the hidden repository.
    {
        let g = git2::Repository::open(root.join(".git")).expect("git2");
        let sm = g.find_submodule("sub");
        if let Ok(sm) = sm {
            let opened = sm.open().expect("open submodule");
            assert!(
                opened.path().join("hidden-marker").exists(),
                "{:?}",
                opened.path()
            );
        } else {
            // No .gitmodules entry: open the way git_submodule_open does.
            let opened = git2::Repository::open_ext(
                &sub_git,
                git2::RepositoryOpenFlags::NO_SEARCH,
                std::iter::empty::<&std::ffi::OsStr>(),
            )
            .expect("open");
            assert!(
                opened.path().join("hidden-marker").exists(),
                "{:?}",
                opened.path()
            );
        }
    }
    let wire = Tripwire::new(outside.join("include-pipe"));
    let mut text = clean.clone();
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(sub_git.join(".git/config"), &text).expect("write");
    write(&root, "sub/a.txt", "changed\n");
    let r = Repository::open(&root).and_then(|r| r.status());
    let touched = wire.release();
    assert!(
        !touched,
        "libgit2 read the file the hidden repository's config includes"
    );
    let e = r.expect_err("hidden repository");
    assert!(e.to_string().contains("sub/.git holds a .git"), "{e}");

    // The same in the project's own `.git`.
    fs::remove_dir_all(sub_git.join(".git")).expect("rm");
    fs::create_dir_all(root.join(".git/.git")).expect("dir");
    let e = Repository::open(&root).expect_err("a .git inside .git");
    assert!(e.to_string().contains(".git holds a .git"), "{e}");
}

// ---- Links and special files anywhere in a Git folder -----------------------------------

/// libgit2 reads files all over a Git folder on every status (`info/exclude`,
/// packs, loose objects, a submodule's repository). A symbolic link there
/// makes it read outside the project (on Windows, a network share that
/// receives the person's sign-in hash).
#[cfg(unix)]
#[test]
fn symbolic_links_anywhere_in_a_git_folder_are_refused() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    drop(repo);
    write(&root, "secret.txt", "s\n");
    let ex = outside.join("ex");
    fs::write(&ex, "secret.txt\n").expect("write");
    let pack_dir = root.join(".git/objects/pack");
    fs::create_dir_all(&pack_dir).expect("dir");
    let loose = fs::read_dir(root.join(".git/objects"))
        .expect("read")
        .map(|e| e.expect("entry").path())
        .find(|p| p.file_name().is_some_and(|n| n.len() == 2))
        .expect("a loose object folder");
    let cases = [
        (root.join(".git/info/exclude"), ex.clone()),
        (pack_dir.join("pack-0000.pack"), outside.join("pack")),
        (pack_dir.join("pack-0000.idx"), outside.join("idx")),
        (
            loose.join("0123456789abcdef0123456789abcdef012345"),
            outside.join("obj"),
        ),
        (root.join(".git/hooks/deeper/evil"), outside.clone()),
        (root.join(".git/info/deeper/x"), outside.clone()),
    ];
    for (link, target) in cases {
        let saved = dir.path().join("saved");
        let existed = fs::symlink_metadata(&link).is_ok();
        if existed {
            fs::rename(&link, &saved).expect("move away");
        }
        if let Some(parent) = link.parent() {
            fs::create_dir_all(parent).expect("dir");
        }
        symlink(&target, &link).expect("link");
        let r = Repository::open(&root).and_then(|r| r.status());
        let shown = link
            .strip_prefix(&root)
            .expect("inside")
            .display()
            .to_string();
        let e = r.expect_err(&shown);
        assert!(e.to_string().contains("symbolic link"), "{shown}: {e}");
        assert!(e.to_string().contains(&shown), "{shown}: {e}");
        fs::remove_file(&link).expect("rm");
        if existed {
            fs::rename(&saved, &link).expect("move back");
        }
    }
    Repository::open(&root)
        .expect("opens without the links")
        .status()
        .expect("status");
    // A hook linked to a script kept in the project, as people set up:
    // libgit2 never reads hooks, so it still opens.
    write(&root, "scripts/pre-commit", "#!/bin/sh\n");
    symlink(
        "../../scripts/pre-commit",
        root.join(".git/hooks/pre-commit"),
    )
    .expect("link");
    // A linked hook is refused too: the shared `HEAD` (or any symbolic
    // ref) may name `hooks/<name>` as its branch, and libgit2 then writes
    // the new commit id through the link. `core.hooksPath` is the way to
    // keep hooks in the project.
    let e = Repository::open(&root).expect_err("a linked hook");
    assert!(
        e.to_string()
            .contains(".git/hooks/pre-commit is a symbolic link"),
        "{e}"
    );
    assert!(e.to_string().contains("core.hooksPath"), "{e}");
}

/// A symbolic link in any folder named `hooks` is a place where libgit2
/// writes when a ref names it: a shared `HEAD` of `ref: refs/heads/hooks/x`
/// (with a decoy `HEAD` file next to that `hooks` folder), or of
/// `ref: hooks/x` in the real hooks folder, made a commit write the commit
/// id and the reflog line through the links, outside the project.
#[cfg(unix)]
#[test]
fn a_ref_named_like_a_hook_cannot_write_through_a_link() {
    use std::os::unix::fs::symlink;
    type Layout = fn(&Path, &Path);
    let layouts: [(&str, Layout); 4] = [
        ("refs/heads/hooks with decoy HEAD files", |root, outside| {
            let g = root.join(".git");
            fs::create_dir_all(g.join("refs/heads/hooks")).expect("dir");
            fs::create_dir_all(g.join("logs/refs/heads/hooks")).expect("dir");
            fs::write(g.join("refs/heads/HEAD"), "ref: refs/heads/main\n").expect("decoy");
            fs::write(g.join("logs/refs/heads/HEAD"), "").expect("decoy");
            symlink(outside.join("ref"), g.join("refs/heads/hooks/x")).expect("link");
            symlink(outside.join("log"), g.join("logs/refs/heads/hooks/x")).expect("link");
            fs::write(g.join("HEAD"), "ref: refs/heads/hooks/x\n").expect("head");
        }),
        ("the real hooks folder", |root, outside| {
            let g = root.join(".git");
            fs::create_dir_all(g.join("hooks")).expect("dir");
            symlink(outside.join("ref"), g.join("hooks/x")).expect("link");
            fs::write(g.join("HEAD"), "ref: hooks/x\n").expect("head");
        }),
        (
            "the real hooks folder, through a branch",
            |root, outside| {
                let g = root.join(".git");
                fs::create_dir_all(g.join("hooks")).expect("dir");
                symlink(outside.join("ref"), g.join("hooks/x")).expect("link");
                fs::write(g.join("refs/heads/main"), "ref: hooks/x\n").expect("ref");
            },
        ),
        ("a module repository's hooks folder", |root, outside| {
            let m = root.join(".git/modules/m");
            fs::create_dir_all(m.join("refs/heads/hooks")).expect("dir");
            fs::create_dir_all(m.join("objects")).expect("dir");
            fs::write(m.join("HEAD"), "ref: refs/heads/hooks/x\n").expect("head");
            fs::write(m.join("refs/heads/HEAD"), "").expect("decoy");
            symlink(outside.join("ref"), m.join("refs/heads/hooks/x")).expect("link");
        }),
    ];
    for (what, plant) in layouts {
        let dir = tempfile::tempdir().expect("tmp");
        let (root, outside, repo) = project(dir.path());
        drop(repo);
        let head = fs::read_to_string(root.join(".git/refs/heads/main")).expect("main");
        fs::write(outside.join("ref"), &head).expect("write");
        fs::write(outside.join("log"), "").expect("write");
        plant(&root, &outside);
        write(&root, "b.txt", "b\n");
        let r = Repository::open(&root).and_then(|r| {
            r.status()?;
            r.stage_all()?;
            r.commit("Second", false)
        });
        let after_ref = fs::read_to_string(outside.join("ref")).expect("read");
        let after_log = fs::read_to_string(outside.join("log")).expect("read");
        assert_eq!(after_ref, head, "{what}: commit id written outside ({r:?})");
        assert_eq!(after_log, "", "{what}: reflog written outside ({r:?})");
        let e = r.expect_err(what);
        assert!(e.to_string().contains("is a symbolic link"), "{what}: {e}");
    }
}

/// A submodule's `.git` file may point into `.git/modules`, but not through a
/// symbolic link planted there: libgit2 (and a check that follows links)
/// would open the repository the link leads to.
#[cfg(unix)]
#[test]
fn a_submodule_git_file_cannot_point_through_a_link_in_git_modules() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    drop(repo);
    // The submodule's repository moved outside, with an include tripwire.
    let subgit = outside.join("subgit");
    fs::rename(root.join("sub/.git"), &subgit).expect("move");
    let wire = Tripwire::new(outside.join("include-pipe"));
    let clean = fs::read(subgit.join("config")).expect("read");
    let mut text = clean.clone();
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    // A module folder that looks real, with the link in one of its subfolders.
    fs::create_dir_all(root.join(".git/modules/sub/hooks")).expect("dir");
    write(&root, ".git/modules/sub/HEAD", "ref: refs/heads/main\n");
    symlink(&subgit, root.join(".git/modules/sub/hooks/evil")).expect("link");
    fs::write(
        root.join("sub/.git"),
        "gitdir: ../.git/modules/sub/hooks/evil\n",
    )
    .expect("write");
    write(&root, "sub/a.txt", "changed\n");
    // With a plain configuration behind the link, nothing else would stop it.
    fs::write(subgit.join("config"), &clean).expect("write");
    let e = Repository::open(&root)
        .and_then(|r| r.status())
        .expect_err("plain repository behind a link in .git/modules");
    assert!(e.to_string().contains("symbolic link"), "{e}");
    fs::write(subgit.join("config"), &text).expect("write");
    let r = Repository::open(&root).and_then(|r| r.status());
    let touched = wire.release();
    assert!(!touched, "libgit2 opened the repository behind the link");
    let e = r.expect_err("link in .git/modules");
    assert!(e.to_string().contains("symbolic link"), "{e}");
}

/// Run `Repository::open(root)` and `status` with a time limit. A FIFO that
/// something opens blocks; it is unblocked here so that the test ends.
#[cfg(unix)]
fn open_and_status_within(root: &Path, fifo: &Path) -> Result<GitResult<()>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let r = root.to_path_buf();
    let worker = std::thread::spawn(move || {
        let out = Repository::open(&r).and_then(|repo| repo.status().map(|_| ()));
        let _ = tx.send(out);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(out) => {
            worker.join().expect("join");
            Ok(out)
        }
        Err(_) => {
            // Give the blocked reader a writer and an end of file, until it
            // returns.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !worker.is_finished() && std::time::Instant::now() < deadline {
                if let Ok(f) = fs::OpenOptions::new().read(true).write(true).open(fifo) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    drop(f);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(format!("opening the project hung on {}", fifo.display()))
        }
    }
}

/// A FIFO or device where Git expects a file makes libgit2 (or the app's own
/// configuration check) block for ever, which hangs the Source Control
/// refresh. Only regular files and folders are accepted in a Git folder.
#[cfg(unix)]
#[test]
fn special_files_in_a_git_folder_are_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    drop(repo);
    fs::create_dir_all(root.join(".git/modules/m")).expect("dir");
    write(&root, ".git/modules/m/HEAD", "ref: refs/heads/main\n");
    for rel in [
        ".git/config",
        ".git/HEAD",
        ".git/info/exclude",
        ".git/modules/m/HEAD",
        ".git/modules/m/config",
        "sub/.git/config",
        "sub/.git/info/exclude",
        ".gitmodules",
    ] {
        let p = root.join(rel);
        let saved = dir.path().join("saved");
        let existed = fs::symlink_metadata(&p).is_ok();
        if existed {
            fs::rename(&p, &saved).expect("move away");
        }
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("dir");
        }
        let status = std::process::Command::new("mkfifo")
            .arg(&p)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        write(&root, "sub/a.txt", "changed\n");
        let out = open_and_status_within(&root, &p);
        fs::remove_file(&p).expect("rm");
        if existed {
            fs::rename(&saved, &p).expect("move back");
        }
        let e = out.expect(rel).expect_err(rel);
        assert!(e.to_string().contains("not a regular file"), "{rel}: {e}");
    }
    Repository::open(&root)
        .expect("opens without the special files")
        .status()
        .expect("status");
}

/// A `..` after a name is resolved by the system through that name, which
/// may be a symbolic link to elsewhere: it is never worked out as text.
#[cfg(unix)]
#[test]
fn a_parent_step_after_a_linked_name_is_not_worked_out_as_text() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tmp");
    let (root, outside, repo) = project(dir.path());
    add_gitlink(&root, &repo);
    drop(repo);
    let original = fs::read(root.join(".git/config")).expect("read");

    // core.excludesFile = <root>/x/../ignore, with x a link to outside/a.
    fs::create_dir_all(outside.join("a")).expect("dir");
    let wire = Tripwire::new(outside.join("ignore"));
    symlink(outside.join("a"), root.join("x")).expect("link");
    let mut text = original.clone();
    text.extend_from_slice(
        format!("[core]\n\texcludesFile = {}/x/../ignore\n", root.display()).as_bytes(),
    );
    fs::write(root.join(".git/config"), &text).expect("write");
    let r = Repository::open(&root).and_then(|r| r.status());
    assert!(
        !wire.release(),
        "libgit2 read the ignore file through the link"
    );
    let e = r.expect_err("excludesFile through a link");
    assert!(e.to_string().contains("excludesFile"), "{e}");
    fs::write(root.join(".git/config"), &original).expect("restore");
    fs::remove_file(root.join("x")).expect("rm");

    // core.worktree = ../x/.. in the project's .git, with x a link.
    symlink(outside.join("a"), root.join("x")).expect("link");
    let mut text = original.clone();
    text.extend_from_slice(b"[core]\n\tworktree = ../x/..\n");
    fs::write(root.join(".git/config"), &text).expect("write");
    let e = Repository::open(&root).expect_err("worktree through a link");
    assert!(e.to_string().contains("core.worktree"), "{e}");
    fs::write(root.join(".git/config"), &original).expect("restore");
    fs::remove_file(root.join("x")).expect("rm");

    // sub/.git = "gitdir: x/../../.git/modules/sub", with sub/x a link to
    // outside/a/b: the system goes to outside/.git/modules/sub.
    let elsewhere = outside.join(".git/modules");
    fs::create_dir_all(&elsewhere).expect("dir");
    fs::create_dir_all(outside.join("a/b")).expect("dir");
    fs::rename(root.join("sub/.git"), elsewhere.join("sub")).expect("move");
    let wire = Tripwire::new(outside.join("include-pipe"));
    let cfg = elsewhere.join("sub/config");
    let mut text = fs::read(&cfg).expect("read");
    text.extend_from_slice(format!("[include]\n\tpath = {}\n", wire.path.display()).as_bytes());
    fs::write(&cfg, &text).expect("write");
    symlink(outside.join("a/b"), root.join("sub/x")).expect("link");
    fs::write(root.join("sub/.git"), "gitdir: x/../../.git/modules/sub\n").expect("write");
    write(&root, "sub/a.txt", "changed\n");
    let r = Repository::open(&root).and_then(|r| r.status());
    assert!(
        !wire.release(),
        "libgit2 opened the repository the link leads to"
    );
    let e = r.expect_err("gitdir through a link");
    assert!(e.to_string().contains("sub/.git points"), "{e}");
}
