//! The background runtime: connections a run opens without the app, and
//! the real `hds-runtime` process leading schedules while the "app" (a
//! second scheduler on the same files) defers to it.
#![cfg(unix)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hds_connectors::profiles::set_profile_config;
use hds_connectors::{ConnectionConfig, Driver, TlsConfig, TlsMode};
use hds_core::AppPaths;
use hds_core::network::NetworkSettings;
use hds_credentials::{CredentialRef, Secret, SecretStore, SessionVault};
use hds_metadata::{AppStore, StoredConnection};
use hds_runtime::{
    Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken, JobHost, JobService,
    Pipeline, RunStore, ThreadSleeper,
};
use hds_scheduler::{Ledger, Schedule, SystemClock, TargetRow, TriggerDefinition};
use hds_service::unattended::{PREF_NETWORK, set_connection_allowed};
use hds_service::{Client, IpcError, RunHost, RunWarehouses, RuntimeDir, UnattendedConnections};
use parking_lot::Mutex;
use serde_json::{Value, json};

fn sqlite_profile(store: &AppStore, name: &str, file: &Path) -> StoredConnection {
    // The connector opens existing database files only.
    if !file.exists() {
        std::fs::write(file, b"").expect("db file");
    }
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = file.display().to_string();
    let mut p = StoredConnection::new(name, "sqlite", Value::Null);
    set_profile_config(&mut p, &cfg).expect("config");
    store.save_connection(&p).expect("save")
}

fn sql_on(conn: &str, sql: &str) -> Activity {
    Activity::new(
        "load",
        ActivityKind::Sql {
            connection_id: conn.into(),
            database: String::new(),
            sql: sql.into(),
        },
    )
}

fn ctx() -> ActivityContext {
    ActivityContext {
        pipeline_id: "p1".into(),
        run_id: 1,
        attempt: 1,
        variables: Default::default(),
        cancel: CancelToken::new(),
    }
}

#[test]
fn runs_open_only_allowed_connections_with_passwords_from_the_os_vault() {
    let dir = tempfile::tempdir().expect("tmp");
    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let db = dir.path().join("sales.sqlite");
    let sales = sqlite_profile(&store, "Sales", &db);
    let store = Arc::new(Mutex::new(store));
    let vault: Arc<dyn SecretStore> = Arc::new(SessionVault::default());
    let host = |s: &Arc<Mutex<AppStore>>| {
        RunHost::new(
            Arc::new(UnattendedConnections::new(s.clone(), vault.clone())),
            Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
            Err("no project".into()),
        )
    };

    // Not allowed: refused, by name, and nothing is opened.
    let h = host(&store);
    let err = h
        .run(&sql_on(&sales.id, "CREATE TABLE t(x INT)"), &ctx())
        .expect_err("not allowed");
    assert!(
        err.contains("\"Sales\" may not be opened without the app"),
        "{err}"
    );

    set_connection_allowed(&store.lock(), &sales.id, true).expect("allow");
    let out = h
        .run(
            &sql_on(
                &sales.id,
                "CREATE TABLE t(x INT); INSERT INTO t VALUES (1), (2)",
            ),
            &ctx(),
        )
        .expect("runs");
    assert_eq!(out["statements"], json!(2));
    // Local DuckDB activities share one session for the run.
    let local = |sql: &str| {
        Activity::new(
            "l",
            ActivityKind::Sql {
                connection_id: String::new(),
                database: String::new(),
                sql: sql.into(),
            },
        )
    };
    h.run(&local("CREATE TABLE k AS SELECT 7 AS v"), &ctx())
        .expect("local");
    h.run(&local("SELECT * FROM k"), &ctx())
        .expect("same session");
    let copy = Activity::new(
        "c",
        ActivityKind::Copy {
            connection_id: sales.id.clone(),
            database: String::new(),
            sql: "SELECT x FROM t ORDER BY x".into(),
            dest: dir.path().join("t.csv").display().to_string(),
            format: "csv".into(),
            overwrite: false,
        },
    );
    assert_eq!(h.run(&copy, &ctx()).expect("copy")["rows"], json!(2));
    let again = h.run(&copy, &ctx()).expect_err("exists");
    assert!(again.contains("already exists"), "{again}");
    h.close();
    let recipe = Activity::new(
        "r",
        ActivityKind::RunRecipe {
            recipe_id: "r1".into(),
            dest: dir.path().join("r.csv").display().to_string(),
            format: "csv".into(),
            overwrite: true,
            recipe_sha256: String::new(),
        },
    );
    assert_eq!(
        h.run(&recipe, &ctx()).expect_err("no project"),
        "no project"
    );

    // Turning it off again applies to the next connection opened.
    set_connection_allowed(&store.lock(), &sales.id, false).expect("disallow");
    assert!(
        host(&store)
            .run(&sql_on(&sales.id, "SELECT 1"), &ctx())
            .is_err()
    );

    // A password in the encrypted credential file cannot be used.
    let mut locked = sqlite_profile(&store.lock(), "Locked", &db);
    locked.credential_ref = Some("ref-1".into());
    locked.credential_store = "file".into();
    let locked = store.lock().save_connection(&locked).expect("save");
    set_connection_allowed(&store.lock(), &locked.id, true).expect("allow");
    let err = host(&store)
        .run(&sql_on(&locked.id, "SELECT 1"), &ctx())
        .expect_err("file vault");
    assert!(err.contains("encrypted credential file"), "{err}");

    // Remote connections follow the network settings.
    let mut pg = StoredConnection::new("Warehouse", "postgres", Value::Null);
    let mut cfg = ConnectionConfig::new(Driver::Postgres);
    cfg.host = "db.example.invalid".into();
    set_profile_config(&mut pg, &cfg).expect("config");
    let pg = store.lock().save_connection(&pg).expect("save");
    set_connection_allowed(&store.lock(), &pg.id, true).expect("allow");
    store
        .lock()
        .set_pref(
            PREF_NETWORK,
            &NetworkSettings {
                block_database_connections: true,
                ..Default::default()
            },
        )
        .expect("pref");
    let err = host(&store)
        .run(&sql_on(&pg.id, "SELECT 1"), &ctx())
        .expect_err("blocked");
    assert!(err.starts_with("connection \"Warehouse\""), "{err}");
}

