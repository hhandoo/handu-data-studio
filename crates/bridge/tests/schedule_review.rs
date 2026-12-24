//! The schedule review asks about data changes by the connection a
//! scheduled run uses: the saved profile (the background runtime opens it),
//! not only the session open in the app. (A separate test binary, so the
//! app state is this test's alone.)

use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};
use hds_bridge::api::{app, pipelines, projects, scheduler as sch};
use serde_json::json;

fn settings(file: &str, read_only: bool) -> ConnectionSettingsDto {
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
        read_only,
        connect_timeout_secs: 15,
        query_timeout_secs: 0,
    }
}

/// Change the saved profile's read-only setting without closing its open
/// session (as another program writing the app's store would).
fn set_saved_read_only(id: &str, read_only: bool) {
    let st = hds_bridge::state::get().expect("state");
    let store = st.store.lock();
    let mut p = store.get_connection(id).expect("profile");
    let mut cfg = hds_connectors::profiles::profile_config(&p).expect("config");
    cfg.read_only = read_only;
    hds_connectors::profiles::set_profile_config(&mut p, &cfg).expect("set");
    store.save_connection(&p).expect("save");
}

#[test]
fn the_schedule_review_uses_the_saved_profile() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    projects::create_project(dir.path().display().to_string(), "Review".into()).expect("project");
    let db = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&db)
        .and_then(|c| c.execute_batch("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);"))
        .expect("sqlite");
    let id = conns::save_connection(SaveConnectionRequest {
        id: None,
        name: "Shop".into(),
        folder_id: None,
        settings: settings(&db.display().to_string(), true),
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
    conns::connect(id.clone(), None, false, "os".into()).expect("connect read-only");

    let created = pipelines::create_pipeline("Tidy".into()).expect("create");
    let mut p: serde_json::Value = serde_json::from_str(&created).expect("json");
    let pid = p["id"].as_str().expect("id").to_string();
    p["activities"] = json!([
        { "id": "tidy", "name": "Tidy", "type": "sql", "connection_id": id, "sql": "DELETE FROM t" }
    ]);
    pipelines::save_pipeline(p.to_string()).expect("save");

    // Read-only both saved and open: the connection refuses the change.
    assert!(sch::scheduler_review_pipeline(pid.clone(), String::new())
        .expect("review")
        .is_empty());

    // The saved profile is writable while a read-only session stays open:
    // an unattended run opens the profile, so the schedule asks.
    set_saved_read_only(&id, false);
    let items = sch::scheduler_review_pipeline(pid.clone(), String::new()).expect("review");
    assert_eq!(items.len(), 1, "the DELETE was not asked about");
    assert!(items[0].message.contains("DELETE"), "{}", items[0].message);
    // A run from the editor uses the open read-only session.
    assert!(pipelines::pipeline_run_review(p.to_string())
        .expect("review")
        .is_empty());
}
