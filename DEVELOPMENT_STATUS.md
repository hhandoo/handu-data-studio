# Development status

_Last updated: 2026-12-14 · version 0.1.0 (unreleased)_

Legend: ✅ built and tested · 🟡 partial · ⏳ planned · ❌ not started

## Phases

| Phase | Scope | Status |
| --- | --- | --- |
| 0 | Architecture, ADRs, monorepo, governance, CI | ✅ |
| 1 | Shell, design system, project manager, metadata store, updater foundation | ✅ (desktop Linux verified; Windows/macOS via CI) |
| 2 | Data Explorer | 🟡 vertical slice: CSV/TSV/Parquet/JSON/JSONL/Excel/ODS/text/images; Avro, ORC, Arrow IPC, PDF, ZIP, SQLite/DuckDB file browsing pending |
| 3 | Connection Manager (drivers, credential vault UI, SSH/TLS) | ⏳ (vault abstraction exists) |
| 4 | SQL Studio (connected databases, schema browser, completion) | ⏳ (DuckDB console over local files exists) |
| 5 | Data Modeler (logical/physical models, diagrams, DDL, reverse engineering) | ⏳ |
| 6 | Cross-workspace integration, search (Tantivy) | ⏳ |
| 7 | Hardening, accessibility audit, performance benchmarks, 1.0 release | ⏳ |
| 8 | Mobile (Android/iOS) | ⏳ (runners scaffolded, never built) |

## Components

| Component | Status | Tests |
| --- | --- | --- |
| hds-core (paths, logging, network policy) | ✅ | 5 |
| hds-metadata (store, migrations) | ✅ | ✓ |
| hds-project (.hdw) | ✅ | ✓ |
| hds-credentials | 🟡 OS vault + session vault; not wired to UI; no encrypted-file fallback | 3 |
| hds-file-engine | ✅ for listed formats | 26 |
| hds-updater | ✅ logic; 🟡 real GitHub release not yet exercised (no release published) | 35 |
| hds_bridge (FRB API) | ✅ | via app |
| design_system | ✅ | 3 |
| data_grid | ✅ | 7 |
| sql_editor (highlighting; no completion yet) | 🟡 | 3 |
| Desktop app (Shell, Home, Explorer, Settings, Update dialog) | ✅ | 7 widget tests + 1 end-to-end test through the real engine |

## Platforms

| Platform | Build | Run | Notes |
| --- | --- | --- | --- |
| Linux x64 | ✅ local | ✅ headless (Xvfb) smoke run | AppImage/deb packaging scripted, not yet produced by CI |
| Windows x64 | CI workflow | — | not yet verified on hardware |
| macOS arm64/x64 | CI workflow | — | signing/notarization not configured |
| Android / iOS | ❌ | ❌ | Phase 8 |

No platform beyond Linux is claimed as supported until built and tested.

## Known limitations

- Deep scrolling in very large CSVs rescans from the start of the file for each page (memory stays flat; latency grows with depth). Parquet is unaffected.
- Spreadsheets show cached formula values; workbooks are read-only.
- Grid filters exist in the engine API; the UI currently exposes global search only.
- SQL editor has highlighting but no autocomplete. `SET` statements are unavailable because the DuckDB configuration is locked (network-safety measure).
- Credentials are not yet used (no remote connections exist).
- Update source is unconfigured until `HDS_GITHUB_OWNER`, `HDS_GITHUB_REPOSITORY` and `HDS_UPDATE_PUBLIC_KEY` are set at build time.
- `.rpm`, `.msix` and `.apk` packaging are supported by the updater but not produced by the release workflow yet.

## Next milestones

1. Run CI on GitHub for all three desktop OSes; fix platform-specific issues.
2. Phase 2 completion: Avro/ORC/Arrow IPC readers, SQLite/DuckDB file browsing, column filters UI, export (CSV/Parquet) with overwrite confirmation.
3. Phase 3: driver selection ADR (PostgreSQL, MySQL/MariaDB, SQL Server, SQLite, DuckDB), connection UI, vault integration.
4. Performance suite in `tests/performance` with recorded baselines.
