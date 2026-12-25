# Test report

Only results that were actually observed are recorded here. A change is not "verified" until a row below names the run that passed.

## Baseline: commit `91e1387` (2026-12-15)

Source: GitHub Actions CI run [49471361204](https://github.com/hhandoo/handu-forge/actions/runs/49471361204) on branch `claude/serene-mendel-u9h5ba` (the same commit also passed on `main`, run 49471364496, and the Release workflow passed, run 49471364531).

| Job | Result | Duration |
| --- | --- | --- |
| Rust format & clippy (`-D warnings`) | pass | 13 min |
| Rust tests, ubuntu-24.04 | pass | 15 min |
| Rust tests, windows-latest | pass | 20 min |
| Rust tests, macos-latest | pass | 16 min |
| Rust MSRV 1.89 (`cargo check`) | pass | 14 min |
| Database connectors against real servers (PostgreSQL 16 TLS, MySQL 8.4, MariaDB 11.4) | pass | 17 min |
| Flutter analyze & test (3 packages + app) | pass | 3 min |
| Version consistency | pass | <1 min |
| Build desktop, ubuntu-24.04 (+ end-to-end tests under Xvfb) | pass | 42 min |
| Build desktop, windows-latest | pass | 30 min |
| Build desktop, macos-latest | pass | 42 min |

The previous commit (`f1394aa`) failed CI and Release on macOS linking; `91e1387` fixed it. Two Dependabot branches (`actions/checkout-7`, `dtolnay/rust-toolchain-1.120`) currently fail CI and are not merged.

**Not covered by the baseline:** running the built apps on Windows or macOS hardware; installers; any feature that doesn't exist yet (see ISSUE_REGISTER.md, product gaps).

## Local environment (2026-12-16)

The Windows 11 development machine now has Rust 1.100.1 (MSVC, with rustfmt and clippy) and Visual Studio Build Tools 2022.

- **Flutter:** the installed SDK at `C:\Flutter` is 3.29.2 (Dart 3.7). It can't build this project, which needs Flutter ≥ 3.50 and Dart ≥ 3.14, and its startup script currently fails. Dart formatting, analysis and tests can't run locally.
- **Rust builds:** these could not run from the agent's sandboxed shell, because build-script executables are blocked with os error 6. Rust compilation and tests are left to CI.
- **Pushing:** pushes from this machine are blocked by a system Git hook (`C:\ProgramData\GitGuard`) for public repositories. Commits are carried to another machine as a git bundle and pushed from there.

Observed locally:

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` (after pass 1 + pass 2 edits, release 0.1.0-alpha.2) | pass |

## Phase 1, passes 1 and 2: release 0.1.0-alpha.2 (2026-12-16)

Changes for HDS-001…004, 006…014, 016, 025. **Status: not yet run in CI.** Verification happens through the CI and Release workflows when the commits reach GitHub, plus a manual smoke test of the published installers (see CHANGELOG 0.1.0-alpha.2, "Testing this release").

New or changed tests that must pass:

| Test | Covers |
| --- | --- |
| `crates/project`: `project::tests::copy_into_own_folder_is_rejected` | HDS-001 |
| `packages/data_grid`: "a failed page is not re-requested until retry" | HDS-003 |
| `packages/data_grid`: "load errors are shown with a working Retry" | HDS-003 |
| `apps/desktop`: "closing a SQL console while its query runs is safe" | HDS-004 |
| `apps/desktop`: "opening the same file twice concurrently creates one tab" | HDS-007 |
| `apps/desktop`: "guarded commands report sync and async failures instead of throwing" | HDS-014 |
| All existing tests (regressions) | — |

Rust formatting is confirmed locally. Dart formatting was written by hand to match `dart format -l 140`; CI's format check will confirm it. Note that the Release workflow gates only on `cargo test` and a successful `flutter build`. The Dart tests and format checks run in the CI workflow, so a release can publish while CI is red. Check both.

## Phase 1 pass 2 and Phase 2 pass 1: release 0.1.0-alpha.3 (2026-12-16)

Changes for HDS-005, 015, 017…024, 026, 028, 029, and the Phase 2 shell and design-system work. **Status: not yet run in CI.** Nothing in this release has been compiled or executed. The Rust code wasn't compiled, the Flutter app wasn't built, and no Dart or Rust test was run.

Observed locally:

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| Every changed or new Dart file parses (Dart 3.7 `dart format --output=none`, used only as a syntax check because its tall-style rules differ from the CI formatter) | pass |
| No changed Dart line exceeds 140 columns, apart from one string literal in `connections_page.dart` that existed before this release | pass |

**Hand-edited bridge bindings.** `flutter_rust_bridge_codegen` isn't installed, and installing software on this machine isn't permitted. So the generated files (`crates/bridge/src/frb_generated.rs` and `apps/desktop/lib/src/rust/frb_generated.dart`, plus `rust/api/explorer.dart` and `rust/api/app.dart`) were edited by hand. The edits change the signatures of `run_sql`, `export_sql` and `cancel_sql` (new leading `session: i64`) and add `close_sql_session` (funcId 85), `get_ui_layout` (86) and `set_ui_layout` (87). The content hash is unchanged on both sides. Running the codegen on a machine that has it should give an equivalent result; if CI or the app reports a binding mismatch, regenerate first.

New or changed tests that must pass:

| Test | Covers |
| --- | --- |
| `crates/bridge` `state::tests::sql_sessions_are_isolated` | HDS-005 |
| `crates/bridge` `state::tests::cancelling_one_console_leaves_the_others_running` | HDS-005 |
| `crates/bridge` `state::tests::closing_a_console_drops_its_session` | HDS-005 |
| `apps/desktop` "each SQL console has its own engine session" | HDS-005 |
| `crates/bridge` `api::explorer::tests::open_dialog_filter_matches_the_engine` | HDS-019 |
| `crates/file_engine` `format::tests::viewable_extensions_open_in_a_viewer` | HDS-019 |
| `packages/design_system` "HdsColors copyWith and lerp interpolate every field" | HDS-026 |
| `packages/design_system` "HdsMotion drops durations when animations are disabled" | Phase 2 tokens |
| `packages/design_system` "ResizableSplit can size the second pane" | Phase 2 Messages panel |
| `packages/design_system` "BusyButton…", "HdsProgress…", "LongOperationPanel shows elapsed time and cancels" | Phase 2 loading kit |
| `apps/desktop` `shell_test.dart`: LayoutPrefs round trip and malformed input, NotificationCentre | Phase 2 layout, notifications |
| `apps/desktop` "notices are kept in the Messages panel" | Phase 2 notification centre, Ctrl+J |
| `apps/desktop` "the sidebar collapses, and the layout is restored on the next launch" | Phase 2 navigation and persisted layout; HDS-029 |
| `apps/desktop` "keyboard shortcuts switch workspaces and toggle the sidebar" | Phase 2 keyboard navigation |
| `apps/desktop` "every workspace lays out without overflow at 1280x720" and "…3840x2160" | Phase 2 exit criterion |
| `apps/desktop` "prepareForExit releases tabs, sessions and the project" | HDS-023 |
| `apps/desktop` "closing a SQL console while its query runs is safe" (now also checks the running panel) | HDS-004, loading kit |
| All existing tests (regressions), including the SQL export test that now records the session id | — |

**Not covered by any test in this release:** HDS-015 (stale row count), 017 (database filter box), 018 (new connection selection), 020 (export cancel), 021 (password zeroing), 022 (Android update offers), 024 (connect and health-check guards). Golden tests for light and dark themes (Phase 2 exit criterion) weren't written, because reference images can't be generated without a working Flutter toolchain.

## Verification run before releasing 0.1.0-alpha.3 (2026-12-18)

The alpha.3 work above, run for the first time, on Linux x86_64 with Rust 1.97 (and 1.89 for MSRV), Flutter 3.50.3 and `flutter_rust_bridge_codegen` 2.13.0. CI on the earlier push of this code failed at the `dart format` step (run 49757423659).

Fixed before this run: bridge bindings regenerated (the hand-edited ones had the same API but different function ids and ordering; the generated ones replace them), five Dart files formatted, HDS-031 (sidebar overflow) and HDS-032 (fake engine startup notice), see ISSUE_REGISTER.md.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass: 122 passed, 3 ignored (the connector tests that need live PostgreSQL/MySQL/MariaDB servers; they run in the CI `connectors-servers` job) |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |
| `dart format -l 140 --set-exit-if-changed` (app and three packages, generated bindings excluded as in CI) | pass |
| `flutter analyze`: app, `design_system`, `data_grid`, `sql_editor` | pass, no issues |
| `flutter test`: `design_system` | pass, 9 tests |
| `flutter test`: `data_grid` | pass, 9 tests |
| `flutter test`: `sql_editor` | pass, 3 tests |
| `flutter test`: app | pass, 30 tests. Before the HDS-031/032 fixes, 5 `shell_test` tests failed. |
| `xvfb-run -a flutter test integration_test -d linux` (real Rust engine) | pass, 2 tests |

Every test listed in the alpha.3 table above ran in this pass. **Not run here:** Windows and macOS builds and tests, and connector tests against live servers; they run in CI, and the release workflow now requires the whole CI workflow to pass before it builds. Still without a test: HDS-002, 006, 008, 010, 011, 013, 015, 016, 017, 018, 020, 021, 022, 024, and golden tests.


## Data Modeler (Phase 3, unreleased, 2026-12-18)

Local run on Linux x86_64 (Rust 1.97 and 1.89 for MSRV, Flutter 3.50.3, `flutter_rust_bridge_codegen` 2.13.0). The work is committed locally on `dev` and not pushed, so CI has not run it yet.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass: 147 passed, 3 ignored (the live-server connector tests). New: `hds-modeler` has 22 unit tests plus `tests/round_trip.rs`, and `hds_bridge` has 2 modeler tests. |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |
| `dart format -l 140 --set-exit-if-changed` (app and three packages, generated bindings excluded as in CI) | pass |
| `flutter analyze`: app, `design_system`, `data_grid`, `sql_editor` | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 9 / 9 / 3 |
| `flutter test`: app | pass, 47 tests. New: 17 in `modeler_test.dart`, and `shell_test` now also lays out the modeler at 1280×720 and 3840×2160. |
| `xvfb-run -a flutter test integration_test -d linux` (real Rust engine) | pass, 3 tests. New: "Data Modeler reverse engineers, edits, generates and applies DDL". |

The Phase 3 exit criterion "modeler round trip" is met by two tests:
- `crates/modeler/tests/round_trip.rs` reverse-engineers a SQLite schema (with a 1:1 relationship, ON DELETE CASCADE and a composite key), edits it, generates DDL, applies it to a new database, reverse-engineers that again and compares.
- The end-to-end test does the same through the app's controller and the bridge. It also checks that an injected type is refused and blocks DDL, that M:N resolves into a bridge table, that versions are saved, that an export never overwrites, and that a deleted model leaves the list.

A failure found and fixed in this pass: the round-trip test first came back with `on_delete` = no action, because the SQLite connector did not report foreign key actions. It now does (`fk_actions`, from `pragma_foreign_key_list`).

**Not run here:** Windows and macOS, and connector tests against live PostgreSQL/MySQL servers (CI covers both once pushed). Reverse engineering from PostgreSQL and MySQL is covered only by the connector metadata tests, not by a modeler test against a live server.

## Scheduler core (Phase 6 groundwork, unreleased, 2026-12-18)

Local run on Linux x86_64, same toolchains. Committed locally on `dev`, not pushed.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass: 173 passed, 3 ignored (live-server connector tests). New: `hds-scheduler` 17 unit tests + 9 scenarios in `tests/scenarios.rs` |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |

What the scenarios check:
- Each occurrence runs once as time passes.
- Downtime under `skip`, `run_latest` and `run_all`, with recorded reasons and a skipped-run summary.
- A crash between plan and commit loses nothing, and a replayed commit adds nothing.
- Two schedulers compete for the lease: takeover after expiry, fencing of the old holder, release on shutdown.
- The clock goes back an hour (nothing reruns; an event is recorded) and jumps forward a day (treated as missed).
- The Berlin fall-back fold with the `both` policy, through the ledger.
- A tumbling-window backfill of 24 windows in order, while a skipped backlog spans three ticks.
- Disabled and invalid triggers, and compare-and-set request states.
- Reopening the ledger, and refusing a newer schema.

Unit tests cover the spring-forward gap (`skip` and `run_after`), the fold (`first` and `both`, interleaved in instant order), New York wall time across the US change, interval and window arithmetic, and the scan limit. The Flutter app is unchanged in this slice. Its last run is in the Data Modeler section above.

## SQL Studio (Phase 3, unreleased, 2026-12-18)

Local run on Linux x86_64 (Rust 1.97 and 1.89 for MSRV, Flutter 3.50.3, `flutter_rust_bridge_codegen` 2.13.0, bindings regenerated). Developed and tested locally; nothing was pushed and nothing ran on GitHub.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass (after applying `cargo fmt` to two files) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass: 174 passed, 3 ignored (the live-server connector tests). New: `explain_wraps_one_plannable_statement` (hds-connectors), and clear-history and saved-query targets in `queries_history_and_datasets` (hds-project). |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |
| `dart format -l 140 --set-exit-if-changed` (app and three packages, generated bindings excluded as in CI) | pass |
| `flutter analyze`: app, `design_system`, `data_grid`, `sql_editor` | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 9 / 9 / 21. New in `sql_editor`: statement ranges (5), formatter (6: exact layouts, meaning-preservation over a corpus, idempotence), completion (7). |
| `flutter test`: app | pass, 62 tests. New: 15 in `sql_studio_test.dart`; `shell_test` also lays out SQL Studio, with results, at 1280×720 and 3840×2160, and checks that exit releases SQL Studio sessions. |
| `xvfb-run -a flutter test integration_test -d linux` (real Rust engine) | pass, 4 tests. New: "SQL Studio runs scripts, plans, completes, history and saved queries". |

The end-to-end test runs against real DuckDB and SQLite:
- A three-statement DuckDB script gives one result per statement, and completion then knows the new table and its columns.
- A failing statement stops the script, and the statement after it is not executed (the row count proves it).
- `EXPLAIN` of a `DELETE` returns a plan and deletes nothing.
- On a SQLite connection it checks rows affected by an `UPDATE`, the result rows, `EXPLAIN QUERY PLAN`, and lazy column completion with a quoted `"Full Name"` column.
- History records both targets, including the error. A saved query keeps its connection target, and clearing history keeps saved queries.

A defect found and fixed in this pass:
- **Symptom:** the first end-to-end run failed, because completion did not know a table created by the script.
- **Cause:** a catalog reload requested while the tab's first catalog load was still running was dropped.
- **Fix:** a request during a load now queues one more load.
- **Test:** `a catalog reload asked for during a load is not lost` in `sql_studio_test.dart`.

Follow-up found while running the real app under Xvfb to capture screenshots of SQL Studio:
- **Symptom:** error text from the engine ended with a long Rust stack backtrace.
- **Cause:** the bridge turns on backtraces, and anyhow attaches one to every error message.
- **Fix:** `describeError` drops everything from `Stack backtrace:` onward.
- **Test:** `describeError strips bridge wrappers` in `app_test.dart`. Re-run: `flutter analyze` no issues, app tests 62 pass, integration tests 4 pass.

**Not run here:** Windows and macOS. `EXPLAIN` and per-statement runs on PostgreSQL and MySQL are covered only by the unit test of the statement builder and the fake-engine widget tests, not against live servers.

## Data Modeler through the UI (unreleased, 2026-12-18)

The earlier Data Modeler tests drove the controller, not the screens. This pass adds `integration_test/modeler_ui_test.dart`. It runs the real app with the real Rust engine and uses the Data Modeler as a person would: taps, typing and dialogs. It works on a SQLite database with four tables (one foreign key left undeclared) and an empty target database. It checks each step:

1. The workspace opens from the navigation.
2. **Import from Database** (pick the connection, Import) gives 4 tables and 2 relationships.
3. Clicking a table selects it and shows it in the inspector.
4. **Suggest relationships** offers `products.id → order_items.product_id`; ticking it and pressing **Add 1** adds it.
5. **Add table** places a new table that covers no other table. Its name, a column, the type and NOT NULL are typed and set in the inspector.
6. **Add relationship** (customers → reviews) adds the `customer_id` column, and validation reports no errors.
7. An unsafe type (`int; DROP TABLE x`) is reported in the Issues panel. **Generate DDL** then shows "DDL cannot be generated yet" with no Apply button, and one **Undo** restores the type.
8. **Generate DDL** → **Apply to connection…** → pick the target → confirm **Run DDL** runs 5 statements. Reading the target back gives 5 tables and 4 relationships.
9. **Auto layout** works; **Versions** → **Save version…** saves "first draft", and it is listed.
10. **All models** returns to the list, and the model file in the project contains the new table.

Screenshots of each step were saved with `--dart-define=HDS_SHOTS=<folder>` and reviewed.

Defects found and fixed in this pass (ISSUE_REGISTER.md):
- HDS-033: an inspector edit confirmed with Enter took two Undo steps. The new Undo check in `modeler_test.dart` fails without the fix and passes with it.
- HDS-034: **Add table** placed new tables on top of existing ones.
- HDS-035: the remove button of key columns wrapped onto its own line.
- The issue count now reads "1 error, 1 warning".

Found here and fixed in the next pass: HDS-036, relationship lines could run behind other tables.

| Check | Result |
| --- | --- |
| `dart format -l 140 --set-exit-if-changed` (app, generated bindings excluded) | pass |
| `flutter analyze` (app) | pass, no issues |
| `flutter test` (app) | pass, 63 tests |
| `xvfb-run -a flutter test integration_test -d linux` | pass, 5 tests |

No Rust code changed in this pass, so the Rust checks from the SQL Studio run still apply. Linux only; nothing was pushed and nothing ran on GitHub.

## Relationship line routing (unreleased, 2026-12-18)

This pass fixes HDS-036. A line between tables in non-adjacent columns ran behind the tables between them. `relationshipRoute` now searches orthogonal routes around nearby cards (docs/architecture/data-modeler.md, "Canvas").

| Check | Result |
| --- | --- |
| `dart format -l 140 --set-exit-if-changed` (app, generated bindings excluded) | pass |
| `flutter analyze` (app) | pass, no issues |
| `flutter test` (app) | pass, 66 tests |
| `xvfb-run -a flutter test integration_test -d linux` | pass, 5 tests |

Three new tests in `modeler_test.dart`:
- **"relationship lines run around cards in the way"** checks a card on the straight path and the Auto layout arrangement where the defect was seen. It fails with the previous router: the line crossed the blocking card.
- **"routes leave and enter cards horizontally on random layouts"** covers 40 seeded layouts with 8 lines each. Every segment is horizontal or vertical, and every end is on a card edge.
- **"routing 500 tables and 500 relationships stays fast"** measured 90 ms in a debug build for random pairs. Its 5 s limit guards against runaway cost and is not a benchmark.

`modeler_ui_test` now also checks, in the real app after Auto layout, that no line passes through a card. The screenshot shows the `products` → `order_items` line in the gap between `orders` and `reviews`.

No Rust code changed. Linux only; nothing was pushed.

## Data Preparation (Phase 3, unreleased, 2026-12-18)

This pass adds Data Preparation: the `hds-prep` crate, the bridge API (`api::prep`) and the Data Preparation workspace (ADR-0017, `docs/architecture/data-prep.md`). It ran locally on Linux x86_64 with Rust 1.97 (and 1.89 for MSRV), Flutter 3.50.3 and `flutter_rust_bridge_codegen` 2.13.0. The bindings were regenerated. Nothing was pushed and nothing ran on GitHub.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass: 184 passed, 3 ignored (the live-server connector tests). New: 8 in `crates/prep/tests/recipes.rs`; 2 in the bridge (`steps_are_addressed_from_minus_one`, `sql_for_the_whole_recipe_or_a_step`). |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |
| `dart format -l 140 --set-exit-if-changed` (app, generated bindings excluded) | pass |
| `flutter analyze` (app) | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 9 / 9 / 21 (unchanged) |
| `flutter test` (app) | pass, 80 tests. New: 13 in `prep_test.dart`; one in `app_test.dart` for `describeTime`; `shell_test` also lays out Data Preparation at 1280×720 and 3840×2160. |
| `xvfb-run -a flutter test integration_test/<file> -d linux` (real Rust engine), one file at a time | pass, 6 tests: `engine_e2e_test` 4, `modeler_ui_test` 1, and the new `prep_ui_test` 1 |

**Exit criterion: preview vs full-run equivalence.** `previews_match_full_runs_at_every_step` builds a six-step recipe over a generated file: filter, calculated column, sort, window, group and sort. It checks the source and every step at preview limits 1, 50, 4,500 and 10,000. At each step and limit:
- the preview has the full run's columns and returns `min(total, limit)` rows;
- it is marked truncated exactly when the full run has more rows;
- Count rows equals the full run's row count;
- after a sort, the preview rows equal the first rows of the full run; at the other steps, every preview row is a row of the full run, counted with multiplicity.

`full_runs_write_every_row_and_never_replace_a_file_unasked` checks that a run writes every row to a file, and that it refuses to replace an existing file unless replacing is confirmed.

The other Rust tests:
- `every_step_kind_does_what_it_says` checks each of the 22 step kinds against expected values.
- `sql_from_the_recipe_cannot_escape_its_place` covers expressions and custom SQL that try to end their CTE, add a statement, use `$` or `E''` strings, or `INSTALL` an extension; all are refused.
- `analyze_reports_columns_per_step_and_the_first_failure` checks the per-step check: the first failing step is reported and later steps are blocked.
- `recipe_files_are_kept_in_the_project` covers the recipe files: atomic save, delete to history, import with an id clash, export that refuses to overwrite, and refusal of a newer format.

**Widget tests** (`prep_test.dart`, fake engine) cover:
- creating a recipe from the UI, adding a step from the menu, undo and redo, autosave, and the session closing with the recipe;
- a failing step blocking later steps, and disabling it to clear the error;
- moving, duplicating and deleting steps;
- the editor of every step kind laid out at 1280×720, with Python and Spark disabled as planned;
- joins adding a source, and an unused source dropped when its step is deleted;
- running with replace confirmation;
- counting, the preview limit, and opening the query in SQL Studio;
- a stale preview result being discarded;
- a save before the project closes;
- delete confirmation.

**End-to-end test** (`prep_ui_test.dart`, real engine, driven through the screens). It uses `orders.csv` (2,550 rows with 50 duplicates, missing amounts and messy status text) and `customers.csv`:
1. It opens the workspace from the navigation and creates a recipe. The source preview shows "first 1,000 rows · 4 columns", and **Count rows** gives 2,550.
2. Through the step forms it adds:
   - trim and upper-case text steps;
   - a filter `amount > 100` and **Remove duplicates**, each with a count equal to a hand-written DuckDB query;
   - a left join to customers with prefix `c_`;
   - grouping by `c_region` with a count and a sum;
   - a sort by total.

   The final preview equals the hand-written query.
3. A broken calculated column (`nope + 1`) is reported on its step, and the 5 steps after it are marked as not checked. Two Undos restore the recipe.
4. **Show the query** → **Open in SQL Studio**: running the query there gives the same rows.
5. **Run to CSV file…** writes the expected file. A second run to the same file, cancelled at the Replace question, leaves the file unchanged.
6. The recipe list shows "7 steps". The recipe file exists in the project's `recipes/` folder, and reopening the recipe gives the same result.

Screenshots of each step were saved with `--dart-define=HDS_SHOTS=<folder>` and reviewed.

**Problems found by the screenshots and fixed before this run:**
- the toolbar and preview header controls stopped short of the right edge;
- "1000" was shown without a thousands separator;
- a "0 columns" summary was shown next to an error;
- raw timestamps appeared in the recipe and model lists (HDS-037).

The overflow tests also caught the add-step menu and the preview header overflowing at 1280×720.

**Not run here:** Windows and macOS. Recipes over database tables or Excel sheets are not possible yet.

## Visual redesign (ADR-0018, unreleased, 2026-12-19)

This pass changes only the Flutter side: the design system, the shell and every workspace's look. No Rust code changed, so the Rust results of the Data Preparation pass stand. Ran locally on Linux x86_64 with Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub.

| Check | Result |
| --- | --- |
| `dart format -l 140 --set-exit-if-changed` (3 packages and the app, generated bindings excluded) | pass |
| `flutter analyze` (3 packages and the app) | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 14 / 10 / 21. New: `surfaces_test.dart` (badge truncation, view tabs, icon-only toolbar button with tooltip and toggled semantics, full-row setting toggle, bundled font family) and `type_icon_test.dart` (type-family icons, nested types first) |
| `flutter test` (app) | pass, 82 tests. New: the Connections overview lists every connection and a row opens it; the SQL editor gutter paints one number per line. Updated for the new widgets: the Offline mode test (now `SettingRow`/`HdsSwitch`), Run all (now `ToolbarButton`), and the Connections tests (names found inside `Key('conn.tree')`; folders start expanded and stay collapsed after a reload once collapsed). `shell_test` still lays out every workspace at 1280×720 and 3840×2160 without overflow. |
| `xvfb-run -a flutter test integration_test/<file> -d linux` (real Rust engine), one file at a time | pass, 7 tests: `engine_e2e_test` 4 (19 s), `modeler_ui_test` 1 (63 s), `prep_ui_test` 1 (173 s), and the new `ui_tour_test` 1 (47 s) |

**UI tour.** `ui_tour_test.dart` builds real data:
- a 5,000-row CSV;
- a SQLite database with customers, products and orders, created through the engine.

It then visits every workspace with that data:
- Home without and with a project, the Explorer, Connections, SQL Studio running a grouped query, and Settings;
- the Data Modeler with a model reverse-engineered from the SQLite database;
- Data Preparation with a filter and a group step.

It does this in light and dark at 1600×1000, and again at 1280×720. Every screen must render without an exception. The screenshots from before and after the redesign were reviewed by eye; they are not committed and are not golden references.

Found and fixed during the pass:
- the editor's blue outline came from the theme's focused border;
- calling `ConnectionsController.load` during Home's build notified listeners mid-build;
- status badges overflowed narrow table cells;
- the labelled SQL toolbar overflowed at 1280×720 with the sidebar expanded.

## Phase 2 pass 2: tabs, open-tab persistence, panel widths, golden images (ADR-0019, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Flutter 3.50.3, Rust stable and Rust 1.89 (MSRV). Nothing was pushed and nothing ran on GitHub. The bridge gained `get_open_tabs`/`set_open_tabs`, and the bindings were regenerated with `flutter_rust_bridge_codegen generate`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass (the first run flagged the formatting of one new bridge test; fixed with `cargo fmt`, then rechecked) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | pass, 185 tests, 0 failed. New: `ui_objects_are_size_checked_objects` (the layout and open-tab documents must be JSON objects within their size limits) |
| `cargo +1.89 check --workspace --locked` | pass |
| `dart format -l 140 --set-exit-if-changed` (3 packages and the app, generated bindings excluded) | pass (the first run flagged the whitespace of `test/fake_engine.dart`; reformatted, then rechecked) |
| `flutter analyze` (3 packages and the app) | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 20 / 10 / 21. New in `design_system`: `document_tabs_test.dart` (4: activate and middle-click close; unsaved dot replaced by close on hover; the context menu's Close to the Right, Close Others (disabled with one tab) and Close All; drag to reorder), and `golden_test.dart` (2: surfaces gallery, light and dark) |
| `flutter test` (app) | pass, 96 tests. New: `open_tabs_test.dart` (5: tabs saved and restored across a relaunch with no `connect` call; a moved file reported once; an unknown format or broken JSON ignored; the list written on exit; saves debounced); SQL Studio "Ctrl+Tab cycles tabs, drag order is kept, and closing several asks once"; width persistence for the SQL library (`shell_test`, restored on the next launch), the modeler inspector (`modeler_test`) and the prep step list (`prep_test`); `LayoutPrefs` clamping of the new widths; the Home regression test for HDS-039; and `golden_test.dart` (4: Home and SQL Studio, light and dark) |
| `xvfb-run -a flutter test integration_test/<file> -d linux` (real Rust engine), one file at a time | pass, 7 tests: `engine_e2e_test` 4 (20 s), `modeler_ui_test` 1 (57 s), `prep_ui_test` 1 (2 min 47 s), `ui_tour_test` 1 (45 s) |

**Golden images.** These tests load the bundled Inter and JetBrains Mono fonts, and the Material icon font from the Flutter SDK, so text and icons render for real instead of as the test font's boxes. The six reference images are in `packages/design_system/test/goldens/` and `apps/desktop/test/goldens/`. They were checked by eye when generated. Three consecutive runs of the app's golden tests matched them exactly.

The comparisons are skipped off Linux, because text rendering differs between operating systems. CI runs the Flutter tests on Ubuntu with the same pinned Flutter version.

Found and fixed when the goldens were first generated:
- HDS-038: some theme text styles named no font family;
- HDS-039: Home cards did not listen to their controllers. Its regression test fails without the fix and passes with it.

**Not covered:** a keyboard-only navigation test (the last Phase 2 exit item; added in the next section), and Windows and macOS runs, which are left to CI on the next release.

## Keyboard-only test and modeler Compare with database (Phase 2 exit, Phase 3, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Flutter 3.50.3, Rust stable and Rust 1.89 (MSRV), with local PostgreSQL 16 and MariaDB servers in the container. `HDS_TEST_PG` and `HDS_TEST_MYSQL` pointed at a throwaway `hds_test` database with the CI test password. Nothing was pushed and nothing ran on GitHub. The bridge gained `diff_model_with_connection`, and the bindings were regenerated with `flutter_rust_bridge_codegen generate`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass. The first run flagged a complex tuple type in `diff.rs`; a type alias fixed it, and clippy was re-run on its own |
| `cargo test --workspace --locked` (with both server variables set) | pass, 201 tests, 0 failed. New in `hds-modeler`: 10 `diff` unit tests (identical models, type aliases, new tables and columns, per-dialect type, nullability and default changes, drops, foreign keys, `NOT NULL` without default, invalid model refused, script text, DuckDB referenced tables), `validate::tests::duckdb_refuses_cascading_foreign_keys`, and `tests/migrate.rs` (4: SQLite, DuckDB, PostgreSQL 16, MariaDB). Each migrate test creates two tables with rows, reverse-engineers them, edits the model (drop a column, add two, change a type, add a table with a foreign key), applies the plan, reverse-engineers again and finds nothing left to change; the existing row keeps its data and gets the new default. New in the bridge: `plans_report_blocking_issues_and_never_drop_on_a_partial_import` |
| `cargo +1.89 check --workspace --locked` | pass |
| `dart format -l 140 --set-exit-if-changed` (3 packages and the app, generated bindings excluded) | pass |
| `flutter analyze` (3 packages and the app) | pass, no issues |
| `flutter test`: `design_system` / `data_grid` / `sql_editor` | pass: 20 / 10 / 21 |
| `flutter test` (app) | pass, 103 tests. New: `shell_test` "the app can be used with the keyboard alone" (Tab into the sidebar and Enter; the palette by Ctrl+Shift+P with a typed command; Ctrl+K and Escape; Tab to the Offline mode setting and Space; Ctrl+4, Tab into the editor, type and run a query with Ctrl+Enter); `alignment_test.dart` (3); `modeler_test` for the comparison dialog (plan, data-loss badge, manual items, the drop-tables option re-planning, confirmation and the statements run), the matching-database and model-with-errors states, and alignment while dragging |
| `xvfb-run -a flutter test integration_test/<file> -d linux` (real Rust engine), one file at a time | pass, 7 tests: `engine_e2e_test` 4 (20 s), `modeler_ui_test` 1 (58 s), `prep_ui_test` 1 (2 min 49 s), `ui_tour_test` 1 (45 s) |

Found and fixed: HDS-040. DuckDB rejects `ON DELETE CASCADE`/`SET NULL` foreign keys, and the modeler generated them. `tests/migrate.rs` found this on its first DuckDB run.

**Not covered:** the comparison dialog against a real server through the UI (the engine path is covered by `tests/migrate.rs`, the dialog by the fake engine), and Windows and macOS runs.

## SQL Studio export of connection results (Phase 3, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Flutter 3.50.3, Rust stable and Rust 1.89 (MSRV), against the container's PostgreSQL 16 and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL` as above). Nothing was pushed and nothing ran on GitHub. The bridge gained `export_from_connection`, and the bindings were regenerated.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass, 205 tests, 0 failed. New in `hds-file-engine`: `row_writer_streams_csv_and_json_lines` (CSV quoting, NULL, typed JSON values, repeated column names) and `row_writer_keeps_existing_files_and_cleans_up` (no replace without consent, Parquet refused, a dropped writer leaves the old file and no partial file, a statement without columns is not exported) |
| `cargo test -p hds-connectors --locked -- --include-ignored` | pass, 24 tests. New: `{sqlite,duckdb,postgres,mysql}_export_streams_query_results`. Each inserts 1,500 rows and exports them to CSV and JSON Lines, checking exact contents. It also checks: the existing-file refusal; a header-only file for an empty result; that `DELETE` and two-statement scripts are refused without running; and that a sink failing after 10 rows stops the query while the connection stays usable. PostgreSQL and MariaDB also export from a read-only profile. The first MariaDB run found that its protocol type names (`LONG`) were not treated as numbers in JSON Lines; fixed, then rerun |
| `flutter analyze`, `dart format` (app, generated bindings excluded) | pass |
| `flutter test` (app) | pass, 104 tests. New: SQL Studio "exports the full result of a connection query as CSV or JSON Lines, and can cancel" (no Parquet in the menu; the call carries the connection, database and destination; cancelling calls `cancelConnectionWork` and reports the cancellation; nothing to export once the connection closes) |
| `xvfb-run -a flutter test integration_test/engine_e2e_test.dart -d linux` | pass, 4 tests (20 s). The SQLite connection part now exports a table through the real bridge, checks the file's exact contents, and checks that `DELETE` is refused and the rows are still there |

