# Development status

_Last updated: 2026-12-16 · version 0.1.0-alpha.3_

Legend: ✅ built and tested · 🟡 partial · ⏳ planned · ❌ not started

The roadmap to the full local data platform (notebooks, pipelines, background runtime, scheduler, Spark, warehouse, Git) is in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md). Its phase numbers supersede the table below from Phase 2 onwards. Audit findings are in [ISSUE_REGISTER.md](ISSUE_REGISTER.md), and observed test results in [TEST_REPORT.md](TEST_REPORT.md). Current work: **Phase 2, shell and design system** (IMPLEMENTATION_PLAN numbering). Release 0.1.0-alpha.3 completes the Phase 1 defect fixes in code: every audited defect is now fixed or reclassified. It also delivers the first Phase 2 pass. None of this has been compiled or run yet; it awaits its first CI run (see TEST_REPORT.md).

### Phase 2 progress (IMPLEMENTATION_PLAN numbering)

| Item | Status |
| --- | --- |
| Tokens v2: type scale, radii, motion with reduced-motion support, elevation; full `HdsColors.lerp`/`copyWith` | 🟡 code and tests written, not yet run |
| Grouped, collapsible navigation showing only working workspaces | 🟡 code and tests written, not yet run |
| Notification centre (Messages panel, unread badge, status bar indicator, Ctrl+J) | 🟡 code and tests written, not yet run |
| Persisted layout: sidebar, Messages panel open state and height, Explorer file panel width, last workspace | 🟡 code and tests written, not yet run |
| Loading kit: skeleton, busy button, progress, long-operation panel (used by SQL runs and profiling) | 🟡 code and tests written, not yet run |
| Overflow checks at 1280×720 and 3840×2160; keyboard shortcut test | 🟡 tests written, not yet run |
| Multi-document tab strip shared by all workspaces; resizable inspector; open-tab persistence | ⏳ |
| Golden tests (light and dark) | ⏳ needs a working Flutter toolchain to generate reference images |

## Phases

| Phase | Scope | Status |
| --- | --- | --- |
| 0 | Architecture, ADRs, monorepo, governance, CI | ✅ |
| 1 | Shell, design system, project manager, metadata store, updater foundation | ✅ (desktop Linux verified; Windows/macOS via CI) |
| 2 | Data Explorer | 🟡 CSV/TSV/Parquet/JSON/JSONL/Excel/ODS/text/images, read-only SQLite/DuckDB browsing, column filters, export (CSV/Parquet/JSONL) with overwrite confirmation; Avro, ORC, Arrow IPC, PDF, ZIP pending |
| 3 | Connection Manager | 🟡 PostgreSQL, MySQL, MariaDB, SQLite, DuckDB; profiles, nested folders, favorites, tags, colours; test/connect/disconnect/reconnect, health; navigator, structure, DDL, data preview; TLS incl. client certs; read-only; timeouts; OS vault + encrypted file fallback; import/export with sealed passwords. **Pending:** SSH tunnels, proxies, data editing/import, PostgreSQL DDL, P1/P2 drivers |
| 4 | SQL Studio (connected databases, schema browser, completion) | ⏳ (DuckDB console over local files exists) |
| 5 | Data Modeler (logical/physical models, diagrams, DDL, reverse engineering) | ⏳ |
| 6 | Cross-workspace integration, search (Tantivy) | ⏳ |
| 7 | Hardening, accessibility audit, performance benchmarks, 1.0 release | ⏳ |
| 8 | Mobile (Android/iOS) | ⏳ (runners scaffolded, never built) |

## Components

| Component | Status | Tests |
| --- | --- | --- |
| hds-core (paths, logging, network policy) | ✅ | 5 |
| hds-metadata (store, migrations, connection profiles) | ✅ | 7 |
| hds-project (.hdw) | ✅ | ✓ |
| hds-credentials | ✅ OS vault, session vault, encrypted credential file, sealed exports | 11 |
| hds-connectors | ✅ P0 drivers; 🟡 no SSH/proxy | 19 (3 need servers; run in CI) |
| hds-file-engine | ✅ for listed formats, database files, export | 38 |
| hds-updater | ✅ logic; 🟡 real GitHub release not yet exercised (no release published) | 35 |
| hds_bridge (FRB API; bindings for alpha.3 hand-edited, see TEST_REPORT.md) | ✅ | 4 unit + via app |
| design_system (tokens v2, loading kit) | 🟡 new widgets not yet run | 9 |
| data_grid | ✅ | 7 |
| sql_editor (highlighting; no completion yet) | 🟡 | 3 |
| Desktop app (Shell, Home, Explorer, Connections, Settings, Update dialog) | ✅; 🟡 new shell not yet run | 17 widget tests, plus 10 new in alpha.3 (`shell_test.dart`, per-console sessions), plus 2 end-to-end tests through the real engine |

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
- Column profiles are not available for SQLite tables; SQLite tables export as CSV only.
- Database tables cannot be opened in the SQL console (the console does not attach database files automatically).
- SQL editor has highlighting but no autocomplete. `SET` statements are unavailable because the DuckDB configuration is locked (network-safety measure).
- Connections: no SSH tunnelling or proxy support yet. Table data is preview-only (first 200 rows, no editing). PostgreSQL has no native DDL text. System schemas are hidden.
- MySQL verify-full without a CA file uses the bundled Mozilla roots (webpki), not the OS store.
- MySQL scripts are split on `;` outside quotes and comments; backslash escapes inside strings are not interpreted by the splitter.
- MySQL 8 is tested only in CI (locally verified against MariaDB 10.11).
- Update source is unconfigured until `HDS_GITHUB_OWNER`, `HDS_GITHUB_REPOSITORY` and `HDS_UPDATE_PUBLIC_KEY` are set at build time.
- `.rpm`, `.msix` and `.apk` packaging are supported by the updater but not produced by the release workflow yet. On Android, in-app update checks are turned off and point to the releases page.
- The Messages panel keeps notices for the current session only; they are not saved.
- Open tabs are not restored on launch (only the layout is).

## Next milestones

1. Run CI on GitHub for 0.1.0-alpha.3; fix anything it finds, including any binding mismatch from the hand-edited bridge files.
2. Phase 2 pass 2: shared tab strip, inspector panel, open-tab persistence, golden tests.
3. Then IMPLEMENTATION_PLAN Phase 3 (SQL Studio, Data Modeler, Data Preparation), one release per phase.
4. Data Explorer: Avro/ORC/Arrow IPC readers. Connection Manager: SSH tunnels (password/key), proxies, data editing with transactions, SQL Server driver.
5. Performance suite in `tests/performance` with recorded baselines.
