# ADR-0041: Load to warehouse activity, and one open warehouse per run

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Scenario A (the Phase 5 exit) copies source tables to files, loads them into a warehouse, checks data-quality rules there and acts on what the load added. The warehouse already loads files (ADR-0024: replace, append, incremental with a watermark, merge on keys), but a pipeline could not ask for it. The background runtime opened a warehouse once per activity; two activities at the same time each got their own DuckDB instance of one file, and DuckDB's file lock does not stop that inside one process.

## Decision

1. **Activity:** `{ "type": "warehouse_load", "warehouse": "sales", "schema": "main", "table": "orders", "source": "/data/orders-*.csv", "format": "csv" | "jsonl" | "parquet", "mode": "replace" | "append" | "incremental" | "merge", "watermark": "updated_at", "keys": ["id"], "delete_missing": false }`. `schema` defaults to `main` and `mode` to `replace`. Validation asks for a warehouse, a table, a file, a known format and mode, a watermark for incremental loads and key columns for merges.
2. **Run:** the host calls the warehouse's own load (`hds_warehouse::LoadRequest`), so history, lineage and the load's checks are those of the Warehouse workspace. Output: `{rows_inserted, rows_updated, rows_deleted, created}`, usable by If activities.
3. **Writable warehouses:** `Warehouses::open_writable`. In the app it is the warehouse the app has open. The background runtime opens it writable; if the app has it open, the activity fails and says to close it there or run the pipeline from the app.
4. **One instance per warehouse in a run host:** `RunWarehouses` hands activities that run at the same time the same open warehouse, and lets it go when the last of them ends. A load cannot start while another activity holds the same warehouse read-only; it fails and says to make the load wait. Two separate instances would each keep their own copy, and the later checkpoint silently dropped the other load (found by the Scenario A test, recorded as HDS-096).
5. **Lineage:** a declared edge from the file to the activity, as for other file-reading activities.

## Consequences

- Scenario A runs end to end with SQLite and PostgreSQL sources (`crates/service/tests/scenario_a.rs`), through a published snapshot as a schedule runs it.
- A load from a database table straight into a warehouse still goes through a Copy to a file first.