**Not covered:** cancelling a long export against a real server (the cancel path is the same `cancel_connection_work` the query tests cover; the cleanup after a failure is covered), and Windows and macOS.

## SQL Studio signature help (Phase 3, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Flutter 3.50.3. No Rust code changed. Nothing was pushed and nothing ran on GitHub.

| Check | Result |
| --- | --- |
| `dart format -l 140 --set-exit-if-changed`, `flutter analyze` (`sql_editor`, app) | pass |
| `flutter test` (`sql_editor`) | pass, 28 tests. New: `signature_test.dart` (7): the argument under the cursor; nested calls, closed calls, plain and `IN (…)` parentheses, unknown functions; commas and parentheses in strings and comments, including an unterminated string being typed; a new statement after `;`; overload ordering, variadic parameters and too many arguments; dialect lists and database functions from a routine's argument text; `splitTopLevel` |
| `flutter test` (app) | pass, 106 tests, including the golden images. New in `sql_studio_test`: "signature help follows the argument under the cursor and closes with Esc" (hint shown and its text, DuckDB `strftime`, Escape keeps it hidden within that call only, leaving the call hides it), and "signature help includes PostgreSQL functions from the connection" (a routine's PostgreSQL argument list becomes its parameters; PostgreSQL built-ins are offered and MySQL's are not) |

**Not covered:** the hint's position on screen was checked by the widget tests only, not by eye on a desktop.

