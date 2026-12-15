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

const SERVICE: &str = "com.handu.datastudio";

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
        // Best-effort scrub: rewrite the same heap buffer (capacity is kept by
        // `clear`) with zeros before it is released. Not a guarantee against
        // copies made elsewhere, but avoids leaving the plain value behind.
        let len = self.0.len();
        self.0.clear();
        self.0.extend(std::iter::repeat_n('\0', len));
        self.0.clear();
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

/// The native OS vault.
#[derive(Debug, Default)]
pub struct OsVault;

impl OsVault {
    fn entry(key: &CredentialRef) -> CredentialResult<keyring::Entry> {
        keyring::Entry::new(SERVICE, key.as_str()).map_err(map_keyring)
    }

    /// Whether a usable vault was found on this machine.
    pub fn availability() -> CredentialResult<()> {
        keyring::Entry::store_status()
            .as_ref()
            .map(|_| ())
            .map_err(|e| CredentialError::VaultUnavailable(e.to_string()))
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

impl SecretStore for OsVault {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        Self::entry(key)?
            .set_password(secret.expose())
            .map_err(map_keyring)
    }
    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        Self::entry(key)?
            .get_password()
            .map(Secret::new)
            .map_err(map_keyring)
    }
    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring(e)),
        }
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
}