/// With `HDS_TEST_PG` set: a password saved in the (stand-in) OS vault
/// opens a PostgreSQL connection without the app.
#[test]
fn a_postgres_password_comes_from_the_os_vault() {
    let Ok(raw) = std::env::var("HDS_TEST_PG") else {
        eprintln!("HDS_TEST_PG not set; skipped");
        return;
    };
    let mut cfg = ConnectionConfig::new(Driver::Postgres);
    let mut pw = String::new();
    for kv in raw.split_whitespace() {
        if let Some((k, v)) = kv.split_once('=') {
            match k {
                "host" => cfg.host = v.into(),
                "port" => cfg.port = v.parse().expect("port"),
                "user" => cfg.username = v.into(),
                "password" => pw = v.into(),
                "dbname" => cfg.database = v.into(),
                _ => {}
            }
        }
    }
    cfg.tls = TlsConfig {
        mode: TlsMode::Disable,
        ..Default::default()
    };
    let dir = tempfile::tempdir().expect("tmp");
    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let vault = Arc::new(SessionVault::default());
    let key = CredentialRef::generate();
    vault.put(&key, &Secret::new(pw)).expect("put");
    let mut p = StoredConnection::new("PG", "postgres", Value::Null);
    set_profile_config(&mut p, &cfg).expect("config");
    p.credential_ref = Some(key.as_str().to_string());
    p.credential_store = "os".into();
    let p = store.save_connection(&p).expect("save");
    set_connection_allowed(&store, &p.id, true).expect("allow");
    let h = RunHost::new(
        Arc::new(UnattendedConnections::new(
            Arc::new(Mutex::new(store)),
            vault,
        )),
        Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
        Err(String::new()),
    );
    let out = h.run(&sql_on(&p.id, "SELECT 1"), &ctx()).expect("runs");
    assert_eq!(out["statements"], json!(1));
    h.close();
}

// ---- the process ----------------------------------------------------------------------

/// The "app" side never runs anything in these tests.
struct NoHost;

impl JobHost for NoHost {
    fn host_for(&self, _: i64, _: &TargetRow) -> Arc<dyn ActivityHost> {
        Arc::new(Refuse)
    }
    fn finished(&self, _: i64) {}
}

