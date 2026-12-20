//! Passphrase-based authenticated encryption.
//!
//! Used by the encrypted file vault (the documented fallback when no OS
//! credential vault exists) and by encrypted connection exports.
//!
//! * Key derivation: Argon2id (RFC 9106), default cost m = 19 MiB, t = 2,
//!   p = 1 (the OWASP baseline). The parameters are stored next to the
//!   ciphertext, so they can be raised later without breaking old files.
//! * Cipher: XChaCha20-Poly1305 with a random 192-bit nonce per message.
//! * Associated data binds a ciphertext to its purpose (for example the
//!   credential reference it belongs to), so entries cannot be swapped.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

use crate::{CredentialError, CredentialResult};

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

/// Argon2id cost parameters, stored with every sealed payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_cost_kib: Params::DEFAULT_M_COST,
            t_cost: Params::DEFAULT_T_COST,
            p_cost: Params::DEFAULT_P_COST,
        }
    }
}

impl KdfParams {
    /// Stronger parameters for files that leave this computer (connection
    /// exports): whoever holds the file can guess passphrases offline.
    pub const EXPORT: KdfParams = KdfParams {
        m_cost_kib: 64 * 1024,
        t_cost: 3,
        p_cost: 1,
    };

    /// Refuse parameters that are too weak to be ours or too expensive: a
    /// file from someone else must not make opening it take gigabytes of
    /// memory or minutes of work (at most 256 MiB, 8 passes, 4 lanes).
    fn check(&self) -> CredentialResult<()> {
        let ok = (8 * 1024..=256 * 1024).contains(&self.m_cost_kib)
            && (1..=8).contains(&self.t_cost)
            && (1..=4).contains(&self.p_cost);
        if ok {
            Ok(())
        } else {
            Err(CredentialError::Vault(
                "unsupported key-derivation parameters".into(),
            ))
        }
    }
}

/// A 256-bit key derived from a passphrase. Scrubbed on drop.
pub struct DerivedKey([u8; 32]);

impl DerivedKey {
    pub fn derive(passphrase: &str, salt: &[u8], params: KdfParams) -> CredentialResult<Self> {
        params.check()?;
        let p = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
            .map_err(|e| CredentialError::Vault(format!("key derivation: {e}")))?;
        let mut out = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, p)
            .hash_password_into(passphrase.as_bytes(), salt, &mut out)
            .map_err(|e| CredentialError::Vault(format!("key derivation: {e}")))?;
        Ok(Self(out))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&self.0).into())
    }

    /// Encrypt `plaintext`; returns `(nonce, ciphertext)` as base64.
    pub fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> CredentialResult<(String, String)> {
        let nonce_bytes = random::<NONCE_LEN>()?;
        let nonce = XNonce::from(nonce_bytes);
        let ct = self
            .cipher()
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| CredentialError::Vault("encryption failed".into()))?;
        Ok((B64.encode(nonce_bytes), B64.encode(ct)))
    }

    /// Decrypt; a wrong key or tampered data yields [`CredentialError::WrongPassphrase`].
    pub fn decrypt(&self, nonce_b64: &str, ct_b64: &str, aad: &[u8]) -> CredentialResult<Vec<u8>> {
        let nonce_bytes: [u8; NONCE_LEN] = B64
            .decode(nonce_b64)
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| CredentialError::Vault("malformed nonce".into()))?;
        let ct = B64
            .decode(ct_b64)
            .map_err(|_| CredentialError::Vault("malformed ciphertext".into()))?;
        self.cipher()
            .decrypt(&XNonce::from(nonce_bytes), Payload { msg: &ct, aad })
            .map_err(|_| CredentialError::WrongPassphrase)
    }
}

impl Drop for DerivedKey {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

impl std::fmt::Debug for DerivedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DerivedKey(<redacted>)")
    }
}

pub(crate) fn random<const N: usize>() -> CredentialResult<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)
        .map_err(|e| CredentialError::Vault(format!("no secure random source: {e}")))?;
    Ok(b)
}

pub(crate) fn new_salt() -> CredentialResult<String> {
    Ok(B64.encode(random::<SALT_LEN>()?))
}

pub(crate) fn decode_salt(s: &str) -> CredentialResult<Vec<u8>> {
    let v = B64
        .decode(s)
        .map_err(|_| CredentialError::Vault("malformed salt".into()))?;
    if v.len() < 8 {
        return Err(CredentialError::Vault("salt too short".into()));
    }
    Ok(v)
}

/// The shortest passphrase accepted for anything new it protects.
pub const MIN_PASSPHRASE_CHARS: usize = 8;

