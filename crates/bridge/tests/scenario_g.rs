//! Scenario G, offline operation (Phase 9 exit), through the bridge with a
//! real app state. Offline mode is on. The test goes through:
//! - start-up;
//! - a local database (SQLite) and SQL on it;
//! - SQL in the app's analytics engine;
//! - a data model;
//! - a notebook with pandas and pyarrow (cut off from the network, ADR-0047);
//! - a pipeline with a Python script activity, run by a schedule;
//! - warehouse queries;
//! - local Git commits and a push to a folder remote;
//! - run history and the audit log.
//!
//! The HTTPS Git remote and the update check are refused without a request.
//! Then offline mode is turned off with no internet: the update check fails
//! by itself and the rest still works.
//!
//! `scripts/scenario_g.sh` runs this test in a network namespace with no
//! route out, under `strace`, and checks every connection it made. The
//! test reports a phase change by trying to connect to the Unix socket
//! [`PHASE_MARKER`], which the script looks for in the trace.
//!
//! The notebook and script parts need `HDS_TEST_PYTHON` (a Python with
//! ipykernel, pyarrow and pandas). Without it they are skipped, and the
//! test says so.

use std::time::{Duration, Instant};

use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};
use hds_bridge::api::notebooks::{self as nb, CellEventDto};
use hds_bridge::api::{
    app, audit, explorer, git, modeler, pipelines, projects, scheduler as sch, updates,
    warehouse as wh,
};
use serde_json::{json, Value};

/// A path that never exists: connecting to it marks the start of the phase
/// where offline mode is off.
#[cfg(unix)]
const PHASE_MARKER: &str = "/nonexistent/hds-scenario-g/offline-mode-off";

