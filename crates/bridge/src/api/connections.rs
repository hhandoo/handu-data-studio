//! Connection Manager: profiles, folders, credentials, live sessions and the
//! database navigator.
//!
//! The UI never sees driver-specific behaviour: it receives each driver's
//! capabilities and renders the navigator from them.

use crate::api::explorer::{
    export_format, export_result, rowset, ExportFormatDto, ExportResultDto, RowSetDto,
};
use crate::api::projects::record_history_if_open;
use crate::state::{self, AppState, LiveSession, SessionHealth};
use anyhow::{anyhow, bail, Context, Result};
use flutter_rust_bridge::frb;
use hds_connectors::profiles::{self, profile_config, set_profile_config};
use hds_connectors::{
    Capabilities, ConnectionConfig, ConnectorError, ConstraintKind, Driver, ObjectKind, ObjectPath,
    Password, TlsConfig, TlsMode,
};
use hds_credentials::{
    CredentialError, CredentialRef, EncryptedFileVault, OsVault, Secret, SecretStore,
};
use hds_metadata::StoredConnection;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

// ---- DTOs -------------------------------------------------------------------------

pub struct CapabilitiesDto {
    pub multiple_databases: bool,
    pub schemas: bool,
    pub views: bool,
    pub materialized_views: bool,
    pub functions: bool,
    pub procedures: bool,
    pub sequences: bool,
    pub indexes: bool,
    pub foreign_keys: bool,
    pub check_constraints: bool,
    pub table_ddl: bool,
    pub tls: bool,
    pub tls_prefer: bool,
    pub cancel: bool,
    pub read_only: bool,
}

pub struct DriverInfoDto {
    /// Stable identifier stored in profiles (`postgres`, `mysql`, ...).
    pub token: String,
    pub label: String,
    pub file_based: bool,
    pub default_port: u16,
    pub capabilities: CapabilitiesDto,
}

pub enum TlsModeDto {
    Disable,
    Prefer,
    Require,
    VerifyFull,
}

pub struct ConnectionSettingsDto {
    pub driver: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub file_path: String,
    pub tls_mode: TlsModeDto,
    pub ca_cert_path: String,
    pub client_cert_path: String,
    pub client_key_path: String,
    pub read_only: bool,
    pub connect_timeout_secs: u32,
    pub query_timeout_secs: u32,
}

