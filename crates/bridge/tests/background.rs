//! The background runtime through the bridge: installing its start-up
//! entry (against a stand-in `systemctl`), the real `hds-runtime` process
//! started as systemd would start it, the app's scheduler deferring to it,
//! runs carried out there (with an allowed connection opened by the
//! runtime, and one refused), cancelling a run there from the app, and
//! stopping and removing it. (A separate test binary, so the app state is
//! this test's alone.)
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};
use hds_bridge::api::{app, background as bg, pipelines, projects, scheduler as sch};
use serde_json::json;

/// `target/<profile>/hds-runtime`, built with the workspace's tests. The
/// test binary sits in `target/<profile>/deps` with older Cargo and deeper
/// (`target/<profile>/build/<crate>/<hash>/…`) with Cargo's newer build-dir
/// layout, so look in each folder above it (HDS-104).
fn runtime_binary() -> PathBuf {
    let exe = std::env::current_exe().expect("exe");
    let found = exe
        .ancestors()
        .skip(1)
        .map(|dir| dir.join("hds-runtime"))
        .find(|bin| bin.is_file());
    found.unwrap_or_else(|| {
        panic!(
            "hds-runtime is missing above {}: build it first (cargo build -p hds-service)",
            exe.display()
        )
    })
}

/// A stand-in `systemctl --user`: records its arguments and answers
/// `is-enabled` / `is-active` from what `enable` and `disable` did.
fn fake_systemctl(dir: &Path) -> PathBuf {
    let path = dir.join("systemctl");
    let script = format!(
        "#!/bin/sh\n[ -n \"$HDS_PROBE\" ] && exit 0\necho \"$@\" >> '{d}/systemctl.log'\ncase \"$2\" in\n  enable) echo enabled > '{d}/enabled';;\n  disable) rm -f '{d}/enabled';;\n  is-enabled) cat '{d}/enabled' 2>/dev/null || {{ echo disabled; exit 1; }};;\n  is-active) if [ -f '{d}/enabled' ]; then echo active; else echo inactive; exit 3; fi;;\nesac\nexit 0\n",
        d = dir.display()
    );
    std::fs::write(&path, script).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    wait_runnable(&path);
    path
}

