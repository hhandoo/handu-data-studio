# ADR-0019: Workbench documents: shared tab strip, open-tab persistence, panel widths, golden images

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

Phase 2 of IMPLEMENTATION_PLAN.md asks for:

- a multi-document tab strip shared by the workspaces;
- a resizable inspector;
- open tabs and panel sizes kept in `app.sqlite`;
- golden tests for the light and dark themes.

Before this change:

- the Data Explorer and SQL Studio each drew their own tab chips, with different close, unsaved-change and keyboard behaviour;
- tabs were lost on every launch;
- only the Explorer's file panel kept its width.

Constraints:

- restoring tabs must not open network connections on its own (network policy);
- saved state must not hold result data (large data is never materialised in Dart, and results can be confidential);
- a broken or newer preference value must never stop the app from starting.

## Decision

1. **One tab strip.** `DocumentTabStrip` in `design_system` draws document tabs for both the Explorer and SQL Studio:
   - icon, title and tooltip;
   - an unsaved-text dot, which turns into the close button on hover;
   - a busy indicator;
   - middle-click to close;
   - a context menu with Close, Close Others, Close to the Right and Close All;
   - drag to reorder;
   - the active tab scrolled into view.

   Its semantics label says "Tab name, unsaved". Ctrl+Tab and Ctrl+Shift+Tab cycle the tabs of the current workspace. Closing several tabs that hold unsaved SQL asks once for the whole group.

   The Data Modeler and Data Preparation stay single-document workspaces, each with a list of models or recipes. They save automatically, so a tab strip would add no safety.
2. **Open tabs are a separate preference.** `workbench.open_tabs` is stored apart from the layout document:
   - the bridge checks it is a JSON object of at most 4 MiB;
   - `OpenTabsKeeper` writes it 800 ms after the last change, and again on exit.

   The list holds, per tab:
   - file paths;
   - database-file tables (path, schema, name);
   - SQL console text;
   - SQL Studio tabs (title, text, target profile id, row limit);
   - the active tab of each workspace.

   It holds no results, filters, sort order or scroll position. It also drops the link between a tab and its saved query: a restored tab no longer knows which saved query it came from, so it cannot update that query in place.
3. **Restore never connects.** On launch the keeper reads the saved connection list (local metadata only) so that a tab can show the name of its target. It never opens a connection. Files that moved or were deleted are skipped, and one message reports how many tabs could not be reopened. An unknown format version or broken JSON is ignored.
4. **Panel widths are layout.** The SQL Studio library, the Data Modeler inspector and the Data Preparation step list are resizable splits. Their widths are kept in the layout preference, next to the Explorer's file panel width. Values that are missing, out of range or of the wrong type fall back to the defaults.
5. **Golden images on Linux.** The design system has a gallery of its shared surfaces, and the app has the Home overview and SQL Studio with a result. Each is rendered in light and dark against fixed data (the fake engine). For these tests only, the bundled fonts and the SDK's Material icon font are loaded. Text rendering differs between operating systems, so the comparisons run on Linux only. CI's Flutter tests run on Linux, with the same pinned Flutter version.

## Consequences

- A restored SQL Studio tab whose connection is closed shows its target, but cannot run until the user connects. This is deliberate.
- A tab restored from a saved query is no longer linked to it. Saving writes a new saved query.
- Golden images change whenever the look changes on purpose. Regenerate them with `flutter test --update-goldens test/golden_test.dart`, and check the new images by eye before committing.
- The golden images found two defects that ordinary widget tests missed:
  - several theme text styles (text buttons, menu items, badges, input hints) named no font family, so they fell back to the platform's default font instead of Inter;
  - the Home environment and statistics cards were `const` widgets that did not listen to their controllers, so "Credential store: Checking…" could stay on screen after the status had loaded.

  Both are fixed and covered by tests.