pub struct ConnectionFolderDto {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

pub struct ConnectionProfileDto {
    pub id: String,
    pub name: String,
    pub folder_id: Option<String>,
    /// Present unless the stored settings could not be read.
    pub settings: Option<ConnectionSettingsDto>,
    pub settings_error: Option<String>,
    pub driver_label: String,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub description: String,
    /// `none`, `os` (operating system vault) or `file` (encrypted file).
    pub password_storage: String,
    pub last_connected_at: Option<String>,
    pub updated_at: String,
}

pub struct ConnectionTreeDto {
    pub folders: Vec<ConnectionFolderDto>,
    pub connections: Vec<ConnectionProfileDto>,
}

pub enum PasswordAction {
    /// Leave the saved password (if any) unchanged.
    Keep,
    /// Forget any saved password; ask on connect.
    Clear,
    /// Save `password` in the vault named by `password_store`.
    Save,
}

pub struct SaveConnectionRequest {
    /// `None` creates a new profile.
    pub id: Option<String>,
    pub name: String,
    pub folder_id: Option<String>,
    pub settings: ConnectionSettingsDto,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub description: String,
    pub password_action: PasswordAction,
    pub password: Option<String>,
    /// `os` or `file`; used with [`PasswordAction::Save`].
    pub password_store: String,
}

pub struct CredentialStatusDto {
    pub os_vault_available: bool,
    pub os_vault_name: String,
    pub os_vault_problem: Option<String>,
    pub file_vault_path: String,
    pub file_vault_exists: bool,
    pub file_vault_unlocked: bool,
    /// The store new passwords go to by default.
    pub recommended_store: String,
}

pub struct TestResultDto {
    pub ok: bool,
    pub server_version: String,
    pub current_database: String,
    pub elapsed_ms: i64,
    pub error_kind: Option<String>,
    pub message: Option<String>,
}

pub enum ConnectStatus {
    Connected,
    /// The server asked for a password and none was available.
    PasswordRequired,
    /// The password is in the encrypted credential file, which is locked.
    VaultLocked,
    Failed,
}

pub struct SessionInfoDto {
    pub profile_id: String,
    pub driver: String,
    pub server_version: String,
    pub current_database: String,
    pub read_only: bool,
    pub connected_at: String,
    pub capabilities: CapabilitiesDto,
}

pub struct ConnectResultDto {
    pub status: ConnectStatus,
    pub session: Option<SessionInfoDto>,
    pub error_kind: Option<String>,
    pub message: Option<String>,
}

pub struct SessionStatusDto {
    pub profile_id: String,
    pub connected_at: String,
    pub healthy: bool,
    /// A query or metadata call is running right now.
    pub busy: bool,
    pub latency_ms: Option<i64>,
    pub last_checked_at: Option<String>,
    pub last_error: Option<String>,
}

pub struct DbObjectInfoDto {
    pub name: String,
    /// `table`, `view`, `materialized_view`, `function`, `procedure`, `sequence`.
    pub kind: String,
    pub detail: String,
    pub is_relation: bool,
}

pub struct ColumnInfoDto {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub primary_key: bool,
}

pub struct IndexInfoDto {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    pub definition: String,
}

pub struct ConstraintInfoDto {
    pub name: String,
    /// `primary_key`, `foreign_key`, `unique`, `check`.
    pub kind: String,
    pub columns: Vec<String>,
    pub referenced_table: Option<String>,
    pub referenced_columns: Vec<String>,
    pub definition: String,
}

pub struct TableDetailsDto {
    pub columns: Vec<ColumnInfoDto>,
    pub indexes: Vec<IndexInfoDto>,
    pub constraints: Vec<ConstraintInfoDto>,
    pub ddl: Option<String>,
}

pub struct QueryResultDto {
    pub result: RowSetDto,
    pub truncated: bool,
    pub statements_executed: u32,
    pub rows_affected: Option<i64>,
    pub elapsed_ms: i64,
}

pub struct ConnectionsExportResultDto {
    pub path: String,
    pub written: bool,
    pub already_exists: bool,
    pub connections: u32,
    pub includes_passwords: bool,
}

pub struct ConnectionsFileSummaryDto {
    pub connections: u32,
    pub folders: u32,
    pub has_passwords: bool,
    /// The passwords are tied to their connection settings (export format
    /// version 2). False for an older file with passwords: the user
    /// must confirm them (`accept_unbound_passwords`) after checking each
    /// connection's host and TLS mode.
    pub passwords_bound: bool,
    /// Where each connection would send its password.
    pub entries: Vec<ConnectionsFileEntryDto>,
}

pub struct ConnectionsFileEntryDto {
    pub name: String,
    pub driver: String,
    pub host: String,
    pub port: u16,
    pub file_path: String,
    pub tls_mode: TlsModeDto,
    pub read_only: bool,
}

pub struct ImportReportDto {
    pub connections: u32,
    pub folders: u32,
    pub passwords: u32,
}

// ---- conversions --------------------------------------------------------------------

fn caps(c: Capabilities) -> CapabilitiesDto {
    CapabilitiesDto {
        multiple_databases: c.multiple_databases,
        schemas: c.schemas,
        views: c.views,
        materialized_views: c.materialized_views,
        functions: c.functions,
        procedures: c.procedures,
        sequences: c.sequences,
        indexes: c.indexes,
        foreign_keys: c.foreign_keys,
        check_constraints: c.check_constraints,
        table_ddl: c.table_ddl,
        tls: c.tls,
        tls_prefer: c.tls_prefer,
        cancel: c.cancel,
        read_only: c.read_only,
    }
}

fn tls_mode_dto(m: TlsMode) -> TlsModeDto {
    match m {
        TlsMode::Disable => TlsModeDto::Disable,
        TlsMode::Prefer => TlsModeDto::Prefer,
        TlsMode::Require => TlsModeDto::Require,
        TlsMode::VerifyFull => TlsModeDto::VerifyFull,
    }
}

fn settings_dto(c: &ConnectionConfig) -> ConnectionSettingsDto {
    ConnectionSettingsDto {
        driver: c.driver.token().into(),
        host: c.host.clone(),
        port: c.port,
        database: c.database.clone(),
        username: c.username.clone(),
        file_path: c.file_path.clone(),
        tls_mode: tls_mode_dto(c.tls.mode),
        ca_cert_path: c.tls.ca_cert_path.clone(),
        client_cert_path: c.tls.client_cert_path.clone(),
        client_key_path: c.tls.client_key_path.clone(),
        read_only: c.read_only,
        connect_timeout_secs: c.connect_timeout_secs,
        query_timeout_secs: c.query_timeout_secs,
    }
}

fn settings_from_dto(d: &ConnectionSettingsDto) -> Result<ConnectionConfig> {
    let driver = Driver::from_token(&d.driver)
        .ok_or_else(|| anyhow!("unknown database type `{}`", d.driver))?;
    let mut c = ConnectionConfig::new(driver);
    c.host = d.host.trim().to_string();
    c.port = d.port;
    c.database = d.database.trim().to_string();
    c.username = d.username.clone();
    c.file_path = d.file_path.trim().to_string();
    c.tls = TlsConfig {
        mode: match d.tls_mode {
            TlsModeDto::Disable => TlsMode::Disable,
            TlsModeDto::Prefer => TlsMode::Prefer,
            TlsModeDto::Require => TlsMode::Require,
            TlsModeDto::VerifyFull => TlsMode::VerifyFull,
        },
        ca_cert_path: d.ca_cert_path.trim().to_string(),
        client_cert_path: d.client_cert_path.trim().to_string(),
        client_key_path: d.client_key_path.trim().to_string(),
    };
    c.read_only = d.read_only;
    c.connect_timeout_secs = d.connect_timeout_secs;
    c.query_timeout_secs = d.query_timeout_secs;
    Ok(c)
}

fn profile_dto(c: &StoredConnection) -> ConnectionProfileDto {
    let (settings, settings_error) = match profile_config(c) {
        Ok(cfg) => (Some(settings_dto(&cfg)), None),
        Err(e) => (None, Some(e.to_string())),
    };
    ConnectionProfileDto {
        id: c.id.clone(),
        name: c.name.clone(),
        folder_id: c.folder_id.clone(),
        settings,
        settings_error,
        driver_label: profiles::driver_of(c)
            .map(|d| d.label().to_string())
            .unwrap_or_else(|| c.driver.clone()),
        color: c.color.clone(),
        favorite: c.favorite,
        tags: c.tags.clone(),
        description: c.description.clone(),
        password_storage: c.credential_store.clone(),
        last_connected_at: c.last_connected_at.clone(),
        updated_at: c.updated_at.clone(),
    }
}

fn kind_token(k: ObjectKind) -> &'static str {
    match k {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "materialized_view",
        ObjectKind::Function => "function",
        ObjectKind::Procedure => "procedure",
        ObjectKind::Sequence => "sequence",
    }
}

