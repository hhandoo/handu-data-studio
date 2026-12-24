# Development status

_Last updated: 2026-12-24 · version 0.2.1 (not released)_

Legend: ✅ built and tested · 🟡 partial · ⏳ planned · ❌ not started

## Starting a new session (read this first)

A new Claude session knows only what is in this repository. MASTER_PROMPT.md is the full handover; start the session with the message in its section 1, or this shorter one:

> Read CLAUDE.md, MASTER_PROMPT.md (all of it), the "Next steps" section of DEVELOPMENT_STATUS.md, and docs/plans/windows-macos-0.2.1.md (the critique at its end wins where it disagrees with the plan). My decisions for 0.2.1 are at the top of that plan: Windows x64 and macOS Apple Silicon only; no bundled Python, Java or Spark there, shown as "planned"; unsigned installers; HDS-123 fixed before release; Android is a separate porting project, later. First check whether pull request #25 (0.2.0 for Linux) is merged and the v0.2.0 release is published. Develop and test locally. Do not push or run GitHub Actions without asking me. Then start with step 3 of the plan's checklist (cross-target checks).

Where things stand (2026-12-24):
- 0.2.0, the first stable release (Linux only), was published on 2026-12-24 from pull request #25; the published files were checked (TEST_REPORT.md, "Release 0.2.0").
- 0.2.1 (Windows x64 and macOS Apple Silicon, ADR-0060) is written on `dev`: code, packaging scripts, CI jobs and release workflow. The Windows and macOS builds have not run yet; the `dev` → `main` pull request is their first run, and the plan expects 3 to 5 rounds.
- WSL builds and tests the Linux version only. A Windows build needs native Windows, and a macOS build needs a Mac or GitHub's macOS runners.

## Next steps (handoff, 2026-12-24)

0.2.0 is released (2026-12-24); the next work is 0.2.1 (`docs/plans/windows-macos-0.2.1.md`). The list below is the record of what was done before releasing it. The Settings > About > Components list, first planned for 0.2.0-alpha.4, ships in 0.2.0, the first stable release (the owner chose to fold alpha.4 into it).

1. Done (TEST_REPORT.md, "Components in the real release build and the package layout"): the section was looked at in a real release build, light and dark, and at 800×560; the Flutter row shows the version the flutter tool recorded (3.50.3) and the Rust row the pinned compiler. The Copy button was not tried in the real app (widget test only).
2. Done: the bundled Python, ipykernel, pandas, pyarrow, Java and Spark rows show the versions of their files in the package layout (bundle plus the folders made by the packaging scripts). The AppImage and `.deb` files themselves were not rebuilt; the release workflow's smoke test now checks them.
3. Done: `scripts/ci/smoke-bundle.sh` checks the list (`handu_forge --print-components`) against the bundle's files in CI and in the release.
4. ~~Explain the 631 vs 636 test counts.~~ Done: the 636 included 16 live-server tests (TEST_REPORT, "Test counts explained").
5. Run every CI step locally first, including MySQL 8.4 and MariaDB 11.4 in Docker (CI's images, with the setup step in `.github/workflows/ci.yml`). Then bump the version to 0.2.0 (pubspec `+8`) and release through the dev → main pull request (ADR-0056).

Still open beyond this, and the owner's or counsel's decision:
- the HDS-117 cached-build decision;
- the `HDS_GITHUB_REPOSITORY` Actions variable, which may still name the old repository;
- licence items L1–L4, L13 and L14, export control, the JRE source offer, logo provenance and a trademark search;
- the KDE checks for HDS-113 and HDS-114;
- Windows HDS-041 (Windows and macOS are paused);
- partly fixed security items HDS-123 to HDS-137.

The roadmap to the full local data platform (notebooks, pipelines, background runtime, scheduler, Spark, warehouse, Git) is in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md). Its phase numbers supersede the table below from Phase 2 onwards. Audit findings are in [ISSUE_REGISTER.md](ISSUE_REGISTER.md), and observed test results in [TEST_REPORT.md](TEST_REPORT.md). Release 0.1.0-alpha.4 completes Phase 3 (IMPLEMENTATION_PLAN numbering): SQL Studio, the Data Modeler and Data Preparation. Release 0.1.0-alpha.3 completed the Phase 1 defect fixes and the first Phase 2 pass. The whole suite was run on Linux on 2026-12-18 and passes (TEST_REPORT.md); Windows and macOS are checked by CI, which every release now requires.

### Phase 2 progress (IMPLEMENTATION_PLAN numbering)

| Item | Status |
| --- | --- |
| Tokens v2: type scale, radii, motion with reduced-motion support, elevation; full `HdsColors.lerp`/`copyWith` | ✅ tests pass (Linux, 2026-12-18) |
| Grouped, collapsible navigation showing only working workspaces | ✅ tests pass (Linux, 2026-12-18) |
| Notification centre (Messages panel, unread badge, status bar indicator, Ctrl+J) | ✅ tests pass (Linux, 2026-12-18) |
| Persisted layout: sidebar, Messages panel open state and height, Explorer file panel width, last workspace | ✅ tests pass (Linux, 2026-12-18) |
| Resizable SQL Studio library, Data Modeler inspector and Data Preparation step list, with widths kept between launches | ✅ tests pass (Linux, 2026-12-19), unreleased |
| Loading kit: skeleton, busy button, progress, long-operation panel (used by SQL runs and profiling) | ✅ tests pass (Linux, 2026-12-18) |
| Overflow checks at 1280×720 and 3840×2160; keyboard shortcut test | ✅ tests pass (Linux, 2026-12-18) |
| Keyboard-only use: Tab traversal into the sidebar and a setting, Enter and Space to activate, palette and Escape, writing and running a query | ✅ test passes (Linux, 2026-12-19), unreleased |
| Enterprise visual design (ADR-0018): bundled Inter/JetBrains Mono, dark chrome, title bar with command search, shared surfaces, overview Home and Connections, SQL editor gutter | ✅ tests pass (Linux, 2026-12-19), unreleased |
| Real-engine UI tour of every workspace (light, dark, 1280×720) | ✅ tests pass (Linux, 2026-12-19) |
| Shared document tab strip (Explorer and SQL Studio): context menu, drag to reorder, middle-click close, unsaved dot, Ctrl+Tab (ADR-0019). The Data Modeler and Data Preparation stay single-document. | ✅ tests pass (Linux, 2026-12-19), unreleased |
| Open-tab persistence: Explorer files, tables and consoles, SQL Studio queries, active tabs; never connects on restore | ✅ tests pass (Linux, 2026-12-19), unreleased |
| Golden tests (light and dark): design system surfaces, Home, SQL Studio; Linux only | ✅ tests pass (Linux, 2026-12-19), unreleased |

