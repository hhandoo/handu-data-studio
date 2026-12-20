//! The HTTPS transport against a real Git smart-HTTP server over TLS.
//!
//! Ignored by default: it needs the local test server from
//! `scripts/git-https-test-server.py` (see docs/development/git-https-test.md).
//! Set `HDS_TEST_GIT_HTTPS` to the URL of an empty bare repository it serves,
//! `HDS_TEST_GIT_CA` to the test CA's PEM file and `HDS_TEST_GIT_TOKEN` to
//! the server's token, then run with `--include-ignored`.

use std::fs;

use hds_core::NetworkPolicy;
use hds_core::network::NetworkSettings;
use hds_git::*;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn access(token: Option<String>, pem: &[u8]) -> SyncAccess {
    SyncAccess::for_url(
        NetworkPolicy::new(NetworkSettings::default()),
        token,
        &env("HDS_TEST_GIT_HTTPS"),
        Roots::Pem(pem.to_vec()),
    )
}

#[test]
#[ignore = "needs the local HTTPS Git server (HDS_TEST_GIT_HTTPS)"]
fn push_clone_and_pull_over_https() {
    let url = env("HDS_TEST_GIT_HTTPS");
    let pem = fs::read(env("HDS_TEST_GIT_CA")).expect("ca");
    let token = env("HDS_TEST_GIT_TOKEN");
    let dir = tempfile::tempdir().expect("tmp");

    let a_root = dir.path().join("a.hdw");
    fs::create_dir_all(&a_root).expect("dir");
    fs::write(a_root.join("project.json"), "{}\n").expect("write");
    let a = Repository::init(&a_root, "main").expect("init");
    a.set_identity("Ada", "ada@example.com").expect("identity");
    a.stage_all().expect("stage");
    a.commit("First", false).expect("commit");
    a.add_remote("origin", &url).expect("remote");

    // Without a token the server says so, in words.
    let e = a
        .push("origin", "main", false, &access(None, &pem))
        .expect_err("no token");
    assert!(e.to_string().contains("needs a token"), "{e}");
    let e = a
        .push("origin", "main", false, &access(Some("wrong".into()), &pem))
        .expect_err("bad token");
    assert!(e.to_string().contains("refused the token"), "{e}");
    // A certificate the app does not trust is refused.
    let e = a
        .push("origin", "main", false, &access(Some(token.clone()), b""))
        .expect_err("untrusted");
    assert!(matches!(e, GitError::Network(_)), "{e:?}");
    assert!(
        e.to_string().to_lowercase().contains("certificate") || e.to_string().contains("issuer"),
        "{e}"
    );

    a.push("origin", "main", false, &access(Some(token.clone()), &pem))
        .expect("push");

    let b_root = dir.path().join("b.hdw");
    let b =
        Repository::clone_from(&url, &b_root, &access(Some(token.clone()), &pem)).expect("clone");
    assert!(b_root.join("project.json").exists());
    b.set_identity("Grace", "grace@example.com")
        .expect("identity");
    fs::write(b_root.join("q.sql"), "select 1;\n").expect("write");
    b.stage_all().expect("stage");
    let c = b.commit("Query", false).expect("commit");
    b.push("origin", "main", false, &access(Some(token.clone()), &pem))
        .expect("push");

    let pulled = a.pull("origin", &access(Some(token), &pem)).expect("pull");
    assert_eq!(pulled.merge, MergeOutcome::FastForward { commit: c.id });
    assert!(a_root.join("q.sql").exists());

    // The same server under another name is another host: a push URL that
    // the repository's configuration points there gets no token (HDS-067).
    let other = url.replace("127.0.0.1", "localhost");
    git2::Repository::open(&a_root)
        .expect("open")
        .config()
        .expect("config")
        .set_str("remote.origin.pushurl", &other)
        .expect("pushurl");
    fs::write(a_root.join("r.sql"), "select 2;\n").expect("write");
    a.stage_all().expect("stage");
    a.commit("Another", false).expect("commit");
    let e = a
        .push(
            "origin",
            "main",
            false,
            &access(Some(token_for_tail()), &pem),
        )
        .expect_err("token not sent");
    assert!(e.to_string().contains("token was not sent"), "{e}");
}

fn token_for_tail() -> String {
    env("HDS_TEST_GIT_TOKEN")
}
