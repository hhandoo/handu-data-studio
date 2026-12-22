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
pub const PREF_LAYOUT: &str = "appearance.layout";
pub const PREF_OPEN_TABS: &str = "workbench.open_tabs";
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

/// The private DuckDB session of one SQL console. Tables, views and settings
/// created in one console are invisible to the others, and cancelling one
/// console interrupts only its own query.
pub struct SqlSession {
    pub analytics: Mutex<AnalyticsSession>,
    pub interrupt: Arc<InterruptHandle>,
}

/// SQL console sessions keyed by the console id chosen by the UI. A session
/// is created on first use and dropped when its console closes.
#[derive(Default)]
pub struct SqlSessions {
    sessions: Mutex<HashMap<i64, Arc<SqlSession>>>,
}

impl SqlSessions {
    pub fn get_or_create(&self, id: i64) -> FileEngineResult<Arc<SqlSession>> {
        let mut sessions = self.sessions.lock();
        if let Some(s) = sessions.get(&id) {
            return Ok(s.clone());
        }
        let analytics = AnalyticsSession::new()?;
        let session = Arc::new(SqlSession {
            interrupt: analytics.interrupt_handle(),
            analytics: Mutex::new(analytics),
        });
        sessions.insert(id, session.clone());
        Ok(session)
    }

    /// Interrupt the running query of one console, if any.
    pub fn interrupt(&self, id: i64) {
        if let Some(s) = self.sessions.lock().get(&id) {
            s.interrupt.interrupt();
        }
    }

    /// Drop a console's session, interrupting any query still running in it.
    pub fn remove(&self, id: i64) {
        if let Some(s) = self.sessions.lock().remove(&id) {
            s.interrupt.interrupt();
        }
    }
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

/// A warehouse the app has open (it is the single writer, ADR-0024). The
/// interrupter is kept outside the lock so a running query or load can be
/// cancelled.
pub struct OpenWarehouse {
    pub warehouse: Mutex<hds_warehouse::Warehouse>,
    pub interrupter: hds_warehouse::Interrupter,
}

/// Warehouses opened by the app, by name.
#[derive(Default)]
pub struct OpenWarehouses {
    pub open: Mutex<HashMap<String, Arc<OpenWarehouse>>>,
}

pub struct AppState {
    pub paths: AppPaths,
    pub store: Mutex<AppStore>,
    pub app_migration: MigrationReport,
    pub policy: NetworkPolicy,
    pub project: Mutex<Option<Project>>,
    pub datasets: Mutex<HashMap<i64, Arc<OpenDataset>>>,
    pub workbooks: Mutex<HashMap<i64, Arc<Mutex<Workbook>>>>,
    pub sql_sessions: SqlSessions,
    pub pending_update: Mutex<Option<VerifiedArtifact>>,
    pub cancel_download: std::sync::atomic::AtomicBool,
    /// Open Connection Manager sessions, keyed by profile id.
    pub sessions: Mutex<HashMap<String, Arc<LiveSession>>>,
    /// Encrypted credential file (fallback vault), opened on first use.
    pub file_vault: Mutex<Option<Arc<hds_credentials::EncryptedFileVault>>>,
    pub warehouses: OpenWarehouses,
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
    hds_governance::quality::store::set_approval_key(
        hds_core::paths::load_or_create_key(&paths.approval_key_file())
            .context("reading this computer's approval key")?,
    );
    // Logging failure must not stop the app from starting.
    if let Err(e) = hds_core::logging::init_file_logging(&paths.log_dir) {
        eprintln!("local logging unavailable: {e}");
    }
    let (store, report) = AppStore::open(&paths.app_database(), &paths.backups_dir())
        .context("opening application metadata")?;
    let settings: NetworkSettings = store.get_pref(PREF_NETWORK)?.unwrap_or_default();
    let state = AppState {
        paths,
        store: Mutex::new(store),
        app_migration: report,
        policy: NetworkPolicy::new(settings),
        project: Mutex::new(None),
        datasets: Mutex::new(HashMap::new()),
        workbooks: Mutex::new(HashMap::new()),
        sql_sessions: SqlSessions::default(),
        pending_update: Mutex::new(None),
        cancel_download: std::sync::atomic::AtomicBool::new(false),
        sessions: Mutex::new(HashMap::new()),
        file_vault: Mutex::new(None),
        warehouses: OpenWarehouses::default(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sql_sessions_are_isolated() {
        let sessions = SqlSessions::default();
        let a = sessions.get_or_create(1).expect("session a");
        let b = sessions.get_or_create(2).expect("session b");
        assert!(Arc::ptr_eq(
            &a,
            &sessions.get_or_create(1).expect("a again")
        ));

        a.analytics
            .lock()
            .run("CREATE TABLE only_in_a(x INT); SELECT 1", 1)
            .expect("create");
        assert!(a.analytics.lock().run("SELECT * FROM only_in_a", 1).is_ok());
        assert!(b
            .analytics
            .lock()
            .run("SELECT * FROM only_in_a", 1)
            .is_err());
    }

    #[test]
    fn cancelling_one_console_leaves_the_others_running() {
        let sessions = SqlSessions::default();
        let a = sessions.get_or_create(1).expect("session a");
        let b = sessions.get_or_create(2).expect("session b");
        let long = std::thread::spawn(move || {
            b.analytics.lock().run(
                "SELECT count(*) FROM range(100000000000) a WHERE a % 7 = 3",
                1,
            )
        });
        std::thread::sleep(Duration::from_millis(200));

        // Console A is neither blocked by B's query nor able to cancel it.
        assert!(a.analytics.lock().run("SELECT 42", 1).is_ok());
        sessions.interrupt(1);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!long.is_finished(), "cancelling A must not stop B");

        // On a slow runner B's query may not have started yet, and an
        // interrupt that lands before it starts need not stop it: interrupt
        // until it stops.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !long.is_finished() {
            sessions.interrupt(2);
            assert!(
                std::time::Instant::now() < deadline,
                "interrupting B did not stop its query"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(long.join().expect("join").is_err());
    }

    #[test]
    fn closing_a_console_drops_its_session() {
        let sessions = SqlSessions::default();
        let first = sessions.get_or_create(7).expect("session");
        first
            .analytics
            .lock()
            .run("CREATE TABLE t(x INT); SELECT 1", 1)
            .expect("create");
        sessions.remove(7);
        sessions.interrupt(7);
        let second = sessions.get_or_create(7).expect("new session");
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(second.analytics.lock().run("SELECT * FROM t", 1).is_err());
    }
}
