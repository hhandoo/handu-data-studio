# Performance report

Measured timings only. Each section says how the numbers were produced, so they can be reproduced. Nothing here is an estimate.

## Spark in local mode (Phase 7, ADR-0053, unreleased, 2026-12-21)

### How it was run

- **Machine:** the same Linux x86_64 container: 4 vCPUs (Intel Xeon @ 2.30 GHz), 15 GB RAM.
- **Runtime:** the bundle made by `scripts/package/bundle_spark.sh`: Temurin JRE 17.0.21.1, Spark 4.2.1, the bundled CPython 3.12.16 with pandas 3.1.2 and pyarrow 26.0.1. `local[*]` (4 threads), no memory limit.
- **Command:**

  ```bash
  HDS_JAVA_HOME=<bundle>/jre HDS_SPARK_HOME=<bundle>/spark HDS_SPARK_SCRATCH=<private dir> \
  PYTHONPATH=crates/kernel/python <bundle>/python/bin/python3 scripts/bench/spark_local.py <rows>
  ```

- **What is timed:** each step through the `hds` SDK, wall clock, a single run, each run in a fresh process. The order rows are `id`, `customer_id` (10,000 values), `amount` and `city` (6 values).

### Results

| Step | 1,000,000 rows | 10,000,000 rows |
| --- | ---: | ---: |
| Start the session (`hds.spark()`, Java start included) | 7.60 s | 7.48 s |
| Write the rows as Parquet | 5.91 s | 6.43 s |
| Read them and aggregate by customer (top 10) | 2.85 s | 2.27 s |
| Spark SQL join with a 6-row table and aggregate by city | 1.73 s | 1.41 s |
| Write 10,000 aggregated rows as the one staged Parquet file `hds.write` loads | 1.27 s | 0.49 s |
| Stop the session | 0.35 s | 0.27 s |

At these sizes, the time is mostly Spark's fixed cost (start-up and planning), not data volume. The same aggregates in the DuckDB warehouse take milliseconds (below). A whole Spark activity that reads a 3-row warehouse table, writes a result back and stops took 13.0 s (`crates/service/tests/notebook.rs`).

Size: the JRE is 136 MB and Spark 511 MB installed (examples, data, SparkR, YARN and Kubernetes removed; pyspark precompiled), 479 MB together as `tar.xz -6`.

## Data Explorer (Phase 11, unreleased, 2026-12-21)

### How it was run

- **Machine:** the same Linux x86_64 container as the warehouse figures: 4 vCPUs (Intel Xeon @ 2.30 GHz), 15 GB RAM.
- **Build:** release build, bundled DuckDB 2.0.1.
- **Command:**

  ```bash
  HDS_BENCH_ROWS=<n> cargo test --release -p hds-file-engine --test bench -- --ignored --nocapture
  ```

- **What the test does:** `crates/file_engine/tests/bench.rs` writes `n` order rows (id, customer, city, amount, day) as CSV and as Parquet. Each file then goes through the `TabularDataset` API the Data Explorer uses:
  - open (type detection and row count);
  - 200-row pages: the first, one in the middle, one sorted by `amount` descending, one filtered to one city of six;
  - a search across all columns;
  - column profiles;
  - a `GROUP BY` query.
- **What is timed:** wall clock, a single run each.

### Results

| Step | CSV, 1 M rows (44 MB) | Parquet, 1 M rows (14 MB) | CSV, 10 M rows (456 MB) | Parquet, 10 M rows (141 MB) |
| --- | ---: | ---: | ---: | ---: |
| Open | 213 ms | 17 ms | 466 ms | 19 ms |
| First page | 64 ms | 9 ms | 94 ms | 11 ms |
| Page in the middle | 140 ms | 10 ms | 804 ms | 15 ms |
| Sorted page | 114 ms | 21 ms | 526 ms | 137 ms |
| Filtered page | 156 ms | 12 ms | 413 ms | 20 ms |
| Search all columns | 399 ms | 144 ms | 1,584 ms | 932 ms |
| Column profiles | 273 ms | 127 ms | 1,602 ms | 1,171 ms |
| `GROUP BY` query | 102 ms | 8 ms | 419 ms | 39 ms |

### Notes

- CSV is read again on each request, because the Explorer never loads a file into memory (ADR-0004). Parquet's column statistics and row groups make the same steps 5 to 50 times faster. For files read often, converting to Parquet (Export) or loading into a warehouse pays off.
- Search scans every column of every row, so it is the slowest step. It runs off the UI thread.
- The figures are for the engine only. The app adds a bridge call and the grid's layout.
- Windows and macOS have not been measured.

## Background runtime soak (Phase 11, unreleased, 2026-12-21)

- **Test:** `crates/runtime/tests/soak.rs`, `cargo test -p hds-runtime --test soak -- --nocapture` (debug build, part of the normal test run).
- **Workload:** a simulated week stepped one minute at a time: 9,901 steps and 862 runs from four triggers (every 15 minutes, every 6 hours, daily in Europe/London across the change to summer time, and hourly with a failing pipeline). The week includes a restart and a three-hour sleep.

| Measure | Value |
| --- | --- |
| Time for the simulated week | 8.0 s |
| `runtime.sqlite` after the week | 4.5 MiB, about 5.5 KB a run |
| Threads before and after | 2 and 2 |
| Resident memory before and after | 11.9 and 14.2 MiB |

Run history is never pruned, so `runtime.sqlite` grows by about 5.5 KB a run, which is about 190 MB a year for one trigger every 15 minutes (KNOWN_ISSUES.md). The clock is simulated: this does not measure seven real days of a running process.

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
