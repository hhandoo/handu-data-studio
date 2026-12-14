# ADR-0010: UI architecture: controllers, Engine interface, custom grid

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Business logic must stay out of widgets, the UI must be testable without native code, and the grid must handle millions of rows and thousands of columns.

## Decision

ChangeNotifier controllers (`AppController`, `ExplorerController` + tab models, `UpdateController`) exposed through an `InheritedWidget` scope; no state-management framework. Controllers depend on the `Engine` interface; widget tests use `FakeEngine`. The grid (`packages/data_grid`) is built on `two_dimensional_scrollables` `TableView` with a paged LRU source. Material widgets come from `package:material_ui` (Flutter 3.47+ split).

## Consequences

Few dependencies and full control of grid behaviour; more code to maintain than an off-the-shelf grid. Pages that render controller state must listen to the controllers explicitly (a regression caught by widget tests).