fn error_kind(e: &ConnectorError) -> &'static str {
    match e {
        ConnectorError::Config(_) => "config",
        ConnectorError::NetworkBlocked(_) => "network_blocked",
        ConnectorError::Auth(_) => "auth",
        ConnectorError::Connect(_) => "connect",
        ConnectorError::Tls(_) => "tls",
        ConnectorError::Query(_) => "query",
        ConnectorError::Cancelled => "cancelled",
        ConnectorError::Timeout(_) => "timeout",
        ConnectorError::ReadOnly(_) => "read_only",
        ConnectorError::Unsupported(_) => "unsupported",
        ConnectorError::Disconnected(_) => "disconnected",
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ---- drivers ----------------------------------------------------------------------

/// Database types this build can connect to.
pub fn list_drivers() -> Vec<DriverInfoDto> {
    Driver::ALL
        .iter()
        .map(|d| DriverInfoDto {
            token: d.token().into(),
            label: d.label().into(),
            file_based: d.is_file_based(),
            default_port: d.default_port(),
            capabilities: caps(d.capabilities()),
        })
        .collect()
}

// ---- credentials ------------------------------------------------------------------

pub(crate) fn file_vault(st: &AppState) -> Result<Option<Arc<EncryptedFileVault>>> {
    let mut guard = st.file_vault.lock();
    if guard.is_none() {
        let path = st.credential_file_path();
        if EncryptedFileVault::exists(&path) {
            *guard = Some(Arc::new(EncryptedFileVault::open(&path)?));
        }
    }
    Ok(guard.clone())
}

pub(crate) fn store_for(st: &AppState, kind: &str) -> Result<Arc<dyn SecretStore>> {
    match kind {
        "os" => {
            OsVault::availability().map_err(|e| anyhow!("{e}"))?;
            Ok(Arc::new(OsVault::default()))
        }
        "file" => {
            let v = file_vault(st)?.ok_or_else(|| {
                anyhow!(
                    "no encrypted credential file exists yet; create one in the Connection Manager"
                )
            })?;
            if !v.is_unlocked() {
                bail!(CredentialError::Locked);
            }
            Ok(v)
        }
        other => bail!("unknown credential store `{other}`"),
    }
}

/// Where passwords can be saved on this machine.
pub fn credential_status() -> Result<CredentialStatusDto> {
    let st = state::get()?;
    let os = OsVault::availability();
    let fv = file_vault(st)?;
    let path = st.credential_file_path();
    Ok(CredentialStatusDto {
        os_vault_available: os.is_ok(),
        os_vault_name: OsVault::default().backend_name().into(),
        os_vault_problem: os.err().map(|e| e.to_string()),
        file_vault_path: path.display().to_string(),
        file_vault_exists: fv.is_some(),
        file_vault_unlocked: fv.as_ref().is_some_and(|v| v.is_unlocked()),
        recommended_store: if OsVault::availability().is_ok() {
            "os".into()
        } else {
            "file".into()
        },
    })
}

/// Create the encrypted credential file (fallback vault) and unlock it.
pub fn create_credential_file(passphrase: String) -> Result<CredentialStatusDto> {
    let st = state::get()?;
    let path = st.credential_file_path();
    let v = EncryptedFileVault::create(&path, &passphrase)?;
    *st.file_vault.lock() = Some(Arc::new(v));
    tracing::info!("encrypted credential file created");
    credential_status()
}

pub fn unlock_credential_file(passphrase: String) -> Result<CredentialStatusDto> {
    let st = state::get()?;
    let v = file_vault(st)?.ok_or_else(|| anyhow!("no encrypted credential file exists yet"))?;
    v.unlock(&passphrase)?;
    credential_status()
}

pub fn lock_credential_file() -> Result<CredentialStatusDto> {
    let st = state::get()?;
    if let Some(v) = file_vault(st)? {
        v.lock();
    }
    credential_status()
}

pub fn change_credential_file_passphrase(new_passphrase: String) -> Result<CredentialStatusDto> {
    let st = state::get()?;
    let v = file_vault(st)?.ok_or_else(|| anyhow!("no encrypted credential file exists yet"))?;
    v.change_passphrase(&new_passphrase)?;
    credential_status()
}

fn saved_password(st: &AppState, c: &StoredConnection) -> Result<Option<Secret>, CredentialError> {
    let Some(r) = &c.credential_ref else {
        return Ok(None);
    };
    let key = CredentialRef::from_raw(r.clone());
    let res = match c.credential_store.as_str() {
        "os" => OsVault::default().get(&key),
        "file" => match file_vault(st).map_err(|e| CredentialError::Vault(e.to_string()))? {
            Some(v) => v.get(&key),
            None => Err(CredentialError::NotFound),
        },
        _ => return Ok(None),
    };
    match res {
        Ok(s) => Ok(Some(s)),
        Err(CredentialError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

fn forget_password(st: &AppState, c: &StoredConnection) {
    let Some(r) = &c.credential_ref else {
        return;
    };
    let key = CredentialRef::from_raw(r.clone());
    let res = match c.credential_store.as_str() {
        "os" => OsVault::default().delete(&key),
        "file" => match file_vault(st) {
            Ok(Some(v)) => v.delete(&key),
            _ => Ok(()),
        },
        _ => Ok(()),
    };
    if let Err(e) = res {
        // Not fatal: the profile no longer references the entry.
        tracing::warn!(error = %e, "could not remove a saved password from the vault");
    }
}

/// Save `secret` in `store_kind` and point the profile at it.
fn put_password(
    st: &AppState,
    c: &mut StoredConnection,
    secret: &Secret,
    store_kind: &str,
) -> Result<()> {
    let store = store_for(st, store_kind)?;
    let key = CredentialRef::generate();
    store.put(&key, secret)?;
    c.credential_ref = Some(key.as_str().to_string());
    c.credential_store = store_kind.to_string();
    Ok(())
}

// ---- profiles and folders ---------------------------------------------------------------

pub fn connection_tree() -> Result<ConnectionTreeDto> {
    let st = state::get()?;
    let store = st.store.lock();
    Ok(ConnectionTreeDto {
        folders: store
            .list_connection_folders()?
            .into_iter()
            .map(|f| ConnectionFolderDto {
                id: f.id,
                name: f.name,
                parent_id: f.parent_id,
            })
            .collect(),
        connections: store.list_connections()?.iter().map(profile_dto).collect(),
    })
}

/// Create or update a profile. Settings are validated first; the password,
/// when saved, goes to a vault and never to the metadata database.
pub fn save_connection(request: SaveConnectionRequest) -> Result<ConnectionProfileDto> {
    let target = request.name.clone();
    let action = if request.id.is_none() {
        "created"
    } else {
        "changed"
    };
    let detail = format!(
        "{}; read-only {}",
        request.settings.driver,
        if request.settings.read_only {
            "on"
        } else {
            "off"
        }
    );
    crate::audit_log::record(
        "connections",
        action,
        &target,
        detail,
        save_connection_unaudited(request),
    )
}

fn save_connection_unaudited(request: SaveConnectionRequest) -> Result<ConnectionProfileDto> {
    let st = state::get()?;
    let cfg = settings_from_dto(&request.settings)?;
    cfg.validate()?;
    let existing = match &request.id {
        Some(id) => Some(st.store.lock().get_connection(id)?),
        None => None,
    };
    let mut p = existing
        .clone()
        .unwrap_or_else(|| StoredConnection::new("", "", serde_json::Value::Null));
    p.name = request.name;
    p.folder_id = request.folder_id;
    p.color = request.color;
    p.favorite = request.favorite;
    p.tags = request
        .tags
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    p.description = request.description;
    set_profile_config(&mut p, &cfg)?;

    let old = existing.filter(|e| e.credential_ref.is_some());
    match request.password_action {
        PasswordAction::Keep => {}
        PasswordAction::Clear => {
            p.credential_ref = None;
            p.credential_store = "none".into();
        }
        PasswordAction::Save => {
            let pw = request.password.unwrap_or_default();
            put_password(st, &mut p, &Secret::new(pw), &request.password_store)?;
        }
    }
    let saved = match st.store.lock().save_connection(&p) {
        Ok(s) => s,
        Err(e) => {
            // Do not leave an unreferenced secret behind.
            if !matches!(request.password_action, PasswordAction::Keep) {
                forget_password(st, &p);
            }
            return Err(e.into());
        }
    };
    if let Some(old) = old {
        if old.credential_ref != saved.credential_ref {
            forget_password(st, &old);
        }
    }
    close_if_changed(st, &saved.id, &cfg);
    Ok(profile_dto(&saved))
}

/// Delete a profile and its saved password. Requires confirmation in the UI.
pub fn delete_connection(id: String) -> Result<()> {
    let target = crate::audit_log::connection_name(&id);
    crate::audit_log::record(
        "connections",
        "deleted",
        &target,
        "",
        delete_connection_unaudited(id),
    )
}

fn delete_connection_unaudited(id: String) -> Result<()> {
    let st = state::get()?;
    disconnect(id.clone())?;
    let p = st.store.lock().get_connection(&id)?;
    st.store.lock().delete_connection(&id)?;
    forget_password(st, &p);
    // A removed connection is no longer allowed for runs without the app.
    if let Err(e) = hds_service::set_connection_allowed(&st.store.lock(), &id, false) {
        tracing::warn!(error = %e, "could not update the connections allowed without the app");
    }
    Ok(())
}

/// Copy a profile. The saved password is copied too when its vault is
/// readable; otherwise the copy asks for one on connect.
pub fn duplicate_connection(id: String) -> Result<ConnectionProfileDto> {
    let st = state::get()?;
    let src = st.store.lock().get_connection(&id)?;
    let mut copy = profiles::duplicate_profile(&st.store.lock(), &id)?;
    if let Ok(Some(secret)) = saved_password(st, &src) {
        if let Err(e) = put_password(st, &mut copy, &secret, &src.credential_store) {
            tracing::warn!(error = %e, "password not copied to the duplicate");
        }
    }
    let saved = st.store.lock().save_connection(&copy)?;
    Ok(profile_dto(&saved))
}

pub fn set_connection_favorite(id: String, favorite: bool) -> Result<()> {
    let st = state::get()?;
    let store = st.store.lock();
    let mut p = store.get_connection(&id)?;
    p.favorite = favorite;
    store.save_connection(&p)?;
    Ok(())
}

pub fn move_connection(id: String, folder_id: Option<String>) -> Result<()> {
    let st = state::get()?;
    let store = st.store.lock();
    let mut p = store.get_connection(&id)?;
    p.folder_id = folder_id;
    store.save_connection(&p)?;
    Ok(())
}

pub fn create_connection_folder(
    name: String,
    parent_id: Option<String>,
) -> Result<ConnectionFolderDto> {
    let st = state::get()?;
    let f = st
        .store
        .lock()
        .create_connection_folder(&name, parent_id.as_deref())?;
    Ok(ConnectionFolderDto {
        id: f.id,
        name: f.name,
        parent_id: f.parent_id,
    })
}

pub fn rename_connection_folder(id: String, name: String) -> Result<()> {
    state::get()?
        .store
        .lock()
        .rename_connection_folder(&id, &name)?;
    Ok(())
}

pub fn move_connection_folder(id: String, parent_id: Option<String>) -> Result<()> {
    state::get()?
        .store
        .lock()
        .move_connection_folder(&id, parent_id.as_deref())?;
    Ok(())
}

/// Delete a folder; its connections and sub-folders move to its parent.
pub fn delete_connection_folder(id: String) -> Result<()> {
    let target = id.clone();
    crate::audit_log::record(
        "connections",
        "deleted a folder",
        &target,
        "",
        delete_connection_folder_unaudited(id),
    )
}

fn delete_connection_folder_unaudited(id: String) -> Result<()> {
    state::get()?.store.lock().delete_connection_folder(&id)?;
    Ok(())
}

// ---- testing and sessions -----------------------------------------------------------------

/// Whether `new` sends the password to the same place, as safely, as
/// `saved`: the saved password is only used for a test when it is.
fn same_endpoint(saved: &ConnectionConfig, new: &ConnectionConfig) -> bool {
    saved.driver == new.driver
        && saved.host.trim().eq_ignore_ascii_case(new.host.trim())
        && saved.port == new.port
        && saved.tls == new.tls
}

/// Close the open session of `id` when its settings are no longer the saved
/// ones, so a stricter setting (read-only, TLS) is never left unapplied.
fn close_if_changed(st: &AppState, id: &str, cfg: &ConnectionConfig) {
    let changed = st.sessions.lock().get(id).is_some_and(|s| s.config != *cfg);
    if changed {
        let _ = disconnect(id.to_string());
    }
}

/// Try settings without saving them. With no `password`, the profile's saved
/// password is used when `profile_id` is given.
pub fn test_connection(
    settings: ConnectionSettingsDto,
    password: Option<String>,
    profile_id: Option<String>,
) -> Result<TestResultDto> {
    let st = state::get()?;
    let cfg = settings_from_dto(&settings)?;
    let pw = match (password, profile_id) {
        (Some(p), _) => Password::new(p),
        (None, Some(id)) => {
            let p = st.store.lock().get_connection(&id)?;
            if !same_endpoint(&profile_config(&p)?, &cfg) {
                bail!(
                    "the server, port or TLS settings changed: type the password to test them, \
                     so the saved password is not sent to a server it was not saved for"
                );
            }
            match saved_password(st, &p)? {
                Some(s) => Password::new(s.expose()),
                None => Password::none(),
            }
        }
        (None, None) => Password::none(),
    };
    let started = Instant::now();
    let outcome = hds_connectors::connect(&cfg, &pw, &st.policy).and_then(|mut c| {
        c.ping()?;
        c.server_info()
    });
    let elapsed_ms = started.elapsed().as_millis() as i64;
    Ok(match outcome {
        Ok(info) => TestResultDto {
            ok: true,
            server_version: info.version,
            current_database: info.current_database,
            elapsed_ms,
            error_kind: None,
            message: None,
        },
        Err(e) => TestResultDto {
            ok: false,
            server_version: String::new(),
            current_database: String::new(),
            elapsed_ms,
            error_kind: Some(error_kind(&e).into()),
            message: Some(e.to_string()),
        },
    })
}

fn session(st: &AppState, id: &str) -> Result<Arc<LiveSession>> {
    st.sessions
        .lock()
        .get(id)
        .cloned()
        .ok_or_else(|| anyhow!("this connection is not open; connect first"))
}

fn session_info(s: &LiveSession) -> SessionInfoDto {
    SessionInfoDto {
        profile_id: s.profile_id.clone(),
        driver: s.config.driver.token().into(),
        server_version: s.server_version.lock().clone(),
        current_database: s.current_database.lock().clone(),
        read_only: s.config.read_only,
        connected_at: s.connected_at.lock().clone(),
        capabilities: caps(s.config.driver.capabilities()),
    }
}

fn failed(status: ConnectStatus, kind: &str, message: String) -> ConnectResultDto {
    ConnectResultDto {
        status,
        session: None,
        error_kind: Some(kind.into()),
        message: Some(message),
    }
}

/// Open a session for a saved profile. Connecting an open profile returns
/// the existing session.
///
/// `password` overrides the saved one; with `save_password` it is stored in
/// `password_store` once the connection succeeds.
pub fn connect(
    id: String,
    password: Option<String>,
    save_password: bool,
    password_store: String,
) -> Result<ConnectResultDto> {
    let st = state::get()?;
    if let Some(s) = st.sessions.lock().get(&id).cloned() {
        return Ok(ConnectResultDto {
            status: ConnectStatus::Connected,
            session: Some(session_info(&s)),
            error_kind: None,
            message: None,
        });
    }
    let profile = st.store.lock().get_connection(&id)?;
    let cfg = profile_config(&profile)?;
    let supplied = password.is_some();
    let pw = match password {
        Some(p) => Password::new(p),
        None => match saved_password(st, &profile) {
            Ok(Some(s)) => Password::new(s.expose()),
            Ok(None) => Password::none(),
            Err(CredentialError::Locked) => {
                return Ok(failed(
                    ConnectStatus::VaultLocked,
                    "vault_locked",
                    "The saved password is in the encrypted credential file, which is locked."
                        .into(),
                ))
            }
            Err(e) => return Ok(failed(ConnectStatus::Failed, "vault", e.to_string())),
        },
    };
    let had_password = !pw.expose().is_empty();
    let mut conn = match hds_connectors::connect(&cfg, &pw, &st.policy) {
        Ok(c) => c,
        Err(e @ ConnectorError::Auth(_)) if !supplied => {
            let status = if had_password {
                ConnectStatus::Failed
            } else {
                ConnectStatus::PasswordRequired
            };
            return Ok(failed(status, "auth", e.to_string()));
        }
        Err(e) => return Ok(failed(ConnectStatus::Failed, error_kind(&e), e.to_string())),
    };
    let info = match conn.server_info() {
        Ok(i) => i,
        Err(e) => return Ok(failed(ConnectStatus::Failed, error_kind(&e), e.to_string())),
    };

    if supplied && save_password {
        let mut p = profile.clone();
        put_password(st, &mut p, &Secret::new(pw.expose()), &password_store)?;
        st.store.lock().save_connection(&p)?;
        if profile.credential_ref.is_some() {
            forget_password(st, &profile);
        }
    }
    if let Err(e) = st.store.lock().mark_connection_used(&id) {
        tracing::warn!(error = %e, "could not record the connection time");
    }

    let cancel = conn.cancel_handle();
    let s = Arc::new(LiveSession {
        profile_id: id.clone(),
        config: cfg,
        password: pw,
        connector: Mutex::new(Some(conn)),
        cancel: Mutex::new(cancel),
        server_version: Mutex::new(info.version),
        current_database: Mutex::new(info.current_database),
        connected_at: Mutex::new(now()),
        health: Mutex::new(SessionHealth {
            healthy: true,
            last_checked_at: Some(now()),
            latency_ms: None,
            last_error: None,
        }),
    });
    st.sessions.lock().insert(id, s.clone());
    Ok(ConnectResultDto {
        status: ConnectStatus::Connected,
        session: Some(session_info(&s)),
        error_kind: None,
        message: None,
    })
}

/// Close a session. Running work is cancelled first.
pub fn disconnect(id: String) -> Result<()> {
    let st = state::get()?;
    let removed = st.sessions.lock().remove(&id);
    if let Some(s) = removed {
        let cancel = s.cancel.lock().clone();
        let _ = cancel.cancel();
        // Dropping the connector closes the connection.
        s.connector.lock().take();
        tracing::info!("connection closed");
    }
    Ok(())
}

/// Re-open a session with the same settings and password (for example after
/// the server restarted or the network dropped). A session whose saved
/// settings changed is closed instead: connect again to use them.
pub fn reconnect(id: String) -> Result<SessionInfoDto> {
    let st = state::get()?;
    let s = session(st, &id)?;
    let saved = profile_config(&st.store.lock().get_connection(&id)?)?;
    if saved != s.config {
        disconnect(id)?;
        bail!("the connection's settings changed since it was opened: connect again to use them");
    }
    let cancel = s.cancel.lock().clone();
    let _ = cancel.cancel();
    let mut slot = s.connector.lock();
    slot.take();
    let mut conn = hds_connectors::connect(&s.config, &s.password, &st.policy)?;
    let info = conn.server_info()?;
    *s.cancel.lock() = conn.cancel_handle();
    *slot = Some(conn);
    drop(slot);
    *s.server_version.lock() = info.version;
    *s.current_database.lock() = info.current_database;
    *s.connected_at.lock() = now();
    *s.health.lock() = SessionHealth {
        healthy: true,
        last_checked_at: Some(now()),
        latency_ms: None,
        last_error: None,
    };
    Ok(session_info(&s))
}

fn status_of(s: &LiveSession, busy: bool) -> SessionStatusDto {
    let h = s.health.lock().clone();
    SessionStatusDto {
        profile_id: s.profile_id.clone(),
        connected_at: s.connected_at.lock().clone(),
        healthy: h.healthy,
        busy,
        latency_ms: h.latency_ms,
        last_checked_at: h.last_checked_at,
        last_error: h.last_error,
    }
}

/// Health check: a round trip to the server. A session that is busy running
/// a query is reported as busy without being interrupted.
pub fn check_connection(id: String) -> Result<SessionStatusDto> {
    let st = state::get()?;
    let s = session(st, &id)?;
    let Some(mut guard) = s.connector.try_lock() else {
        return Ok(status_of(&s, true));
    };
    let started = Instant::now();
    let res = match guard.as_mut() {
        Some(c) => c.ping(),
        None => Err(ConnectorError::Disconnected(
            "the session was closed".into(),
        )),
    };
    drop(guard);
    {
        let mut h = s.health.lock();
        h.last_checked_at = Some(now());
        match res {
            Ok(()) => {
                h.healthy = true;
                h.latency_ms = Some(started.elapsed().as_millis() as i64);
                h.last_error = None;
            }
            Err(e) => {
                h.healthy = false;
                h.latency_ms = None;
                h.last_error = Some(e.to_string());
            }
        }
    }
    Ok(status_of(&s, false))
}

pub fn open_sessions() -> Result<Vec<SessionStatusDto>> {
    let st = state::get()?;
    let list: Vec<Arc<LiveSession>> = st.sessions.lock().values().cloned().collect();
    Ok(list
        .iter()
        .map(|s| status_of(s, s.connector.try_lock().is_none()))
        .collect())
}

/// Run `f` on the session's connector, recording failures in its health.
pub(crate) fn with_conn<T>(
    id: &str,
    f: impl FnOnce(&mut dyn hds_connectors::Connector, &ConnectionConfig) -> Result<T, ConnectorError>,
) -> Result<T> {
    let st = state::get()?;
    let s = session(st, id)?;
    let mut guard = s.connector.lock();
    let conn = guard
        .as_mut()
        .ok_or_else(|| anyhow!("this connection was closed"))?;
    match f(conn.as_mut(), &s.config) {
        Ok(v) => Ok(v),
        Err(e) => {
            if matches!(
                e,
                ConnectorError::Disconnected(_) | ConnectorError::Connect(_)
            ) {
                let mut h = s.health.lock();
                h.healthy = false;
                h.last_error = Some(e.to_string());
                h.last_checked_at = Some(now());
            }
            Err(e.into())
        }
    }
}

// ---- navigator ----------------------------------------------------------------------------

pub fn list_databases(id: String) -> Result<Vec<String>> {
    with_conn(&id, |c, _| c.list_databases())
}

pub fn list_schemas(id: String, database: String) -> Result<Vec<String>> {
    with_conn(&id, |c, _| c.list_schemas(&database))
}

pub fn list_db_objects(
    id: String,
    database: String,
    schema: Option<String>,
) -> Result<Vec<DbObjectInfoDto>> {
    let objects = with_conn(&id, |c, _| c.list_objects(&database, schema.as_deref()))?;
    Ok(objects
        .into_iter()
        .map(|o| DbObjectInfoDto {
            is_relation: o.kind.is_relation(),
            kind: kind_token(o.kind).into(),
            name: o.name,
            detail: o.detail,
        })
        .collect())
}

fn path(database: String, schema: Option<String>, name: String) -> ObjectPath {
    ObjectPath {
        database,
        schema,
        name,
    }
}

pub fn describe_db_object(
    id: String,
    database: String,
    schema: Option<String>,
    name: String,
) -> Result<TableDetailsDto> {
    let d = with_conn(&id, |c, _| c.describe(&path(database, schema, name)))?;
    Ok(TableDetailsDto {
        columns: d
            .columns
            .into_iter()
            .map(|c| ColumnInfoDto {
                name: c.name,
                data_type: c.data_type,
                nullable: c.nullable,
                default_value: c.default_value,
                primary_key: c.primary_key,
            })
            .collect(),
        indexes: d
            .indexes
            .into_iter()
            .map(|i| IndexInfoDto {
                name: i.name,
                columns: i.columns,
                unique: i.unique,
                primary: i.primary,
                definition: i.definition,
            })
            .collect(),
        constraints: d
            .constraints
            .into_iter()
            .map(|c| ConstraintInfoDto {
                name: c.name,
                kind: match c.kind {
                    ConstraintKind::PrimaryKey => "primary_key",
                    ConstraintKind::ForeignKey => "foreign_key",
                    ConstraintKind::Unique => "unique",
                    ConstraintKind::Check => "check",
                }
                .into(),
                columns: c.columns,
                referenced_table: c.referenced_table,
                referenced_columns: c.referenced_columns,
                definition: c.definition,
            })
            .collect(),
        ddl: d.ddl,
    })
}

pub fn preview_db_object(
    id: String,
    database: String,
    schema: Option<String>,
    name: String,
    limit: u32,
) -> Result<RowSetDto> {
    let rows = with_conn(&id, |c, _| {
        c.preview(
            &path(database, schema, name),
            limit.clamp(1, 10_000) as usize,
        )
    })?;
    Ok(rowset(rows))
}

/// Run SQL on a session, honouring its read-only flag and query timeout.
/// Recorded in the open project's history under the connection id.
pub fn execute_on_connection(
    id: String,
    database: Option<String>,
    sql: String,
    max_rows: u32,
) -> Result<QueryResultDto> {
    let kinds = crate::audit_log::changing_kinds(&sql);
    if kinds.is_empty() {
        return execute_on_connection_unaudited(id, database, sql, max_rows);
    }
    let target = crate::audit_log::connection_name(&id);
    crate::audit_log::record(
        "sql",
        "ran data-changing statements",
        &target,
        kinds,
        execute_on_connection_unaudited(id, database, sql, max_rows),
    )
}

fn execute_on_connection_unaudited(
    id: String,
    database: Option<String>,
    sql: String,
    max_rows: u32,
) -> Result<QueryResultDto> {
    let started_at = chrono::Utc::now().to_rfc3339();
    let t0 = Instant::now();
    let out = with_conn(&id, |c, cfg| {
        hds_connectors::execute_with_timeout(
            c,
            database.as_deref(),
            &sql,
            max_rows.clamp(1, 100_000) as usize,
            cfg.query_timeout_secs,
        )
    });
    let ms = t0.elapsed().as_millis() as i64;
    match out {
        Ok(out) => {
            let count = if out.result.columns.is_empty() {
                out.rows_affected.map(|n| n as i64)
            } else {
                Some(out.result.rows.len() as i64)
            };
            record_history_if_open(&sql, &id, &started_at, ms, count, "ok", None);
            Ok(QueryResultDto {
                result: rowset(out.result),
                truncated: out.truncated,
                statements_executed: out.statements_executed,
                rows_affected: out.rows_affected.map(|n| n as i64),
                elapsed_ms: out.elapsed_ms as i64,
            })
        }
        Err(e) => {
            let cancelled = matches!(
                e.downcast_ref::<ConnectorError>(),
                Some(ConnectorError::Cancelled)
            );
            let msg = e.to_string();
            if cancelled {
                record_history_if_open(&sql, &id, &started_at, ms, None, "cancelled", None);
            } else {
                record_history_if_open(&sql, &id, &started_at, ms, None, "error", Some(&msg));
            }
            Err(e)
        }
    }
}

/// Write the full result of one query on a session to a CSV or JSON Lines
/// file. Rows stream from the server to the file (no row limit, nothing
/// held in memory). Only a single query that reads is accepted. Nothing is
/// written when `dest` exists and `overwrite` is false, and a failed or
/// cancelled export (`cancel_connection_work`) leaves any existing file as
/// it was. With `neutralise_formulas`, CSV text cells that start like a
/// spreadsheet formula get a leading `'` (numbers are kept as they are).
pub fn export_from_connection(
    id: String,
    database: Option<String>,
    sql: String,
    dest: String,
    format: ExportFormatDto,
    overwrite: bool,
    neutralise_formulas: bool,
) -> Result<ExportResultDto> {
    let dest = PathBuf::from(dest);
    let out = with_conn(&id, |c, _| {
        hds_connectors::export_query_with(
            c,
            database.as_deref(),
            &sql,
            &dest,
            export_format(format),
            overwrite,
            crate::api::explorer::export_options(neutralise_formulas),
        )
    })?;
    Ok(export_result(out))
}

/// The statement that shows the plan of `statement` on `driver` (a driver
/// token; the DuckDB console uses `duckdb`) without running it, or `None`
/// when that kind of statement has no plan there.
#[frb(sync)]
pub fn explain_sql(driver: String, statement: String) -> Option<String> {
    Driver::from_token(&driver)?.explain_sql(&statement)
}

/// The kinds (`DROP`, `DELETE`, …) of the statements in `sql` that drop,
/// empty or change data or structure, read with the lexical rules of every
/// engine, so none hides behind a comment or a quote that one reading sees
/// and another does not. SQL Studio confirms them before they run on a
/// writable connection.
pub fn destructive_statement_kinds(sql: String) -> Vec<String> {
    hds_connectors::destructive_kinds(&sql)
}

/// Cancel whatever the session is running.
pub fn cancel_connection_work(id: String) -> Result<()> {
    let st = state::get()?;
    let s = session(st, &id)?;
    let cancel = s.cancel.lock().clone();
    cancel.cancel()?;
    Ok(())
}

// ---- import / export -----------------------------------------------------------------------

/// Write profiles to `dest`. Passwords are included only when
/// `passphrase` is given, sealed with it.
pub fn export_connections_file(
    dest: String,
    ids: Vec<String>,
    passphrase: Option<String>,
    overwrite: bool,
) -> Result<ConnectionsExportResultDto> {
    let target = crate::audit_log::file_name(&dest);
    let detail = if passphrase.is_some() {
        "passwords included, encrypted"
    } else {
        "without passwords"
    };
    crate::audit_log::record(
        "connections",
        "exported connections",
        &target,
        detail,
        export_connections_file_unaudited(dest, ids, passphrase, overwrite),
    )
}

fn export_connections_file_unaudited(
    dest: String,
    ids: Vec<String>,
    passphrase: Option<String>,
    overwrite: bool,
) -> Result<ConnectionsExportResultDto> {
    let st = state::get()?;
    let dest_path = Path::new(&dest);
    let count_selected = |all: usize| if ids.is_empty() { all } else { ids.len() } as u32;
    if dest_path.exists() && !overwrite {
        return Ok(ConnectionsExportResultDto {
            path: dest,
            written: false,
            already_exists: true,
            connections: 0,
            includes_passwords: false,
        });
    }
    let passphrase = passphrase.filter(|p| !p.is_empty());
    let store = st.store.lock();
    let all = store.list_connections()?;
    if passphrase.is_some() {
        // Refuse rather than silently export without a password the user expects.
        for c in all.iter().filter(|c| ids.is_empty() || ids.contains(&c.id)) {
            if let Err(e) = saved_password(st, c) {
                bail!("the saved password of `{}` cannot be read: {e}", c.name);
            }
        }
    }
    let lookup = |c: &StoredConnection| saved_password(st, c).ok().flatten();
    let json = profiles::export_connections(
        &store,
        &ids,
        passphrase
            .as_deref()
            .map(|p| (p, &lookup as &profiles::SecretLookup<'_>)),
    )?;
    drop(store);
    write_file_atomic(dest_path, json.as_bytes())?;
    Ok(ConnectionsExportResultDto {
        path: dest,
        written: true,
        already_exists: false,
        connections: count_selected(all.len()),
        includes_passwords: passphrase.is_some(),
    })
}

/// Write through a new temporary file beside `dest` (created exclusively and,
/// on Unix, readable by the owner only: an export names servers and users,
/// and may carry encrypted passwords), then move it into place.
fn write_file_atomic(dest: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = match dest.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("writing in {}", dir.display()))?;
    tmp.write_all(bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .with_context(|| format!("writing {}", dest.display()))?;
    tmp.persist(dest)
        .map_err(|e| anyhow!("writing {}: {}", dest.display(), e.error))?;
    Ok(())
}

fn read_bundle(path: &str) -> Result<profiles::ConnectionBundle> {
    let meta = std::fs::metadata(path).with_context(|| format!("reading {path}"))?;
    if meta.len() > 32 * 1024 * 1024 {
        bail!("this file is too large to be a connection export");
    }
    let raw = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    Ok(profiles::parse_bundle(&raw)?)
}

pub fn inspect_connections_file(path: String) -> Result<ConnectionsFileSummaryDto> {
    let s = profiles::summarize(&read_bundle(&path)?);
    Ok(ConnectionsFileSummaryDto {
        connections: s.connections as u32,
        folders: s.folders as u32,
        has_passwords: s.has_secrets,
        passwords_bound: s.secrets_bound,
        entries: s
            .entries
            .into_iter()
            .map(|e| ConnectionsFileEntryDto {
                name: e.name,
                driver: e.driver.token().into(),
                host: e.host,
                port: e.port,
                file_path: e.file_path,
                tls_mode: tls_mode_dto(e.tls_mode),
                read_only: e.read_only,
            })
            .collect(),
    })
}

/// Import profiles as new entries. With `passphrase`, included passwords are
/// decrypted and saved in `password_store`. A password is imported only with
/// the connection settings it was exported with; the passwords of an older
/// file (format version 1), which carries no such tie, only with
/// `accept_unbound_passwords` (the user confirmed them).
pub fn import_connections_file(
    path: String,
    passphrase: Option<String>,
    password_store: String,
    accept_unbound_passwords: bool,
) -> Result<ImportReportDto> {
    let target = crate::audit_log::file_name(&path);
    crate::audit_log::record(
        "connections",
        "imported connections",
        &target,
        "",
        import_connections_file_unaudited(
            path,
            passphrase,
            password_store,
            accept_unbound_passwords,
        ),
    )
}

fn import_connections_file_unaudited(
    path: String,
    passphrase: Option<String>,
    password_store: String,
    accept_unbound_passwords: bool,
) -> Result<ImportReportDto> {
    let st = state::get()?;
    let bundle = read_bundle(&path)?;
    let passphrase = passphrase.filter(|p| !p.is_empty());
    if bundle.secrets.is_some() && passphrase.is_some() {
        // Fail before importing anything if passwords cannot be stored.
        store_for(st, &password_store)?;
    }
    let mut stored: Vec<StoredConnection> = Vec::new();
    let store = st.store.lock();
    let report = profiles::import_connections(
        &store,
        &bundle,
        passphrase.as_deref(),
        accept_unbound_passwords,
        &mut |p, secret| {
            put_password(st, p, &secret, &password_store)
                .map_err(|e| ConnectorError::Config(e.to_string()))?;
            stored.push(p.clone());
            Ok(())
        },
    );
    drop(store);
    match report {
        Ok(r) => Ok(ImportReportDto {
            connections: r.connections as u32,
            folders: r.folders as u32,
            passwords: r.secrets as u32,
        }),
        Err(e) => {
            for p in &stored {
                forget_password(st, p);
            }
            Err(e.into())
        }
    }
}