/// Wait until a stand-in script just written can be run. Another test
/// thread that starts a process while the script is open for writing
/// carries that file into its child until the child runs its own program,
/// and Linux refuses to run a file open for writing ("Text file busy").
/// The scripts exit at once when `HDS_PROBE` is set.
fn wait_runnable(path: &Path) {
    for _ in 0..200 {
        match std::process::Command::new(path)
            .env("HDS_PROBE", "1")
            .output()
        {
            Err(e) if e.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => return,
        }
    }
    panic!("{} stayed busy", path.display());
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn sqlite_settings(file: &Path) -> ConnectionSettingsDto {
    ConnectionSettingsDto {
        driver: "sqlite".into(),
        host: String::new(),
        port: 0,
        database: String::new(),
        username: String::new(),
        file_path: file.display().to_string(),
        tls_mode: TlsModeDto::Disable,
        ca_cert_path: String::new(),
        client_cert_path: String::new(),
        client_key_path: String::new(),
        read_only: false,
        connect_timeout_secs: 15,
        query_timeout_secs: 0,
    }
}

fn save_sqlite(name: &str, file: &Path) -> String {
    std::fs::write(file, b"").expect("db file");
    conns::save_connection(SaveConnectionRequest {
        id: None,
        name: name.into(),
        folder_id: None,
        settings: sqlite_settings(file),
        color: None,
        favorite: false,
        tags: vec![],
        description: String::new(),
        password_action: PasswordAction::Keep,
        password: None,
        password_store: "os".into(),
    })
    .expect("save connection")
    .id
}

fn pipeline(name: &str, activities: serde_json::Value) -> String {
    let mut p: serde_json::Value =
        serde_json::from_str(&pipelines::create_pipeline(name.into()).expect("create"))
            .expect("json");
    p["activities"] = activities;
    pipelines::save_pipeline(p.to_string()).expect("save");
    // Approve what it does, as the person does when the app asks before a
    // schedule is saved (security scan F37, C3, C15).
    let items = pipelines::pipeline_run_review(p.to_string()).expect("review");
    pipelines::approve_pipeline_activities(items.into_iter().map(|i| i.fingerprint).collect())
        .expect("approve");
    p["id"].as_str().expect("id").to_string()
}

fn daily() -> String {
    json!({
        "schedule": { "type": "interval", "every_secs": 86400, "anchor": "2099-01-01T00:00:00Z" },
        "missed": { "policy": "skip" }
    })
    .to_string()
}

fn last(trigger: &str, states: &[&str]) -> sch::OccurrenceDto {
    until("the run to end", || {
        sch::scheduler_history(trigger.into(), 5)
            .expect("history")
            .into_iter()
            .next()
            .filter(|o| states.contains(&o.request_state.as_deref().unwrap_or("")))
    })
}

fn spawn_runtime(bin: &Path, root: &Path) -> Child {
    // As the unit's ExecStart starts it.
    Command::new(bin)
        .arg("run")
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--log-dir")
        .arg(root.join("logs"))
        .arg("--cache-dir")
        .arg(root.join("cache"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn")
}

#[test]
fn the_app_defers_to_the_background_runtime_and_runs_go_there() {
    let dir = tempfile::tempdir().expect("tmp");
    let tools = dir.path().join("tools");
    std::fs::create_dir_all(&tools).expect("tools");
    let root = dir.path().join("app");
    std::env::set_var("HDS_RUNTIME_BIN", runtime_binary());
    std::env::set_var("HDS_SYSTEMCTL", fake_systemctl(&tools));
    std::env::set_var("HDS_LOGINCTL", tools.join("no-loginctl"));
    std::env::set_var("HDS_SYSTEMD_UNIT_DIR", dir.path().join("units"));

    app::init_engine(Some(root.display().to_string())).expect("engine");
    projects::create_project(dir.path().join("proj").display().to_string(), "Bg".into())
        .expect("project");

    let st = bg::background_runtime_status().expect("status");
    assert!(st.supported);
    assert!(!st.running);
    assert_eq!(st.start_mode, "not_installed");
    assert_eq!(st.service_manager.as_deref(), Some("systemd user unit"));
    assert!(st.binary_path.is_some());

    // Connections: one allowed for runs without the app, one not.
    let allowed_db = dir.path().join("allowed.sqlite");
    let allowed = save_sqlite("Allowed", &allowed_db);
    let refused = save_sqlite("Refused", &dir.path().join("refused.sqlite"));
    assert!(bg::set_unattended_connection("nope".into(), true).is_err());
    bg::set_unattended_connection(allowed.clone(), true).expect("allow");
    assert_eq!(
        bg::unattended_connections().expect("ids"),
        vec![allowed.clone()]
    );

    let out = dir.path().join("answer.csv");
    let loads = pipeline(
        "Loads",
        json!([
            { "id": "load", "name": "Load", "type": "sql", "connection_id": allowed,
              "sql": "CREATE TABLE IF NOT EXISTS loads(n INT); INSERT INTO loads VALUES (1)" },
            { "id": "copy", "name": "Copy", "type": "copy", "sql": "SELECT 42 AS answer",
              "dest": out.display().to_string(), "format": "csv", "overwrite": true }
        ]),
    );
    let blocked = pipeline(
        "Blocked",
        json!([{ "id": "q", "name": "Q", "type": "sql", "connection_id": refused, "sql": "SELECT 1" }]),
    );
    let slow = pipeline(
        "Slow",
        json!([{ "id": "s", "name": "S", "type": "sql",
                 "sql": "SELECT count(*) FROM range(100000000000) a WHERE a % 7 = 3" }]),
    );
    let t_loads =
        sch::scheduler_save_trigger(None, "Loads".into(), daily(), true, loads, 1, String::new())
            .expect("t");
    let t_blocked = sch::scheduler_save_trigger(
        None,
        "Blocked".into(),
        daily(),
        true,
        blocked,
        1,
        String::new(),
    )
    .expect("t");
    let t_slow =
        sch::scheduler_save_trigger(None, "Slow".into(), daily(), true, slow, 1, String::new())
            .expect("t");

    // The app runs the schedules until the runtime is set up.
    let s = sch::scheduler_start().expect("start");
    assert!(s.running);
    until("the app to lead", || {
        sch::scheduler_status().ok().filter(|s| s.leader)
    });

    // Install: the unit is written and "enabled"; systemd would start the
    // runtime now, so the test does.
    let st = bg::install_background_runtime().expect("install");
    assert!(st.service_installed && st.service_ours);
    assert_eq!(st.start_mode, "at_login");
    let unit = std::fs::read_to_string(dir.path().join("units/hds-runtime.service")).expect("unit");
    assert!(unit.contains(&format!("--data-dir \"{}\"", root.join("data").display())));
    let log = std::fs::read_to_string(tools.join("systemctl.log")).expect("log");
    assert!(log.contains("--user enable --now hds-runtime.service"));
    let mut child = spawn_runtime(&runtime_binary(), &root);

    until("the runtime to lead", || {
        bg::background_runtime_status()
            .ok()
            .filter(|s| s.running && s.leader)
    });
    let s = until("the app to defer", || {
        sch::scheduler_status().ok().filter(|s| s.deferring)
    });
    assert!(!s.leader);

    // Runs go to the runtime, which opens the allowed connection itself.
    sch::scheduler_run_now(t_loads.clone()).expect("run now");
    let o = last(&t_loads, &["succeeded", "failed"]);
    assert_eq!(
        o.run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        o.run_message
    );
    assert_eq!(std::fs::read_to_string(&out).expect("csv"), "answer\n42\n");
    assert!(std::fs::metadata(&allowed_db).expect("db").len() > 0);

    sch::scheduler_run_now(t_blocked.clone()).expect("run now");
    let o = last(&t_blocked, &["succeeded", "failed"]);
    assert_eq!(o.run_status.as_deref(), Some("failed"));
    assert!(
        o.run_message
            .as_deref()
            .unwrap_or_default()
            .contains("\"Refused\" may not be opened without the app"),
        "{:?}",
        o.run_message
    );

    // Cancelling from the app reaches the run in the runtime.
    sch::scheduler_run_now(t_slow.clone()).expect("run now");
    let o = until("the slow run to start", || {
        sch::scheduler_history(t_slow.clone(), 5)
            .expect("history")
            .into_iter()
            .next()
            .filter(|o| o.run_status.as_deref() == Some("running"))
    });
    std::thread::sleep(Duration::from_millis(300));
    pipelines::cancel_pipeline_run(o.run_id.expect("run")).expect("cancel");
    let o = last(&t_slow, &["cancelled", "failed", "succeeded"]);
    assert_eq!(
        o.run_status.as_deref(),
        Some("cancelled"),
        "{:?}",
        o.run_message
    );

    // Stopping the runtime: the app leads again.
    let st = bg::stop_background_runtime().expect("stop");
    assert!(!st.running);
    let started = Instant::now();
    loop {
        if let Some(code) = child.try_wait().expect("wait") {
            assert!(code.success());
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the runtime did not stop"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    until("the app to lead again", || {
        sch::scheduler_status()
            .ok()
            .filter(|s| s.leader && !s.deferring)
    });

    // Removing: the unit goes; the app keeps running the schedules.
    let st = bg::remove_background_runtime().expect("remove");
    assert!(!st.service_installed);
    assert_eq!(st.start_mode, "not_installed");
    assert!(!dir.path().join("units/hds-runtime.service").exists());
    conns::delete_connection(allowed).expect("delete");
    assert!(bg::unattended_connections().expect("ids").is_empty());
    sch::scheduler_stop().expect("stop");
}
