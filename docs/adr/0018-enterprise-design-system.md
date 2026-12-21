# ADR-0018: Enterprise visual design: bundled fonts, dark chrome, shared surfaces

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

After Phase 3 every workspace worked, but a tour of the real app (`integration_test/ui_tour_test.dart`, screenshots before and after this change) showed the stock Material look:

- pill-shaped segmented buttons, filled floating-label inputs and full-size switches;
- the platform's default font, different on every OS;
- a bare menu strip and an empty Home page;
- icon-only toolbars with no labels for the main actions;
- a Connections workspace whose saved connections were hidden in a collapsed folder beside a large empty pane;
- a SQL editor drawn with a blue form-field outline and no line numbers.

The product brief asks for a professional data workbench that people use all day. Phase 2 of IMPLEMENTATION_PLAN.md already set out design tokens (tokens v2, under the UI architecture of ADR-0010). This ADR records the visual language built on top of them.

Constraints:

- no network at run time, so fonts cannot be fetched (network policy);
- widgets render controller state only;
- tests find controls by tooltip and text, which this change must keep stable.

## Decision

1. **Bundled fonts.** Inter (interface text) and JetBrains Mono (SQL, data cells, paths) ship as assets of the `design_system` package, under the SIL Open Font License 1.1. Their licence texts are registered with Flutter's `LicenseRegistry` at start-up (`HdsFonts.registerLicenses()`), so they appear on the About → Licenses page. Nothing is downloaded. `context.mono` and the theme name the families with `package: design_system`.
2. **Dark chrome, light or dark work surfaces.** The title bar, navigation and their hover and selection colours come from `HdsColors.chrome*` and stay dark in both themes. Work surfaces (`canvas`, `panel`, `panelAlt`) follow the theme. One cobalt accent sits beside semantic tones (success, warning, danger, info).
3. **Title bar.** It holds the product mark, the menus (except on macOS, which keeps its own menu bar), a command search field that opens the command palette (Ctrl+K), and chips for the open project and the network mode.
4. **Shapes and density.** Radii are 4, 6 and 8 px, with no pills. Controls are 30 px high with hairline borders. Inputs are outlined, with labels that always float. Grid rows are 26 px.
5. **Shared surfaces** in `design_system/lib/src/widgets/surfaces.dart`:
   - `WorkspaceHeader`, `SectionCard`, `StatTile`, `IconTile`;
   - `StatusBadge`, which truncates instead of overflowing;
   - `KeyValueTable`, `SettingRow` with `HdsSwitch`;
   - `ToolbarButton`, an icon-plus-label button with primary, active and icon-only modes;
   - `HdsViewTabs`, compact underlined view tabs.

   Workspaces compose these instead of styling Material widgets one by one.
6. **Labelled primary actions.** The main actions of a toolbar carry a text label: Run, Run all and Explain in SQL Studio; Filter, Profile and Query in the Explorer. Secondary actions stay icon-only, with tooltips. When a toolbar is too narrow, labels give way to icons, and the label becomes the tooltip.
7. **Overview pages instead of empty panes.**
   - **Home:** project statistics, quick actions and environment facts read from the engine (version, DuckDB version, network policy, credential store).
   - **Connections:** a table of every saved connection, with type, target, access mode and live status, plus the database types in this build.

   Every number shown is read from controller state. None is invented.
8. **Code surfaces are not form fields.** The SQL editor has no fill and no focus outline. It has a line-number gutter, painted at the y position of each line's first character as the editor laid it out, so wrapped lines stay aligned. Only visible lines are measured.

## Consequences

- The app looks the same on Windows, macOS and Linux. The seven font files add about 2.4 MB to the bundle.
- Tooltips and visible texts used by tests are unchanged. The few tests that named a widget type (`SwitchListTile`, `ToolbarIconButton` for Run all) now name the new widgets. The Connections tests find names inside the tree (`Key('conn.tree')`), because the overview lists them too.
- Folders in the connection tree start expanded. A folder the user collapses stays collapsed for the session.
- The tour test takes screenshots for review but asserts only that each screen renders without exceptions. Golden image tests were added later (ADR-0019).
