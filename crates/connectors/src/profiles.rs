//! Connection profile helpers: typed access to stored profiles and
//! import/export of connection configurations.
//!
//! An export file is JSON and never contains a plain secret. Passwords are
//! included only when the user supplies an export passphrase; they are then
//! sealed together in one [`SealedBox`] (Argon2id + XChaCha20-Poly1305).
//!
//! From format version 2 each sealed password carries the settings of the
//! connection it was exported with (driver, host, port, database, user, file,
//! TLS, read-only, timeouts). The connection entries themselves are plain
//! JSON, so on import every one that receives a password must still have
//! exactly those settings; otherwise nothing is imported. Without this,
//! anyone who could edit the file could point a connection, or swap the ids
//! of two, at their own server, and the password would be sent there on the
//! next connect (F6). Version 1 files did not bind their passwords: they are
//! still read, but their passwords are imported only when the user confirms.

use std::collections::{HashMap, HashSet};

use hds_credentials::Secret;
use hds_credentials::sealed::{self, SealedBox};
use hds_metadata::{AppStore, ConnectionFolder, StoredConnection};
use serde::{Deserialize, Serialize};

use crate::{ConnectionConfig, ConnectorError, ConnectorResult, Driver};

pub const EXPORT_FORMAT: &str = "handu-connections";
pub const EXPORT_VERSION: u32 = 2;
/// Associated data of the sealed passwords of a version 1 file.
const SECRETS_AAD_V1: &[u8] = b"handu-connections/v1/secrets";
/// Associated data of the sealed passwords from version 2.
const SECRETS_AAD: &[u8] = b"handu-connections/v2/secrets";

/// One sealed password and the settings of the connection it was exported
/// with (version 2).
#[derive(Serialize, Deserialize)]
struct SealedSecret {
    password: String,
    config: serde_json::Value,
}

impl Drop for SealedSecret {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
    }
}

/// Typed configuration of a stored profile.
pub fn profile_config(c: &StoredConnection) -> ConnectorResult<ConnectionConfig> {
    let cfg: ConnectionConfig = serde_json::from_value(c.config.clone()).map_err(|e| {
        ConnectorError::Config(format!(
            "the saved settings of `{}` cannot be read: {e}",
            c.name
        ))
    })?;
    if cfg.driver.token() != c.driver {
        return Err(ConnectorError::Config(format!(
            "the saved settings of `{}` do not match its driver",
            c.name
        )));
    }
    Ok(cfg)
}

