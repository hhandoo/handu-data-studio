//! GitHub sign-in through the bridge against the local device-flow server.
//!
//! Ignored by default: it needs `scripts/github-device-flow-test-server.py`
//! (docs/development/git-https-test.md). Set `HDS_TEST_DEVICE_URL` and
//! `HDS_TEST_GIT_CA`, then run with `--include-ignored`.

use hds_bridge::api::{app, connections, git, projects};
use hds_git::Roots;

#[test]
#[ignore = "needs the local device-flow server (HDS_TEST_DEVICE_URL)"]
fn signing_in_saves_a_token_for_github() {
    let url = std::env::var("HDS_TEST_DEVICE_URL").expect("HDS_TEST_DEVICE_URL");
    let pem =
        std::fs::read(std::env::var("HDS_TEST_GIT_CA").expect("HDS_TEST_GIT_CA")).expect("ca");
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    projects::create_project(dir.path().display().to_string(), "Shared".into()).expect("project");
    git::git_init(String::new()).expect("init");
    git::git_add_remote(
        "origin".into(),
        "https://github.com/example/shared.git".into(),
    )
    .expect("remote");

    // Without a build-time client id, sign-in is not offered.
    assert!(!git::git_github_sign_in_available());
    let e = git::git_github_start_sign_in()
        .err()
        .expect("not configured");
    assert!(
        e.to_string().contains("no GitHub sign-in configured"),
        "{e}"
    );

    // The token is checked to be storable before anything is sent.
    let e = git::git_github_poll_sign_in("file".into())
        .err()
        .expect("no vault");
    assert!(e.to_string().contains("credential file"), "{e}");
    connections::create_credential_file("correct horse battery".into()).expect("vault");
    let e = git::git_github_poll_sign_in("file".into())
        .err()
        .expect("nothing started");
    assert!(e.to_string().contains("start signing in first"), "{e}");
    let code = git::start_sign_in_with(&url, "Iv1.test", Roots::Pem(pem.clone())).expect("code");
    assert_eq!(code.user_code, "WDJB-MJHT");
    assert_eq!(code.verification_uri, "https://github.com/login/device");
    assert_eq!(
        git::git_github_poll_sign_in("file".into())
            .expect("1")
            .state,
        "pending"
    );
    let slow = git::git_github_poll_sign_in("file".into()).expect("2");
    assert_eq!((slow.state.as_str(), slow.interval_secs), ("pending", 2));
    assert!(!git::git_status().expect("status").remotes[0].has_token);
    assert_eq!(
        git::git_github_poll_sign_in("file".into())
            .expect("3")
            .state,
        "signed_in"
    );
    assert!(
        git::git_status().expect("status").remotes[0].has_token,
        "the token is saved for github.com"
    );
    // The sign-in is over: polling again needs a new start.
    assert!(git::git_github_poll_sign_in("file".into()).is_err());

    // Declined and cancelled sign-ins save nothing.
    git::git_forget_token("https://github.com/".into()).expect("forget");
    git::start_sign_in_with(&url, "denied", Roots::Pem(pem.clone())).expect("code");
    assert_eq!(
        git::git_github_poll_sign_in("file".into())
            .expect("d")
            .state,
        "denied"
    );
    git::start_sign_in_with(&url, "Iv1.test", Roots::Pem(pem.clone())).expect("code");
    git::git_github_cancel_sign_in();
    assert!(git::git_github_poll_sign_in("file".into()).is_err());
    assert!(!git::git_status().expect("status").remotes[0].has_token);

    // Offline mode stops sign-in before anything is sent.
    let mut net = app::get_network_settings().expect("net");
    net.offline_mode = true;
    app::set_network_settings(net).expect("offline");
    let e = git::start_sign_in_with(&url, "Iv1.test", Roots::Pem(pem))
        .err()
        .expect("offline");
    assert!(e.to_string().contains("offline mode"), "{e}");
}
