//! The background runtime (`hds-runtime`, ADR-0028) as the app sees it:
//! whether it runs, how the OS starts it, installing and removing its
//! start-up entry, and which connections runs may open without the app.
//!
//! While the runtime answers on its local socket the app's scheduler
//! defers to it (`scheduler::service`), and app starts, finished debug
//! runs and cancellations are passed on to it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use hds_service::{Client, IpcError, RuntimeDir, BINARY_NAME};
use parking_lot::Mutex;
use serde_json::Value;

use crate::state;

pub struct BackgroundRuntimeDto {
    /// The runtime can run on this platform (Linux and macOS today).
    pub supported: bool,
    /// Where the `hds-runtime` program is; none when this build has none.
    pub binary_path: Option<String>,
    /// How the OS starts it: `not_installed`, `manual`, `at_login`,
    /// `at_boot` or `unsupported` (no start-up adapter on this platform).
    pub start_mode: String,
    /// The OS facility used to start it (`systemd user unit`), if any.
    pub service_manager: Option<String>,
    pub service_installed: bool,
    /// The start-up entry was written by the app (it may remove it).
    pub service_ours: bool,
    pub service_path: Option<String>,
    /// Why the OS state could not be read in full.
    pub service_problem: Option<String>,
    /// The runtime answers now.
    pub running: bool,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub started_at: Option<String>,
    /// The runtime runs the schedules now.
    pub leader: bool,
    pub runs_in_progress: u32,
    /// Why the runtime could not be asked (other than "not running").
    pub problem: Option<String>,
}

fn client() -> Result<Client> {
    let st = state::get()?;
    Ok(Client::new(RuntimeDir::new(&st.paths.data_dir)))
}

/// Whether the runtime answers, cached for two seconds (the scheduler asks
/// at each step).
static LAST_ANSWER: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

pub(crate) fn runtime_answers() -> bool {
    if let Some((at, ok)) = *LAST_ANSWER.lock() {
        if at.elapsed() < Duration::from_secs(2) {
            return ok;
        }
    }
    let ok = client().is_ok_and(|c| c.call("status", Value::Null).is_ok());
    *LAST_ANSWER.lock() = Some((Instant::now(), ok));
    ok
}

/// Tell the runtime something, if it runs. Failures are logged, not
/// raised: the runtime may have stopped in between.
pub(crate) fn tell_runtime(method: &str, params: Value) -> Option<Value> {
    let c = client().ok()?;
    match c.call(method, params) {
        Ok(v) => Some(v),
        Err(IpcError::NotRunning) | Err(IpcError::Unsupported) => None,
        Err(e) => {
            tracing::warn!(method, "the background runtime did not take a request: {e}");
            None
        }
    }
}

/// A test override from the environment. Release builds ignore them: an
/// environment variable must not choose which program a startup unit runs.
fn test_override(name: &str) -> Option<std::ffi::OsString> {
    if cfg!(debug_assertions) {
        std::env::var_os(name)
    } else {
        None
    }
}

/// The `hds-runtime` program: `HDS_RUNTIME_BIN` (debug builds), or beside
/// the app's own executable (or in its `lib` folder).
fn binary() -> Option<PathBuf> {
    if let Some(p) = test_override("HDS_RUNTIME_BIN") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    bundled_binary(exe.parent()?)
}

/// The `hds-runtime` a bundle carries in `dir`, the app's folder (beside the
/// executable, or in its `lib` folder).
pub(crate) fn bundled_binary(dir: &Path) -> Option<PathBuf> {
    [dir.join(BINARY_NAME), dir.join("lib").join(BINARY_NAME)]
        .into_iter()
        .find(|p| p.is_file())
}