struct Refuse;

impl ActivityHost for Refuse {
    fn run(&self, _: &Activity, _: &ActivityContext) -> Result<Value, String> {
        Err("the app ran this; the runtime should have".into())
    }
}

fn spawn(paths: &AppPaths) -> Child {
    Command::new(env!("CARGO_BIN_EXE_hds-runtime"))
        .arg("run")
        .arg("--data-dir")
        .arg(&paths.data_dir)
        .arg("--log-dir")
        .arg(&paths.log_dir)
        .arg("--cache-dir")
        .arg(&paths.cache_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hds-runtime")
}

fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_exit(child: &mut Child, secs: u64) -> std::process::ExitStatus {
    until("the runtime to exit", secs, || {
        child.try_wait().expect("wait")
    })
}

#[test]
fn the_runtime_process_leads_runs_and_stops_while_the_app_defers() {
    let root = tempfile::tempdir().expect("tmp");
    let paths = AppPaths::rooted_at(root.path());
    paths.ensure().expect("dirs");
    let db = root.path().join("orders.sqlite");
    let conn_id = {
        let (store, _) =
            AppStore::open(&paths.app_database(), &paths.backups_dir()).expect("store");
        let p = sqlite_profile(&store, "Orders", &db);
        set_connection_allowed(&store, &p.id, true).expect("allow");
        p.id
    };

    // The app: its own store and scheduler on the same runtime.sqlite.
    let rt = RuntimeDir::new(&paths.data_dir);
    let client = Client::new(rt.clone());
    let runtime_db = paths.data_dir.join("runtime.sqlite");
    let app_store = Arc::new(
        RunStore::open_as(
            &runtime_db,
            &paths.backups_dir(),
            Arc::new(SystemClock),
            "app:test",
        )
        .expect("store"),
    );
    let app = Arc::new(JobService::new(
        Ledger::open(&runtime_db, &paths.backups_dir()).expect("ledger"),
        app_store.clone(),
        Arc::new(SystemClock),
        "app:test",
        Arc::new(NoHost),
        Arc::new(ThreadSleeper),
        2,
    ));
    let probe = client.clone();
    app.set_defer(Some(Box::new(move || {
        probe.call("status", Value::Null).is_ok()
    })));
    let mut p = Pipeline::new("orders", "Load orders");
    p.activities = vec![
        sql_on(
            &conn_id,
            "CREATE TABLE IF NOT EXISTS loads(n INT); INSERT INTO loads VALUES (1)",
        ),
        Activity::new(
            "export",
            ActivityKind::Copy {
                connection_id: String::new(),
                database: String::new(),
                sql: "SELECT 42 AS answer".into(),
                dest: root.path().join("answer.csv").display().to_string(),
                format: "csv".into(),
                overwrite: true,
            },
        ),
    ];
    let def = TriggerDefinition::new(Schedule::Interval {
        every_secs: 86_400,
        anchor: chrono::Utc::now() + chrono::Duration::days(1),
    });
    app.save_trigger(
        "t",
        "Orders",
        &def,
        true,
        &p,
        &root.path().display().to_string(),
        1,
    )
    .expect("save");

    let mut child = spawn(&paths);
    let status = until("the runtime to answer", 30, || {
        client.call("status", Value::Null).ok()
    });
    assert_eq!(status["version"], json!(hds_core::APP_VERSION));
    assert!(
        status["holder"]
            .as_str()
            .expect("holder")
            .starts_with("runtime:")
    );
    until("the runtime to lead", 30, || {
        client
            .call("status", Value::Null)
            .ok()
            .filter(|s| s["leader"] == json!(true))
    });

    // A second runtime for the same folder refuses to start.
    let mut second = spawn(&paths);
    let code = wait_exit(&mut second, 30);
    assert!(!code.success());
    let mut err = String::new();
    std::io::Read::read_to_string(&mut second.stderr.take().expect("stderr"), &mut err)
        .expect("read");
    assert!(err.contains("already running"), "{err}");

    // The app defers: it does not lead while the runtime answers.
    app.step().expect("step");
    assert!(app.status().deferred && !app.status().leader);

    // A schedule saved without the app's review (by an earlier version):
    // what needs approval is refused until it is approved.
    app.run_now("t").expect("run now");
    client.call("poke", Value::Null).expect("poke");
    let refused = until("the unapproved run to finish", 60, || {
        app.history("t", 5)
            .ok()
            .and_then(|h| h.into_iter().next())
            .filter(|h| matches!(h.request_state.as_deref(), Some("succeeded" | "failed")))
    });
    assert_eq!(
        refused.request_state.as_deref(),
        Some("failed"),
        "an unreviewed schedule ran what needs approval"
    );
    let message = refused.run_message.clone().unwrap_or_default();
    assert!(message.contains("was not approved"), "{message}");
    assert!(!root.path().join("answer.csv").exists());

    // Saving the schedule in the app approves what it runs.
    let fingerprints: Vec<String> = p
        .activities
        .iter()
        .map(|a| hds_service::review::fingerprint(&a.kind))
        .collect();
    hds_service::ApprovalStore::in_data_dir(&paths.data_dir)
        .approve(&fingerprints)
        .expect("approve");

    // "Run now" from the app: the runtime carries it out with a connection
    // it opens itself.
    app.run_now("t").expect("run now");
    client.call("poke", Value::Null).expect("poke");
    let run = until("the run to finish", 60, || {
        app.history("t", 5)
            .ok()
            .and_then(|h| h.into_iter().next())
            .filter(|h| h.run_id != refused.run_id)
            .filter(|h| matches!(h.request_state.as_deref(), Some("succeeded" | "failed")))
    });
    assert_eq!(
        run.request_state.as_deref(),
        Some("succeeded"),
        "{:?}",
        run.run_message
    );
    let run_id = run.run_id.expect("run id");
    assert_eq!(run.run_status.as_deref(), Some("succeeded"));
    let host = app_store.run_host(run_id).expect("host").expect("recorded");
    assert!(host.starts_with("runtime:"), "{host}");
    assert_eq!(
        std::fs::read_to_string(root.path().join("answer.csv")).expect("csv"),
        "answer\n42\n"
    );
    assert!(std::fs::metadata(&db).expect("db").len() > 0);
    assert_eq!(
        client
            .call("cancel_run", json!({ "run_id": run_id }))
            .expect("cancel"),
        json!(false),
        "the run already ended"
    );
    assert!(matches!(
        client.call("cancel_run", json!({ "run_id": "x" })),
        Err(IpcError::Refused(_))
    ));

    // The command-line client.
    let out = Command::new(env!("CARGO_BIN_EXE_hds-runtime"))
        .args(["status", "--data-dir"])
        .arg(&paths.data_dir)
        .output()
        .expect("status");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"leader\": true"));

    // Stopping gives the lease up: the app leads again at once.
    let out = Command::new(env!("CARGO_BIN_EXE_hds-runtime"))
        .args(["stop", "--data-dir"])
        .arg(&paths.data_dir)
        .output()
        .expect("stop");
    assert!(out.status.success());
    assert!(wait_exit(&mut child, 30).success());
    assert!(!rt.socket().exists());
    assert_eq!(
        client.call("status", Value::Null),
        Err(IpcError::NotRunning)
    );
    assert!(app.step().expect("step").tick.leader);
    assert!(!app.status().deferred);

    // SIGTERM (what systemd and a package upgrade send) stops it cleanly
    // too, with the status the unit treats as success and restarts after
    // when systemd did not ask for the stop.
    app.stop(Duration::from_secs(1));
    let mut child = spawn(&paths);
    until("the runtime to lead again", 30, || {
        client
            .call("status", Value::Null)
            .ok()
            .filter(|s| s["leader"] == json!(true))
    });
    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .expect("kill");
    assert!(killed.success());
    assert_eq!(
        wait_exit(&mut child, 30).code(),
        Some(i32::from(hds_service::systemd::EXIT_TERMINATED))
    );
    assert!(!rt.socket().exists());
}

