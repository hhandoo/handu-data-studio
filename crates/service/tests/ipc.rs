//! The local socket: owner-only files, the token, one runtime per data
//! folder, and the systemd unit adapter against a stand-in `systemctl`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hds_core::AppPaths;
use hds_service::ipc::{Handler, RpcError, Server, answer, codes};
use hds_service::systemd::{MARKER, StartMode, SystemdUser, unit_text};
use hds_service::{Client, IpcError, RuntimeDir};
use serde_json::{Value, json};

struct Echo;

impl Handler for Echo {
    fn call(&self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "echo" => Ok(params.get("say").cloned().unwrap_or(Value::Null)),
            _ => Err(RpcError {
                code: codes::NO_METHOD,
                message: format!("no method \"{method}\""),
            }),
        }
    }
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).expect("meta").permissions().mode() & 0o777
}

#[test]
fn requests_need_the_token_and_the_files_are_private() {
    let dir = tempfile::tempdir().expect("tmp");
    let rt = RuntimeDir::new(dir.path());
    let client = Client::new(rt.clone());
    assert_eq!(client.call("echo", json!({})), Err(IpcError::NotRunning));

    let server = Arc::new(Server::bind(&rt).expect("bind"));
    assert_eq!(mode(&rt.dir), 0o700);
    assert_eq!(mode(&rt.socket()), 0o600);
    assert_eq!(mode(&rt.token()), 0o600);
    let token = std::fs::read_to_string(rt.token()).expect("token");
    assert_eq!(token.len(), 64);

    // A second runtime for the same folder is refused, and leaves the
    // first one's files alone.
    assert!(matches!(Server::bind(&rt), Err(IpcError::Refused(_))));
    assert!(rt.socket().exists());

    let stop = Arc::new(AtomicBool::new(false));
    let (s, st) = (server.clone(), stop.clone());
    let serving = std::thread::spawn(move || s.serve(Arc::new(Echo), st));

    assert_eq!(
        client.call("echo", json!({ "say": "hi" })).expect("call"),
        json!("hi")
    );
    assert!(matches!(
        client.call("nope", Value::Null),
        Err(IpcError::Refused(m)) if m.contains("no method")
    ));

    // Without the token, or with a wrong one, nothing is done.
    for line in [
        r#"{"jsonrpc":"2.0","id":7,"method":"echo","params":{"say":"x"}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":7,"method":"echo","params":{"say":"x","token":"0000"}}"#
            .to_string(),
    ] {
        let r = answer(&line, &token, &Echo);
        assert_eq!(r.error.expect("error").code, codes::BAD_TOKEN);
        assert!(r.result.is_none());
    }
    let r = answer("not json", &token, &Echo);
    assert_eq!(r.error.expect("error").code, codes::PARSE);

    // A raw client that sends too much is cut off; the server goes on.
    {
        use std::io::Write;
        let mut raw = std::os::unix::net::UnixStream::connect(rt.socket()).expect("connect");
        let big = vec![b'x'; 70 * 1024];
        let _ = raw.write_all(&big);
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        client.call("echo", json!({ "say": 2 })).expect("call"),
        json!(2)
    );

    stop.store(true, Ordering::SeqCst);
    serving.join().expect("join");
    drop(server);
    assert!(!rt.socket().exists() && !rt.token().exists());
    assert_eq!(client.call("echo", json!({})), Err(IpcError::NotRunning));
    // The lock went with the server: a new runtime may start.
    drop(Server::bind(&rt).expect("bind again"));
}

