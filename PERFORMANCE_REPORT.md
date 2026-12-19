# Performance report

Measured timings only. Each section says how the numbers were produced, so they can be reproduced. Nothing here is an estimate.

## Warehouse (Phase 7, unreleased, 2026-12-19)

### How it was run

- **Machine:** Linux x86_64 container, 4 vCPUs (Intel Xeon @ 2.30 GHz), 15 GB RAM.
- **Build:** Rust 1.97 release build, bundled DuckDB 2.0.1.
- **Command:**

  ```bash
  HDS_BENCH_ROWS=<n> cargo test --release -p hds-warehouse --test bench -- --ignored --nocapture
  ```

- **What the test does:** `crates/warehouse/tests/bench.rs` runs these steps in order, through the same `Warehouse` API the app uses:
  1. Writes a Parquet file of `n` order rows with DuckDB.
  2. Loads it into a new table (append, creating the table).
  3. Merges `n/10` rows by `id`: half update existing keys, half are new.
  4. Runs an incremental load of `n/10` rows on a newer `day` watermark.
  5. Runs an SCD2 initial load of `n/10` keys, then a second snapshot in which about 90 % of the keys change city.
  6. Runs a grouped aggregate query.
  7. Takes a backup and restores it.
- **What is timed:** each step on its own, wall clock, a single run. Every load includes its transaction, column checks and the history record.

### Results

| Step | 1,000,000 rows | 10,000,000 rows |
| --- | ---: | ---: |
| Load Parquet into a new table | 42 ms | 261 ms |
| Merge 10 % (half updates, half inserts) | 41 ms | 398 ms |
| Incremental load, 10 % new rows | 23 ms | 124 ms |
| SCD2 initial (10 % of n keys) | 41 ms | 207 ms |
| SCD2 second snapshot (≈90 % of keys versioned) | 109 ms | 558 ms |
| Aggregate query (`GROUP BY customer_id`, top 10) | 4 ms | 22 ms |
| Backup (close, copy file, reopen) | 62 ms | 55 ms |
| Restore (safety backup, copy, rename, reopen) | 55 ms | 124 ms |
| Database file size after the run | 8.4 MB | 67.1 MB |

### Notes

- Each figure is a single run on a shared container, so expect some variance between runs. The 10 M backup took slightly less time than the 1 M one, which is within that variance.
- Backup and restore time grows with the file size, because both copy the whole file.
- These numbers cover the engine only. The UI adds a bridge call and a refresh of the object list.
- Windows and macOS have not been measured.