/// Why the start-up unit must not name `bin` where it is, if it must not:
/// the app runs from an AppImage (`appimage`, the `$APPIMAGE` it sets), or
/// `bin` sits in an AppImage's temporary mount (`/tmp/.mount_…`). That
/// folder goes away when the app closes, and any other local user can then
/// make one of the same name with their own program in it, which the user's
/// systemd would start (F15, HDS-074).
fn temporary_location(bin: &Path, appimage: Option<&std::ffi::OsStr>) -> Option<String> {
    if appimage.is_some_and(|a| !a.is_empty()) {
        return Some("the app runs from an AppImage".into());
    }
    let in_mount = bin.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.starts_with(".mount_"))
    });
    in_mount.then(|| "it is inside an AppImage's temporary folder".into())
}

/// A folder above `bin` (or `bin` itself) that another user may change, or
/// that is missing: writable by everyone (sticky folders such as `/tmp`
/// included: what is removed there, by a reboot or a clean-up, anyone can
/// make again), writable by a group other than this user's own, or owned by
/// someone other than this user or root. A unit must not name a program
/// there.
#[cfg(unix)]
fn writable_by_others(bin: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    // The uid and gid of this process (Linux), read without unsafe code.
    let me = std::fs::metadata("/proc/self").ok();
    let my_uid = me.as_ref().map(|m| m.uid());
    let my_gid = me.as_ref().map(|m| m.gid());
    let mut p = Some(bin);
    while let Some(dir) = p {
        if dir.as_os_str().is_empty() {
            break;
        }
        let Ok(m) = std::fs::metadata(dir) else {
            return Some(dir.to_path_buf());
        };
        let world_write = m.mode() & 0o002 != 0;
        // A group-writable folder of the user's own (private) group is
        // theirs, as with a umask of 002.
        let group_write = m.mode() & 0o020 != 0 && my_gid != Some(m.gid());
        let foreign = m.uid() != 0 && my_uid.is_some_and(|u| u != m.uid());
        if world_write || group_write || foreign {
            return Some(dir.to_path_buf());
        }
        p = dir.parent();
    }
    None
}

#[cfg(not(unix))]
fn writable_by_others(_bin: &Path) -> Option<PathBuf> {
    None
}

