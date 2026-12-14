# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Monorepo with Rust workspace (`crates/*`) and Flutter app and packages (`apps/desktop`, `packages/*`).
- Rust engine: application identity and paths, local rotating logs, central network policy with offline mode.
- SQLite metadata store with backup-first, transactional, validated migrations; newer schemas refused.
- `.hdw` project format: create, open, rename, Save As, backup, integrity check, recent projects, saved queries, query history.
- Data Explorer: CSV, TSV, Parquet, JSON, JSON Lines (DuckDB), Excel/ODS (calamine), text/log paging, images; virtualized paged grid; sort, search, column visibility, profiling, copy; SQL console with cancellation and row limits.
- OS credential vault abstraction (not yet used by the UI).
- GitHub Releases updater: semver channels, platform artifact matching, Ed25519-signed SHA-256 manifest, verified downloads, install planning per platform, skip / remind later, release history. `hds-sign-manifest` tool for CI.
- Settings: theme, offline mode, database-connection block, update preferences.
- CI (format, lint, tests on three OSes, MSRV, desktop builds) and a tag-gated release workflow producing signed checksums.
- Architecture documentation and ADRs 0001–0010.
