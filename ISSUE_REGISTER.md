# Issue register

_Started 2026-12-16 (Phase 0 audit of commit `91e1387`). Keep this file current: every defect gets a row, and a row is only marked **Verified** when the evidence column names a test or CI run that passed._

Status values: **Open** · **Fixed (unverified)**: code changed, tests written, not yet run · **Verified**: the named test passed in CI or locally · **Won't fix** (with reason).

## Method

- Static review of all hand-written Dart (about 6,450 lines in `apps/desktop/lib`, 1,430 in `packages/*`) and the Rust bridge and domain crates.
- Baseline from CI run [49471361204](https://github.com/hhandoo/handu-data-studio/actions/runs/49471361204). All 11 jobs pass, so there are no build or test failures to reproduce. The defects below are latent (races, leaks, error paths) and are not covered by the existing tests.
- The development machine used for this audit has no Rust, Flutter or MSVC toolchain (see [TEST_REPORT.md](TEST_REPORT.md)). Fixes are verified by CI until a local toolchain is installed.

## Product gaps (not defects)

| ID | Gap | Finding |
| --- | --- | --- |
| G-01 | Data Modeler | **No modelling code exists in the repository.** The workspace is a disabled rail item ("planned for Phase 5"), and `Workspace.modeler` routes to `HomePage` (`shell.dart`). It is unbuilt, not broken. See IMPLEMENTATION_PLAN.md, Phase 3. |
| G-02 | SQL Studio | Not built. The DuckDB console in the Data Explorer is the only SQL editor. It has highlighting, but no completion, formatting or connected-database execution UI (`executeOnConnection` exists in the engine and is never called). |
| G-03 | Notebooks, Python, Spark, pipelines, scheduler, background runtime, triggers, warehouse, Git, governance | Not started. No code, dependencies or packaging exist for any of them. |
| G-04 | Query history UI | The engine records history and exposes `queryHistory`/`deleteSavedQuery`, but no UI uses them. The README claims "query history per project". |

## Defects

Severity: **Critical** (data loss or security) · **High** (crash, hang, or wrong data shown) · **Medium** (incorrect behaviour with a workaround, leak) · **Low** (cosmetic, docs).

| ID | Sev. | Component | Defect | Root cause | Remediation | Status | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- |
| HDS-001 | High | `crates/project` | Save As (or backup) to a folder inside the project copies the project into itself until the path is too long or the disk is full. | `copy_tree` creates `dest` before walking `src`, so the walk finds `dest`, and nothing checked that `dest` lies outside the project. | `copy_to` canonicalizes both paths (`resolve_new_path` for the not-yet-existing destination) and returns `DestinationInsideProject`. | Fixed (unverified) | `project::tests::copy_into_own_folder_is_rejected` |
| HDS-002 | High | `crates/bridge` `app_info` | Every status-bar, home or settings rebuild opened a new in-memory DuckDB instance on the UI thread. | `app_info` is `#[frb(sync)]` and computed the DuckDB version on each call; the status bar rebuilds on four controllers. | Version computed once per process (`OnceLock`). | Fixed (unverified) | Covered indirectly by e2e; no direct test |
| HDS-003 | High | `packages/data_grid` | A page that failed to load was re-requested on every rebuild, in an endless request-fail loop. The error was never shown (grey cells only). | `rowAt` schedules loads as a build side effect, and there was no failed-page state. Nothing rendered `PagedGridSource.error`. | Failed pages are remembered until `retry()`/`reset()`. The grid shows an error banner with **Retry**. | Fixed (unverified) | `paged_source_test`: "a failed page is not re-requested until retry", "load errors are shown with a working Retry" |
| HDS-004 | High | Explorer tabs | Closing a tab while a query, profile or sheet load was running led to `notifyListeners` on a disposed notifier, and a `PagedGridSource` was created and leaked for the closed tab. | No closed/disposed guard on tab models. | `ExplorerTab.isClosed`, drop notifications after dispose, and early return after each `await`. | Fixed (unverified) | `app_test`: "closing a SQL console while its query runs is safe" |
| HDS-005 | High | Explorer SQL console, `bridge/api/explorer.rs` | All SQL consoles share one DuckDB session and one interrupt handle. Cancel (or close) in console B interrupts console A's query, and objects created in one console are visible in all. | A single global `AnalyticsSession` in `AppState`. | Per-console sessions keyed by tab id, with cancel scoped to its session. | Open | — |
| HDS-006 | High | Connections, credential file | "Change passphrase" accepted a single obscured entry. A typo re-encrypted the vault under an unknown passphrase, locking out every saved password. | The create flow asked twice; the change flow reused the single-entry prompt. | Shared `askNewPassphrase` (enter twice, must match), used by create and change. | Fixed (unverified) | Manual: no widget test yet |
| HDS-007 | Medium | Explorer controller | Opening the same file or database object twice quickly created two tabs and two native handles. The "Opening…" indicator cleared while the second open was still running. | The duplicate check ran before the `await`, and there was a single boolean `opening` flag. | A pending-key set: a second request for an in-flight target is ignored, and `opening` is derived from the set. | Fixed (unverified) | `app_test`: "opening the same file twice concurrently creates one tab" |
| HDS-008 | Medium | Sheet tabs | Switching sheets quickly could show the earlier sheet's data under the later sheet's tab. | No request generation in `selectSheet`. | A selection ticket: superseded responses are discarded. | Fixed (unverified) | No direct test |
| HDS-009 | Medium | Shell | The `UpdateController` listener was never removed, and the callback used `context` before checking `mounted`. | `dispose` didn't remove the listener. | Track the controller, remove the listener on dispose, and check `mounted` first. | Fixed (unverified) | Existing update-prompt test |
| HDS-010 | Medium | Shell | Ctrl+W closed an invisible Explorer tab while the user was in Connections or Settings. | Command enabled whenever the Explorer had an active tab. | Also require `workspace == explorer`. | Fixed (unverified) | No direct test |
| HDS-011 | Medium | Connection editor | 14 `TextEditingController`s, including the password field, were never disposed. | Missing `dispose`. | Added `dispose`. | Fixed (unverified) | — |
| HDS-012 | Medium | `askText` dialog | The controller holding passphrases and passwords was never disposed. | Controller created in a function, outside widget lifecycle. | Moved into a `StatefulWidget` dialog that disposes it after the close animation. | Fixed (unverified) | Existing connection tests use `askText` |
| HDS-013 | Medium | Dialogs, actions | `setState` and `AppScope.of(context)` were used after `await` without `mounted` checks (credential flow, browse buttons, open file/project). | Missing guards. | Guards added. Scope captured before `await`. | Fixed (unverified) | — |
| HDS-014 | Medium | Shell commands | `AppCommand.run` is a `VoidCallback` given async functions, so exceptions become unhandled zone errors. | Type mismatch hides futures. | `AppCommand.run` is now `FutureOr<void> Function()`, and the shell wraps every command with `guarded`, which reports sync and async failures through `app.notify`. | Fixed (unverified) | `app_test`: "guarded commands report sync and async failures instead of throwing" |
| HDS-015 | Medium | Explorer row count | `matchingRows` can be overwritten by a stale response for an earlier filter or search. | Count updated before generation check. | Pass generation through `_load`. | Open | — |
| HDS-016 | Medium | Explorer controller `dispose` | Tabs were closed without awaiting and never disposed. | — | Close, then dispose each tab, swallowing errors at shutdown. | Fixed (unverified) | — |
| HDS-017 | Medium | Database tab filter | The filter box shows empty after switching tabs while the filter still hides objects. | `TextField` without a controller initialised from `tab.filter`. | Controller seeded from tab state. | Open | — |
| HDS-018 | Medium | Connections page | A new connection is selected by assigning `ctl.selectedKey` directly, so the details panel lags. | No notifying setter. | `select(key)` method. | Open | — |
| HDS-019 | Medium | Open Data File dialog | `xlsb`, `sqlite`, `db`, `duckdb`, `md` and image types are missing from the filter, although they are supported. | Hard-coded list diverged from the engine. | Generate from the engine's supported formats. | Open | — |
| HDS-020 | Medium | Exports | Exports cannot be cancelled and hold the dataset or analytics lock, which stalls paging and console queries. | No cancel wiring during export. | Show Cancel during export, wired to existing interrupt handles. | Open | — |
| HDS-021 | Medium | `crates/connectors` | Connection passwords are `Clone` and not zeroized, although `docs/architecture/security.md` claims secrets are zeroed. | `Password` holds a plain `String`. | `Zeroizing<String>`, and correct the doc. | Open | — |
| HDS-022 | Medium | Updater (Android) | An APK offer shows "Open it…" with no action; Rust returns `Unsupported`. | Platform handoff never implemented. | Hide APK offers until implemented (mobile is Phase 8). | Open | — |
| HDS-023 | Low | Updater dialog | `exit(0)` immediately after launching an installer, without closing sessions or the project. | — | Orderly shutdown before exit. | Open | — |
| HDS-024 | Low | Connections | Overlapping health-check ticks; double-click on Connect opens two sessions. | No in-progress guards. | Guards. | Open | — |
| HDS-025 | Low | Shell (macOS) | The Network menu (Offline Mode) was missing from the native menu bar. | Menu list omitted it. | Added. | Fixed (unverified) | — |
| HDS-026 | Low | Design system | `HdsColors.lerp` snaps at t = 0.5, and `copyWith` only supports `accent`. | Incomplete `ThemeExtension`. | Full lerp/copyWith (Phase 2 design system). | Open | — |
| HDS-027 | Low | Network errors | An update-check network failure is shown as "Disabled". | Error mapped to the wrong state. | A distinct error state. | Open | — |
| HDS-028 | Low | Docs | README lists the Connection Manager as planned and omits `crates/connectors`. `overview.md` omits connections and says the UI never blocks (false before HDS-002). `project.sqlite` vs `metadata.sqlite` mismatch. Search and inference descriptions differ from code. | Docs not updated with Phase 3. | Update in this phase. | Open | — |

## Checked and found sound

- **SQL injection:** sort, filter and search inputs are validated against the schema and quoted, and tests include injection attempts (`file_engine::tabular`, `database`).
- **Panics across FFI:** `parking_lot` mutexes (no poisoning). No reachable `unwrap`/`expect` in non-test bridge paths.
- **Logging:** SQL, passwords and connection settings are not logged.
- **Mock functionality:** unsupported formats and unbuilt workspaces are labelled as planned rather than faked.
