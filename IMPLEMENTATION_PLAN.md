# Implementation plan: Enterprise Local Data Studio

_Created 2026-12-16 after the Phase 0 audit. This is the dependency-aware roadmap from the current product (Data Explorer + Connection Manager, v0.1.0-alpha.1) to the full local data platform. Progress is tracked in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md), defects in [ISSUE_REGISTER.md](ISSUE_REGISTER.md), and test evidence in [TEST_REPORT.md](TEST_REPORT.md)._

## 1. Where we start

| Area | State at `91e1387` |
| --- | --- |
| Architecture | Single-process Flutter desktop UI + Rust engine through flutter_rust_bridge (ADR-0002/0003). No server, no background process. |
| Working | Projects (`.hdw`), Data Explorer (files, database files, filters, profiling, export, DuckDB console), Connection Manager (PostgreSQL, MySQL, MariaDB, SQLite, DuckDB; TLS; OS vault and encrypted credential file), signed updater, settings, offline mode. |
| Not present | Data Modeler, SQL Studio, notebooks, Python, Spark, pipelines, scheduler, background runtime, triggers, warehouse, Git, catalogue, lineage, quality. |
| Quality | CI green on Linux, Windows and macOS (Rust tests, clippy, MSRV, Flutter analyze and test, connector tests against real servers, release builds). 28 latent defects found by audit; 15 fixed in Phase 1 pass 1, the rest in pass 2 (0.1.0-alpha.3, verified locally 2026-12-18). |
| Packaging | Inno Setup (Windows), AppImage/deb scripts (Linux), DMG script (macOS); unsigned, no services. |

The scope requested in the master brief is a multi-quarter programme, not a single change. This plan orders it so that every phase ends with a shippable, tested checkpoint and nothing is shown in the UI before it works.

## 2. Architecture decisions

Each decision gets an ADR in `docs/adr/` when its phase starts. Rejected alternatives are listed so they are not re-litigated.

