# ADR-0014: Data Modeler: JSON model documents checked by a Rust engine

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

Phase 3 of IMPLEMENTATION_PLAN.md adds a Data Modeler (G-01). It covers:

- entities, columns, keys and relationships (1:1, 1:N, M:N);
- logical and physical models, fact, dimension and bridge roles, calculated columns;
- a diagram canvas, undo and redo, autosave;
- reverse engineering from live connections;
- DDL generation per database;
- relationship suggestions and bridge-table resolution.

A model belongs to a project, must survive app upgrades, and must be easy to diff and put under version control. The SQL it produces runs against real databases, so its correctness and safety cannot depend on UI code.

## Decision

1. **A new domain crate, `hds-modeler`, owns everything that decides correctness:**
   - the document format (`DataModel`, format version 1);
   - validation, which returns errors and warnings with codes and the entity, column or relationship they concern;
   - DDL per dialect: SQLite, PostgreSQL, MySQL/MariaDB and DuckDB;
   - reverse engineering through the `Connector` trait, relationship suggestions, many-to-many resolution, automatic layout;
   - model files.

   `crates/bridge/src/api/modeler.rs` only converts and delegates.
2. **Models cross the FFI boundary as JSON documents**, not as generated FRB classes. The Dart app keeps a mirror (`ModelDoc`) that it edits locally and sends back whole for each check, save or DDL request. This keeps the file format, the Rust types and the bridge in one place. A model of a few hundred tables serialises in well under a millisecond, which is fine for the per-edit traffic (validation is debounced at 250 ms and autosave at 800 ms).
3. **Storage:**
   - Each model is a file, `<project>/models/<id>.hdm.json`, written atomically (temp file and rename). Model ids are restricted to safe file names.
   - Explicit "save version" snapshots, and models that are deleted, go to `models/.history/<id>/`. Delete is therefore a move, never a removal.
   - Import never replaces a model with the same id; it gets a new id. Export refuses to overwrite.
   - Files over 32 MiB are refused.
4. **Undo and redo are JSON snapshots** of the document, limited to 200 steps, held in the controller. A drag is one step, and a text field commits on Enter or loss of focus, not on each key. Restoring a saved version is itself an undoable edit.
5. **Generated SQL is never run without the user.**
   - The DDL dialog shows the script.
   - "Apply to connection…" lists only open connections, and read-only ones cannot be chosen (the engine's read-only guard also refuses writes).
   - A confirmation names the connection and database.
   - Scripts only create tables. Nothing is dropped or altered: a diff-to-ALTER feature is planned and will need its own preview and confirmation.
6. **User-typed SQL fragments are checked.** Defaults, calculated-column expressions and dialect-specific types are placed into DDL. Validation refuses a fragment that contains `;`, a comment or unbalanced quotes or brackets, and a type must match a type-name syntax. Identifiers are quoted through `hds_file_engine::sql_text` (backticks for MySQL).
7. **AppController gains a "before project change" hook**, so the modeler saves pending edits before a project is closed, switched or copied.

## Consequences

- Model files are plain, versioned JSON. They are readable in diffs and can be edited by hand. Unknown fields are not preserved by the Dart mirror, so a future format change must bump `format_version`, and older apps refuse newer files.
- The Dart mirror duplicates the field list of `DataModel`. A model round-trip test in `modeler_test.dart` and the end-to-end test through the real engine catch drift.
- Not covered yet: diff-to-ALTER against a live database, alignment guides, sharing the canvas with the future pipeline editor, and import of MySQL `ON DELETE` rules (the MySQL connector does not report them).
