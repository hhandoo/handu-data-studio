//! Application lifecycle, identity and settings.

use crate::state::{self, PREF_LAYOUT, PREF_NETWORK, PREF_OPEN_TABS, PREF_THEME};
use anyhow::Result;
use flutter_rust_bridge::frb;
use hds_core::network::NetworkSettings;
use hds_core::AppPaths;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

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

/// One row of Settings > About > Components: a technology the app is built
/// on or carries, with its real version.
pub struct ComponentVersion {
    /// `Application`, `Toolchain`, `Engine libraries` or `Bundled runtimes`.
    pub group: String,
    pub name: String,
    /// `None` when the component is not bundled in this build or its
    /// version could not be read; `note` then says which.
    pub version: Option<String>,
    /// Where the version comes from, or why there is none.
    pub note: String,
}

const NOT_BUNDLED: &str = "not bundled in this build";

fn row(
    group: &str,
    name: &str,
    version: Option<String>,
    note: impl Into<String>,
) -> ComponentVersion {
    ComponentVersion {
        group: group.into(),
        name: name.into(),
        version: version.filter(|v| !v.trim().is_empty()),
        note: note.into(),
    }
}

/// The DuckDB row: the version `SELECT version()` returned, or, when the
/// engine could not open DuckDB (`"unknown"`), "unavailable" with the reason.
fn duckdb_row(version: &str, locked: Option<&str>) -> ComponentVersion {
    let ok = version != "unknown";
    let how = if ok {
        "SELECT version() at run time"
    } else {
        "unavailable: the engine could not open DuckDB to ask its version"
    };
    let note = match locked {
        Some(v) => format!("{how}; duckdb crate {v}"),
        None => how.to_string(),
    };
    row(
        "Engine libraries",
        "DuckDB",
        ok.then(|| version.to_string()),
        note,
    )
}

/// The versions of the technologies the engine is built with and the
/// runtimes the installation carries next to the executable. Not `sync`:
/// it runs the bundled `hds-runtime --version` and probes the bundled
/// Python (each with a time limit), so it runs on a worker thread. Flutter
/// and Dart are added by the UI, which knows them.
pub fn component_versions() -> Vec<ComponentVersion> {
    let exe = std::env::current_exe().ok();
    components_in(exe.as_deref().and_then(Path::parent))
}

/// [`component_versions`] for an installation in `dir` (`None`: unknown).
fn components_in(dir: Option<&Path>) -> Vec<ComponentVersion> {
    const APP: &str = "Application";
    const TOOLS: &str = "Toolchain";
    const LIBS: &str = "Engine libraries";
    const RUNTIMES: &str = "Bundled runtimes";
    let locked = crate::build_info::locked;
    let crate_note = |name: &str, how: &str| match locked(name) {
        Some(v) => format!("{how}; {name} crate {v}"),
        None => how.to_string(),
    };
    let mut out = vec![row(
        APP,
        "handuFORGE engine",
        Some(hds_core::APP_VERSION.into()),
        "workspace version",
    )];
    out.push(match dir.and_then(super::background::bundled_binary) {
        None => row(APP, "Background runtime (hds-runtime)", None, NOT_BUNDLED),
        Some(bin) => {
            match hds_kernel::bundle::first_output_line(&bin, "--version", Duration::from_secs(10))
            {
                Ok(line) => row(
                    APP,
                    "Background runtime (hds-runtime)",
                    Some(
                        line.strip_prefix("hds-runtime ")
                            .unwrap_or(&line)
                            .to_string(),
                    ),
                    "hds-runtime --version",
                ),
                Err(e) => row(
                    APP,
                    "Background runtime (hds-runtime)",
                    None,
                    format!("unavailable: {e}"),
                ),
            }
        }
    });

    let rustc = crate::build_info::RUSTC_VERSION;
    out.push(row(
        TOOLS,
        "Rust compiler",
        Some(rustc.strip_prefix("rustc ").unwrap_or(rustc).to_string()),
        if rustc.is_empty() {
            "not recorded by this build"
        } else {
            "rustc --version, recorded when the engine was built"
        },
    ));
    out.push(row(
        TOOLS,
        "flutter_rust_bridge",
        locked("flutter_rust_bridge").map(str::to_string),
        "Rust crate, from Cargo.lock at build time",
    ));

    out.push(duckdb_row(&duckdb_version(), locked("duckdb")));
    out.push(row(
        LIBS,
        "SQLite",
        Some(rusqlite::version().to_string()),
        crate_note("rusqlite", "linked library, asked at run time"),
    ));
    let (major, minor, rev) = git2::Version::get().libgit2_version();
    out.push(row(
        LIBS,
        "libgit2",
        Some(format!("{major}.{minor}.{rev}")),
        format!(
            "linked library, asked at run time; git2 crate {}",
            git2::Version::get().crate_version()
        ),
    ));
    out.push(row(
        LIBS,
        "PostgreSQL client (tokio-postgres)",
        locked("tokio-postgres").map(str::to_string),
        "Rust crate, from Cargo.lock at build time",
    ));
    out.push(row(
        LIBS,
        "MySQL/MariaDB client (mysql)",
        locked("mysql").map(str::to_string),
        "Rust crate, from Cargo.lock at build time",
    ));

    out.extend(bundled_runtimes(dir, RUNTIMES));
    out
}

