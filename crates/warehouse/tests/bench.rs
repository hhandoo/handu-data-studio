//! Warehouse timings for PERFORMANCE_REPORT.md. Ignored by default; run with
//! `cargo test --release -p hds-warehouse --test bench -- --ignored --nocapture`.
//! Sizes can be changed with `HDS_BENCH_ROWS` (default 1,000,000).

use hds_warehouse::{FileFormat, LoadMode, LoadRequest, LoadSource, Scd2Request, WarehouseStore};
use std::time::Instant;

fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    println!("BENCH {label}: {} ms", t.elapsed().as_millis());
    out
}

#[test]
#[ignore = "benchmark; run explicitly"]
fn warehouse_load_merge_scd2_backup() {
    let rows: u64 = std::env::var("HDS_BENCH_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path().join("wh"));
    let mut w = store.create("bench").expect("create");

    // Source data as Parquet, written by DuckDB.
    let pq = dir.path().join("orders.parquet");
    w.query(
        &format!(
            "COPY (SELECT range AS id, range % 1000 AS customer_id, (range * 7) % 10000 / 100.0 AS amount, \
             DATE '2026-01-01' + CAST(range % 365 AS INTEGER) AS day FROM range({rows})) TO '{}' (FORMAT parquet)",
            pq.display()
        ),
        1,
    )
    .expect("write parquet");
    println!("BENCH rows: {rows}");
    let req = |mode, source| LoadRequest {
        schema: "main".into(),
        table: "orders".into(),
        source,
        mode,
        create_if_missing: true,
    };
    let file = LoadSource::File {
        path: pq.display().to_string(),
        format: FileFormat::Parquet,
    };
    let r = timed("load parquet (create)", || {
        w.load(&req(LoadMode::Append, file.clone())).expect("load")
    });
    assert_eq!(r.rows_inserted as u64, rows);

    let tenth = rows / 10;
    let r = timed("merge 10% (half updates, half inserts)", || {
        w.load(&req(
            LoadMode::Merge {
                keys: vec!["id".into()],
                delete_missing: false,
            },
            LoadSource::Query {
                sql: format!(
                    "SELECT range + {} AS id, 1 AS customer_id, 1.0 AS amount, DATE '2027-01-01' AS day FROM range({tenth})",
                    rows - tenth / 2
                ),
            },
        ))
        .expect("merge")
    });
    assert_eq!(r.rows_updated as u64, tenth / 2);

    let r = timed("incremental (watermark day, 1 new day)", || {
        w.load(&req(
            LoadMode::Incremental {
                watermark: "day".into(),
            },
            LoadSource::Query {
                sql: format!(
                    "SELECT range + {} AS id, 2 AS customer_id, 2.0 AS amount, DATE '2027-01-02' AS day FROM range({tenth})",
                    rows * 2
                ),
            },
        ))
        .expect("incremental")
    });
    assert_eq!(r.rows_inserted as u64, tenth);

    let scd = |as_of: &str, modulo: u32| Scd2Request {
        schema: "main".into(),
        table: "dim".into(),
        source: LoadSource::Query {
            sql: format!(
                "SELECT range AS id, 'city' || (range % {modulo}) AS city FROM range({tenth})"
            ),
        },
        keys: vec!["id".into()],
        tracked: vec![],
        close_missing: true,
        as_of: Some(as_of.into()),
    };
    timed("scd2 initial", || {
        w.scd2(&scd("2026-01-01", 10)).expect("scd2 initial")
    });
    let r = timed("scd2 second snapshot", || {
        w.scd2(&scd("2026-02-01", 7)).expect("scd2 second")
    });
    println!("BENCH scd2 versioned: {}", r.versioned);

    let q = timed("aggregate query", || {
        w.query(
            "SELECT customer_id, sum(amount) FROM orders GROUP BY 1 ORDER BY 2 DESC",
            10,
        )
        .expect("query")
    });
    assert_eq!(q.result.rows.len(), 10);

    let b = timed("backup", || w.backup().expect("backup"));
    println!("BENCH backup size: {} bytes", b.size_bytes);
    timed("restore", || w.restore(&b.id).expect("restore"));
    let u = w.usage().expect("usage");
    println!("BENCH database size: {} bytes", u.database_bytes);
}
