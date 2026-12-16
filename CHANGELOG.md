# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed

- Save Project As or backup into a folder inside the project no longer copies the project into itself without end; it is refused with an explanation (HDS-001).
- The status bar no longer opens a DuckDB instance on the UI thread on every rebuild (HDS-002).
- Data grid: a page that fails to load is no longer re-requested in a loop; the error is shown with a Retry button (HDS-003).
- Data Explorer: closing a tab while its query, profile or sheet load is running no longer raises errors or leaks a grid source; quickly opening the same file twice opens one tab; quickly switching sheets cannot show the wrong sheet's rows (HDS-004, HDS-007, HDS-008, HDS-016).
- Changing the credential file passphrase now asks for it twice, so a typo can't lock you out of saved passwords (HDS-006).
- Ctrl+W only closes Data Explorer tabs while the Data Explorer is visible (HDS-010).
- Leaked text controllers in connection dialogs and unsafe state updates after dialogs close (HDS-009, HDS-011–013).
- macOS: the Network menu (offline mode) is present in the menu bar (HDS-025).

## [0.1.0-alpha.1] - 2026-12-15

First preview release: Phases 0–2 and the Phase 3 Connection Manager (see DEVELOPMENT_STATUS.md for what is complete, partial and pending). Linux is verified; Windows and macOS packages are built by CI and not yet verified on hardware.

### Added

- Monorepo with Rust workspace (`crates/*`) and Flutter app and packages (`apps/desktop`, `packages/*`).
- Rust engine: application identity and paths, local rotating logs, central network policy with offline mode.
- SQLite metadata store with backup-first, transactional, validated migrations; newer schemas refused.
- `.hdw` project format: create, open, rename, Save As, backup, integrity check, recent projects, saved queries, query history.
- Data Explorer: CSV, TSV, Parquet, JSON, JSON Lines (DuckDB), Excel/ODS (calamine), text/log paging, images; virtualized paged grid; sort, search, column visibility, profiling, copy; SQL console with cancellation and row limits.
- Data Explorer: read-only browsing of SQLite and DuckDB database files (tables and views).
- Data Explorer: column filters with removable chips and match counts.
- Export of the filtered, sorted, visible rows (CSV, Parquet, JSON Lines; CSV for SQLite tables) and of full SQL console results. Existing files are only replaced after explicit confirmation; exports are written to a temporary file and renamed on success.
- Connection Manager: PostgreSQL, MySQL, MariaDB, SQLite and DuckDB connectors (ADR-0011) with capability-driven navigator (databases, schemas, tables, views, materialized views, functions, procedures, sequences), columns, indexes, constraints, DDL and data preview.
- Connection profiles with nested folders, favorites, tags, colours and descriptions; create, edit, duplicate, delete (with confirmation), test, connect, disconnect, reconnect; several simultaneous sessions with health indicators.
- SSL/TLS (prefer, require, verify-full with OS trust store or CA file, client certificates), read-only connections enforced server- and client-side, connect and query timeouts, query cancellation.
- Passwords saved in the OS credential vault or in an encrypted credential file (Argon2id + XChaCha20-Poly1305; ADR-0012); never in plain text.
- Import and export of connection configurations; passwords only when sealed with an export passphrase.
- GitHub Releases updater: semver channels, platform artifact matching, Ed25519-signed SHA-256 manifest, verified downloads, install planning per platform, skip / remind later, release history. `hds-sign-manifest` tool for CI.
- Settings: theme, offline mode, database-connection block, update preferences.
- CI (format, lint, tests on three OSes, MSRV, desktop builds) and a tag-gated release workflow producing signed checksums.
- Architecture documentation and ADRs 0001–0010.

### Changed

- Minimum supported Rust version is now 1.89 (required by calamine and rusqlite).

### Fixed

- macOS: the app failed to link because the Rust static library needs `libc++`; the bridge podspecs now link it.

- Linux: C++ exceptions thrown by the native engine (any DuckDB error, e.g. a SQL typo) terminated the application, because `libflutter_linux_gtk.so` exports part of LLVM's libunwind ahead of libgcc. The runner now links `libgcc_s` first. Covered by an end-to-end test.

### Security

- Explicit `INSTALL`/`LOAD` of DuckDB extensions from the SQL console is now refused and the DuckDB configuration is locked; previously `INSTALL httpfs` would attempt a download.
