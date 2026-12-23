# Threat model

This is the full threat model. `security.md` describes each control in detail, and SECURITY.md says how to report a problem. This page names what is protected, from whom, at which boundaries, by which controls, and which tests check them.

**No application is fully secure.** This model records the threats the project has considered. The residual risks at the end are known gaps.

## What is protected

| Asset | Where it lives | Why it matters |
| --- | --- | --- |
| Database passwords, Git tokens, the credential file's passphrase | OS vault, or the encrypted credential file (ADR-0009, ADR-0012) | Access to the user's servers and repositories |
| The user's data | Their files, databases, warehouses (DuckDB files) and query results | Confidentiality and integrity of business data |
| Projects | Folders the user chooses, often shared through Git | Code that the app runs: SQL, recipes, notebooks, pipelines, rules |
| App state | Data folder: settings, connection profiles, run history, audit log, approval key | Integrity of what runs unattended; the audit trail |
| The update channel | GitHub Releases; the Ed25519 public key built into the app | Code execution on every installed copy |
| The release pipeline | GitHub Actions, the signing key (a CI secret) | The same |

## Who might attack

| Actor | Reach |
| --- | --- |
| A person who shares a project, recipe, notebook, data file or Git repository | Content the user opens |
| A database server, or someone between the app and it | Responses to queries; certificates |
| Someone on the network path to GitHub | Update metadata and downloads |
| Another program or user on the same computer | Files in the data folder; the background runtime's IPC socket; loopback ports |
| A compromised dependency or build tool | Build and release |
| Not in scope | An attacker who already runs code as the user, or has root. The app cannot defend against them. |

## Trust boundaries and controls

| # | Boundary | Main threats (STRIDE) | Controls | Checked by |
| --- | --- | --- | --- | --- |
| B1 | Content from other people → the engine | Tampering, elevation: hidden SQL statements, formula injection, decompression bombs, oversized images, network-share paths | Dialect-aware statement splitting and the engine's own parser as the last word; read-only allowlists; local paths only; bounded readers; size checks before decoding | `file_engine` and `connectors` unit tests (injection and splitting cases); `crates/git/tests/security.rs` |
| B2 | Projects → unattended runs | Tampering: a changed recipe or rule runs without review | Schedules pin a recipe's SHA-256; custom SQL rule approvals are an HMAC under a local key; notebook trust by code fingerprint | `runtime`, `service` and `bridge` scheduler tests |
| B3 | App → database servers | Spoofing, information disclosure: a fake server collects the password | TLS verify-full by default; the dialog warns for weaker modes; destructive SQL confirmed; read-only enforced by the server | `crates/bridge/tests/connections.rs`, connector tests against real servers in CI |
| B4 | App → GitHub (updates) | Tampering, spoofing: a malicious update | HTTPS only to GitHub hosts; signed `SHA256SUMS` (Ed25519); size cap; hash check; only newer versions; nothing installed without the user's approval | `hds-updater` unit tests |
| B5 | App → Git remotes | Information disclosure: a token sent to another host; a malicious repository configuration | Token bound to the host it was saved for; `pushurl` and `insteadOf` ignored for tokens; only `https://`; libgit2 without TLS or SSH; review before push | `crates/git/tests/security.rs`, `https.rs`, `crates/bridge/tests/git.rs` |
| B6 | App → anything else on the network | Information disclosure: telemetry or exfiltration | One network gate (`NetworkPolicy`) with offline mode; DuckDB extensions and `httpfs` disabled; Python sandbox (Landlock and seccomp) in offline mode | **Scenario G**: every connection the app and its children make is recorded with `strace` in an isolated network namespace |
| B7 | Notebook and Python code → the computer | Elevation, information disclosure | Runs as the user after a trust prompt; in offline mode it cannot open network sockets (Linux 6.7+); kernel channels are private Unix sockets (loopback TCP on Windows) with HMAC-signed messages | `crates/kernel/tests/kernel.rs`, `crates/bridge/tests/notebooks.rs` |
| B8 | Other local users → the data folder and the background runtime | Tampering, spoofing | Data folder and sensitive files owner-only; the IPC socket sits in an owner-only folder (0700), is itself owner-only (0600), and a client must present a per-start token from an owner-only file; the audit log is hash-chained | `crates/service/tests/ipc.rs`; audit log unit tests |
| B9 | Secrets → logs, exports, projects, crash output | Information disclosure | `Secret` and `Password` types redact `Debug` and zero on drop; `Redacted<T>` in logs; exports with passwords need a passphrase (Argon2id); projects hold a `CredentialRef` only | `credentials`, `connectors` and `core::logging` unit tests |
| B10 | Source → release | Tampering: a poisoned build or a leaked signing key | CI only on the pull request to `main`; actions pinned by commit SHA; the signing tool built in a separate read-only job and checked by digest before the publish job uses it (no third-party build code runs next to the release token, OIDC or the key); release only from `main` in a protected environment; provenance attestations; checksums | `.github/workflows`, checked by actionlint; release checklist |

## Security tests run for this review (2026-12-22)

- Rust dependencies against the RustSec advisory database (`cargo audit`): **no vulnerabilities**. Three "unsound" advisories for `git2` 0.20.4 concern `Remote::list`, `DiffBinaryFile::data` and `BlameHunk` signatures, none of which the code calls. Six crates are reported unmaintained with no fixed version (`chrono`, `chrono-tz`, `rustls-pemfile`, `zbus_names`, `zvariant`, `zvariant_derive`). One yanked crate (`saa` 5.6.7). See ISSUE_REGISTER.md.
- A whole-repository scan with the Claude Security plugin: see "Findings of this review" below.
- The credential copy-forward after the rename: new unit tests check that a secret is never lost when moving to the new vault name (ADR-0057).

## Residual risks

- Code in notebooks and Python activities runs with the user's permissions. Outside offline mode, or on Windows and macOS, it can do anything the user can. The trust prompt says so.
- Secrets typed into the UI pass through Dart strings, which are not zeroed.
- The OS installers are not code-signed (Windows SmartScreen and macOS Gatekeeper warn). The update itself is signed.
- Spreadsheets are read one sheet at a time into memory (HDS-091). CSV exports neutralise formula text by default; a user who turns that off gets the cell text as it is.
- Unix sockets stay reachable from a sandboxed kernel; one that leads to a proxy or container engine could reach elsewhere.
- Anyone who can write to the data folder as the user can change the app's state. The audit log detects changes made without its hash chain; it cannot prevent them.

## Findings of this review

The scan of commit `83e4746` confirmed 66 findings (3 high, 38 medium, 25 low); 22 further candidates were never verified because the account reached its usage limit. The full list is in [docs/security/scan-2026-12-22.md](../security/scan-2026-12-22.md).

- Fixed: a Git token could be sent to another host (HDS-118); modules beside a notebook ran inside trusted notebooks and schedules (HDS-116; kernels now need Python 3.11 or newer, which closes the residual on 3.9 and 3.10).
- Partly fixed: the release could pick a fork's CI run (HDS-117); building release bundles without caches is open.
- Open: symbolic links and incomplete trust in shared projects (HDS-119), Windows network paths (HDS-120), SQL checks that read SQL differently from the database (HDS-121), and smaller issues (HDS-122).

The main lesson for B4 (shared projects) is that a project folder from a collaborator must be treated as untrusted in every place that reads it, not only where code runs.
