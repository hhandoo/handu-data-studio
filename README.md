# handu Data Studio

**Model. Connect. Explore.** — a local-first, offline-capable desktop workbench for data, by Handu Corporation.

handu Data Studio combines four workspaces that share one project format:

| Workspace | Purpose | Status |
| --- | --- | --- |
| **Data Explorer** | Open local data files, inspect schemas, browse millions of rows, profile columns, query files with SQL | **Working (vertical slice)** |
| Connection Manager | Manage connections to database servers, credentials in the OS vault | Planned — Phase 3 |
| SQL Studio | Full SQL IDE against connected databases | Planned — Phase 4 |
| Data Modeler | Logical/physical ER modeling, diagrams, DDL generation, reverse engineering | Planned — Phase 5 |

Only features that are built **and** tested are listed as working. See [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for the precise current state.

## Principles

- **Local-first.** No accounts, no registration, no cloud storage, no hosted APIs, no subscriptions or license activation.
- **No telemetry.** No analytics, usage tracking, automatic crash reporting or background data collection.
- **Network only when you ask.** The application initiates network traffic for exactly four purposes: database connections you configure, database operations you start, checking the official GitHub Releases page for updates, and downloading an update you approved. A genuine **offline mode** turns off everything application-initiated. Database drivers and DuckDB extensions are never downloaded at runtime.
- **Your data is safe.** Upgrades never delete user data; every metadata migration takes a backup first and rolls back on failure. Destructive actions require confirmation. Credentials never touch disk as plaintext.

## What works today

- Projects (`.hdw` folders): create, open, rename, Save As, backup, integrity check, recent projects.
- Data Explorer: CSV, TSV, Parquet, JSON, JSON Lines, Excel (XLSX/XLS/XLSB/ODS), text/log/YAML/XML text view, images.
  - Virtualized grid in both directions (tested with 1,500 columns), paged loading — files are never loaded wholesale into memory.
  - Sort, global search, column show/hide, copy as TSV, column profiling (min/max/distinct/null %/quartiles).
  - Spreadsheets: sheet tabs, header-row toggle, type inference, formula and error-cell reporting.
  - SQL console over local files (DuckDB), multi-statement scripts, cancellation, row limits, saved queries and query history per project.
- Settings: theme, offline mode, update preferences, release history.
- Secure updater: signed SHA-256 manifest (Ed25519), verify-before-install, never automatic.

## Repository layout

```
apps/desktop/          Flutter application (Linux, Windows, macOS; Android/iOS secondary)
packages/design_system Theme tokens and shared widgets
packages/data_grid     Virtualized, paged data grid
packages/sql_editor    SQL tokenizer and highlighting editor controller
crates/core            Identity, paths, logging, network policy
crates/metadata        SQLite store with backup-first versioned migrations
crates/project         .hdw project format
crates/credentials     OS credential vault abstraction
crates/file_engine     File detection and DuckDB/calamine-backed readers
crates/updater         GitHub Releases updater with signature verification
crates/bridge          flutter_rust_bridge API surface
docs/                  Architecture, ADRs, development, release and user docs
```

## Building

Prerequisites: Rust ≥ 1.89, Flutter ≥ 3.50 (Dart ≥ 3.14), and the platform toolchain (on Linux: `clang cmake ninja-build pkg-config libgtk-3-dev liblzma-dev libsecret-1-dev`).

```bash
cargo test --workspace
```

```bash
cd apps/desktop && flutter run -d linux
```

Full instructions: [docs/development/building.md](docs/development/building.md).

## Update source configuration

Release builds embed the update source at compile time. Nothing is hard-coded: until these are set, the updater reports "not configured" and makes no requests.

| Variable | Meaning |
| --- | --- |
| `HDS_GITHUB_OWNER` | GitHub owner of the official repository (`GITHUB_OWNER`) |
| `HDS_GITHUB_REPOSITORY` | Repository name (`GITHUB_REPOSITORY`) |
| `HDS_UPDATE_PUBLIC_KEY` | Base64 Ed25519 public key used to verify `SHA256SUMS.sig` |

See [docs/architecture/updater.md](docs/architecture/updater.md) and [docs/release/release-checklist.md](docs/release/release-checklist.md).

## License

Apache License 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE). Third-party components are listed in [docs/development/dependencies.md](docs/development/dependencies.md).
