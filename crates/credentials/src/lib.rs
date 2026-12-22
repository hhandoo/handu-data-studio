//! Credential storage.
//!
//! Secrets (database passwords, SSH key passphrases, tokens) are stored in
//! the operating system's credential vault:
//!
//! * Windows: Credential Manager
//! * macOS / iOS: Keychain
//! * Linux: Secret Service (GNOME Keyring, KWallet)
//!
//! When no OS vault is usable, the documented fallback is an
//! [`EncryptedFileVault`]: a file encrypted with a master passphrase
//! (Argon2id + XChaCha20-Poly1305, see [`sealed`]). A third option is
//! [`SessionVault`], which keeps a secret only until the application exits.
//!
//! Projects and connection profiles hold only a [`CredentialRef`], an opaque
//! key that is meaningless without the vault of the machine that created it.
//! Exporting a project therefore never exports a secret.
//!
//! The [`Secret`] type never reveals its value through `Debug`/`Display`, so a
//! stray `tracing::info!(?secret)` cannot leak it.

pub mod file_vault;
pub mod sealed;

pub use file_vault::EncryptedFileVault;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

/// The vault service name entries are written under: the application id.
pub const SERVICE: &str = "com.handu.handuforge";

/// The service name used before the product was renamed handuFORGE
/// (ADR-0055). Entries found only there are copied forward when first read,
/// so connections keep their passwords across the upgrade (ADR-0057).
pub const LEGACY_SERVICE: &str = "com.handu.datastudio";

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("no credential is stored for this connection")]
    NotFound,
    #[error(
        "the operating system credential vault is not available ({0}). On Linux, install and \
         unlock a Secret Service provider such as GNOME Keyring or KWallet."
    )]
    VaultUnavailable(String),
    #[error("credential vault error: {0}")]
    Vault(String),
    #[error("the passphrase is wrong, or the encrypted data was modified")]
    WrongPassphrase,
    #[error("the encrypted credential file is locked; unlock it with its passphrase first")]
    Locked,
}

pub type CredentialResult<T> = Result<T, CredentialError>;

/// Opaque reference to a stored secret. Safe to persist and export.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialRef(String);

impl CredentialRef {
    pub fn generate() -> Self {
        Self(format!("hds-{}", uuid::Uuid::new_v4()))
    }
    pub fn from_raw(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A secret value. `Debug` and `Display` are redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    /// Explicit, greppable access to the secret value.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Scrub the whole heap buffer with writes the compiler may not
        // remove. Not a guarantee against copies made elsewhere, but the
        // plain value is not left behind in freed memory.
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

/// Abstraction over a credential vault.
pub trait SecretStore: Send + Sync {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()>;
    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret>;
    fn delete(&self, key: &CredentialRef) -> CredentialResult<()>;
    /// Human-readable backend name for diagnostics.
    fn backend_name(&self) -> &'static str;
}

/// The native OS vault, under [`SERVICE`], reading entries left under
/// [`LEGACY_SERVICE`] by earlier versions.
#[derive(Debug)]
pub struct OsVault {
    inner: RenamedStore<KeyringService, KeyringService>,
}

impl Default for OsVault {
    fn default() -> Self {
        Self {
            inner: RenamedStore::new(KeyringService(SERVICE), KeyringService(LEGACY_SERVICE)),
        }
    }
}

impl OsVault {
    /// Whether a usable vault was found on this machine.
    pub fn availability() -> CredentialResult<()> {
        keyring::Entry::store_status()
            .as_ref()
            .map(|_| ())
            .map_err(|e| CredentialError::VaultUnavailable(e.to_string()))
    }
}

impl SecretStore for OsVault {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        self.inner.put(key, secret)
    }
    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        self.inner.get(key)
    }
    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        self.inner.delete(key)
    }
    fn backend_name(&self) -> &'static str {
        if cfg!(target_os = "windows") {
            "Windows Credential Manager"
        } else if cfg!(target_vendor = "apple") {
            "Keychain"
        } else {
            "Secret Service"
        }
    }
}

/// One service name in the OS vault.
#[derive(Debug)]
struct KeyringService(&'static str);

impl KeyringService {
    fn entry(&self, key: &CredentialRef) -> CredentialResult<keyring::Entry> {
        keyring::Entry::new(self.0, key.as_str()).map_err(map_keyring)
    }
}

fn map_keyring(e: keyring::Error) -> CredentialError {
    match e {
        keyring::Error::NoEntry => CredentialError::NotFound,
        keyring::Error::NoStorageAccess(inner) => {
            CredentialError::VaultUnavailable(inner.to_string())
        }
        keyring::Error::NoDefaultStore => {
            CredentialError::VaultUnavailable("no default store".into())
        }
        other => CredentialError::Vault(other.to_string()),
    }
}

impl SecretStore for KeyringService {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        self.entry(key)?
            .set_password(secret.expose())
            .map_err(map_keyring)
    }
    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        self.entry(key)?
            .get_password()
            .map(Secret::new)
            .map_err(map_keyring)
    }
    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring(e)),
        }
    }
    fn backend_name(&self) -> &'static str {
        "OS vault"
    }
}

/// A store whose name changed: writes go to `current`; a secret found only
/// in `legacy` is copied to `current` when read. The legacy entry is removed
/// once it is superseded (written again or deleted), never while it is the
/// only copy, so no secret is lost if copying fails.
#[derive(Debug)]
pub struct RenamedStore<C, L> {
    current: C,
    legacy: L,
}

