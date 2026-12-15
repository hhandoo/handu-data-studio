//! Encrypted credential file: the documented fallback for machines without a
//! usable OS vault (for example a Linux desktop with no Secret Service).
//!
//! The file is JSON. Each secret is encrypted separately with
//! XChaCha20-Poly1305 under a key derived from a master passphrase with
//! Argon2id; the credential reference is the associated data, so entries
//! cannot be moved between references. A fixed "verifier" entry lets a wrong
//! passphrase be detected at unlock time. The passphrase itself is never
//! stored; the derived key lives only in memory until [`EncryptedFileVault::lock`]
//! or process exit.
//!
//! Writes are atomic (temporary file + rename) and, on Unix, the file is
//! created with mode 0600.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::sealed::{DerivedKey, KdfParams, decode_salt, new_salt};
use crate::{CredentialError, CredentialRef, CredentialResult, Secret, SecretStore};

const FORMAT: &str = "handu-credential-vault";
const VERSION: u32 = 1;
const VERIFIER_AAD: &[u8] = b"handu-credential-vault/verifier";
const VERIFIER_PLAIN: &[u8] = b"ok";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    nonce: String,
    ciphertext: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultFile {
    format: String,
    version: u32,
    kdf: KdfParams,
    salt: String,
    verifier: Entry,
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug)]
struct State {
    file: VaultFile,
    key: Option<DerivedKey>,
}

/// Passphrase-protected credential file.
#[derive(Debug)]
pub struct EncryptedFileVault {
    path: PathBuf,
    state: Mutex<State>,
}

impl EncryptedFileVault {
    /// Whether a vault file exists at `path`.
    pub fn exists(path: &Path) -> bool {
        path.is_file()
    }

    /// Create a new, unlocked vault. Refuses to overwrite an existing file.
    pub fn create(path: &Path, passphrase: &str) -> CredentialResult<Self> {
        Self::create_with(path, passphrase, KdfParams::default())
    }

    pub fn create_with(path: &Path, passphrase: &str, kdf: KdfParams) -> CredentialResult<Self> {
        if path.exists() {
            return Err(CredentialError::Vault(format!(
                "a credential file already exists at {}",
                path.display()
            )));
        }
        check_passphrase(passphrase)?;
        let salt = new_salt()?;
        let key = DerivedKey::derive(passphrase, &decode_salt(&salt)?, kdf)?;
        let (nonce, ciphertext) = key.encrypt(VERIFIER_PLAIN, VERIFIER_AAD)?;
        let file = VaultFile {
            format: FORMAT.into(),
            version: VERSION,
            kdf,
            salt,
            verifier: Entry { nonce, ciphertext },
            entries: BTreeMap::new(),
        };
        write_atomic(path, &file)?;
        Ok(Self {
            path: path.to_path_buf(),
            state: Mutex::new(State {
                file,
                key: Some(key),
            }),
        })
    }

