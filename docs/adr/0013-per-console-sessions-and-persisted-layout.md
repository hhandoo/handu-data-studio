# ADR-0013: Per-console SQL sessions and a persisted workbench layout

- **Status:** Accepted
- **Date:** 2026-12-16

## Context

Every SQL console in the Data Explorer shared one in-memory DuckDB session and one interrupt handle held in `AppState` (HDS-005). Cancelling or closing any console interrupted whichever query was running, and tables created in one console appeared in all of them. Phase 2 also needs the workbench layout (sidebar, panels, last workspace) to survive restarts, and it adds chrome widgets that render several controllers at once.

## Decision

1. **One DuckDB session per SQL console.** `AppState::sql_sessions` maps a console id (chosen by the Dart `ExplorerController`) to an `AnalyticsSession` and its `InterruptHandle`. A session is created on the console's first query or export. `run_sql`, `export_sql` and `cancel_sql` take the console id. `close_sql_session` interrupts and drops the session when the console closes. Sessions remain in-memory DuckDB databases with the same hardening as before; nothing is written to disk.
2. **Layout is an app preference, not project data.** The Dart `LayoutPrefs` document (sidebar collapsed, Messages panel open state and height, Explorer file panel width, last workspace) is stored as JSON under the `appearance.layout` key in `app.sqlite`. It goes through `get_ui_layout`/`set_ui_layout`, which accept only a JSON object of at most 64 KiB. Unknown or malformed values fall back to defaults on both sides, so a bad document can never stop the app from starting. No migration is needed because preferences are key-value rows.
3. **Notices are kept in memory only.** `NotificationCentre` holds the last 200 notices of the session for the Messages panel. Notices can contain file paths and object names, so they are never persisted.
4. **Shell chrome listens for itself.** `AppScope` is an `InheritedWidget` that doesn't notify on controller changes. Chrome widgets that are `const` children of the shell (sidebar, Messages panel, status bar, bottom bar) therefore wrap their content in a `ListenableBuilder` over the controllers they render (HDS-029), following the rule already noted in ADR-0010.

## Consequences

- Consoles are independent, as users expect from separate tabs. Each costs one DuckDB instance (a few MB) for as long as it is open.
- Saved queries and history are unchanged: they belong to the project, not the session.
- Per-machine layout stays out of projects, so sharing a project doesn't carry one person's window arrangement.
- Open-tab restoration is not covered by this decision. When it is added, tabs that reference files need path validation and a decision about whether a project or the app owns them.
