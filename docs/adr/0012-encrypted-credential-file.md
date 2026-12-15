# ADR-0012: Encrypted credential file as the vault fallback

- **Status:** Accepted (amends ADR-0009)
- **Date:** 2026-12-15

## Context

ADR-0009 stores secrets in the OS vault. Some machines have none, for example a Linux desktop without a Secret Service provider. The requirements ask for a documented, encrypted fallback. Plaintext is never acceptable.

## Decision

- `hds_credentials::EncryptedFileVault` stores secrets in `credentials.vault.json` in the application data directory.
  - The key is derived from a user-chosen master passphrase (8 characters minimum) with **Argon2id**. The defaults are m = 19 MiB, t = 2, p = 1; the parameters are stored in the file and bounded when read.
  - Each secret is encrypted separately with **XChaCha20-Poly1305** and a random 192-bit nonce. The credential reference is the associated data, so entries cannot be swapped.
  - A verifier entry detects a wrong passphrase at unlock.
  - The passphrase is never stored. The derived key is held in memory only while the file is unlocked, and it is zeroised on drop.
  - Writes are atomic. On Unix the file has mode 0600.
- A profile records which store holds its password: `none` (asked on connect), `os` or `file`. The OS vault is recommended when available.
- Connection exports use the same primitives (`sealed::seal`). Passwords are included only when the user sets an export passphrase. Otherwise an export carries settings only, and never credential references.

## Consequences

- The fallback's security depends on the strength of the master passphrase. The UI states this, and the OS vault remains the default.
- Forgetting the passphrase makes the stored passwords unrecoverable by design. The connection profiles themselves are unaffected.
- The crates are RustCrypto `argon2` 0.6 and `chacha20poly1305` 0.11 (MIT/Apache-2.0).
