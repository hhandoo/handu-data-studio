# Data Explorer

## File detection

`hds_file_engine::format::detect` combines the extension with magic bytes (`PAR1`, SQLite header, DuckDB `DUCK`, `%PDF`, Avro `Obj\x01`, ORC, `ARROW1`, PNG/JPEG/GIF/WebP/BMP, OLE2 for `.xls`, ZIP with `[Content_Types].xml` for OOXML / `mimetype` for ODS) and a UTF-8 text sniff. The result names a viewer:

| Viewer | Formats | Backend |
| --- | --- | --- |
| Table | CSV, TSV, Parquet, JSON, JSON Lines | DuckDB (`read_csv_auto`, `read_parquet`, `read_json_auto`) |
| Spreadsheet | XLSX, XLSM, XLSB, XLS, ODS | calamine |
| Text | TXT, LOG, YAML, XML, Markdown, other text | byte-offset paging |
| Image | PNG, JPEG, GIF, WebP, BMP | Flutter image codec |
| Database | SQLite (`.sqlite`, `.db`, …), DuckDB (`.duckdb`) | rusqlite / DuckDB `ATTACH … (READ_ONLY)` |
| Unsupported | Avro, ORC, Arrow IPC, PDF, ZIP | explanatory note (planned phase) |

Formats are only shown as supported once implemented and covered by tests.

## Tabular datasets (DuckDB)

Opening a file creates an in-memory DuckDB database with a `dataset` view over the file reader. Nothing is copied:

- **Paging**: `SELECT … FROM dataset [WHERE …] [ORDER BY …] LIMIT n OFFSET m`. Pages are 200 rows; the UI keeps an LRU of pages (`PagedGridSource`).
- **Trade-off**: deep `OFFSET`s on CSV rescan from the start. This keeps memory flat regardless of file size at the cost of latency on very deep jumps. Parquet benefits from row-group pruning. A future optimization is materializing to a temporary DuckDB table on demand (explicit user action, with disk-usage shown).
- **Sort**: column names are validated against the schema and quoted; direction is an enum. Never string-interpolated from user input.
- **Search**: `concat_ws(chr(31), COALESCE(CAST(col AS VARCHAR), '') …) ILIKE '%' || 'term' || '%'`. The term is embedded as an escaped SQL string literal (`sql_text::quote_literal`), not a bound parameter. The unit-separator character stops a match spanning two adjacent columns. `%` and `_` in the term act as `ILIKE` wildcards.
- **Profile**: DuckDB `SUMMARIZE` (min, max, approx distinct, mean, std, quartiles, count, null %).
- **Cell values** are formatted with Arrow's `ArrayFormatter` and truncated at 4,096 characters for display; "view full value" shows the complete text of what was fetched.
- **Cancellation**: `InterruptHandle::interrupt()`; interrupted queries surface as `Cancelled`, not as errors.

### Engine hardening

Every DuckDB connection runs:

```sql
SET autoinstall_known_extensions = false;
SET autoload_known_extensions = false;
SET allow_community_extensions = false;
SET lock_configuration = true;   -- SQL cannot re-enable the above
```

In addition, `INSTALL`, `FORCE INSTALL`, `LOAD` and `UPDATE EXTENSIONS` statements are rejected before execution, because an explicit `INSTALL` would otherwise download from extensions.duckdb.org. Parquet and JSON are compiled in (`duckdb` crate features `bundled, parquet, json`). Tests assert that `read_csv('https://…')`, explicit installs and attempts to re-enable autoinstall all fail without a network connection. A consequence of the configuration lock is that `SET` statements are not available in the console.

## Column filters

Filters (`contains`, `=`, `≠`, `>`, `<`, `is empty`, `is not empty`) combine with AND and with global search. Column names are validated against the dataset schema and quoted; values are escaped as SQL string literals (`sql_text::quote_literal`), never spliced raw. `contains`, `=` and `≠` compare the column's text form. `>`/`<` use `TRY_CAST(value AS <column type>)`, so numbers compare numerically and dates chronologically; a value that cannot be cast matches no rows instead of raising an error. The UI shows active filters as removable chips and reports "N of M rows match".