/// Refuse a new passphrase that is too short to resist guessing.
pub fn check_new_passphrase(passphrase: &str) -> CredentialResult<()> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(CredentialError::Vault(format!(
            "the passphrase must be at least {MIN_PASSPHRASE_CHARS} characters long"
        )));
    }
    Ok(())
}

/// A self-contained passphrase-encrypted payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedBox {
    /// Always `"argon2id+xchacha20poly1305"`.
    pub scheme: String,
    pub kdf: KdfParams,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

pub const SEAL_SCHEME: &str = "argon2id+xchacha20poly1305";

/// Encrypt `plaintext` with a key derived from `passphrase`.
pub fn seal(passphrase: &str, plaintext: &[u8], aad: &[u8]) -> CredentialResult<SealedBox> {
    seal_with(passphrase, plaintext, aad, KdfParams::default())
}

pub fn seal_with(
    passphrase: &str,
    plaintext: &[u8],
    aad: &[u8],
    kdf: KdfParams,
) -> CredentialResult<SealedBox> {
    if passphrase.is_empty() {
        return Err(CredentialError::Vault(
            "the passphrase must not be empty".into(),
        ));
    }
    let salt = new_salt()?;
    let key = DerivedKey::derive(passphrase, &decode_salt(&salt)?, kdf)?;
    let (nonce, ciphertext) = key.encrypt(plaintext, aad)?;
    Ok(SealedBox {
        scheme: SEAL_SCHEME.into(),
        kdf,
        salt,
        nonce,
        ciphertext,
    })
}

/// Decrypt a [`SealedBox`].
pub fn open(passphrase: &str, sealed: &SealedBox, aad: &[u8]) -> CredentialResult<Vec<u8>> {
    if sealed.scheme != SEAL_SCHEME {
        return Err(CredentialError::Vault(format!(
            "unsupported encryption scheme `{}`",
            sealed.scheme
        )));
    }
    let key = DerivedKey::derive(passphrase, &decode_salt(&sealed.salt)?, sealed.kdf)?;
    key.decrypt(&sealed.nonce, &sealed.ciphertext, aad)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn fast() -> KdfParams {
        KdfParams {
            m_cost_kib: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    #[test]
    fn round_trip_and_wrong_passphrase() {
        let b = seal_with("correct horse", b"secret", b"ctx", fast()).expect("seal");
        assert_ne!(b.ciphertext, B64.encode(b"secret"));
        assert_eq!(open("correct horse", &b, b"ctx").expect("open"), b"secret");
        assert!(matches!(
            open("wrong", &b, b"ctx"),
            Err(CredentialError::WrongPassphrase)
        ));
        // Associated data is authenticated.
        assert!(matches!(
            open("correct horse", &b, b"other"),
            Err(CredentialError::WrongPassphrase)
        ));
    }

    #[test]
    fn tampering_is_detected() {
        let mut b = seal_with("pw", b"secret", b"", fast()).expect("seal");
        let mut raw = B64.decode(&b.ciphertext).expect("b64");
        raw[0] ^= 1;
        b.ciphertext = B64.encode(raw);
        assert!(matches!(
            open("pw", &b, b""),
            Err(CredentialError::WrongPassphrase)
        ));
    }

    #[test]
    fn nonces_and_salts_are_fresh() {
        let a = seal_with("pw", b"x", b"", fast()).expect("seal");
        let b = seal_with("pw", b"x", b"", fast()).expect("seal");
        assert_ne!(a.salt, b.salt);
        assert_ne!(a.nonce, b.nonce);
    }

    #[test]
    fn hostile_parameters_are_refused() {
        let mut b = seal_with("pw", b"x", b"", fast()).expect("seal");
        b.kdf.m_cost_kib = 64 * 1024 * 1024;
        assert!(matches!(
            open("pw", &b, b""),
            Err(CredentialError::Vault(_))
        ));
        assert!(seal("", b"x", b"").is_err());
        // The ceiling: 256 MiB, 8 passes, 4 lanes.
        for (m, t, p) in [(256 * 1024 + 1, 1, 1), (8 * 1024, 9, 1), (8 * 1024, 1, 5)] {
            let mut h = b.clone();
            h.kdf = KdfParams {
                m_cost_kib: m,
                t_cost: t,
                p_cost: p,
            };
            assert!(matches!(
                open("pw", &h, b""),
                Err(CredentialError::Vault(_))
            ));
        }
        KdfParams::EXPORT
            .check()
            .expect("export parameters are within the limits");
        KdfParams::default()
            .check()
            .expect("defaults are within the limits");
        assert!(check_new_passphrase("seven77").is_err());
        assert!(check_new_passphrase("eight888").is_ok());
    }
}
