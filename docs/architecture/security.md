# Security architecture

## Threat model (summary)

| Threat | Mitigation |
| --- | --- |
| Malicious update (compromised CDN, MITM, tampered asset) | HTTPS-only to GitHub hosts; Ed25519-signed `SHA256SUMS`; size + SHA-256 check; re-verify before install; installers additionally carry OS code signatures. |
| Leaked signing key in the app | Only the public key is embedded. Private key is a CI secret, used by `hds-sign-manifest` in the release job only. |
| Credential disclosure | OS vault storage; `CredentialRef` in projects; `Secret` (credentials crate) and the connectors' `Password` redact `Debug` and zero their buffers on drop (copies made by the UI layer, in Dart strings, are not zeroed); `Redacted<T>` for logging; never written to logs or exports. |
| SQL injection via UI controls (sort/filter/search) | Column names validated against the schema and quoted; values bound as parameters or quoted with `quote_literal`; operators are enums. The SQL console intentionally runs user SQL — against local DuckDB only. |
| Network exfiltration through SQL | DuckDB extension auto-install/auto-load disabled; `httpfs` not bundled. |
| Data loss on upgrade | Backup-first transactional migrations, newer-schema refusal, data outside the install directory, AppImage `.previous` rollback. |
| Silent data collection | None exists; no network code paths other than updater and (future) DB drivers, each gated by `NetworkPolicy`. |

## Credential vault

`hds_credentials::OsVault` uses `keyring` 4 (Apple Keychain, Windows Credential Manager, Secret Service via D-Bus on Linux) with service `com.handu.datastudio`. If no vault is available (e.g. a Linux desktop without Secret Service), `availability()` reports it. The user can then either type the password on each connect (nothing is stored), or use the **encrypted credential file**: Argon2id + XChaCha20-Poly1305 under a master passphrase, as described in ADR-0012. Secrets are **never** stored as plaintext on disk. Connection exports contain passwords only when they are sealed with an export passphrase.

## Logging

Logs are local, JSON, rotated daily (14 files). Default level `info`, adjustable with `HDS_LOG`. Query text and cell values are not logged; secrets are never logged. There is no upload mechanism.
