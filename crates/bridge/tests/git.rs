//! Source control through the bridge: a real app state, a project put under
//! version control, the scanner, a local shared repository, tokens in the
//! encrypted credential file and offline mode. (A separate test binary, so
//! the app state is this test's alone.)

use hds_bridge::api::{app, connections, git, projects};

#[test]
fn a_project_is_versioned_reviewed_and_pushed() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    assert!(git::git_status().is_err(), "source control needs a project");
    let p = projects::create_project(dir.path().display().to_string(), "Sales".into())
        .expect("project");
    let root = std::path::PathBuf::from(&p.path);

    let st = git::git_status().expect("status");
    assert!(!st.is_repository);
    assert!(git::git_stage_all().is_err());

    let st = git::git_init(String::new()).expect("init");
    assert!(st.is_repository);
    assert_eq!(st.branch.as_deref(), Some("main"));
    // The project's own database and local history are not offered.
    assert!(st
        .files
        .iter()
        .all(|f| !f.path.starts_with("metadata.sqlite")));
    assert!(st.files.iter().any(|f| f.path == "project.json"));

    git::git_set_identity("Ada".into(), "ada@example.com".into()).expect("identity");
    std::fs::write(root.join(".env"), "TOKEN=x\n").expect("env");
    std::fs::write(root.join(".env.local"), "TOKEN=x\n").expect("env");
    git::git_stage_all().expect("stage");
    // .env files are ignored by default; force one in to see the scanner stop it.
    let st = git::git_status().expect("status");
    assert!(st.files.iter().all(|f| !f.path.starts_with(".env")));
    std::fs::write(root.join("deploy.pem.key"), "secret").expect("key");
    git::git_stage(vec!["deploy.pem.key".into()]).expect("stage key");
    let blocked = git::git_commit("Start".into(), true).expect("commit call");
    assert!(blocked.commit.is_none());
    assert!(blocked
        .findings
        .iter()
        .any(|f| f.blocking && f.path == "deploy.pem.key"));
    git::git_unstage(vec!["deploy.pem.key".into()]).expect("unstage");
    std::fs::remove_file(root.join("deploy.pem.key")).expect("rm");

    let done = git::git_commit("Start the project".into(), false).expect("commit");
    let first = done.commit.expect("committed");
    assert_eq!(first.author, "Ada");
    assert!(git::git_status().expect("status").files.is_empty());
    assert_eq!(git::git_log(None, 0, 10).expect("log").len(), 1);
    assert!(!git::git_commit_files(first.id.clone())
        .expect("files")
        .is_empty());

    // A change, its diff, and a stash round trip.
    std::fs::write(root.join("notes.md"), "one\ntwo\n").expect("write");
    git::git_stage(vec!["notes.md".into()]).expect("stage");
    let d = git::git_diff("notes.md".into(), true).expect("diff");
    assert_eq!((d.kind.as_str(), d.added, d.removed), ("text", 2, 0));
    git::git_stash_save("wip".into(), true).expect("stash");
    assert_eq!(git::git_stashes().expect("stashes").len(), 1);
    git::git_stash_apply(0, true).expect("pop");
    assert!(git::git_stashes().expect("stashes").is_empty());
    let c = git::git_commit("Notes".into(), false).expect("commit");
    assert!(c.commit.is_some());

    // Branch, merge back.
    git::git_create_branch("feature".into(), None, true).expect("branch");
    std::fs::write(root.join("q.sql"), "select 1;\n").expect("write");
    git::git_stage_all().expect("stage");
    git::git_commit("Query".into(), false).expect("commit");
    git::git_checkout("main".into()).expect("checkout");
    let m = git::git_merge("feature".into()).expect("merge");
    assert_eq!(m.outcome, "fast_forward");
    git::git_delete_branch("feature".into(), false).expect("delete");
    assert!(git::git_resolve("q.sql".into(), "sideways".into()).is_err());

    // A shared repository in a folder: review, then push.
    let bare = dir.path().join("shared.git");
    // (The bridge has no bare-repository call; the git CLI makes one.)
    let ok = std::process::Command::new("git")
        .args(["init", "--bare", "-q"])
        .arg(&bare)
        .status()
        .expect("git");
    assert!(ok.success());
    git::git_add_remote("origin".into(), bare.display().to_string()).expect("remote");
    let preview = git::git_push_preview("origin".into(), "main".into()).expect("preview");
    assert!(preview.new_branch);
    assert_eq!(preview.commits.len(), 3);
    assert!(preview.findings.is_empty());
    assert!(!preview.blocked_offline);
    let pushed = git::git_push("origin".into(), "main".into(), false).expect("push");
    assert!(pushed.pushed);
    let st = git::git_status().expect("status");
    assert_eq!(st.upstream.as_deref(), Some("origin/main"));
    assert_eq!((st.ahead, st.behind), (0, 0));

    // A copy elsewhere, pulled back.
    let copy = dir.path().join("copy");
    git::git_clone(bare.display().to_string(), copy.display().to_string()).expect("clone");
    assert!(copy.join("q.sql").exists());
    assert_eq!(
        git::git_pull("origin".into()).expect("pull").outcome,
        "up_to_date"
    );

    // Tokens live in the encrypted credential file and are never returned.
    git::git_add_remote("hub".into(), "https://git.invalid/team/sales.git".into())
        .expect("https remote");
    assert!(
        git::git_set_token(
            "https://git.invalid/team/sales.git".into(),
            "tok".into(),
            "file".into()
        )
        .is_err(),
        "no credential file yet"
    );
    connections::create_credential_file("correct horse battery".into()).expect("vault");
    git::git_set_token(
        "https://git.invalid/team/sales.git".into(),
        "secret-token-value".into(),
        "file".into(),
    )
    .expect("token");
    let st = git::git_status().expect("status");
    let hub = st.remotes.iter().find(|r| r.name == "hub").expect("hub");
    assert!(hub.has_token && !hub.local);
    let vault = std::fs::read_to_string(dir.path().join("data").join("credentials.vault.json"))
        .unwrap_or_default();
    assert!(
        !vault.contains("secret-token-value"),
        "the token is encrypted"
    );
    let prefs = std::fs::read(dir.path().join("data").join("app.sqlite")).unwrap_or_default();
    assert!(
        !String::from_utf8_lossy(&prefs).contains("secret-token-value"),
        "the token is not in the app database"
    );

    // Offline mode: no request to the HTTPS remote, and the review says so.
    let mut net = app::get_network_settings().expect("settings");
    net.offline_mode = true;
    app::set_network_settings(net).expect("offline");
    let e = git::git_fetch("hub".into()).expect_err("offline");
    assert!(e.to_string().contains("offline mode"), "{e}");
    assert!(
        git::git_push_preview("hub".into(), "main".into())
            .expect("preview")
            .blocked_offline
    );
    // A folder remote still works offline.
    git::git_fetch("origin".into()).expect("local fetch");

    // A folder remote that only the repository's own configuration names (as
    // in a shared project, F31) is not synced with until the person adds it.
    let config = root.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).expect("config");
    text.push_str(&format!(
        "[remote \"planted\"]\n\turl = {}\n",
        // A backslash starts an escape in a Git configuration file.
        copy.display().to_string().replace('\\', "\\\\")
    ));
    std::fs::write(&config, text).expect("write config");
    let e = git::git_fetch("planted".into()).expect_err("not added in the app");
    assert!(e.to_string().contains("folder on this computer"), "{e}");
    assert!(git::git_pull("planted".into()).is_err());
    git::git_remove_remote("planted".into()).expect("remove");
    git::git_add_remote("planted".into(), copy.display().to_string()).expect("add");
    git::git_fetch("planted".into()).expect("fetch once added");

    git::git_forget_token("https://git.invalid/team/sales.git".into()).expect("forget");
    let st = git::git_status().expect("status");
    assert!(!st.remotes.iter().any(|r| r.has_token));
    assert!(git::git_add_remote("x".into(), "http://example.com/r.git".into()).is_err());
}