impl<C: SecretStore, L: SecretStore> RenamedStore<C, L> {
    pub fn new(current: C, legacy: L) -> Self {
        Self { current, legacy }
    }
}

impl<C: SecretStore, L: SecretStore> SecretStore for RenamedStore<C, L> {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        self.current.put(key, secret)?;
        // The new value supersedes any old copy; failing to remove it leaves
        // only a stale duplicate, so it does not fail the write.
        if let Err(e) = self.legacy.delete(key) {
            tracing::warn!(error = %e, "an old vault entry could not be removed");
        }
        Ok(())
    }

    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        match self.current.get(key) {
            Err(CredentialError::NotFound) => {}
            other => return other,
        }
        let secret = self.legacy.get(key)?;
        // Copy forward; the legacy entry stays until it is superseded.
        if let Err(e) = self.current.put(key, &secret) {
            tracing::warn!(error = %e, "a vault entry could not be copied to the new service name");
        }
        Ok(secret)
    }

    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        self.current.delete(key)?;
        self.legacy.delete(key)
    }

    fn backend_name(&self) -> &'static str {
        self.current.backend_name()
    }
}

/// Process-local store used by tests and as an explicit "do not persist"
/// option (the secret lives only until the application exits).
#[derive(Debug, Default)]
pub struct SessionVault {
    items: Mutex<HashMap<CredentialRef, String>>,
}

impl SecretStore for SessionVault {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        self.items
            .lock()
            .insert(key.clone(), secret.expose().to_string());
        Ok(())
    }
    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        self.items
            .lock()
            .get(key)
            .map(|s| Secret::new(s.clone()))
            .ok_or(CredentialError::NotFound)
    }
    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        self.items.lock().remove(key);
        Ok(())
    }
    fn backend_name(&self) -> &'static str {
        "Session only (not persisted)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_is_redacted() {
        let s = Secret::new("p@ss");
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
        assert_eq!(s.expose(), "p@ss");
    }

    #[test]
    fn session_vault_round_trip() {
        let v = SessionVault::default();
        let k = CredentialRef::generate();
        assert!(matches!(v.get(&k), Err(CredentialError::NotFound)));
        v.put(&k, &Secret::new("x")).expect("put");
        assert_eq!(v.get(&k).expect("get").expose(), "x");
        v.delete(&k).expect("delete");
        assert!(v.get(&k).is_err());
    }

    #[test]
    fn credential_refs_are_unique_and_opaque() {
        let a = CredentialRef::generate();
        let b = CredentialRef::generate();
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("hds-"));
    }

    /// A store that fails every call, for checking that no secret is lost.
    struct Failing;
    impl SecretStore for Failing {
        fn put(&self, _: &CredentialRef, _: &Secret) -> CredentialResult<()> {
            Err(CredentialError::Vault("unavailable".into()))
        }
        fn get(&self, _: &CredentialRef) -> CredentialResult<Secret> {
            Err(CredentialError::NotFound)
        }
        fn delete(&self, _: &CredentialRef) -> CredentialResult<()> {
            Err(CredentialError::Vault("unavailable".into()))
        }
        fn backend_name(&self) -> &'static str {
            "failing"
        }
    }

    #[test]
    fn renamed_store_reads_an_old_entry_and_copies_it_forward() {
        let store = RenamedStore::new(SessionVault::default(), SessionVault::default());
        let key = CredentialRef::generate();
        store
            .legacy
            .put(&key, &Secret::new("old-password"))
            .expect("test step");

        assert_eq!(store.get(&key).expect("test step").expose(), "old-password");
        assert_eq!(
            store.current.get(&key).expect("test step").expose(),
            "old-password"
        );
        // The old copy stays until it is superseded.
        assert!(store.legacy.get(&key).is_ok());

        store
            .put(&key, &Secret::new("new-password"))
            .expect("test step");
        assert_eq!(store.get(&key).expect("test step").expose(), "new-password");
        assert!(matches!(
            store.legacy.get(&key),
            Err(CredentialError::NotFound)
        ));
    }

    #[test]
    fn renamed_store_prefers_the_new_entry_and_deletes_both() {
        let store = RenamedStore::new(SessionVault::default(), SessionVault::default());
        let key = CredentialRef::generate();
        store
            .legacy
            .put(&key, &Secret::new("stale"))
            .expect("test step");
        store
            .current
            .put(&key, &Secret::new("current"))
            .expect("test step");
        assert_eq!(store.get(&key).expect("test step").expose(), "current");

        store.delete(&key).expect("test step");
        assert!(matches!(store.get(&key), Err(CredentialError::NotFound)));
        assert!(matches!(
            store.legacy.get(&key),
            Err(CredentialError::NotFound)
        ));
    }

    #[test]
    fn renamed_store_keeps_the_old_entry_when_copying_fails() {
        let store = RenamedStore::new(Failing, SessionVault::default());
        let key = CredentialRef::generate();
        store
            .legacy
            .put(&key, &Secret::new("only-copy"))
            .expect("test step");
        assert_eq!(store.get(&key).expect("test step").expose(), "only-copy");
        assert_eq!(
            store.legacy.get(&key).expect("test step").expose(),
            "only-copy"
        );
        // A failed write must not remove the only copy either.
        assert!(store.put(&key, &Secret::new("x")).is_err());
        assert_eq!(
            store.legacy.get(&key).expect("test step").expose(),
            "only-copy"
        );
    }

    #[test]
    fn service_names_are_the_application_ids() {
        assert_eq!(SERVICE, "com.handu.handuforge");
        assert_eq!(LEGACY_SERVICE, "com.handu.datastudio");
    }
}
