//! Connections a run opens itself, without the app: the background runtime
//! opens a saved connection only if the user allowed it for runs without
//! the app (the preference [`PREF_UNATTENDED`], set in the app's Settings).
//!
//! - The password comes from the OS vault. A password in the encrypted
//!   credential file cannot be used: that file needs its passphrase, which
//!   only the app asks for. Such a run fails and says so.
//! - The network policy and offline mode are read from the app's settings
//!   each time a connection opens.
//! - A run opens each connection once, on first use, and closes it when
//!   the run ends.

use std::collections::HashMap;
use std::sync::Arc;

use hds_connectors::profiles::profile_config;
use hds_connectors::{CancelHandle, Connector, ConnectorError, Password};
use hds_core::NetworkPolicy;
use hds_core::network::NetworkSettings;
use hds_credentials::{CredentialError, CredentialRef, SecretStore};
use hds_metadata::AppStore;
use parking_lot::Mutex;

use crate::activities::{ConnWork, Connections};

/// Preference: ids of the connections runs may open without the app.
pub const PREF_UNATTENDED: &str = "runtime.unattended_connections";
/// Preference: the network settings (the app's own key).
pub const PREF_NETWORK: &str = "network";

/// The connections allowed for runs without the app.
pub fn allowed_connections(store: &AppStore) -> hds_metadata::MetadataResult<Vec<String>> {
    Ok(store
        .get_pref::<Vec<String>>(PREF_UNATTENDED)?
        .unwrap_or_default())
}

/// Allow or stop allowing connection `id` for runs without the app.
pub fn set_connection_allowed(
    store: &AppStore,
    id: &str,
    allowed: bool,
) -> hds_metadata::MetadataResult<()> {
    let mut ids = allowed_connections(store)?;
    ids.retain(|x| x != id);
    if allowed {
        ids.push(id.to_string());
        ids.sort();
    }
    store.set_pref(PREF_UNATTENDED, &ids)
}

struct Open {
    connector: Mutex<Box<dyn Connector>>,
    cancel: Arc<dyn CancelHandle>,
    config: hds_connectors::ConnectionConfig,
}

/// The connections of one run, opened from saved profiles.
pub struct UnattendedConnections {
    store: Arc<Mutex<AppStore>>,
    os_vault: Arc<dyn SecretStore>,
    open: Mutex<HashMap<String, Arc<Open>>>,
}

impl UnattendedConnections {
    /// `os_vault` is the OS vault (another store in tests).
    pub fn new(store: Arc<Mutex<AppStore>>, os_vault: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            os_vault,
            open: Mutex::new(HashMap::new()),
        }
    }

    fn connect(&self, id: &str) -> Result<Arc<Open>, String> {
        if let Some(o) = self.open.lock().get(id) {
            return Ok(o.clone());
        }
        let (profile, allowed, settings) = {
            let store = self.store.lock();
            let profile = store
                .get_connection(id)
                .map_err(|_| format!("connection {id} no longer exists"))?;
            let allowed = allowed_connections(&store).map_err(|e| e.to_string())?;
            let settings: NetworkSettings = store
                .get_pref(PREF_NETWORK)
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            (profile, allowed, settings)
        };
        let name = &profile.name;
        if !allowed.iter().any(|a| a == id) {
            return Err(format!(
                "connection \"{name}\" may not be opened without the app; allow it in \
                 Settings, Background runtime, or keep the app open with the connection open"
            ));
        }
        let config = profile_config(&profile).map_err(|e| format!("connection \"{name}\": {e}"))?;
        let password = match (&profile.credential_ref, profile.credential_store.as_str()) {
            (Some(r), "os") => match self.os_vault.get(&CredentialRef::from_raw(r.clone())) {
                Ok(s) => Password::new(s.expose()),
                Err(CredentialError::NotFound) => Password::none(),
                Err(e) => {
                    return Err(format!(
                        "the saved password of connection \"{name}\" could not be read from \
                         the OS vault: {e}"
                    ));
                }
            },
            (Some(_), "file") => {
                return Err(format!(
                    "the saved password of connection \"{name}\" is in the encrypted \
                     credential file, which only the app can unlock; save it in the OS vault \
                     to run without the app"
                ));
            }
            _ => Password::none(),
        };
        let policy = NetworkPolicy::new(settings);
        let mut connector =
            hds_connectors::connect(&config, &password, &policy).map_err(|e| match e {
                ConnectorError::NetworkBlocked(m) => format!("connection \"{name}\": {m}"),
                other => format!("connection \"{name}\" could not be opened: {other}"),
            })?;
        // A round trip, so a server that is down fails here, by name.
        connector
            .server_info()
            .map_err(|e| format!("connection \"{name}\" could not be opened: {e}"))?;
        tracing::info!(
            driver = config.driver.token(),
            "connection opened for a run"
        );
        let open = Arc::new(Open {
            cancel: connector.cancel_handle(),
            connector: Mutex::new(connector),
            config,
        });
        self.open.lock().insert(id.to_string(), open.clone());
        Ok(open)
    }
}

impl Connections for UnattendedConnections {
    fn with_conn(&self, id: &str, work: &mut ConnWork<'_>) -> Result<serde_json::Value, String> {
        let open = self.connect(id)?;
        let mut c = open.connector.lock();
        work(c.as_mut(), &open.config).map_err(|e| e.to_string())
    }

    fn id_named(&self, name: &str) -> Result<String, String> {
        let list = self
            .store
            .lock()
            .list_connections()
            .map_err(|e| e.to_string())?;
        let ids: Vec<String> = list
            .into_iter()
            .filter(|c| c.name == name)
            .map(|c| c.id)
            .collect();
        match ids.as_slice() {
            [id] => Ok(id.clone()),
            [] => Err(format!("there is no saved connection named \"{name}\"")),
            _ => Err(format!(
                "more than one saved connection is named \"{name}\"; give them different names"
            )),
        }
    }

    fn cancel(&self, id: &str) {
        let open = self.open.lock().get(id).cloned();
        if let Some(o) = open {
            let _ = o.cancel.cancel();
        }
    }

    fn close(&self) {
        let all: Vec<Arc<Open>> = self.open.lock().drain().map(|(_, o)| o).collect();
        for o in all {
            let _ = o.cancel.cancel();
        }
    }
}
