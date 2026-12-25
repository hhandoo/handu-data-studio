# Security Policy

## Reporting a vulnerability

Please report vulnerabilities privately with [**Report a vulnerability**](https://github.com/hhandoo/handu-forge/security/advisories/new) (a private GitHub security advisory). Do not open a public issue for security problems.

Include the affected version, platform, reproduction steps and impact. We aim to acknowledge reports within 5 working days.

## Supported versions

Only the latest released minor version receives security fixes until 1.0. After 1.0 the two most recent minor versions are supported.

## Security model (summary)

- **No server, no accounts, no telemetry.** The application has no backend; there is nothing to log in to.
- **Network allow-list.** Application-initiated traffic is limited to user-configured database connections, user-initiated database operations, update checks against the official GitHub Releases API, and downloads of updates the user approved. Every network path goes through `hds_core::NetworkPolicy`; offline mode blocks all application-initiated traffic.
- **No runtime code download.** DuckDB extension autoloading/autoinstall is disabled; Parquet and JSON support is compiled in. Database drivers are bundled at build time.
- **Credentials** are stored in the operating system vault (macOS Keychain, Windows Credential Manager, Secret Service on Linux). Project files contain only an opaque reference. Secrets are redacted in `Debug` output and zeroed on drop; they are never logged.
- **Updates** are verified before anything is executed: the `SHA256SUMS` manifest must carry a valid Ed25519 signature from the public key embedded at build time, and the downloaded file's size and SHA-256 must match. Verification is repeated immediately before installation. Downloads are restricted to HTTPS URLs on GitHub hosts. The private signing key lives only in CI secrets and is never embedded in the application.
- **Data safety.** Migrations of application and project databases take a backup first and run in a transaction validated with `integrity_check` and `foreign_key_check` before commit.

See [docs/architecture/security.md](docs/architecture/security.md) for details.
