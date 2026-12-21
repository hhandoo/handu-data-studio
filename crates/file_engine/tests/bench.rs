//! Data Explorer timings (Phase 11 performance suite). Ignored by default:
//!
//! ```bash
//! HDS_BENCH_ROWS=1000000 cargo test --release -p hds-file-engine --test bench -- --ignored --nocapture
//! ```
//!
//! Writes a CSV and a Parquet file of `n` order rows, then times what the
//! Data Explorer does with each through the same `TabularDataset` API the app
//! uses: open, the first page, a page in the middle, a sorted page, a filtered
//! page, a search, column profiles and a SQL aggregate. One run each, wall
//! clock; results go to PERFORMANCE_REPORT.md.

use std::time::Instant;

use hds_file_engine::FileKind;
use hds_file_engine::tabular::{ColumnFilter, FilterOp, PageRequest, SortKey, TabularDataset};

fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    eprintln!(
        "bench | {label} | {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    out
}

fn page(limit: u32) -> PageRequest {
    PageRequest {
        offset: 0,
        limit,
        ..Default::default()
    }
}

#[test]
#[ignore = "benchmark; run with --ignored"]
fn explorer_timings() {
    let n: u64 = std::env::var("HDS_BENCH_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let dir = tempfile::tempdir().expect("tmp");
    let csv = dir.path().join("orders.csv");
    let parquet = dir.path().join("orders.parquet");
    let db = duckdb::Connection::open_in_memory().expect("duckdb");
    db.execute_batch(&format!(
        "CREATE TABLE o AS SELECT i AS id, 'customer ' || (i % 50000) AS customer, \
         ['Paris','Lyon','Oslo','Lima','Kyiv','Pune'][1 + (i % 6)] AS city, \
         round((i * 7919 % 100000) / 100.0, 2) AS amount, DATE '2026-01-01' + CAST(i % 365 AS INTEGER) AS day \
         FROM range({n}) t(i); \
         COPY o TO '{}' (HEADER); COPY o TO '{}' (FORMAT parquet);",
        csv.display(),
        parquet.display()
    ))
    .expect("write files");
    drop(db);
    eprintln!(
        "bench | rows | {n} | CSV {} MB, Parquet {} MB",
        std::fs::metadata(&csv)
            .map(|m| m.len() / 1_000_000)
            .unwrap_or(0),
        std::fs::metadata(&parquet)
            .map(|m| m.len() / 1_000_000)
            .unwrap_or(0)
    );

    for (label, path, kind) in [
        ("CSV", &csv, FileKind::Csv),
        ("Parquet", &parquet, FileKind::Parquet),
    ] {
        let ds = timed(&format!("{label} open"), || {
            TabularDataset::open(path, Some(kind)).expect("open")
        });
        assert_eq!(ds.info().row_count, n);
        let p = timed(&format!("{label} first page (200 rows)"), || {
            ds.page(&page(200)).expect("page")
        });
        assert_eq!(p.rows.rows.len(), 200);
        timed(&format!("{label} page at the middle"), || {
            ds.page(&PageRequest {
                offset: n / 2,
                ..page(200)
            })
            .expect("page")
        });
        timed(&format!("{label} sorted page (amount, descending)"), || {
            ds.page(&PageRequest {
                sort: vec![SortKey {
                    column: "amount".into(),
                    descending: true,
                }],
                ..page(200)
            })
            .expect("page")
        });
        let f = timed(&format!("{label} filtered page (city = Oslo)"), || {
            ds.page(&PageRequest {
                filters: vec![ColumnFilter {
                    column: "city".into(),
                    op: FilterOp::Equals,
                    value: "Oslo".into(),
                }],
                ..page(200)
            })
            .expect("page")
        });
        // Oslo is city 3: the rows with id % 6 == 2.
        assert_eq!(f.matching_rows, (n + 3) / 6);
        timed(&format!("{label} search (\"customer 4242\")"), || {
            ds.page(&PageRequest {
                search: Some("customer 4242".into()),
                ..page(200)
            })
            .expect("page")
        });
        timed(&format!("{label} column profiles"), || {
            ds.profile().expect("profile")
        });
        timed(&format!("{label} SQL aggregate (GROUP BY city)"), || {
            ds.query(
                "SELECT city, count(*), sum(amount) FROM dataset GROUP BY city",
                100,
            )
            .expect("query")
        });
    }
}