## Data Preparation sheet and table sources (Phase 3, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Flutter 3.50.3, Rust stable and Rust 1.89 (MSRV), against the container's PostgreSQL 16 and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL` as above). Nothing was pushed and nothing ran on GitHub. The bridge's prep API changed (`create_recipe` takes a source; new `recipe_source_sheets`, `new_recipe_table_source` and `prep_reload_sources`), and the bindings were regenerated. ADR-0020.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass, 211 tests, 0 failed. New: `hds-file-engine` stage tests (3). They check the driver-type mapping and typed columns. They also check that a column falls back to text when a value does not convert, and the fingerprint check. An abandoned load keeps the earlier copy and leaves no loading table, and a source without columns is refused. Also new in `hds-prep`: `spreadsheet_sheets_and_database_tables_are_sources` (a two-sheet workbook written with `rust_xlsxwriter`; a fake table reader; join and union over both; copies reused until the file changes; unused sources not read; reload; a missing sheet and a reader failure reported on the source, with later steps blocked) and `new_sources_need_format_2_and_older_recipes_stay_format_1`. In the bridge: `table_and_file_sources_and_the_notes_on_copies` |
| `cargo test -p hds-connectors --locked -- --include-ignored` | pass, 24 tests. Each driver's export test also streams a whole table through `select_all_sql` (SQLite, DuckDB, PostgreSQL 16, MariaDB) |
| `cargo test -p hds-modeler --locked --test migrate` | pass, 4 tests |
| `dart format`, `flutter analyze`, `flutter test` (`design_system`, `data_grid`, `sql_editor`) | pass: 20, 10 and 28 tests |
| `flutter analyze`, `dart format` (app, generated bindings excluded) | pass |
| `flutter test` (app) | pass, 110 tests. New in `prep_test`: "a recipe can read one sheet of a workbook" (sheet chooser, name, label, format kept, no reload action for files), "a cancelled sheet choice creates nothing", "a recipe can read a database table, read it again, and stop reading it" (connection, schema and table picker; the reload action and its message; **Stop** cancels the connection's work) and "a join can add a database table, and the same table is added once". The modeler tests pass with the shared `DatabaseLocationDialog` |
| `xvfb-run -a flutter test integration_test/engine_e2e_test.dart -d linux` | pass, 5 tests (23 s). New: "Data Preparation reads a database table and reads it again". Through the real bridge with a SQLite profile, it checks typed columns, that the preview keeps the copy after a remote insert, that `prep_reload_sources` reads 4 rows, that a run writes 4 rows, and that the stored recipe is format 2 with the profile id |
| `modeler_ui_test`, `prep_ui_test`, `ui_tour_test` (integration, Linux) | pass (57 s, 2:48, 45 s). The first UI-tour run failed: the tour still passed a file path to `PrepController.create`, which now takes a source entry, and the analyzer could not catch it because both are strings. Fixed, then rerun |

**Not covered:**
- staging a large remote table, and cancelling it part-way against a real server (the cancel path is the connection's `cancel_connection_work`, which the query tests cover);
- `.xls`, `.xlsb` and `.ods` workbooks (read by the same calamine code the Data Explorer uses; only `.xlsx` was tested here);
- Windows and macOS.

## Pipeline runtime library (Phase 5, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Rust stable and Rust 1.89 (MSRV). No Dart code changed. Nothing was pushed and nothing ran on GitHub. ADR-0021.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` (with `HDS_TEST_PG` and `HDS_TEST_MYSQL`) | pass, 223 tests, 0 failed. New in `hds-runtime` (`tests/pipelines.rs`, 12), listed below. The `hds-runtime` suite was run three times in a row with the same result |

The 12 new tests:

- every validation problem is reported at once, including a dependency loop with its path, and an invalid pipeline is refused by the executor;
- documents round-trip, and newer formats are refused;
- branches run in parallel up to `max_parallel` (peak concurrency 1, 2 and 3 for limits 1, 2 and 4), with dependency order kept;
- `succeeded`, `failed`, `completed` and `skipped` conditions route a failure to its handlers. A handled failure lets the run succeed, and an unhandled one fails it with the activity's message;
- retries wait 2 s, 4 s, then 5 s (capped), and stop at the first success. The last error is kept when retries run out;
- timeouts cancel the attempt's token and are retried. A timeout counts as a failure for conditions, and an activity that ignores its token is given up on after the grace period;
- cancelling a run stops a running wait and the activities running beside it, and marks pending ones cancelled, within 3 s;
- disabled activities count as succeeded and do not run. `set_variable` values reach later activities, and `fail` fails with its message;
- published versions are numbered, keep their content, and are not repeated for unchanged content. Invalid pipelines are not published;
- runs are recorded attempt by attempt. Resuming reuses the earlier output and runs only what is left. A succeeded run cannot be resumed, and neither can a run of another pipeline;
- runs a crash left `running` are marked `interrupted` on reopen, and can be resumed;
- a version-1 `runtime.sqlite` is backed up, then migrated, keeping its triggers.

**Not covered:** nothing in the app runs pipelines yet, so there is no UI or end-to-end test. Real SQL, Copy and Run-recipe activities need the app's activity host, which is not built. Windows and macOS were not tested.

## Pipelines workspace and debug runs (Phase 5, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Rust stable, Rust 1.89 (MSRV) and Flutter 3.50.3, with local PostgreSQL and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL`). Nothing was pushed and nothing ran on GitHub. ADR-0022.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass, 226 tests, 0 failed. New: `hds-runtime` file store (1 unit test), resume after an edit (1), and the bridge's `tests/pipelines.rs` (1), listed below |
| `cargo test -p hds-connectors --locked -- --include-ignored` (real PostgreSQL and MariaDB) | pass, 24 tests |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 119 tests. New: `test/pipelines_test.dart` (9), listed below. The four golden images were updated because the sidebar gained a Pipelines entry; the diff was checked and only the sidebar changed |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 6 tests, including the new pipeline test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass. The tour now builds and runs a four-activity pipeline on the SQLite connection (SQL, Copy to CSV, Wait, and a Fail handler on failure that is skipped) and shows it in light, dark and at 1280×720. The screenshots were looked at: no clipping beyond the scrollable canvas, statuses and the timeline render |

New Rust tests:

- the pipeline file store lists, saves, loads, deletes to the project history, imports under a new id when the id is in use, and refuses to export over an existing file;
- moving a box on the canvas does not publish a new version;
- resuming after an edit reruns the edited activity and everything downstream of it, reuses the untouched branch (even if renamed), and reuses nothing when the pipeline's variables changed;
- validation reports a Copy from a connection to Parquet (rows from a connection arrive as text; Parquet copies need Local DuckDB). The first UI tour run found this: the copy failed only at run time. The inspector now offers Parquet only for Local DuckDB copies;
- the bridge's activity host, through `start_pipeline_run` with a temporary data directory:
  - Local DuckDB SQL, a 500-row Copy to CSV and a Run recipe all succeed;
  - a failure handled by a `failed` dependency lets the run succeed;
  - a rerun fails on the existing output file;
  - resume reuses earlier outputs, but not session state: a table created by a reused activity is missing in the new session;
  - cancelling a long wait ends the run as cancelled;
  - deleting a pipeline removes its file.

New widget tests (`test/pipelines_test.dart`, fake engine):

- without a project, the workspace says pipelines are kept in a project;
- a new pipeline takes an activity from the toolbar; the problem is listed and Run stays off until the SQL is entered; edits are saved; undo and redo work; the list shows the pipeline;
- dependencies are added from the inspector, their condition is changed, and removing an activity removes the dependencies on it;
- dragging a box moves it and saves its position as one undo step;
- a run is followed to its end; boxes show succeeded, failed and skipped; the run message and attempts are shown; Resume starts a run resuming the failed one; an earlier run can be shown again;
- a running pipeline can be stopped, and ends as cancelled with Resume offered;
- a run with problems does not start, and edits are saved before a run starts;
- deleting asks for confirmation, and Cancel keeps the pipeline;
- Ctrl+6 opens Pipelines.

New end-to-end test (real engine, SQLite connection): a pipeline summarises a table on the connection, copies the summary to CSV and fails on purpose. The CSV holds the expected rows. After the failing activity is replaced, resume reuses the SQL and the copy (the file is not written again) and succeeds. A fresh run then fails at the copy because the file exists and Replace is off. The saved pipeline names the connection by id and does not contain the database path.

**Not covered:** Windows and macOS; runs that continue after the app closes (Phase 6); SQL and Copy on PostgreSQL or MySQL inside a pipeline (the host uses the same connection calls already tested against those servers, but no pipeline test runs on them yet); the Scenario A exit test.

## Source control (Phase 8, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Rust stable, Rust 1.89 (MSRV), Flutter 3.50.3 and git 2.43, with local PostgreSQL and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL`). Nothing was pushed and nothing ran on GitHub. ADR-0023.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | first run **failed**: a `const` table of scanner rules referred to `LazyLock` statics, which Rust 1.89 rejects (E0080). Changed to a `static`; the rerun passes |
| `cargo test --workspace --locked` | pass, 241 tests, 0 failed (6 ignored: server and HTTPS tests that need setup). New: 15, listed below |
| `cargo test -p hds-connectors --locked -- --include-ignored` (real PostgreSQL and MariaDB) | pass, 24 tests |
| `cargo test -p hds-git --test https -- --include-ignored` against `scripts/git-https-test-server.py` (git-http-backend over TLS, throwaway CA, token auth) | pass. Run by hand as in `docs/development/git-https-test.md` |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 127 tests. New: `test/source_control_test.dart` (8). The four golden images were updated for the new sidebar entry; the diff image was checked and only the sidebar changed |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 7 tests, including the new source control test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass. The tour now starts version control in the sample project, commits, then shows a notebook cell diff, a staged text diff and the history, in light, dark and at 1280×720. The screenshots were looked at: nothing clipped, diff colours readable in both themes |

New Rust tests (`crates/git`, `crates/bridge`):

- unit tests:
  - text hunks with line numbers and merged context;
  - notebooks compared cell by cell (matched by id; outputs flagged), with a text fallback for invalid JSON;
  - new, deleted and binary files;
  - scanner rules by file name and by content, without echoing secrets; binary and oversized files;
  - user names taken out of HTTPS URLs;
- `tests/scenario.rs` (Scenario E, local bare repository): two people share a project.
  - Ada commits after setting her identity (refused before), and reviews and pushes.
  - Grace clones and edits a notebook cell; Ada pulls (fast-forward) and sees the cell-level diff in the history.
  - Both edit the same model: Ada's push is refused until she pulls. The pull stops on the conflict, keeping a file with conflict markers is refused, and the edited resolution is committed with two parents and pushed.
  - Branches are created, refused with invalid or duplicate names, merged with a merge commit and deleted (refused while unmerged).
  - A conflicting merge is aborted and the files are restored.
  - Other cases:
    - a clone from a bare repository whose HEAD names a missing branch checks out `main` (found by this test, fixed in `clone_from`);
    - stashes: save, list, apply, pop and drop, newest first;
    - discard restores tracked files and refuses new files and paths outside the project;
    - the scanner blocks key files and tokens, and a warning needs acceptance at commit and push;
    - `http://`, SSH and password-in-URL remotes are refused;
    - offline mode refuses an HTTPS fetch and clone before any connection;
    - a repository in a parent folder is not used;
    - executable hooks for commit, checkout, merge and push never run;
- `tests/https.rs` (ignored unless the local TLS server is running): a missing token and a wrong token are reported in words, an untrusted certificate is refused, and push, clone and pull work;
- bridge `tests/git.rs`, with a real app state:
  - source control needs a project;
  - `.env` files are ignored by default; a key file is stopped by the scanner;
  - commit, diff, stash round trip, branch and fast-forward merge;
  - push to a folder remote after the review; clone; pull;
  - a token saved in the encrypted credential file is reported as saved. Its value is found neither in the vault file nor in `app.sqlite`;
  - offline mode refuses fetch from the HTTPS remote, and the review reports it, while the folder remote still works;
  - forgetting the token; `http://` refused.

New widget tests (`test/source_control_test.dart`, fake engine):

- without a project the workspace offers Open and Clone; with one, Start Version Control; the identity banner and dialog;
- select a change to see its diff; Discard asks first and Cancel keeps the change; new files cannot be discarded; stage; Commit needs a message; the message box clears after the commit;
- the scanner: blocking findings cannot be overridden and the secret is not shown; a warning is accepted with Commit Anyway;
- the push review lists the destination and commits; Push stays off until the warnings are ticked. Offline, the review says why and Push stays off; Fetch offline reports the refusal;
- a merge conflict shows the three versions; Commit waits; Take Theirs resolves it; the merge commit has two parents; Abort Merge asks first;
- history shows a commit's files and a notebook diff by cells;
- new branch, delete after confirmation, stash and drop, add remote (http refused), save a token (never shown or recorded);
- Ctrl+7 opens Source Control.

End-to-end (`engine_e2e_test.dart`, real engine): Start Version Control through the UI (checks `.gitignore` and that `metadata.sqlite` is not offered), commit through the UI, push to a bare repository through the review dialog (checked with `git log`), a commit made with the git command line in another clone pulled back, the history, and an HTTPS fetch refused in offline mode.

Not verified: pushing to GitHub or another public host; Windows and macOS (no CI run, by instruction).

## Warehouse (Phase 7, unreleased, 2026-12-19)

Ran locally on Linux x86_64 with Rust stable, Rust 1.89 (MSRV), Flutter 3.50.3 and the bundled DuckDB 2.0.1, with local PostgreSQL and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL`). Nothing was pushed and nothing ran on GitHub. ADR-0024. Timings are in [PERFORMANCE_REPORT.md](PERFORMANCE_REPORT.md).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass, 250 tests, 0 failed (7 ignored: server and HTTPS tests that need setup, and the warehouse benchmark). New: 9, listed below. A rerun after the disk filled up (build outputs were cleared) gave the same result |
| `cargo test --release -p hds-warehouse --test bench -- --ignored --nocapture` at 1 M and 10 M rows (`HDS_BENCH_ROWS`) | pass; timings in PERFORMANCE_REPORT.md. The first run was stopped by a 590 s command timeout while DuckDB compiled in release mode; it was rerun without the timeout |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 135 tests. New: `test/warehouse_test.dart` (8). The four golden images were updated for the new sidebar entry; the diff image was checked and only the sidebar changed |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 8 tests, including the new warehouse test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass. The tour creates a warehouse, loads it, and shows the data, SQL, loads, backups and storage tabs, in light, dark and at 1280×720. The screenshots were looked at: nothing clipped |

Found and fixed while testing: the load history column was first named `at`, which DuckDB reserves, so creating a warehouse failed; it is now `loaded_at`.

New Rust tests (`crates/warehouse`, `crates/bridge`):

- unit tests: warehouse names are plain folder names (no `..`, separators or leading `-`/`_`); create, list, open and retire (moved to `.deleted`, not erased); a backup's time is read from its file name;
- `tests/scenario.rs` (Scenario A, warehouse parts):
  - loads: a missing table is created from the source; incremental loads add only rows newer than the watermark; merge updates matching keys and inserts new ones; duplicate or NULL keys refuse the whole load and change nothing; a failure part-way through rolls back the update too; merge with delete-missing is a full sync; append refuses unknown columns; replace swaps contents and columns; a missing table without create-if-missing is an error; every successful run is in the history, newest first;
  - SCD2: a tracked change closes the old version and opens a new one, an untracked change is updated in place, missing keys are closed, new keys are inserted; going back in time and reserved column names are refused; re-running the same snapshot changes nothing;
  - external tables over Hive-partitioned Parquet written by DuckDB; missing files and URLs are refused at registration; managed tables and views from queries; dropping an external table keeps its files; only empty, non-`main` schemas can be dropped;
  - backup, change, restore; the safety backup holds the state before the restore and can itself be restored; paths outside the backup folder are refused; usage reports the file, backup and per-table sizes;
  - safety: `INSTALL`, `LOAD`, `FORCE INSTALL` and `UPDATE EXTENSIONS` are refused and the configuration is locked; odd table names are quoted as data; the internal `_hds` schema is hidden and cannot be dropped; a read-only open refuses writes;
- bridge `tests/warehouse.rs`, with a real app state: create (path escapes and duplicates refused), CSV load then merge, preview and query (extensions refused), SCD2 and history, an external table whose files are kept, backup and restore with a safety backup, usage, and retirement.

New widget tests (`test/warehouse_test.dart`, fake engine):

- the first warehouse is created from the empty state, with names checked;
- objects preview, and a merge load reports what it changed;
- an incremental file load creates a table; SCD2 and external tables go through their dialogs;
- dropping asks first and says external files are kept;
- the SQL tab runs queries, shows errors and refuses extensions;
- backups are taken, restored with a safety copy, and deleted after confirmation;
- removing a warehouse asks first and moves it aside;
- Ctrl+8 opens the Warehouse workspace.

End-to-end (`engine_e2e_test.dart`, real engine), all through the UI: a warehouse is created; an incremental load from a CSV file creates the table and a second file adds only the newer row; a merge from a query updates one row and inserts one; SCD2 keeps the old version; the SQL tab writes a Parquet file that is registered as an external table; a backup is taken, rows are deleted and the backup is restored; removing the warehouse moves its folder aside.

Not verified: Windows and macOS (no CI run, by instruction); warehouses larger than 10 M rows; Spark (D10), which is not built.

## Notebooks and Python (Phase 4, unreleased, 2026-12-19)

Environment:

- Linux x86_64, Rust stable, Rust 1.89 (MSRV), Flutter 3.50.3 and the bundled DuckDB 2.0.1.
- Local PostgreSQL and MariaDB servers (`HDS_TEST_PG`, `HDS_TEST_MYSQL`).
- A Python for kernels (`HDS_TEST_PYTHON`): a virtual environment made with uv, holding CPython 3.13.18, ipykernel 7.4.0, pyarrow 26.0.1 and pandas 3.1.2. No Python is bundled with the app yet.

Nothing was pushed and nothing ran on GitHub. ADR-0025.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass (the `zeromq` crate needs 1.89) |
| `cargo test --workspace --locked` with `HDS_TEST_PYTHON` set | pass: 272 passed, 0 failed, 7 ignored (servers and HTTPS needing setup, and the warehouse benchmark). New: 22, listed below. Without `HDS_TEST_PYTHON`, the kernel and notebook bridge tests print a note and check nothing |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 150 tests. New: `test/notebook_test.dart` (15). The four golden images were updated for the new sidebar entry; the diff image was checked, and only the sidebar changed |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 9 tests, including the new notebook test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` with `HDS_TEST_PYTHON` | pass. The tour creates a notebook that reads the warehouse through `hds.table` and runs a SQL cell, in light, dark and at 1280×720. The screenshots were looked at |

Found and fixed while testing (before any release):

- HDS-042: the editor toolbar overflowed at 1600 px. It is now two toolbars with shrinking pickers.
- HDS-043: the packages dialog notified the controller during a build.
- The notebook list kept the cell count from when the list was loaded, and said "1 cells". It now follows saves and says "1 cell".
- Markdown cells showed `**bold**` literally. Inline bold, italic, code and links (shown, never opened) are now rendered.
- In the Rust tests:
  - `input()` hung until the shell and stdin sockets shared one ZeroMQ identity;
  - `pip freeze` listed direct wheel installs as `name @ file://…`, so export now uses `pip list --local --format=freeze`;
  - the output cap test took 12 s before a byte-length fast path was added.

Also changed without a failing test: the parameters dialog owns its text controller, so it is not disposed during the closing animation.

### New Rust tests

Unit tests in `crates/kernel` (15):

- message signing round trip, with tampering refused, and a known HMAC-SHA256 vector;
- outputs:
  - streams join and `clear_output` applies;
  - display updates by id;
  - the cap keeps the tail with a note;
  - ANSI codes are removed;
- nbformat:
  - older 4.x files are read (line-list sources, missing ids added, SQL cells recognised by `hds.language`) and written as 4.5 with a one-space indent, and a round trip keeps everything;
  - nbformat 3, non-JSON and repeated cell ids are refused or repaired;
  - writes are atomic;
- the code fingerprint ignores Markdown and outputs;
- trust follows the code: Markdown changes keep it, code changes lose it, and it does not carry to another path. Forgetting works, and a damaged trust file is an error rather than trust;
- SDK prompts are recognised and replies encoded, and the module is installed;
- environment names are plain folder names, and a missing environment root lists nothing.

Real kernels, `crates/kernel/tests/kernel.rs` (5):

- **a kernel runs cells, keeps state and reports errors:**
  - the heartbeat answers;
  - printed text and results are returned, state is kept, and counts rise;
  - `ZeroDivisionError` comes back as an error output;
  - Markdown display data and updates by display id work;
  - `input()` goes to the handler and its answer comes back;
  - pandas DataFrames come with display data;
  - no message failed its signature check;
  - shutdown removes the connection file;
- **interrupt and crash (Unix):**
  - a `time.sleep` cell is interrupted within 20 s and the kernel stays usable;
  - a process that exits during a cell is reported as died, not waited on;
- **the SDK:**
  - `write`, `table`, `sql`, `params` and `output` reach the handler;
  - an error from the app is raised in Python;
  - the planned calls say they are not available;
- **missing pieces are reported:**
  - a missing interpreter fails the probe;
  - a virtual environment without ipykernel starts no kernel and says why;
- **environments are offline only:**
  - bad and duplicate names are refused;
  - a wheel built in the test installs and is listed and exported;
  - a package that would need an index fails;
  - a requirements file with a wheel folder reinstalls;
  - a package name with shell text is refused;
  - removal moves the folder aside.

Other crates:

- `crates/warehouse/tests/scenario.rs`: `tables_and_queries_export_to_parquet`, the exchange format of the SDK.
- `crates/bridge/tests/notebooks.rs`, with a real app state and kernel:
  - the interpreter is chosen and checked;
  - notebooks need a project, names and paths are validated, and paths outside `notebooks/` are refused;
  - a created notebook is trusted;
  - a cell reads a query with `hds.sql`, writes a table with `hds.write`, records `hds.output` and reads `hds.params`, and the table is in the warehouse;
  - without a warehouse the SDK says what to do;
  - `input()` waits for the UI's answer;
  - SQL cells return a data resource, report errors, and need a warehouse;
  - saving keeps trust and outputs;
  - a code change made on disk takes trust away, so both kernel runs and SQL are refused;
  - saving an untrusted notebook does not trust it, and trusting allows runs again;
  - imports start untrusted with de-duplicated names;
  - restart forgets variables, and shutdown stops the process;
  - removal moves the file to `.history`;
  - environments are made from the chosen Python.

### New widget tests

`test/notebook_test.dart` (15), on the fake engine:

- without a project the workspace asks for one, and Ctrl+9 opens it;
- a new notebook:
  - runs Python and keeps the execution count;
  - Shift+Enter runs and advances;
  - saves itself;
  - leaving the project shuts the kernel down;
- an imported notebook is read-only until trusted:
  - Ctrl+Enter is refused;
  - saving does not trust it;
  - Trust asks first;
  - a second import gets a new name;
- SQL cells need a warehouse and show their result as a table;
- `input()` is answered in the cell, and Run All stops at the first error. Errors are shown without colour codes;
- kernel lifecycle:
  - a long cell is interrupted;
  - restart asks first;
  - a crashed kernel is shown stopped and the next run starts a new one;
  - shut down;
- a kernel that cannot start is reported;
- the Python interpreter is chosen by file, refused when it is not Python, and cleared;
- environments:
  - are created;
  - get a wheel, then a requirements file with a folder of wheels;
  - export;
  - uninstall a package after confirmation;
  - are used by the notebook's kernel;
  - are moved aside, which stops the kernel and returns the notebook to the base Python;
- parameters must be a JSON object, are kept in the notebook metadata, and `hds.output` values are shown;
- cells are added, retyped, moved and deleted. The list's cell count follows. Removing a notebook asks first;
- HTML outputs are never rendered;
- the editor fits a 1280×720 window with long names;
- inline Markdown: bold, italic, code and inert links, with underscores left alone;
- a Markdown cell is rendered when not selected and edited when selected.

### End to end

`engine_e2e_test.dart`, with the real engine and a real kernel:

1. A notebook is created through the UI.
2. A Python cell reads a warehouse table with `hds.table`, writes a doubled copy with `hds.write`, records `hds.output(total=200)`, and asks for `input()`, which is answered in the cell.
3. A SQL cell sums the written table (200).
4. A failing cell keeps the kernel and its variables.
5. A `time.sleep(60)` cell is interrupted.
6. The saved file is nbformat 4, with the execution count and warehouse.
7. A copy imported from outside the project is untrusted and shows the trust banner, and opening it stopped the kernel.

### Not verified

- Windows and macOS (no CI run, by instruction). Interrupt is known not to work on Windows (HDS-041).
- A bundled Python and the packaging spike.
- Pythons other than 3.13.
- Large outputs in the UI beyond the unit-tested caps.

## Run pipeline activity (Phase 5, ADR-0037, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. No bridge API changed.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge` | pass: 109 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| `flutter test test/pipelines_test.dart test/golden_test.dart` | pass, 18 tests. New: 1 |

### New tests

- `crates/runtime/tests/pipelines.rs`: **execute_pipeline_runs_a_child_with_parameters** (the child runs both its activities with the variable set, then the parent continues; the summary output; a failed child fails the activity with the child's failure, handled `on failure`; a loop through two other pipelines, an unknown variable and a missing pipeline fail with exact messages; a pinned copy runs instead of the host's file; validation of an empty id, the pipeline itself and an unnamed parameter).
- `crates/service/tests/runtime.rs`: **schedules_pin_called_pipelines_and_refuse_loops** (a three-level tree is embedded as it is; a later edit of the leaf file does not reach the pinned copy; a loop through files is refused as `pipeline middle would run itself (top → middle → leaf → middle)`; a missing child is refused).
- `apps/desktop/test/pipelines_test.dart`: **a Run pipeline activity runs another pipeline of the project with variables** (the pipeline being edited is not offered; choosing one clears the issue and names it; variables that are not a JSON object are refused; an object is saved and described).

Not verified: a scheduled run of a pipeline with a pinned child in the background runtime process (the shared executor and pinning are tested directly).

## Full local verification and handuFORGE rename: release 0.2.0-alpha.1 (2026-12-21)

The run on Linux (Ubuntu container, Xvfb), version 0.2.0-alpha.1. It ran on commit `3a9acf7` (the rename), with `f9709bb` (the two test fixes) before it.

The environment:
- PostgreSQL and MariaDB running locally;
- `HDS_TEST_PYTHON` and `HDS_TEST_SPARK_BUNDLE` pointing at a bundle built by `bundle_python.sh` and `bundle_spark.sh`.

| Step | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked` (with Python, Spark, PostgreSQL and MySQL) | 445 passed, 0 failed |
| `cargo test -p hds-connectors -- --include-ignored` (live servers) | 26 passed |
| `cargo +1.89 check --workspace --locked` (MSRV) | ok |
| `design_system`: format, analyze, test | clean, clean, 27 passed |
| `data_grid`: format, analyze, test | clean, clean, 10 passed |
| `sql_editor`: format, analyze, test | clean, clean, 28 passed |
| App: format, analyze, `flutter test` | clean, clean, 230 passed |
| `integration_test/engine_e2e_test.dart` (real engine, Linux) | 13 passed |
| `integration_test/modeler_ui_test.dart` | 1 passed |
| `integration_test/prep_ui_test.dart` | 1 passed |
| `integration_test/ui_tour_test.dart` | 1 passed |

### Problems the earlier run found, now fixed

- **HDS-101.** The SQL Studio integration test hung for 12 minutes and more, in two runs. Instrumenting it showed that `run()` was waiting on the confirmation dialog that HDS-081 added. The test now answers the dialog.
- **HDS-102.** The Spark kernel test failed in 1 of 2 runs because Spark's timestamped log lines contained "36". After the fix it passed in 3 runs out of 3.

### The rename (ADR-0055)

New tests:
- `names_from_before_the_rename_are_read` (updater): old release names are still read.
- `units_written_before_the_rename_are_still_ours` (systemd marker).
- `packages/design_system/test/spinner_test.dart` (4 tests): the spinner, the activity bar and the loading view.
- In `test/window_frame_test.dart`, the splash test now checks the logo, "Starting…", the spinner and the version. Once the engine starts, the splash is gone and the title bar's top-left mark holds the logo, "handuFORGE" and the version.
- New golden `splash.png`. The goldens `home_*.png` and `sql_studio_*.png` were regenerated with the new title bar, and the design system's `surfaces_*.png` with the new spinner on a busy tab.

All goldens were checked by eye. In the first version, the light theme's dark gold "FORGE" was hard to read on the dark title bar; the gold is now chosen by the title bar's colour.

The Linux debug build is named `handu_forge`, and the integration tests ran on it.

### Release run 1 stopped at clippy (HDS-103)

The first release run, on merge commit `4567ea7`, stopped at CI's "Rust format & clippy". CI uses Rust 1.100.1, and its new lint `chunks_exact_to_as_chunks` flagged `crates/git/src/scan.rs`. Nothing was published.

After the fix:
- `cargo +1.100.1 fmt --all -- --check` and `cargo +1.100.1 clippy --workspace --all-targets --locked -- -D warnings`: clean;
- `cargo +1.89 check -p hds-git`: ok;
- `cargo test -p hds-git`: 25 passed.

### Release run 2 stopped at the Rust tests (HDS-104)

The second release run, on merge commit `c115cbf`, stopped at CI's "Rust tests (ubuntu-24.04)": `the_app_defers_to_the_background_runtime_and_runs_go_there` did not find `hds-runtime`, because Cargo in Rust 1.100 puts test executables under `target/debug/build/<crate>/<hash>/`. Nothing was published.

After the fix, with the toolchain CI uses:
- `cargo +1.100.1 fmt --all -- --check`: clean;
- `cargo +1.100.1 test --workspace --locked --no-fail-fast`: 445 passed, 0 failed.

### Release run 3 stopped at the Windows Rust tests (HDS-105)

The third release run, on merge commit `0017e3d`, passed the Linux Rust tests (HDS-104 fixed) but stopped at "Rust tests (windows-latest)": `crates/bridge/tests/scenario_g.rs` used `std::os::unix`, which Windows does not have. Nothing was published.

After the fix:
- `cargo +1.100.1 check --workspace --tests --locked --keep-going` for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin`: clean. C and C++ sources were not compiled (stand-in compilers), so this checks the Rust code only, not linking or running.
- `cargo +1.100.1 fmt --all -- --check` and `cargo +1.100.1 clippy -p hds_bridge --tests -- -D warnings`: clean;
- `cargo +1.100.1 test -p hds_bridge --test scenario_g`: 1 passed.

The Windows and macOS tests themselves run only in the release workflow.

### Release run 4 stopped at the Windows Rust tests (HDS-106, HDS-107)

The fourth release run, on merge commit `5fbd9f7`, stopped at "Rust tests (windows-latest)": Git for Windows checks files out with CRLF, and `crates/git/tests/scenario.rs` compared text byte for byte. Nothing was published. Every test added since 0.1.0-alpha.4 was then audited for Windows and macOS assumptions (fixes listed in HDS-106).

With Rust 1.100.1, here:
- `cargo fmt --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean;
- `cargo check --workspace --tests --locked` for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin` (stand-in C compilers; Rust code only): clean;
- `cargo test --workspace --locked --no-fail-fast`: 448 passed, 0 failed;
- the same with a Git configuration of `core.autocrlf=true` (as on Git for Windows), which reproduced both Windows failures before the fix: 447 passed, 1 failed with "Text file busy", a race in a test unrelated to line endings (HDS-107, fixed; `ipc` then passed 5 runs in a row).

The Windows and macOS tests themselves run in CI; this release was preceded by one CI run on `dev`, started by hand.

### CI run on `dev` before release (HDS-108)

Started by hand on `dev` at `0c983d1`, agreed with the owner, before merging to `main`:
- version, format & clippy, MSRV 1.89: passed;
- Rust tests on ubuntu-24.04, windows-latest and macos-latest: passed. macOS's first attempt was never given a runner by GitHub ("not acquired by Runner … capacity constraints") and was re-run;
- database connectors against real servers: passed;
- Flutter analyze & test: failed before the tests ran, because GTK, X11 and Xi development packages were missing (HDS-108, fixed in the workflow).

Second run on `dev` at `6bf9f11` (run 50852015628):
- version, format & clippy, MSRV 1.89, Rust tests on all three platforms, database connectors: passed;
- Flutter analyze & test, third-party licences and SBOM: passed;
- Build desktop on ubuntu-24.04 (with the end-to-end test through the real engine) and windows-latest: passed;
- Build desktop on macos-latest: failed at the final link, zlib and iconv undefined from libgit2 (HDS-109, fixed in the podspec). Verified locally only that the link line now names every system library the Apple build scripts ask for; the link itself runs on macOS in CI.

Third run on `dev` at `527de8d` (run 50890837833): every job passed, so `dev` was merged to `main`:
- version, format & clippy, MSRV 1.89, Rust tests on ubuntu-24.04, windows-latest and macos-latest, database connectors, Flutter analyze & test, third-party licences and SBOM: passed;
- Build desktop on ubuntu-24.04 (with the end-to-end test through the real engine), windows-latest and macos-latest: passed. The macOS build first went without a runner (GitHub capacity) and passed when re-run, confirming HDS-109.

### First release run of 0.2.0-alpha.1 stopped at the Linux packaging (HDS-110)

Release run 50943616118: prepare and the whole CI suite passed again, including the desktop builds on all three platforms. The Linux package job then stopped at the licence notices (`cargo metadata --offline`), and the run was cancelled before the other package jobs reached the same step.

Checked here before the next attempt:
- `scripts/package/linux.sh 0.2.0-alpha.1` on a renamed copy of a release bundle, with the real bundled Python and Spark downloads: produced the AppImage (717 MB), the `.deb` (654 MB, package `handu-forge`, replacing `handu-data-studio`) and the SBOM; the downloads matched their pinned checksums;
- `third_party.py check` with a fresh Cargo folder holding only the Linux crates: fails as in the release; after `cargo fetch --locked`: 550 components, 0 outside the licence policy;
- the release workflow's checksum and publish shell steps, run with stand-in package files and a stand-in `gh`: SHA256SUMS lists all six files including the SBOM, the release notes come from the 0.2.0-alpha.1 CHANGELOG section, and an unexpected file is still refused.

Not run here: the Windows installer (Inno Setup) and the macOS disk images; they run in the release.

### Linux-only pipeline (ADR-0056), checked locally, 2026-12-22

Not yet run on GitHub. Updated the same day for GitHub's hosted runner (the self-hosted runner option was dropped); the added checks are in the second table.

| Check | Result |
|---|---|
| `actionlint` 1.7 with ShellCheck on `ci.yml` and `release.yml`; ShellCheck (`-S warning`) on `scripts/ci/*.sh` and `scripts/package/*.sh` | clean (after fixing a `grep -q` under `pipefail` race in `linux-deps.sh` and two style findings) |
| `scripts/ci/linux-deps.sh` on Ubuntu 24.04 with every package installed | reports all 16 present, installs nothing. `libfuse2` was dropped: Ubuntu 24.04 renamed it, and appimagetool now runs without FUSE |
| `fetch_pinned.sh` through `appimage_tools.sh` | cold cache downloads and caches; warm cache reuses; a corrupted cache entry is downloaded again and replaced; a wrong pinned checksum fails and caches nothing |
| `linux.sh 0.2.0-alpha.1` with `HDS_RUNTIME_PREBUILT=1` and `HDS_DOWNLOAD_CACHE`, real Python, JRE and Spark, on a renamed copy of an earlier release bundle | cold: passed in 1194 s; warm (every download from the cache): passed in 232 s. AppImage 716,810,744 bytes, `.deb` 653,983,608 bytes, SBOM; no FUSE warning |
| The release gate (`prepare` step `ci`) against the real repository, read-only | refuses the merge of PR #20, which had no CI run on the pull request; refuses a commit that is not a pull-request merge; finds a passed CI run by its head commit |

Not checked here: the jobs themselves on a runner (service containers, the artifact hand-over between the CI and release runs, the publish job).

| Check (hosted-runner revision) | Result |
|---|---|
| `actionlint` with ShellCheck on both workflows; ShellCheck on `scripts/ci/*.sh`, `scripts/package/*.sh`; `dart analyze` of the patched cargokit `builder.dart` | clean |
| End-to-end tests on a profile (AOT) app with `flutter drive` | 6 of 13 engine tests failed: every test that types text. Cause found in Flutter: `TextInput` accepts the test client id `-1` only inside an `assert`, so on profile and release apps `enterText` types nothing. The profile approach was dropped |
| The CI app-job sequence, run locally with `CARGOKIT_RUST_RELEASE=1` and `CARGOKIT_TOOLCHAIN=1.100.1`: `flutter test integration_test -d linux` (debug app, release engine), `flutter build linux --release`, the runtime into the shared folder, `smoke-bundle.sh` | all integration tests passed (15 passed, 1 skipped: no Python kernel here), 725 s; the release build then compiled nothing (5 s), nor did the runtime (1 s); smoke test passed. The engine library in the tested debug bundle and in the release bundle is byte-identical (SHA-256 `9e8956b0…`) |
| Engine compile, cold, release, into the shared folder (4 cores) | about 17 minutes, once; before this change CI compiled it twice (debug for the tests, release for the bundle) |
| `smoke-bundle.sh` refusals | a debug bundle (missing runtime), an app that exits at once (exit 3), and a bundle with `kernel_blob.bin` are each refused |
| Publish-job file checks, simulated with stand-in files | the right three files pass; an extra file, a missing file and a corrupted download are each refused |

First run on GitHub, CI run 51015772061 on pull request 21: the Rust job failed in Scenario G, because the update-source variables had been made workflow-wide (HDS-111); the app job was skipped. Fixed by scoping them to the app job.

Second run, CI run 51024587298: the Rust job passed format, clippy, every test and every connector test against PostgreSQL, MySQL 8 and MariaDB, then the MSRV check ran out of disk (HDS-112); the app job was skipped. Fixed by freeing disk space first.

Third run, CI run 51033196357 on pull request 21, cold caches: passed. Rust job 56 min (format, clippy, every test, the connectors against PostgreSQL, MySQL 8 and MariaDB, MSRV). App job 43 min: Dart packages and app 295 tests passed; licence policy; end-to-end tests through the release-built engine 15 passed, 1 skipped (no Python kernel), 29.5 min; release app build 88 s; runtime 183 s; smoke test passed (release build, libraries resolved, runtime 0.2.0-alpha.1, app ran 15 s). Bundle artifact 85 MB.

Release run 51053268518 for 0.2.0-alpha.1 (merge of pull request 21): passed in 21 min. prepare 7 s (found CI run 51033196357); package 16.5 min (packaging, AppImage extracted and smoke tested, `.deb` installed, smoke tested and removed); publish 4.5 min (checksums, provenance attestation, draft upload, upload check, publish). Published as a pre-release with the AppImage (716,982,776 bytes), the `.deb` (654,588,058 bytes), the SBOM and `SHA256SUMS`; not signed for the in-app updater, because no update signing key is configured (the release notes say so). Checked afterwards from here: the downloaded SBOM matches `SHA256SUMS`, and GitHub holds a provenance attestation for it.

Not checked here: actions/cache and rust-cache behaviour, `actions/attest-build-provenance`, the draft upload and its check, and installing the `.deb` with apt on the runner.

### Not verified

- The Windows `.ico`, the macOS and iOS icon sets, and the Inno Setup `[InstallDelete]` upgrade path (no Windows or macOS here).
- The `.deb` replacing an installed `handu-data-studio`. `linux.sh` was checked for syntax only; the package is built by the release workflow.

## `hds.emit` custom events (Phase 4/6, ADR-0054, unreleased, 2026-12-21)

Run locally on Linux, with the bundled Python.

| Check | Command | Result |
|---|---|---|
| The SDK sends `emit` and returns the app's answer | `HDS_TEST_PYTHON=… cargo test -p hds-kernel --test kernel` | 9 passed (1 ignored: the bundle-location test) |
| In the Notebooks editor: the event is raised `from notebook <path>` and appears in the schedules' history | `HDS_TEST_PYTHON=… cargo test -p hds_bridge --test notebooks` | 1 passed |
| In a Notebook activity: recorded in `runtime.sqlite` as `from a run of pipeline nightly (notebooks/load.ipynb)`, the id returned; a bad name fails the cell | `HDS_TEST_PYTHON=… cargo test -p hds-service --test notebook` | 8 passed |
| A trigger skips, with the reason, an event raised by a run of its own pipeline, and runs for one from `orders_daily` | `cargo test -p hds-runtime --test events` | 12 passed |

## Spark in local mode (Phase 7, ADR-0053, unreleased, 2026-12-21)

Run locally on Linux 6.18 x86_64, with Java and Spark from the bundle only (`JAVA_HOME` unset).

| Check | Command | Result |
|---|---|---|
| Bundling: the JRE and Spark are downloaded, checked against the pinned SHA-256 and SHA-512, trimmed, pyspark precompiled for the bundled Python | `scripts/package/bundle_spark.sh <dir> linux-x64` | passed, about 40 s; JRE 136 MB, Spark 511 MB, 479 MB as `tar.xz` |
| Spark 3.5.10 tried first: pyspark fails on Python 3.12 (`No module named 'distutils'`), so 4.2.1 is pinned | ad hoc | as recorded in ADR-0053 |
| The runtime is found next to the app only; the kernel's environment says where it is, or why Spark is refused | `cargo test -p hds-kernel --lib spark` | 2 passed |
| In a real kernel: `%%spark_sql 3` shows 3 rows; master `local[*]`, UI off, no packages; under a 2,048 MiB memory limit the driver gets 512 MiB and runs; under 1,024 MiB Spark is refused with the reason; refused when the app says the network is blocked; with the network block on, Spark cannot start even when given its folders | `HDS_TEST_PYTHON=<dir>/python/bin/python3 HDS_TEST_SPARK_BUNDLE=<dir> cargo test -p hds-kernel --test kernel spark` | 1 passed |
| Spark activity: refused before the script without Spark; with Spark, a trusted script reads a warehouse table into Spark, writes a Spark result to the warehouse (2 of 3 rows flagged), reports `local[2]`, UI off, driver on 127.0.0.1, the `%%spark_sql` magic present; refused with the reason when Python is cut off from the network | `… cargo test -p hds-service --test notebook spark` | 1 passed (13.0 s) |
| Both tests again with the whole bundle read-only: nothing written into it (no file newer than a marker) | `chmod -R a-w <dir>`; `find <dir> -newer …` | passed; 0 files |
| No Java process left after the tests | `pgrep -af java` | none |
| The Spark activity round-trips as JSON and is validated like a Python script | `cargo test -p hds-runtime --test pipelines spark` | 1 passed |
| Pipeline editor: the Spark script activity, its script, threads and description | `flutter test test/pipelines_test.dart` | 20 passed |
| Timings | `scripts/bench/spark_local.py` | PERFORMANCE_REPORT.md |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --all -- --check`, `flutter analyze` | clean |

Not run: the full `linux.sh` package build and the release workflow with Spark; the AppImage and `.deb` on a clean system; Windows and macOS (not bundled).

## Shared diagram canvas (Phase 5, ADR-0052, unreleased, 2026-12-21)

Run locally on Linux.

| Check | Command | Result |
|---|---|---|
| Fit keeps every box in view and never zooms above 100 %; centring; the minimap moves the view | `flutter test test/diagram_canvas_test.dart` (packages/design_system) | 3 passed (package: 23 passed) |
| Pipeline editor on the shared canvas: zoom in and out, a drag on empty canvas pans without moving boxes, Fit brings a far box into view, minimap shown; box drag is one undo step; drag-to-link and loop refusal still work | `flutter test test/pipelines_test.dart` | all passed |
| Modeler on the shared canvas, including goldens | `flutter test test/modeler_test.dart test/golden_test.dart` | all passed |
| Lints | `flutter analyze` (app and design_system) | clean |

Not run: Windows and macOS; trackpad pinch on real hardware.

## Bundled Python on Linux (Phase 4/10, ADR-0051, unreleased, 2026-12-21)

Run locally on Linux 6.18 x86_64.

| Check | Command | Result |
|---|---|---|
| Bundling: the runtime is downloaded from its GitHub release, its SHA-256 matches the lock, 32 hash-pinned wheels are installed, bytecode is precompiled, and the licence list is written (39 lines) | `scripts/package/bundle_python.sh <dir> linux-x64` | passed, about 10 s; 535 MB installed, 106 MB as `tar.xz` |
| The app's lookup finds `<exe dir>/python` and not elsewhere; the probe reports 3.12.16, not a venv, with ipykernel, pandas and pyarrow; all kernel tests on the bundled interpreter, including the network block and environments | `HDS_TEST_BUNDLE_DIR=<dir> HDS_TEST_PYTHON=<dir>/python/bin/python3 cargo test -p hds-kernel -- --include-ignored` | 17 + 9 passed |
| Nothing written into the bundle by those runs (the folder made read-only; no file newer than the bundle's licence list) | `find <dir>/python -newer …` | none |
| Notebooks, Notebook/Python pipeline activities and Python quality rules on the bundled interpreter | `HDS_TEST_PYTHON=… cargo test -p hds-service --test notebook`; `cargo test -p hds_bridge --test quality_python --test notebooks` | 6 passed; 1 + 1 passed |
| `scripts/package/linux.sh` syntax | `bash -n` | passed |

Not run: the full `linux.sh` package build and the release workflow with the bundle; the AppImage and `.deb` installed on a clean system; Windows and macOS (not bundled).

## GitHub sign-in with the device flow (Phase 8, ADR-0050, unreleased, 2026-12-21)

Run locally on Linux. The flow was run against a local TLS stand-in (`scripts/github-device-flow-test-server.py`, test CA from docs/development/git-https-test.md), not github.com: no OAuth app is registered yet.

| Check | Command | Result |
|---|---|---|
| GitHub's answers are checked: only a github.com page with no user name; codes, tokens and the token type are validated; unknown error codes and tokens are never echoed. Only https and a configured client id. Offline mode refuses before any request. | `cargo test -p hds-git --lib device` | 4 passed (hds-git: 13 unit tests pass) |
| Against the stand-in over TLS: code, pending, slow down (interval 2 s), token; unknown device code, declined, expired; an untrusted certificate refused | `cargo test -p hds-git --test device -- --include-ignored` | 1 passed |
| Through the bridge: not offered without a build-time client id; no place for the token refused before sending; poll before start refused; signing in saves the token for github.com (the remote shows a token); declined and cancelled save nothing; offline mode refused | `cargo test -p hds_bridge --test github_sign_in -- --include-ignored` | 1 passed (`--test git`: 1 passed) |
| Source Control: the button only on github.com remotes; the code and page shown; pending then signed in, token shown as saved; declined; closing cancels with no further poll; offline reason shown; disabled in a build without a client id | `flutter test test/source_control_test.dart` | 9 passed |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --all -- --check`, `flutter analyze` | clean |

Not run: github.com itself; Windows and macOS.

## Schedules pinned to a Git commit (Phase 8, ADR-0049, unreleased, 2026-12-21)

Run locally on Linux.

| Check | Command | Result |
|---|---|---|
| A commit's named folders are exported (nested files, an older commit's content, other folders left out, an absent folder skipped); an empty, `-`-prefixed, all-zero or unknown name is refused | `cargo test -p hds-git --test scenario a_commit_exports_the_folders_it_holds` | passed |
| Pinning without a repository is refused. Pinning to the first commit takes that commit's pipeline (1 activity) while HEAD has 2, and the content hashes differ. Unknown commits and pipelines are refused. The commit's recipe runs; an uncommitted edit is refused; discarding the edit lets it run again. | `cargo test -p hds-service --test runtime a_schedule_pinned_to_a_commit_runs_that_commit_or_refuses` | passed (runtime: 7 passed) |
| Through the bridge, with real runs from the scheduler. No repository: refused. Unknown commit: refused. A schedule pinned to the commit writes "committed" while the working copy says "working copy", and an unpinned schedule writes the working copy. The listing gives the full commit id, and the two schedules are different versions. | `cargo test -p hds_bridge --test scheduler_commit` | 1 passed |
| Existing schedule tests with the new argument | `cargo test -p hds_bridge --test scheduler --test background` | passed |
| The editor's Git commit field: an unknown commit refused with the reason, the pinned commit shown on the page and when editing, cleared back to the working folder | `flutter test test/scheduler_test.dart` | 23 passed |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --all -- --check`, `flutter analyze` | clean |

Not run: Windows and macOS; a repository checked out with `core.autocrlf`.

## Custom Python data-quality rules (Phase 9, ADR-0048, unreleased, 2026-12-21)

Run locally on Linux with a real Python 3, ipykernel, pandas and pyarrow (`HDS_TEST_PYTHON`).

| Check | Command | Result |
|---|---|---|
| Saving checks the code (must define `check(df)`) and the table (warehouse only). Not approved: skipped and not run. Approved: 1 of 4 rows within a 30% share passes, and fails without a threshold, with its sample. Changed code: skipped. An error in the code is the rule's error. | `cargo test -p hds-governance --test quality` | 11 passed |
| A real kernel: rows returned (with NULL kept), a True/False Series, a numpy count. Errors: a string or a bool returned, a NameError, a syntax error, a missing table, each naming its cell. | `cargo test -p hds-service --test notebook` | 6 passed (`python_quality_rules_check_a_warehouse_table`) |
| A Data quality pipeline activity: an unapproved Python rule is skipped and fails the activity; once approved, 2 of 3 rows fail it, recorded with those counts | same | passed (`a_data_quality_activity_runs_python_rules`) |
| Through the bridge: saved and so approved here; without Python an error that says so; with Python, failed 1 of 3 with the sample row; a connection table refused | `cargo test -p hds_bridge --test quality_python --test quality` | 2 passed |
| Quality view: the Custom Python kind with its template and share threshold, a code check message, saving approves, code changed elsewhere is skipped, and Review and Approve shows the Python | `flutter test test/quality_test.dart` | 4 passed |

Not run: Windows and macOS.

## Scenario G: offline operation with traffic capture (Phase 9 exit, unreleased, 2026-12-21)

Run locally on Linux 6.18 with `HDS_TEST_PYTHON` set: `scripts/scenario_g.sh`.
- `unshare --user --net` gives a namespace with only loopback, and no proxy variables.
- `strace -f` traces connect, sendto, sendmsg and sendmmsg.
- The test binary is built with the release source `hhandoo/handu-data-studio`.

| Part | Result |
|---|---|
| Start-up, offline mode on, a SQLite connection and SQL on it, analytics SQL, a data model and its DDL, a warehouse and its queries | passed |
| Notebook with pandas and pyarrow reading the warehouse; a connect to 192.0.2.1:443 from the kernel refused with errno 13 | passed |
| A pipeline with a Python script activity, run by a schedule (in-app scheduler), wrote its table | passed |
| Local Git commit, push to a folder remote; the HTTPS remote's fetch refused ("offline mode") | passed |
| Update check in offline mode: refused by the policy, no request | passed |
| Audit log listed, and its chain verified | passed |
| Offline mode off, no internet: the update check fails by itself ("could not reach GitHub: … Temporary failure in name resolution"); SQL, the warehouse and Git commits still work | passed |
| Captured traffic while offline mode was on | loopback ×32, netlink ×28, Unix ×3; 1 connect refused by the Python block (192.0.2.1:443); **no other destination** |
| Captured traffic after offline mode was turned off | 12 attempts, all DNS (UDP port 53) to the container's resolvers, none could succeed |
| The checker itself | the first run flagged the refused 192.0.2.1 connect as outside traffic; the checker now lists refused (EACCES/EPERM) connects apart. A first attempt also showed the session's HTTPS proxy reached through loopback; the script now removes proxy variables |

The same test also passes in an ordinary `cargo test -p hds_bridge --test scenario_g`, built without the release source.

Not covered:
- Spark (not built);
- the separate `hds-runtime` process (the in-app scheduler ran the schedule);
- Windows and macOS;
- operating-system notifications (the app shows notices inside its window only).

## Python network block (Phase 9, D14, ADR-0047, unreleased, 2026-12-21)

Run locally on Linux 6.18 (x86-64, Landlock ABI 7), with a real Python 3 and ipykernel (`HDS_TEST_PYTHON`).

| Check | Command | Result |
|---|---|---|
| A cut-off kernel is refused TCP to a local server, binding another port, UDP and UDP6 sockets, TCP Fast Open, and a subprocess's connection. Unix sockets, cells and the `hds` SDK still work, and the server receives nothing. An unblocked kernel does reach the same server. | `cargo test -p hds-kernel --test kernel` | 8 passed (`a_kernel_without_network_access_cannot_reach_any_host`) |
| Offline mode or the preference sets the block | `cargo test -p hds-service --lib notebook` | passed (`kernel_limits_come_from_the_app_preferences`) |
| The Python panel button and status line, including offline mode and the "cannot enforce" message | `flutter test test/notebook_test.dart` | 18 passed |
| Standalone prototype of the bootstrap: SCTP refused as well | script in the session scratchpad | refused (`EAFNOSUPPORT`) |

Not verified here:
- Linux older than 6.7 (the start is refused with "Landlock network rules need Linux 6.7 or later");
- arm64;
- Windows and macOS, where the start is refused by design. The `cfg(not(linux))` test was not run.

## Soak, benchmarks and restart after upgrade (Phase 11, unreleased, 2026-12-21)

| Check | Result |
| --- | --- |
| `crates/runtime/tests/soak.rs`: a simulated week (25 March to 1 April 2026), stepped one minute at a time, with:<br>- a trigger every 15 minutes;<br>- one every 6 hours;<br>- daily 06:00 Europe/London;<br>- hourly with a failing pipeline;<br>- a clean restart on day 4 and a 3-hour sleep on day 6.<br>Each occurrence is checked to be decided once, run counts and states are checked against the expected values, and nothing may be left running. | Passed, in 8.0 s for 9,901 steps and 862 runs:<br>- 661 + 11 skipped;<br>- 28;<br>- 166 failed + 2 skipped;<br>- 7, at 06:00 UTC before 29 March and 05:00 UTC after.<br>Threads 2 → 2, RSS 11.9 → 14.2 MiB, `runtime.sqlite` 4.5 MiB (about 5.5 KB a run, never pruned: KNOWN_ISSUES.md). |
| `crates/file_engine/tests/bench.rs` with 1 M and 10 M rows (release build) | Passed. Timings in PERFORMANCE_REPORT.md |
| HDS-100: `kill -TERM` of a running `hds-runtime` | Exit status 75 (`the_runtime_process_leads_runs_and_stops_while_the_app_defers`). `stop --drain` still exits 0 and lets the run finish. The unit text has `SuccessExitStatus=75` and `RestartForceExitStatus=75`. |
| `cargo test -p hds-service` with PostgreSQL 16 | 22 passed |

**Not run:**
- systemd acting on these unit lines: there is no systemd user session in the container;
- a real process over seven real days.

## Accessibility audit (Phase 11, unreleased, 2026-12-21)

New test `apps/desktop/test/accessibility_test.dart`. It covers all 13 workspaces, in the light and dark themes, with a project open, a file in the Explorer and a SQL result, against the fake engine. Each workspace is checked with:
- `textContrastGuideline`: WCAG AA, 4.5:1, or 3:1 for large text;
- `labeledTapTargetGuideline`;
- a 24 by 24 px target guideline (WCAG 2.2, 2.5.8). Read-only selectable text is skipped under the criterion's inline exception.

It also checks layout without overflow at 1280×720.

| Run | Result |
| --- | --- |
| First run, before fixes | Failed. Contrast failures:<br>- dark primary buttons (3.20:1);<br>- NULL grid markers (2.44:1 light, 3.33:1 dark);<br>- the light "Running" chip (4.38:1);<br>- dark selected accent text (4.29:1).<br>Unlabelled: the three Settings switches. Targets under 24 px: buttons (22), text buttons (20), status-bar items (16), the Catalogue search field (22). Recorded as HDS-097, 098 and 099. Overflow: none. |
| After the fixes | 3 passed |
| `flutter test` (app) | 222 passed. The four app goldens and the two design-system goldens were regenerated for the new colours and heights, and inspected. |
| `flutter analyze`, `dart format --set-exit-if-changed` (app, design_system) | clean |

**Not covered:**
- screen readers on real systems (NVDA, VoiceOver, Orca);
- keyboard-only use beyond the existing keyboard test;
- dialogs and menus while open;
- Windows and macOS rendering;
- the title-bar menus' size is not measured by the guideline, which skips nodes at the window edge.

## Packaging: SBOM, notices, Linux runtime, draining stops (Phase 10, ADR-0046, unreleased, 2026-12-21)

All checks were run in the Linux container (Ubuntu 24.04, x86-64). They were not run on Windows or macOS.

| Check | Result |
| --- | --- |
| `python3 scripts/release/test_third_party.py`: SPDX expression rules, licence classification, and against the real lock files: the policy check, the SBOM (CycloneDX 1.5) and the notices | 6 passed |
| `third_party.py check` on the shipped dependency graph | 550 components (474 crates, 74 pub packages, 2 fonts); none outside the policy |
| `flutter build linux --release`, then `SKIP_APPIMAGE=1 scripts/package/linux.sh 0.1.0-alpha.4 dist` | Built `handu-data-studio-0.1.0-alpha.4-linux-x64.deb` (64 MB) and `handu-data-studio-0.1.0-alpha.4-sbom.cdx.json` (550 components) |
| `dpkg-deb -c` / `-I` on the `.deb` | Contains `opt/handu-data-studio/lib/hds-runtime` (103 MB, debug info stripped; DuckDB is linked in, as in `libhds_bridge.so`), `THIRD_PARTY_NOTICES.txt`, `LICENSE`, `NOTICE` and a `prerm` script. The unpacked `hds-runtime` prints its usage. |
| `prerm` against a live `hds-runtime run` (temporary data folders) | The runtime logged "background runtime draining", then "stopping", and exited 0; prerm returned after about 1 s |
| `draining_starts_nothing_new_and_waits_for_runs_in_progress` (`crates/runtime/tests/jobs.rs`) | passed |
| `a_draining_stop_lets_the_run_in_progress_finish` (`crates/service/tests/runtime.rs`): the real binary, a 3 s Wait activity, `stop --drain`, and the run recorded as succeeded | passed |
| `cargo test -p hds-runtime -p hds-service -p hds-scheduler` | 103 passed |
| `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` | clean |

**Not run:**
- the AppImage (appimagetool is not installed here; CI builds it);
- installing the `.deb` with `dpkg -i`, an upgrade between two versions, and an uninstall on a clean machine (the Phase 10 exit tests);
- the Windows and macOS notices step in `release.yml`;
- the new CI job `licences`.

## Login and resume triggers (Phase 6, ADR-0045, unreleased, 2026-12-21)

Environment: Linux x86_64 container, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. No bridge API changed.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-scheduler -p hds-runtime -p hds-service -p hds_bridge` | pass: 125 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 219 tests. New: 1 |

New tests:
- `crates/runtime/tests/events.rs`: **logins_and_waking_from_sleep_start_their_triggers_once**, with a fake session source. It covers:
  - without a reader the trigger shows "logins cannot be seen on this system yet";
  - a session from before the trigger was saved does not count;
  - a new local session starts both login triggers once, with the reason;
  - a remote session starts only the trigger that counts them;
  - an unreadable source is the trigger's problem;
  - a noted wake starts the resume trigger once, saying how long the computer slept.
- `crates/runtime/tests/events.rs`: **logind_session_files_and_sleep_gaps_are_read_carefully**. It covers:
  - parsing a logind session file, and refusing another user, the login screen, a missing start time and garbage;
  - the folder reader skipping `.ref` files, directories and other users;
  - a missing folder;
  - the sleep-gap rule (90 s), and how sleep lengths are described.
- `apps/desktop/test/scheduler_test.dart`: **login and wake triggers save and say what they count**. The draft round trip also covers both kinds.

Not verified:
- A real login: this container has no systemd-logind (`/run/systemd/sessions` does not exist). The reader is tested on files in logind's format.
- A real suspend and resume. The loop's check uses the tested rule; the clocks themselves are the operating system's.
- Windows and macOS: no login reader there; resume detection is not verified.

## Custom-event triggers (Phase 6, ADR-0044, unreleased, 2026-12-21)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. Bridge bindings regenerated (`scheduler_raise_event`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-scheduler -p hds-runtime -p hds-service -p hds_bridge` | pass: 123 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 218 tests. New: 2 |

New tests:
- `crates/runtime/tests/events.rs`: **custom_events_start_the_triggers_waiting_for_them_once_each**. It covers:
  - an event raised before the trigger was saved does not count;
  - an event raised from the app starts one run (`event: Orders`) with its reason;
  - later steps that look back over the last minute do not run it again;
  - two events raised through a second `Ledger` on the same file, as the command line does, start two runs;
  - names match exactly, not by prefix; another trigger's event is not started;
  - an event raised while the trigger is off does not count when it is turned back on;
  - the event shows in the history;
  - bad names are refused both when raised and when saved.
- `crates/service/tests/events.rs`: **the_command_line_raises_events_into_the_shared_ledger**. It runs the real `hds-runtime raise-event` binary:
  - the event is recorded with source "from the command line";
  - the output says the runtime is not running;
  - a bad name fails with the reason and records nothing;
  - a missing name exits with code 2.
- `apps/desktop/test/scheduler_test.dart`:
  - **a custom-event trigger stores its name and refuses names the engine would**;
  - **a custom-event trigger waits for an event raised from the page or the command line** (the editor, the note with the command, saving, Raise event and its notice, and the button turned off for a trigger that is off).

Not verified:
- The command line waking a running background runtime. The `poke` call is the one tested in `runtime.rs`.
- Windows and macOS.

## SQL-condition triggers (Phase 6, ADR-0043, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. No bridge API changed, so the bindings were not regenerated.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-scheduler -p hds-runtime -p hds-service -p hds_bridge` | pass: 121 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 216 tests. New: 2 |

New tests:
- `crates/runtime/tests/events.rs`: **sql_conditions_start_runs_when_they_turn_true_or_change_and_keep_no_values**, with a fake probe. It covers:
  - the first check is a baseline;
  - `becomes_true` runs once per false-to-true change, and `changes` runs on each new value;
  - the ledger holds a hash, never the value;
  - checks wait for their interval;
  - a failing probe is shown as the trigger's problem and starts nothing;
  - NULL does not hold for `becomes_true` and counts as a change for `changes`;
  - an edited definition starts a new baseline.
- `crates/service/tests/conditions.rs`: **conditions_read_one_value_and_refuse_writes**, on a real SQLite file. It covers:
  - the first value is read, with a trailing `;` allowed;
  - no row, NULL and 0 do not hold;
  - a trailing comment cannot swallow the row limit;
  - `DELETE`, `UPDATE` and a stacked `SELECT 1; DELETE …` are refused before they run, and the table is unchanged;
  - the save-time check is done when the connection can be reached and left for later otherwise.
- `apps/desktop/test/scheduler_test.dart`:
  - **a SQL condition stores its query, cadence and when it runs, and says what is missing** (JSON round trip, description, local problems);
  - **a SQL-condition trigger checks a query on a connection and the engine refuses writes** (editor fields, the note, a refused `DELETE` shown without saving, the saved definition, the facts, the problem line).

Not verified:
- A condition on PostgreSQL or MySQL. The wrapper is plain `SELECT … LIMIT 1`, which both accept, but no live test ran.
- A condition checked by the background runtime process. The wiring is the same `SqlConditions` over `UnattendedConnections`.
- Windows and macOS.

## Schedules calendar (Phase 6, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. Bridge bindings regenerated (`scheduler_calendar`, `CalendarEntryDto`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-scheduler -p hds-runtime -p hds_bridge` | pass: 100 passed, 0 failed |
| App: `flutter analyze`; `flutter test` (all) | pass, 214 tests. New: 1 |

New tests:
- `crates/runtime/tests/jobs.rs`: **the_calendar_lists_runs_in_range_with_window_notes_and_saving_checks_windows**. It covers:
  - the range bounds;
  - window notes;
  - the limit;
  - the active period;
  - event triggers having no entries;
  - save-time refusal of bad windows and of windows on event triggers.
- `apps/desktop/test/scheduler_test.dart`: **the calendar lists the week's runs by day and opens a trigger**. It also covers the empty calendar and an error.

## Maintenance windows (Phase 6, ADR-0042, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. Bridge bindings regenerated (`PreviewDto.maintenance`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-scheduler -p hds-runtime -p hds_bridge` | pass: 99 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 213 tests. New: 1 |

### New tests

- `crates/scheduler/src/maintenance.rs`:
  - **windows_cover_their_days_and_cross_midnight**;
  - **dst_changes_never_shorten_a_window** (Europe/Berlin gap and fold, 2027);
  - **bad_windows_are_refused_with_the_reason**.
- `crates/scheduler/tests/scenarios.rs`: **maintenance_windows_hold_or_skip_runs_and_say_why**. This uses an injected clock and a real `runtime.sqlite`, with hourly triggers and a 02:00–04:00 window:
  - nothing starts inside the window;
  - held triggers wake at its end;
  - at the end, the default policy runs 04:00 and skips the held runs, and "catch up" runs them;
  - each decision names the window;
  - a window that does not compile makes the trigger invalid.
- `apps/desktop/test/scheduler_test.dart`: **maintenance windows are added, previewed, saved and kept for timed triggers only**.

Not verified: the background runtime process across a real window (it runs the same `Scheduler::tick`).

## Pipeline canvas: drag to connect (Phase 5, unreleased, 2026-12-20)

Environment: Linux x86_64, Flutter 3.50.3. App-only change; nothing was pushed and nothing ran on GitHub.

| Check | Result |
| --- | --- |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test test/pipelines_test.dart test/golden_test.dart` | pass, 22 tests. New: 1 |

New test, in `apps/desktop/test/pipelines_test.dart`: **dragging from a box's handle onto another box links them, and loops are refused**. It covers:
- a link added as one undo step, with the target selected;
- a duplicate link refused with the reason;
- a link that would make a loop refused with the reason;
- a drop on empty canvas changing nothing.

Not verified: mouse use on Windows and macOS (the gesture is the same Flutter pan gesture as moving a box).

## Load to warehouse activity and Scenario A (Phase 5 exit, ADR-0041, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3, local PostgreSQL 16 (`HDS_TEST_PG`) and MariaDB (`HDS_TEST_MYSQL`), Python 3.13 with ipykernel (`HDS_TEST_PYTHON`). Nothing was pushed and nothing ran on GitHub. No bridge change.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge -p hds-warehouse` with the variables above | pass: 126 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 211 tests. New: 1 |

The first Scenario A run failed: the customers table was missing when the rules were checked, although both loads reported success. Two loads ran in parallel on two DuckDB instances of one file in one process, and one load's writes were lost (HDS-096). After the fix, the scenario passes.

### New tests

- `crates/service/tests/scenario_a.rs`: **scenario_a_sqlite_and_postgres_into_the_warehouse_with_checks**. A published pipeline, run through the run store as a schedule runs it, with the connections the background runtime may open, does the following:
  - copies orders from SQLite and customers from PostgreSQL to files;
  - merges and replaces them into a warehouse;
  - checks three data-quality rules there;
  - writes a summary only when the merge inserted rows.

  A second run after source changes updates one order and adds one. A third run with no new rows skips the summary. A NULL amount fails the run at the check.
- `crates/service/src/quality.rs`: **activities_at_the_same_time_share_one_open_warehouse**.
- `crates/runtime/tests/pipelines.rs`: **warehouse_load_activities_round_trip_and_validate_their_mode**.
- `apps/desktop/test/pipelines_test.dart`: **a Load to warehouse activity loads a file into a table, merge keys included**.

Not verified:
- Scenario A in CI (paused by the owner);
- the hds-runtime process itself (the test uses the same host and warehouses in-process);
- Windows and macOS.

## Kernel limits (Phase 4/9, D14, ADR-0040, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3, Python 3.13 with ipykernel, pyarrow and pandas (`HDS_TEST_PYTHON`). Nothing was pushed and nothing ran on GitHub. Bridge bindings regenerated (`python_set_limits`, limit fields on `PythonStatusDto`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge -p hds-kernel` with `HDS_TEST_PYTHON` | pass: 137 passed, 0 failed |
| `cargo test -p hds-kernel --test kernel`, 20 runs in a row after the connection retry | 20 of 20 passed (before it, 1 of 4 runs failed at a kernel start with "Connection reset by peer") |
| App: `dart format -l 140`, `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 210 tests. New: 1 |

### New tests

- `crates/kernel/tests/kernel.rs`: **kernels_run_within_their_memory_and_processor_limits** (real kernel: both limits are hard limits the kernel cannot raise; a 2 GiB allocation under a 1 GiB limit raises `MemoryError` and the kernel goes on; a busy loop past 3 s of processor time is stopped by the system and reported as a crash).
- `crates/service/src/notebook.rs`: **kernel_limits_come_from_the_app_preferences**.
- `apps/desktop/test/notebook_test.dart`: **kernel memory and processor time limits are set, checked and cleared**.

Not verified: Windows (not enforced, by design for now) and macOS. The root cause of the reset connection was not proven; the retry made 20 consecutive runs pass.

## Python script activity (Phase 5, ADR-0039, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3, Python 3.13 with ipykernel, pyarrow and pandas (`HDS_TEST_PYTHON`). Nothing was pushed and nothing ran on GitHub. Bridge bindings regenerated (`scripts_list`, `script_open`, `script_trust`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge -p hds-kernel` with `HDS_TEST_PYTHON` | pass: 135 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| App: `flutter test` (all) | pass, 209 tests. New: 1 |

### New tests

- `crates/service/tests/notebook.rs`: **a_trusted_script_runs_once_reviewed_and_pinned** (real kernel: a new script is refused as untrusted; once trusted it reads the warehouse and its parameters and sets its output; a schedule pins it; a change is refused as untrusted, and once re-trusted as changed since the schedule was saved; a raised error is one line; paths outside `scripts/` are refused).
- `crates/runtime/tests/pipelines.rs`: **python_script_activities_round_trip_and_validate_their_path**.
- `apps/desktop/test/pipelines_test.dart`: **a Python script activity shows the script for review and trusts exactly what was shown** (a change on disk after it was shown is refused, then shown; trusting the shown text works).

Not verified: the bridge's `scripts_list`/`script_open`/`script_trust` against a real project folder (the service functions they call are tested; the app test uses the fake engine). Windows and macOS were not run.

## For each and Until (Phase 5, ADR-0038, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. No bridge API changed.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge` | pass: 110 passed, 0 failed |
| App: `dart format -l 140`, `flutter analyze` | pass |
| `flutter test test/pipelines_test.dart test/golden_test.dart` | pass, 19 tests. New: 1 |

### New tests

- `crates/runtime/tests/pipelines.rs`: **for_each_runs_a_child_per_item_and_until_repeats_one** (one run per item in order; 20 items 4 at a time each run exactly once; a failed item stops later items with `item 2 of 3: …`; an empty list, a text and a missing value; a list from an earlier output; Until stops on the third run of a counting child with its variables carried forward and two 2-second waits; a test of the child's output; a test that never holds and one with no value; validation messages; documents round-trip with defaults left out).
- `crates/service/tests/runtime.rs`: **schedules_pin_called_pipelines_and_refuse_loops** now also checks that ForEach and Until activities get pinned copies.
- `apps/desktop/test/pipelines_test.dart`: **For each and Until activities run another pipeline over a list and until a test holds**.

## If activity (Phase 5, ADR-0036, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. No bridge API changed.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --locked -p hds-runtime -p hds-governance -p hds-service -p hds_bridge` | pass: 107 passed, 0 failed |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| `flutter test test/pipelines_test.dart test/golden_test.dart` | pass, 17 tests. New: 1 |

### New tests

- `crates/runtime/src/condition.rs` (2): **references_are_dotted_paths_of_two_kinds** (eight malformed references refused); **comparisons** (numbers by value, ordering, text and list `contains`, list indexes in paths, `empty`/`not_empty` on missing values, `ne` on a missing value, and errors for a missing value with `eq`, a number ordered against a text, and `contains` on a number).
- `crates/runtime/tests/pipelines.rs`: **if_activities_choose_a_branch** (the document form round-trips; with 250 rows the true branch and what follows it run and the false branch is skipped with its reason; with 3 rows the reverse; a variable test; a test that cannot be made fails the activity, skips its branch and fails the run; validation reports a bad reference, a missing variable, an output not upstream, a value given to "is empty", and `when true` on a non-If).
- `apps/desktop/test/pipelines_test.dart`: **an If activity tests a value and later activities run when it is true or false** (reference trimmed; JSON and plain-word values; "is empty" removes the value and its field; "when true" is offered only on a dependency to an If and is saved as condition `true`).

## Notebook activity (Phases 4 and 5, ADR-0035, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3, `HDS_TEST_PYTHON` = Python 3.13.18 with ipykernel, pyarrow and pandas. Nothing was pushed and nothing ran on GitHub. No bridge API changed, so the bindings were not regenerated.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass (a first attempt stopped when the disk filled; build caches were cleared and it passed) |
| `cargo test --locked -p hds_bridge -p hds-runtime -p hds-governance -p hds-service -p hds-kernel`, with `HDS_TEST_PYTHON` | pass: 127 passed, 0 failed (real kernels included) |
| App: `dart format -l 140` (hand-written files), `flutter analyze` | pass |
| `flutter test test/pipelines_test.dart test/golden_test.dart` | pass, 16 tests. New: 1 |

### New tests

- `crates/service/tests/notebook.rs` (3, real kernels):
  - **a_trusted_notebook_runs_with_parameters_and_the_warehouse**: the activity's parameter replaces the notebook's and the other is kept; `hds.table` reads, `hds.write` creates a table that holds 2 rows; output `{cells: 3, outputs: {rows: 2, label: "default"}}`, where Markdown and empty cells did not run; the notebook file has no outputs afterwards; with read-only warehouses (the background runtime) the write fails as `cell 3 of notebooks/daily.ipynb failed: …`.
  - **only_trusted_unchanged_notebooks_of_the_project_run**: an untrusted notebook is refused; `../outside.ipynb`, `notebooks/../x.ipynb`, `/etc/x.ipynb` and `notebooks/x.py` are refused; a schedule-pinned notebook runs, and after a change that was trusted again it is refused as changed since the schedule was saved.
  - **a_failing_cell_input_and_cancelling_end_the_run**: `raise ValueError('bad\nrow')` gives exactly `cell 3 of notebooks/fails.ipynb failed: ValueError: bad row`; `input()` fails the activity; a 120-second cell cancelled after 3 s ends as `cancelled` well within 30 s; no `run-*` staging folder is left.
- `crates/service/src/notebook.rs`: **a_failed_cell_is_told_in_one_bounded_line** (terminal colours and line breaks removed, 500-character limit).
- `crates/runtime/tests/pipelines.rs`: **notebook_activities_round_trip_validate_and_reach_the_host** (the document form and its defaults; empty, `..`, absolute, `.history`, non-`.ipynb` and backslash paths and an unnamed parameter are reported; the host receives the activity).
- `apps/desktop/test/pipelines_test.dart`: **a notebook activity runs a project notebook with parameters** (adding it reports the missing notebook; choosing one clears the issue and describes it; parameters that are not a JSON object are refused and not saved; an object is saved and described; clearing removes it; a notebook that left the project is pointed out).

Not verified: the activity from a schedule in the background runtime process (the shared host is tested directly); Windows and macOS (interrupt is not used: the kernel is shut down).

## Audit log (Phase 9, ADR-0034, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable, Flutter 3.50.3. Nothing was pushed and nothing ran on GitHub. The bridge bindings were regenerated with `flutter_rust_bridge_codegen generate` for the new `api/audit.rs`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` (no live servers, no `HDS_TEST_PYTHON`) | pass: 391 passed, 0 failed, 9 ignored |
| App: `dart format -l 140` (hand-written files), `flutter analyze`, `flutter test` | pass, 204 tests. New: `test/audit_log_test.dart` (2) |

Found and fixed while testing: the category list overflowed its 220-pixel field with "Data-changing SQL" in the test font; it now ellipsizes.

### New tests

- `crates/metadata/src/audit.rs` (5): **entries_chain_and_list_newest_first** (hash chain, paging with `before_id`, category and case-insensitive text filters, `%` searched literally); **the_log_cannot_be_changed_and_tampering_is_found** (UPDATE and DELETE are refused by triggers; an entry changed with the triggers dropped is found by `audit_verify`); **a_removed_entry_is_found**; **fields_are_one_bounded_line** (control and bidi characters, length limits); **upgrading_from_version_2_keeps_connections_and_preferences** (a store at schema 2 with a connection and a preference is migrated to 3, with a backup first, and both survive).
- `crates/bridge/src/audit_log.rs` (2): **urls_lose_credentials** (user, password, query and fragment are removed from a recorded Git URL); **only_statement_kinds_are_kept** (only the kinds of data-changing statements are recorded, never their text or values).
- `apps/desktop/test/audit_log_test.dart` (2): the Settings card opens the log; 253 entries page in 200s, newest first; the category filter and search reach the engine; Verify reports "All 253 entries are intact" and, for a changed entry, "Entry 7 was changed"; export asks where, then confirms "Exported 253 audit entries".

Not verified: the wrappers' records through the real engine end to end (each wrapper calls the same `record` function, unit-tested above); Windows and macOS.

## Security review, part 6: updater and release workflow (unreleased, 2026-12-20)

Defects HDS-092 and HDS-093. Environment as for part 1. Nothing was pushed and nothing ran on GitHub, so the workflow change is checked locally only. No new crate: `tempfile` moved from dev-dependency to dependency of `hds-updater`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`; `cargo test -p hds-updater` | pass, 39 passed (3 new) |
| `release.yml` parses as YAML; `bash -n scripts/package/linux.sh` | pass |
| appimagetool 1.9.1 (SHA-256 `ed4ce84f…4eb0`) and the type2 runtime (SHA-256 `617aa773…8a46`) downloaded here; a test AppDir packaged with `--runtime-file`, with `HTTPS_PROXY` pointed at a closed port, and the AppImage run | pass: built without network and printed its output |

The two hashes were taken from the files served on 2026-12-20, not checked against an upstream checksum; a maintainer can compare them with a download of their own.

### New tests

- `crates/updater/src/download.rs`: **a_download_larger_than_announced_is_cut_off** (an announced size of 4 bytes stops a 14-byte stream, and nothing is left in the version folder); **an_offer_not_newer_than_this_build_is_refused** (0.0.1, the running version itself, and an unparseable version).
- `crates/updater/src/install.rs`: **the_copy_moved_into_place_is_the_one_checked**: a file that no longer matches the verified hash is not installed, the old AppImage is untouched and no staged copy remains; with the right hash it is replaced.

Also in this part: **HDS-094**, `crates/file_engine/src/spreadsheet.rs`: **a_workbook_that_unpacks_to_too_much_is_refused_before_reading** (a hand-made zip declaring 4 GiB is refused; one declaring 4 bytes passes; the existing workbook tests, whose files use data descriptors, still open). **HDS-095**: the action SHAs were read with `git ls-remote` from github.com on 2026-12-20 (annotated tags resolved to their commits), and both workflows parse.

Not verified: the workflow on GitHub (branch rule, environment, pinned tools and actions on the runner); Windows and macOS installers.

## Security review, part 5: content from other people, files and links (unreleased, 2026-12-20)

Defects HDS-080 to HDS-090 fixed; HDS-091 records what is still open. Environment as for part 1; `HDS_TEST_PYTHON` is Python 3.13.18 with ipykernel. Nothing was pushed and nothing ran on GitHub. No new crate in the build: `tempfile` (already used) moved from dev-dependency to dependency of `hds-project` and `hds-kernel`; `hmac`, `getrandom`, `sha2` and `hex` (already in the lock file) were added to `hds-governance`, `hds-core` and `hds-prep`. The bridge bindings were regenerated with `flutter_rust_bridge_codegen generate` for the new `notebook_trust` signature.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test -p hds_bridge -p hds-service -p hds-runtime -p hds-governance -p hds-core -p hds-updater` (real Python kernels) | pass, 0 failed |
| `cargo test -p hds-file-engine -p hds-prep -p hds-project -p hds-kernel` | pass, 0 failed |
| `a_sheet_longer_than_one_page_is_read_whole` with the fix stashed | fails: 10,000 rows staged instead of 25,000 |
| `flutter analyze` (app) | no issues |
| `flutter test` connections, links, notebook, safe_image, source_control, sql_studio | 56 passed |

### New tests

- `crates/file_engine/src/text.rs`: **a_huge_line_is_cut_without_being_read_into_memory**, **pages_are_bounded_and_only_regular_files_are_read**.
- `crates/file_engine/src/format.rs`: **only_local_paths_are_opened**: UNC, verbatim, device, `//` and URL paths are refused by the check and by detection; drive paths (also `C://`), relative paths and names with a colon are accepted.
- `crates/prep/tests/recipes.rs`: **a_sheet_longer_than_one_page_is_read_whole** (25,000-row workbook).
- `crates/service/tests/runtime.rs`: **a_scheduled_recipe_runs_only_as_it_was_when_the_schedule_was_saved**: a pinned recipe runs; after the file changes the run fails with "changed since this schedule was saved"; pinning again runs the new version.
- `crates/governance/tests/quality.rs`: **approvals_do_not_travel_with_a_copied_project_database**; `crates/core/src/paths.rs`: **the_computer_key_is_created_once_and_kept**.
- `crates/updater/src/config.rs`: **release_links_stay_on_this_repository**; `apps/desktop/test/links_test.dart`: only GitHub pages over HTTPS are opened.
- `crates/bridge/tests/notebooks.rs`: trusting a notebook changed on disk since it was shown is refused; `crates/kernel/src/notebook.rs`: `fingerprint_counts_only_code` covers parameters.
- `apps/desktop/test/safe_image_test.dart`: a valid 10,000 × 6,000 PNG of a few kilobytes is refused before decoding, a 200 × 100 one is accepted, oversized and non-image bytes are reported.
- `apps/desktop/test/source_control_test.dart` and `sql_studio_test.dart`: taking one side of a conflict and running an `UPDATE` are confirmed, and cancelling runs nothing; `destructive statements are recognised past comments and WITH`.

Not verified:

- Windows: that a network path would have sent the sign-in hash (the paths are refused before any file call, which the test checks on Linux), and the image check with Windows codecs.
- Upgrading a real project: approvals and parameter-notebook trust made by an earlier version are expected to need giving again (documented), not tested against an old project.

## Security review, part 4: connections, credentials and logs (unreleased, 2026-12-20)

Defects HDS-075 to HDS-079. Environment as for part 1. PostgreSQL 16.15 and MariaDB 10.11.14 ran locally (`HDS_TEST_PG`, `HDS_TEST_MYSQL`). Nothing was pushed and nothing ran on GitHub. No new crate in the build: `tempfile` (already a dev-dependency) is now a dependency of the bridge; `log` and `tracing-log` (already in the lock file) are dev-dependencies of `hds-core`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test -p hds_bridge -p hds-credentials -p hds-core -p hds-connectors -p hds-service --locked` | pass, 0 failed |
| `cargo test -p hds-connectors -p hds-credentials -p hds-core -- --include-ignored` with both servers | pass (25 connector tests, live tests included) |
| Logging test with the quiet-target filter removed | fails: the statement text and the notice reach the log |
| `flutter analyze` (app) | no issues |
| `flutter test test/connections_test.dart` | 8 passed |

### New tests

- `crates/bridge/tests/connections.rs`: **changed_settings_are_never_left_unapplied_and_saved_passwords_stay_with_their_server**. Saving a SQLite connection as read-only closes its writable session, and the reopened session refuses an `INSERT`. Testing with the saved password is refused after a host or TLS change, and allowed with the same settings.
- `crates/core/src/logging.rs`: **database_libraries_write_warnings_only_even_when_asked_for_more**, at `trace`. `tokio-postgres` records sent through the `log` crate (statement text at debug, a notice at info) and a `mysql_common` debug record are not written. The library's warning and the app's own debug record are written.
- `crates/core/src/paths.rs`: `rooted_layout_is_created` checks the data, log and cache folders are 0700, also after a folder was made 0755.
- `crates/credentials/src/sealed.rs`: `hostile_parameters_are_refused` checks the ceiling (256 MiB, 8 passes, 4 lanes), that the export and default parameters stay under it, and the 8-character rule.
- `crates/connectors/src/postgres_conn.rs`: **blocking_database_connections_stops_new_connections_of_open_sessions** (live). Once database connections are blocked, the open connection still answers, but another database and a cancel are refused with `NetworkBlocked`. Both work again after the block is lifted. `mysql_conn.rs`: the same for the cancel connection (live).
- `apps/desktop/test/connections_test.dart`: **servers are verified by default and a changed host needs the password typed**. The new-connection editor starts at "verify full". The warning appears for "require" on a remote host and not for `localhost`. The edit dialog sends the saved password for its own host and asks for it for a new one. Saving changed settings disconnects the open session.

Not verified:

- TLS "verify full" against a server with a certificate from a public or private CA: the local servers run without TLS (the existing `postgres_tls_modes` test needs a TLS server).
- Windows and macOS, where the folder-permission change does nothing (per-user profile folders).
- An upgrade of a real profile store made by an earlier version: saved connections keep their stored TLS mode, which is a field of the saved settings, so no migration is involved.

## Security review, part 3: notebooks, Python environments and project files (unreleased, 2026-12-20)

Defects HDS-071 to HDS-074. Environment as for part 1; `HDS_TEST_PYTHON` is Python 3.13.18 with ipykernel, pyarrow and pandas. Nothing was pushed and nothing ran on GitHub. No new dependency.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test -p hds-kernel -p hds-prep -p hds-runtime -p hds_bridge --locked` (real Python kernels) | pass, 0 failed. New: 5 (below) |
| Kernel test on the code before the fix (`git stash` of `crates/kernel/src`) | fails: "Python exited (exit status: 0)", because the planted `ipykernel_launcher.py` ran in place of the kernel |
| App and integration tests | not run for this part: no Dart change. They run in the next full verification |

### New tests

- `crates/kernel/tests/kernel.rs`: **files_beside_the_notebook_do_not_run_at_kernel_start**: `ipykernel_launcher.py`, `json.py`, `traitlets.py` and `asyncio.py` planted beside the notebook do not run; the working folder is the notebook's, `json` is the standard library's, `helper.py` beside the notebook still imports; `kernels/` is mode 0700.
- `crates/kernel/src/env.rs`: **requirements_name_packages_only**: plain requirements (comments, extras, specifiers, markers, hashes, line continuations) pass; 14 forms that fetch, build or name files are refused.
- `crates/kernel/src/notebook.rs`: **a_notebook_that_is_not_a_regular_file_is_refused** (a symlink to `/dev/zero`).
- `crates/prep/tests/recipes.rs`: **a_recipe_that_is_not_a_regular_file_is_refused** (a symlink to `/dev/zero`, and a file one byte over the limit).
- `crates/bridge/tests/notebooks.rs`: an imported, untrusted notebook gets no kernel ("Trust").

Not verified:

- Python 3.9 and 3.10 (no `PYTHONSAFEPATH`; the private start folder is what protects them): only 3.13 ran here.
- Windows and macOS kernels.
- A release build ignoring the background runtime's test variables (it is a `cfg!(debug_assertions)` check; no release build ran).

## Security review, part 2: Git repositories from other people (unreleased, 2026-12-20)

Defects HDS-067 to HDS-070. Environment as for part 1, plus `git-http-backend` 2.43, OpenSSL and the local TLS Git server of `docs/development/git-https-test.md` (throwaway CA, 127.0.0.1:8443). Nothing was pushed and nothing ran on GitHub. No new dependency.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo +1.89 check --workspace --locked` | pass |
| `cargo test -p hds-git -p hds_bridge -p hds-service --locked` | pass: 50 passed, 0 failed. New: 7 (below) |
| `cargo test -p hds-git --test https -- --include-ignored` against the local TLS Git server | pass. Push, clone and pull with the host-bound token; then a push URL naming the same server as `localhost` is refused before any request (the server log has no request for it) |
| Transport test with the fix taken out (the refusing transports not registered) | fails: "a plain TCP connection was made" |
| App and integration tests | not run for this part: the bridge API did not change (the push review's `url` is now the push address). They run in the next full verification |

### New tests

- `crates/git/src/transport.rs`: **git_and_ssh_transports_are_replaced_by_refusals**: `git://`, `ssh://`, `git+ssh://` and `ssh+git://` to a local listener fail, and nothing connects.
- `crates/git/tests/security.rs`:
  - **urls_hosts_and_tokens**: host parsing (user names, case, default port, a query that holds `@`), and the token's host;
  - **a_token_never_goes_to_another_host**: `pushurl`, `pushInsteadOf` and `insteadOf` pointing at another host: the push review shows the real push address, and push and fetch fail with "the token was not sent";
  - **transports_other_than_https_and_local_folders_are_refused**: `git://`, SSH and network-share push addresses in the configuration, and in Add Remote and Clone, plus an address with a password;
  - **a_repository_must_work_in_the_project_folder**: `core.worktree` elsewhere, and a `.git` file;
  - **every_pushed_commit_is_scanned**: an AWS key committed (with git itself) and removed in the next commit blocks the push;
  - **scanner_names_any_case_and_reads_utf16**: `.ENV`, `ID_RSA`, `Credentials.Vault.json`, `metadata.sqlite` and its WAL file, and a key in UTF-16 text.

Not verified:

- Windows network paths (`\\server\share`) were checked as strings only; no Windows run.
- A real hosting service (GitHub, GitLab): only the local test server.

## Security review, part 1: SQL statement boundaries (unreleased, 2026-12-20)

A review of the whole application as a security engineer, on 2026-12-20, found the defects HDS-063 to HDS-066 (this part) and more, which later parts handle. Environment: Linux x86_64, Rust stable and 1.89, local PostgreSQL 16.15 and MariaDB 10.11.14 with `HDS_TEST_PG` and `HDS_TEST_MYSQL` set, and `HDS_TEST_PYTHON`. DuckDB's behaviour was first checked with DuckDB 2.0.1 from Python (`json_serialize_sql` counts statements, reports "Only SELECT statements…" for anything else, and a syntax error for `SELECT 1E'abc'`). Nothing was pushed and nothing ran on GitHub. No new dependency.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 359 passed, 0 failed. New: 6, listed below |
| `cargo test -p hds-connectors --locked -- --include-ignored` (live PostgreSQL and MariaDB) | pass, 24 tests, with the new payloads in `postgres_end_to_end` and `mysql_end_to_end` |
| Same prep test on the code before the fix (`git stash` of the sources) | fails: the nested-comment payload was accepted as a custom SQL step |
| App and integration tests | not run for this part: no Dart or bridge API change. They run in the next full verification |

### New and changed tests

- `crates/file_engine/src/sql_text.rs`:
  - **duckdb_and_postgres_rules**: nested comments, `E'…'` with backslash escapes (also `1E'…'` after a number), a real exponent, `$1` parameters and `$tag$` quoting;
  - **mysql_rules**: backslash escapes (the audit payload is 4 statements to MySQL, 1 to standard SQL), `#` comments, `--` only before a space, `"…"` strings, backtick names, executable comments as code and as no keyword, `INTO/**/OUTFILE`;
  - **sqlite_rules**: `[…]` and backtick names, no backslash escapes;
  - **tokens_report_unclosed_text**: unclosed quotes and comments in every dialect, and tokens that cover the text exactly, multi-byte characters included;
  - `keywords` also covers a nested comment before `DROP` and a multi-byte comment before `WITH`.
- `crates/file_engine/src/analytics.rs`: **duckdb_decides_what_one_statement_is**: DuckDB's parser accepts one statement and refuses two, also when the first looks like a query; `collect` refuses `SELECT 1; COPY … TO` and no file is written.
- `crates/prep/tests/recipes.rs`: **recipe_sql_cannot_hide_statements_from_duckdb**: three payloads as a custom SQL step and as a calculated column are refused by the fragment check and the compiler, analyzing the recipe writes no file, and `/*€*/WITH …` compiles and runs.
- `crates/modeler/src/validate.rs`: `refuses_sql_fragments_that_could_carry_statements` also refuses `0, DROP COLUMN "salary"`, a backslash, `#`, `E'…'` and `$$…$$`, accepts `coalesce(a, b)` and `'it''s, fine'`, and flags a model name with a line break.
- `crates/connectors/src/postgres_conn.rs` (`postgres_end_to_end`, live): the E-string payload on a read-only connection fails and deletes nothing; a nested comment inside one statement still runs as one.
- `crates/connectors/src/mysql_conn.rs` (`mysql_end_to_end`, live): the backslash payload, an executable comment holding a `DELETE`, `INTO/**/OUTFILE` and `/*!INTO OUTFILE …*/` fail on a read-only connection; the table keeps its rows; `SHOW TABLES` still runs.

Not verified:

- MySQL 8 (only MariaDB 10.11 here); PostgreSQL versions other than 16.
- DuckDB statements that are not queries still rely on the tokenizer alone to be split: DuckDB has no parse-only check for them, and the DuckDB Rust API runs every statement but the last when it prepares. Queries (all recipe, export and warehouse-source SQL) are checked by DuckDB's parser.

## App-drawn window frame (ADR-0033, unreleased, 2026-12-20)

Environment: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB with `HDS_TEST_PG` and `HDS_TEST_MYSQL` set, and `HDS_TEST_PYTHON`. The real app ran under Xvfb (no window manager decorations of its own beyond what the X server records). Nothing was pushed and nothing ran on GitHub. New dependencies: `window_manager` 0.7.2 and its `nativeapi`, `nativeapi_flutter` and `cnativeapi` 0.6.3 (all MIT; `cnativeapi` is compiled from source by a Dart build hook, nothing is downloaded at run time).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 353 passed, 0 failed (no Rust change in this slice) |
| `cargo test -p hds-connectors --locked -- --include-ignored` (live PostgreSQL and MariaDB) | pass |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 196 tests. New: 9 in `test/window_frame_test.dart`; `test/scheduler_test.dart` exit test changed (below) |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 13 tests |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart`, `ui_tour_test.dart` | pass |
| `flutter build linux --debug` | pass; `cnativeapi` builds with gtk+-3.0, x11 and xi |
| Real app, X11 window properties | `_MOTIF_WM_HINTS` flags 3, decorations 0: the window manager draws no frame. With `HDS_SYSTEM_FRAME=1` the hints are absent (system frame) |
| Real app, close by the app's own close button (XTEST click) | 12 of 12 runs exited with code 0 after the fix (below) |
| Real app, close by `WM_DELETE_WINDOW` while a hover animation runs | 12 of 12 (app frame) and 8 of 8 (system frame) exited with code 0 after the fix |

Found and fixed while building (before any commit):

- **HDS-062: the app could crash on exit on Linux.** Flutter's raster thread crashed in Mesa (llvmpipe) when the window closed while an animation was drawing: 5 of 10 runs closed by the app's button, and 1 to 2 of 8 closed by the window manager while a hover animation ran, with the system frame too, so the race predates this slice. The exit handler now turns tickers off and waits for the last frame (at most 250 ms) before the window goes. Numbers after the fix are in the table.
- The title bar had no empty space to drag between the menus and the search box at some widths. The search box now keeps 32 px free on both sides when the app draws the frame; a test drags in that gap.
- The scheduler exit test waited for the exit answer without pumping frames, so it hung once the exit handler waited for a frame. The test now pumps while it waits, and the app caps the wait (a minimized window draws no frames).

### New and changed tests

- `apps/desktop/test/window_frame_test.dart`:
  - **no frame, no buttons**: with `NoWindowFrame` the title bar has no window controls and draws nothing extra;
  - **Windows and Linux layout**: minimize, maximize and close sit at the right in that order; each calls the window; the maximize tooltip reads Maximize, then Restore;
  - **dragging**: a drag on empty title bar, and on the product mark, starts a window drag; a double tap toggles maximize; the gaps beside the search box are at least 32 px;
  - **controls keep their clicks**: the command palette and the File menu still open from the title bar;
  - **macOS layout**: close, minimize and zoom at the left; grey when the window is not focused;
  - **narrow layout, start-up failure and splash** each show a plain title bar that drags and closes;
  - **`NoWindowFrame`** draws nothing.
- `apps/desktop/test/scheduler_test.dart`: the exit test pumps frames until the exit answer arrives, and still expects `AppExitResponse.exit` after the scheduler stops.

Not verified:

- Windows and macOS: the frame code compiles only on Linux here; no Windows or macOS build ran (no CI run, by instruction). `findSoleFlutterHostWindow`, Windows snap layouts and the macOS traffic-light behaviour are unverified.
- Dragging, maximizing and edge resizing under a real window manager (GNOME, KDE, Windows, macOS): Xvfb has no window manager, so only the X properties and close were checked.
- The exit crash fix on GPU drivers other than Mesa llvmpipe.

## Data quality in pipelines and schedules (Phase 9, unreleased, 2026-12-20)

Environment: as for "Data quality" below: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB with `HDS_TEST_PG` and `HDS_TEST_MYSQL` set, and `HDS_TEST_PYTHON`. Nothing was pushed and nothing ran on GitHub. ADR-0032. No new dependency (`hds-service` now also uses `hds-governance` and `hds-warehouse`). `flutter_rust_bridge_codegen generate` changed only the comments that list ignored items; the API is unchanged.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 353 passed, 0 failed. New: 11, listed below. The PostgreSQL and MySQL quality tests ran against the local servers, and the notebook bridge test against a real Python kernel |
| `cargo test -p hds-connectors --locked -- --include-ignored` (live PostgreSQL and MariaDB) | pass, 24 tests |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 187 tests. New: 4, listed below |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 13 tests. The data-quality test now also runs a pipeline, the trigger, the remediation and the loop guard (below) |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass |

Found and fixed while building (before any commit):

- A trigger's reason could name a table twice: its tables were de-duplicated without sorting first. Fixed before commit.
- The new tests found nothing wrong in the earlier code.

Not verified:

- Windows and macOS (no CI run, by instruction).
- The background runtime running a check or a data-quality trigger under a real systemd user session. The service test drives `RunHost` with `RunWarehouses` and allowed connections in-process.
- A connection table checked by a pipeline in the background runtime against a database server: the service test uses a SQLite connection.
- Loops through trigger kinds other than data quality and pipeline finished (ADR-0032 says they are not caught).

### New Rust tests

- `crates/metadata/src/migrate.rs`: **open_current opens only a database at the latest version**. A missing file is refused and not created. An older version is refused ("open it in the application…"), keeps its version and gets no backup or other file. The current version opens for reading and writing. A newer version is refused.
- `crates/project/src/project.rs`: **the database alone is never migrated**. `Project::database_at` refuses a folder without a manifest, and a project database at an older version without taking a backup. Once the app opens the project (and migrates it), the database opens.
- `crates/runtime/tests/pipelines.rs`: **data-quality activities round-trip, validate and reach the host**. Defaults are not written and are read back. A file key, a key with spaces, an empty rule id and a rule chosen twice are refused with their reasons. The host is told the pipeline's id, and a failed check runs the activity that depends on it `on failure`.
- `crates/runtime/tests/events.rs`: **quality results start remediation that does not start itself again** (injected clock, fake source):
  - without a source, the trigger's problem says results cannot be read;
  - failed and warning outcomes, and the table filter, match as set;
  - the run is started by `data quality: Fix data`, and the reason names the quality run and the table;
  - a quality run recorded by that remediation is recorded as skipped, directly and through a pipeline-finished trigger after it;
  - a debug run's checks count;
  - a source error is a problem and the watermark waits; the next good read clears it;
  - saving the trigger again starts from that moment.
- `crates/scheduler/src/schedule.rs`: **quality triggers are events about a table or all**. JSON with and without defaults, the statuses each outcome matches, and refusal of a file key, a bare name and a key with a space in front.
- `crates/governance/src/quality/pipeline.rs`: **started_by names the pipeline whatever its id**, including ids with colons and an empty one; other `started_by` texts name none.
- `crates/governance/tests/quality.rs`:
  - **a pipeline checks the rules it chose and records them**: every rule turned on is counted by status (custom SQL not approved here is skipped, the rule turned off is left out), the run is recorded as the pipeline's, chosen rules only, stopping between rules keeps what was checked, and the refusals (a rule that no longer exists, a table without rules, rules all turned off, a file key) record nothing;
  - **triggers read recorded runs with the tables that broke**: runs after a time, in order, up to a limit, each with its tables' failed and warning statuses and the pipeline run that recorded it; a project database at an older version is reported ("open it in the application once…"), not changed.
- `crates/service/src/quality.rs`: **warnings fail the activity only when asked**, and **failures, errors and skips fail it and are named** (at most five, then "and N more"; the approval hint when something was skipped).
- `crates/service/tests/quality.rs`: **the runtime checks a project's rules on warehouses and allowed connections**, through `RunHost` with a real project and warehouse:
  - a warning passes by default and fails with `fail_on: warning`;
  - the warehouse is released after the activity (it reopens read-write);
  - a connection table whose connection is not allowed is "could not be checked", with the reason recorded; once allowed, it passes;
  - every rule of every table names the failing one; the record names the pipeline;
  - a cancelled run says "cancelled"; no project, and a project database at an older version ("open it in the application once to upgrade it"), are refused.

### New Dart tests

- `test/pipelines_test.dart` (2):
  - **a data-quality activity checks the rules of a table and says when to fail**: no fields written by default; the table narrows the rules; ticking saves `rule_ids`; fail on warnings saves `fail_on` and changes the box's description; back to failures removes it;
  - **rules a data-quality activity chose that no longer exist are pointed out and unticked**.
- `test/scheduler_test.dart` (2, and the event-kind unit test extended with both quality forms, the defaults and the descriptions):
  - **a data-quality trigger watches a table with rules and says when results cannot be read**: the tables offered are those with rules, named once; the saved definition; the description in the list and facts; the explanation, including the loop guard; a problem shown as "Data-quality results cannot be read: …"; editing keeps a table that has no rules any more and says so;
  - **a data-quality trigger without rules to list still saves for any table**.
- `integration_test/engine_e2e_test.dart`, the data-quality test now goes on, through the real engine:
  - a pipeline's Data quality activity checks every rule of the table: the failure fails it ("1 of 3 data-quality rules did not pass: \"Emails present\" failed (quality run …"), the warning does not, and the checks join the rule's history;
  - a data-quality trigger saved before that run starts the fix pipeline (`data quality: Fix bad emails`, reason "quality run N found rules that do not hold on customers");
  - the fix's own re-check fails its run, and is recorded as skipped with the loop-guard reason; the fix ran once.

## Data quality (Phase 9, unreleased, 2026-12-20)

Environment: as for "Lineage" below: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB with `HDS_TEST_PG` and `HDS_TEST_MYSQL` set, and `HDS_TEST_PYTHON`. Nothing was pushed and nothing ran on GitHub. ADR-0031. No new dependency (`regex` is now also used by `hds-governance`).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass, after two fixes it found (a needless conversion in the bridge, a field set after `Default` in a test) |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 342 passed, 0 failed, 7 ignored. New: 17, listed below. The PostgreSQL and MySQL quality tests ran against the local servers (they skip when their variable is unset), and the notebook bridge test against a real Python kernel |
| `cargo test -p hds-connectors --locked -- --include-ignored` (live PostgreSQL and MariaDB) | pass, 24 tests, including the long-value checks of HDS-058 on all four drivers |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 183 tests. New: `test/quality_test.dart` (3) |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 13 tests. New: the data-quality test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass, in the suite and earlier with screenshots (new shots 07t, 07u, 20e, below) |

Found and fixed before this run (before any release):

- HDS-058: values streamed from a connection were shortened like the grid's: text over 4,096 characters cut with "…", binary values that are not UTF-8 cut to 32 bytes. This reached connection exports, pipeline Copy activities and recipe table sources. They are now whole. Found while building the checks, which read through the same path.
- HDS-059: a DuckDB column of NULL type (`SELECT NULL`) read as empty text. Found when custom SQL counts on a warehouse failed with "the database returned \"\" where a count was expected".
- HDS-060: on a table flagged sensitive, a real column called `copies` would have been shown unmasked in examples. Found in review.
- HDS-061: a rule edited in `quality.json` by hand kept its old result as current. Found by the first bridge test run. Results now carry the rule's fingerprint.
- A doc comment of `notebook_run_sql` had moved onto a private helper in the lineage commit. It is back in place, and the generated Dart bindings were regenerated.
- The first verification run of this slice needed disk space: build caches had filled the session's allowance. Incremental build folders and older test binaries were deleted before the run. This was not a problem in the app.

Not verified:

- Windows and macOS (no CI run, by instruction).
- A MySQL server: the MySQL test ran against the local MariaDB with the MySQL driver.
- Large tables: the tests check tables of up to a few thousand rows. The time a check takes on millions of rows, and a type or pattern check that streams every value, were not measured.
- Freshness in other time zones: the container runs in UTC.

### New Rust tests

Unit tests in `crates/governance/src/quality/` (5):
- thresholds accept what they say: none allows no failing row, a count, a share (nothing checked passes; no total, no share), and both together;
- range bounds are numbers or dates and times: `inf`, `NaN`, 30 February and words are refused;
- names and values are quoted for each database (backticks and doubled backslashes for MySQL, doubled quotes elsewhere), and only warehouse and connection tables can have rules;
- a range bound cannot carry code: `1e3); DROP TABLE x; --` is refused, and a date bound is written as a quoted literal;
- dates and times are read as databases write them (with or without `T`, fractions and offsets), and each value type accepts and refuses what it should.

`crates/governance/tests/quality.rs` (7). The same fixture runs on four engines: customers with a missing email, a shared id, a copied row, a value that is not a number, a value out of range, unknown countries, a code that does not match, an order without a customer, timestamps for freshness, and an extra column.
- **every check runs on a warehouse**: each of the 13 kinds gives the expected status, counts and words ("1 of 5 rows have no email", "phone is missing; country is not expected; code is not expected", "5 rows (expected at least 1 and at most 4)"). Thresholds by count and by share, and warning severity, change the status as set. Examples: a row with its columns, the value that is not a number, and a grouped value with its count. Custom SQL is skipped until approved, runs once approved ("the query returned 1 row"), and is skipped again when its text changes. Also:
  - a missing table and a connection that is not open are errors with the reason;
  - stopping between rules leaves the rest not run and not recorded;
  - latest results, scorecards and trends;
  - a result recorded for another version of a rule is not counted as current;
  - deleting a rule removes its results;
- **every check runs on PostgreSQL** and **every check runs on MySQL** (the local MariaDB): the same scenario through each connector, with their quoting;
- **a SQLite connection is checked through its connector**: the same scenario;
- **a warehouse table is reconciled with a connection table**: counts within and outside the tolerance, and an error, not a guess, when the connection is not open;
- **rules are checked before they are saved and kept as written**. Refused, each with its reason:
  - no name, a key that is not a table, no column, a column listed twice;
  - a range whose low bound is above its high one, whose bounds are of different kinds, or whose bound is neither a number nor a date;
  - a pattern that is not a valid regular expression, a reference to another database, a reconciliation with the table itself, a freshness limit out of range;
  - a threshold on a table check, a share threshold on custom SQL (its rows are not counted against a total);
  - custom SQL that writes, or holds two statements;
  - a change to a rule that does not exist.

  Nothing refused is written.

  Also: ids come from names and stay unique. A rule of a newer kind, and fields from a newer version, are kept when the file is saved, shown, not run, and not saved by this version. A file from a newer version is reported and left alone;
- **samples hide what the catalogue flags as sensitive**:
  - flagged columns are hidden, matched without letter case, and NULLs stay NULL;
  - custom SQL hides every value;
  - a flagged table hides every column but the count a check added;
  - a real column called `copies` is hidden like any other (HDS-060).

`crates/bridge/tests/quality.rs` (1): **quality rules run on warehouses and open connections**, through the bridge with a real app state:
- without a project there are no rules;
- rules are checked when saved;
- a failing row is shown, with the column flagged in the catalogue listed as hidden;
- a custom query whose rows carry the flagged column hides every value;
- results are kept with each rule, in a scorecard (score 40) and a trend, and in each rule's history;
- custom SQL changed in the file by hand shows as not run and is skipped until approved again (HDS-061);
- a SQLite connection's table is checked only while its session is open;
- a stop asked for while nothing runs is ignored;
- deleting a rule forgets its results.

`crates/project/src/project.rs` (1): **a project with lineage keeps it when quality results are added**. A version 3 project database with a lineage observation and a catalogue scan is upgraded to version 4. A backup is made, both are kept, and the three new tables are empty.

`crates/file_engine/src/cells.rs` (2): **a column of NULL type reads as NULL** (HDS-059), and **long values are shortened for display only** (HDS-058).

`crates/file_engine/src/sql_refs.rs` (1): **only one query that reads passes the check**. Passed: a subquery, `WITH … SELECT`, a `UNION`, a trailing semicolon, MySQL back-quoted names. Refused, each with its reason: two statements, a `DELETE`, empty text, a `WITH` that deletes, `SELECT … INTO`, and text that is not SQL.

`crates/connectors/src/lib.rs` `check_export` (extended, all four drivers, PostgreSQL and MariaDB with `--include-ignored`): a 5,000-character text and a 40-byte binary value are streamed whole, and the CSV export holds the whole text (HDS-058).

### New Dart tests

`test/quality_test.dart` (3), on the fake engine:
- a rule is added to a table through the table picker and the rule dialog: a missing name and a threshold that is not a whole number are refused, and the column is picked from the catalogue. It is checked, and its failing rows are shown with the hidden column marked and NULL shown as NULL. The scorecard, score, trend and last run appear. Made a warning, it shows as not run, then as a warning when run alone. Its history opens. Deleting it asks first;
- custom SQL changed elsewhere is skipped and offers Review and Approve; once approved, it runs;
- a running check can be stopped, and an asset's Quality button opens its rules.

`integration_test/engine_e2e_test.dart`, new test **data-quality rules check a warehouse table, hide sensitive examples and keep results** (real engine, Xvfb):
- a project with a warehouse table whose email column is flagged as contact data;
- a rule made through the dialog fails with "1 of 3 rows have no email". Its example shows `[2, NULL, DE]` with email listed as hidden;
- a warning rule warns, and approved custom SQL passes;
- the scorecard reads "Score 33%";
- `catalog/quality.json` has the right format and rule ids, and holds neither approvals nor data values;
- the rule's history has the run.

`integration_test/ui_tour_test.dart`: the tour adds six rules to the orders table, runs them, adds a warning rule and runs again. New shots: 07t (the Quality tab: scorecards, the pass-rate trend, rules with a masked example), 07u (the rule dialog) and 20e (the Quality tab in dark). The shots were looked at. After that, the example caption was reworded ("The first 20 failing rows from the last run (not saved)").

## Lineage (Phase 9, unreleased, 2026-12-20)

Environment: as for "Data catalogue" below: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB, and `HDS_TEST_PYTHON`. Nothing was pushed and nothing ran on GitHub. ADR-0030. New dependency: `sqlparser` 0.64 (Apache-2.0), used to read table and column references from SQL text.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 325 passed, 0 failed, 7 ignored. New: 11, listed below. Run again after the last engine changes (the evidence of SQL-read links, notebook SQL cells and the load wording) with the same result. The notebook bridge test ran against a real Python kernel, and the PostgreSQL tests against the local server |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 180 tests. New: `test/lineage_test.dart` (5) |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 12 tests, after two test fixes described below. New: the lineage test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass, in the suite and again with screenshots. New shots: 07r (the lineage around the orders table: a file load observed, an SCD2 load and a view inferred from their SQL), 07s (a column followed through the view) and 20d (the lineage in dark). The shots were looked at |

Found and fixed before this run (before any release):

- HDS-053: a warehouse load from a query, and a notebook's `hds.sql` read, were shown as observed links to the tables named in their SQL. They are inferred now, with the time they ran.
- HDS-054: an exact notebook read (`hds.table`) would have been replaced by a later read of the same table through SQL. The exact one is kept.
- HDS-055: recipe links read "the recipe's its input".
- HDS-056: the "more" markers on a node could only be tapped on their inner half.
- Load links read "a incremental load"; they now read "incremental load". The tour shots were taken again after this change.
- The first runs of the verification script failed while building the four end-to-end suites, with "No space left on device". The disk allowance was used up by build caches. Incremental build folders and old test binaries were deleted, and the suites were run again. This was not a problem in the app.
- The lineage e2e test passed alone, but failed when run with the whole file: the catalogue listed no `lin_wh` tables. The engine keeps one state for the whole test process, and the app reopens the workspace it last showed. So after the catalogue test, the Catalogue workspace read the new project before the test had made its warehouse. The test now reads the catalogue again before it looks. This was a test problem, not an app one: a person who makes a warehouse while the Catalogue is open presses Refresh, as for any other change.
- HDS-057: the scheduler e2e test failed once in a full run, because it looked for the saved trigger before the engine call had returned. It now waits for it, as it already did for the preview. This was a test problem.

Not verified:

- Windows and macOS (no CI run, by instruction).
- Large graphs: the tests have tens of nodes. The 150-node limit is tested, but the layout and painting of hundreds of nodes were not timed.
- Pipelines on MySQL or MariaDB connections: SQL is read with each connection's dialect, but the lineage tests read SQLite and DuckDB pipelines only. The MySQL dialect is covered by one parser unit test.
- SQL the parser does not understand is shown as a note on the asset ("could not read…"). Real-world SQL beyond the tested statements (vendor extensions, procedural code) may leave more links out. Such links are shown as missing; they are never guessed.

### New Rust tests

Unit tests in `crates/file_engine/src/sql_refs.rs` (5):
- reads and writes of each statement kind (CREATE TABLE AS with a join, INSERT … SELECT, UPDATE … FROM, DELETE, DROP);
- CTEs and subqueries are not tables, and a MERGE reads its source and writes its target;
- DuckDB file readers (`read_csv`, `read_parquet` of a list, a quoted Parquet path) and `COPY … TO` and `COPY … FROM` give the files read and written;
- column flows are kept only when certain: a plain column is "copied as is", an expression is "computed from it", and `*` is kept as `*`. A join without qualified columns, an expression with no column, and a UNION give no column flows;
- MySQL back-quoted names and quoted names with spaces and quotes are read. Text that is not SQL is reported per statement, and what could be read is kept.

`crates/warehouse/tests/scenario.rs` (1): **load history and view definitions say what was read**. A file load names its file. A query load names the tables in its query, and one with no table names none. A failed load is not recorded. Quotes and commas in names and paths survive the round trip.

`crates/project/src/project.rs` (1): **a project with a catalogue keeps it when lineage is added**. A version 2 project database with catalogue assets, drift and scans is upgraded to version 3. A backup is made, everything is kept, and the new observation table is empty.

`crates/governance/tests/lineage.rs` (3):
- **every source of lineage says how it is known**: a project with a warehouse (a file load, a query load, a view, an external table), a pipeline (a Local DuckDB script, a Copy from a connection, a Run recipe), a recipe, a physical model, notebook observations and a declared link. Each link has the expected evidence level and reason: a file load and the file a Copy wrote when it ran are observed; the query load, the view, the script and the model are inferred; recipe inputs, the external table and the declaration are declared. Inferred links that ran keep the time they ran. The view's columns are mapped ("amount → doubled" computed, "id → id" copied). SQL the parser cannot read becomes a note on the pipeline, and what it could read is kept. A disabled activity adds nothing, and a notebook that never ran says so;
- **the graph around an asset goes as far as asked**: the depth of each node, the "more upstream" and "more downstream" flags, columns only between shown nodes, upstream only, the node limit with `truncated`, and an unknown focus;
- **declared lineage is checked and kept with other notes**: a declaration is saved with the description and kept when the description is edited. A key that is not a catalogue key, a link to itself and more than 50 links are refused. Clearing the links keeps the description. Observations refuse bad keys, count repeats, keep an exact read over one from SQL, and are forgotten with their notebook.

`crates/bridge/tests/lineage.rs` (1): **lineage follows loads, views and what people declare**, through the bridge with a real app state. Without a project there is no lineage. A CSV load and a view give the file → table link (observed, "replace load", with a time), the view link (inferred, "the view's definition") and its column flows. A depth of 0 upstream flags more. A file is declared downstream and shown as declared and not catalogued, and saving the asset's notes keeps it. A bad key, a link to itself and an asset with no lineage are refused, each with its reason.

`crates/bridge/tests/notebooks.rs` (extended, with `HDS_TEST_PYTHON`): after the notebook's SQL cells run, the lineage around the notebook shows the table its SQL read twice as inferred ("2 times; tables read from its SQL"), the table `hds.write` replaced as observed, and nothing for a cell whose SQL failed (`SELECT * FROM nope`).

### New Dart tests

`test/lineage_test.dart` (5), on the fake engine:
- the lineage around an asset shows each link and how it is known: evidence styles, reasons in the details, a deeper step, selecting through a link, focusing on another asset, Rebuild, and a "more" marker tapped where it is hit-testable;
- a column is followed upstream and downstream, and the other nodes fade;
- lineage is declared by picking an asset or typing a key, one added by mistake is removed before saving, and the link is shown as declared;
- no lineage says so and offers to declare some; an asset opens in the Assets tab; another project starts over;
- the layout puts upstream on the left and keeps linked nodes level (a unit test).

`integration_test/engine_e2e_test.dart`: **lineage follows a load, a view and its columns, and a declared link** (real engine). It loads a CSV into a warehouse table and makes a view of it, then opens Lineage from the table's details. The file is one step upstream and its load is observed ("replace load"). The view is inferred, and the column `amount` is followed to the view's `doubled`, "Computed from it". A report file is declared downstream of the view. The declaration is in `catalog/assets.json`, and after Rebuild the graph still has observed, inferred and declared links.

## Data catalogue (Phase 9, unreleased, 2026-12-20)

Environment: as for "Background runtime" below: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB, and `HDS_TEST_PYTHON`. Nothing was pushed and nothing ran on GitHub. ADR-0029.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 314 passed, 0 failed. New: 14, listed below. The PostgreSQL catalogue test ran against the local server |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 175 tests. New: `test/catalog_test.dart` (7). The four golden images of the home page and SQL Studio (light and dark) were updated: the sidebar has a new Governance group with Catalogue. The differences were looked at before updating, and that entry was the only change |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 11 tests. New: the catalogue test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass, in the suite and again with screenshots. New shots: 07p (an orders table described as internal, tagged gold and sales, with a 2555-day retention), 07q (the glossary with the term Order) and 20c (the catalogue in dark). The shots were looked at |

Found and fixed before this run (before any release):

- HDS-049: the bridge's new column type had the same name as one in the database explorer, and code generation dropped the explorer's class without an error. It was renamed, and the explorer's generated file is unchanged.
- HDS-050: a description typed with Windows line endings was refused as having control characters. The e2e test saves one.
- HDS-052: the classification list overflowed its field by 30 pixels in the editor. Four widget tests failed on it; they pass now.
- HDS-051: a connection table whose columns could not be read would have been recorded with no columns, and shown as drift on the next read. Such a table is now left out of that read. No test covers this directly: the servers used here describe every table they list.
- The first e2e run failed because it tapped a suggestion below the 1280×720 window. The test now scrolls to it first. This was a test problem, not an app one.

Not verified:

- Windows and macOS (no CI run, by instruction).
- Reading a MySQL or MariaDB connection into the catalogue: only SQLite (in the tests) and PostgreSQL (with `HDS_TEST_PG`) were read.
- Large catalogues: the tests have tens of assets; search over thousands was not timed.
- Two computers sharing notes through Git: the notes merge as text, and concurrent edits from several windows on one computer are tested, but a merge between computers was not run.

### New Rust tests

Unit tests in `crates/governance` (6): term ids are readable slugs; tags are trimmed, de-duplicated and sorted; column changes are listed in a stable order; a reorder alone is reported, and an unknown nullability is not a change; column names are split into words before matching; ordinary names suggest nothing.

`crates/governance/tests/catalog.rs` (6):
- **a scan lists every source and follows their changes:** a project with a dataset, a pipeline, a recipe, a notebook and a model, plus a warehouse with a table and a view, gives 7 assets with the expected keys, kinds, locations and column types. A model table carries the model's own descriptions. The same scan again changes nothing. When the table's columns change, one drift record lists the removed, retyped and added columns, until it is reviewed. A source that cannot be read leaves its assets alone and reports the error. A removed warehouse marks its assets missing. Only a missing asset can be forgotten: a pipeline that is still there is refused, and the dropped view is forgotten. A removed notebook is missing, and it is reported as returned once restored. A scan that reports an asset from a source it does not cover is refused;
- **a connection scan reads tables and views up to its limit** (SQLite): with a limit of 2 the read is truncated and the third table is not marked missing. Another database of the same connection is another source, and names with slashes stay distinct;
- **annotations and the glossary live in the project:** a term must exist before it is used, a second term with the same name is refused, and a different one gets its own id. The file is pretty JSON with sorted keys. Fields written by a newer version are kept when this one saves. A term in use cannot be removed. Saving an empty annotation removes the entry, and notes move to a renamed asset. Bad tags, a zero retention period and control characters are refused with a reason. A file from a newer version is reported and left unchanged;
- **edits from several windows at once are all kept:** 8 threads, each with its own handle on the files, save 5 annotations each at the same time, and all 40 are in the file afterwards;
- **search ranks names, columns, tags and terms:** an asset is found by a glossary synonym, by a column name, and by notes about an asset this computer has never seen. A name match ranks above a column match, and every word must match. Each filter narrows the list. An empty query lists everything by name, and the limit cuts the list but not the total;
- **a PostgreSQL scan keeps schemas apart** (with `HDS_TEST_PG`): the schema is part of the key and the location, and drift is seen on a real server.

`crates/project/src/project.rs` (1): **a project from before the catalogue keeps its data:** a version 1 project database with a dataset, a saved query and history is upgraded to version 2. A backup is made, everything is kept, and the new catalogue tables are empty.

`crates/bridge/tests/catalog.rs` (1): **the catalogue lists, annotates and follows a project**, through the bridge with a real app state. Without a project there is no catalogue. A warehouse table shows its columns and suggestions from their names. A glossary term is added and the table is described; a flagged column is no longer suggested. The notes are in the project's file, and search finds the table by synonym, by tag and among the sensitive assets. A term in use cannot be removed. A connection is read only when it is open and only on request. A changed warehouse table shows drift until it is reviewed. A removed pipeline is missing and can be forgotten, and what was said about it stays in the project. The sources list when each was read.

### New Dart tests

`test/catalog_test.dart` (7), on the fake engine:
- the catalogue needs a project; once one is open, it lists what reading the project found;
- an asset is described, classified, tagged and saved only when Save is pressed;
- column-name suggestions apply only when accepted, and column notes can be edited;
- search words and filters narrow the list;
- schema changes are reviewed, and a missing asset is forgotten or its notes are moved;
- the glossary adds and edits terms, and a term in use is not removed;
- a connection is read only through a session the person opened.

`integration_test/engine_e2e_test.dart`: **the catalogue finds, describes and follows project and warehouse assets** (real engine). It creates a warehouse table and a pipeline and reads them. Then it accepts the email suggestion, saves a description typed with `\r\n`, an owner and a tag, and checks `catalog/assets.json`. It adds a glossary term with a synonym and finds the table by that synonym. It recreates the table with a column removed and one added, and the drift reads "spend removed (was DECIMAL(3,1))" and "country added (VARCHAR)" until reviewed. It deletes the pipeline, which is then missing and is forgotten, while the notes file is kept.

## Background runtime (Phase 6, unreleased, 2026-12-20)

Environment: as for "Event triggers" below: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB, and `HDS_TEST_PYTHON`. The container has `systemctl` and `loginctl` but no systemd user session ("Failed to connect to bus"). Nothing was pushed and nothing ran on GitHub. ADR-0028.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | first run **failed**: one assertion in `crates/runtime/tests/jobs.rs` was not formatted. Formatted with `cargo fmt --all`; the check then passes. Only whitespace changed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 300 passed, 0 failed. New: 10, listed below. The PostgreSQL test in `crates/service` ran against the local server |
| design_system, data_grid, sql_editor: format, analyze, test | pass (20, 10 and 28 tests) |
| App: format, `flutter analyze`, `flutter test` | pass, 168 tests. New: `test/background_runtime_test.dart` (5) |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 10 tests |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass, in the suite and again with screenshots. New shot 08b: the Settings card as the real engine reports it in a test build. It shows "Not running", "Not set to start with the system", Program "Not included in this build" (the test bundle has no `hds-runtime` next to it) and Start with the system turned off. The shot was looked at. It showed the heading "Connections runs may open without the app", reworded to "Connections that runs may open without the app", and a scroll that hid the card's title, fixed in the tour. Both were re-run: `flutter analyze`, the 5 widget tests and the tour pass, and the new shot was looked at again |

Found and fixed before this run (before any release):

- HDS-048: opening the run store, or starting the scheduler, ended the runs and requests of another live process (a second app window, or the runtime). See ISSUE_REGISTER.md. The new tests cover it; they were not re-run against the code before the fix.
- `crates/bridge/tests/background.rs` first took 101 s: after installing, the app kept a 2 s cached "runtime not answering", and the runtime only looked for new work on its 30 s wake. The settings calls now clear the cache and wake the runtime; the test takes 42 s.

Not verified:

- A real systemd user session: `systemctl --user` and `loginctl enable-linger` were replaced by recording fakes, and the unit file was checked as text. Starting at login or at boot, and `systemctl --user` reading the unit, were not run.
- The OS vault from a process started by systemd (Secret Service needs the session's D-Bus). The vault tests used the vault the test process could reach.
- Windows and macOS: no runtime adapter is built for them; the app says so.
- A packaged build: no package ships `hds-runtime` yet (Phases 10–11), so an installed app finds no program.
- Long runs of the runtime (soak), sleep and resume, and the runtime killed while it holds runs (covered with the file lock released by a dropped store, and by a real process stopped with SIGTERM, not SIGKILL).

### New Rust tests

`crates/runtime/tests/jobs.rs` (2):
- **a process that starts leaves the runs of a live process alone** (HDS-048): a second process opens the same database and recovers. The first process's run stays `running`, and no request is failed. The first process then finishes its run as usual, and two stores cannot claim the same host. A run whose process is gone is still ended: `runs_a_crash_left_running_are_marked_interrupted_and_can_resume` and `requests_left_running_by_a_stopped_process_are_failed_on_start` still pass;
- **a deferring service hands the lease over once its runs end:** while its run is in progress it keeps the lease without renewing it and reports `deferred`, and another instance cannot lead. Once the run ends, it gives the lease up at its next step and the other instance leads. While it defers, queued requests wait for the leader. Once the other instance is gone, it leads again.

`crates/runtime/tests/pipelines.rs` (1): **run history from before run hosts is kept and its leftover runs end:** a version 3 database with a finished run and a running run is upgraded. A backup is made, the finished run is kept, the running run (no host) is interrupted, and new runs record their host.

`crates/service/tests/ipc.rs` (3):
- **requests need the token and the files are private:** the folder is 0700, the socket and token 0600. A second server for the same folder is refused and leaves the first one's files alone. A missing or wrong token is refused, an unknown method is refused, and text that is not JSON gets a parse error. A client that sends more than 64 KiB is cut off and the server goes on. When the server stops, the socket and token are removed and a new server may start;
- **the systemd unit is written, enabled, reported and removed** (fake `systemctl` and `loginctl`): manual, at login and at boot (lingering) are reported from what systemd says. A data folder with spaces, `%` and `$` is quoted in `ExecStart`, and a path with a line break is refused. A unit without the app's marker is neither replaced nor removed;
- **an unreachable user session is reported, not guessed:** the unit file is written, and the status says that systemd could not be asked.

`crates/service/tests/runtime.rs` (3):
- **runs open only allowed connections, with passwords from the OS vault:** a connection that is not allowed is refused by name. Once allowed, a local SQLite connection runs SQL, local DuckDB activities share one session for the run, and a copy works. Turning it off again applies to the next connection opened. A password in the encrypted credential file is refused with the reason. With database connections blocked in the network settings, a PostgreSQL connection is refused;
- **a PostgreSQL password comes from the OS vault** (with `HDS_TEST_PG`);
- **the runtime process leads, runs and stops while the app defers:** the real `hds-runtime` binary takes the lead, and a second one for the same data folder exits with "already running". The app's service defers. Run now from the app is carried out by the runtime, with host `runtime:…` and the expected CSV. `cancel_run` on an ended run returns false, and invalid parameters are refused. `hds-runtime status` reports the lead. `hds-runtime stop` ends the process, removes the socket, and the app leads again at once. SIGTERM, as systemd sends it, stops it cleanly too.

`crates/bridge/tests/background.rs` (1, Linux): **the app defers to the background runtime and runs go there:** with the real binary and a fake `systemctl`, the settings API reports "not installed", and an unknown connection cannot be allowed. The app runs the schedules until the runtime is installed. Installing writes the unit with the data folder and enables it, and the app stops leading. Run now goes to the runtime, which opens the allowed connection itself; a run on a connection that is not allowed fails with the reason. Cancelling from the app reaches a run in the runtime. Stopping the runtime ends the process and the app leads again. Removing deletes the unit, and a deleted connection is no longer allowed.

### New Dart tests

`test/background_runtime_test.dart` (5), on the fake engine:
- setting up shows what the system reports. Install asks first, and Cancel changes nothing. Once installed, the card shows "Running the schedules", "Starts when you log in" and the process id. The Schedules page says the background runtime runs the schedules. Stop keeps the start-up entry, and Remove (after confirmation) deletes it;
- connections are allowed one by one, and a password in the encrypted credential file is called out;
- a build without the runtime program cannot install it;
- a platform without the runtime says so;
- a failed install shows the reason and claims nothing.

## Event triggers (Phase 6, unreleased, 2026-12-20)

Environment: as for "Schedules hosted in the app" below. Nothing was pushed and nothing ran on GitHub. ADR-0027.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 290 passed, 0 failed. New: 9, listed below |
| design_system, data_grid, sql_editor: format, analyze, test | pass (unchanged) |
| App: format, `flutter analyze`, `flutter test` | pass, 163 tests. New: 3 in `test/scheduler_test.dart` (now 13) |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 10 tests. The schedules test now also creates a file-arrival trigger in the editor. The file already in the folder is recorded as skipped. A new file runs the pipeline once it settles (1 s), and the run says "file arrival: …" |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass, run in the suite and again with screenshots. The tour adds a file-arrival trigger on a folder that already holds a file. Shots 07n (its detail and history) and 07o (the editor in event mode), plus 07m, 20b and 27b, were looked at |

The suite ran with `HDS_TEST_PG`, `HDS_TEST_MYSQL` and `HDS_TEST_PYTHON` set, as before.

Found and fixed before this run (before any release):

- HDS-047 (review): an upstream trigger counting only trigger-started runs could stall behind more than 100 runs started by hand. The new test covers it; it was not re-run against the code before the fix.
- The end-to-end test could tap Remove before the page was idle, because `pumpAndSettle` does not wait for engine calls. It failed once at the second removal. The test now waits for the button to be enabled.
- The first end-to-end attempt stopped with "No space left on device" while building the native library. Build caches (stale DuckDB builds, incremental directories, old test binaries) were removed, and the test was run again.

Not verified: Windows and macOS (path and case rules in folder scans; modification-time resolution on FAT/exFAT and network shares), folders on network shares, very large folders (only the 10,000 cap's logic, not its speed), and event triggers with the app closed (no runtime process yet).

### New Rust tests

`crates/runtime/tests/events.rs` (6), with an injected clock:
- **an app-start trigger runs once per start of the app:**
  - saving it is not a start;
  - a noted start runs it once, with "app start: …" and the reason "the app started";
  - one outside its active period is recorded as skipped;
  - a restarted service's loop runs it again;
- **a finished upstream run starts the downstream pipeline:**
  - a succeeded upstream run starts the success trigger once, however many steps follow, and a failed one starts the failure trigger;
  - runs started by hand count only with `include_manual`;
  - changing what a trigger waits for starts from then;
  - runs that end while the trigger is off do not count after it is turned on;
- **many runs started by hand do not hide a trigger run** (HDS-047);
- **upstream chains that would loop are refused:** a pipeline after itself, a → b → c → a; re-saving a link is allowed, and so is c → a once a link is removed;
- **arriving files start runs once they settle:**
  - a file already there is recorded as skipped;
  - a new file runs only after 10 s unchanged, and the wait restarts when it grows;
  - a non-matching file is ignored;
  - nothing runs twice, also after a restart;
  - a file that arrived during the restart runs;
  - a replaced file runs again;
- **watching a folder that is missing or turned off:**
  - a missing folder is shown as the trigger's problem;
  - files in it once it exists run (settle time 0), with a `watch_ok` event;
  - files that arrived while the trigger was off are noted, not run;
  - relative folders, invalid patterns, blank patterns and empty folders are refused at save.

`crates/runtime/src/watch.rs` (2 unit tests): pattern matching by name and by relative path, `;` lists, `?` and `{a,b}`, invalid patterns; scans honour depth, hidden entries and the pattern, and report a missing folder or a path that is not a folder.

`crates/scheduler/tests/scenarios.rs` (1): **event triggers are recorded once under the lease and never ticked:**
- the stored JSON forms and their defaults;
- no occurrences on the clock;
- a tick leaves them unevaluated;
- `commit_events` is refused without the lease, queues only `run` events, and counts repeats as duplicates;
- restarting the evaluation resets it;
- a removed trigger refuses events.

`crates/bridge/tests/scheduler.rs` (extended), with real runs on the real clock:
- a second pipeline follows the first one's debug run (`include_manual`), and the bridge wakes the scheduler when the debug run ends;
- a pipeline following itself is refused;
- a file-arrival trigger notes the file already there and runs a new one.

### New Dart tests

`test/scheduler_test.dart` (3):
- event drafts round-trip through the engine JSON, describe themselves, and report what is missing;
- a file-arrival trigger made in the editor: folder by Browse, pattern, settle time and subfolders; no missed-run policy, an explanation instead of a preview; the problem shown in the list and the detail; a relative folder refused with the engine's reason;
- a trigger following another pipeline: following itself is refused with the engine's reason; outcome "fails" and "count runs you start too" are saved as JSON.

## Schedules hosted in the app (Phase 6, unreleased, 2026-12-20)

Environment: as for Notebooks above: Linux x86_64, Rust stable and 1.89, Flutter 3.50.3, local PostgreSQL and MariaDB, and `HDS_TEST_PYTHON`. Nothing was pushed and nothing ran on GitHub. ADR-0026.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo +1.89 check --workspace --locked` | pass |
| `cargo test --workspace --locked` | pass: 281 passed, 0 failed, 7 ignored (as before). New: 9, listed below |
| design_system, data_grid, sql_editor: format, analyze, test | pass (unchanged) |
| App: format, `flutter analyze`, `flutter test` | pass, 160 tests. New: `test/scheduler_test.dart` (10). The four golden images were updated for the new "Schedules" sidebar entry; the new image was looked at, and only the sidebar changed |
| `integration_test/engine_e2e_test.dart` (real engine, Xvfb) | pass, 10 tests, including the new schedules test below |
| `integration_test/modeler_ui_test.dart`, `prep_ui_test.dart` | pass |
| `integration_test/ui_tour_test.dart` | pass. The tour adds a daily trigger for its pipeline, runs it once now and adds a second trigger turned off. Shots 07m (light), 20b (dark) and 27b (1280×720) were looked at |

Found and fixed while testing (before any release):

- HDS-044: the editor's schedule-kind dropdown overflowed with "Cron expression".
- HDS-045: a scheduler start failure disappeared when the page loaded.
- HDS-046 (review): stopping and starting the scheduler in one session marked its own running requests abandoned. A test now fails without the fix.
- The history's Outcome column cut "succeeded" short at 1280×720 (seen in the tour screenshot). The columns were rebalanced.
- The tour's first scheduled run failed. This was correct behaviour: the copy refused to replace the file written by the earlier debug run, and the failure branch ran. The tour now allows the copy to replace its file.

After this run, the HDS-046 fix and its test were added to `crates/runtime`. The Rust checks were run again: `cargo fmt --check`, clippy with `-D warnings` and the 1.89 check pass, and `cargo test --workspace --locked` gives 281 passed, 0 failed, 7 ignored. The integration tests above were built after the fix and ran with it.

### New Rust tests

`crates/scheduler/tests/scenarios.rs` (1): **run now, removal and abandoned requests keep the history**:
- manual occurrences get distinct keys and the reason;
- removal cancels queued requests, hides the trigger and refuses further changes;
- dispatched requests become failed with an `abandoned` event.

`crates/runtime/tests/jobs.rs` (7), with an injected clock and a gated fake host:
- **due occurrences run the pinned version and the history explains them:**
  - the pipeline published again does not change the trigger's version 1;
  - the run is started by "schedule: …" with the trigger's project;
  - the host is told when the run finishes;
  - a failing run fails its request with the run's message;
  - saving the trigger again pins version 2;
- **runs wait for the global and per-trigger limits:** a catch-up of 3 plus two other triggers with a global limit of 2. Only one run of the catch-up trigger runs at a time, nothing starts while the limit is reached, and all five runs complete;
- **run now, turning off and removing:**
  - run now works on a turned-off trigger;
  - a scheduled request queued behind a full limit is cancelled once the trigger is off, with a `request_cancelled` event;
  - removal cancels the run in progress and keeps the history;
- **requests left running by a stopped process are failed on start:** the run is `interrupted` and the request `failed`, with an `abandoned` event, after the old lease expired;
- **a second instance does not dispatch while the first holds the lease,** and leads once the first stops cleanly;
- **the loop runs due work and stops cleanly:** run now through the loop thread. Started again in the same process, its own running request is not marked abandoned (HDS-046);
- **saving checks the trigger, and previews follow the active period:**
  - empty names, invalid cron, more than 16 runs at once, invalid pipelines and a backwards period are refused, and nothing is saved;
  - weekday 09:00 Europe/Berlin is previewed as 08:00 UTC before and 07:00 UTC after the change to summer time, cut at `active_until` and started at `active_from`.

`crates/bridge/tests/scheduler.rs` (1), with real app state:
- a project with a recipe and a pipeline (Local DuckDB copy and Run recipe);
- time zones listed;
- previews, and invalid definitions refused;
- the trigger saved with version 1 and the project path;
- the loop started, and run now succeeds and writes the recipe output;
- with the project closed, run now still runs the pinned version and reads the recipe from the trigger's project;
- turning off clears the next run, and removal keeps two history rows and a `removed` event;
- stop.

### Widget tests

`test/scheduler_test.dart` (10), on the fake engine:
- drafts:
  - every schedule kind round-trips through the engine JSON (weekly gives `0 18 * * 5`);
  - descriptions;
  - local date parsing that refuses 31 February and 24:00;
  - the editor's problem checks;
- the app starts the scheduler on launch. Ctrl+0 opens Schedules, and the banner's stop and start work;
- closing the window (an app exit request) stops the scheduler, and `prepareForExit` stops it too;
- a scheduler that cannot start shows why, and the app still works;
- a project without pipelines points to Pipelines;
- creating a trigger:
  - the computer's time zone is the default, and the engine's preview is shown;
  - a bad time is caught locally, and an invalid cron is refused with the engine's reason, without saving;
  - the saved definition is `30 7 * * 1-5` in Europe/Berlin with run-latest;
  - version 1, an empty history, and a notice;
- editing keeps the schedule. Saving after a pipeline edit pins version 2, with catch-up 5 and 2 runs at once;
- run now shows succeeded with the run; a failure shows its message; then turning off, and removal after confirmation;
- a trigger from another project is listed and can run now, but is edited only in its project;
- the page fits 1280×720.

### End to end

`engine_e2e_test.dart`, with the real engine:
1. The app started the scheduler.
2. A project pipeline with a Local DuckDB copy is set up, and a weekday 07:30 trigger is created through the editor, with the engine's five-run preview.
3. The next run falls on a weekday.
4. Run now is dispatched by the loop. The history shows it succeeded, the CSV has 26 lines, and the pipeline's runs show "run now: Morning export".
5. The trigger is turned off, then removed after confirmation. Its history is still readable.

### Not verified

- Windows and macOS (no CI run, by instruction).
- Schedules with the app closed. This is not built: there is no runtime binary or OS service.
- Waiting for a real daily occurrence. Due occurrences are covered with an injected clock.
- Sleep and resume, or wall-clock jumps, on a real computer.

## Linux window, identifiers, design v2 and legal review (0.2.0-alpha.2, 2026-12-22)

Every run below was local, in the Ubuntu 24.04 container (4 CPUs, Rust 1.100.1, Flutter 3.50.3). Nothing ran on GitHub.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass (the first run failed on `unwrap()` in the new tests, now `expect`) |
| `cargo test` of the changed crates: hds-core, hds-credentials, hds-project, hds-governance, hds-service, hds-updater | 138 passed, 0 failed |
| `cargo audit` (RustSec database of 2026-12-22) | 0 vulnerabilities; warnings: 3 unsound `git2` 0.20.4 APIs (RUSTSEC-2026-0183, -0184, -0706; none called by `hds_git`), 6 unmaintained crates, 1 yanked (`saa` 5.6.7); see HDS-115 |
| `flutter analyze`, design_system, data_grid, sql_editor and the app | no issues |
| `flutter test` design_system (with the new contrast tests) | 38 passed |
| `flutter test` data_grid | 10 passed |
| `flutter test` sql_editor | 28 passed |
| `flutter test` app (with the new settings and minimum-window tests, goldens regenerated and reviewed) | 249 passed |
| `dart format -l 140 --set-exit-if-changed` on every package and the app (generated bindings excluded, as in CI) | pass |
| `flutter_rust_bridge_codegen generate` after the package rename | pass; only the generated symbol prefix changed |
| `flutter build linux --release` | pass |

### The real Linux window

The release bundle was started under Xvfb (an X server with no window manager), and its top-level window read with python-xlib:

| Property | Value | Meaning |
| --- | --- | --- |
| `WM_NAME` | `handuFORGE` | |
| `WM_CLASS` | `com.handu.handuforge`, `Com.handu.handuforge` | matches the desktop entry `com.handu.handuforge.desktop` and its `StartupWMClass` (HDS-114) |
| `_MOTIF_WM_HINTS` | not set | the app does not ask to drop decorations, so the window manager draws its one title bar (HDS-113) |
| `_NET_WM_ICON` | 128×128 | the window carries the new icon |
| minimum size | 800×560 | |
| first size | 1280×720 | |

`scripts/package/linux.sh`'s `install_desktop_files` was run into a temporary root: it installs the desktop entry and seven hicolor icons (16 to 512 px, RGBA, transparent corners) named `com.handu.handuforge.png`.

### New tests

- `packages/design_system/test/contrast_test.dart`: WCAG 2.1 contrast of every text token on every surface it is drawn on, both themes (4.5:1 for text, 3:1 for icons, selection and focus).
- `apps/desktop/test/settings_page_test.dart`: the Settings section index shows at 1440 px, tapping About scrolls to it and marks it, scrolling back marks Appearance; the index is hidden at 800 px.
- `apps/desktop/test/minimum_window_test.dart`: every workspace at 800×560 with no overflow. It first failed on the title bar (195 px too wide) and the Home welcome header (413 px too tall); both now adapt.
- `apps/desktop/test/window_frame_test.dart`: the frame policy for Linux (X11 and Wayland), Windows and macOS, and `HDS_SYSTEM_FRAME`.
- Rust: reading the old vault service, data folder, project and catalogue format tags, and keeping an old file's tag when it is saved again.

### Not verified

- KDE Plasma, GNOME and other real desktops: Xvfb has no window manager, so the title bar drawn by KWin and the icon in its task manager were not seen. The properties above are what KWin reads.
- Wayland: the app id comes from the same GTK program name, but no Wayland compositor was run.
- Windows, macOS, iOS and Android, including their new icons and bundle ids: not built or run.
- An AppImage or `.deb` built from this tree: only the desktop-integration step was run.
- The full Rust workspace tests: only the changed crates were run.

### Security scan and fixes (2026-12-22)

The Claude Security plugin scanned commit `83e4746` (whole repository, medium effort): 66 findings confirmed by both of their verifiers, 22 candidates not verified because the account reached its usage limit. The list is in `docs/security/scan-2026-12-22.md`; the three high findings were fixed or narrowed:

| Check | Result |
| --- | --- |
| `cargo test -p hds-git` with the new unit tests and `a_query_or_fragment_before_an_at_sign_cannot_redirect_a_token` | pass; the new test **fails on the old code** (a local server standing in for the attacker received the request) |
| `cargo test -p hds-kernel --test kernel` with `HDS_TEST_PYTHON` set to a Python with ipykernel, pyarrow and pandas | 9 passed, 1 ignored (needs a bundle); the updated `files_beside_the_notebook_do_not_run_at_kernel_start` **fails on the old code** (planted modules were importable) |
| Release run selection (HDS-117) | the jq filter, run with sample data, picks the pull request's own run and ignores a newer fork run with the same commit; the workflow itself was not run |

Without `HDS_TEST_PYTHON` the kernel tests skip and report "ok"; an earlier run of them in this change had skipped.

## Release 0.2.0-alpha.2 (2026-12-22)

- Pull request #22 (dev → main): CI run 51132399432 passed (Rust, App). Its first CI run failed in the licence step (`test_third_party.py`: LGPL-2.1-or-later had been allowed for every component); fixed by accepting libgit2's licences for `libgit2-sys` only. The end-to-end tests then failed locally on two old format tags and were fixed; the full app job (licence tests, end-to-end tests under Xvfb, release build, runtime build, bundle smoke test) was run locally and passed before the push.
- Release run 51149620639 after merging #22 failed at `prepare`: the HDS-117 filter required the CI run to list the pull request, a list GitHub empties on merge. Nothing was published.
- Pull request #23 (the filter fix): CI run 51149896032 passed. Release run 51169045266: `prepare`, `package` and `publish` passed.
- Published v0.2.0-alpha.2 (pre-release): AppImage, .deb, CycloneDX SBOM, SHA256SUMS. Checked in this container after downloading: all three files match SHA256SUMS; the AppImage extracts, its `hds-runtime --version` prints `hds-runtime 0.2.0-alpha.2`, its desktop entry names `com.handu.handuforge`, and the app ran 15 s under Xvfb with an empty home folder; the .deb is `handu-forge` `0.2.0~alpha.2` `amd64`. The build-provenance attestation was not verified here.

## Security scan fixes: verification for 0.2.0-alpha.3 (2026-12-24)

The fixes for the 2026-12-22 security scan (HDS-119 to HDS-122) were made in ten groups, each with independent review rounds. The groups were then merged on `dev`. Everything below ran in this Linux container (Ubuntu 24.04, Rust 1.100.1, Flutter 3.50.3) in a clean build folder, on commit `bbbaa18` (the version bump to 0.2.0-alpha.3 followed). Nothing ran on Windows or macOS.

| Check | Result |
| --- | --- |
| `scripts/check_version.sh` | pass |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked --no-fail-fast` (with `HDS_TEST_PYTHON`) | pass: 620 passed, 0 failed, 18 ignored (corrected 2026-12-24: this row first said 636, which added the 16 live-server tests run below) |
| Connectors and modeler migrations against PostgreSQL 16 with TLS (`--include-ignored`, `postgres`) | pass: 9 passed |
| Connectors and modeler migrations against MariaDB (`--include-ignored`, `mysql`) | pass: 7 passed |
| `cargo +1.89 check --workspace --locked` (MSRV) | pass |
| Dart format, analyze and tests | pass: design_system 38, data_grid 10, sql_editor 51, app 326 |
| `cargo fetch --locked` and `python3 scripts/release/test_third_party.py` | pass |
| `cargo audit` | pass: no vulnerabilities. 9 allowed warnings: 6 unmaintained crates (chrono, chrono-tz, rustls-pemfile, zbus_names, zvariant, zvariant_derive) and 3 git2 advisories (RUSTSEC-2026-0183, -0184, -0706; HDS-115) |
| `xvfb-run -a flutter test integration_test -d linux` | pass: 15 passed and the notebook test skipped without `HDS_TEST_PYTHON`. That test then ran on its own with `HDS_TEST_PYTHON` and passed |
| `flutter build linux --release`, the hds-runtime release build installed in the bundle, `scripts/ci/smoke-bundle.sh` | pass: "release build, libraries resolved, runtime 0.2.0-alpha.2, app ran 15 s" (before the version bump) |

The first full run, on `2a18981`, found four failures, each fixed before the run above:

1. `hds-service --test shared_paths`: `IMPORT DATABASE` is now refused by the extension-loading check, which runs first; the test accepts that refusal.
2. MariaDB `mysql_export_streams_query_results` counted 1501 rows: `check_export` left its formula-marking row behind and now removes it.
3. The end-to-end trigger test and the UI tour saved schedules without approving the pipeline's activities, which schedules now need.
4. The PostgreSQL tests did not start: a fault in the local test script.

A later end-to-end run found a timing race in the data-quality test: the quality-result trigger can run the fix pipeline, and its re-check, before the test reads the rule's history. The test now finds the pipeline's own check by its quality run id. It also waits for the second trigger's save.

The first CI run on pull request #24 (run 51494811180) failed in "Connectors against PostgreSQL and MySQL 8". `mysql_conn::tests::read_only_export_on_a_writable_connection` could not create its fixture function: ERROR 1418, because MySQL 8 has binary logging on and the test user has no SUPER privilege. The local MariaDB had binary logging off. The same error was reproduced locally on MariaDB with `--log-bin`. CI's setup step now sets `log_bin_trust_function_creators = 1` on both servers. CI's own images, run here in Docker with that setup, then passed:

- MySQL 8.4.13 (binary logging on): `cargo test -p hds-connectors --locked -- --include-ignored` passed 42, and `--test migrate` in hds-modeler passed 4.
- MariaDB 11.4.14: the `mysql` filter passed 6, and `migrate mysql` passed 1.

Not covered here: Windows and macOS behaviour (Windows network-path handling, junctions, ACLs; see ISSUE_REGISTER), and the release workflow change (C96), which first runs with this release.

## Release 0.2.0-alpha.3 (2026-12-24)

- Pull request #24 (dev → main):
  - First CI run, 51494811180: failed in "Connectors against PostgreSQL and MySQL 8" with ERROR 1418 in the read-only export test's fixture (see the verification section above).
  - After the CI setup fix, CI run 51501195262 passed (Rust, App). Merged as `f632042`.
- Release run 51515448705: `prepare`, `package`, `signing-tool` and `publish` passed. This was the first run of the separate signing-tool job (C96).
- Published v0.2.0-alpha.3 (pre-release): AppImage, .deb, CycloneDX SBOM and SHA256SUMS.
- Checked in this container after downloading:
  - all three files match SHA256SUMS;
  - the AppImage extracts, and its `hds-runtime --version` prints `hds-runtime 0.2.0-alpha.3`;
  - its desktop entry names `com.handu.handuforge`;
  - the app ran 15 s under Xvfb with an empty home folder, logging only a GSettings assertion, because this container has no GNOME settings schemas;
  - the .deb is `handu-forge` `0.2.0~alpha.3` `amd64`.
- The build-provenance attestation was not verified here.

## Settings > About > Components (unreleased, 2026-12-24)

Branch `feat/components`, Linux x86_64, Rust 1.97.0, Flutter 3.50.3 / Dart 3.14.3. Bindings regenerated with `flutter_rust_bridge_codegen generate` (2.13.0).

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy -p hds_bridge -p hds-kernel --all-targets --locked -- -D warnings` | pass |
| `cargo test -p hds-kernel --locked` (with `HDS_TEST_PYTHON` and `HDS_TEST_BUNDLE`) | pass: 34 + 13 (1 ignored) + 1; new: 5 in `bundle` (nothing bundled, release files read, odd files unavailable, the bundled Python probed, a real bundle) |
| `cargo test -p hds_bridge --locked --no-fail-fast` (with `HDS_TEST_PYTHON`, `HDS_RUNTIME_BIN`, `HDS_TEST_BUNDLE`) | pass: 43 passed, 0 failed, 1 ignored; new: 5 in `api::app` (versions match Cargo.lock, `sqlite_version()`, libgit2-sys's libgit2 version, DuckDB and the running `rustc --version`; an empty installation reports "not bundled"; release files; the real `hds-runtime --version`; a real bundle) |
| Review follow-up: `cargo fmt --all -- --check`, `cargo clippy -p hds_bridge --all-targets --locked -- -D warnings`, `cargo test -p hds_bridge --locked --no-fail-fast` (with `HDS_TEST_PYTHON`) | pass: 44 passed, 0 failed, 1 ignored; new: `duckdb_row_says_unavailable_when_duckdb_cannot_be_read`. build.rs now reads only `[[package]]` tables of Cargo.lock; the recorded versions are unchanged |
| `python3 scripts/release/third_party.py check` | pass: 550 components, 0 outside the licence policy |
| App: `dart format -l 140` (generated files excluded, as in CI), `flutter analyze`, `flutter test` | pass: no issues; 330 tests passed (4 new in `test/components_test.dart`) |

The real bundle was a folder made by `bundle_python.sh` and `bundle_spark.sh`. It reported Python 3.12.16, ipykernel 7.4.0, pandas 3.1.2, pyarrow 26.0.1, Java 17.0.21.1+2 (Eclipse Adoptium) and Spark 4.2.1. The engine reported DuckDB v2.0.1, SQLite 3.55.0, libgit2 1.9.8, flutter_rust_bridge 2.13.0, tokio-postgres 0.7.19 and mysql 28.0.4.

Not covered: a packaged AppImage or `.deb` run, the Flutter version shown in a `flutter build` (the widget tests give it explicitly), Windows and macOS.

## Components in the real release build and the package layout (unreleased, 2026-12-24)

Branch `dev`, Linux x86_64 under Xvfb (`xvfb-run -a -s '-screen 0 1600x1000x24'`), Flutter 3.50.3 / Dart 3.14.3 (`flutter --version`), engine built with Rust 1.100.1 (`rustup run 1.100.1 rustc --version`: `rustc 1.100.1 (20ddd0171 2026-11-25)`).

Build: `cd apps/desktop && CARGOKIT_RUST_RELEASE=1 CARGOKIT_TOOLCHAIN=1.100.1 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/user/hf-verify flutter build linux --release`, then `cargo +1.100.1 build --locked --release -p hds-service --bin hds-runtime --target x86_64-unknown-linux-gnu` installed as `bundle/lib/hds-runtime`, as CI does. The real `handu_forge` binary was driven with XTEST key and wheel events (command palette "Theme: Light"/"Theme: Dark", Ctrl+, for Settings, scroll to About) in an empty `HOME`, and screenshots were taken with ImageMagick `import`.

| Check | Result |
| --- | --- |
| Release bundle without runtimes, light and dark, 1280×720 | Every row present and readable in both themes, no overflow or clipping. Flutter 3.50.3 "channel stable" (as `flutter --version`), Dart 3.14.3, Rust compiler `1.100.1 (20ddd0171 2026-11-25)` (as `rustc --version` of the pinned toolchain), flutter_rust_bridge 2.13.0, DuckDB v2.0.1, SQLite 3.55.0, libgit2 1.9.8, tokio-postgres 0.7.19, mysql 28.0.4 (all as `Cargo.lock`); hds-runtime "not bundled" before it was installed; Python, ipykernel, pandas, pyarrow, Java runtime and Apache Spark "— · not bundled in this build" |
| Package layout: the bundle plus `hds-runtime` and the `python`, `jre`, `spark` folders made by `bundle_python.sh`/`bundle_spark.sh` (pins equal to `python-runtime.lock`, `python-requirements-linux-x64.txt`, `spark-runtime.lock`), copied into `usr/lib/handu-forge` as the AppImage does | Background runtime 0.2.0-alpha.3 (`hds-runtime --version`); Python 3.12.16, ipykernel 7.4.0, pandas 3.1.2, pyarrow 26.0.1, Java 17.0.21.1+2 (Eclipse Adoptium), Spark 4.2.1: equal to `python3 --version`, the `*.dist-info` folders, `jre/release` `JAVA_RUNTIME_VERSION` and the first line of `spark/RELEASE` |
| Same, at the minimum window size 800×560 | Values wrap inside their column; nothing overflows. (The shell sidebar's last group is cut off above Messages at this height; not part of this section.) |
| `FLUTTER_VERSION=3.50.3 RUST_VERSION=1.100.1 scripts/ci/smoke-bundle.sh <release bundle>` (new components check) | pass: six runtimes "not bundled", engine and hds-runtime 0.2.0-alpha.3 |
| Same against the package layout | pass: every bundled runtime listed with the version of its files |
| Negative runs of the same script against the package layout | fail as intended: `FLUTTER_VERSION=3.50.2` ("Flutter is listed as '3.50.3 …', but … 3.50.2"); `RUST_VERSION=1.99.0`; the expected Java version read from `JAVA_VERSION` instead (17.0.21.1 vs listed 17.0.21.1+2); a `python3` that answers `--version` but fails the app's probe ("Python is listed as '— (unavailable: …)'") |
| App: `dart format -l 140`, `flutter analyze`, `flutter test` | pass: no issues; 331 tests passed (1 new: `--print-components prints the list …`) |

Not covered: building the AppImage and `.deb` themselves with `scripts/package/linux.sh` (it downloads the runtimes again; the copied folders are the ones those scripts made), the Copy button in the real app (covered by the widget test only), Windows and macOS.

## Test counts explained (2026-12-24)

The components branch counted 631 passed tests and the 0.2.0-alpha.3 report 636. There is no missing test:
- The 0.2.0-alpha.3 workspace step passed 620 tests. Its row said 636 because the 16 live-server tests (9 PostgreSQL, 7 MariaDB) had been added in; that row is now corrected.
- The components work added 11 tests, so 620 + 11 = 631.
- A rerun on dev at 0bea6cc (`cargo test --workspace --locked --no-fail-fast` with `HDS_TEST_PYTHON`) passed 631, failed 0 and ignored 18, across 87 test binaries.

Several tests return early and report "ok" when their environment variable is unset:
- `HDS_TEST_PG` and `HDS_TEST_MYSQL`: the governance quality and catalogue tests and the service runtime and scenario A tests. verify.sh's database steps do not run these against a server.
- `HDS_TEST_BUNDLE`, `HDS_RUNTIME_BIN`, `HDS_TEST_SPARK_BUNDLE` and `HDS_TEST_OLD_PYTHON`.

They are recorded in ISSUE_REGISTER as HDS-141 (first written as HDS-138, a number already in use). The components list itself is checked against a real bundle by `scripts/ci/smoke-bundle.sh`.

The database tests were then run against real servers, with `--nocapture` and no skip message seen:
- PostgreSQL 16 with TLS (local) and MySQL 8.4 (Docker `mysql:8.4`, with CI's setup grants), using `cargo test -p hds-governance --test quality --test catalog`: 14 and 7 passed, 0 failed.
- PostgreSQL 16, using `cargo test -p hds-service --test runtime --test scenario_a`: 7 and 1 passed, 0 failed.
- MariaDB, using `cargo test -p hds-governance --test quality mysql`: 1 passed.

CI's database steps now run these commands.

## Local verification for 0.2.0-alpha.4 (2026-12-24)

This version was then renamed 0.2.0, the first stable release. The checked code differs only in the version strings and in the release-notes step of `release.yml`; see "Release 0.2.0" below.

A full local run of CI's steps on dev at `35f0ada`, in a clean build folder, passed every step:
- version, fmt, clippy (`-D warnings`);
- `cargo test --workspace --locked --no-fail-fast`: 631 passed, 0 failed, 18 ignored;
- PostgreSQL 16 with TLS and MySQL 8.4 (Docker `mysql:8.4`, binary log on, CI's grants), running CI's commands (connectors `--include-ignored`, modeler migrate, governance quality and catalogue, service runtime and scenario A): 75 passed, 0 failed;
- MariaDB: 8 passed, 0 failed;
- MSRV 1.89 `cargo check`;
- Dart: design_system 38, data_grid 10, sql_editor 51 and the app 331 tests, all passing;
- licences and `cargo audit`, with the same allowed warnings as 0.2.0-alpha.3;
- end-to-end under Xvfb: 16 passed, including the notebook test with `HDS_TEST_PYTHON`;
- `flutter build linux --release`, the `hds-runtime` build, and `smoke-bundle.sh` with `FLUTTER_VERSION=3.50.3 RUST_VERSION=1.100.1`, which includes the new `--print-components` check.

## Release 0.2.0: CI failure and fix (2026-12-24)

CI on pull request #25 at `093928f` failed in "Tests": `crates/bridge/tests/scheduler.rs`, `triggers_run_pinned_pipelines_from_the_scheduler_loop`, failed with run status `running` where `succeeded` was expected. The cause is in the test:
- It wrote `new.csv` with `fs::write`, which creates the file empty and then writes it.
- With `stable_secs: 0` a file arrival trigger counts a new file and a changed file alike, so the empty file and the 2-byte file could each start a run.
- `wait_for_runs` returned once the first run had finished, and the test then looked at the newest, which was still running.

The product behaviour is as documented. The test now writes `new.part` and renames it to `new.csv`, so the file appears whole. Five consecutive local runs of `cargo test -p hds_bridge --test scheduler` passed.

## Release 0.2.0 (2026-12-24)

- Pull request #25 (dev → main): CI run 51597368406 on `a9aff71` passed (Rust, App). Merged as `68c1e5b`.
- Release run 51610024905: `prepare`, `signing-tool`, `package` and `publish` passed.
- Published v0.2.0 (not a pre-release, marked Latest): AppImage, .deb, CycloneDX SBOM and SHA256SUMS. There is no `SHA256SUMS.sig`, so the in-app updater does not offer it.

The published files were downloaded and checked on Ubuntu 24.04 under WSL2:

| Check | Result |
| --- | --- |
| `sha256sum -c SHA256SUMS` | pass: AppImage, .deb and SBOM |
| `dpkg-deb -f` | `handu-forge` `0.2.0` `amd64` |
| AppImage extracted, .deb unpacked: `hds-runtime --version` | `hds-runtime 0.2.0` in both |
| `handu_forge --print-components` under Xvfb, empty home folder, both packages | pass: engine and runtime 0.2.0, Flutter 3.50.3, Rust 1.100.1, Python 3.12.16, ipykernel 7.4.0, pandas 3.1.2, pyarrow 26.0.1, Java 17.0.21.1+2, Spark 4.2.1 |
| App under Xvfb for 15 s, empty home folder, both packages | kept running |
| `scripts/ci/smoke-bundle.sh`, both packages | **fail** on this machine: `lib/libdartjni.so: libjvm.so => not found` (HDS-142). The library was not loaded during the 15 s run (`LD_DEBUG=files`), and the script passed on GitHub's runner |

Not covered: installing the .deb, use on a real desktop, and the build-provenance attestation.

## Local verification on the owner's machine (WSL2, 2026-12-24)

The code of `a9aff71` (the 0.2.0 release commit's content), Ubuntu 24.04 under WSL2, Rust 1.100.1 and 1.89, Flutter 3.50.3. Steps ran one at a time with 6 build jobs and without debug info (`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`) to save disk space.

| Check | Result |
| --- | --- |
| `cargo test --workspace --locked --no-fail-fast` | pass: 631 passed, 0 failed, 18 ignored |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| MSRV: `cargo +1.89 check --workspace --locked` | pass |
| `scripts/dev/verify-local.sh app`: Dart format, analyze and tests | pass: design_system 38, data_grid 10, sql_editor 51, app 331 |
| Same: licences, `cargo audit` | pass, with 9 allowed warnings |
| Same: end-to-end under Xvfb | pass: 15 passed, 1 skipped (`HDS_TEST_PYTHON` was not set) |
| Same: release build, `hds-runtime` build, `smoke-bundle.sh` | pass. This bundle was built here, with Java 21 installed; the published packages still fail this script on this machine (HDS-142) |

Not run: the PostgreSQL, MySQL and MariaDB steps (no Docker on this machine), and the tests that return early without their variables (HDS-141).

## Local verification for 0.2.1 (2026-12-24)

Commit `8dd8e79`, Ubuntu 24.04 under WSL2, Rust 1.100.1 and 1.89, Flutter 3.50.3, without debug info. **No Windows or macOS build has run yet**: linking, the installers, the macOS signature and the behaviour on those systems are not verified.

| Check | Result |
| --- | --- |
| `cargo test --workspace --locked --no-fail-fast` | pass: 634 passed, 0 failed, 18 ignored. New: the Windows statement forms (2, HDS-123) and the import of macOS alpha data (1), both run on Linux |
| `cargo clippy --workspace --all-targets --locked -- -D warnings`; MSRV 1.89 `cargo check` | pass |
| `scripts/dev/cross-check.sh` (clippy for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin`, stand-in C compilers) | pass for both. Its first run found lint errors on Windows in four crates, since fixed |
| `scripts/dev/verify-local.sh app`: Dart format, analyze and tests | pass: design_system 38, data_grid 10, sql_editor 51, app 333 (new: Spark scripts planned on Windows and macOS) |
| Same: licences, `cargo audit` | pass, with 9 allowed warnings |
| Same: end-to-end under Xvfb | pass: 15 passed, 1 skipped (`HDS_TEST_PYTHON` was not set) |
| Same: release build, `hds-runtime`, `smoke-bundle.sh` | pass, with the new check that `libdartjni.so` is not in the bundle (HDS-142; Java 21 is installed here, so the plugin builds it) |
| `actionlint` 1.7.12 with shellcheck on `ci.yml` and `release.yml`; shellcheck on `scripts/ci`, `scripts/dev`, `macos.sh` and `fetch_pinned.sh` | pass |
| `check-components.sh` against a stand-in program | accepts a right list; refuses a wrong version and a missing row |

Not run: the PostgreSQL, MySQL and MariaDB steps (no Docker here), `package-windows.sh` and `package-macos.sh`, and the changed release workflow.

## First CI run of 0.2.1 and its fixes (2026-12-25)

CI run 51647949547 on `6e7b30b`: Rust and App passed; **Windows failed**: 36 Rust tests in 11 test programs; macOS was skipped. Causes: exports written by DuckDB never worked on Windows (HDS-144), a DuckDB file cannot be opened twice there (HDS-145, open), and tests that assumed Linux paths.

After the fixes, on the same PC. The Windows test programs were built from Linux with Zig (`x86_64-pc-windows-gnu`, not the MSVC build CI makes) and run on Windows 10.0.26300:

| Check | Result |
| --- | --- |
| `cargo test --locked --no-fail-fast` for hds-file-engine, hds-connectors, hds-git, hds-prep, hds-service and hds_bridge, on Linux | pass: 301 passed, 0 failed, 16 ignored |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `scripts/dev/cross-check.sh` | pass for both systems, run before the `EXPLAIN` fix below |
| Test programs on Windows | pass: 212 passed, 0 failed, 13 ignored in 20 programs, with every program that failed in CI. The first run of `shared_paths` failed: the Windows rule for pipeline SQL (HDS-123) refused harmless `EXPLAIN` options such as `FORMAT json`. Plain options are now accepted; the explained statement is still checked. After that fix the file engine and `shared_paths` tests passed again on both systems, and clippy passed |

`scripts/dev/windows-tests.sh hds-git`, the script that repeats this, passed (6 programs).

The network-path tests use `//./C:/...` on Windows: a device form that DuckDB opens as the local file, so a check that misses it shows.

Not run: the other crates and the Dart tests on this code, a Windows build with MSVC, the installer, and anything on macOS.

## Checks on the new machine for 0.2.1 (2026-12-25)

Debian 13 (x86-64), Rust 1.100.1 and 1.89, Flutter 3.50.3, Docker 26.1.5. The code is `3a00ed9` plus the changes of this section: the Windows packaging script, `.gitattributes`, two tests that could not pass on macOS, and HDS-146.

Found by reading the parts of the Windows and macOS jobs that have never run, before CI reached them:

- `package-windows.sh` switched off Git Bash's path translation before `curl` ran, so the Inno Setup download would have failed. It is now switched off after the download.
- Nothing kept LF line endings for the shell scripts and `Cargo.toml` on Windows. `.gitattributes` does now; in a clone with `core.autocrlf=true` both files were CRLF without it and LF with it.
- Three tests written after macOS last ran would fail there. `pip_runs_in_an_empty_private_folder` used GNU `stat -c`, and `a_push_address_that_is_not_utf8_is_refused` made a folder name macOS refuses; both are portable now. `writes_never_go_through_a_link_put_at_the_temporary_name` showed a real defect, HDS-146, which is fixed; the test is not limited to Linux.

| Check | Result |
| --- | --- |
| `scripts/dev/verify-local.sh rust`: version, fmt, clippy, workspace tests, PostgreSQL 16, MySQL 8.4, MariaDB 11.4, Rust 1.89 | pass; workspace tests 638 passed, 0 failed, 18 ignored |
| Tests of the 8 crates that export or use exports, in a copy where every export takes the macOS way (no `/proc/self/fd`) | pass: 346 passed, 0 failed, 15 ignored |
| `scripts/dev/cross-check.sh`, both systems | pass |
| Licence checks, end-to-end tests under Xvfb, `flutter build linux --release`, `hds-runtime`, `smoke-bundle.sh` | pass; end-to-end 15 passed, 1 skipped |
| Dart format, analyze and tests (no Dart file changed since) | pass: app 333, design_system 38, data_grid 10, sql_editor 51 |
| `cargo audit` | pass, 9 allowed warnings |
| Workspace tests with the temporary folder behind a link, as on macOS, before the HDS-146 fix | 632 passed, 2 failed: both ask for a lowercase path, on Linux only, and the link's name had capitals. They passed behind a lowercase link |

An earlier database run reported 4 failures in the background runtime tests. It was started with `docker` as the main group, and the tests then treat folders of the user's own group as open to others. With the user's own group they pass.

Not run: anything on Windows or macOS with these changes, `package-windows.sh`, `package-macos.sh`, and the notebook tests that need `HDS_TEST_PYTHON`.

### Second CI run of 0.2.1

CI run 51715224077 on `3a00ed9`, without the changes above: Rust and App passed. On Windows the Rust tests passed (568 passed, 0 failed, 18 ignored), so the 36 failures of the first run are fixed in the MSVC build too, and `flutter build windows --release` passed for the first time in this pipeline. **`package-windows.sh` failed** with `curl: (23)`, the download fault described above. macOS was skipped. The installer and everything on macOS have still not run.

### Third CI run of 0.2.1

CI run 51733432809 on `f0040b3`, 2026-12-25: all four jobs passed, in 4 hours 25 minutes.

| Job | Result |
| --- | --- |
| Rust | 721 passed, 0 failed, 18 ignored (sum of all steps, so tests that ran in more than one step count more than once) |
| App | app 333, design_system 38, data_grid 10, sql_editor 51 passed; end-to-end 15 passed, 1 skipped |
| Windows | 568 passed, 0 failed, 18 ignored. `package-windows.sh`: installed, components listed, app ran 15 s |
| macOS | 635 passed, 0 failed, 18 ignored, with the `without_handle_paths_*` tests of HDS-146. `package-macos.sh`: signature intact, components listed, app ran 15 s. Gatekeeper rejects the app, as expected without a Developer ID |

## Release 0.2.1 (2026-12-25)

Pull request #26 was merged as `41edcc1`, and release run 51770138958 passed all four jobs. The release is public, marked latest, and its tag is on that commit. The files were downloaded again and checked:

| Check | Result |
| --- | --- |
| Expected files: AppImage, `.deb`, Windows installer, macOS disk image, SBOM, `SHA256SUMS` | all present |
| `sha256sum -c SHA256SUMS` | 5 of 5 OK |
| Provenance records on GitHub | each of the 5 files has one that names its checksum, `release.yml` on `main`, commit `41edcc1` and this run |
| Release notes | the "Fixed" part of 0.2.1, the system warnings and the note about the updater were read |

Not checked: the signatures of the provenance records (`gh` 2.46.0 here has no `attestation` command), and the apps by hand on Windows, macOS or Linux. No update signing key is set, so there is no `SHA256SUMS.sig` and the in-app updater does not offer this release.

## Documentation and screenshots (2026-12-25)

On `dev` after 0.2.1; no code changed.

| Check | Result |
| --- | --- |
| `xvfb-run -a flutter test integration_test/ui_tour_test.dart -d linux` with `HDS_SHOTS` | pass, 1 test. It saved 51 screenshots; 8 of them, cropped to 1600×850, are in `docs/images` |
| Links and anchors inside the repository, in README, SUPPORT, `docs/README.md` and the user pages | all found |
| README rendered by GitHub's Markdown service, and its diagram by Mermaid 11 | looked at: images, tables and diagram show |

The recipe step count in the README, the user guide and DEVELOPMENT_STATUS was corrected from 22 to 21, the number in `StepKind` and in the app's step list.