| # | Decision | Rationale | Rejected |
| --- | --- | --- | --- |
| D1 | **Keep Flutter + Rust.** Build the modeler and pipeline canvases with Flutter `CustomPainter` + `InteractiveViewer`, and the code editor on the existing `sql_editor` package (evaluate `re_editor` for folding and large files). | The stack works and is green on three OSes, with about 16k lines of tested code. The UI is native-rendered and needs no browser engine. Data stays in Rust. | Tauri/Electron + React: a full rewrite with no functional gain, plus a second runtime to bundle. |
| D2 | **A separate background runtime process `hds-runtime`** (new crate `crates/runtime`, Rust binary). It owns the scheduler, trigger engine, job queue, workers and execution history. The UI is a client. | Required for headless scheduling, survival when the UI closes, and OS-level startup. Rust shares the existing domain crates. | Scheduling inside the UI process (dies with the window), or one engine per OS. |
| D3 | **Local IPC:** a named pipe (Windows, with an ACL for the installing user and the service SID) or a Unix domain socket (0600, in the runtime's state dir), carrying JSON-RPC 2.0 with a per-install token. **No TCP listener by default.** The CLI (`hds`) uses the same IPC. | Authenticated, local-only, no port exposure. | Loopback HTTP (only as an opt-in for the "local API trigger", token-authenticated). |
| D4 | **Runtime metadata in `runtime.sqlite`** (WAL, `busy_timeout`, `BEGIN IMMEDIATE` for writes), using the existing backup-first migration engine. **Scheduler lease row** with a heartbeat prevents two dispatchers. The **occurrence ledger** has `UNIQUE(trigger_id, occurrence_key)`; occurrence and execution request are inserted in one transaction. | Crash-safe and deduplicated: a crash between detection and enqueue loses nothing and duplicates nothing. | In-memory timers as the source of truth; frontend storage. |
| D5 | **Scheduling core** is pure Rust with an **injectable `Clock`**: `croner` for cron parsing, `chrono-tz` for zones, explicit DST policy (skip or run-once for gaps; first or both for folds), and wall clock for occurrences with monotonic clock for durations. Missed-run reconciliation computes occurrences between the persisted `last_evaluated_at` and now. | Deterministic tests for every trigger type, DST and clock jumps. | Polling "does cron match this minute?". |
| D6 | **OS service adapters** behind one trait: Windows SCM (`windows-service` crate), with a Task Scheduler per-user fallback; macOS `launchd` (LaunchAgent default, LaunchDaemon opt-in, registered via `SMAppService`); Linux systemd (user unit default with optional lingering, system unit from .deb/.rpm). Boot identity: Windows boot time from `GetTickCount64` + last boot event; macOS `kern.boottime`; Linux `/proc/sys/kernel/random/boot_id`. | Native, supported mechanisms. Honest per-mode reporting (system, user-login, manual). | Bypassing approval dialogs or running notebooks as root/SYSTEM. |
| D7 | **Embedded Python:** `python-build-standalone` CPython 3.12 per target, with a **read-only base environment** built at package time from a pinned, hashed lock file. Project environments are created with bundled **`uv`** (`uv venv` + `uv pip install --offline --find-links <wheelhouse>`). The network index is disabled unless the user authorises it. | Relocatable, reproducible and offline. `uv` is a single static binary (MIT/Apache). | Conda (size, licensing), pip-only (slow, weaker resolver), relying on system Python. |
| D8 | **Notebooks are real Jupyter:** `.ipynb` (nbformat 4.5) as the storage format; each kernel is an `ipykernel` process in the selected environment. The Rust side speaks the Jupyter messaging protocol over ZeroMQ on loopback with HMAC-signed messages (`jupyter-protocol`/`runtimelib` crates, as used by Zed; or `zeromq` + our own message layer). **Headless runs** use `nbclient` (via a small Python runner script) in a fresh kernel, with Papermill-style parameter-cell injection. | A proven protocol, every library's display hooks work, and the files are interoperable. | A home-grown REPL protocol; exposing a Jupyter Server. |
| D9 | **Rich output rendering** in Flutter: text, errors, images (PNG/SVG), Markdown, and tables (`application/vnd.dataresource+json`, or pandas HTML parsed into the existing grid). **HTML/JS outputs are not executed**; Plotly is rendered via static image export (`kaleido`) or a sandboxed offline webview only after review. | No CDN, no active content from imported notebooks. | An embedded browser running arbitrary output JS. |
| D10 | **Spark:** a bundled Eclipse Temurin JRE 17 (GPLv2 + Classpath Exception) and Apache Spark 3.5.x (`pyspark` from the same release) in `local[N]` mode. It starts lazily through the notebook SDK (`hds.spark()`) or the Spark activity. Spark UI bound to 127.0.0.1 or disabled; no Ivy/Maven resolution (`spark.jars.ivy` pointed at an empty dir and packages pre-bundled); temp dirs under the runtime's managed scratch. | Real Spark, offline, with no cluster. | Remote clusters; downloading jars at runtime. |
| D11 | **Warehouse:** a DuckDB database per warehouse (managed tables, views, schemas), plus registered external Parquet datasets. **The runtime is the single writer**; readers use read-only connections or snapshots. Spark and Python exchange data through Parquet staged in the warehouse's storage, then commit with a DuckDB transaction. Delta/Iceberg are deferred: the DuckDB extensions would have to be statically linked because runtime extension loading is locked (network policy). | One transactional engine already embedded and tested; no concurrent multi-engine writers. | Delta Lake via delta-rs from day one (adds a second table format and engine coordination). |
| D12 | **Git:** the `git2` crate (vendored libgit2, GPLv2 with linking exception) for status, stage, commit, branch, merge, stash, fetch and push over HTTPS/SSH; credentials in the OS vault. The **cell-level notebook diff** is implemented in Rust over parsed nbformat, so the UI needs no Python; nbdime is optional for 3-way merges. Hooks are never executed (libgit2 does not run hooks). Pre-commit/pre-push scanner for prohibited paths and secret patterns. | No Git install needed, and hooks can't run, which is exactly the trust posture required. | Bundling `git.exe` (size, hook execution); gitoxide (push/merge incomplete today). |
| D13 | **Untrusted code policy:** imported or cloned notebooks, pipelines and scripts are marked untrusted until the user reviews them. Production jobs run **immutable snapshots** (content hash + optional Git commit), never the working copy. | Required by the brief, and the only safe default. | — |
| D14 | **Worker isolation:** each notebook, Python or Spark execution runs in a child process under the runtime's least-privileged identity, with OS job limits (Windows Job Objects, `setrlimit`/cgroups v2 on Linux, `posix_spawn` limits on macOS). Strict offline profile: Windows Filtering Platform rule per worker (Windows), cgroup-bpf/nftables owner match (Linux), and a sandbox profile (macOS). **Where enforcement is unavailable, the UI says so and strict-offline jobs refuse to run.** | Python can always open sockets; an application toggle is not security. | Claiming isolation from import hooks. |

  - **Progress (unreleased, 2026-12-21):** on Linux 6.7+, kernels in offline mode or with the block on run under Landlock (no TCP connect, bind only the kernel ports) and a seccomp socket filter, both inherited by child processes. Elsewhere they are refused (ADR-0047). Windows Filtering Platform and macOS sandbox adapters are not built.
| D15 | **Installers:** Windows Inno Setup (exists), extended with optional service registration and the runtime bundles; macOS signed/notarised `.app` in a DMG with `SMAppService` registration; Linux `.deb`/`.rpm` with systemd units, plus an AppImage documented as user-service-only. Separate x64 and arm64 artifacts. | Native installers and honest startup modes. | One "universal" installer. |

**Size budget.** The brief requires bundling Python + scientific stack (~500–800 MB installed), a JRE (~50 MB), Spark (~350 MB) and Git. Expect **0.9–1.4 GB installers** per platform. Phase 10 measures the real numbers; an optional "core" installer without Spark is worth considering.

## 3. Phases

Each phase ends with: CI green on all three OSes, new tests passing, docs updated, and DEVELOPMENT_STATUS.md showing what was verified and what wasn't.

### Phase 1: Stabilisation (code complete; suite passes on Linux, 2026-12-18)
- Pass 1 (0.1.0-alpha.2): HDS-001…004, 006…014, 016, 025.
- Pass 2 (0.1.0-alpha.3): HDS-005 (per-console DuckDB sessions), 015, 017…024, 026, 028, and HDS-029 found during Phase 2. HDS-027 was investigated and is not a defect.
- **Exit:** register has no Open High or Medium defects (met in code; each row stays "Fixed (unverified)" until CI passes); tests cover each fix (not yet for HDS-002, 006, 008, 010, 011, 012, 013, 015, 016, 017, 018, 020, 021, 022, 024).

### Phase 2: Shell and design system modernisation
- Design tokens v2 (neutral palette, type scale, elevation, motion with reduced-motion support), complete `HdsColors.lerp`/`copyWith`.
- Workbench shell: grouped primary navigation (the information architecture in the brief, showing only workspaces that work), contextual explorer, **multi-document tab strip shared by all workspaces**, resizable inspector, collapsible output panel, command palette (exists), notification centre, and a status bar with real indicators.
- Persisted layout: open tabs, panel sizes and theme in `app.sqlite`.
- Loading-state kit: skeletons, button busy states, determinate and indeterminate progress, long-operation panel (stage, elapsed time, cancel).
- **Exit:** golden tests for light and dark themes; keyboard-only navigation test; no layout overflow at 1280×720 or 3840×2160.

**Progress (0.1.0-alpha.3, pass 1):** tokens v2 (type scale, radii, motion with reduced-motion support, elevation) and full `HdsColors.lerp`/`copyWith`; grouped, collapsible navigation that lists only working workspaces; Messages panel backed by a session notification centre, with an unread badge, a status bar indicator and Ctrl+J; sidebar toggle (Ctrl+B); persisted layout (sidebar, Messages panel open and height, Explorer file panel width, last workspace) in `app.sqlite` preferences; the loading kit, used for SQL console runs and column profiling; overflow tests at 1280×720 and 3840×2160; keyboard shortcut tests. **Pass 2 (unreleased, 2026-12-19, ADR-0019):**
- a shared document tab strip for the Explorer and SQL Studio (the Data Modeler and Data Preparation stay single-document, with autosave);
- open-tab persistence that never connects on restore;
- resizable, persisted SQL library, modeler inspector and prep step list;
- golden tests in light and dark, run on Linux.

**Exit met (unreleased, 2026-12-19):** the keyboard-only navigation test passes, alongside the goldens and the overflow checks.

### Phase 3: Core data engineering (SQL Studio + Data Modeler + Data Preparation)
- **SQL Studio:** multi-tab editor against any open connection or local DuckDB; schema-aware completion (from connector metadata); formatter; run selection or statement; cancel; multiple result sets in the existing virtualised grid; history and saved queries UI (G-04); export; `EXPLAIN` where supported.
- **Data Modeler (G-01):** model document stored in the project (`models/*.hdm.json`, versioned schema), with entities, attributes, keys, relationships (1:1, 1:N, M:N with bridge generation), logical and physical views, fact, dimension and bridge stereotypes, and calculated columns. Canvas with pan and zoom, minimap, multi-select, snap and alignment guides, auto-layout (layered/Sugiyama), undo and redo (command stack), and autosave. **Reverse engineering** from connector metadata (tables, PK/FK). **Forward engineering:** dialect-specific DDL preview and diff-to-ALTER, applied only after explicit confirmation on non-read-only connections. Relationship suggestions from naming and type heuristics, labelled as suggestions.
- **Data Preparation:** a step-based recipe (JSON) compiled to DuckDB SQL; bounded previews using the same SQL with `LIMIT`; the step list with undo and redo.
  - **Progress (unreleased, 2026-12-18):** built (ADR-0017, `docs/architecture/data-prep.md`). The exit test `previews_match_full_runs_at_every_step` passes. Excel-sheet and database-table sources were added on 2026-12-19 (ADR-0020). Python and Spark steps come in Phases 4–5.
- **Exit:** modeler round trip test (reverse-engineer a SQLite schema, edit, generate DDL, apply to a scratch DB, re-reverse, then compare); preview vs full-run equivalence tests for recipes.
  - **Progress (unreleased, 2026-12-19):** both exit tests pass. Diff-to-ALTER (`tests/migrate.rs`, verified on SQLite, DuckDB, PostgreSQL 16 and MariaDB) and alignment guides are built.
  - Export of connection results and signature help are built too.
  - Excel-sheet and database-table sources for recipes are built (ADR-0020). **Phase 3 is complete** (unreleased).

### Phase 4: Python and Notebook Studio
- Packaging spike first: build the `python-build-standalone` + wheelhouse for Windows x64 in CI and measure size. **This gates the phase.**
- Kernel manager in Rust (D8): start, interrupt, restart, shutdown, heartbeat, crash recovery, and per-kernel resource limits.
- Notebook editor: cells (Python, SQL via DuckDB or a connection, Markdown, raw), run controls, execution counters and timing, output rendering (D9), outline, and autosave to `.ipynb`.
- Environment manager UI over `uv` (D7): list packages, create, duplicate, import requirements or wheels offline, export lock files.
- `hds` Python SDK (`hds.connection(name)`, `hds.table(name)`, `hds.write(df, name)`, `hds.params()`, `hds.secret(name)` as a redacted handle, `hds.emit(event)`, `hds.output(**values)`).
- **Exit:** the notebook scenarios in the brief (items 1–12 and 21), run in CI against the real bundled Python on all three OSes.
  - **Progress (unreleased, 2026-12-19):** the kernel manager, offline environments, notebook files with trust, the `hds` SDK (`table`, `sql`, `write`, `params`, `output`) and the Notebooks workspace are built (ADR-0025, `docs/architecture/notebooks.md`). They are tested on Linux with a separately installed Python 3.13, including an end-to-end run with a real kernel. Environments use pip in offline mode instead of uv (deviation from D7, see the ADR). Headless runs are built as the Notebook pipeline activity (ADR-0035): the engine's own kernel client runs a trusted, fingerprint-pinned notebook in a fresh kernel, with parameters through `hds.params()` instead of `nbclient` and an injected cell (deviation from D8). Kernel memory and processor-time limits are built for Unix and tested on Linux (ADR-0040). Bundled Python is built for Linux packages (ADR-0051, 2026-12-21: 106 MB compressed). Not built: bundled Python on Windows and macOS, kernel limits on Windows (Job Objects), `hds.connection`/`secret` (`hds.emit` is built, ADR-0054), SQL cells on connections, an outline, environment duplication, and interrupt on Windows. The exit (bundled Python on three OSes in CI) is not met.

### Phase 5: Pipelines and the unified execution engine
- `crates/runtime` (D2–D4) as a library first, hosted in-process for debug runs, with the same code later run by the service.
- DAG engine: activities, dependency conditions (success, failure, completion, skipped), parallel branches, retries with backoff, timeouts, cancellation, checkpoints, and immutable published snapshots.
- Activity library, in order: SQL, Copy (connection to warehouse/file), Notebook, Python script, data quality checks, control flow (If, ForEach, Until, Wait, variables, Execute pipeline).
- Pipeline canvas (shared canvas package with the modeler), validation, debug run, run monitor with a Gantt timeline.
- **Exit:** Scenario A in the brief runs end to end in CI with SQLite and PostgreSQL sources.
  - **Progress (unreleased, 2026-12-19):** `crates/runtime` is built as a library (ADR-0021, `docs/architecture/pipelines.md`). It has pipeline documents, validation, the DAG executor (conditions, parallel branches, retries with backoff, timeouts, cancellation, resume), published snapshots and run history in `runtime.sqlite`. The Pipelines workspace is built (ADR-0022): project pipeline files, a canvas, an inspector, debug runs in the app through an activity host for SQL, Copy and Run recipe, safe resume, and a run monitor with a timeline. Since built: the Data quality activity (ADR-0032), the Notebook activity (ADR-0035) the If activity with true/false branches (ADR-0036) and Execute pipeline with children pinned into schedules (ADR-0037), and ForEach and Until with another pipeline as the loop body (ADR-0038). The Python script activity is built (ADR-0039). The Load to warehouse activity is built (ADR-0041) and **the Scenario A exit test passes** locally with SQLite and PostgreSQL sources (`crates/service/tests/scenario_a.rs`, 2026-12-20; not yet run in CI, which is paused by the owner). Drag-to-connect on the canvas is built (2026-12-20). The canvas is shared with the modeler (ADR-0052, 2026-12-21): zoom, Fit and an overview map in the pipeline editor.

### Phase 6: Background runtime and scheduler
- `hds-runtime` binary + IPC (D3), OS adapters (D6), startup settings UI that shows the **actual** mode.
- Triggers in priority order: manual, one-time, recurring/cron, fixed interval, tumbling window (with backfill), system startup, runtime and app startup, resume, user login, upstream completion, file arrival (notify + reconciliation scan + stability check), SQL condition, warehouse update, custom event, local API/CLI. Then SQL change detection (watermark/CDC where supported), readiness conditions, data-quality events, Git events, continuous runs.
- Missed-run policies, catch-up limits, maintenance windows, and concurrency limits at job, trigger and global level.
- Scheduler Studio: inventory, wizard, calendar, and "why did or didn't this run" diagnostics from the occurrence ledger.
- **Exit:** deterministic scheduler test suite (injected clock) covering every trigger, DST and clock jumps; on-hardware Scenario C and D per OS, recorded in TEST_REPORT.md.
  - **Progress (unreleased, 2026-12-20):** schedules are hosted in the app (ADR-0026, `docs/architecture/scheduler.md`). This covers time-based triggers (interval, daily/weekdays/weekly, cron in a time zone, once, tumbling windows), each pinned to a published pipeline version. It also covers missed-run policies, global and per-trigger concurrency limits, run now, turning triggers on and off, removal that keeps history, recovery after a stop, and the Schedules page with an editor, a preview and a "why did or didn't this run" history. Event triggers followed (ADR-0027): app start, upstream pipeline completion (succeeded, failed or either, with loops refused) and file arrival (a reconciliation scan every 5 s with a settle time; files already there are noted, not run), each recorded once per event key in the same ledger. The background runtime followed (ADR-0028): the `hds-runtime` binary hosts the same job service with the app closed, leads through the same lease while the app defers to it, and answers on a Unix socket (0600, per-start token, JSON-RPC 2.0). It opens only the connections the user allowed, with OS-vault passwords. It is started by a systemd user unit on Linux, and Settings shows the mode systemd reports. Runs record their host process, so neither process ends the other's live runs. Still to build: the Windows named pipe and service/Task Scheduler adapter, the macOS launchd adapter, shipping `hds-runtime` in the installers (Phase 10), OS file-change notifications, login triggers on Windows and macOS, and Scenarios C and D on hardware. Maintenance windows (ADR-0042), a 7-day calendar, SQL-condition triggers (ADR-0043) custom-event triggers raised from the app or `hds-runtime raise-event` (ADR-0044), and login (Linux) and resume triggers (ADR-0045) are built (2026-12-21).

### Phase 7: Spark and warehouse
- Bundled JRE + Spark (D10), `hds.spark()` session manager, Spark SQL cells, Spark activity, and job monitoring via the local status REST API on 127.0.0.1.
- Warehouse (D11): explorer, managed and external tables, incremental and merge loads, SCD2 helper, backup and restore, storage usage.
- **Exit:** Scenario B (Spark parts) and A (warehouse parts); measured benchmarks in PERFORMANCE_REPORT.md.
  - **Progress (unreleased, 2026-12-19):** the warehouse is built (ADR-0024, `docs/architecture/warehouse.md`), with the Scenario A warehouse parts in `crates/warehouse/tests/scenario.rs` and measured timings in PERFORMANCE_REPORT.md. Spark is built (ADR-0053, 2026-12-21), as follows:
    - Spark 4.2.1, not 3.5, because 3.5 does not run on the bundled Python 3.12; the bundled Temurin JRE 17 is as planned;
    - `hds.spark()`, `%%spark_sql` cells, `hds.spark_table` and Spark DataFrames in `hds.write` (Parquet exchange with the warehouse);
    - a Spark activity;
    - measured timings in PERFORMANCE_REPORT.md.

    Not built: job monitoring through Spark's status API (the web UI is off), and Windows and macOS bundles.

### Phase 8: Git and GitHub
- Source Control panel over `git2` (D12), a notebook-aware diff, stash, branches, and merge with conflict UI.
- Optional GitHub: OAuth device flow or a token in the vault; push and pull are always user-initiated; the transmission review lists files and scanner results.
- Jobs pinned to commits.
- **Exit:** Scenario E against a local bare repository in CI; GitHub against a test repository, run manually.
  - **Progress (unreleased, 2026-12-19):** built (ADR-0023, `docs/architecture/source-control.md`). Scenario E passes against a local bare repository (`crates/git/tests/scenario.rs`, run locally, not yet in CI). The HTTPS transport passed against a local TLS `git-http-backend`; GitHub against a test repository has not been run. A token in the vault is built; the OAuth device flow is built (ADR-0050, 2026-12-21) and needs an OAuth app client id in release builds. Schedules pinned to a Git commit are built (ADR-0049, 2026-12-21).

### Phase 9: Governance and security
- Catalogue (built from the warehouse, connections and pipelines), lineage from declared activity inputs and outputs (verified vs inferred), quality rules and scorecards, audit log, and worker network enforcement (D14).
- **Exit:** Scenario G with traffic capture (offline verification).
  - **Progress (unreleased, 2026-12-21):** `scripts/scenario_g.sh` runs `crates/bridge/tests/scenario_g.rs` in a network namespace with only loopback, under `strace`, and passes. With offline mode on, nothing tried to leave the computer. With offline mode off, only failed DNS lookups were tried, and the app kept working. Spark is refused in offline mode (ADR-0053), so it cannot reach the network there. The scheduler in the app stands in for the background runtime process.
  - **Progress (unreleased, 2026-12-20):** the data catalogue is built (ADR-0029, `docs/architecture/catalog.md`). What people say about assets (descriptions, owners, classifications, sensitivity, tags, glossary terms, column notes, declared retention) is kept in the project's `catalog/` folder as versioned JSON. What this computer found (assets, columns, schema changes) is kept in the project database, read from the project's files and the local warehouses on refresh, and from a connection only when the person asks, through a session they opened. Sensitivity is suggested from column names and applied only when accepted; schema drift is recorded and reviewed, never acted on. Lineage is built (ADR-0030, `docs/architecture/lineage.md`): a graph built from what the project holds (warehouse loads, views and external tables, pipeline activities and their recent runs, recipes, data models, notebook `hds` calls, and links declared in the catalogue), each link labelled observed, declared or inferred, with column flows only where a single SELECT makes them certain, and gaps shown as notes. Data-quality checks are built (ADR-0031, `docs/architecture/quality.md`): rules kept in the project's `catalog/quality.json`, 13 checks that only read (nulls, uniqueness, duplicates, type, range, allowed values, pattern, references, freshness, schema, row count, reconciliation, custom SQL approved per computer), thresholds and warning or failure severity, results, scorecards, trends and history kept per computer, and failing-row examples kept in memory only and masked by the catalogue's sensitive-data flags. Data quality reaches pipelines and schedules (ADR-0032): a Data quality activity that fails a run when rules do not hold, and a data-quality event trigger that starts a remediation pipeline, with a loop guard so remediation that re-checks does not start itself again. The audit log is built (ADR-0034): a per-computer, append-only, hash-chained record of consequential actions in `app.sqlite`, with no SQL text, data or secrets, read, checked and exported in Settings. Remediation notebooks work through the Notebook activity (ADR-0035). Still to build: custom Python rules, worker network enforcement (D14), and Scenario G.

### Phase 10: Packaging
- Per-OS, per-arch installers with all runtimes, service registration, repair, upgrade with job drain, uninstall that keeps data, SBOM (CycloneDX via `cargo-cyclonedx` + pip-licenses + bundled-binary inventory), and third-party notices.
- **Exit:** clean-VM install, upgrade and uninstall tests per OS.
  - **Progress (unreleased, 2026-12-21, ADR-0046):** built:
    - the SBOM (CycloneDX 1.5, from `scripts/release/third_party.py` instead of `cargo-cyclonedx`, which is not installed), third-party notices and a licence check in CI and the release;
    - `hds-runtime` in the Linux packages;
    - draining stops on `SIGTERM`, `stop --drain` and the `.deb` prerm;
    - packages that neither create nor remove user data.

    Since built: the Python bundle (ADR-0051) and the JRE and Spark bundle (ADR-0053), both Linux only. Not built: those bundles on Windows and macOS, `pip-licenses`, `hds-runtime` in the Windows and macOS packages, repair. Not run: the clean-VM tests.

### Phase 11: Hardening
- Performance suite, accessibility audit, soak tests of the runtime (7-day scheduled workload), and documentation (USER_GUIDE, INSTALLATION, KNOWN_ISSUES).
  - **Progress (unreleased, 2026-12-21):** built:
    - the accessibility audit test on all workspaces (HDS-097 to 099 fixed);
    - a 7-day scheduled workload on a simulated clock (`crates/runtime/tests/soak.rs`);
    - the Data Explorer benchmark;
    - the three documents.

    Not done: a soak of a real process over seven real days, and screen readers on real systems.

## 4. Dependencies between phases

```
1 Stabilise → 2 Shell → 3 SQL/Modeler/Prep ─┐
                         4 Python/Notebooks ─┼→ 5 Pipelines/Engine → 6 Runtime/Scheduler → 7 Spark/Warehouse
                                             │                                            ↘
                                             └──────────────→ 8 Git ─────────────────────→ 9 Governance → 10 Packaging → 11 Hardening
```

Phases 3 and 4 can proceed in parallel once Phase 2's tab and panel framework exists. The Phase 4 packaging spike should start as early as possible because bundle size and code-signing constraints shape Phases 7 and 10.

## 5. Risks

| Risk | Mitigation |
| --- | --- |
| Bundle size (~1 GB+) and notarisation of many native Python and JVM binaries on macOS | Early CI spike (Phase 4). Sign every Mach-O in the bundle; consider a "core" edition without Spark. |
| Per-worker network enforcement differs widely by OS | Report the actual enforcement level per OS; strict-offline jobs refuse to run where it can't be enforced (D14). |
| Windows services cannot reach user-scoped credentials or mapped drives | Unattended credentials provisioned to a service-scoped vault entry; jobs needing user resources wait in a "blocked: requires user session" state. |
| Spark on Windows needs `winutils`-free operation | Use Spark's local filesystem without Hadoop native libs; test in CI on Windows. |
| No local toolchain on the current dev machine | Install Rust (MSVC), Flutter and the VS Build Tools, or rely on CI per push (see TEST_REPORT.md). |
