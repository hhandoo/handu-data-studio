//! Connection sessions through the bridge, with a real app state: changed
//! settings are never left unapplied on an open session, and a saved password
//! is only tested against the server it was saved for. (A separate test
//! binary, so the app state is this test's alone.)

use hds_bridge::api::app;
use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};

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

fn save(id: Option<String>, settings: ConnectionSettingsDto) -> String {
    conns::save_connection(SaveConnectionRequest {
        id,
        name: "Shop".into(),
        folder_id: None,
        settings,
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

fn open_ids() -> Vec<String> {
    conns::open_sessions()
        .expect("sessions")
        .into_iter()
        .map(|s| s.profile_id)
        .collect()
}

#[test]
fn changed_settings_are_never_left_unapplied_and_saved_passwords_stay_with_their_server() {
    let dir = tempfile::tempdir().expect("tempdir");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    let db = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&db)
        .and_then(|c| c.execute_batch("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);"))
        .expect("sqlite");
    let file = db.display().to_string();

    // A writable session; saving the same settings again keeps it open.
    let id = save(None, settings(&file, false));
    conns::connect(id.clone(), None, false, "os".into()).expect("connect");
    save(Some(id.clone()), settings(&file, false));
    assert_eq!(open_ids(), vec![id.clone()]);

    // Saving it as read-only closes the writable session: nothing can keep
    // writing through it until it is opened again with the new settings.
    save(Some(id.clone()), settings(&file, true));
    assert!(open_ids().is_empty(), "the writable session was left open");
    conns::connect(id.clone(), None, false, "os".into()).expect("connect");
    let e = conns::execute_on_connection(id.clone(), None, "INSERT INTO t VALUES (2)".into(), 100)
        .err()
        .expect("a read-only session refuses writes");
    assert!(e.to_string().to_lowercase().contains("read-only"), "{e}");

    conns::reconnect(id.clone()).expect("reconnect with the same settings");

    // Testing with the saved password is refused once the server changes.
    let mut moved = settings(&file, true);
    moved.host = "elsewhere.example".into();
    let e = conns::test_connection(moved, None, Some(id.clone()))
        .err()
        .expect("the saved password must not go to another server");
    assert!(e.to_string().contains("type the password"), "{e}");
    let mut weaker = settings(&file, true);
    weaker.tls_mode = TlsModeDto::Require;
    assert!(
        conns::test_connection(weaker, None, Some(id.clone())).is_err(),
        "a TLS change needs the password typed again"
    );
    let same =
        conns::test_connection(settings(&file, true), None, Some(id.clone())).expect("same server");
    assert!(same.ok, "{:?}", same.message);
}
