//! Application lifecycle, identity and settings.

use crate::state::{self, PREF_LAYOUT, PREF_NETWORK, PREF_OPEN_TABS, PREF_THEME};
use anyhow::Result;
use flutter_rust_bridge::frb;
use hds_core::network::NetworkSettings;
use hds_core::AppPaths;
use std::sync::OnceLock;

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

pub struct AppInfo {
    pub name: String,
    pub company: String,
    pub tagline: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub duckdb_version: String,
}

pub struct EngineStatus {
    pub info: AppInfo,
    pub data_dir: String,
    pub log_dir: String,
    pub default_projects_dir: String,
    /// Non-empty when the application database was migrated on this launch.
    pub migration_summary: String,
    pub migration_backup: Option<String>,
}

pub struct NetworkSettingsDto {
    pub offline_mode: bool,
    pub block_database_connections: bool,
    pub update_checks_enabled: bool,
}

#[frb(sync)]
pub fn app_info() -> AppInfo {
    AppInfo {
        name: hds_core::APP_NAME.into(),
        company: hds_core::COMPANY.into(),
        tagline: hds_core::TAGLINE.into(),
        version: hds_core::APP_VERSION.into(),
        os: hds_core::identity::current_os().into(),
        arch: hds_core::identity::current_arch().into(),
        duckdb_version: duckdb_version(),
    }
}

/// `app_info` is a sync call made from widget builds, so the DuckDB instance
/// needed to read the version must be opened at most once per process.
fn duckdb_version() -> String {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            #[cfg(test)]
            tests::DUCKDB_OPENS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            hds_file_engine::analytics::open_engine()
                .ok()
                .and_then(|c| {
                    c.query_row("SELECT version()", [], |r| r.get::<_, String>(0))
                        .ok()
                })
                .unwrap_or_else(|| "unknown".into())
        })
        .clone()
}

/// Initialise the engine. `data_dir_override` supports portable mode and the
/// sandboxed data directories of mobile platforms.
pub fn init_engine(data_dir_override: Option<String>) -> Result<EngineStatus> {
    let paths = match data_dir_override {
        Some(dir) if !dir.trim().is_empty() => AppPaths::rooted_at(dir),
        _ => AppPaths::resolve()?,
    };
    let s = state::init(paths)?;
    let m = &s.app_migration;
    Ok(EngineStatus {
        info: app_info(),
        data_dir: s.paths.data_dir.display().to_string(),
        log_dir: s.paths.log_dir.display().to_string(),
        default_projects_dir: s.paths.default_projects_dir().display().to_string(),
        migration_summary: if m.applied.is_empty() {
            String::new()
        } else {
            format!(
                "Application data upgraded from schema v{} to v{}",
                m.from_version, m.to_version
            )
        },
        migration_backup: m.backup_path.as_ref().map(|p| p.display().to_string()),
    })
}

pub fn get_network_settings() -> Result<NetworkSettingsDto> {
    let s = state::get()?.policy.settings();
    Ok(NetworkSettingsDto {
        offline_mode: s.offline_mode,
        block_database_connections: s.block_database_connections,
        update_checks_enabled: s.update_checks_enabled,
    })
}

pub fn set_network_settings(settings: NetworkSettingsDto) -> Result<()> {
    let detail = format!(
        "offline {}, database connections {}, update checks {}",
        if settings.offline_mode { "on" } else { "off" },
        if settings.block_database_connections {
            "blocked"
        } else {
            "allowed"
        },
        if settings.update_checks_enabled {
            "on"
        } else {
            "off"
        }
    );
    crate::audit_log::record(
        "settings",
        "changed network settings",
        "",
        detail,
        set_network_settings_unaudited(settings),
    )
}

fn set_network_settings_unaudited(settings: NetworkSettingsDto) -> Result<()> {
    let st = state::get()?;
    let s = NetworkSettings {
        offline_mode: settings.offline_mode,
        block_database_connections: settings.block_database_connections,
        update_checks_enabled: settings.update_checks_enabled,
    };
    st.store.lock().set_pref(PREF_NETWORK, &s)?;
    st.policy.update(s);
    Ok(())
}

