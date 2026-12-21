# Warehouse (`hds-warehouse`)

The Warehouse workspace (Ctrl+8, under Sources) holds local DuckDB warehouses for curated tables.

- Engine: the `hds-warehouse` crate (`crates/warehouse`).
- Bridge API: `crates/bridge/src/api/warehouse.rs`.
- UI: `apps/desktop/lib/src/warehouse/`.
- Decision record: [ADR-0024](../adr/0024-local-duckdb-warehouse.md).

## Layout

```
<data_dir>/warehouses/
  sales/
    warehouse.duckdb          # the database (WAL beside it while open)
    backups/
      sales-20261219-143005.duckdb
      sales-20261219-150210-before-restore.duckdb
  .deleted/                   # removed warehouses, moved here, never erased
```

Inside `warehouse.duckdb`:

- User schemas (`main`, plus any created) hold managed tables and views.
- External tables are views over local files.
- The hidden `_hds` schema holds:
  - `meta`: the format version;
  - `external`: where each external table points;
  - `loads`: the load history, with ids from `load_seq`.

## Operations

| Area | What it does | Safeguards |
| --- | --- | --- |
| Explorer | Schemas, tables (row estimate), views, external tables (location, format), columns, first 500 rows | `_hds` hidden |
| SQL | Scripts; rows of the last statement, capped at 10,000 | `INSTALL`/`LOAD` refused; configuration locked; cancellable |
| Schemas | Create; drop when empty | `main` and `_hds` protected |
| Tables and views | Create from one query; drop | Single row-returning query only; drop confirmed in the UI |
| External tables | View over `read_parquet` / `read_csv_auto` / `read_json_auto`; globs and Hive partitioning | Local paths only; files read once at registration; drop never touches files |
| Load | Replace, append, incremental (watermark), merge (keys, optional delete of missing keys) from a file or a query | One transaction; column checks; NULL or duplicate keys refused; history recorded |
| SCD2 | `valid_from`, `valid_to`, `is_current`; tracked columns (default: all non-key); close missing keys; effective time | One transaction; keys checked; time must move forward; reserved column names refused |
| Backups | Full copy with the connection closed; list; restore; delete | Restore takes a safety backup first; ids must be files in `backups/`; delete confirmed |
| Storage | File, WAL and backup sizes; used and free blocks; per-table rows and approximate bytes | Per-table bytes labelled approximate |
| Remove | Moves the folder to `.deleted/` | Confirmed in the UI; nothing erased |

## Loads in detail

The source is a temporary view `_hds_load_src`:

- **A file:** `SELECT * FROM read_parquet('…')` or another reader. The format comes from the extension or is chosen explicitly.
- **A query:** one row-returning statement, which may itself read files or other warehouse tables.

Each mode then runs:

- **Replace:** `CREATE OR REPLACE TABLE t AS SELECT * FROM src`. The report counts the old rows as replaced.
- **Append:** `INSERT INTO t BY NAME SELECT * FROM src`. Source columns must all exist in the table; columns are matched by name, not position.
- **Incremental:** the table's `max(watermark)` is read first. Only source rows with a greater, non-NULL watermark are inserted. The report shows the watermark before and after.
- **Merge:** first, NULL and repeated keys in the source are refused. Then `UPDATE t SET … FROM src WHERE keys match`, and `INSERT … WHERE NOT EXISTS`. With "delete missing", rows whose key is absent from the source are deleted too, which makes a full sync.

If the target does not exist and "create if missing" is on, the table is created from the source.

The load history records the source without its SQL text, so lineage can follow it (ADR-0030):
- a file: `csv file <path>` (or `parquet`, `json`);
- a query: `query reading "schema"."table", file '<path>'`, with names quoted. The tables and files are read from the SQL by `hds_file_engine::sql_refs` when the load runs. A query that reads nothing is `query reading nothing`, and one the parser cannot read is just `query`.

## SCD2 in detail

One run:

1. Resolves the effective time: the given timestamp, or now.
2. Refuses a time earlier than the table's latest `valid_from`.
3. Finds keys whose tracked columns differ from their current version (`IS DISTINCT FROM`, so NULLs compare correctly), and keys that are new.
4. Closes changed current versions (`valid_to = as_of`, `is_current = false`), and missing ones when "close missing" is on.
5. Inserts a new current version for every changed or new key.

Running the same snapshot twice changes nothing.

## Not built

- Spark and Python exchange through Parquet staged in the warehouse (D10/D11). Those engines are not in the app yet.
- Delta Lake and Iceberg tables (deferred: the DuckDB extensions would need static linking).
- The background runtime as the single writer (Phase 6). Until then the app process is the writer.

## Tests

- `crates/warehouse` unit tests and `tests/scenario.rs`:
  - every load mode and its rollback;
  - SCD2 history;
  - external Hive-partitioned Parquet;
  - backup, restore and undo;
  - storage usage;
  - extension and identifier safety;
  - read-only opening.
- `crates/warehouse/tests/bench.rs`: ignored timings, recorded in [PERFORMANCE_REPORT.md](../../PERFORMANCE_REPORT.md).
- `crates/bridge/tests/warehouse.rs`: the bridge API end to end.
- `apps/desktop/test/warehouse_test.dart`: workspace widget tests.
- `integration_test/engine_e2e_test.dart`: a real-engine run through every dialog.