#[test]
fn a_scheduled_recipe_runs_only_as_it_was_when_the_schedule_was_saved() {
    let dir = tempfile::tempdir().expect("tmp");
    let project = dir.path().join("project");
    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount\n1,10\n2,20\n").expect("csv");
    let recipes = project.join("recipes");
    let mut recipe = hds_prep::Recipe::new(
        "r1",
        "Orders",
        hds_prep::Source {
            id: "in".into(),
            name: "orders".into(),
            path: csv.display().to_string(),
            ..Default::default()
        },
    );
    hds_prep::save_recipe(&recipes, &recipe).expect("save recipe");

    let mut pipeline = Pipeline::new("p1", "Nightly");
    pipeline.activities.push(Activity::new(
        "r",
        ActivityKind::RunRecipe {
            recipe_id: "r1".into(),
            dest: dir.path().join("out.csv").display().to_string(),
            format: "csv".into(),
            overwrite: true,
            // A pipeline file cannot choose its own pin: saving replaces it.
            recipe_sha256: "0".repeat(64),
        },
    ));
    let pinned = hds_service::pin_inputs(&pipeline, &project).expect("pin");
    let ActivityKind::RunRecipe { recipe_sha256, .. } = &pinned.activities[0].kind else {
        panic!("not a recipe activity");
    };
    assert_eq!(recipe_sha256.len(), 64);
    assert_ne!(*recipe_sha256, "0".repeat(64));

    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let store = Arc::new(Mutex::new(store));
    let host = RunHost::new(
        Arc::new(UnattendedConnections::new(
            store,
            Arc::new(SessionVault::default()),
        )),
        Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
        Ok(project.clone()),
    );
    let out = host
        .run(&pinned.activities[0], &ctx())
        .expect("the saved recipe runs");
    assert_eq!(out["rows"], json!(2));

    // A pull (or anyone) changes the recipe: the scheduled run refuses it.
    recipe.name = "Orders, changed".into();
    hds_prep::save_recipe(&recipes, &recipe).expect("change recipe");
    let e = host
        .run(&pinned.activities[0], &ctx())
        .expect_err("a changed recipe must not run unattended");
    assert!(e.contains("changed since this schedule was saved"), "{e}");
    // Saving the schedule again pins the new version.
    let repinned = hds_service::pin_inputs(&pipeline, &project).expect("pin");
    host.run(&repinned.activities[0], &ctx())
        .expect("the re-saved schedule runs");
    host.close();
}

