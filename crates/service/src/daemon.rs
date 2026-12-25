//! The background runtime process: the scheduler, the trigger engine, the
//! job queue and the workers of [`hds_runtime::JobService`], hosted outside
//! the app, with the run history in the same `runtime.sqlite`.
//!
//! - One runtime per data folder (an OS file lock); it answers on the local
//!   socket ([`crate::ipc`]).
//! - It leads through the same lease as the app. While it runs, the app
//!   defers to it; when it stops (or crashes), the app leads again within
//!   the lease's lifetime.
//! - Runs open connections themselves, only those the user allowed
//!   ([`crate::unattended`]).
//! - App-start triggers count app starts, which the app reports
//!   (`app_started`), not starts of the runtime.

// The runtime runs on Unix only; elsewhere `run` refuses and the code behind
// it is compiled but not used.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use hds_core::AppPaths;
use hds_credentials::SecretStore;
use hds_metadata::AppStore;
use hds_runtime::{
    ActivityHost, DEFAULT_GLOBAL_LIMIT, JobHost, JobService, RunStore, ThreadSleeper,
};
use hds_scheduler::{Ledger, SystemClock, TargetRow};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::activities::RunHost;
use crate::ipc::{Handler, RpcError, RuntimeDir, codes};
use crate::quality::RunWarehouses;
use crate::unattended::UnattendedConnections;

/// How long runs in progress get to stop when the runtime is asked to.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

/// How long a draining stop (before an upgrade, or from systemd) waits for
/// runs in progress to end before they are cancelled. The systemd unit
/// allows `TimeoutStopSec` for both.
pub const DRAIN_GRACE: Duration = Duration::from_secs(60);

/// Activity hosts of runs the runtime starts: connections opened from
/// saved profiles, warehouses opened read-only from the app's data folder,
/// recipes and data-quality rules from the trigger's project.
pub struct RuntimeHosts {
    store: Arc<Mutex<AppStore>>,
    os_vault: Arc<dyn SecretStore>,
    warehouses: Arc<RunWarehouses>,
    data_dir: std::path::PathBuf,
    runs: Mutex<HashMap<i64, Arc<RunHost>>>,
}

impl RuntimeHosts {
    /// `data_dir` is the app's data folder (warehouses, Python
    /// environments and notebook trust records live under it).
    pub fn new(
        store: Arc<Mutex<AppStore>>,
        os_vault: Arc<dyn SecretStore>,
        data_dir: &std::path::Path,
    ) -> Self {
        Self {
            store,
            os_vault,
            warehouses: Arc::new(RunWarehouses::new(data_dir.join("warehouses"))),
            data_dir: data_dir.to_path_buf(),
            runs: Mutex::new(HashMap::new()),
        }
    }
}

impl JobHost for RuntimeHosts {
    fn host_for(&self, run_id: i64, target: &TargetRow) -> Arc<dyn ActivityHost> {
        let conns = Arc::new(UnattendedConnections::new(
            self.store.clone(),
            self.os_vault.clone(),
        ));
        let project = Ok(std::path::PathBuf::from(&target.project_path));
        // The interpreter is read from the app's settings for each run.
        let notebooks = crate::notebook::NotebookSetup::from_app_settings(
            self.data_dir.clone(),
            &self.store.lock(),
            std::env::current_exe().ok().as_deref(),
        );
        // Only what was approved when the schedule was saved.
        let approval = crate::review::RunApproval::recorded(
            &crate::review::ApprovalStore::in_data_dir(&self.data_dir),
        );
        let host = Arc::new(
            RunHost::new(conns, self.warehouses.clone(), project)
                .with_notebooks(notebooks)
                .with_approval(approval),
        );
        self.runs.lock().insert(run_id, host.clone());
        host
    }

    fn finished(&self, run_id: i64) {
        if let Some(h) = self.runs.lock().remove(&run_id) {
            h.close();
        }
    }
}

/// Answers the IPC methods.
struct RuntimeHandler {
    svc: Arc<JobService>,
    holder: String,
    started_at: DateTime<Utc>,
    stop: Arc<AtomicBool>,
    drain: Arc<AtomicBool>,
}

fn time(t: Option<DateTime<Utc>>) -> Value {
    t.map(|t| Value::String(t.to_rfc3339()))
        .unwrap_or(Value::Null)
}

