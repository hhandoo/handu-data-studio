//! Process-wide application state owned by the native engine.

use anyhow::{anyhow, Context, Result};
use hds_core::network::NetworkSettings;
use hds_core::{AppPaths, NetworkPolicy};
use hds_file_engine::analytics::{AnalyticsSession, InterruptHandle};
use hds_file_engine::spreadsheet::Workbook;
use hds_file_engine::tabular::TabularDataset;
use hds_metadata::{AppStore, MigrationReport};
use hds_project::Project;
use hds_updater::download::VerifiedArtifact;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};

pub const PREF_NETWORK: &str = "network";
pub const PREF_UPDATES: &str = "updates";
pub const PREF_THEME: &str = "appearance.theme";
pub const STATE_LAST_CHECK: &str = "last_check_at";

pub struct OpenDataset {
    pub dataset: Mutex<TabularDataset>,
    pub interrupt: Arc<InterruptHandle>,
}

pub struct AppState {
    pub paths: AppPaths,
    pub store: Mutex<AppStore>,
    pub app_migration: MigrationReport,
    pub policy: NetworkPolicy,
    pub project: Mutex<Option<Project>>,
    pub datasets: Mutex<HashMap<i64, Arc<OpenDataset>>>,
    pub workbooks: Mutex<HashMap<i64, Arc<Mutex<Workbook>>>>,
    pub analytics: Mutex<AnalyticsSession>,
    pub analytics_interrupt: Arc<InterruptHandle>,
    pub pending_update: Mutex<Option<VerifiedArtifact>>,
    pub cancel_download: std::sync::atomic::AtomicBool,
    next_id: AtomicI64,
}

static STATE: OnceLock<AppState> = OnceLock::new();

impl AppState {
    pub fn next_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }
}

/// Initialise once. Subsequent calls return the existing state.
pub fn init(paths: AppPaths) -> Result<&'static AppState> {
    if let Some(s) = STATE.get() {
        return Ok(s);
    }
    paths
        .ensure()
        .context("creating application data directories")?;
    // Logging failure must not stop the app from starting.
    if let Err(e) = hds_core::logging::init_file_logging(&paths.log_dir) {
        eprintln!("local logging unavailable: {e}");
    }
    let (store, report) = AppStore::open(&paths.app_database(), &paths.backups_dir())
        .context("opening application metadata")?;
    let settings: NetworkSettings = store.get_pref(PREF_NETWORK)?.unwrap_or_default();
    let analytics = AnalyticsSession::new()?;
    let analytics_interrupt = analytics.interrupt_handle();
    let state = AppState {
        paths,
        store: Mutex::new(store),
        app_migration: report,
        policy: NetworkPolicy::new(settings),
        project: Mutex::new(None),
        datasets: Mutex::new(HashMap::new()),
        workbooks: Mutex::new(HashMap::new()),
        analytics: Mutex::new(analytics),
        analytics_interrupt,
        pending_update: Mutex::new(None),
        cancel_download: std::sync::atomic::AtomicBool::new(false),
        next_id: AtomicI64::new(1),
    };
    let _ = STATE.set(state);
    tracing::info!(version = hds_core::APP_VERSION, "engine initialised");
    STATE
        .get()
        .ok_or_else(|| anyhow!("state initialisation race"))
}

pub fn get() -> Result<&'static AppState> {
    STATE
        .get()
        .ok_or_else(|| anyhow!("the engine has not been initialised; call initEngine first"))
}
