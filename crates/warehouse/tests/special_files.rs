//! F62 (warehouse loads): a pipeline load activity or an external table
//! takes its file path from project content. A FIFO, a link to a device or
//! a glob over such files must not make DuckDB read them; otherwise the
//! load blocks its worker for ever.
#![cfg(unix)]

use hds_warehouse::{
    ExternalRequest, FileFormat, LoadMode, LoadRequest, LoadSource, Scd2Request, WarehouseStore,
};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

fn mkfifo(path: &Path) {
    let ok = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo")
        .success();
    assert!(ok, "mkfifo failed");
}

/// Run `f` on a fresh warehouse in another thread and return its error
/// text, failing the test if it blocks.
fn refused<F>(what: &str, f: F) -> String
where
    F: FnOnce(&hds_warehouse::Warehouse) -> Result<(), String> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = WarehouseStore::new(dir.path().join("warehouses"));
        let w = store.create("w").expect("create");
        w.create_schema("staging").expect("schema");
        let _ = tx.send(f(&w));
    });
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => panic!("{what}: was accepted"),
        Ok(Err(e)) => e,
        Err(_) => panic!("{what}: blocked"),
    }
}

#[test]
fn pipes_and_devices_are_refused_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("orders.csv");
    mkfifo(&fifo);
    let mut paths = vec![("FIFO", fifo.display().to_string())];
    if Path::new("/dev/ptmx").exists() {
        let link = dir.path().join("device.csv");
        std::os::unix::fs::symlink("/dev/ptmx", &link).expect("symlink");
        paths.push(("link to /dev/ptmx", link.display().to_string()));
    }
    for (what, path) in paths {
        for format in [FileFormat::Csv, FileFormat::Json, FileFormat::Parquet] {
            let source = LoadSource::File {
                path: path.clone(),
                format,
            };
            let s = source.clone();
            let e = refused(&format!("load of {what} as {format:?}"), move |w| {
                w.load(&LoadRequest {
                    schema: "staging".into(),
                    table: "t".into(),
                    source: s,
                    mode: LoadMode::Replace,
                    create_if_missing: true,
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
            });
            assert!(e.contains("not a regular file"), "{what}: {e}");
            let s = source.clone();
            let e = refused(&format!("SCD2 of {what} as {format:?}"), move |w| {
                w.scd2(&Scd2Request {
                    schema: "staging".into(),
                    table: "d".into(),
                    source: s,
                    keys: vec!["id".into()],
                    tracked: vec![],
                    close_missing: false,
                    as_of: None,
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
            });
            assert!(e.contains("not a regular file"), "{what}: {e}");
            let location = path.clone();
            let e = refused(&format!("external {what} as {format:?}"), move |w| {
                w.register_external(&ExternalRequest {
                    schema: "staging".into(),
                    name: "x".into(),
                    location,
                    format,
                    hive_partitioning: false,
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
            });
            assert!(e.contains("not a regular file"), "{what}: {e}");
        }
    }
}

#[test]
fn regular_files_globs_and_links_to_files_still_load() {
    let dir = tempfile::tempdir().expect("tempdir");
    let parts = dir.path().join("parts");
    std::fs::create_dir(&parts).expect("dir");
    std::fs::write(parts.join("a.csv"), "id\n1\n").expect("write");
    std::fs::write(parts.join("b.csv"), "id\n2\n").expect("write");
    let link = dir.path().join("link.csv");
    std::os::unix::fs::symlink(parts.join("a.csv"), &link).expect("symlink");
    let store = WarehouseStore::new(dir.path().join("warehouses"));
    let w = store.create("w").expect("create");
    w.create_schema("staging").expect("schema");
    for (table, path, rows) in [
        ("one", parts.join("a.csv"), 1),
        ("linked", link.clone(), 1),
        ("globbed", parts.join("*.csv"), 2),
    ] {
        let report = w
            .load(&LoadRequest {
                schema: "staging".into(),
                table: table.into(),
                source: LoadSource::File {
                    path: path.display().to_string(),
                    format: FileFormat::Csv,
                },
                mode: LoadMode::Replace,
                create_if_missing: true,
            })
            .expect(table);
        assert_eq!(report.rows_inserted, rows, "{table}");
    }
    w.register_external(&ExternalRequest {
        schema: "staging".into(),
        name: "ext".into(),
        location: parts.join("*.csv").display().to_string(),
        format: FileFormat::Csv,
        hive_partitioning: false,
    })
    .expect("external glob");
}

/// DuckDB expands a glob to regular files only: a FIFO or a link to a device
/// among the matches is skipped, so a glob neither blocks nor reads them.
#[test]
fn globs_skip_pipes_and_devices_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let parts = dir.path().join("parts");
    std::fs::create_dir(&parts).expect("dir");
    std::fs::write(parts.join("a.csv"), "id\n1\n").expect("write");
    mkfifo(&parts.join("b.csv"));
    if Path::new("/dev/ptmx").exists() {
        std::os::unix::fs::symlink("/dev/ptmx", parts.join("c.csv")).expect("symlink");
    }
    std::os::unix::fs::symlink("/dev/zero", parts.join("d.csv")).expect("symlink");
    let pattern = parts.join("*.csv").display().to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = WarehouseStore::new(dir.path().join("warehouses"));
        let w = store.create("w").expect("create");
        w.create_schema("staging").expect("schema");
        let report = w.load(&LoadRequest {
            schema: "staging".into(),
            table: "t".into(),
            source: LoadSource::File {
                path: pattern,
                format: FileFormat::Csv,
            },
            mode: LoadMode::Replace,
            create_if_missing: true,
        });
        let _ = tx.send(report.map(|r| r.rows_inserted).map_err(|e| e.to_string()));
    });
    let rows = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("a glob over pipes and devices blocked");
    assert_eq!(rows, Ok(1), "only the regular file is read");
}
