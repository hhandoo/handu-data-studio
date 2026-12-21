# handu Data Studio

**Model. Connect. Explore.** — a local-first, offline-capable desktop workbench for data, by Handu Corporation.

handu Data Studio brings these workspaces together over one project format:

| Workspace | Purpose | Status |
| --- | --- | --- |
| **Data Explorer** | Open data files, browse millions of rows, profile columns, query files with SQL | In 0.1.0-alpha.4 |
| **Connections** | PostgreSQL, MySQL/MariaDB, SQLite and DuckDB; schema browser; passwords in the OS vault or an encrypted file | In 0.1.0-alpha.4 |
| **SQL Studio** | Multi-tab SQL against local DuckDB or a connection, one result per statement, EXPLAIN, completion, history | In 0.1.0-alpha.4; later additions unreleased |
| **Notebooks** | Jupyter notebooks with Python and SQL cells, offline environments, the `hds` module | Unreleased, tested on Linux; Python not bundled |
| **Data Preparation** | Step-based recipes that clean, reshape and combine data, with previews of every step | In 0.1.0-alpha.4; later additions unreleased |
| **Data Modeler** | ER models, DDL for four databases, reverse engineering, compare-and-apply | In 0.1.0-alpha.4; later additions unreleased |
| **Pipelines** | Graphs of SQL, Copy, recipe, notebook, Python, warehouse, quality and control-flow activities | Unreleased, tested on Linux |
| **Schedules** | Timed and event triggers, missed-run policies, maintenance windows; a background runtime on Linux | Unreleased, tested on Linux |
| **Source Control** | Git with a notebook-aware diff, a secret scanner, and push and pull only when asked | Unreleased, tested on Linux |
| **Warehouse** | Local DuckDB warehouses: managed and external tables, loads, SCD2, backups | Unreleased, tested on Linux |
| **Catalogue** | Notes, glossary, lineage and data-quality checks for the project's data | Unreleased, tested on Linux |

- **Using it:** [USER_GUIDE.md](USER_GUIDE.md), [INSTALLATION.md](INSTALLATION.md), and [KNOWN_ISSUES.md](KNOWN_ISSUES.md) for what does not work yet.
- **Status:** only features that are built **and** tested are listed as working. [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) has the precise state, and [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) the phase order.

## Principles

- **Local-first.** No accounts, no registration, no cloud storage, no hosted APIs, no subscriptions or license activation.
- **No telemetry.** No analytics, usage tracking, automatic crash reporting or background data collection.
- **Network only when you ask.** The application initiates network traffic for exactly four purposes: database connections you configure, database operations you start, checking the official GitHub Releases page for updates, and downloading an update you approved. A genuine **offline mode** turns off everything application-initiated. Database drivers and DuckDB extensions are never downloaded at runtime.
- **Your data is safe.** Upgrades never delete user data; every metadata migration takes a backup first and rolls back on failure. Destructive actions require confirmation. Credentials never touch disk as plaintext.

## What works today

The workspace table above and [USER_GUIDE.md](USER_GUIDE.md) describe each workspace. Measured timings are in [PERFORMANCE_REPORT.md](PERFORMANCE_REPORT.md), and observed test results in [TEST_REPORT.md](TEST_REPORT.md).

## Repository layout

```
apps/desktop/           Flutter application (Linux, Windows, macOS)
packages/design_system  Theme tokens and shared widgets
packages/data_grid      Virtualized, paged data grid
packages/sql_editor     SQL tokenizer, completion and formatter
crates/core             Identity, paths, logging, network policy
crates/metadata         SQLite store with backup-first versioned migrations
crates/project          .hdw project format
crates/credentials      OS credential vaults and the encrypted credential file
crates/connectors       PostgreSQL, MySQL/MariaDB, SQLite and DuckDB drivers
crates/file_engine      File detection and DuckDB/calamine readers, SQL reading for lineage
crates/modeler          Data models, DDL, reverse engineering
crates/prep             Data Preparation recipes
crates/kernel           Python discovery, environments, Jupyter kernels, notebooks
crates/runtime          Pipelines, the DAG executor, run history, the job service
crates/scheduler        Schedules, triggers and the occurrence ledger
crates/service          The background runtime (hds-runtime), IPC, systemd adapter
crates/warehouse        Local DuckDB warehouses
crates/git              Source control over libgit2
crates/governance       Catalogue, lineage and data quality
crates/updater          GitHub Releases updater with signature verification
crates/bridge           flutter_rust_bridge API surface
scripts/                Packaging and release scripts (SBOM, notices)
docs/                   Architecture, ADRs, development, release and user docs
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

Apache License 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE). Third-party components are listed in [docs/development/dependencies.md](docs/development/dependencies.md); each package ships `THIRD_PARTY_NOTICES.txt` and each release a CycloneDX SBOM.