    /// Open an existing vault in the locked state.
    pub fn open(path: &Path) -> CredentialResult<Self> {
        let raw = std::fs::read(path)
            .map_err(|e| CredentialError::Vault(format!("cannot read {}: {e}", path.display())))?;
        let file: VaultFile = serde_json::from_slice(&raw)
            .map_err(|e| CredentialError::Vault(format!("credential file is damaged: {e}")))?;
        if file.format != FORMAT {
            return Err(CredentialError::Vault("not a credential file".into()));
        }
        if file.version > VERSION {
            return Err(CredentialError::Vault(format!(
                "credential file version {} is newer than this application supports",
                file.version
            )));
        }
        Ok(Self {
            path: path.to_path_buf(),
            state: Mutex::new(State { file, key: None }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_unlocked(&self) -> bool {
        self.state.lock().key.is_some()
    }

    /// Derive the key and check it against the verifier.
    pub fn unlock(&self, passphrase: &str) -> CredentialResult<()> {
        let mut st = self.state.lock();
        let key = DerivedKey::derive(passphrase, &decode_salt(&st.file.salt)?, st.file.kdf)?;
        key.decrypt(
            &st.file.verifier.nonce,
            &st.file.verifier.ciphertext,
            VERIFIER_AAD,
        )?;
        st.key = Some(key);
        Ok(())
    }

    /// Forget the derived key.
    pub fn lock(&self) {
        self.state.lock().key = None;
    }

    /// Number of stored secrets (readable while locked).
    pub fn len(&self) -> usize {
        self.state.lock().file.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Re-encrypt every entry under a new passphrase. Requires the vault to
    /// be unlocked; the file is replaced atomically.
    pub fn change_passphrase(&self, new_passphrase: &str) -> CredentialResult<()> {
        check_passphrase(new_passphrase)?;
        let mut st = self.state.lock();
        let old = st.key.as_ref().ok_or(CredentialError::Locked)?;
        let salt = new_salt()?;
        let kdf = KdfParams::default().max(st.file.kdf);
        let key = DerivedKey::derive(new_passphrase, &decode_salt(&salt)?, kdf)?;
        let mut entries = BTreeMap::new();
        for (name, e) in &st.file.entries {
            let plain =
                zeroize::Zeroizing::new(old.decrypt(&e.nonce, &e.ciphertext, name.as_bytes())?);
            let (nonce, ciphertext) = key.encrypt(&plain, name.as_bytes())?;
            entries.insert(name.clone(), Entry { nonce, ciphertext });
        }
        let (nonce, ciphertext) = key.encrypt(VERIFIER_PLAIN, VERIFIER_AAD)?;
        let file = VaultFile {
            format: FORMAT.into(),
            version: VERSION,
            kdf,
            salt,
            verifier: Entry { nonce, ciphertext },
            entries,
        };
        write_atomic(&self.path, &file)?;
        st.file = file;
        st.key = Some(key);
        Ok(())
    }
}

trait MaxKdf {
    fn max(self, other: Self) -> Self;
}

impl MaxKdf for KdfParams {
    /// Never lower the cost an existing file already used.
    fn max(self, other: Self) -> Self {
        KdfParams {
            m_cost_kib: self.m_cost_kib.max(other.m_cost_kib),
            t_cost: self.t_cost.max(other.t_cost),
            p_cost: self.p_cost.max(other.p_cost),
        }
    }
}

fn check_passphrase(p: &str) -> CredentialResult<()> {
    if p.chars().count() < 8 {
        return Err(CredentialError::Vault(
            "the master passphrase must be at least 8 characters long".into(),
        ));
    }
    Ok(())
}

fn write_atomic(path: &Path, file: &VaultFile) -> CredentialResult<()> {
    let io =
        |e: std::io::Error| CredentialError::Vault(format!("cannot write {}: {e}", path.display()));
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io)?;
    let json = serde_json::to_vec_pretty(file)
        .map_err(|e| CredentialError::Vault(format!("cannot encode credential file: {e}")))?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(io)?;
        f.write_all(&json).map_err(io)?;
        f.sync_all().map_err(io)?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

impl SecretStore for EncryptedFileVault {
    fn put(&self, key: &CredentialRef, secret: &Secret) -> CredentialResult<()> {
        let mut st = self.state.lock();
        let k = st.key.as_ref().ok_or(CredentialError::Locked)?;
        let (nonce, ciphertext) = k.encrypt(secret.expose().as_bytes(), key.as_str().as_bytes())?;
        let mut next = st.file.clone();
        next.entries
            .insert(key.as_str().to_string(), Entry { nonce, ciphertext });
        write_atomic(&self.path, &next)?;
        st.file = next;
        Ok(())
    }

    fn get(&self, key: &CredentialRef) -> CredentialResult<Secret> {
        let st = self.state.lock();
        let entry = st
            .file
            .entries
            .get(key.as_str())
            .ok_or(CredentialError::NotFound)?;
        let k = st.key.as_ref().ok_or(CredentialError::Locked)?;
        let plain = zeroize::Zeroizing::new(k.decrypt(
            &entry.nonce,
            &entry.ciphertext,
            key.as_str().as_bytes(),
        )?);
        let s = std::str::from_utf8(&plain)
            .map_err(|_| CredentialError::Vault("stored secret is not text".into()))?;
        Ok(Secret::new(s))
    }

    fn delete(&self, key: &CredentialRef) -> CredentialResult<()> {
        let mut st = self.state.lock();
        if !st.file.entries.contains_key(key.as_str()) {
            return Ok(());
        }
        let mut next = st.file.clone();
        next.entries.remove(key.as_str());
        write_atomic(&self.path, &next)?;
        st.file = next;
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "Encrypted credential file"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast() -> KdfParams {
        KdfParams {
            m_cost_kib: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    #[test]
    fn create_put_lock_unlock_get() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("sub/credentials.json");
        let v = EncryptedFileVault::create_with(&path, "master-pass", fast()).expect("create");
        let r = CredentialRef::generate();
        v.put(&r, &Secret::new("db-password-123")).expect("put");
        assert_eq!(v.get(&r).expect("get").expose(), "db-password-123");

        // The file never contains the secret or the passphrase.
        let raw = std::fs::read_to_string(&path).expect("read");
        assert!(!raw.contains("db-password-123"));
        assert!(!raw.contains("master-pass"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // Re-open from disk: locked until unlocked.
        let v2 = EncryptedFileVault::open(&path).expect("open");
        assert!(!v2.is_unlocked());
        assert_eq!(v2.len(), 1);
        assert!(matches!(v2.get(&r), Err(CredentialError::Locked)));
        assert!(matches!(
            v2.unlock("wrong-pass!"),
            Err(CredentialError::WrongPassphrase)
        ));
        v2.unlock("master-pass").expect("unlock");
        assert_eq!(v2.get(&r).expect("get").expose(), "db-password-123");
        v2.delete(&r).expect("delete");
        assert!(matches!(v2.get(&r), Err(CredentialError::NotFound)));
        v2.lock();
        assert!(matches!(
            v2.put(&r, &Secret::new("x")),
            Err(CredentialError::Locked)
        ));
    }

    #[test]
    fn change_passphrase_reencrypts() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("c.json");
        let v = EncryptedFileVault::create_with(&path, "first-pass", fast()).expect("create");
        let r = CredentialRef::generate();
        v.put(&r, &Secret::new("s3cret")).expect("put");
        v.change_passphrase("second-pass").expect("change");
        let v2 = EncryptedFileVault::open(&path).expect("open");
        assert!(v2.unlock("first-pass").is_err());
        v2.unlock("second-pass").expect("unlock");
        assert_eq!(v2.get(&r).expect("get").expose(), "s3cret");
    }

    #[test]
    fn refuses_overwrite_short_passphrase_and_foreign_files() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("c.json");
        assert!(EncryptedFileVault::create_with(&path, "short", fast()).is_err());
        EncryptedFileVault::create_with(&path, "long-enough", fast()).expect("create");
        assert!(EncryptedFileVault::create_with(&path, "long-enough", fast()).is_err());
        let other = dir.path().join("o.json");
        std::fs::write(&other, "{\"hello\":1}").expect("write");
        assert!(EncryptedFileVault::open(&other).is_err());
    }

    #[test]
    fn swapped_entries_do_not_decrypt() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("c.json");
        let v = EncryptedFileVault::create_with(&path, "master-pass", fast()).expect("create");
        let a = CredentialRef::generate();
        let b = CredentialRef::generate();
        v.put(&a, &Secret::new("A")).expect("put");
        v.put(&b, &Secret::new("B")).expect("put");
        let mut f: VaultFile =
            serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
        let ea = f.entries[a.as_str()].clone();
        f.entries.insert(b.as_str().to_string(), ea);
        write_atomic(&path, &f).expect("write");
        let v2 = EncryptedFileVault::open(&path).expect("open");
        v2.unlock("master-pass").expect("unlock");
        assert!(matches!(v2.get(&b), Err(CredentialError::WrongPassphrase)));
    }
}