#[test]
fn a_schedule_pinned_to_a_commit_runs_that_commit_or_refuses() {
    use hds_runtime::files::save_pipeline;
    let dir = tempfile::tempdir().expect("tmp");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("dir");
    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount\n1,10\n2,20\n").expect("csv");
    let recipes = project.join("recipes");
    let mut recipe = hds_prep::Recipe::new(
        "r1",
        "Orders",
        hds_prep::Source {
            id: "in".into(),
            name: "orders".into(),
            path: csv.display().to_string(),
            ..Default::default()
        },
    );
    hds_prep::save_recipe(&recipes, &recipe).expect("save recipe");
    let mut pipeline = Pipeline::new("p1", "Nightly");
    pipeline.activities.push(Activity::new(
        "r",
        ActivityKind::RunRecipe {
            recipe_id: "r1".into(),
            dest: dir.path().join("out.csv").display().to_string(),
            format: "csv".into(),
            overwrite: true,
            recipe_sha256: String::new(),
        },
    ));
    let pdir = project.join("pipelines");
    save_pipeline(&pdir, &pipeline).expect("save");

    // Not yet under version control: there is no commit to pin to.
    let e = hds_service::pin_inputs_at_commit(&project, "p1", "HEAD").expect_err("no repo");
    assert!(e.contains("not under version control"), "{e}");

    let repo = hds_git::Repository::init(&project, "main").expect("init");
    repo.set_identity("Ada", "ada@example.invalid")
        .expect("who");
    repo.stage_all().expect("stage");
    let first = repo.commit("first", false).expect("commit");

    // Later work changes the pipeline and is committed; the recipe changes
    // in the working folder only.
    let mut later = pipeline.clone();
    later
        .activities
        .push(Activity::new("w", ActivityKind::Wait { seconds: 1 }));
    save_pipeline(&pdir, &later).expect("save");
    repo.stage_all().expect("stage");
    repo.commit("second", false).expect("commit");

    let pinned = hds_service::pin_inputs_at_commit(&project, "p1", &first.short_id).expect("pin");
    assert_eq!(pinned.source_commit, first.id);
    assert_eq!(
        pinned.activities.len(),
        1,
        "the commit's pipeline, not the working copy"
    );
    let at_head = hds_service::pin_inputs_at_commit(&project, "p1", "HEAD").expect("pin");
    assert_eq!(at_head.activities.len(), 2);
    assert_ne!(
        hds_runtime::store::content_hash(&pinned).expect("hash").0,
        hds_runtime::store::content_hash(&at_head).expect("hash").0
    );
    let e = hds_service::pin_inputs_at_commit(&project, "p1", "no-such-commit").expect_err("bad");
    assert!(e.contains("no commit"), "{e}");
    let e = hds_service::pin_inputs_at_commit(&project, "missing", "HEAD").expect_err("absent");
    assert!(e.contains("missing"), "{e}");

    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let host = RunHost::new(
        Arc::new(UnattendedConnections::new(
            Arc::new(Mutex::new(store)),
            Arc::new(SessionVault::default()),
        )),
        Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
        Ok(project.clone()),
    );
    host.run(&pinned.activities[0], &ctx())
        .expect("the working recipe matches the commit");

    recipe.name = "Orders, uncommitted edit".into();
    hds_prep::save_recipe(&recipes, &recipe).expect("change recipe");
    let e = host
        .run(&pinned.activities[0], &ctx())
        .expect_err("a recipe that differs from the commit must not run");
    assert!(e.contains("changed since this schedule was saved"), "{e}");

    // Discarding the edit brings the commit's recipe back, and the run goes.
    let rel = hds_prep::recipe_path(Path::new("recipes"), "r1").expect("path");
    repo.discard(&[rel.to_string_lossy().replace('\\', "/")])
        .expect("discard");
    host.run(&pinned.activities[0], &ctx())
        .expect("the committed recipe runs again");
    host.close();
}