/// A stand-in `systemctl` (or `loginctl`) that records its arguments and
/// answers from files.
fn fake_tool(dir: &Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    let log = dir.join(format!("{name}.log"));
    let script = format!(
        "#!/bin/sh\n[ -n \"$HDS_PROBE\" ] && exit 0\necho \"$@\" >> '{log}'\ncase \"$2\" in\n  is-enabled) cat '{dir}/enabled' 2>/dev/null || echo disabled; exit 1;;\n  is-active) cat '{dir}/active' 2>/dev/null || echo inactive; exit 3;;\nesac\ncase \"$1\" in\n  show-user) cat '{dir}/linger' 2>/dev/null || echo no;;\nesac\nexit 0\n",
        log = log.display(),
        dir = dir.display()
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

#[test]
fn the_systemd_unit_is_written_enabled_reported_and_removed() {
    let dir = tempfile::tempdir().expect("tmp");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let sd = SystemdUser {
        unit_dir: dir.path().join("units"),
        systemctl: fake_tool(&bin, "systemctl"),
        loginctl: fake_tool(&bin, "loginctl"),
        user: Some("ana".into()),
    };
    let st = sd.status();
    assert_eq!(st.mode, StartMode::NotInstalled);
    assert!(!st.installed && !st.active);

    let paths = AppPaths::rooted_at("/home/ana/My Data/100% $HOME");
    let text = unit_text(Path::new("/opt/hds/hds-runtime"), &paths).expect("unit");
    assert!(text.starts_with(MARKER));
    assert!(text.contains(
        r#"ExecStart="/opt/hds/hds-runtime" run --data-dir "/home/ana/My Data/100%% $$HOME/data""#
    ));
    // A stop by SIGTERM that systemd did not ask for (a package upgrade)
    // brings the runtime back; one it asked for is clean.
    assert!(text.contains("SuccessExitStatus=75\n"));
    assert!(text.contains("RestartForceExitStatus=75\n"));
    assert!(text.contains("TimeoutStopSec=90\n"));
    assert!(unit_text(Path::new("/opt/x\ny"), &paths).is_err());

    let st = sd
        .install(Path::new("/opt/hds/hds-runtime"), &paths)
        .expect("install");
    assert!(st.installed && st.ours);
    assert_eq!(st.mode, StartMode::Manual, "the stand-in says disabled");
    let log = std::fs::read_to_string(bin.join("systemctl.log")).expect("log");
    assert!(log.contains("--user daemon-reload"));
    assert!(log.contains("--user enable --now hds-runtime.service"));

    std::fs::write(bin.join("enabled"), "enabled\n").expect("w");
    std::fs::write(bin.join("active"), "active\n").expect("w");
    let st = sd.status();
    assert_eq!(st.mode, StartMode::AtLogin);
    assert!(st.active);
    std::fs::write(bin.join("linger"), "yes\n").expect("w");
    assert_eq!(sd.status().mode, StartMode::AtBoot);
    assert!(
        std::fs::read_to_string(bin.join("loginctl.log"))
            .expect("log")
            .contains("show-user ana --property=Linger --value")
    );

    let st = sd.remove().expect("remove");
    assert!(!st.installed);
    assert!(!sd.unit_path().exists());
    assert!(
        std::fs::read_to_string(bin.join("systemctl.log"))
            .expect("log")
            .contains("--user disable --now hds-runtime.service")
    );

    // A unit the app did not write is neither replaced nor removed.
    std::fs::write(sd.unit_path(), "[Unit]\nDescription=mine\n").expect("w");
    assert!(
        sd.install(Path::new("/opt/hds/hds-runtime"), &paths)
            .is_err()
    );
    assert!(sd.remove().is_err());
    assert!(
        std::fs::read_to_string(sd.unit_path())
            .expect("kept")
            .contains("mine")
    );
    assert!(!sd.status().ours);
}

#[test]
fn an_unreachable_user_session_is_reported_not_guessed() {
    let dir = tempfile::tempdir().expect("tmp");
    let tool = dir.path().join("systemctl");
    std::fs::write(
        &tool,
        "#!/bin/sh\n[ -n \"$HDS_PROBE\" ] && exit 0\necho 'Failed to connect to bus: No medium found' >&2\nexit 1\n",
    )
    .expect("w");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    wait_runnable(&tool);
    let sd = SystemdUser {
        unit_dir: dir.path().join("units"),
        systemctl: tool,
        loginctl: dir.path().join("missing-loginctl"),
        user: None,
    };
    let paths = AppPaths::rooted_at(dir.path());
    let err = sd
        .install(Path::new("/opt/hds/hds-runtime"), &paths)
        .expect_err("no bus");
    assert!(
        err.to_string().contains("Failed to connect to bus"),
        "{err}"
    );
    // The unit file was written; the status says what could not be read.
    let st = sd.status();
    assert!(st.installed);
    assert_eq!(st.mode, StartMode::Manual);
    assert!(!st.active);
    assert!(st.problem.expect("problem").contains("could not be asked"));
}
