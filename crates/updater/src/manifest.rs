//! Signed checksum manifest.
//!
//! `SHA256SUMS` uses the coreutils format (`<64 hex>  <file name>` per line,
//! optionally `*<file name>` for binary mode). `SHA256SUMS.sig` contains the
//! base64-encoded 64-byte Ed25519 signature over the exact bytes of
//! `SHA256SUMS`.

use crate::error::{UpdaterError, UpdaterResult};
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use std::collections::BTreeMap;

pub const MANIFEST_NAME: &str = "SHA256SUMS";
pub const SIGNATURE_NAME: &str = "SHA256SUMS.sig";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumManifest {
    entries: BTreeMap<String, String>,
}

impl ChecksumManifest {
    /// Parse without verifying. Prefer [`verify_and_parse`].
    pub fn parse(text: &str) -> UpdaterResult<Self> {
        let mut entries = BTreeMap::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            let (hash, name) = line
                .split_once("  ")
                .or_else(|| line.split_once(" *"))
                .ok_or_else(|| UpdaterError::MalformedManifest(format!("line {}", i + 1)))?;
            let name = name.trim_start_matches('*').trim();
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(UpdaterError::MalformedManifest(format!(
                    "line {}: invalid SHA-256",
                    i + 1
                )));
            }
            if name.is_empty() || name.contains('/') || name.contains('\\') {
                return Err(UpdaterError::MalformedManifest(format!(
                    "line {}: invalid file name",
                    i + 1
                )));
            }
            if entries
                .insert(name.to_string(), hash.to_ascii_lowercase())
                .is_some()
            {
                return Err(UpdaterError::MalformedManifest(format!(
                    "duplicate entry for {name}"
                )));
            }
        }
        if entries.is_empty() {
            return Err(UpdaterError::MalformedManifest("no entries".into()));
        }
        Ok(Self { entries })
    }

    pub fn sha256_of(&self, file: &str) -> Option<&str> {
        self.entries.get(file).map(String::as_str)
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}

/// Verify the Ed25519 signature over `manifest_bytes`, then parse it.
pub fn verify_and_parse(
    manifest_bytes: &[u8],
    signature_b64: &[u8],
    verifying_key: &[u8; 32],
) -> UpdaterResult<ChecksumManifest> {
    let key = VerifyingKey::from_bytes(verifying_key).map_err(|_| UpdaterError::BadSignature)?;
    let sig_text = std::str::from_utf8(signature_b64).map_err(|_| UpdaterError::BadSignature)?;
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(sig_text.trim())
        .map_err(|_| UpdaterError::BadSignature)?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| UpdaterError::BadSignature)?;
    let sig = Signature::from_bytes(&sig_arr);
    key.verify_strict(manifest_bytes, &sig)
        .map_err(|_| UpdaterError::BadSignature)?;
    let text = std::str::from_utf8(manifest_bytes)
        .map_err(|_| UpdaterError::MalformedManifest("not UTF-8".into()))?;
    ChecksumManifest::parse(text)
}

/// Produce the base64 signature for a manifest (used by the release tool).
pub fn sign_manifest(manifest_bytes: &[u8], signing_seed: &[u8; 32]) -> String {
    use ed25519_dalek::{Signer, SigningKey};
    let key = SigningKey::from_bytes(signing_seed);
    base64::engine::general_purpose::STANDARD.encode(key.sign(manifest_bytes).to_bytes())
}

/// Public key matching a signing seed, base64-encoded.
pub fn public_key_for_seed(signing_seed: &[u8; 32]) -> String {
    let key = ed25519_dalek::SigningKey::from_bytes(signing_seed);
    base64::engine::general_purpose::STANDARD.encode(key.verifying_key().to_bytes())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SEED: [u8; 32] = [42u8; 32];

    pub fn public_key() -> [u8; 32] {
        crate::config::decode_key(&public_key_for_seed(&SEED)).expect("key")
    }

    const MANIFEST: &str = "\
0000000000000000000000000000000000000000000000000000000000000000  handu-data-studio-1.1.0-linux-x64.AppImage
ABCDEFabcdef0000000000000000000000000000000000000000000000000000 *handu-data-studio-1.1.0-linux-x64.deb
";

    #[test]
    fn valid_signature_is_accepted() {
        let sig = sign_manifest(MANIFEST.as_bytes(), &SEED);
        let m =
            verify_and_parse(MANIFEST.as_bytes(), sig.as_bytes(), &public_key()).expect("verify");
        assert_eq!(m.files().count(), 2);
        assert!(
            m.sha256_of("handu-data-studio-1.1.0-linux-x64.deb")
                .expect("deb")
                .starts_with("abcdef")
        );
    }

    #[test]
    fn tampered_manifest_is_rejected() {
        let sig = sign_manifest(MANIFEST.as_bytes(), &SEED);
        let tampered = MANIFEST.replace(
            "0000000000000000000000000000000000000000000000000000000000000000",
            "1111111111111111111111111111111111111111111111111111111111111111",
        );
        assert!(matches!(
            verify_and_parse(tampered.as_bytes(), sig.as_bytes(), &public_key()),
            Err(UpdaterError::BadSignature)
        ));
    }

    #[test]
    fn wrong_key_and_garbage_signature_are_rejected() {
        let sig = sign_manifest(MANIFEST.as_bytes(), &[1u8; 32]);
        assert!(verify_and_parse(MANIFEST.as_bytes(), sig.as_bytes(), &public_key()).is_err());
        assert!(verify_and_parse(MANIFEST.as_bytes(), b"!!!", &public_key()).is_err());
        assert!(verify_and_parse(MANIFEST.as_bytes(), b"", &public_key()).is_err());
    }

    #[test]
    fn malformed_manifests() {
        for bad in [
            "",
            "zz  file",
            "0000000000000000000000000000000000000000000000000000000000000000  ../etc/passwd",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ] {
            assert!(ChecksumManifest::parse(bad).is_err(), "{bad:?}");
        }
        let dup = "0000000000000000000000000000000000000000000000000000000000000000  a\n\
                   0000000000000000000000000000000000000000000000000000000000000000  a\n";
        assert!(ChecksumManifest::parse(dup).is_err());
    }
}