fn bundled_runtimes(dir: Option<&Path>, group: &str) -> Vec<ComponentVersion> {
    use hds_kernel::bundle::{self, Bundled};
    let mut out = Vec::new();
    let Some(dir) = dir else {
        for name in [
            "Python",
            "ipykernel",
            "pandas",
            "pyarrow",
            "Java runtime",
            "Apache Spark",
        ] {
            out.push(row(
                group,
                name,
                None,
                "unavailable: the app's folder is unknown",
            ));
        }
        return out;
    };
    match bundle::python(dir) {
        Bundled::Found(info) => {
            out.push(row(
                group,
                "Python",
                Some(info.version.clone()),
                "python folder, asked at run time",
            ));
            for (name, v) in [
                ("ipykernel", info.ipykernel),
                ("pandas", info.pandas),
                ("pyarrow", info.pyarrow),
            ] {
                let note = if v.is_some() {
                    "in the bundled Python"
                } else {
                    "not installed in the bundled Python"
                };
                out.push(row(group, name, v, note));
            }
        }
        other => {
            let note = match other {
                Bundled::Unavailable(e) => format!("unavailable: {e}"),
                _ => NOT_BUNDLED.into(),
            };
            for name in ["Python", "ipykernel", "pandas", "pyarrow"] {
                out.push(row(group, name, None, note.clone()));
            }
        }
    }
    out.push(match bundle::java(dir) {
        Bundled::Found((vendor, v)) => {
            let note = if vendor.is_empty() {
                "jre/release".to_string()
            } else {
                format!("{vendor}, jre/release")
            };
            row(group, "Java runtime", Some(v), note)
        }
        Bundled::Unavailable(e) => row(group, "Java runtime", None, format!("unavailable: {e}")),
        Bundled::NotBundled => row(group, "Java runtime", None, NOT_BUNDLED),
    });
    out.push(match bundle::spark(dir) {
        Bundled::Found(v) => row(group, "Apache Spark", Some(v), "spark/RELEASE"),
        Bundled::Unavailable(e) => row(group, "Apache Spark", None, format!("unavailable: {e}")),
        Bundled::NotBundled => row(group, "Apache Spark", None, NOT_BUNDLED),
    });
    out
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

    fn version_of(rows: &[ComponentVersion], name: &str) -> Option<String> {
        rows.iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .version
            .clone()
    }

    /// The `version` of `name` in the workspace's Cargo.lock, read here
    /// independently of build.rs.
    fn lock_version(name: &str) -> String {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
                .expect("Cargo.lock");
        let mut found = Vec::new();
        let mut lines = lock.lines();
        let mut prev = "";
        while let Some(l) = lines.next() {
            // Only `[[package]]` entries, not e.g. `[[patch.unused]]`.
            let in_package = prev == "[[package]]";
            prev = l;
            if in_package && l == format!("name = \"{name}\"") {
                let v = lines.next().expect("version line");
                found.push(
                    v.trim_start_matches("version = \"")
                        .trim_end_matches('"')
                        .to_string(),
                );
            }
        }
        found.join(", ")
    }

    #[test]
    fn duckdb_row_says_unavailable_when_duckdb_cannot_be_read() {
        let failed = duckdb_row("unknown", Some("1.2.3"));
        assert_eq!(failed.version, None);
        assert!(failed.note.starts_with("unavailable: "), "{}", failed.note);
        assert!(!failed.note.contains("SELECT version()"), "{}", failed.note);
        assert!(
            failed.note.ends_with("; duckdb crate 1.2.3"),
            "{}",
            failed.note
        );

        let read = duckdb_row("v1.2.0", None);
        assert_eq!(read.version.as_deref(), Some("v1.2.0"));
        assert_eq!(read.note, "SELECT version() at run time");
    }

    #[test]
    fn engine_components_carry_real_versions() {
        let rows = components_in(None);
        assert!(rows
            .iter()
            .all(|r| !r.name.is_empty() && !r.group.is_empty()));
        assert!(
            rows.iter()
                .all(|r| r.version.is_some() || !r.note.is_empty()),
            "a row without a version says why"
        );
        assert_eq!(
            version_of(&rows, "handuFORGE engine").as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            version_of(&rows, "flutter_rust_bridge"),
            Some(lock_version("flutter_rust_bridge"))
        );
        assert_eq!(
            version_of(&rows, "PostgreSQL client (tokio-postgres)"),
            Some(lock_version("tokio-postgres"))
        );
        assert_eq!(
            version_of(&rows, "MySQL/MariaDB client (mysql)"),
            Some(lock_version("mysql"))
        );
        assert_eq!(
            version_of(&rows, "SQLite"),
            Some(rusqlite::version().to_string())
        );
        let sqlite: String = rusqlite::Connection::open_in_memory()
            .expect("sqlite")
            .query_row("SELECT sqlite_version()", [], |r| r.get(0))
            .expect("sqlite_version");
        assert_eq!(version_of(&rows, "SQLite"), Some(sqlite));
        // libgit2-sys is locked as `<crate>+<libgit2 version>`.
        let libgit2 = lock_version("libgit2-sys");
        assert_eq!(
            version_of(&rows, "libgit2").as_deref(),
            libgit2.split('+').nth(1)
        );
        let duck = version_of(&rows, "DuckDB").expect("DuckDB");
        assert_eq!(duck, duckdb_version());
        // The compiler is the one running this test's build.
        let rustc = version_of(&rows, "Rust compiler").expect("rustc");
        let real =
            std::process::Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
                .arg("--version")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
        if !real.is_empty() {
            assert_eq!(format!("rustc {rustc}"), real);
        }
    }

    #[test]
    fn runtimes_an_installation_lacks_are_not_bundled() {
        let dir = tempfile::tempdir().expect("tmp");
        let rows = components_in(Some(dir.path()));
        for name in [
            "Background runtime (hds-runtime)",
            "Python",
            "ipykernel",
            "pandas",
            "pyarrow",
            "Java runtime",
            "Apache Spark",
        ] {
            let r = rows.iter().find(|r| r.name == name).expect(name);
            assert_eq!(r.version, None, "{name}");
            assert_eq!(r.note, NOT_BUNDLED, "{name}");
        }
    }

    #[test]
    fn bundled_runtimes_report_the_versions_of_their_files() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("jre")).expect("jre");
        std::fs::create_dir_all(dir.path().join("spark")).expect("spark");
        std::fs::write(
            dir.path().join("jre/release"),
            "IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_RUNTIME_VERSION=\"17.0.21.1+2\"\n",
        )
        .expect("release");
        std::fs::write(
            dir.path().join("spark/RELEASE"),
            "Spark 4.2.1 built for Hadoop 3.5.0\n",
        )
        .expect("RELEASE");
        let rows = components_in(Some(dir.path()));
        assert_eq!(
            version_of(&rows, "Java runtime").as_deref(),
            Some("17.0.21.1+2")
        );
        assert_eq!(version_of(&rows, "Apache Spark").as_deref(), Some("4.2.1"));
    }

    /// A built `hds-runtime` (HDS_RUNTIME_BIN, as the background tests use)
    /// placed in an installation's `lib` folder reports the workspace version.
    #[cfg(unix)]
    #[test]
    fn the_bundled_background_runtime_reports_its_version() {
        let Some(bin) = std::env::var_os("HDS_RUNTIME_BIN").filter(|p| !p.is_empty()) else {
            eprintln!("HDS_RUNTIME_BIN not set; skipped");
            return;
        };
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("lib")).expect("lib");
        std::os::unix::fs::symlink(&bin, dir.path().join("lib/hds-runtime")).expect("link");
        let rows = components_in(Some(dir.path()));
        assert_eq!(
            version_of(&rows, "Background runtime (hds-runtime)").as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    /// `HDS_TEST_BUNDLE` names a bundle folder made by the packaging scripts
    /// (`python`, `jre`, `spark`); every bundled runtime then has a version.
    #[test]
    fn a_real_bundle_lists_every_bundled_runtime() {
        let Some(dir) = std::env::var_os("HDS_TEST_BUNDLE").filter(|p| !p.is_empty()) else {
            eprintln!("HDS_TEST_BUNDLE not set; skipped");
            return;
        };
        let rows = components_in(Some(Path::new(&dir)));
        for r in &rows {
            eprintln!("{} / {}: {:?} ({})", r.group, r.name, r.version, r.note);
        }
        for r in rows.iter().filter(|r| r.group == "Bundled runtimes") {
            assert!(r.version.is_some(), "{}: {}", r.name, r.note);
        }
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
