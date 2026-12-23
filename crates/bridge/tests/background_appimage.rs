//! Installing the background runtime when the app runs from an AppImage:
//! the start-up unit must not name the program inside the AppImage's
//! temporary mount, which any other local user can recreate once the app
//! closes (F15, HDS-074). (A separate test binary, so the app state and the
//! environment are this test's alone.)
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hds_bridge::api::{app, background as bg};

/// A stand-in `systemctl --user` that records its arguments.
fn fake_systemctl(dir: &Path) -> PathBuf {
    let path = dir.join("systemctl");
    let script = format!(
        "#!/bin/sh\n[ -n \"$HDS_PROBE\" ] && exit 0\necho \"$@\" >> '{d}/systemctl.log'\ncase \"$2\" in\n  enable) echo enabled > '{d}/enabled';;\n  is-enabled) cat '{d}/enabled' 2>/dev/null || {{ echo disabled; exit 1; }};;\n  is-active) echo inactive; exit 3;;\nesac\nexit 0\n",
        d = dir.display()
    );
    std::fs::write(&path, script).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    for _ in 0..200 {
        match std::process::Command::new(&path)
            .env("HDS_PROBE", "1")
            .output()
        {
            Err(e) if e.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => break,
        }
    }
    path
}

fn exec_start(unit: &str) -> String {
    let line = unit
        .lines()
        .find_map(|l| l.strip_prefix("ExecStart="))
        .expect("ExecStart");
    line.trim_start_matches('"')
        .split('"')
        .next()
        .expect("program")
        .to_string()
}

#[test]
fn from_an_appimage_the_unit_names_a_private_copy_not_the_mount() {
    // Not in /tmp: the private copy is refused in a folder anyone can write to.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tmp");
    let tools = dir.path().join("tools");
    std::fs::create_dir_all(&tools).expect("tools");
    // The AppImage runtime's mount, as AppRun starts the app from it.
    let lib = dir
        .path()
        .join(".mount_handuAb12Cd/usr/lib/handu-forge/lib");
    std::fs::create_dir_all(&lib).expect("mount");
    let runtime = lib.join("hds-runtime");
    std::fs::write(&runtime, b"#!/bin/sh\nexit 0\n").expect("runtime");
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let root = dir.path().join("app");
    std::env::set_var("HDS_RUNTIME_BIN", &runtime);
    std::env::set_var("HDS_SYSTEMCTL", fake_systemctl(&tools));
    std::env::set_var("HDS_LOGINCTL", tools.join("no-loginctl"));
    std::env::set_var("HDS_SYSTEMD_UNIT_DIR", dir.path().join("units"));
    std::env::set_var("APPIMAGE", dir.path().join("handu-forge.AppImage"));

    app::init_engine(Some(root.display().to_string())).expect("engine");
    let st = bg::install_background_runtime().expect("install");
    assert!(st.service_installed && st.service_ours);
    assert!(st.service_problem.is_none(), "{:?}", st.service_problem);
    let unit_path = dir.path().join("units/hds-runtime.service");
    let unit = std::fs::read_to_string(&unit_path).expect("unit");
    let program = PathBuf::from(exec_start(&unit));
    assert!(
        !program.starts_with(dir.path().join(".mount_handuAb12Cd")),
        "the unit names the AppImage mount: {}",
        program.display()
    );
    assert_eq!(program, root.join("data/bin/hds-runtime"));
    assert_eq!(
        std::fs::read(&program).expect("copy"),
        std::fs::read(&runtime).expect("original")
    );
    let mode = std::fs::metadata(&program)
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);

    // A unit an earlier version wrote, naming the mount, is reported.
    let old = unit.replace(
        &program.display().to_string(),
        &runtime.display().to_string(),
    );
    std::fs::write(&unit_path, old).expect("old unit");
    let st = bg::background_runtime_status().expect("status");
    let problem = st.service_problem.expect("a problem is reported");
    assert!(problem.contains("temporary folder"), "{problem}");
    assert!(st.service_ours);
}