## Database files (read-only)

Opening a SQLite or DuckDB file lists its user tables and views (`hds_file_engine::database::list_objects`); choosing one opens it as a dataset tab with the same paging, sort, filter, search and export as files.

- **SQLite** is opened with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only=ON`; paging uses SQLite SQL directly. Column profiles are not offered for SQLite tables. Long queries are cancellable through the SQLite interrupt handle.
- **DuckDB** files are attached to a hardened in-memory session with `ATTACH … (READ_ONLY)` and served by the tabular engine, so profiles work. The file may come from someone else, so the session is confined (`hds_file_engine::confined`: after the attach DuckDB may open no file) and a view is opened only after `hds_file_engine::sql_guard` checked its stored SQL, and that of the views it reads, before DuckDB binds it. A view that names a network share, device path or URL (as text, or as a qualified table name such as `"//host/share/x".csv`, which DuckDB would read as the file `//host/share/x.csv`), builds a path when it runs, runs SQL held in text (`query`) or calls a macro of the file is not opened, with a message saying why; tables and views over the file's own tables open as before. A view that reads a *local* file (`read_csv('/data/x.csv')`) is refused by DuckDB ("disabled by configuration"): to use such a view, open the file it reads directly, or attach the database in a SQL console, where the user's own SQL keeps full file access. A database table tab has no SQL console of its own ("Database tables are browsed read-only here").

Tests assert that the file bytes are unchanged after browsing and that write statements on the handle fail.

## Export

Export writes the rows the user sees: current filters, search and sort, and visible columns in order — not just the loaded page. From the SQL console it writes the *full* result of the last single row-returning query, ignoring the display row limit.

| Source | Formats |
| --- | --- |
| Files and DuckDB tables, SQL console | CSV (header), Parquet (zstd), JSON Lines |
| SQLite tables | CSV (streamed) |

Safety rules (`hds_file_engine::export`):

1. If the destination exists and the caller did not pass `overwrite = true`, nothing is written and `already_exists` is returned. The UI then asks "Replace existing file?"; only an explicit **Replace** sends `overwrite = true`.
2. Data is written to a hidden `.<name>.<random>.hds-partial` file, created exclusively (never an existing file or link) in the destination folder, and renamed into place only after the export succeeded, so a failed or cancelled export never damages an existing file and leaves no partial output.
3. Directories are never targets; the destination's parent must exist.

While an export runs, its toolbar button shows a spinner and a **Cancel export** button. Cancel interrupts the dataset's (or console's) DuckDB connection; the partial file is removed and the user is told that nothing was written.

## SQL console

Scripts are split client-side into statements (respecting quotes, comments and dollar-quoting). All statements run in the console's own in-memory DuckDB session (one per console, created on first use and dropped when the console closes), so tables, views and macros created in one console are invisible to the others and Cancel only interrupts that console. The last row-returning statement's result is streamed with `stream_arrow` and capped at the row limit (`truncated` flag reported). History is recorded to the open project with status `ok / error / cancelled`.

## Spreadsheets

`calamine::open_workbook_auto`, one sheet cached at a time. Header mode, type inference per column (from the first 1,000 data rows below the header; empty cells don't affect the type), formula text for the visible page, and error-cell counts. Spreadsheets are read-only; values shown are cached results, which the UI states.

## Text

Reads lines from a byte offset, decoding lossily as UTF-8 and capping a single line at 64 KiB, so multi-gigabyte logs open instantly and page as the user scrolls.

## Grid (packages/data_grid)

`two_dimensional_scrollables` `TableView` with pinned header row and row-number column; only visible cells are built in both axes. Keyboard navigation, column resize, click-to-sort, NULL rendering, Ctrl+C (cell) / Ctrl+Shift+C (row as TSV), context menu.