impl Handler for RuntimeHandler {
    fn call(&self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "status" => {
                let st = self.svc.status();
                Ok(json!({
                    "version": hds_core::APP_VERSION,
                    "pid": std::process::id(),
                    "holder": self.holder,
                    "started_at": self.started_at.to_rfc3339(),
                    "looping": st.looping,
                    "leader": st.leader,
                    "running": st.running,
                    "queued": st.queued,
                    "last_tick": time(st.last_tick),
                    "next_wake": time(st.next_wake),
                    "last_error": st.last_error,
                }))
            }
            "poke" => {
                self.svc.poke();
                Ok(Value::Bool(true))
            }
            "app_started" => {
                self.svc.note_app_start();
                self.svc.poke();
                Ok(Value::Bool(true))
            }
            "cancel_run" => {
                let id = params
                    .get("run_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| RpcError {
                        code: codes::BAD_PARAMS,
                        message: "run_id must be a number".into(),
                    })?;
                Ok(Value::Bool(self.svc.cancel_run(id)))
            }
            "cancel_trigger_runs" => {
                let id = params
                    .get("trigger_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| RpcError {
                        code: codes::BAD_PARAMS,
                        message: "trigger_id must be text".into(),
                    })?;
                Ok(json!(self.svc.cancel_runs(id)))
            }
            "shutdown" => {
                if params.get("drain").and_then(Value::as_bool) == Some(true) {
                    self.drain.store(true, Ordering::SeqCst);
                }
                self.stop.store(true, Ordering::SeqCst);
                Ok(Value::Bool(true))
            }
            other => Err(RpcError {
                code: codes::NO_METHOD,
                message: format!("no method \"{other}\""),
            }),
        }
    }
}

/// Run the background runtime until `stop` is set (by `shutdown`, or by
/// the caller on a signal). `os_vault` is where saved passwords are read.
#[cfg(unix)]
pub fn run(paths: &AppPaths, os_vault: Arc<dyn SecretStore>, stop: Arc<AtomicBool>) -> Result<()> {
    run_with(paths, os_vault, stop, Arc::new(AtomicBool::new(false)))
}

/// [`run`], draining first when `drain` is set by the time it stops: no new
/// run starts, and runs in progress get [`DRAIN_GRACE`] to end before they
/// are cancelled.
#[cfg(unix)]
pub fn run_with(
    paths: &AppPaths,
    os_vault: Arc<dyn SecretStore>,
    stop: Arc<AtomicBool>,
    drain: Arc<AtomicBool>,
) -> Result<()> {
    paths.ensure().context("creating the data folders")?;
    hds_governance::quality::store::set_approval_key(
        hds_core::paths::load_or_create_key(&paths.approval_key_file())
            .context("reading this computer's approval key")?,
    );
    let rt = RuntimeDir::new(&paths.data_dir);
    // The lock first: a second runtime stops here, before touching data.
    let server = crate::ipc::Server::bind(&rt)?;
    let (app_store, _) = AppStore::open(&paths.app_database(), &paths.backups_dir())
        .context("opening the application metadata")?;
    let app_store = Arc::new(Mutex::new(app_store));
    let holder = format!(
        "runtime:{}:{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let db = paths.data_dir.join("runtime.sqlite");
    let store = Arc::new(
        RunStore::open_as(&db, &paths.backups_dir(), Arc::new(SystemClock), &holder)
            .context("opening the run history")?,
    );
    let ledger = Ledger::open(&db, &paths.backups_dir()).context("opening the scheduler")?;
    let svc = Arc::new(JobService::new(
        ledger,
        store,
        Arc::new(SystemClock),
        holder.clone(),
        Arc::new(RuntimeHosts::new(
            app_store.clone(),
            os_vault.clone(),
            &paths.data_dir,
        )),
        Arc::new(ThreadSleeper),
        DEFAULT_GLOBAL_LIMIT,
    ));
    svc.set_counts_own_start(false);
    svc.set_quality_runs(Some(Arc::new(hds_governance::quality::ProjectQualityRuns)));
    // SQL conditions are checked only on connections allowed for runs
    // without the app (ADR-0043).
    svc.set_condition_probe(Some(Arc::new(crate::conditions::SqlConditions::new(
        Arc::new(UnattendedConnections::new(app_store, os_vault)),
    ))));
    // Login triggers read logind's sessions on Linux (ADR-0045).
    #[cfg(target_os = "linux")]
    match hds_runtime::LogindSessions::system() {
        Ok(s) => svc.set_login_sessions(Some(Arc::new(s))),
        Err(e) => tracing::warn!("login triggers cannot see sessions: {e}"),
    }
    svc.start_loop().context("starting the scheduler")?;
    tracing::info!(
        version = hds_core::APP_VERSION,
        "background runtime started"
    );
    let handler = Arc::new(RuntimeHandler {
        svc: svc.clone(),
        holder,
        started_at: Utc::now(),
        stop: stop.clone(),
        drain: drain.clone(),
    });
    server.serve(handler, stop);
    if drain.load(Ordering::SeqCst) {
        tracing::info!("background runtime draining");
        if !svc.drain(DRAIN_GRACE) {
            tracing::warn!("runs still in progress after the drain period are cancelled");
        }
    }
    tracing::info!("background runtime stopping");
    svc.stop(STOP_GRACE);
    drop(server);
    Ok(())
}

#[cfg(not(unix))]
pub fn run_with(
    paths: &AppPaths,
    os_vault: Arc<dyn SecretStore>,
    stop: Arc<AtomicBool>,
    _drain: Arc<AtomicBool>,
) -> Result<()> {
    run(paths, os_vault, stop)
}

#[cfg(not(unix))]
pub fn run(_: &AppPaths, _: Arc<dyn SecretStore>, _: Arc<AtomicBool>) -> Result<()> {
    anyhow::bail!("the background runtime is not available on this platform yet")
}