### Phase 3 progress (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally. See [docs/architecture/data-modeler.md](docs/architecture/data-modeler.md) (ADR-0014) [docs/architecture/sql-studio.md](docs/architecture/sql-studio.md) (ADR-0016) and [docs/architecture/data-prep.md](docs/architecture/data-prep.md) (ADR-0017).

| Item | Status |
| --- | --- |
| Data Modeler engine (`hds-modeler`): model format, validation, DDL for SQLite/PostgreSQL/MySQL/DuckDB, reverse engineering, suggestions, M:N bridge resolution, auto layout, model files with history | ✅ tests pass (Linux, 2026-12-18), including the round-trip exit test |
| Data Modeler workspace: canvas (pan/zoom, drag with grid snap, multi-select, crow's foot, minimap, fit, find), inspector, undo/redo, autosave, issues panel, DDL preview and confirmed apply, import from database, versions, import/export, delete to history | ✅ widget tests and an end-to-end test pass (Linux, 2026-12-18) |
| Data Modeler: diff-to-ALTER against a live database (preview, data-loss flags, confirmation), alignment guides | ✅ tests pass on SQLite, DuckDB, PostgreSQL 16 and MariaDB (Linux, 2026-12-19), unreleased |
| SQL Studio engine: per-driver plan-only `EXPLAIN`, DuckDB session catalog, history for connection queries, saved-query targets, clear history | ✅ Rust tests pass (Linux, 2026-12-18) |
| `sql_editor`: statement ranges and statement-at-cursor, layout-only formatter, catalog completion with aliases and quoting, dollar-quote tokenizing | ✅ 21 package tests pass (Linux, 2026-12-18) |
| SQL Studio workspace: tabs on Local DuckDB or open connections, run statement/selection/script with one result per statement, stop on first error, cancel, EXPLAIN, completion popup, formatter, row limit, Local DuckDB export, history and saved-query library with confirmations | ✅ 15 widget tests and an end-to-end test pass (Linux, 2026-12-18) |
| SQL Studio: export of connection results (streamed to CSV or JSON Lines, cancellable) | ✅ tests pass on SQLite, DuckDB, PostgreSQL 16 and MariaDB (Linux, 2026-12-19), unreleased |
| SQL Studio: function signature help (curated built-ins per engine, PostgreSQL's own functions) | ✅ unit and widget tests pass (Linux, 2026-12-19), unreleased |
| Data Preparation engine (`hds-prep`): recipe format, 22 step kinds compiled to one DuckDB query, per-step check, bounded preview, count, run to file, recipe files with history | ✅ 8 Rust tests pass (Linux, 2026-12-18), including preview vs full-run equivalence at every step |
| Data Preparation workspace: recipe list, step list with undo/redo, disable, move, duplicate, step forms with column pickers, preview of any step with limit, count, schema view, stop, show query / open in SQL Studio, run to CSV/Parquet/JSON Lines with replace confirmation, import/export, autosave | ✅ 13 widget tests and an end-to-end test pass (Linux, 2026-12-18) |
| Data Preparation: Excel/OpenDocument sheets and tables of open connections as sources (session copies, read again on request, cancellable; recipe format 2) | ✅ Rust tests on all four drivers, widget tests and an end-to-end test pass (Linux, 2026-12-19), unreleased |
| Data Preparation: Python and Spark steps, sampled (rather than first-N) previews, filter push-down to remote tables | ⏳ |

### Phase 5: pipelines (IMPLEMENTATION_PLAN numbering)

Unreleased; committed locally. See [docs/architecture/pipelines.md](docs/architecture/pipelines.md), ADR-0021 and ADR-0022.

| Item | Status |
| --- | --- |
| Pipeline runtime (`hds-runtime`): pipeline documents and validation, DAG executor with dependency conditions, parallel branches, retries with backoff, timeouts, cancellation and resume; published snapshots and run history in `runtime.sqlite` (migration 2, crash recovery) | ✅ 12 Rust tests pass (Linux, 2026-12-19) |
| Pipelines workspace: project pipeline files (import, export, delete to history), canvas with drag-to-move, inspector, live validation, debug runs in the app (SQL and Copy on an open connection or Local DuckDB, Run recipe), Stop, Resume that reruns edited activities and what follows them, run monitor with attempts and a timeline | ✅ Rust, widget and end-to-end tests pass (Linux, 2026-12-19; see TEST_REPORT.md) |
| Notebook (ADR-0035), Python script (ADR-0039), data-quality (ADR-0032), If (ADR-0036), For each and Until (ADR-0038), Run pipeline (ADR-0037) and Load to warehouse (ADR-0041) activities; drag-to-connect | ✅ see the rows below and TEST_REPORT.md |
| Canvas shared with the modeler (`DiagramCanvas`, ADR-0052): pan, zoom, Fit and an overview map in the pipeline editor | ✅ widget tests pass (Linux, 2026-12-21), unreleased |

### Phase 8: source control (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally. See [docs/architecture/source-control.md](docs/architecture/source-control.md) and ADR-0023.

| Item | Status |
| --- | --- |
| Git engine (`hds-git`, vendored libgit2 without TLS/SSH): init with a safe `.gitignore`, status, stage/unstage/discard (tracked files only), commit with identity, history, branches, merge with conflicts (ours/theirs/edited), abort, stashes, folder and HTTPS remotes, fetch/pull/push with a push preview | ✅ 13 Rust tests pass, including two people sharing a project through a local bare repository (Linux, 2026-12-19) |
| Notebook-aware diff (cells matched by id, outputs and metadata flagged), text hunks, binary and size limits | ✅ tests pass (Linux, 2026-12-19) |
| Secret scanner on commit and push (blocking files and tokens; confirmable warnings; findings never echo secrets) | ✅ tests pass (Linux, 2026-12-19) |
| HTTPS smart-HTTP transport over rustls, gated by `GitSync` in the network policy, token from the vault | ✅ against a local `git-http-backend` over TLS with a test CA (manual test, Linux, 2026-12-19); ❌ not verified against GitHub or another public host |
| Hooks never run | ✅ test passes (Linux, 2026-12-19) |
| Source Control workspace: changes with stage/unstage/discard, commit box, diff viewer (text and notebook cells), conflict view with resolution, history, branches, stashes, remotes with tokens, push review dialog, offline refusal | ✅ 8 widget tests and an end-to-end test pass (Linux, 2026-12-19; see TEST_REPORT.md) |
| Schedules pinned to a Git commit (ADR-0049): the editor's Git commit field; the commit's pipeline, recipes, notebooks and scripts exported to pin the snapshot; `source_commit` in the content hash; runs refuse inputs that differ from the commit | ✅ Git export test, service test (runs, refusal, discard), bridge test with real runs of a pinned and an unpinned schedule, widget test (Linux, 2026-12-21) |
| GitHub sign-in with the OAuth device flow (ADR-0050): started from a github.com remote, polled at GitHub's interval with slow-down, token saved per host like a pasted one, refused offline, offered only with a build-time client id | ✅ 4 unit tests, a device-flow test and a bridge test against a local TLS stand-in, a widget test (Linux, 2026-12-21). Not run against github.com: no OAuth app is registered yet |
| SSH remotes, LFS, submodules, rebase | ⏳ |

### Phase 4: Python and notebooks (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally on Linux with a separately installed Python 3.13 (no bundled Python yet). See [docs/architecture/notebooks.md](docs/architecture/notebooks.md) and ADR-0025.

| Item | Status |
| --- | --- |
| Kernel manager (`hds-kernel`): Jupyter protocol over ZeroMQ on 127.0.0.1 with HMAC-SHA256 signing, start with handshake and crash detection, execute with streamed outputs and `input()`, interrupt, restart, shutdown, heartbeat | ✅ 15 unit tests and 5 real-kernel tests pass (Linux, Python 3.13, ipykernel 7.4, 2026-12-19); interrupt is not supported on Windows (HDS-041) |
| Python discovery (chosen file, bundled folder, `HDS_PYTHON`; never a system search), offline environments (venv + pip `--no-index --only-binary :all:`), wheel and requirements installs, export, removal to `.deleted` | ✅ tests pass (Linux, 2026-12-19); uv (D7) not bundled |
| Notebook files (`.ipynb` nbformat 4 in `notebooks/`, atomic stable saves, 64 MB limit), trust by code fingerprint, import untrusted, removal to `.history` | ✅ tests pass (Linux, 2026-12-19) |
| `hds` SDK: `table`, `sql`, `write`, `params`, `output` through the app; SQL cells in a warehouse | ✅ bridge test and an end-to-end test with a real kernel pass (Linux, 2026-12-19); `emit` (ADR-0054) ✅ kernel, bridge, service and loop-guard tests pass (Linux, 2026-12-21); `connection`, `secret` ⏳ |
| Notebooks workspace (Ctrl+9): cells (Python, SQL, Markdown, raw), run/run all/interrupt/restart, counts and timings, outputs per D9, input prompts, parameters, environment and warehouse pickers, autosave, trust banner, Python and environment panels | ✅ 13 widget tests and an end-to-end test pass (Linux, 2026-12-19; see TEST_REPORT.md) |
| If activity and `when true`/`when false` dependencies (ADR-0036); Run pipeline activity with pinned children (ADR-0037); For each and Until (ADR-0038); Python script activity (ADR-0039) | ✅ unreleased |
| Notebook pipeline activity (ADR-0035): a trusted notebook run cell by cell in a fresh kernel, in the app and the background runtime, fingerprint pinned by schedules; tested with a real kernel on Linux | ✅ unreleased |
| Kernel memory and processor-time limits on Linux (ADR-0040) | ✅ unreleased |
| Load to warehouse pipeline activity (ADR-0041); Scenario A end to end with SQLite and PostgreSQL sources | ✅ unreleased (local run; CI paused) |
| Pipeline canvas: drag from a box's handle onto another box to add a dependency; duplicates and loops refused | ✅ unreleased |
| Python cut off from the network in offline mode or on request (D14, ADR-0047): Landlock and seccomp on Linux 6.7+, refused elsewhere | ✅ unreleased (Linux, real Python); Windows and macOS refuse |
| Bundled Python on Linux (ADR-0051): python-build-standalone CPython 3.12.16 and hash-pinned ipykernel, pandas, pyarrow, downloaded and checked at packaging time, precompiled, found next to the app, licences listed | ✅ bundle made locally (535 MB, 106 MB xz); kernel tests (incl. network block), notebook, Python activity and Python quality-rule tests pass on it, with nothing written into the bundle (Linux, 2026-12-21). Release workflow not run |
| Bundled Python on Windows and macOS, kernel limits on Windows and macOS, network enforcement on Windows and macOS, SQL cells on connections, outline, environment duplication | ⏳ |

### Phase 7: warehouse (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally. See [docs/architecture/warehouse.md](docs/architecture/warehouse.md) and ADR-0024. Spark is in ADR-0053.

| Item | Status |
| --- | --- |
| Warehouse engine (`hds-warehouse`): one DuckDB file per warehouse under the data folder, schemas, managed tables and views, `_hds` bookkeeping with a format version, read-only opening | ✅ 8 Rust tests pass (Linux, 2026-12-19) |
| Loads in one transaction: replace, append, incremental by watermark, merge by key (optional delete of missing keys), with column checks, NULL/duplicate key refusal and load history | ✅ tests pass, including rollback after a failure part-way (Linux, 2026-12-19) |
| SCD2 helper (valid_from/valid_to/is_current, tracked columns, close missing keys, effective time) | ✅ tests pass (Linux, 2026-12-19) |
| External tables over local Parquet/CSV/JSON (globs, Hive partitioning); URLs refused; files never touched on drop | ✅ tests pass (Linux, 2026-12-19) |
| Backups (full copy with the connection closed), restore with a safety backup, delete; storage usage; removal moves the folder aside | ✅ tests pass (Linux, 2026-12-19) |
| Warehouse workspace (Ctrl+8): explorer, preview, SQL tab, load/SCD2/external dialogs, load history, backups, storage | ✅ 8 widget tests and an end-to-end test pass (Linux, 2026-12-19; see TEST_REPORT.md) |
| Benchmarks | ✅ measured on Linux, see [PERFORMANCE_REPORT.md](PERFORMANCE_REPORT.md) |
| Spark (ADR-0053): bundled Temurin JRE 17 and Spark 4.2.1 in the Linux packages, `hds.spark()`, `%%spark_sql` cells, `hds.spark_table` and Spark DataFrames in `hds.write` (Parquet exchange with the warehouse), Spark activity, refused offline and under small memory limits | ✅ bundle made locally (647 MB, 479 MB xz); kernel, Spark activity and widget tests pass on the read-only bundle (Linux, 2026-12-21); timings in PERFORMANCE_REPORT.md. Release workflow not run |
| Spark job monitoring (status API), Spark on Windows and macOS, the runtime as single writer, Delta/Iceberg | ⏳ |

### Phase 6: schedules (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally. Schedules run while the app is open, and on Linux also while it is closed through the background runtime. See [docs/architecture/scheduler.md](docs/architecture/scheduler.md), ADR-0015, ADR-0026, ADR-0027 and ADR-0028.

| Item | Status |
| --- | --- |
| Scheduler core (`hds-scheduler`): injectable clock; one-time, cron (time zones, DST gap/fold policy), interval and tumbling-window schedules; missed-run policies with grace and backfill; `runtime.sqlite` ledger with lease, `UNIQUE(trigger_id, occurrence_key)`, atomic occurrence and request writes, diagnostics | ✅ 27 deterministic tests pass (Linux, 2026-12-20) |
| Trigger targets pinned to published pipeline versions (`runtime.sqlite` migration 3), soft removal that keeps history, run now, recovery of requests a stopped process left running | ✅ Rust tests pass (Linux, 2026-12-20) |
| Job service (`hds_runtime::JobService`): tick and dispatch, global and per-trigger concurrency limits, runs linked to requests, cancel on removal, a loop that wakes at the next occurrence, clean stop that releases the lease, preview of next runs | ✅ 7 Rust tests with an injected clock and a bridge test with real runs (Linux, 2026-12-20) |
| Schedules workspace (Ctrl+0): mode banner with start/stop, trigger list, editor (interval, daily, weekdays, weekly, cron with time zone, once, tumbling windows; missed-run policy, runs at once, active period) with an engine preview, run now, on/off, removal with confirmation, "why did or didn't this run" history and events | ✅ 10 widget and unit tests and an end-to-end test pass (Linux, 2026-12-20; see TEST_REPORT.md) |
| Event triggers (ADR-0027): app start; upstream pipeline completion (succeeded / failed / either, trigger-started runs or all runs, loops refused at save); file arrival (glob patterns, optional subfolders, settle time, files already there noted not run, folder problems shown); `Ledger::commit_events` under the lease, once per event key; editor kinds and explanations | ✅ 6 Rust event tests with an injected clock, 2 folder-scan tests, a scheduler scenario, the bridge test with real runs, 3 widget/unit tests and the end-to-end test (Linux, 2026-12-20) |
| Background runtime (ADR-0028, Linux): the `hds-runtime` binary (`run`, `status`, `stop`) hosting the job service with the app closed; the app defers to it while it answers and passes on app starts, run now, pokes and cancellations; a Unix socket (0700 folder, 0600 socket, per-start token, JSON-RPC 2.0, no TCP); one runtime per data folder; connections opened only when allowed, with OS-vault passwords only; run hosts so neither process ends the other's live runs; a systemd user unit (install, remove, mode as systemd reports it); Settings card | ✅ 3 IPC/systemd tests, 3 runtime tests (one starts the real process, one uses PostgreSQL), 2 job-service tests, a migration test for run hosts, the bridge test with the real process and a stand-in `systemctl`, 5 widget tests (Linux, 2026-12-20). Not verified: a real systemd user session, the OS vault under systemd, Windows and macOS (not built there) |
| Calendar of the runs due over the next 7 days | ✅ unreleased |
| Maintenance windows on timed triggers, hold or skip, DST-safe, in the history and preview (ADR-0042) | ✅ unreleased |
| Windows named pipe and service/Task Scheduler adapter, macOS launchd adapter, `hds-runtime` in the installers, OS file-change notifications, login triggers on Windows and macOS, on-hardware Scenarios C and D | ⏳ |

### Phase 9: governance (IMPLEMENTATION_PLAN numbering)

Unreleased; developed and tested locally. See [docs/architecture/catalog.md](docs/architecture/catalog.md), [docs/architecture/lineage.md](docs/architecture/lineage.md), [docs/architecture/quality.md](docs/architecture/quality.md), ADR-0029, ADR-0030, ADR-0031 and ADR-0032.

| Item | Status |
| --- | --- |
| Data catalogue (`hds-governance`): notes in the project (`catalog/assets.json`, `catalog/glossary.json`; versioned, locked, atomic, unknown fields kept); inventory in the project database (project migration 2) with assets marked missing, never deleted; refresh of project files and local warehouses; connections read only on request through an open session, up to a limit; schema drift recorded and reviewed; sensitivity suggestions from column names, applied only when accepted; search with filters and facets | ✅ 6 unit and 6 integration tests (one against PostgreSQL), the project migration test, the bridge test (Linux, 2026-12-20) |
| Catalogue workspace (Governance group): search list and filters, asset details with an editor that saves only on Save and asks before unsaved edits are dropped, column notes and suggestions, schema changes with Mark Reviewed, Forget and Move Notes for missing assets, glossary, Read a Connection | ✅ 7 widget tests, an end-to-end test through the real engine, UI tour shots light and dark (Linux, 2026-12-20). Not verified: Windows and macOS (not built there), MySQL/MariaDB reads, catalogues of many thousands of assets |
| Lineage engine (`hds_governance::lineage`, ADR-0030): one graph from warehouse loads, views and external tables, pipeline SQL/Copy/Run recipe activities with their recent successful runs, recipes, physical data models, notebook `hds` calls and SQL cells (project migration 3), and links declared in the catalogue; every link observed, declared or inferred, with its reasons and last time; gaps shown as notes; the graph around an asset up to 10 steps each way and 150 nodes | ✅ 3 integration tests, the project migration test, 2 bridge tests (one with a real Python kernel) (Linux, 2026-12-20) |
| SQL reading (`hds_file_engine::sql_refs`, `sqlparser` 0.64): tables and files read and written per statement in five dialects, CTEs and earlier writes excluded, unreadable statements reported; column flows only for a single SELECT where certain; warehouse load history names a query's inputs without its SQL | ✅ 5 unit tests, a warehouse scenario (Linux, 2026-12-20). Not verified: MySQL/MariaDB pipelines traced against a server |
| Lineage view (Catalogue tab): layered graph with pan and zoom, evidence line styles and legend, incomplete and uncatalogued markers, "more" markers and focus, details with reasons and times, column highlighting, Declare Lineage…, Lineage button on an asset | ✅ 5 widget and unit tests, an end-to-end test through the real engine, UI tour shots light and dark (Linux, 2026-12-20). Not verified: Windows and macOS (not built there), graphs of hundreds of nodes |
| Data-quality engine (`hds_governance::quality`, ADR-0031): rules in the project (`catalog/quality.json`; versioned, locked, atomic, unknown kinds and fields kept); 13 checks (not null, unique, duplicates, type, range, allowed values, pattern, references, freshness, schema, row count, reconciliation, custom SQL) that only read, on warehouses and open connections (PostgreSQL, MySQL/MariaDB, SQLite, DuckDB); thresholds by count and share; warning or failure severity; custom SQL limited to one reading query and run only once approved on this computer (SHA-256); results, approvals, scorecards, trends and history in the project database (project migration 4), current only while the rule's fingerprint matches; failing-row examples kept in memory only and masked by the catalogue's sensitive-data flags | ✅ 5 unit and 7 integration tests (one against PostgreSQL, one against MariaDB), the project migration test, the bridge test (Linux, 2026-12-20). Not verified: Windows and macOS, a MySQL server (MariaDB only), large tables |
| Quality view (Catalogue tab): scorecards for all tables and each table, pass-rate trend by run, rules with status (icon and word), what was found, masked examples and history; rule dialog for every check with column pickers; Run, Stop, Edit, Turn On/Off, Delete with confirmation, Review and Approve for custom SQL; Quality button on an asset | ✅ 3 widget tests, an end-to-end test through the real engine, UI tour shots light and dark (Linux, 2026-12-20). Not verified: Windows and macOS (not built there) |
| Data quality in pipelines and schedules (ADR-0032): a Data quality activity (a table or every table, chosen rules or all, fail on failures or on warnings too; errors and skipped rules fail it; results recorded with the run; cancellable), a data-quality event trigger that starts a remediation pipeline for each quality run with a failed (or warning) rule, a loop guard that records checks by remediation runs as skipped, project databases read without migration (`hds_metadata::open_current`), warehouses lent by the app or opened read-only by the background runtime; activity inspector and trigger editor | ✅ 11 Rust tests (runtime, scheduler, governance, metadata, project, service with a real project and warehouse), 4 widget tests and extended schedule-draft unit tests, and the data-quality end-to-end test running a pipeline, the trigger, the remediation and the loop guard through the real engine (Linux, 2026-12-20; see TEST_REPORT.md). Not verified: the background runtime running a check under systemd, Windows and macOS |
| Remediation notebooks: a data-quality trigger starts a pipeline with a Notebook activity (ADR-0035) | ✅ unreleased |
| Custom Python rules (ADR-0048): `check(df)` over a warehouse table in a fresh kernel, approved per computer | ✅ unreleased (real Python) |
| Audit log (ADR-0034): who did what, kept in the app database, shown in Settings | ✅ unreleased; see TEST_REPORT.md, "Audit log" |
| Settings > About > Components: versions of the engine, `hds-runtime`, Flutter (`FlutterVersion`, recorded by the flutter tool), Dart (`Platform.version`), rustc and crate versions recorded at build time by `crates/bridge/build.rs` (the real `$RUSTC --version`, `Cargo.lock`), DuckDB/SQLite/libgit2 asked at run time, and the bundled Python, ipykernel, pandas, pyarrow, Temurin JRE and Spark read from the bundle (`hds_kernel::bundle`, on a worker thread, with time limits; "not bundled in this build" otherwise); Copy as plain text | ✅ unreleased; see TEST_REPORT.md, "Components". Seen in a real release build and the package layout, and checked by the release smoke test (`--print-components`). Not verified: Windows and macOS (not built there), the AppImage/.deb files themselves (checked by the release workflow's smoke test) |
| Worker network controls (D14): Python kernels on Linux (ADR-0047) | ✅ unreleased |
| Scenario G (offline run with traffic capture): `scripts/scenario_g.sh` runs the app's work through the bridge in a network namespace with no route out, under `strace` | ✅ unreleased (Linux, local run); the separate background-runtime process not covered; Spark is refused in offline mode (ADR-0053) |

### Window frame (ADR-0033, unreleased, 2026-12-20)

On Linux this is superseded by ADR-0057 (2026-12-22): the desktop draws the frame. The rows below now apply to Windows and macOS, where they have not been run.

| Item | Status | Evidence |
| --- | --- | --- |
| No system title bar or buttons; the app draws minimize, maximize or restore, and close (macOS style on macOS) | ✅ Linux, ⏳ Windows and macOS not run | Real app under Xvfb: `_MOTIF_WM_HINTS` with no decorations; `test/window_frame_test.dart` |
| Move by the title bar, double click to maximize, resize from the edges on Linux | 🟡 calls tested, not on a real window manager | `test/window_frame_test.dart` |
| Close through the app's exit handler (schedules stopped first), without the exit crash (HDS-062) | ✅ Linux | 12 of 12 clicks and 20 of 20 system closes exited with status 0 |
| `HDS_SYSTEM_FRAME=1` keeps the system frame | ✅ Linux | Real app: window decorated |

### Name, logo, splash and loading indicators (ADR-0055, 2026-12-21)

| Item | Status | Evidence |
| --- | --- | --- |
| Product shown as handuFORGE; binary `handu_forge`; release files `handu-forge-…` | ✅ Linux build and tests; ⏳ Windows and macOS packages built only by the release workflow | `cargo test`, `flutter test`, Linux integration tests |
| Data folder, vault id, format tags and log stem unchanged; old release names and unit markers still read | ✅ | `crates/updater/src/artifact.rs` `names_from_before_the_rename_are_read`; `crates/service/src/systemd.rs` `units_written_before_the_rename_are_still_ours` |
| Logo as the app icon on Windows (`.ico`), macOS, Linux (window icon and packages), Android and iOS | ✅ files generated from the owner's 512 px PNG; ⏳ not seen on Windows, macOS or phones | ADR-0055 |
| Title bar shows the logo, "handuFORGE" and the version at the top left | ✅ | `test/window_frame_test.dart`; goldens `home_light.png`, `home_dark.png` |
| Splash screen while the engine starts, fading into the workbench | ✅ | `test/window_frame_test.dart` (splash test); golden `splash.png` |
| One spinner, activity bar and loading view for everything that loads or runs | ✅ | `packages/design_system/test/spinner_test.dart`; every page now uses them |

### Linux window, identifiers, design v2 and legal review (0.2.0-alpha.2, 2026-12-22)

| Item | Status | Evidence |
| --- | --- | --- |
| Linux keeps the desktop's own title bar and buttons; the app draws none (HDS-113, ADR-0057) | ✅ tests; ⏳ not yet seen on KDE Plasma or GNOME | `test/window_frame_test.dart` (framePolicy for Wayland and X11, no buttons or drag area); real window under Xvfb, see TEST_REPORT.md |
| One application id `com.handu.handuforge` for GTK, Wayland `app_id`, `WM_CLASS`, the desktop entry and icons (HDS-114) | ✅ Linux build; ⏳ icon in KDE's task manager not yet seen | real window under Xvfb; package contents |
| Owner's icon package on every platform (hicolor 16–512, `.ico`, macOS, iOS, Android adaptive) | ✅ generated and checked from 16 px; ⏳ not seen on Windows, macOS or phones | `scripts/brand/make_icons.py` |
| Old identifiers renamed with old data still read: vault service, data folder, format tags, log stem, bundle and Android ids | ✅ | unit tests in `hds_credentials`, `hds_core::paths`, `hds_project::manifest`, `hds-governance` |
| Design v2 (ADR-0058): chrome follows the theme, one accent for decoration, brand blue, Settings section index, shared tokens in every workspace | ✅ | goldens regenerated and reviewed; `test/settings_page_test.dart`; `dart analyze` clean |
| Contrast of every text token pair, both themes (WCAG AA) | ✅ | `packages/design_system/test/contrast_test.dart` (11 tests) |
| Every workspace fits the minimum window, 800×560 (title bar and welcome header used to overflow) | ✅ | `test/minimum_window_test.dart` (13 tests) |
| Licence review: inventory, risk register, AGPL Berkeley DB module no longer bundled, libgit2 licence recorded | ✅ engineering review; ⏳ counsel review | `docs/legal/licence-review-2026-12-22.md` |
| Privacy notice and full threat model | ✅ | PRIVACY.md, `docs/architecture/threat-model.md` |
| RustSec audit of Cargo.lock | ✅ no vulnerabilities; 3 unsound `git2` APIs not used; 6 unmaintained crates; `saa` no longer yanked (5.6.9); `git2` 0.22 upgrade still to do (HDS-115) | `cargo audit`, TEST_REPORT.md |
| Licence notices: libgit2 `COPYING` (L3) and the RE2, Zstandard and Parquet texts inside DuckDB (L5) | ✅ engineering, 2026-12-23; ⏳ counsel review | `scripts/release/test_third_party.py`; `docs/legal/licence-review-2026-12-22.md` |

### Security scan fixes (unreleased, 2026-12-23)

The scan of 2026-12-22 (`docs/security/scan-2026-12-22.md`) found 66 findings and 22 unverified leads. F1 to F3 were fixed on 2026-12-22 (HDS-116 to HDS-118); F4 to F66 and the 22 leads were worked on in ten groups and merged into `dev`. All are fixed except F3 (cached release build, HDS-117), F43, F59 and C45, which are partly fixed. Tests ran in the local verification of 2026-12-23 (TEST_REPORT.md, 0.2.0-alpha.3), on Linux only; Windows and macOS behaviour (network shares, junctions) is covered only by tests of the path rules.

| Item | Status | Evidence |
| --- | --- | --- |
| Symbolic links, pipes and devices in shared projects; trust and schedule pins cover everything that runs (HDS-119) | ✅ Linux | ISSUE_REGISTER HDS-119 |
| Windows network paths refused before any file call (HDS-120) | ✅ Linux; ⏳ not run on Windows; pipeline SQL check not provably complete on Windows (HDS-123) | HDS-120, HDS-123 |
| SQL read the way each database reads it: SQL Studio confirmation, read-only connections, DuckDB extension and import refusal, pipeline approvals (HDS-121) | ✅ Linux; 🟡 read-only PostgreSQL function list (HDS-124) and Copy read-only gaps (HDS-126); ⏳ F17's Windows name handling not run on Windows | HDS-121 |
| Exports, connection exports, AppImage runtime, kernel sockets, Git configuration, release signing job (HDS-122) | ✅ Linux; 🟡 kernel channels on Windows (HDS-125); ⏳ release workflow change not run on GitHub | HDS-122 |
| Older fixes without tests (HDS-002 to HDS-025, HDS-051) | ✅ 13 verified; 🟡 HDS-013, HDS-022, HDS-025 partly verified | ISSUE_REGISTER |
| Behaviour changes users may notice | linked Git hooks refused, some pipeline SQL forms refused, network shares refused for pipelines and connection files, re-approval after upgrade, Python 3.11 minimum | HDS-136 to HDS-140, CHANGELOG |
| Residuals found by the reviews | open | HDS-123 to HDS-135 |

### Security review (unreleased, 2026-12-20)

A review of the whole app in five parts (TEST_REPORT.md, "Security review, parts 1–6"; ISSUE_REGISTER HDS-063 to HDS-095; `docs/architecture/security.md`): SQL statement boundaries, Git repositories from other people, notebooks and Python environments, connections, credentials and logs, content from other people, files and links, and the updater and release workflow (part 6). Open items are listed in HDS-091 and the rows marked open. The scan of 2026-12-22 and its fixes are summarised above (HDS-119 to HDS-140).

## Phases (IMPLEMENTATION_PLAN numbering)

The earlier table here used the original Phase 0 numbering and no longer matched the plan; it is replaced by this one.

| Phase | Scope | Status |
| --- | --- | --- |
| 0 | Architecture, ADRs, monorepo, governance, CI | ✅ |
| 1 | Stabilisation | ✅ suite passes on Linux (2026-12-18); Windows/macOS through CI at release |
| 2 | Shell and design system | ✅ passes 1–2 (see above) |
| 3 | SQL Studio, Data Modeler, Data Preparation | ✅ released in 0.1.0-alpha.4; later additions unreleased |
| 4 | Python and Notebook Studio | 🟡 kernels, environments, notebooks and the SDK built (unreleased, see above); the Notebook pipeline activity built (ADR-0035); bundled Python on Linux (ADR-0051), D14 on Linux (ADR-0047); not on Windows or macOS; verified on Linux only |
| 5 | Pipelines and the execution engine | 🟡 runtime library and Pipelines workspace (unreleased); more activity kinds pending |
| 6 | Background runtime and scheduler | 🟡 schedules hosted in the app, time-based and event triggers (app start, upstream completion, file arrival), the background runtime with a systemd user unit on Linux (unreleased, see above); Windows and macOS start-up adapters, installer packaging and the other event kinds not built |
| 7 | Spark and warehouse | 🟡 warehouse and Spark built (unreleased, Linux; see above); no Spark job monitor; Spark not bundled on Windows and macOS |
| 8 | Git | 🟡 source control built (unreleased, see below); GitHub against a real repository not verified; schedules can be pinned to a Git commit (ADR-0049) |
| 9 | Governance and security | 🟡 data catalogue, lineage, data-quality checks, the Data quality pipeline activity and the data-quality trigger built (unreleased, see above); the audit log built (ADR-0034, unreleased); Python kernels cut off from the network on Linux (ADR-0047) and Scenario G passes with traffic capture (unreleased); custom Python rules built (ADR-0048, unreleased) |
| 10 | Packaging | 🟡 SBOM, third-party notices and the licence check (ADR-0046); `hds-runtime` in the Linux packages; draining stops on upgrade and `SIGTERM`; packages that keep user data. Bundled Python in the Linux packages (ADR-0051). Bundled JRE and Spark in the Linux packages (ADR-0053). Not built: bundled Python, JRE and Spark on Windows and macOS; `hds-runtime` in the Windows and macOS packages; repair. Not run: clean-VM install, upgrade and uninstall tests |
| 11 | Hardening | 🟡 Built:<br>- accessibility audit on all 13 workspaces in both themes (HDS-097–099);<br>- a simulated 7-day soak of the job service;<br>- the Data Explorer benchmark (PERFORMANCE_REPORT.md);<br>- USER_GUIDE.md, INSTALLATION.md and KNOWN_ISSUES.md.<br>Not done: screen readers on real systems, a soak of a real process over real days, measurements on Windows and macOS |

Earlier product areas by their original names: the Data Explorer (CSV/TSV/Parquet/JSON/JSONL/Excel/ODS/text/images, read-only SQLite/DuckDB browsing, column filters, export) is 🟡 with Avro, ORC, Arrow IPC, PDF and ZIP pending; the Connection Manager (PostgreSQL, MySQL, MariaDB, SQLite, DuckDB) is 🟡 with SSH tunnels, proxies, data editing and import pending; mobile targets are scaffolded but never built.

## Components

| Component | Status | Tests |
| --- | --- | --- |
| hds-core (paths, logging, network policy) | ✅ | 5 |
| hds-metadata (store, migrations, connection profiles) | ✅ | 7 |
| hds-project (.hdw) | ✅ | ✓ |
| hds-credentials | ✅ OS vault, session vault, encrypted credential file, sealed exports | 11 |
| hds-connectors | ✅ P0 drivers; 🟡 no SSH/proxy | 24 (3 need servers; run in CI, and locally with `--include-ignored`) |
| hds-file-engine | ✅ for listed formats, database files, export, SQL references (`sql_refs`), read-only query check | 51 |
| hds-modeler | ✅ | 22 unit + 1 round-trip |
| hds-prep | ✅ | 8 (step kinds, SQL confinement, check, preview vs full-run equivalence, files) |
| hds-scheduler (hosted by `hds_runtime::JobService` in the app or the background runtime) | ✅ core, targets, history, event triggers (app start, upstream completion, file arrival, data quality, SQL condition, custom events, login on Linux, resume); ⏳ login on Windows and macOS | 17 unit + 11 scenarios |
| hds-service (`hds-runtime` background runtime, shared activity host, IPC, systemd user unit) | ✅ Linux; ⏳ Windows IPC and adapters, macOS adapter | 6 (IPC and systemd 3, runtime 3) |
| hds-governance (data catalogue: notes, inventory, drift, suggestions, search; lineage; data quality) | ✅ catalogue, lineage, data-quality checks, the quality activity and trigger | 11 unit + 16 integration (2 need PostgreSQL, 1 needs MySQL/MariaDB) |
| hds-git (libgit2, HTTPS transport, scanner) | ✅ | 8 unit + 5 scenarios (+1 manual HTTPS test) |
| hds-warehouse (local DuckDB warehouses) | ✅ | 3 unit + 7 scenarios (+1 ignored benchmark) |
| hds-updater | ✅ logic; 🟡 real GitHub release not yet exercised (no release published) | 35 |
| hds_bridge (FRB API; bindings generated by `flutter_rust_bridge_codegen` 2.13.0) | ✅ | 12 unit + 9 integration + via app |
| design_system (tokens v2, loading kit, bundled fonts, shared surfaces) | ✅ | 14 |
| data_grid | ✅ | 10 |
| sql_editor (highlighting, statement ranges, formatter, completion) | ✅ | 21 |
| Desktop app (Shell, Home, Explorer, SQL Studio, Notebooks, Data Preparation, Pipelines, Schedules, Data Modeler, Source Control, Connections, Warehouse, Catalogue, Settings, Update dialog) | ✅ | 183 widget, unit and golden tests, plus 16 end-to-end tests through the real engine (13 in `engine_e2e_test.dart`; two drive the Data Modeler and Data Preparation through their screens; one tours every workspace) |

## Platforms

| Platform | Build | Run | Notes |
| --- | --- | --- | --- |
| Linux x64 | ✅ local and CI | ✅ headless (Xvfb) end-to-end test in CI | The only released platform (ADR-0056): AppImage and `.deb` packaged from the bundle CI tested. The desktop draws the window frame (ADR-0057); the app sets the application id `com.handu.handuforge` and a minimum size of 800×560 |
| Windows x64 | paused | — | Not built or released for now (ADR-0056). Rust tests and the app build passed in CI on 2026-12-21; never run on hardware |
| macOS arm64/x64 | paused | — | Not built or released for now (ADR-0056). Rust tests and the app build passed in CI on 2026-12-21; never run on hardware; signing/notarization not configured |
| Android / iOS | ❌ | ❌ | Phase 8 |

No platform beyond Linux is claimed as supported until built and tested.

## Known limitations

- Deep scrolling in very large CSVs rescans from the start of the file for each page (memory stays flat; latency grows with depth). Parquet is unaffected.
- Spreadsheets show cached formula values; workbooks are read-only.
- Column profiles are not available for SQLite tables; SQLite tables export as CSV only.
- Database tables cannot be opened in the SQL console (the console does not attach database files automatically).
- The Data Explorer's SQL console has highlighting but no completion (SQL Studio has both). `SET` statements are unavailable in DuckDB sessions because the DuckDB configuration is locked (network-safety measure).
- SQL Studio: connection results export as CSV or JSON Lines, not Parquet. Statements of a script run as separate calls in one session, so they share session state but not a transaction unless the script opens one. Completion knows names only, not types; signature help knows a curated list of built-ins, plus the database's own functions on PostgreSQL.
- Connections: no SSH tunnelling or proxy support yet. Table data is preview-only (first 200 rows, no editing). PostgreSQL has no native DDL text. System schemas are hidden.
- MySQL verify-full without a CA file uses the bundled Mozilla roots (webpki), not the OS store.
- MySQL scripts are split with MySQL's own rules (backslash escapes, `#` comments, executable comments; HDS-064, HDS-121). SQL Studio's confirmation can be slow for a large MySQL statement with many versioned comments (HDS-132).
- MySQL 8 is tested only in CI (locally verified against MariaDB 10.11).
- Update source is unconfigured until `HDS_GITHUB_OWNER`, `HDS_GITHUB_REPOSITORY` and `HDS_UPDATE_PUBLIC_KEY` are set at build time.
- `.rpm`, `.msix` and `.apk` packaging are supported by the updater but not produced by the release workflow yet. On Android, in-app update checks are turned off and point to the releases page.
- The Messages panel keeps notices for the current session only; they are not saved.
- Restored tabs keep their text and targets but not results, filters, sort order or scroll position. A SQL Studio tab restored from a saved query is no longer linked to it. Restored tabs on a database connection wait until the user connects.
- Data Preparation: previews show the first rows of a step, not a random sample; after unordered steps (remove duplicates, group, join) those rows can differ between runs, though counts and full runs agree. Sources are files only. A custom SQL step or calculated column can open only the recipe's own file sources (HDS-120).
- Data Modeler: generated DDL only creates tables; changing existing tables goes through Compare with database. That diff does not detect renames (a drop plus an add), does not change primary keys, and leaves SQLite column changes for a manual table rebuild. DuckDB cannot alter tables that other tables' foreign keys refer to. MySQL `ON DELETE` rules are not imported by reverse engineering (the connector does not report them). Large models (hundreds of tables) are not yet benchmarked on the canvas.
- Without the background runtime, schedules run only while the app is open; occurrences missed while it is closed follow each trigger's missed-run policy at the next launch. In the app, scheduled SQL and Copy activities on a database connection need that connection open. In the background runtime they need the connection allowed for runs without the app, with its password in the OS vault (the encrypted credential file cannot be unlocked there). The background runtime is Linux-only for now (systemd user unit; no launchd or Windows adapter, no Windows IPC), and `hds-runtime` is not yet shipped in the installers, so Settings reports "Not included in this build" in packaged builds. Event triggers cover app start, upstream pipeline completion, file arrival and data-quality results; folders are scanned every 5 seconds (no OS file-change notifications yet), and a file counts once its size and time stay unchanged for the trigger's settle time.
- Catalogue: columns and schema changes come only from what this computer has read; another computer shows the project's notes at once but needs its own refresh, or its own connection reads, for the rest. Schema changes are recorded from the second read of an asset. Connections are read only on request, up to a limit (1,000 by default, at most 10,000), and their assets are keyed by the connection's name. Search runs in memory over the whole catalogue and was tested only with small projects. Retention periods are declared, never enforced.
- Notebooks: you choose the Python (3.11+ with ipykernel; pyarrow and pandas for the `hds` data calls) where no Python is bundled. Kernel code runs with your permissions. On Windows the kernel channels use local network ports that another account on the same computer could read (HDS-125). In offline mode, or with Block network access for Python, it is cut off from the network on Linux 6.7+ and refused elsewhere (ADR-0047). Interrupt is unavailable on Windows (HDS-041). SQL cells run only in warehouses, show at most 1,000 rows, and table outputs show 200 rows.

## Next milestones

1. Release the visual redesign (ADR-0018) with the next version, through the `dev` → `main` pull request. (0.1.0-alpha.4 was released on 2026-12-18.)
2. Phase 2 pass 2 (shared tab strip, resizable panels, open-tab persistence, golden tests) is built and tested locally, unreleased. The keyboard-only navigation test is built too, so every Phase 2 exit item is met.
3. IMPLEMENTATION_PLAN Phase 3: Data Modeler, SQL Studio and Data Preparation built (see above); the Data Modeler's diff-to-ALTER and alignment guides are built too (unreleased). The scheduler core (Phase 7 foundation) is being built alongside.
4. Data Explorer: Avro/ORC/Arrow IPC readers. Connection Manager: SSH tunnels (password/key), proxies, data editing with transactions, SQL Server driver.
5. Performance suite in `tests/performance` with recorded baselines.
