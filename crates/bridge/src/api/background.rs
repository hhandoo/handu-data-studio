//! The background runtime (`hds-runtime`, ADR-0028) as the app sees it:
//! whether it runs, how the OS starts it, installing and removing its
//! start-up entry, and which connections runs may open without the app.
//!
//! While the runtime answers on its local socket the app's scheduler
//! defers to it (`scheduler::service`), and app starts, finished debug
//! runs and cancellations are passed on to it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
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
    let dir = exe.parent()?;
    [dir.join(BINARY_NAME), dir.join("lib").join(BINARY_NAME)]
        .into_iter()
        .find(|p| p.is_file())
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
    let supported = cfg!(unix);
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
