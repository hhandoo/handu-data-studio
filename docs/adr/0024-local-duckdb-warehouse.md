# ADR-0024: Local warehouses: one DuckDB file per warehouse, transactional loads, and copy-based backups

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

Phase 7 asks for a local warehouse (D11 in the implementation plan):

- an explorer of schemas, tables and views;
- managed tables, plus external tables over Parquet files;
- incremental and merge loads, and an SCD2 helper;
- backup and restore, and storage usage.

D11 already chose DuckDB as the engine and named the runtime as the single writer. The background runtime (Phase 6) is not built yet.

Several constraints apply:

- Nothing may use the network, and DuckDB must never download or load an extension at runtime.
- Upgrades and failed operations must not lose user data.
- Destructive actions need confirmation.

Points to settle:

- where warehouses live;
- how loads stay atomic;
- how external tables are recorded;
- how backups are taken safely;
- what "remove a warehouse" means.

## Decision

1. **A warehouse is a folder under `<data_dir>/warehouses/<name>/`.**
   - It holds `warehouse.duckdb` and a `backups/` folder.
   - Names are plain folder names (1–64 letters, digits, `-`, `_`), so a name can never point outside the root.
   - Warehouses belong to the app's data, not to a project: they are too large for Git. A project refers to them by name.

2. **The `hds-warehouse` crate (`crates/warehouse`) owns all warehouse logic.**
   - Every connection gets `SAFE_SETTINGS` (extension autoinstall and autoload off, configuration locked).
   - Every script statement passes `check_statement_allowed`, so `INSTALL` and `LOAD` are refused.
   - Every identifier and literal is quoted with `hds_file_engine::sql_text`.
   - Key, watermark and tracked column names are checked against the source and target schemas before any SQL runs.

3. **Bookkeeping lives in a hidden `_hds` schema inside the database.**
   - `_hds.meta` holds a format version. A newer format is refused with a clear message instead of being rewritten.
   - `_hds.external` records external tables.
   - `_hds.loads` holds the load history.
   - The explorer hides `_hds` and refuses to create or drop objects in it.

4. **Every load and SCD2 run is a single transaction.**
   - The source (a local file or one row-returning query) is exposed as a temporary view.
   - Each mode then runs set-based SQL:
     - **Replace:** `CREATE OR REPLACE TABLE … AS`.
     - **Append:** `INSERT … BY NAME`.
     - **Incremental:** inserts only rows above the table's maximum watermark; rows whose watermark is NULL are skipped.
     - **Merge:** an `UPDATE … FROM` for matching keys, then an insert of the rest, with an optional delete of keys missing from the source.
     - **SCD2:** closes the changed and, optionally, the missing current versions, then opens new versions.
   - Merge and SCD2 first refuse NULL keys and keys that repeat in the source.
   - SCD2 refuses an `as_of` earlier than the latest version.
   - Any failure, including a cancel, rolls the whole run back.
   - Each successful run is recorded in `_hds.loads` in the same transaction.

5. **External tables are views over `read_parquet`, `read_csv_auto` or `read_json_auto`.**
   - A location may be a file, a glob, or a Hive-partitioned folder.
   - Registration reads the schema once, inside the transaction, so a missing or unreadable file fails immediately.
   - Addresses with a scheme (`https://`, `s3://`) are refused: the warehouse reads only local files. httpfs is not compiled in anyway.
   - Dropping an external table removes only the view and its record. The files are never touched.

6. **A backup is a full copy of the database file, taken with the connection closed.**
   - DuckDB checkpoints its write-ahead log when the connection closes, so the copy is a complete database that opens on its own.
   - Restore first takes a safety backup tagged `-before-restore`. It then copies the chosen backup over the database file through a temporary file and a rename, and reopens.
   - A stray WAL is moved beside the safety backup, never replayed into the restored file.
   - Backup ids are file names inside `backups/`; anything else is refused.
   - Deleting a backup needs confirmation in the UI.

7. **Removing a warehouse moves its folder to `warehouses/.deleted/<name>-<timestamp>`.** Nothing is erased, and the UI confirms first.

8. **Until the background runtime exists, the app process is the single writer.**
   - The bridge keeps each warehouse open once, behind a mutex, with an interrupter outside the lock so a long load or query can be cancelled.
   - `open_read_only` exists for readers. Phase 6 moves the writer role to the runtime, which will use the same crate.

9. **Storage usage is measured, never estimated from row counts.**
   - It reports file, WAL and backup sizes, and DuckDB's block counts.
   - Per-table bytes count the distinct storage blocks each table uses (`pragma_storage_info`). They are labelled approximate, because blocks can be shared.

## Consequences

- Warehouses need no server and no network, and work the same on Windows, macOS and Linux. They have been tested here on Linux only.
- A load never leaves a table half-written.
- Backups double the disk use of a warehouse while they are kept, and the Storage tab shows how much.
- Backup and restore close the connection briefly, so they wait for any running query. The bridge's mutex already serialises them.
- Spark and Python exchange through Parquet (D10, D11) is not built. Those engines do not exist in the app yet.
- Delta Lake and Iceberg stay deferred. Their DuckDB extensions would have to be statically linked, because runtime loading is locked.
- Merge uses separate UPDATE and INSERT statements rather than `MERGE INTO`. They run in the same transaction, so the outcome is the same. Separate statements give the updated, inserted and deleted counts the load report shows; `MERGE INTO` returns one combined count.

## Alternatives considered

- **One shared DuckDB file for all warehouses, with schemas per warehouse.** Rejected: backups, removal and size reporting per warehouse would all get harder, and one corrupt file would affect everything.
- **Backups with `EXPORT DATABASE` or `ATTACH` + `COPY FROM DATABASE`.** Rejected for now. A file copy after a clean close is exact, fast and restores in one rename. `COPY FROM DATABASE` would allow online backups later.
- **Deleting warehouse folders.** Rejected: user data is never erased without a separate, explicit step outside the app.
