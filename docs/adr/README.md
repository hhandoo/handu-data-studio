# Architecture decision records

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](0002-flutter-ui-with-rust-engine.md) | Flutter UI with a Rust engine | Accepted |
| [0003](0003-flutter-rust-bridge.md) | flutter_rust_bridge for FFI | Accepted |
| [0004](0004-duckdb-for-local-analytics.md) | DuckDB for file analytics | Accepted |
| [0005](0005-calamine-for-spreadsheets.md) | calamine for spreadsheets | Accepted |
| [0006](0006-sqlite-metadata-with-backup-first-migrations.md) | SQLite metadata with backup-first migrations | Accepted |
| [0007](0007-signed-github-releases-updater.md) | GitHub Releases updater with signed checksum manifests | Accepted |
| [0008](0008-local-first-network-policy.md) | Local-first operation and a central network policy | Accepted |
| [0009](0009-os-credential-vaults.md) | OS credential vaults for secrets | Accepted |
| [0010](0010-ui-architecture.md) | UI architecture: controllers, Engine interface, custom grid | Accepted |
| [0011](0011-database-connectors.md) | Database connectors behind a capability-describing abstraction | Accepted |
| [0012](0012-encrypted-credential-file.md) | Encrypted credential file as the vault fallback | Accepted |
| [0013](0013-per-console-sessions-and-persisted-layout.md) | Per-console SQL sessions and a persisted workbench layout | Accepted |
| [0014](0014-data-modeler.md) | Data Modeler: JSON model documents checked by a Rust engine | Accepted |
| [0015](0015-scheduler-core.md) | Scheduler core: wall-clock schedules, explicit DST policy, durable occurrence ledger | Accepted |
| [0016](0016-sql-studio.md) | SQL Studio: statement-by-statement runs and editor intelligence in Dart | Accepted |
| [0017](0017-data-preparation.md) | Data Preparation: JSON recipes compiled to one DuckDB query | Accepted |
| [0018](0018-enterprise-design-system.md) | Enterprise visual design: bundled fonts, dark chrome, shared surfaces | Accepted |
| [0019](0019-workbench-documents.md) | Workbench documents: shared tab strip, open-tab persistence, panel widths, golden images | Accepted |
| [0020](0020-prep-spreadsheet-and-table-sources.md) | Data Preparation reads spreadsheet sheets and database tables through session copies | Accepted |
| [0021](0021-pipeline-runtime-library.md) | Pipeline runtime library: DAG executor, snapshots and run history in runtime.sqlite | Accepted |
| [0022](0022-pipelines-workspace-and-debug-runs.md) | Pipelines workspace: project pipeline files, in-process debug runs and safe resume | Accepted |
| [0023](0023-source-control-with-git.md) | Source control: libgit2 without TLS, the app's own HTTPS transport, and a review before push | Accepted |
| [0024](0024-local-duckdb-warehouse.md) | Local warehouses: one DuckDB file per warehouse, transactional loads, and copy-based backups | Accepted |
| [0025](0025-notebooks-and-python-kernels.md) | Notebooks: Jupyter kernels over our own ZeroMQ layer, offline pip environments, trust by code fingerprint, and an SDK over stdin | Accepted |
| [0026](0026-schedules-hosted-in-the-app.md) | Schedules hosted in the app first: triggers pinned to published pipeline versions, a dispatcher with limits, and a history that explains each run | Accepted |
| [0027](0027-event-triggers.md) | Event triggers: app start, upstream pipeline completion and file arrival, detected by the job service and recorded once per event key | Accepted |
| [0028](0028-background-runtime.md) | The background runtime: a separate `hds-runtime` process that leads through the same lease, a local socket with a token, connections opened only when allowed, and a systemd user unit on Linux | Accepted |
| [0029](0029-data-catalogue.md) | The data catalogue: notes kept in the project as JSON, an inventory kept per computer, connections read only on request, and drift recorded, never acted on | Accepted |
| [0030](0030-lineage.md) | Lineage: a graph built from what the project already holds, every link labelled observed, declared or inferred, and SQL read only by a parser | Accepted |
| [0031](0031-data-quality.md) | Data quality: rules kept in the project, checks that only read, results kept per computer, custom SQL approved per computer, and examples never stored | Accepted |
| [0032](0032-data-quality-activity-and-trigger.md) | Data quality in pipelines and schedules: a Data quality activity, a data-quality event trigger that starts remediation, a loop guard, and project databases read without migration | Accepted |
| [0033](0033-app-drawn-window-frame.md) | An app-drawn window frame: no system title bar or buttons on Windows, Linux and macOS, through `window_manager`, with drag, resize and close kept, and `HDS_SYSTEM_FRAME=1` to keep the system frame | Accepted; Linux part superseded by 0057 |
| [0034](0034-audit-log.md) | A per-computer audit log in `app.sqlite`: consequential actions only, never SQL text, data or secrets; hash-chained and append-only; read, checked and exported in Settings | Accepted |
| [0035](0035-notebook-activity.md) | The Notebook pipeline activity: a trusted, fingerprint-pinned notebook run cell by cell in a fresh kernel by the engine's own client, parameters through `hds.params()`, no outputs written back | Accepted |
| [0036](0036-if-activity.md) | Branching: an If activity compares a variable or an upstream output with a constant (fixed operators, no expressions), and dependencies `when true` or `when false` choose the branch | Accepted |
| [0037](0037-execute-pipeline.md) | Execute pipeline: a child pipeline runs inside the activity through the same host; schedules embed pinned copies of children, recursively; loops are refused and nesting stops at 8 | Accepted |
| [0038](0038-foreach-until.md) | ForEach and Until run another pipeline of the project as the loop body, reusing Execute pipeline's child runs, pinning and loop checks; lists and tests are references, as for If | Accepted |
| [0039](0039-python-script-activity.md) | Python script activity: project `scripts/*.py` files trusted per fingerprint like notebooks, reviewed in the inspector, run as one cell in a fresh kernel with the `hds` SDK, pinned into schedules | Accepted |
| [0040](0040-kernel-resource-limits.md) | Kernel memory and processor-time limits: set as hard limits by a bootstrap before ipykernel starts on Unix; not enforced on Windows yet, and said so | Accepted |
| [0041](0041-warehouse-load-activity.md) | Load to warehouse activity; activities running at the same time share one open warehouse | Accepted |
| [0042](0042-maintenance-windows.md) | Maintenance windows on timed triggers: hold until the window ends (then the missed-run policy decides) or skip; DST-safe; explained in the history | Accepted |
| [0043](0043-sql-condition-trigger.md) | SQL-condition triggers: one read-only query checked every 1 min to 1 day, run when its first value becomes true or changes; only a hash of the value is kept | Accepted |
| [0044](0044-custom-event-triggers.md) | Custom-event triggers: events raised by name from the app or `hds-runtime raise-event`, recorded in the shared ledger and run once each by the leader; no new listener | Accepted |
| [0045](0045-login-and-resume-triggers.md) | Login triggers read this user's systemd-logind sessions (Linux); resume triggers notice the wall clock outrunning the monotonic clock by 90 s or more | Accepted |
| [0046](0046-sbom-notices-and-draining-upgrades.md) | SBOM, third-party notices and a licence check from one offline script; `hds-runtime` in the Linux packages; the runtime drains on `SIGTERM` and `stop --drain`; packages never touch user data | Accepted |
| [0047](0047-python-network-block.md) | Python kernels and scripts are cut off from the network in offline mode or on request: Landlock (no TCP connect, bind only the kernel ports) and a seccomp socket filter on Linux 6.7+; refused where it cannot be enforced | Accepted |
| [0048](0048-python-quality-rules.md) | Custom Python data-quality rules: `check(df)` over a warehouse table in a fresh kernel, approved per computer like custom SQL, with kernel limits and the network block | Accepted |
| [0049](0049-schedules-pinned-to-git-commits.md) | Schedules can be pinned to a Git commit: the commit's pipelines, recipes, notebooks and scripts are exported to pin the snapshot; `source_commit` is part of the content hash; runs refuse inputs that differ from the commit | Accepted |
| [0050](0050-github-sign-in-device-flow.md) | GitHub sign-in with the OAuth device flow: started by the person, a step of Git sync under the network policy, the token stored per host like a pasted one; the client id is set at build time | Accepted |
| [0051](0051-bundled-python-linux.md) | Linux packages carry the app's own Python: python-build-standalone CPython 3.12 and hash-pinned ipykernel, pandas and pyarrow, downloaded and checked at packaging time, precompiled, found next to the app | Accepted |
| [0052](0052-shared-diagram-canvas.md) | The Data Modeler and the pipeline editor share `DiagramCanvas` in `design_system`: pan/zoom, grid, fit, minimap and scene coordinates; the pipeline editor gains zoom, Fit and an overview | Accepted |
| [0053](0053-bundled-spark-local-mode.md) | Spark 4.2.1 in local mode from a bundled Temurin JRE 17, checked at packaging time: `hds.spark()`, `%%spark_sql`, `hds.spark_table`, Spark DataFrames to `hds.write`, a Spark activity; no UI, no downloads, loopback only; refused while Python is cut off from the network | Accepted |
| [0054](0054-hds-emit-custom-events.md) | `hds.emit(event)` raises custom events from notebooks (through the app, audit-logged) and from Notebook, Python and Spark activities (in `runtime.sqlite`, as raised by the pipeline's run); a trigger never starts its pipeline for an event that pipeline's own run raised | Accepted |
| [0055](0055-rename-to-handuforge.md) | The product is renamed handuFORGE, with the owner's logo: shown names, the binary (`handu_forge`) and release files (`handu-forge-…`) change; the data folder, vault id, file-format tags and log stem keep their old names so upgrades keep their data; old release names and unit markers are still read | Accepted |
| [0056](0056-linux-only-release-pipeline.md) | Linux only for now. CI runs once, on the `dev` → `main` pull request, in two jobs, and keeps its tested bundle; the release checks that CI passed on the merged pull request and packages that bundle without testing or building again; the engine is compiled once per CI run; draft-then-publish with checksums and provenance attestations | Accepted |
| [0057](0057-native-linux-frame-and-application-id.md) | Linux keeps the desktop's own window frame (one title bar on KDE Plasma, GNOME and others); one application id, `com.handu.handuforge`, for the desktop entry, Wayland `app_id`, `WM_CLASS`, bundle ids and the vault; the data folder, format tags and log stem take the new name for new data and read the old one | Accepted |
| [0058](0058-design-language-v2.md) | Design language v2: the chrome follows the theme, one accent colour for decoration, colour only for state, a section index in Settings, brand blue from the new logo, and every workspace on the shared type, colour and spacing tokens | Accepted |
| [0059](0059-content-from-others-paths-and-confined-sql.md) | Paths and SQL from shared content: one lexical local-path rule (`hds_core::local_path`) before any filesystem call, guarded project file access with no links followed (`hds_core::fs_guard`), confined DuckDB sessions with a file allowlist for recipe and DuckDB-file SQL, and a parser check before binding for those and for pipeline SQL (`check_unconfined`); known limits in HDS-123 and HDS-127 to HDS-129 | Accepted |
| [0060](0060-windows-and-macos-return.md) | Windows x64 and macOS arm64 return: one required CI job each that tests, packages and checks the installed app; unsigned; no bundled runtimes; no macOS sandbox; pipeline SQL on Windows only in known, fully checked forms (HDS-123) | Accepted |