/// Copy `src` to `<data_dir>/bin/hds-runtime` (folder and program owner
/// only), through a file created exclusively there, and check that the copy
/// has the digest the original had before copying. Returns the copy.
fn private_runtime_copy(src: &Path, data_dir: &Path) -> Result<PathBuf> {
    let dir = data_dir.join("bin");
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(&dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    let meta = std::fs::symlink_metadata(&dir).with_context(|| dir.display().to_string())?;
    if !meta.is_dir() {
        bail!(
            "{} is not a folder; the background runtime was not installed",
            dir.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| dir.display().to_string())?;
    }
    if let Some(open) = writable_by_others(&dir) {
        bail!(
            "the background runtime was not installed: its copy in the data folder ({}) would \
             still be in a folder other users can change ({}); move the data folder to a \
             private location",
            dir.display(),
            open.display()
        );
    }
    let want = hds_updater::download::sha256_file(src)?;
    let mut tb = tempfile::Builder::new();
    tb.prefix(".hds-runtime.").suffix(".new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tb.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let mut tmp = tb
        .tempfile_in(&dir)
        .with_context(|| format!("writing in {}", dir.display()))?;
    let mut from = std::fs::File::open(src).with_context(|| src.display().to_string())?;
    std::io::copy(&mut from, &mut tmp).with_context(|| format!("copying {}", src.display()))?;
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("writing in {}", dir.display()))?;
    let got = hds_updater::download::sha256_file(tmp.path())?;
    if got != want {
        bail!(
            "the copy of {BINARY_NAME} does not match the program it was copied from (it changed \
             while it was copied); the background runtime was not installed"
        );
    }
    let dest = dir.join(BINARY_NAME);
    tmp.persist(&dest)
        .map_err(|e| anyhow!("writing {}: {}", dest.display(), e.error))?;
    Ok(dest)
}

/// The program the start-up unit names: `bin` itself when it sits in a
/// place only this user (or root) can change, otherwise a checked private
/// copy in the data folder.
fn runtime_for_unit(
    bin: &Path,
    data_dir: &Path,
    appimage: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    let reason = temporary_location(bin, appimage).or_else(|| {
        writable_by_others(bin).map(|d| format!("{} can be changed by other users", d.display()))
    });
    match reason {
        None => Ok(bin.to_path_buf()),
        Some(why) => {
            tracing::info!("copying the background runtime into the data folder: {why}");
            private_runtime_copy(bin, data_dir)
        }
    }
}

/// Whether a unit's `ExecStart` names a program in a temporary AppImage
/// folder (as earlier versions wrote it), or one that is missing or in a
/// folder other users can change.
fn unit_names_unsafe_program(unit: &str) -> bool {
    unit.lines()
        .filter_map(|l| l.strip_prefix("ExecStart="))
        .any(|exec| {
            let program = Path::new(exec.trim_start_matches('"').split('"').next().unwrap_or(""));
            temporary_location(program, None).is_some() || writable_by_others(program).is_some()
        })
}

/// The start-up adapter of this platform. `HDS_SYSTEMD_UNIT_DIR`,
/// `HDS_SYSTEMCTL` and `HDS_LOGINCTL` replace its folder and commands
/// (for tests, in debug builds only).
#[cfg(target_os = "linux")]
fn adapter() -> Option<hds_service::SystemdUser> {
    let mut a = hds_service::SystemdUser::for_current_user()?;
    if let Some(d) = test_override("HDS_SYSTEMD_UNIT_DIR") {
        a.unit_dir = PathBuf::from(d);
    }
    if let Some(p) = test_override("HDS_SYSTEMCTL") {
        a.systemctl = PathBuf::from(p);
    }
    if let Some(p) = test_override("HDS_LOGINCTL") {
        a.loginctl = PathBuf::from(p);
    }
    Some(a)
}

#[cfg(not(target_os = "linux"))]
fn adapter() -> Option<hds_service::SystemdUser> {
    None
}

pub fn background_runtime_status() -> Result<BackgroundRuntimeDto> {
    // Only Linux has a start-up adapter; the packages for Windows and macOS
    // do not carry the runtime (ADR-0060).
    let supported = cfg!(target_os = "linux");
    let mut dto = BackgroundRuntimeDto {
        supported,
        binary_path: binary().map(|p| p.display().to_string()),
        start_mode: "unsupported".into(),
        service_manager: None,
        service_installed: false,
        service_ours: false,
        service_path: None,
        service_problem: None,
        running: false,
        pid: None,
        version: None,
        started_at: None,
        leader: false,
        runs_in_progress: 0,
        problem: None,
    };
    if let Some(a) = adapter() {
        let st = a.status();
        dto.start_mode = st.mode.token().into();
        dto.service_manager = Some("systemd user unit".into());
        dto.service_installed = st.installed;
        dto.service_ours = st.ours;
        dto.service_path = Some(st.unit_path.display().to_string());
        dto.service_problem = st.problem;
        if st.ours
            && std::fs::read_to_string(&st.unit_path).is_ok_and(|u| unit_names_unsafe_program(&u))
        {
            dto.service_problem = Some(
                "the start-up entry names a program in a temporary folder (of an AppImage) or \
                 one that is missing or that another user of this computer could replace; turn \
                 the background runtime off and on again to fix it"
                    .into(),
            );
        }
    }
    match client()?.call("status", Value::Null) {
        Ok(v) => {
            dto.running = true;
            dto.pid = v["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
            dto.version = v["version"].as_str().map(str::to_string);
            dto.started_at = v["started_at"].as_str().map(str::to_string);
            dto.leader = v["leader"].as_bool().unwrap_or(false);
            dto.runs_in_progress = v["running"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
        }
        Err(IpcError::NotRunning) | Err(IpcError::Unsupported) => {}
        Err(e) => dto.problem = Some(e.to_string()),
    }
    Ok(dto)
}

/// Have the OS start the runtime (at login on Linux), and start it now.
/// Once it answers, the app's scheduler defers to it.
pub fn install_background_runtime() -> Result<BackgroundRuntimeDto> {
    crate::audit_log::record(
        "settings",
        "installed the background runtime",
        "",
        "",
        install_background_runtime_unaudited(),
    )
}

fn install_background_runtime_unaudited() -> Result<BackgroundRuntimeDto> {
    let a = adapter().ok_or_else(|| {
        anyhow!(
            "starting the background runtime with the system is not available on this platform yet"
        )
    })?;
    let bin = binary().ok_or_else(|| {
        anyhow!("this build does not include the background runtime program ({BINARY_NAME})")
    })?;
    let st = state::get()?;
    let appimage = std::env::var_os("APPIMAGE");
    let bin = runtime_for_unit(&bin, &st.paths.data_dir, appimage.as_deref())?;
    a.install(&bin, &st.paths)?;
    tracing::info!("background runtime start-up entry installed");
    wait_for(true);
    background_runtime_status()
}

/// Stop the runtime and remove its start-up entry. The app runs the
/// schedules again while it is open.
pub fn remove_background_runtime() -> Result<BackgroundRuntimeDto> {
    crate::audit_log::record(
        "settings",
        "removed the background runtime",
        "",
        "",
        remove_background_runtime_unaudited(),
    )
}

fn remove_background_runtime_unaudited() -> Result<BackgroundRuntimeDto> {
    let a = adapter().ok_or_else(|| {
        anyhow!(
            "starting the background runtime with the system is not available on this platform yet"
        )
    })?;
    a.remove()?;
    tracing::info!("background runtime start-up entry removed");
    // A runtime started by hand keeps running; stop it too.
    tell_runtime("shutdown", Value::Null);
    wait_for(false);
    background_runtime_status()
}

/// Stop the runtime now (it is started again at the next login, if it is
/// set to start with the system). Runs in progress there are cancelled.
pub fn stop_background_runtime() -> Result<BackgroundRuntimeDto> {
    tell_runtime("shutdown", Value::Null);
    wait_for(false);
    background_runtime_status()
}

/// Wait up to ten seconds for the runtime to answer (or stop answering).
fn wait_for(running: bool) {
    let Ok(c) = client() else { return };
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if c.call("status", Value::Null).is_ok() == running {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // The app's scheduler decides again now, not from the cached answer.
    LAST_ANSWER.lock().take();
    crate::api::scheduler::poke_local();
    if running {
        // Let the app give the lease up, then wake the runtime to take it.
        std::thread::sleep(Duration::from_millis(500));
        tell_runtime("poke", Value::Null);
    }
}

/// Ids of the saved connections runs may open without the app.
pub fn unattended_connections() -> Result<Vec<String>> {
    let st = state::get()?;
    let store = st.store.lock();
    Ok(hds_service::allowed_connections(&store)?)
}

/// Allow (or stop allowing) runs to open connection `id` without the app.
/// Only its saved settings and a password saved in the OS vault are used.
pub fn set_unattended_connection(id: String, allowed: bool) -> Result<()> {
    let target = crate::audit_log::connection_name(&id);
    let action = if allowed {
        "allowed unattended use"
    } else {
        "withdrew unattended use"
    };
    crate::audit_log::record(
        "connections",
        action,
        &target,
        "",
        set_unattended_connection_unaudited(id, allowed),
    )
}

fn set_unattended_connection_unaudited(id: String, allowed: bool) -> Result<()> {
    let st = state::get()?;
    let store = st.store.lock();
    store.get_connection(&id)?;
    hds_service::set_connection_allowed(&store, &id, allowed)?;
    tracing::info!(allowed, "unattended use of a connection changed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_mounts_are_temporary_locations() {
        let mount = Path::new("/tmp/.mount_handuAb12Cd/usr/lib/handu-forge/lib/hds-runtime");
        assert!(temporary_location(mount, None).is_some());
        let deb = Path::new("/opt/handu-forge/lib/hds-runtime");
        assert!(temporary_location(deb, None).is_none());
        let set = std::ffi::OsString::from("/home/me/handu.AppImage");
        assert!(temporary_location(deb, Some(&set)).is_some());
        assert!(temporary_location(deb, Some(std::ffi::OsStr::new(""))).is_none());
    }

    /// A temporary folder in the source tree, whose folders only their
    /// owner can change (unlike `/tmp`).
    #[cfg(unix)]
    fn private_tempdir() -> tempfile::TempDir {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).expect("tmp");
        assert_eq!(
            writable_by_others(dir.path()),
            None,
            "the test needs a checkout in folders other users cannot change"
        );
        dir
    }

    #[cfg(unix)]
    #[test]
    fn units_that_name_a_mount_or_an_unsafe_program_are_recognised() {
        let old = "# x\n[Service]\nExecStart=\"/tmp/.mount_handuAb12Cd/usr/lib/handu-forge/lib/hds-runtime\" run --data-dir \"/d\"\n";
        assert!(unit_names_unsafe_program(old));
        let dir = private_tempdir();
        let program = dir.path().join(BINARY_NAME);
        std::fs::write(&program, b"x").expect("write");
        let good = format!(
            "[Service]\nExecStart=\"{}\" run --data-dir \"/tmp/.mount_x\"\n",
            program.display()
        );
        assert!(!unit_names_unsafe_program(&good));
        // Missing, or in a folder anyone can write to.
        let missing = good.replace(BINARY_NAME, "gone");
        assert!(unit_names_unsafe_program(&missing));
        let tmp = tempfile::tempdir().expect("tmp");
        if tmp.path().starts_with("/tmp") {
            let p = tmp.path().join(BINARY_NAME);
            std::fs::write(&p, b"x").expect("write");
            let in_tmp = format!("[Service]\nExecStart=\"{}\" run\n", p.display());
            assert!(unit_names_unsafe_program(&in_tmp));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_runtime_others_can_change_is_copied_and_checked() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_tempdir();
        let shared = dir.path().join("shared");
        std::fs::create_dir(&shared).expect("dir");
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).expect("chmod");
        let bin = shared.join(BINARY_NAME);
        std::fs::write(&bin, b"#!/bin/sh\nexit 0\n").expect("write");
        assert_eq!(writable_by_others(&bin).as_deref(), Some(shared.as_path()));

        let data = dir.path().join("data");
        std::fs::create_dir(&data).expect("data");
        let chosen = runtime_for_unit(&bin, &data, None).expect("copy");
        assert_eq!(chosen, data.join("bin").join(BINARY_NAME));
        assert_eq!(
            std::fs::read(&chosen).expect("read"),
            b"#!/bin/sh\nexit 0\n"
        );
        let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&chosen), 0o700);
        assert_eq!(mode(&data.join("bin")), 0o700);
        assert_eq!(writable_by_others(&chosen), None);

        // A program in a folder only its owner can change stays where it is.
        let own = dir.path().join("own");
        std::fs::create_dir(&own).expect("dir");
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let bin2 = own.join(BINARY_NAME);
        std::fs::write(&bin2, b"x").expect("write");
        assert_eq!(runtime_for_unit(&bin2, &data, None).expect("as is"), bin2);
        // From an AppImage it is always copied.
        let set = std::ffi::OsString::from("/x.AppImage");
        assert_eq!(
            runtime_for_unit(&bin2, &data, Some(&set)).expect("copy"),
            data.join("bin").join(BINARY_NAME)
        );
        assert_eq!(
            std::fs::read(data.join("bin").join(BINARY_NAME)).expect("read"),
            b"x"
        );
        // A link in place of the bin folder is refused.
        let data2 = dir.path().join("data2");
        std::fs::create_dir(&data2).expect("data");
        std::os::unix::fs::symlink(&shared, data2.join("bin")).expect("link");
        assert!(runtime_for_unit(&bin2, &data2, Some(&set)).is_err());
        // A data folder other users can change is refused, not used.
        let open = shared.join("data");
        std::fs::create_dir(&open).expect("data");
        let e = runtime_for_unit(&bin2, &open, Some(&set)).expect_err("refused");
        assert!(e.to_string().contains("other users can change"), "{e}");
    }
}
