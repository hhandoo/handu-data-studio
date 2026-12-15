//! Process-wide application state owned by the native engine.

use anyhow::{anyhow, Context, Result};
use hds_core::network::NetworkSettings;
use hds_core::{AppPaths, NetworkPolicy};
use hds_file_engine::analytics::{AnalyticsSession, InterruptHandle};
use hds_file_engine::database::{SqliteInterruptHandle, SqliteTable};
use hds_file_engine::export::ExportFormat;
use hds_file_engine::spreadsheet::Workbook;
use hds_file_engine::tabular::{DatasetInfo, Page, PageRequest, TabularDataset};
use hds_file_engine::FileEngineResult;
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

/// An open dataset: a file or DuckDB-database table (DuckDB engine) or a
/// SQLite table (SQLite engine). Both offer the same paging API.
pub enum DatasetBackend {
    Duck(TabularDataset),
    Sqlite(SqliteTable),
}

pub enum DatasetInterrupt {
    Duck(Arc<InterruptHandle>),
    Sqlite(SqliteInterruptHandle),
}

impl DatasetInterrupt {
    pub fn interrupt(&self) {
        match self {
            DatasetInterrupt::Duck(h) => h.interrupt(),
            DatasetInterrupt::Sqlite(h) => h.interrupt(),
        }
    }
}

impl DatasetBackend {
    pub fn info(&self) -> &DatasetInfo {
        match self {
            DatasetBackend::Duck(d) => d.info(),
            DatasetBackend::Sqlite(t) => t.info(),
        }
    }

    pub fn interrupt_handle(&self) -> DatasetInterrupt {
        match self {
            DatasetBackend::Duck(d) => DatasetInterrupt::Duck(d.interrupt_handle()),
            DatasetBackend::Sqlite(t) => DatasetInterrupt::Sqlite(t.interrupt_handle()),
        }
    }

    pub fn page(&self, req: &PageRequest) -> FileEngineResult<Page> {
        match self {
            DatasetBackend::Duck(d) => d.page(req),
            DatasetBackend::Sqlite(t) => t.page(req),
        }
    }

    pub fn export_formats(&self) -> &'static [ExportFormat] {
        match self {
            DatasetBackend::Duck(_) => &[
                ExportFormat::Csv,
                ExportFormat::Parquet,
                ExportFormat::JsonLines,
            ],
            DatasetBackend::Sqlite(_) => &[ExportFormat::Csv],
        }
    }
}

pub struct OpenDataset {
    pub dataset: Mutex<DatasetBackend>,
    pub interrupt: DatasetInterrupt,
}

/// An open database connection of the Connection Manager.
pub struct LiveSession {
    pub profile_id: String,
    pub config: hds_connectors::ConnectionConfig,
    /// Kept in memory only, for reconnecting; never written anywhere.
    pub password: hds_connectors::Password,
    pub connector: Mutex<Option<Box<dyn hds_connectors::Connector>>>,
    pub cancel: Mutex<Arc<dyn hds_connectors::CancelHandle>>,
    pub server_version: Mutex<String>,
    pub current_database: Mutex<String>,
    pub connected_at: Mutex<String>,
    pub health: Mutex<SessionHealth>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionHealth {
    pub healthy: bool,
    pub last_checked_at: Option<String>,
    pub latency_ms: Option<i64>,
    pub last_error: Option<String>,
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
    /// Open Connection Manager sessions, keyed by profile id.
    pub sessions: Mutex<HashMap<String, Arc<LiveSession>>>,
    /// Encrypted credential file (fallback vault), opened on first use.
    pub file_vault: Mutex<Option<Arc<hds_credentials::EncryptedFileVault>>>,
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
        sessions: Mutex::new(HashMap::new()),
        file_vault: Mutex::new(None),
        next_id: AtomicI64::new(1),
    };
    let _ = STATE.set(state);
    tracing::info!(version = hds_core::APP_VERSION, "engine initialised");
    STATE
        .get()
        .ok_or_else(|| anyhow!("state initialisation race"))
}

impl AppState {
    /// Location of the encrypted credential file.
    pub fn credential_file_path(&self) -> std::path::PathBuf {
        self.paths.data_dir.join("credentials.vault.json")
    }
}

pub fn get() -> Result<&'static AppState> {
    STATE
        .get()
        .ok_or_else(|| anyhow!("the engine has not been initialised; call initEngine first"))
}
