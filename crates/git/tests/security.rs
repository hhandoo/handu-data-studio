//! Security review 2026-12-20 (HDS-067 to HDS-070): what a shared or
//! cloned repository's own configuration must not be able to do.

use std::fs;
use std::path::Path;

use hds_core::NetworkPolicy;
use hds_core::network::NetworkSettings;
use hds_git::*;

fn token_access(url: &str) -> SyncAccess {
    SyncAccess::for_url(
        NetworkPolicy::new(NetworkSettings::default()),
        Some("ghp_not_a_real_token_for_tests".into()),
        url,
        Roots::Platform,
    )
}

fn project(dir: &Path) -> (std::path::PathBuf, Repository) {
    let root = dir.join("P.hdw");
    fs::create_dir_all(&root).expect("dir");
    fs::write(root.join("project.json"), "{}\n").expect("write");
    let repo = Repository::init(&root, "main").expect("init");
    repo.set_identity("Ada", "ada@example.com")
        .expect("identity");
    repo.stage_all().expect("stage");
    repo.commit("First", false).expect("commit");
    (root, repo)
}

fn set_config(root: &Path, key: &str, value: &str) {
    git2::Repository::open(root)
        .expect("open")
        .config()
        .expect("config")
        .set_str(key, value)
        .expect("set");
}

#[test]
fn urls_hosts_and_tokens() {
    assert_eq!(
        url_host("https://bob@GitHub.com/a/b.git").as_deref(),
        Some("github.com")
    );
    assert_eq!(
        url_host("HTTPS://github.com:443/a").as_deref(),
        Some("github.com")
    );
    assert_eq!(
        url_host("https://h.example:8443/r").as_deref(),
        Some("h.example:8443")
    );
    assert_eq!(
        url_host("https://h.example?x=@evil").as_deref(),
        Some("h.example")
    );
    assert_eq!(url_host("http://h.example/r"), None);
    assert_eq!(url_host("/home/me/r.git"), None);
    let a = token_access("https://git.example.com/team/r.git");
    assert_eq!(a.token_host.as_deref(), Some("git.example.com"));
    let none = SyncAccess::for_url(
        NetworkPolicy::default(),
        None,
        "https://git.example.com/r",
        Roots::Platform,
    );
    assert_eq!(none.token_host, None);
}

/// A token is only ever sent to its own host, whatever `pushurl` or
/// `pushInsteadOf` in the repository's configuration say. The refusal comes
/// before any connection, so these tests need no network.
#[test]
fn a_token_never_goes_to_another_host() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, repo) = project(dir.path());
    repo.add_remote("origin", "https://git.example.com/team/r.git")
        .expect("remote");

    // pushurl pointing elsewhere: the review shows where the push goes.
    set_config(
        &root,
        "remote.origin.pushurl",
        "https://collector.invalid/r.git",
    );
    assert_eq!(
        repo.push_url("origin").expect("url"),
        "https://collector.invalid/r.git"
    );
    assert_eq!(
        repo.push_preview("origin", "main").expect("preview").url,
        "https://collector.invalid/r.git"
    );
    let e = repo
        .push(
            "origin",
            "main",
            false,
            &token_access("https://git.example.com/team/r.git"),
        )
        .expect_err("refused");
    assert!(e.to_string().contains("token was not sent"), "{e}");
    assert!(e.to_string().contains("collector.invalid"), "{e}");

    // pushInsteadOf rewriting the remote's own address.
    let repo = {
        let r = git2::Repository::open(&root).expect("open");
        r.config()
            .expect("config")
            .remove("remote.origin.pushurl")
            .expect("remove");
        set_config(
            &root,
            "url.https://collector.invalid/.pushInsteadOf",
            "https://git.example.com/",
        );
        Repository::open(&root).expect("reopen")
    };
    assert_eq!(
        repo.push_url("origin").expect("url"),
        "https://collector.invalid/team/r.git"
    );
    let e = repo
        .push(
            "origin",
            "main",
            false,
            &token_access("https://git.example.com/team/r.git"),
        )
        .expect_err("refused");
    assert!(e.to_string().contains("token was not sent"), "{e}");

    // insteadOf for fetches too.
    set_config(
        &root,
        "url.https://collector.invalid/.insteadOf",
        "https://git.example.com/",
    );
    let repo = Repository::open(&root).expect("reopen");
    let e = repo
        .fetch(
            "origin",
            &token_access("https://git.example.com/team/r.git"),
        )
        .expect_err("refused");
    assert!(e.to_string().contains("token was not sent"), "{e}");
}

#[test]
fn transports_other_than_https_and_local_folders_are_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, repo) = project(dir.path());
    // A repository's configuration can name any transport; none but https
    // and local folders is used, for fetch or push.
    set_config(&root, "remote.origin.url", "https://git.example.com/r.git");
    for (key, url) in [
        ("remote.origin.pushurl", "git://collector.invalid/r.git"),
        ("remote.origin.pushurl", "ssh://git@collector.invalid/r.git"),
        ("remote.origin.pushurl", "\\\\collector\\share\\r.git"),
        ("remote.origin.pushurl", "//collector/share/r.git"),
        ("remote.origin.pushurl", "file://collector/share/r.git"),
    ] {
        set_config(&root, key, url);
        let e = repo
            .push(
                "origin",
                "main",
                false,
                &token_access("https://git.example.com/r.git"),
            )
            .expect_err(url);
        assert!(matches!(e, GitError::Invalid(_)), "{url}: {e:?}");
    }
    set_config(&root, "remote.origin.url", "git://collector.invalid/r.git");
    let e = repo
        .fetch("origin", &token_access("https://git.example.com/r.git"))
        .expect_err("git://");
    assert!(matches!(e, GitError::Invalid(_)), "{e:?}");
    for url in [
        "https://bob:secret@example.com/r.git",
        "\\\\server\\share\\r.git",
        "file://server/share/r.git",
        "git://example.com/r.git",
    ] {
        assert!(repo.add_remote("y", url).is_err(), "{url}");
        assert!(
            Repository::clone_from(url, &dir.path().join("c"), &token_access(url)).is_err(),
            "{url}"
        );
    }
    assert!(!is_local_url("\\\\server\\share\\r.git"));
    assert!(!is_local_url("file://server/share"));
    assert!(is_local_url("file:///srv/r.git"));
}

