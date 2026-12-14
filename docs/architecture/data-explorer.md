# Data Explorer

## File detection

`hds_file_engine::format::detect` combines the extension with magic bytes (`PAR1`, SQLite header, DuckDB `DUCK`, `%PDF`, Avro `Obj\x01`, ORC, `ARROW1`, PNG/JPEG/GIF/WebP/BMP, OLE2 for `.xls`, ZIP with `[Content_Types].xml` for OOXML / `mimetype` for ODS) and a UTF-8 text sniff. The result names a viewer:

| Viewer | Formats | Backend |
| --- | --- | --- |
| Table | CSV, TSV, Parquet, JSON, JSON Lines | DuckDB (`read_csv_auto`, `read_parquet`, `read_json_auto`) |
| Spreadsheet | XLSX, XLSM, XLSB, XLS, ODS | calamine |
| Text | TXT, LOG, YAML, XML, Markdown, other text | byte-offset paging |
| Image | PNG, JPEG, GIF, WebP, BMP | Flutter image codec |
| Unsupported | Avro, ORC, Arrow IPC, PDF, ZIP, SQLite/DuckDB databases | explanatory note (planned phase) |

Formats are only shown as supported once implemented and covered by tests.

## Tabular datasets (DuckDB)

Opening a file creates an in-memory DuckDB database with a `dataset` view over the file reader. Nothing is copied:

- **Paging**: `SELECT … FROM dataset [WHERE …] [ORDER BY …] LIMIT n OFFSET m`. Pages are 200 rows; the UI keeps an LRU of pages (`PagedGridSource`).
- **Trade-off**: deep `OFFSET`s on CSV rescan from the start. This keeps memory flat regardless of file size at the cost of latency on very deep jumps. Parquet benefits from row-group pruning. A future optimization is materializing to a temporary DuckDB table on demand (explicit user action, with disk-usage shown).
- **Sort**: column names are validated against the schema and quoted; direction is an enum. Never string-interpolated from user input.
- **Search**: `concat_ws(' ', cols…) ILIKE ?` with a bound parameter. Filters use `TRY_CAST` for comparisons, so mixed-type data doesn't error.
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

## SQL console

Scripts are split client-side into statements (respecting quotes, comments and dollar-quoting). All statements run in a session DuckDB connection; the last row-returning statement's result is streamed with `stream_arrow` and capped at the row limit (`truncated` flag reported). History is recorded to the open project with status `ok / error / cancelled`.

## Spreadsheets

`calamine::open_workbook_auto`, one sheet cached at a time. Header mode, type inference per column (from the first 1,000 non-empty cells), formula text for the visible page, and error-cell counts. Spreadsheets are read-only; values shown are cached results, which the UI states.

## Text

Reads lines from a byte offset, decoding lossily as UTF-8 and capping a single line at 64 KiB, so multi-gigabyte logs open instantly and page as the user scrolls.

## Grid (packages/data_grid)

`two_dimensional_scrollables` `TableView` with pinned header row and row-number column; only visible cells are built in both axes. Keyboard navigation, column resize, click-to-sort, NULL rendering, Ctrl+C (cell) / Ctrl+Shift+C (row as TSV), context menu.
