# ADR-0017: Data Preparation: JSON recipes compiled to one DuckDB query

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

Phase 3 of IMPLEMENTATION_PLAN.md adds Data Preparation: "a step-based recipe (JSON) compiled to DuckDB SQL; bounded previews using the same SQL with `LIMIT`; the step list with undo and redo". The exit criterion is "preview vs full-run equivalence tests for recipes". The product brief adds:

- column selection, renaming and removal; type conversion; filtering and sorting;
- duplicate removal and missing-value handling;
- string and date/time transforms;
- conditional and calculated columns;
- grouping and aggregation, pivot and unpivot;
- union and every join kind (inner, left, right, full outer, cross, semi, anti);
- window functions and ranking;
- custom SQL;
- Python and Spark transforms (later phases).

It also asks that "preview semantics remain consistent with full execution".

The engine already has:

- in-memory DuckDB sessions with extensions locked off (`hds_file_engine::analytics`), cancellable per session (ADR-0013);
- `sql_text` for quoting identifiers and literals and for splitting statements;
- export of a query to CSV, Parquet or JSON Lines that never replaces a file unless the user confirmed it.

## Decision

1. **A recipe is a JSON document** (`recipes/<id>.hdr.json` in the project, `format: 1`).
   - It holds an input source, further sources for joins and unions, and an ordered list of steps.
   - Each step has an `id`, an `enabled` flag and an `op` tag with typed parameters (`hds_prep::StepKind`, 22 kinds).
   - Steps name columns and carry literal values. Only `calculated` (an expression) and `sql` (a query over `input`) carry SQL.
   - Files with a larger `format` are refused rather than misread.
2. **The recipe compiles to one statement** (`hds_prep::compile`): a `WITH` of one CTE per source and per enabled step, then `SELECT * FROM <last CTE>`.
   - Identifiers and literals go through `sql_text`.
   - Type names come from an allowlist.
   - Expressions and custom SQL pass `check_fragment`: no `$`, no `E'…'` strings, balanced brackets, no `;` except a trailing one.
   - The whole plan must then split into exactly one statement, so a fragment cannot end its CTE and start another statement. Custom SQL must also be a row-returning query and pass the usual extension check.
3. **Preview is the full query plus `LIMIT n + 1`.** A full run is the same query, unlimited, written by the existing export path. "Truncated" means more than `n` rows exist. The same text runs in both cases, so they cannot drift apart.
   - Steps without a defined order (distinct, group, pivot, joins) give the same multiset in a preview, not always the same first `n` rows. The UI says "first N rows" only, and offers "Count rows", which counts the whole result.
4. **The check is `DESCRIBE` per step** (`hds_prep::analyze`). It reports each step's output columns and the first failing step; later steps are marked blocked and not checked. It reads no rows beyond what DuckDB needs to infer a file's schema. The editor shows these columns in its column pickers, so most mistakes are caught before a preview runs.
5. **Sessions:** each opened recipe uses its own SQL session id (from 2^21; Explorer consoles count from 1 and SQL Studio from 2^20).
   - `cancel_sql` stops a preview, count or run; the session is closed when the recipe is closed, the project changes or the app exits.
   - Previews are not written to query history, because the user did not type that SQL.
6. **Editing stays in Dart.**
   - The app keeps the recipe as a JSON map, so unknown fields survive.
   - It describes the parameters of each step in a catalogue (`recipe_doc.dart`) and renders the forms from it.
   - Undo and redo are snapshots of the JSON, one per change that alters it.
   - Saves are debounced (800 ms), with a flush before the project closes.
   - Checks and previews are debounced (300 ms), and results that arrive after a newer request are dropped.
7. **Files only, for now.** Sources are CSV, TSV, Parquet, JSON or JSON Lines. Excel sheets and database tables as sources, and Python and Spark steps, are not built. The menu lists Python and Spark as "planned", disabled.
   - *Update 2026-12-19:* sheets of Excel and OpenDocument workbooks and tables of open connections are now sources ([ADR-0020](0020-prep-spreadsheet-and-table-sources.md)). Python and Spark steps are still planned.

## Consequences

- One query per recipe means DuckDB plans the whole recipe: filters move into the file scans and nothing is materialised between steps. A preview of step 3 of 20 compiles only steps 1–3.
- An imported recipe with a custom SQL step can read any file the user can read: DuckDB file functions are available, as in SQL Studio. It cannot install or load extensions (they are locked off), reach the network, or run a second statement. Its results stay in the preview or in a file the user picked. Recipes are data, but users should treat custom SQL in a recipe from someone else as they would a query.
- Previews of unordered steps can show different rows from run to run. Their counts and columns agree with the full run, and every preview row is a row of it; `previews_match_full_runs_at_every_step` checks this at limits 1, 50, 4,500 and 10,000.
- Adding a step kind means a `StepKind` variant with its compile rule and test, plus a catalogue entry in Dart. Recipes from a newer app with unknown steps fail to load with a clear error; they are not silently dropped.