/// "system", "light" or "dark".
pub fn get_theme_mode() -> Result<String> {
    Ok(state::get()?
        .store
        .lock()
        .get_pref::<String>(PREF_THEME)?
        .unwrap_or_else(|| "system".into()))
}

pub fn set_theme_mode(mode: String) -> Result<()> {
    anyhow::ensure!(
        matches!(mode.as_str(), "system" | "light" | "dark"),
        "unknown theme mode {mode}"
    );
    state::get()?.store.lock().set_pref(PREF_THEME, &mode)?;
    Ok(())
}

/// Largest workbench layout document accepted from the UI.
const MAX_LAYOUT_BYTES: usize = 64 * 1024;

/// The workbench layout (panel sizes, collapsed panels, last workspace) as a
/// JSON object owned by the UI; `{}` when nothing was saved yet.
pub fn get_ui_layout() -> Result<String> {
    get_ui_object(PREF_LAYOUT)
}

pub fn set_ui_layout(json: String) -> Result<()> {
    let layout = parse_ui_object(&json, MAX_LAYOUT_BYTES, "the layout")?;
    state::get()?.store.lock().set_pref(PREF_LAYOUT, &layout)?;
    Ok(())
}

/// Open documents can carry unsaved SQL text, so they get more room than
/// the layout; anything larger is refused rather than truncated.
const MAX_OPEN_TABS_BYTES: usize = 4 * 1024 * 1024;

/// The documents open when the app last closed (Explorer files, SQL Studio
/// tabs with their text), as a JSON object owned by the UI; `{}` when
/// nothing was saved. Kept in the app preferences on this computer only.
pub fn get_open_tabs() -> Result<String> {
    get_ui_object(PREF_OPEN_TABS)
}

pub fn set_open_tabs(json: String) -> Result<()> {
    let tabs = parse_ui_object(&json, MAX_OPEN_TABS_BYTES, "the open-tab list")?;
    state::get()?.store.lock().set_pref(PREF_OPEN_TABS, &tabs)?;
    Ok(())
}

fn get_ui_object(key: &str) -> Result<String> {
    let value: Option<serde_json::Value> = state::get()?.store.lock().get_pref(key)?;
    Ok(value
        .filter(serde_json::Value::is_object)
        .map_or_else(|| "{}".into(), |v| v.to_string()))
}

/// A UI-owned JSON object, size-checked before it is parsed.
fn parse_ui_object(json: &str, max_bytes: usize, what: &str) -> Result<serde_json::Value> {
    anyhow::ensure!(json.len() <= max_bytes, "{what} is too large");
    let value: serde_json::Value = serde_json::from_str(json)?;
    anyhow::ensure!(value.is_object(), "{what} must be a JSON object");
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// How many times `app_info` opened a DuckDB instance to read the version.
    pub(super) static DUCKDB_OPENS: AtomicUsize = AtomicUsize::new(0);

    /// HDS-002: `app_info` is a sync call made from widget builds (status bar,
    /// home, settings); it must not open a DuckDB instance on every call.
    #[test]
    fn app_info_opens_duckdb_at_most_once_per_process() {
        let first = app_info();
        for _ in 0..20 {
            assert_eq!(app_info().duckdb_version, first.duckdb_version);
        }
        assert_ne!(
            first.duckdb_version, "unknown",
            "the bundled DuckDB reports its version"
        );
        assert_eq!(DUCKDB_OPENS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ui_objects_are_size_checked_objects() {
        assert!(parse_ui_object(r#"{"a":1}"#, 64, "x").is_ok());
        assert!(
            parse_ui_object("[1,2]", 64, "x").is_err(),
            "arrays are refused"
        );
        assert!(parse_ui_object("not json", 64, "x").is_err());
        let big = format!(r#"{{"sql":"{}"}}"#, "x".repeat(100));
        let err = parse_ui_object(&big, 64, "the open-tab list").unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
    }
}