#[test]
fn schedules_pin_called_pipelines_and_refuse_loops() {
    use hds_runtime::files::save_pipeline;
    let dir = tempfile::tempdir().expect("tmp");
    let project = dir.path().to_path_buf();
    let pdir = project.join("pipelines");
    let call = |id: &str, child: &str| {
        Activity::new(
            id,
            ActivityKind::ExecutePipeline {
                pipeline_id: child.into(),
                parameters: Default::default(),
                pinned: None,
            },
        )
    };
    let mut leaf = Pipeline::new("leaf", "Leaf");
    leaf.activities
        .push(Activity::new("w", ActivityKind::Wait { seconds: 1 }));
    let mut middle = Pipeline::new("middle", "Middle");
    middle.activities.push(call("to_leaf", "leaf"));
    save_pipeline(&pdir, &leaf).expect("save");
    save_pipeline(&pdir, &middle).expect("save");
    let mut top = Pipeline::new("top", "Top");
    top.activities.push(call("to_middle", "middle"));

    // The whole tree is embedded as it is now; later edits do not reach it.
    let pinned = hds_service::pin_inputs(&top, &project).expect("pin");
    let ActivityKind::ExecutePipeline {
        pinned: Some(m), ..
    } = &pinned.activities[0].kind
    else {
        panic!("middle is pinned")
    };
    let ActivityKind::ExecutePipeline {
        pinned: Some(l), ..
    } = &m.activities[0].kind
    else {
        panic!("leaf is pinned inside middle")
    };
    assert_eq!(**l, leaf);
    let mut edited = leaf.clone();
    edited
        .activities
        .push(Activity::new("x", ActivityKind::Wait { seconds: 2 }));
    save_pipeline(&pdir, &edited).expect("save");
    assert_eq!(
        hds_service::project_pipeline(&project, "leaf").expect("read"),
        edited
    );
    let ActivityKind::ExecutePipeline {
        pinned: Some(m2), ..
    } = &pinned.activities[0].kind
    else {
        panic!()
    };
    assert_eq!(m2.activities.len(), 1);

    // ForEach and Until activities pin their pipeline the same way.
    let mut looped = Pipeline::new("looped", "Looped");
    looped.variables.insert("items".into(), json!([1]));
    looped.activities.push(Activity::new(
        "each",
        ActivityKind::ForEach {
            items: "variables.items".into(),
            pipeline_id: "middle".into(),
            item_variable: "item".into(),
            parameters: Default::default(),
            parallel: 1,
            pinned: None,
        },
    ));
    looped.activities.push(Activity::new(
        "again",
        ActivityKind::Until {
            pipeline_id: "leaf".into(),
            parameters: Default::default(),
            reference: "variables.done".into(),
            op: hds_runtime::CompareOp::Eq,
            value: json!(true),
            max_iterations: 3,
            delay_secs: 0,
            pinned: None,
        },
    ));
    let pinned_loops = hds_service::pin_inputs(&looped, &project).expect("pin");
    for a in &pinned_loops.activities {
        let mut kind = a.kind.clone();
        let (id, copy) = kind.pinned_child_mut().expect("runs a pipeline");
        let id = id.to_string();
        assert_eq!(copy.as_ref().map(|c| c.id.clone()), Some(id));
    }

    // A loop through files is refused when the schedule is saved.
    let mut back = leaf.clone();
    back.activities.push(call("again", "middle"));
    save_pipeline(&pdir, &back).expect("save");
    let err = hds_service::pin_inputs(&top, &project).expect_err("loop");
    assert_eq!(
        err,
        "pipeline middle would run itself (top → middle → leaf → middle)"
    );
    let err = hds_service::pin_inputs(
        &{
            let mut p = Pipeline::new("solo", "Solo");
            p.activities.push(call("c", "missing"));
            p
        },
        &project,
    )
    .expect_err("missing");
    assert!(err.starts_with("pipeline missing: "), "{err}");
}