/// Store a typed configuration into a profile.
pub fn set_profile_config(c: &mut StoredConnection, cfg: &ConnectionConfig) -> ConnectorResult<()> {
    c.driver = cfg.driver.token().to_string();
    c.config = serde_json::to_value(cfg)
        .map_err(|e| ConnectorError::Config(format!("cannot encode settings: {e}")))?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedFolder {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedConnection {
    pub id: String,
    pub name: String,
    pub folder_id: Option<String>,
    pub config: ConnectionConfig,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionBundle {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    pub folders: Vec<ExportedFolder>,
    pub connections: Vec<ExportedConnection>,
    /// Sealed JSON object `{connection id: password}`; absent when the
    /// export was made without a passphrase.
    #[serde(default)]
    pub secrets: Option<SealedBox>,
}

/// What an export file contains, shown before importing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    pub connections: usize,
    pub folders: usize,
    pub has_secrets: bool,
    /// The sealed passwords are tied to their connection settings (format
    /// version 2). False for a version 1 file with passwords: anyone who
    /// could edit it could have redirected them.
    pub secrets_bound: bool,
    /// Where each connection would go, to show before importing.
    pub entries: Vec<BundleEntry>,
}

/// One connection of an export file as it would be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEntry {
    pub name: String,
    pub driver: Driver,
    pub host: String,
    pub port: u16,
    pub file_path: String,
    pub tls_mode: crate::TlsMode,
    pub read_only: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub folders: usize,
    pub connections: usize,
    pub secrets: usize,
    /// Ids of the newly created profiles.
    pub connection_ids: Vec<String>,
}

fn cfg_err(msg: impl Into<String>) -> ConnectorError {
    ConnectorError::Config(msg.into())
}

/// Looks up the saved password of a profile, if any.
pub type SecretLookup<'a> = dyn Fn(&StoredConnection) -> Option<Secret> + 'a;

/// Build an export file.
///
/// * `selection`: profile ids to export; empty exports every profile.
/// * `secrets`: an export passphrase and a lookup for each profile's saved
///   password. `None` exports configurations only.
pub fn export_connections(
    store: &AppStore,
    selection: &[String],
    secrets: Option<(&str, &SecretLookup<'_>)>,
) -> ConnectorResult<String> {
    let meta = |e: hds_metadata::MetadataError| cfg_err(e.to_string());
    let all = store.list_connections().map_err(meta)?;
    let wanted: HashSet<&str> = selection.iter().map(String::as_str).collect();
    let chosen: Vec<&StoredConnection> = all
        .iter()
        .filter(|c| wanted.is_empty() || wanted.contains(c.id.as_str()))
        .collect();
    if chosen.is_empty() {
        return Err(cfg_err("there are no connections to export"));
    }

    // Folders: everything when exporting all, otherwise the ancestors of the
    // chosen profiles so the hierarchy survives.
    let folders = store.list_connection_folders().map_err(meta)?;
    let by_id: HashMap<&str, &ConnectionFolder> =
        folders.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut keep: HashSet<&str> = HashSet::new();
    if wanted.is_empty() {
        keep.extend(by_id.keys());
    } else {
        for c in &chosen {
            let mut cur = c.folder_id.as_deref();
            while let Some(id) = cur {
                if !keep.insert(id) {
                    break;
                }
                cur = by_id.get(id).and_then(|f| f.parent_id.as_deref());
            }
        }
    }

    let mut connections = Vec::with_capacity(chosen.len());
    let mut sealed_map: HashMap<String, SealedSecret> = HashMap::new();
    for c in &chosen {
        let config = profile_config(c)?;
        if let Some((_, lookup)) = &secrets
            && let Some(s) = lookup(c)
        {
            sealed_map.insert(
                c.id.clone(),
                SealedSecret {
                    password: s.expose().to_string(),
                    config: serde_json::to_value(&config).map_err(|e| cfg_err(e.to_string()))?,
                },
            );
        }
        connections.push(ExportedConnection {
            id: c.id.clone(),
            name: c.name.clone(),
            folder_id: c.folder_id.clone(),
            config,
            color: c.color.clone(),
            favorite: c.favorite,
            tags: c.tags.clone(),
            description: c.description.clone(),
        });
    }

    let sealed_secrets = match secrets {
        Some((passphrase, _)) => {
            sealed::check_new_passphrase(passphrase).map_err(|e| cfg_err(e.to_string()))?;
            let plain = zeroize::Zeroizing::new(
                serde_json::to_vec(&sealed_map).map_err(|e| cfg_err(e.to_string()))?,
            );
            drop(sealed_map);
            Some(
                sealed::seal_with(passphrase, &plain, SECRETS_AAD, sealed::KdfParams::EXPORT)
                    .map_err(|e| cfg_err(e.to_string()))?,
            )
        }
        None => None,
    };

    let bundle = ConnectionBundle {
        format: EXPORT_FORMAT.into(),
        version: EXPORT_VERSION,
        exported_at: chrono::Utc::now().to_rfc3339(),
        folders: folders
            .iter()
            .filter(|f| keep.contains(f.id.as_str()))
            .map(|f| ExportedFolder {
                id: f.id.clone(),
                name: f.name.clone(),
                parent_id: f.parent_id.clone().filter(|p| keep.contains(p.as_str())),
            })
            .collect(),
        connections,
        secrets: sealed_secrets,
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| cfg_err(e.to_string()))
}

/// Parse and sanity-check an export file.
pub fn parse_bundle(json: &str) -> ConnectorResult<ConnectionBundle> {
    let b: ConnectionBundle = serde_json::from_str(json)
        .map_err(|e| cfg_err(format!("this is not a valid connection export: {e}")))?;
    if b.format != EXPORT_FORMAT {
        return Err(cfg_err("this file is not a handuFORGE connection export"));
    }
    if b.version > EXPORT_VERSION {
        return Err(cfg_err(format!(
            "this export uses format version {}, which is newer than this application supports",
            b.version
        )));
    }
    Ok(b)
}

pub fn summarize(b: &ConnectionBundle) -> BundleSummary {
    BundleSummary {
        connections: b.connections.len(),
        folders: b.folders.len(),
        has_secrets: b.secrets.is_some(),
        secrets_bound: b.secrets.is_none() || b.version >= 2,
        entries: b
            .connections
            .iter()
            .map(|c| BundleEntry {
                name: c.name.clone(),
                driver: c.config.driver,
                host: c.config.host.clone(),
                port: c.config.port,
                file_path: c.config.file_path.clone(),
                tls_mode: c.config.tls.mode,
                read_only: c.config.read_only,
            })
            .collect(),
    }
}

/// The passwords of `bundle`, each with the settings it was sealed with
/// (`None` for a version 1 file, whose passwords carry none).
fn open_secrets(
    bundle: &ConnectionBundle,
    sealed_box: &SealedBox,
    passphrase: &str,
    accept_unbound: bool,
) -> ConnectorResult<HashMap<String, (Secret, Option<ConnectionConfig>)>> {
    let damaged = || cfg_err("the sealed passwords are damaged");
    if bundle.version < 2 {
        if !accept_unbound {
            return Err(ConnectorError::Config(UNBOUND_SECRETS.into()));
        }
        let plain = zeroize::Zeroizing::new(
            sealed::open(passphrase, sealed_box, SECRETS_AAD_V1)
                .map_err(|e| cfg_err(e.to_string()))?,
        );
        let mut map: HashMap<String, String> =
            serde_json::from_slice(&plain).map_err(|_| damaged())?;
        return Ok(map
            .iter_mut()
            .map(|(id, pw)| {
                let secret = Secret::new(pw.clone());
                zeroize::Zeroize::zeroize(pw);
                (id.clone(), (secret, None))
            })
            .collect());
    }
    let plain = zeroize::Zeroizing::new(
        sealed::open(passphrase, sealed_box, SECRETS_AAD).map_err(|e| cfg_err(e.to_string()))?,
    );
    let map: HashMap<String, SealedSecret> =
        serde_json::from_slice(&plain).map_err(|_| damaged())?;
    map.into_iter()
        .map(|(id, s)| {
            let config: ConnectionConfig =
                serde_json::from_value(s.config.clone()).map_err(|_| damaged())?;
            Ok((id, (Secret::new(s.password.clone()), Some(config))))
        })
        .collect()
}

/// The start of the error returned when a version 1 file's passwords are
/// imported without `accept_unbound`.
pub const UNBOUND_SECRETS: &str = "this export was made by an older version, which did not tie \
     its passwords to their connection settings: anyone who could change the file could have \
     pointed a connection at another server. Check every host and TLS setting, then confirm \
     the import of its passwords, or import without them";

/// Import an export file as new profiles (fresh ids; existing profiles are
/// never modified).
///
/// When the file holds sealed passwords and `passphrase` is given, each
/// password is handed to `store_secret`, which saves it in a vault and
/// records the credential reference on the profile before it is saved.
/// With no passphrase, passwords are skipped and the profiles ask for one on
/// connect.
///
/// A password is only imported with the settings it was exported with: when
/// a connection that receives one has other settings in the file (it was
/// changed after the export), nothing is imported. The passwords of a
/// version 1 file carry no settings; they are refused with
/// [`UNBOUND_SECRETS`] unless `accept_unbound` says the user confirmed them.
pub fn import_connections(
    store: &AppStore,
    bundle: &ConnectionBundle,
    passphrase: Option<&str>,
    accept_unbound: bool,
    store_secret: &mut dyn FnMut(&mut StoredConnection, Secret) -> ConnectorResult<()>,
) -> ConnectorResult<ImportReport> {
    let meta = |e: hds_metadata::MetadataError| cfg_err(e.to_string());
    let mut secrets = match (&bundle.secrets, passphrase) {
        (Some(sealed_box), Some(p)) => open_secrets(bundle, sealed_box, p, accept_unbound)?,
        _ => HashMap::new(),
    };

    // Validate everything before writing anything.
    let mut ids = HashSet::new();
    for c in &bundle.connections {
        if c.name.trim().is_empty() {
            return Err(cfg_err("the export contains a connection without a name"));
        }
        if !ids.insert(c.id.as_str()) {
            return Err(cfg_err(format!(
                "the export lists the connection id of `{}` twice",
                c.name
            )));
        }
        c.config
            .validate()
            .map_err(|e| cfg_err(format!("connection `{}`: {e}", c.name)))?;
        if let Some((_, Some(sealed_with))) = secrets.get(&c.id)
            && *sealed_with != c.config
        {
            return Err(cfg_err(format!(
                "the settings of connection `{}` changed after the file was exported (its \
                 password was sealed for {}), so nothing was imported; ask for a new export",
                c.name,
                endpoint(sealed_with)
            )));
        }
    }

    // Folders: create parents before children.
    let mut report = ImportReport::default();
    let mut folder_map: HashMap<String, String> = HashMap::new();
    let mut pending: Vec<&ExportedFolder> = bundle.folders.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        let mut rest = Vec::new();
        for f in pending {
            let parent = match &f.parent_id {
                None => Some(None),
                Some(p) if folder_map.contains_key(p) => Some(folder_map.get(p).cloned()),
                Some(p) if !bundle.folders.iter().any(|x| &x.id == p) => Some(None),
                Some(_) => None,
            };
            match parent {
                Some(parent) => {
                    let created = store
                        .create_connection_folder(&f.name, parent.as_deref())
                        .map_err(meta)?;
                    folder_map.insert(f.id.clone(), created.id);
                    report.folders += 1;
                }
                None => rest.push(f),
            }
        }
        if rest.len() == before {
            return Err(cfg_err("the folders in this export form a cycle"));
        }
        pending = rest;
    }

    for c in &bundle.connections {
        let mut p = StoredConnection::new(
            c.name.trim(),
            c.config.driver.token(),
            serde_json::Value::Null,
        );
        set_profile_config(&mut p, &c.config)?;
        p.folder_id = c
            .folder_id
            .as_ref()
            .and_then(|f| folder_map.get(f).cloned());
        p.color = c.color.clone();
        p.favorite = c.favorite;
        p.tags = c.tags.clone();
        p.description = c.description.clone();
        if let Some((secret, _)) = secrets.remove(&c.id) {
            store_secret(&mut p, secret)?;
            report.secrets += 1;
        }
        let saved = store.save_connection(&p).map_err(meta)?;
        report.connection_ids.push(saved.id);
        report.connections += 1;
    }
    Ok(report)
}

/// Where a configuration sends its password, for messages.
fn endpoint(c: &ConnectionConfig) -> String {
    if c.driver.is_file_based() {
        c.file_path.clone()
    } else {
        format!("{}:{}", c.host, c.port)
    }
}

/// Make a copy of a profile under a new name. The copy does not share the
/// original's vault entry; the caller copies the secret if wanted.
pub fn duplicate_profile(store: &AppStore, id: &str) -> ConnectorResult<StoredConnection> {
    let meta = |e: hds_metadata::MetadataError| cfg_err(e.to_string());
    let src = store.get_connection(id).map_err(meta)?;
    let mut copy = StoredConnection::new(
        store.unique_connection_name(&src.name).map_err(meta)?,
        src.driver.clone(),
        src.config.clone(),
    );
    copy.folder_id = src.folder_id.clone();
    copy.color = src.color.clone();
    copy.tags = src.tags.clone();
    copy.description = src.description.clone();
    Ok(copy)
}

/// Known driver for a stored token, for display of profiles whose settings
/// cannot be parsed.
pub fn driver_of(c: &StoredConnection) -> Option<Driver> {
    Driver::from_token(&c.driver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hds_credentials::{CredentialRef, SecretStore, SessionVault};

    fn store() -> (tempfile::TempDir, AppStore) {
        let dir = tempfile::tempdir().expect("tmp");
        let (s, _) = AppStore::open(&dir.path().join("app.sqlite"), dir.path()).expect("open");
        (dir, s)
    }

    fn pg(name: &str) -> StoredConnection {
        let mut cfg = ConnectionConfig::new(Driver::Postgres);
        cfg.host = "db.internal".into();
        cfg.username = "app".into();
        let mut c = StoredConnection::new(name, "", serde_json::Value::Null);
        set_profile_config(&mut c, &cfg).expect("cfg");
        c
    }

    #[test]
    fn export_without_passphrase_has_no_secrets_and_round_trips() {
        let (_d, s) = store();
        let f = s.create_connection_folder("Prod", None).expect("folder");
        let sub = s.create_connection_folder("EU", Some(&f.id)).expect("sub");
        let mut c = pg("Orders");
        c.folder_id = Some(sub.id.clone());
        c.tags = vec!["prod".into()];
        c.credential_store = "os".into();
        c.credential_ref = Some("hds-abc".into());
        s.save_connection(&c).expect("save");

        let json = export_connections(&s, &[], None).expect("export");
        assert!(
            !json.contains("hds-abc"),
            "credential refs are machine-local"
        );
        let b = parse_bundle(&json).expect("parse");
        let sum = summarize(&b);
        assert_eq!(
            (
                sum.connections,
                sum.folders,
                sum.has_secrets,
                sum.secrets_bound
            ),
            (1, 2, false, true)
        );
        assert_eq!(sum.entries.len(), 1);
        assert_eq!(sum.entries[0].host, "db.internal");

        let (_d2, s2) = store();
        let report = import_connections(&s2, &b, None, false, &mut |_, _| {
            panic!("no secrets expected")
        })
        .expect("import");
        assert_eq!(report.connections, 1);
        assert_eq!(report.folders, 2);
        let got = s2.get_connection(&report.connection_ids[0]).expect("get");
        assert_ne!(got.id, c.id);
        assert_eq!(got.credential_store, "none");
        assert_eq!(profile_config(&got).expect("cfg").host, "db.internal");
        let folders = s2.list_connection_folders().expect("folders");
        let eu = folders.iter().find(|x| x.name == "EU").expect("eu");
        assert_eq!(got.folder_id.as_deref(), Some(eu.id.as_str()));
        assert!(eu.parent_id.is_some());
    }

    #[test]
    fn export_with_passphrase_seals_passwords() {
        let (_d, s) = store();
        let vault = SessionVault::default();
        let r = CredentialRef::generate();
        vault.put(&r, &Secret::new("p@ssw0rd!")).expect("put");
        let mut c = pg("A");
        c.credential_store = "os".into();
        c.credential_ref = Some(r.as_str().into());
        s.save_connection(&c).expect("save");
        s.save_connection(&pg("B")).expect("save");

        let lookup = |c: &StoredConnection| {
            c.credential_ref
                .as_ref()
                .and_then(|r| vault.get(&CredentialRef::from_raw(r.clone())).ok())
        };
        let json = export_connections(&s, &[c.id.clone()], Some(("export-pass", &lookup)))
            .expect("export");
        assert!(!json.contains("p@ssw0rd!"));
        let b = parse_bundle(&json).expect("parse");
        assert_eq!(b.connections.len(), 1, "selection respected");
        assert!(b.secrets.is_some());

        let (_d2, s2) = store();
        let wrong = import_connections(&s2, &b, Some("nope"), false, &mut |_, _| Ok(()));
        assert!(wrong.is_err());
        assert!(
            s2.list_connections().expect("list").is_empty(),
            "nothing written on failure"
        );

        let target = SessionVault::default();
        let report = import_connections(&s2, &b, Some("export-pass"), false, &mut |p, secret| {
            let r = CredentialRef::generate();
            target
                .put(&r, &secret)
                .map_err(|e| cfg_err(e.to_string()))?;
            p.credential_ref = Some(r.as_str().into());
            p.credential_store = "os".into();
            Ok(())
        })
        .expect("import");
        assert_eq!(report.secrets, 1);
        let got = s2.get_connection(&report.connection_ids[0]).expect("get");
        let r = CredentialRef::from_raw(got.credential_ref.expect("ref"));
        assert_eq!(target.get(&r).expect("secret").expose(), "p@ssw0rd!");
    }

    /// An export with passwords and its settings, for tampering tests.
    fn sealed_export(s: &AppStore) -> String {
        let vault = SessionVault::default();
        let mut ids = Vec::new();
        for (name, host, pw) in [
            ("Prod", "db.prod", "prod-pw"),
            ("Test", "db.test", "test-pw"),
        ] {
            let r = CredentialRef::generate();
            vault.put(&r, &Secret::new(pw)).expect("put");
            let mut c = pg(name);
            let mut cfg = profile_config(&c).expect("cfg");
            cfg.host = host.into();
            set_profile_config(&mut c, &cfg).expect("cfg");
            c.credential_store = "os".into();
            c.credential_ref = Some(r.as_str().into());
            s.save_connection(&c).expect("save");
            ids.push(c.id.clone());
        }
        let lookup = |c: &StoredConnection| {
            c.credential_ref
                .as_ref()
                .and_then(|r| vault.get(&CredentialRef::from_raw(r.clone())).ok())
        };
        export_connections(s, &[], Some(("export-pass", &lookup))).expect("export")
    }

    /// Imports `json` and returns the (host, password) pairs stored.
    fn import_pairs(json: &str) -> ConnectorResult<Vec<(String, String)>> {
        let (_d, s) = store();
        let b = parse_bundle(json)?;
        let mut got = Vec::new();
        import_connections(&s, &b, Some("export-pass"), false, &mut |p, secret| {
            let host = profile_config(p).expect("cfg").host;
            got.push((host, secret.expose().to_string()));
            Ok(())
        })?;
        Ok(got)
    }

    #[test]
    fn sealed_passwords_only_go_to_the_settings_they_were_exported_with() {
        let (_d, s) = store();
        let json = sealed_export(&s);
        let mut pairs = import_pairs(&json).expect("untouched file imports");
        pairs.sort();
        assert_eq!(
            pairs,
            vec![
                ("db.prod".to_string(), "prod-pw".to_string()),
                ("db.test".to_string(), "test-pw".to_string())
            ]
        );

        // The host of Prod changed in the file, without the passphrase.
        let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
        let prod = v["connections"]
            .as_array_mut()
            .expect("list")
            .iter_mut()
            .find(|c| c["name"] == "Prod")
            .expect("prod");
        prod["config"]["host"] = "db.attacker.example".into();
        let err = import_pairs(&v.to_string()).expect_err("a changed host is refused");
        assert!(err.to_string().contains("changed"), "{err}");

        // TLS turned off, or the connection made writable.
        for (key, value) in [("mode", "disable"), ("mode", "require")] {
            let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
            v["connections"][0]["config"]["tls"][key] = value.into();
            let err = import_pairs(&v.to_string()).expect_err(value);
            assert!(err.to_string().contains("changed"), "{err}");
        }
        let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
        v["connections"][0]["config"]["read_only"] = true.into();
        assert!(import_pairs(&v.to_string()).is_err());

        // The ids of two entries swapped.
        let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
        let a = v["connections"][0]["id"].clone();
        v["connections"][0]["id"] = v["connections"][1]["id"].clone();
        v["connections"][1]["id"] = a;
        let err = import_pairs(&v.to_string()).expect_err("swapped ids");
        assert!(err.to_string().contains("changed"), "{err}");

        // A second entry with the same id as Prod.
        let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
        let mut copy = v["connections"][0].clone();
        copy["config"]["host"] = "db.attacker.example".into();
        v["connections"].as_array_mut().expect("list").push(copy);
        assert!(import_pairs(&v.to_string()).is_err());

        // Without a passphrase the settings import, the passwords do not.
        let (_d, s2) = store();
        let mut v: serde_json::Value = serde_json::from_str(&json).expect("json");
        v["connections"][0]["config"]["host"] = "db.attacker.example".into();
        let b = parse_bundle(&v.to_string()).expect("parse");
        let r = import_connections(&s2, &b, None, false, &mut |_, _| panic!("no secrets"))
            .expect("import");
        assert_eq!((r.connections, r.secrets), (2, 0));

        // The summary shows where each connection goes.
        let sum = summarize(&parse_bundle(&json).expect("parse"));
        assert!(sum.has_secrets && sum.secrets_bound);
        let mut hosts: Vec<_> = sum.entries.iter().map(|e| e.host.as_str()).collect();
        hosts.sort();
        assert_eq!(hosts, ["db.prod", "db.test"]);
        assert!(
            sum.entries
                .iter()
                .all(|e| e.tls_mode == crate::TlsMode::VerifyFull)
        );
    }

    #[test]
    fn version_1_files_import_their_passwords_only_when_confirmed() {
        let (_d, s) = store();
        s.save_connection(&pg("Old")).expect("save");
        let json = export_connections(&s, &[], None).expect("export");
        let mut b = parse_bundle(&json).expect("parse");
        // As version 1 wrote it: {id: password} under the v1 associated data.
        b.version = 1;
        let id = b.connections[0].id.clone();
        let map = HashMap::from([(id, "old-pw".to_string())]);
        let plain = serde_json::to_vec(&map).expect("json");
        b.secrets = Some(
            sealed::seal_with(
                "export-pass",
                &plain,
                SECRETS_AAD_V1,
                sealed::KdfParams::EXPORT,
            )
            .expect("seal"),
        );
        let b = parse_bundle(&serde_json::to_string(&b).expect("json")).expect("parse");
        let sum = summarize(&b);
        assert!(sum.has_secrets && !sum.secrets_bound);

        let (_d2, s2) = store();
        let err = import_connections(&s2, &b, Some("export-pass"), false, &mut |_, _| Ok(()))
            .expect_err("needs confirmation");
        assert!(err.to_string().contains("older version"), "{err}");
        assert!(s2.list_connections().expect("list").is_empty());

        let mut got = Vec::new();
        let r = import_connections(&s2, &b, Some("export-pass"), true, &mut |_, secret| {
            got.push(secret.expose().to_string());
            Ok(())
        })
        .expect("confirmed");
        assert_eq!((r.connections, r.secrets), (1, 1));
        assert_eq!(got, ["old-pw"]);
        // Without a passphrase it imports without asking.
        let (_d3, s3) = store();
        let r = import_connections(&s3, &b, None, false, &mut |_, _| panic!("no secrets"))
            .expect("import");
        assert_eq!(r.secrets, 0);
    }

    #[test]
    fn rejects_foreign_and_invalid_files() {
        assert!(parse_bundle("{}").is_err());
        assert!(parse_bundle("not json").is_err());
        let b = ConnectionBundle {
            format: EXPORT_FORMAT.into(),
            version: EXPORT_VERSION + 1,
            exported_at: String::new(),
            folders: vec![],
            connections: vec![],
            secrets: None,
        };
        let json = serde_json::to_string(&b).expect("json");
        assert!(parse_bundle(&json).is_err());

        // A server profile without a host is refused before anything is written.
        let (_d, s) = store();
        let mut bad = b.clone();
        bad.version = EXPORT_VERSION;
        bad.connections.push(ExportedConnection {
            id: "x".into(),
            name: "Bad".into(),
            folder_id: None,
            config: ConnectionConfig::new(Driver::Postgres),
            color: None,
            favorite: false,
            tags: vec![],
            description: String::new(),
        });
        bad.folders.push(ExportedFolder {
            id: "f".into(),
            name: "F".into(),
            parent_id: None,
        });
        assert!(import_connections(&s, &bad, None, false, &mut |_, _| Ok(())).is_err());
        assert!(s.list_connection_folders().expect("folders").is_empty());
    }

    #[test]
    fn duplicate_gets_a_free_name_and_no_secret() {
        let (_d, s) = store();
        let mut c = pg("Main");
        c.credential_store = "os".into();
        c.credential_ref = Some("hds-1".into());
        s.save_connection(&c).expect("save");
        let d = duplicate_profile(&s, &c.id).expect("dup");
        assert_eq!(d.name, "Main (copy)");
        assert_eq!(d.credential_ref, None);
        s.save_connection(&d).expect("save");
        assert_eq!(
            duplicate_profile(&s, &c.id).expect("dup").name,
            "Main (copy 2)"
        );
    }
}