fn cell(id: i64, code: &str, warehouse: Option<&str>) -> (String, String) {
    let mut events: Vec<CellEventDto> = Vec::new();
    nb::kernel_execute_with(
        id,
        code.into(),
        warehouse.map(str::to_string),
        "{}".into(),
        &mut |ev| events.push(ev),
    )
    .expect("execute");
    let done = events.last().expect("events");
    let outs: Value =
        serde_json::from_str(done.outputs_json.as_deref().unwrap_or("[]")).expect("json");
    let text = outs
        .as_array()
        .expect("array")
        .iter()
        .map(|o| {
            o.get("text")
                .or_else(|| o.pointer("/data/text~1plain"))
                .or_else(|| o.get("evalue"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect();
    (done.status.clone().unwrap_or_default(), text)
}

fn wait_for_runs(trigger: &str, n: usize) -> Vec<sch::OccurrenceDto> {
    let start = Instant::now();
    loop {
        let h = sch::scheduler_history(trigger.into(), 50).expect("history");
        let done = h
            .iter()
            .filter(|o| {
                matches!(
                    o.request_state.as_deref(),
                    Some("succeeded" | "failed" | "cancelled")
                )
            })
            .count();
        if done >= n {
            return h;
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "the scheduled run did not finish"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn sqlite_settings(file: &str) -> ConnectionSettingsDto {
    ConnectionSettingsDto {
        driver: "sqlite".into(),
        host: String::new(),
        port: 0,
        database: String::new(),
        username: String::new(),
        file_path: file.into(),
        tls_mode: TlsModeDto::Disable,
        ca_cert_path: String::new(),
        client_cert_path: String::new(),
        client_key_path: String::new(),
        read_only: false,
        connect_timeout_secs: 15,
        query_timeout_secs: 0,
    }
}

/// The rest of the app answers whatever the network does.
fn local_work_still_runs() {
    let r = explorer::run_sql(1, "SELECT 40 + 2 AS answer".into(), 10).expect("sql");
    assert_eq!(r.result.rows[0][0].as_deref(), Some("42"));
    let q = wh::warehouse_query("sales".into(), "SELECT count(*) FROM orders".into(), 10)
        .expect("warehouse");
    assert_eq!(q.result.rows[0][0].as_deref(), Some("3"));
}

#[test]
fn the_app_works_offline_and_makes_no_outside_connection() {
    // In offline mode a kernel only starts cut off from the network, which
    // only Linux (Landlock) can enforce; elsewhere none starts, by design
    // (D14), so the Python parts run on Linux only.
    let python = std::env::var("HDS_TEST_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
        .filter(|_| {
            if !hds_kernel::NETWORK_BLOCK_AVAILABLE {
                eprintln!("Python parts skipped: this system cannot cut a kernel off the network");
            }
            hds_kernel::NETWORK_BLOCK_AVAILABLE
        });
    let dir = tempfile::tempdir().expect("tmp");

    // Start-up, then offline mode.
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    let mut net = app::get_network_settings().expect("settings");
    net.offline_mode = true;
    app::set_network_settings(net).expect("offline");
    let mut net = app::get_network_settings().expect("settings");
    let project = projects::create_project(dir.path().display().to_string(), "Offline".into())
        .expect("project");
    let root = std::path::PathBuf::from(&project.path);

    // A local database and SQL on it.
    let db = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&db)
        .and_then(|c| {
            c.execute_batch(
                "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT); \
                 INSERT INTO customers VALUES (1, 'Ada'), (2, 'Grace');",
            )
        })
        .expect("sqlite");
    let id = conns::save_connection(SaveConnectionRequest {
        id: None,
        name: "Shop".into(),
        folder_id: None,
        settings: sqlite_settings(&db.display().to_string()),
        color: None,
        favorite: false,
        tags: vec![],
        description: String::new(),
        password_action: PasswordAction::Keep,
        password: None,
        password_store: "os".into(),
    })
    .expect("save connection")
    .id;
    conns::connect(id.clone(), None, false, "os".into()).expect("connect offline");
    let r = conns::execute_on_connection(
        id.clone(),
        None,
        "SELECT name FROM customers ORDER BY id".into(),
        100,
    )
    .expect("query");
    assert_eq!(r.result.rows[1][0].as_deref(), Some("Grace"));

    // SQL in the analytics engine, and a data model.
    let r = explorer::run_sql(1, "SELECT sum(range) FROM range(10)".into(), 10).expect("sql");
    assert_eq!(r.result.rows[0][0].as_deref(), Some("45"));
    let model = modeler::create_model("Shop".into(), "sqlite".into()).expect("model");
    let model: Value = serde_json::from_str(&model).expect("json");
    modeler::generate_model_ddl(model.to_string()).expect("ddl");
    assert_eq!(modeler::list_models().expect("models").len(), 1);

    // A warehouse and its queries.
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "orders".into(),
        "SELECT * FROM (VALUES (1, 5.0), (2, 20.0), (3, 30.0)) t(id, amount)".into(),
    )
    .expect("orders");
    local_work_still_runs();

    // Notebooks, Python libraries, and a scheduled pipeline with a script.
    if let Some(py) = &python {
        let status = nb::python_set_interpreter(Some(py.clone())).expect("python");
        assert!(status.network_blocked, "offline mode cuts Python off");
        let doc = nb::notebook_create("Explore".into()).expect("notebook");
        let k = nb::kernel_start(doc.path.clone(), None).expect("kernel");
        let (st, text) = cell(
            k.id,
            "import hds, pandas, pyarrow\n\
             df = hds.sql('SELECT * FROM orders')\n\
             print(len(df), df.amount.sum())",
            Some("sales"),
        );
        assert_eq!(st, "ok", "{text}");
        assert_eq!(text, "3 55.0\n");
        let (st, text) = cell(
            k.id,
            "import socket\n\
             try:\n    socket.create_connection(('192.0.2.1', 443), timeout=3)\n    print('reached')\n\
             except OSError as e:\n    print('refused', e.errno)\n\
             for fam in (socket.AF_INET, socket.AF_INET6):\n    \
             try:\n        socket.socket(fam, socket.SOCK_STREAM).close()\n        print('socket allowed')\n    \
             except OSError as e:\n        print('socket refused', e.errno)",
            None,
        );
        assert_eq!(st, "ok", "{text}");
        // The seccomp filter refuses every internet socket with EPERM (1), so the
        // connection fails before Landlock (EACCES) would have to refuse it.
        assert_eq!(
            text, "refused 1\nsocket refused 1\nsocket refused 1\n",
            "the network block refuses internet sockets"
        );
        nb::kernel_shutdown(k.id).expect("shutdown");

        std::fs::create_dir_all(root.join("scripts")).expect("scripts");
        let script = "import hds\n\
                      df = hds.sql('SELECT * FROM orders WHERE amount > 10')\n\
                      hds.write(df, 'big')\n\
                      hds.output(rows=len(df))\n";
        std::fs::write(root.join("scripts/big.py"), script).expect("script");
        nb::script_trust("scripts/big.py".into(), script.into()).expect("trust");

        let created = pipelines::create_pipeline("Nightly".into()).expect("pipeline");
        let mut p: Value = serde_json::from_str(&created).expect("json");
        let pid = p["id"].as_str().expect("id").to_string();
        p["activities"] = json!([
            { "id": "py", "name": "Big orders", "type": "python",
              "script": "scripts/big.py", "warehouse": "sales" }
        ]);
        pipelines::save_pipeline(p.to_string()).expect("save");
        let hourly = json!({
            "schedule": { "type": "interval", "every_secs": 3600, "anchor": "2026-01-01T00:00:00Z" },
            "missed": { "policy": "skip" }
        })
        .to_string();
        let trigger =
            sch::scheduler_save_trigger(None, "Hourly".into(), hourly, true, pid, 1, String::new())
                .expect("trigger");
        sch::scheduler_start().expect("scheduler");
        sch::scheduler_run_now(trigger.clone()).expect("run now");
        let h = wait_for_runs(&trigger, 1);
        assert_eq!(
            h[0].run_status.as_deref(),
            Some("succeeded"),
            "{:?}",
            h[0].run_message
        );
        sch::scheduler_stop().expect("stop");
        let q = wh::warehouse_query("sales".into(), "SELECT count(*) FROM big".into(), 10)
            .expect("big");
        assert_eq!(q.result.rows[0][0].as_deref(), Some("2"));
    } else {
        eprintln!(
            "notebook, Python libraries and the scheduled script skipped: set HDS_TEST_PYTHON"
        );
    }

    // Local Git: commits, and a push to a folder remote. The HTTPS remote
    // is refused before any request.
    git::git_init(String::new()).expect("git init");
    git::git_set_identity("Ada".into(), "ada@example.com".into()).expect("identity");
    git::git_stage_all().expect("stage");
    let c = git::git_commit("Offline work".into(), false).expect("commit");
    assert!(c.commit.is_some());
    let bare = dir.path().join("shared.git");
    // (The bridge has no bare-repository call; the git CLI makes one.)
    let ok = std::process::Command::new("git")
        .args(["init", "--bare", "-q"])
        .arg(&bare)
        .status()
        .expect("git");
    assert!(ok.success());
    git::git_add_remote("folder".into(), bare.display().to_string()).expect("remote");
    assert!(
        git::git_push("folder".into(), "main".into(), false)
            .expect("push")
            .pushed
    );
    git::git_add_remote("hub".into(), "https://github.com/example/sales.git".into())
        .expect("https remote");
    let e = git::git_fetch("hub".into()).expect_err("offline");
    assert!(e.to_string().contains("offline mode"), "{e}");

    // The update check makes no request in offline mode.
    // (Builds with a release source, as scripts/scenario_g.sh makes, go as
    // far as the network policy.)
    let source = updates::update_source_info();
    let checks_github = source.configured && source.install_target.is_some();
    let u = updates::check_updates(true).expect("check");
    assert!(!matches!(u.state, updates::UpdateState::Available));
    if checks_github {
        assert!(matches!(u.state, updates::UpdateState::Disabled));
        assert!(u.message.contains("offline"), "{}", u.message);
    }

    // Monitoring: the audit log recorded the work, and its chain holds.
    assert!(!audit::audit_list(None, None, None, 50)
        .expect("audit")
        .is_empty());
    assert!(audit::audit_verify()
        .expect("verify")
        .first_broken_id
        .is_none());

    // Offline mode off, with no internet: GitHub cannot be reached, and the
    // rest goes on.
    // The phase marker is for `scripts/scenario_g.sh`, which runs on Linux;
    // Windows has no `std::os::unix` (HDS-105).
    #[cfg(unix)]
    let _ = std::os::unix::net::UnixStream::connect(PHASE_MARKER);
    net.offline_mode = false;
    app::set_network_settings(net).expect("online");
    let started = Instant::now();
    let u = updates::check_updates(true);
    match &u {
        Ok(s) => eprintln!("update check without internet: {}", s.message),
        Err(e) => eprintln!("update check without internet: {e}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "the update check gave up in time"
    );
    if let Ok(u) = u {
        assert!(!matches!(
            u.state,
            updates::UpdateState::Available | updates::UpdateState::UpToDate
        ));
        if checks_github {
            assert!(!u.message.contains("offline"), "this time it was tried");
        }
    }
    assert!(git::git_fetch("hub".into()).is_err());
    local_work_still_runs();
    std::fs::write(root.join("notes.md"), "Worked offline.\n").expect("notes");
    git::git_stage_all().expect("stage");
    let c = git::git_commit("Still committing".into(), false).expect("commit");
    assert!(c.commit.is_some());
    conns::disconnect(id).expect("disconnect");
}
