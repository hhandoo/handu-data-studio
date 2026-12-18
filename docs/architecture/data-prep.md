# Data Preparation

Data Preparation shapes a data file with a list of steps: clean, filter, reshape, combine. Each step can be previewed, and the result is written to a new file. A recipe never changes the files it reads.

Decision record: [ADR-0017](../adr/0017-data-preparation.md).

## Pieces

| Piece | Where | Role |
| --- | --- | --- |
| `Recipe`, `Source`, `Step`, `StepKind` | `crates/prep/src/recipe.rs` | The document format (`format: 1`) |
| `compile`, `Plan`, `check_fragment` | `crates/prep/src/compile.rs` | One `WITH` query per recipe; checks of names, types and SQL fragments |
| `analyze`, `preview`, `count_rows`, `run_to_file` | `crates/prep/src/exec.rs` | Run a plan in an analytics session |
| `list/load/save/delete/import/export_recipe` | `crates/prep/src/store.rs` | `recipes/<id>.hdr.json` in the project; atomic writes; deletes move the file to `recipes/.history/` |
| `api::prep` | `crates/bridge/src/api/prep.rs` | FFI surface; recipes cross as JSON |
| `RecipeDoc`, `stepSpecs`, `describeStep` | `apps/desktop/lib/src/prep/recipe_doc.dart` | The document as the app edits it; parameter catalogue |
| `PrepController` | `prep_controller.dart` | Open recipe, selection, undo/redo, autosave, check and preview, runs |
| `PrepPage`, `StepEditor` | `prep_page.dart`, `step_editor.dart` | Recipe list, step list, parameter forms, preview |

## Steps

| Group | Steps |
| --- | --- |
| Columns | Keep columns, Remove columns, Rename columns, Change type, Calculated column, Conditional column |
| Rows | Filter rows (all/any conditions; =, ≠, <, ≤, >, ≥, contains, starts/ends with, regex, missing), Sort rows, Remove duplicates (whole rows, or by key keeping the row that sorts first), Remove rows with missing values |
| Clean | Fill missing values (a value, mean, median, mode), Text transform (trim, case, collapse spaces, replace, regex replace, substring, split part, pad, length), Date and time (parts, start of month/year, format, parse), Replace values |
| Reshape | Group and aggregate, Pivot, Unpivot, Window and rank (row number, rank, dense rank, percent rank, ntile, previous/next value, running sum/average/count) |
| Combine | Join (inner, left, right, full, cross, semi, anti; optional prefix for the joined columns), Append rows (union by name, optionally distinct) |
| Advanced | Custom SQL: a query over the previous step, read as `input` |
| Planned | Python transform, Spark transform (shown disabled) |

## The query

For a recipe reading `orders.csv` that keeps paid orders and totals them by region:

```sql
WITH
  "src_0" AS (SELECT * FROM read_csv_auto('/data/orders.csv')),
  "step_1" AS (SELECT * FROM "src_0" WHERE "status" = 'paid'),
  "step_2" AS (SELECT "region", sum("amount") AS "total" FROM "step_1" GROUP BY ALL)
SELECT * FROM "step_2"
```

- Disabled steps are left out.
- A further source gets a CTE only when a step uses it.
- "Show the query" displays this text, and "Open in SQL Studio" opens it in a new query tab.

## Previews and runs

| Action | Query | Rows |
| --- | --- | --- |
| Preview step *k* | plan up to *k* + `LIMIT n + 1` | at most *n* (100, 1,000 or 10,000), held in memory |
| Count rows | `SELECT count(*) FROM (plan up to k)` | none |
| Check | `DESCRIBE` of the plan up to each step | none |
| Run to file | the whole plan, through the export path | all, streamed by DuckDB to CSV, Parquet or JSON Lines |

A run never replaces an existing file without confirmation. A failing step is shown in the step list (red) and in its editor; the steps after it are marked as not checked; and **Run** is disabled until it is fixed or disabled.

## Files

- Recipes live in `<project>/recipes/<id>.hdr.json`, at most 8 MB, written atomically.
- Deleting a recipe moves it to `<project>/recipes/.history/<id>/deleted-<time>.hdr.json`.
- Import copies a recipe file into the project; on an id clash it takes a new id.
- Export writes a copy and refuses to replace a file.
