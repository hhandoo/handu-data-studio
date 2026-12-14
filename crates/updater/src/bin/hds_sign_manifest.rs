//! Release tool: sign a `SHA256SUMS` manifest or print the public key.
//!
//! The signing seed (32 bytes, base64) is read from the
//! `HDS_UPDATE_SIGNING_KEY` environment variable, which in CI comes from a
//! GitHub Actions secret. It is never written to disk or printed.
//!
//! ```text
//! hds-sign-manifest sign SHA256SUMS > SHA256SUMS.sig
//! hds-sign-manifest public-key
//! hds-sign-manifest verify SHA256SUMS SHA256SUMS.sig <public-key-b64>
//! ```
//!
//! Generate a new seed with: `openssl rand -base64 32`.

use hds_updater::config::decode_key;
use hds_updater::manifest::{public_key_for_seed, sign_manifest, verify_and_parse};
use std::process::ExitCode;

fn seed() -> Result<[u8; 32], String> {
    let raw = std::env::var("HDS_UPDATE_SIGNING_KEY")
        .map_err(|_| "HDS_UPDATE_SIGNING_KEY is not set".to_string())?;
    decode_key(&raw).ok_or_else(|| "HDS_UPDATE_SIGNING_KEY must be 32 bytes, base64".to_string())
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, file] if cmd == "sign" => {
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            hds_updater::manifest::ChecksumManifest::parse(
                std::str::from_utf8(&bytes).map_err(|_| "manifest is not UTF-8")?,
            )
            .map_err(|e| e.to_string())?;
            println!("{}", sign_manifest(&bytes, &seed()?));
            Ok(())
        }
        [cmd] if cmd == "public-key" => {
            println!("{}", public_key_for_seed(&seed()?));
            Ok(())
        }
        [cmd, manifest, sig, key] if cmd == "verify" => {
            let m = std::fs::read(manifest).map_err(|e| format!("{manifest}: {e}"))?;
            let s = std::fs::read(sig).map_err(|e| format!("{sig}: {e}"))?;
            let k = decode_key(key).ok_or("public key must be 32 bytes, base64")?;
            let parsed = verify_and_parse(&m, &s, &k).map_err(|e| e.to_string())?;
            println!("OK: {} entries", parsed.files().count());
            Ok(())
        }
        _ => Err("usage: hds-sign-manifest sign <SHA256SUMS> | public-key | verify <SHA256SUMS> <sig> <pubkey>".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