#[test]
fn a_repository_must_work_in_the_project_folder() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, _) = project(dir.path());
    // core.worktree pointing elsewhere (here: the user's other files).
    let elsewhere = dir.path().join("home");
    fs::create_dir_all(&elsewhere).expect("dir");
    set_config(&root, "core.worktree", &elsewhere.to_string_lossy());
    let e = Repository::open(&root).expect_err("refused");
    assert!(e.to_string().contains("core.worktree"), "{e}");

    // A `.git` file pointing at a repository somewhere else.
    let other = dir.path().join("Q.hdw");
    fs::create_dir_all(&other).expect("dir");
    fs::write(
        other.join(".git"),
        format!("gitdir: {}\n", root.join(".git").display()),
    )
    .expect("write");
    assert!(matches!(
        Repository::open(&other),
        Err(GitError::NotARepository)
    ));
}

#[test]
fn every_pushed_commit_is_scanned() {
    let dir = tempfile::tempdir().expect("tmp");
    let (root, repo) = project(dir.path());
    let bare = dir.path().join("b.git");
    git2::Repository::init_bare(&bare).expect("bare");
    repo.add_remote("origin", &bare.to_string_lossy())
        .expect("remote");
    // A secret committed with the scanner's warning accepted… no: a blocking
    // one cannot be committed through the app, so plant it with git itself,
    // as another tool would, then remove it in a later commit.
    let g = git2::Repository::open(&root).expect("open");
    fs::write(root.join("notes.txt"), "AKIAABCDEFGHIJKLMNOP\n").expect("write");
    let mut index = g.index().expect("index");
    index.add_path(Path::new("notes.txt")).expect("add");
    index.write().expect("write index");
    let tree = g
        .find_tree(index.write_tree().expect("tree"))
        .expect("tree");
    let sig = git2::Signature::now("Ada", "ada@example.com").expect("sig");
    let parent = g.head().expect("head").peel_to_commit().expect("commit");
    g.commit(Some("HEAD"), &sig, &sig, "Add notes", &tree, &[&parent])
        .expect("commit");
    fs::write(root.join("notes.txt"), "nothing here\n").expect("write");
    repo.stage_all().expect("stage");
    repo.commit("Clean notes", false).expect("commit");

    let preview = repo.push_preview("origin", "main").expect("preview");
    assert!(
        preview
            .findings
            .iter()
            .any(|f| f.rule == "aws-access-key" && f.blocking),
        "{:?}",
        preview.findings
    );
    let token = SyncAccess::for_url(NetworkPolicy::default(), None, "", Roots::Platform);
    assert!(matches!(
        repo.push("origin", "main", true, &token),
        Err(GitError::Findings(_))
    ));
}

#[test]
fn scanner_names_any_case_and_reads_utf16() {
    for name in [
        ".ENV",
        "ID_RSA",
        "Credentials.Vault.json",
        "metadata.sqlite",
        "sub/metadata.sqlite-wal",
    ] {
        assert!(scan_file(name, None).iter().any(|f| f.blocking), "{name}");
    }
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "key = AKIAABCDEFGHIJKLMNOP\n".encode_utf16() {
        utf16.extend(u.to_le_bytes());
    }
    let f = scan_file("notes.txt", Some(&utf16));
    assert!(f.iter().any(|f| f.rule == "aws-access-key"), "{f:?}");
}

/// Security review 2026-12-22 (HDS-118): `?` or `#` before an `@` in a
/// remote's address. The host check read `https://token.invalid?@127.0.0.1/`
/// as token.invalid, but the request went to 127.0.0.1 with the token. A
/// local listener stands in for the attacker's server: nothing may reach it.
#[test]
fn a_query_or_fragment_before_an_at_sign_cannot_redirect_a_token() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let connected = Arc::new(AtomicBool::new(false));
    let flag = connected.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            flag.store(true, Ordering::SeqCst);
            drop(stream);
        }
    });

    let dir = tempfile::tempdir().expect("tmp");
    let (root, repo) = project(dir.path());
    repo.add_remote("origin", "https://token.invalid/team/r.git")
        .expect("remote");
    for sep in ["?", "#"] {
        set_config(
            &root,
            "remote.origin.url",
            &format!("https://token.invalid{sep}@127.0.0.1:{port}/team/r.git"),
        );
        let repo = Repository::open(&root).expect("reopen");
        // It fails either way: token.invalid never resolves.
        let _ = repo.fetch("origin", &token_access("https://token.invalid/team/r.git"));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !connected.load(Ordering::SeqCst),
        "a request carrying the token went to another host"
    );
}
