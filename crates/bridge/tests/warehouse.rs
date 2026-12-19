//! Warehouses through the bridge: create, load, SCD2, external tables,
//! backup and restore, usage and retirement, with a real app state. (A
//! separate test binary, so the app state is this test's alone.)

use hds_bridge::api::{app, warehouse as wh};

fn load_req(mode: &str, sql: &str) -> wh::WarehouseLoadRequestDto {
    wh::WarehouseLoadRequestDto {
        schema: "main".into(),
        table: "orders".into(),
        source_kind: "query".into(),
        source_path: String::new(),
        source_format: "auto".into(),
        source_sql: sql.into(),
        mode: mode.into(),
        watermark: "day".into(),
        keys: vec!["id".into(), " ".into()],
        delete_missing: false,
        create_if_missing: true,
    }
}

#[test]
fn a_warehouse_is_built_loaded_backed_up_and_retired() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    assert!(wh::warehouse_list().expect("list").is_empty());
    assert!(wh::warehouse_create("../escape".into()).is_err());
    let info = wh::warehouse_create("sales".into()).expect("create");
    assert!(info.path.ends_with("sales"));
    assert!(wh::warehouse_create("sales".into()).is_err());

    // Load a CSV file, then merge from a query.
    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount,day\n1,10,2026-12-01\n2,20,2026-12-02\n").expect("csv");
    let mut req = load_req("incremental", "");
    req.source_kind = "file".into();
    req.source_path = csv.display().to_string();
    let r = wh::warehouse_load("sales".into(), req).expect("file load");
    assert!(r.created);
    assert_eq!(r.rows_inserted, 2);
    assert_eq!(r.watermark_after.as_deref(), Some("2026-12-02"));
    let r = wh::warehouse_load(
        "sales".into(),
        load_req(
            "merge",
            "SELECT 2 AS id, 25 AS amount, DATE '2026-12-03' AS day UNION ALL SELECT 3, 30, DATE '2026-12-03'",
        ),
    )
    .expect("merge");
    assert_eq!((r.rows_updated, r.rows_inserted), (1, 1));
    assert!(wh::warehouse_load("sales".into(), load_req("upsert", "SELECT 1")).is_err());

    let objects = wh::warehouse_objects("sales".into()).expect("objects");
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].kind, "table");
    let preview =
        wh::warehouse_preview("sales".into(), "main".into(), "orders".into(), 2).expect("preview");
    assert_eq!(preview.result.rows.len(), 2);
    assert!(preview.truncated);
    let q = wh::warehouse_query("sales".into(), "SELECT sum(amount) FROM orders".into(), 10)
        .expect("query");
    assert_eq!(q.result.rows[0][0].as_deref(), Some("65"));
    assert!(wh::warehouse_query("sales".into(), "INSTALL httpfs".into(), 1).is_err());

    // SCD2 over a query; history records every run.
    let s = wh::warehouse_scd2(
        "sales".into(),
        wh::WarehouseScd2RequestDto {
            schema: "main".into(),
            table: "dim".into(),
            source_kind: "query".into(),
            source_path: String::new(),
            source_format: String::new(),
            source_sql: "SELECT 1 AS id, 'Oslo' AS city".into(),
            keys: vec!["id".into()],
            tracked: vec![],
            close_missing: false,
            as_of: "2026-01-01".into(),
        },
    )
    .expect("scd2");
    assert!(s.created);
    assert_eq!(s.as_of, "2026-01-01 00:00:00");
    let history = wh::warehouse_history("sales".into(), 10).expect("history");
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].operation, "scd2");

    // External table over a Parquet file written by the warehouse itself.
    let pq = dir.path().join("events.parquet");
    wh::warehouse_query(
        "sales".into(),
        format!(
            "COPY (SELECT 1 AS id) TO '{}' (FORMAT parquet)",
            pq.display()
        ),
        1,
    )
    .expect("copy");
    let ext = wh::warehouse_register_external(
        "sales".into(),
        "main".into(),
        "events".into(),
        pq.display().to_string(),
        "auto".into(),
        false,
    )
    .expect("external");
    assert_eq!(ext.kind, "external");
    assert_eq!(ext.format.as_deref(), Some("parquet"));
    assert_eq!(
        wh::warehouse_drop_object("sales".into(), "main".into(), "events".into()).expect("drop"),
        "external"
    );
    assert!(pq.is_file(), "the files of an external table are kept");

    // Backup, change, restore.
    let b = wh::warehouse_backup("sales".into()).expect("backup");
    wh::warehouse_query("sales".into(), "DELETE FROM orders; SELECT 1".into(), 1).expect("delete");
    assert_eq!(
        wh::warehouse_count("sales".into(), "main".into(), "orders".into()).expect("count"),
        0
    );
    let safety = wh::warehouse_restore("sales".into(), b.id.clone()).expect("restore");
    assert!(safety.before_restore);
    assert_eq!(
        wh::warehouse_count("sales".into(), "main".into(), "orders".into()).expect("count"),
        3
    );
    assert_eq!(
        wh::warehouse_backups("sales".into())
            .expect("backups")
            .len(),
        2
    );
    let usage = wh::warehouse_usage("sales".into()).expect("usage");
    assert_eq!(usage.backup_count, 2);
    assert!(usage.database_bytes > 0);

    // Retire moves the folder aside; nothing is erased.
    let moved = wh::warehouse_retire("sales".into()).expect("retire");
    assert!(std::path::Path::new(&moved)
        .join("warehouse.duckdb")
        .is_file());
    assert!(wh::warehouse_list().expect("list").is_empty());
    assert!(wh::warehouse_objects("sales".into()).is_err());
}