#[test]
fn a_draining_stop_lets_the_run_in_progress_finish() {
    let root = tempfile::tempdir().expect("tmp");
    let paths = AppPaths::rooted_at(root.path());
    paths.ensure().expect("dirs");
    let rt = RuntimeDir::new(&paths.data_dir);
    let client = Client::new(rt.clone());
    let runtime_db = paths.data_dir.join("runtime.sqlite");
    let app_store = Arc::new(
        RunStore::open_as(
            &runtime_db,
            &paths.backups_dir(),
            Arc::new(SystemClock),
            "app:test",
        )
        .expect("store"),
    );
    let app = Arc::new(JobService::new(
        Ledger::open(&runtime_db, &paths.backups_dir()).expect("ledger"),
        app_store.clone(),
        Arc::new(SystemClock),
        "app:test",
        Arc::new(NoHost),
        Arc::new(ThreadSleeper),
        2,
    ));
    let probe = client.clone();
    app.set_defer(Some(Box::new(move || {
        probe.call("status", Value::Null).is_ok()
    })));
    let mut p = Pipeline::new("slow", "Slow");
    p.activities = vec![Activity::new("wait", ActivityKind::Wait { seconds: 3 })];
    let def = TriggerDefinition::new(Schedule::Interval {
        every_secs: 86_400,
        anchor: chrono::Utc::now() + chrono::Duration::days(1),
    });
    app.save_trigger(
        "t",
        "Slow",
        &def,
        true,
        &p,
        &root.path().display().to_string(),
        1,
    )
    .expect("save");

    let mut child = spawn(&paths);
    until("the runtime to lead", 30, || {
        client
            .call("status", Value::Null)
            .ok()
            .filter(|s| s["leader"] == json!(true))
    });
    app.step().expect("step");
    app.run_now("t").expect("run now");
    client.call("poke", Value::Null).expect("poke");
    until("the run to start", 30, || {
        app_store
            .runs("slow", 5)
            .ok()
            .and_then(|r| r.into_iter().next())
            .filter(|r| r.status == "running")
    });

    // `stop --drain`: the runtime starts nothing new and lets the run end.
    let out = Command::new(env!("CARGO_BIN_EXE_hds-runtime"))
        .args(["stop", "--drain", "--data-dir"])
        .arg(&paths.data_dir)
        .output()
        .expect("stop");
    assert!(out.status.success());
    assert!(wait_exit(&mut child, 30).success());
    let run = app_store
        .runs("slow", 5)
        .expect("runs")
        .into_iter()
        .next()
        .expect("run");
    assert_eq!(run.status, "succeeded", "{:?}", run.message);
}
