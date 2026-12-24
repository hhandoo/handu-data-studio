//! HDS-020: an export interrupted through the dataset's interrupt handle (the
//! app's "Cancel export") fails, leaves an existing destination as it was and
//! leaves no partial file behind.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hds_file_engine::export::ExportFormat;
use hds_file_engine::tabular::{PageRequest, TabularDataset};

#[test]
fn an_interrupted_export_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let csv = dir.path().join("orders.csv");
    {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&csv).expect("csv"));
        writeln!(f, "id,customer,amount,note").expect("header");
        for i in 0..300_000u32 {
            writeln!(
                f,
                "{i},customer {},{}.{:02},note number {i}",
                i % 977,
                i % 5000,
                i % 100
            )
            .expect("row");
        }
    }
    let ds = TabularDataset::open(&csv, None).expect("open");
    let dest = dir.path().join("out.csv");
    std::fs::write(&dest, "the user's earlier file").expect("existing");

    // Keep interrupting until the export returns, as the Cancel button would.
    let done = Arc::new(AtomicBool::new(false));
    let handle = ds.interrupt_handle();
    let stopper = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                handle.interrupt();
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let req = PageRequest {
        offset: 0,
        limit: 0,
        sort: Vec::new(),
        filters: Vec::new(),
        search: Some("note".into()),
    };
    let outcome = ds.export(&req, &[], &dest, ExportFormat::Csv, true);
    done.store(true, Ordering::SeqCst);
    stopper.join().expect("stopper");

    let err = outcome.expect_err("the export was interrupted");
    assert_eq!(err.to_string(), "the query was cancelled");
    assert_eq!(
        std::fs::read_to_string(&dest).expect("dest"),
        "the user's earlier file"
    );
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("hds-partial"))
        .collect();
    assert!(left.is_empty(), "partial files left: {left:?}");

    // The dataset still works after the interruption.
    let again = ds
        .export(
            &req,
            &[],
            &dir.path().join("fresh.csv"),
            ExportFormat::Csv,
            false,
        )
        .expect("export after the interruption");
    assert!(again.written && again.rows == 300_000, "{again:?}");
}
