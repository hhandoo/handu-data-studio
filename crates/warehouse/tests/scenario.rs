//! Scenario A (warehouse parts): build a small sales warehouse from files,
//! keep it up to date with incremental, merge and SCD2 loads, register
//! external Parquet data, back it up and restore it.

use hds_warehouse::{
    ExternalRequest, FileFormat, LoadInput, LoadMode, LoadRequest, LoadSource, ObjectKind,
    Scd2Request, WarehouseError, WarehouseStore,
};
use std::path::Path;

fn write(path: &Path, text: &str) -> String {
    std::fs::write(path, text).expect("write");
    path.display().to_string()
}

fn csv(path: String) -> LoadSource {
    LoadSource::File {
        path,
        format: FileFormat::Csv,
    }
}

fn query(sql: &str) -> LoadSource {
    LoadSource::Query { sql: sql.into() }
}

fn rows(w: &hds_warehouse::Warehouse, sql: &str) -> Vec<Vec<Option<String>>> {
    w.query(sql, 1000).expect(sql).result.rows
}

fn cell(w: &hds_warehouse::Warehouse, sql: &str) -> String {
    rows(w, sql)[0][0].clone().unwrap_or_default()
}

#[test]
fn loads_replace_append_incremental_and_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path().join("warehouses"));
    let w = store.create("sales").expect("create");
    w.create_schema("staging").expect("schema");
    assert!(matches!(
        w.create_schema("staging"),
        Err(WarehouseError::Exists(_))
    ));
    assert!(
        w.create_schema("_hds").is_err(),
        "internal schema is reserved"
    );
    assert_eq!(w.schemas().expect("schemas"), vec!["main", "staging"]);

    let day1 = write(
        &dir.path().join("orders1.csv"),
        "id,amount,updated\n1,10,2026-12-01\n2,20,2026-12-01\n",
    );
    let req = |source, mode| LoadRequest {
        schema: "main".into(),
        table: "orders".into(),
        source,
        mode,
        create_if_missing: true,
    };

    // A missing table is created from the source.
    let r = w
        .load(&req(
            csv(day1.clone()),
            LoadMode::Incremental {
                watermark: "updated".into(),
            },
        ))
        .expect("first load");
    assert!(r.created);
    assert_eq!(r.rows_inserted, 2);
    assert_eq!(r.watermark_after.as_deref(), Some("2026-12-01"));

    // Incremental: only rows newer than the watermark are added.
    let day2 = write(
        &dir.path().join("orders2.csv"),
        "id,amount,updated\n2,20,2026-12-01\n3,30,2026-12-02\n4,40,2026-12-03\n5,50,\n",
    );
    let r = w
        .load(&req(
            csv(day2),
            LoadMode::Incremental {
                watermark: "updated".into(),
            },
        ))
        .expect("incremental");
    assert!(!r.created);
    assert_eq!(r.rows_inserted, 2, "older and NULL watermarks are skipped");
    assert_eq!(r.watermark_before.as_deref(), Some("2026-12-01"));
    assert_eq!(r.watermark_after.as_deref(), Some("2026-12-03"));
    assert_eq!(w.count_rows("main", "orders").expect("count"), 4);

    // Merge: matching keys are updated, new keys inserted.
    let r = w
        .load(&req(
            query("SELECT * FROM (VALUES (1, 11, DATE '2026-12-04'), (9, 90, DATE '2026-12-04')) v(id, amount, updated)"),
            LoadMode::Merge {
                keys: vec!["id".into()],
                delete_missing: false,
            },
        ))
        .expect("merge");
    assert_eq!((r.rows_updated, r.rows_inserted, r.rows_deleted), (1, 1, 0));
    assert_eq!(cell(&w, "SELECT amount FROM orders WHERE id = 1"), "11");
    assert_eq!(w.count_rows("main", "orders").expect("count"), 5);

    // Duplicate or NULL keys refuse the whole load and change nothing.
    let err = w
        .load(&req(
            query("SELECT * FROM (VALUES (1, 1), (1, 2)) v(id, amount)"),
            LoadMode::Merge {
                keys: vec!["id".into()],
                delete_missing: false,
            },
        ))
        .expect_err("duplicate keys");
    assert!(err.to_string().contains("more than once"), "{err}");
    let err = w
        .load(&req(
            query("SELECT NULL::INT AS id, 1 AS amount"),
            LoadMode::Merge {
                keys: vec!["id".into()],
                delete_missing: false,
            },
        ))
        .expect_err("null key");
    assert!(err.to_string().contains("NULL"), "{err}");
    assert_eq!(cell(&w, "SELECT amount FROM orders WHERE id = 1"), "11");

    // A failure part-way (type error on insert) rolls back the update too.
    let err = w.load(&req(
        query(
            "SELECT * FROM (VALUES (1, 12, 'not a date'), (77, 1, 'nope')) v(id, amount, updated)",
        ),
        LoadMode::Merge {
            keys: vec!["id".into()],
            delete_missing: false,
        },
    ));
    assert!(err.is_err());
    assert_eq!(
        cell(&w, "SELECT amount FROM orders WHERE id = 1"),
        "11",
        "rolled back"
    );
    assert_eq!(w.count_rows("main", "orders").expect("count"), 5);

    // Merge with delete_missing is a full sync.
    let r = w
        .load(&req(
            query("SELECT * FROM (VALUES (1, 100, DATE '2026-12-05'), (2, 200, DATE '2026-12-05')) v(id, amount, updated)"),
            LoadMode::Merge {
                keys: vec!["id".into()],
                delete_missing: true,
            },
        ))
        .expect("sync");
    assert_eq!((r.rows_updated, r.rows_inserted, r.rows_deleted), (2, 0, 3));

    // Append and unknown columns.
    let r = w
        .load(&req(query("SELECT 3 AS id, 5 AS amount"), LoadMode::Append))
        .expect("append");
    assert_eq!(r.rows_inserted, 1);
    let err = w
        .load(&req(
            query("SELECT 3 AS id, 'x' AS colour"),
            LoadMode::Append,
        ))
        .expect_err("unknown column");
    assert!(err.to_string().contains("colour"), "{err}");

    // Replace swaps contents and columns.
    let r = w
        .load(&req(
            query("SELECT 1 AS id, 'gold' AS tier"),
            LoadMode::Replace,
        ))
        .expect("replace");
    assert_eq!((r.rows_inserted, r.rows_deleted), (1, 3));
    let cols: Vec<String> = w
        .columns("main", "orders")
        .expect("cols")
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(cols, vec!["id", "tier"]);

    // A missing table without create_if_missing is an error.
    let mut no_create = req(query("SELECT 1 AS id"), LoadMode::Append);
    no_create.table = "nope".into();
    no_create.create_if_missing = false;
    assert!(matches!(
        w.load(&no_create),
        Err(WarehouseError::NotFound(_))
    ));

    // Every successful run is in the history, newest first.
    let history = w.load_history(50).expect("history");
    let ops: Vec<&str> = history.iter().map(|h| h.operation.as_str()).collect();
    assert_eq!(
        ops,
        vec![
            "replace",
            "append",
            "merge",
            "merge",
            "incremental",
            "incremental"
        ]
    );
    assert_eq!(history[4].rows_inserted, 2);
    assert_eq!(history[0].target, "\"main\".\"orders\"");
}

#[test]
fn scd2_versions_changes_and_closes_missing_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path());
    let w = store.create("dims").expect("create");
    let run = |sql: &str, as_of: &str, close_missing: bool| {
        w.scd2(&Scd2Request {
            schema: "main".into(),
            table: "dim_customer".into(),
            source: query(sql),
            keys: vec!["id".into()],
            tracked: vec!["city".into()],
            close_missing,
            as_of: Some(as_of.into()),
        })
    };
    let r = run(
        "SELECT * FROM (VALUES (1, 'Ann', 'Oslo'), (2, 'Bo', 'Rome'), (3, 'Cy', 'Lima')) v(id, name, city)",
        "2026-01-01",
        false,
    )
    .expect("initial");
    assert!(r.created);
    assert_eq!(r.inserted, 3);

    // Ann moves (tracked), Bo renames (not tracked), Cy is missing, Di is new.
    let r = run(
        "SELECT * FROM (VALUES (1, 'Ann', 'Bergen'), (2, 'Bob', 'Rome'), (4, 'Di', 'Kyiv')) v(id, name, city)",
        "2026-02-01",
        true,
    )
    .expect("second");
    assert_eq!(
        (r.inserted, r.versioned, r.closed, r.unchanged),
        (1, 1, 1, 1)
    );
    assert_eq!(r.as_of, "2026-02-01 00:00:00");

    let history = rows(
        &w,
        "SELECT id, city, CAST(valid_from AS DATE), CAST(valid_to AS DATE), is_current FROM dim_customer ORDER BY id, valid_from",
    );
    let flat: Vec<Vec<String>> = history
        .into_iter()
        .map(|r| {
            r.into_iter()
                .map(|c| c.unwrap_or_else(|| "-".into()))
                .collect()
        })
        .collect();
    assert_eq!(
        flat,
        vec![
            vec!["1", "Oslo", "2026-01-01", "2026-02-01", "false"],
            vec!["1", "Bergen", "2026-02-01", "-", "true"],
            vec!["2", "Rome", "2026-01-01", "-", "true"],
            vec!["3", "Lima", "2026-01-01", "2026-02-01", "false"],
            vec!["4", "Kyiv", "2026-02-01", "-", "true"],
        ]
    );

    // Going back in time is refused; so is a source with a reserved column.
    let err = run(
        "SELECT 1 AS id, 'x' AS name, 'y' AS city",
        "2025-06-01",
        false,
    )
    .expect_err("backwards");
    assert!(err.to_string().contains("earlier"), "{err}");
    let err = run(
        "SELECT 1 AS id, 'x' AS city, true AS is_current",
        "2026-03-01",
        false,
    )
    .expect_err("reserved");
    assert!(err.to_string().contains("is_current"), "{err}");
    assert!(run("SELECT 1 AS id, 'x' AS city", "not a date", false).is_err());

    // Re-running the same snapshot changes nothing.
    let r = run(
        "SELECT * FROM (VALUES (1, 'Ann', 'Bergen'), (2, 'Bob', 'Rome'), (4, 'Di', 'Kyiv')) v(id, name, city)",
        "2026-03-01",
        true,
    )
    .expect("idempotent");
    assert_eq!(
        (r.inserted, r.versioned, r.closed, r.unchanged),
        (0, 0, 0, 3)
    );
}

#[test]
fn external_tables_views_and_drops() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path().join("wh"));
    let w = store.create("lake").expect("create");

    // Write two Parquet files in Hive layout with DuckDB itself.
    let lake = dir.path().join("events");
    for (year, n) in [(2025, 3), (2026, 2)] {
        let part = lake.join(format!("year={year}"));
        std::fs::create_dir_all(&part).expect("mkdir");
        let file = part.join("data.parquet");
        w.query(
            &format!(
                "COPY (SELECT range AS id FROM range({n})) TO '{}' (FORMAT parquet)",
                file.display().to_string().replace('\'', "''")
            ),
            1,
        )
        .expect("copy");
    }
    // Built with the platform's separator: no `C:\...\events/*/...` mix on Windows.
    let glob = lake.join("*").join("*.parquet").display().to_string();
    let ext = w
        .register_external(&ExternalRequest {
            schema: "main".into(),
            name: "events".into(),
            location: glob.clone(),
            format: FileFormat::Parquet,
            hive_partitioning: true,
        })
        .expect("register");
    assert_eq!(ext.kind, ObjectKind::External);
    assert_eq!(ext.location.as_deref(), Some(glob.as_str()));
    assert_eq!(w.count_rows("main", "events").expect("count"), 5);
    assert_eq!(
        cell(&w, "SELECT count(*) FROM events WHERE year = 2026"),
        "2"
    );

    // Missing files and URLs are refused at registration.
    let bad = |location: &str| {
        w.register_external(&ExternalRequest {
            schema: "main".into(),
            name: "bad".into(),
            location: location.into(),
            format: FileFormat::Parquet,
            hive_partitioning: false,
        })
    };
    assert!(matches!(
        bad("/no/such/file.parquet"),
        Err(WarehouseError::NotFound(_))
    ));
    assert!(bad("https://example.com/x.parquet").is_err());
    assert!(bad("s3://bucket/x.parquet").is_err());
    assert!(
        w.kind_of("main", "bad").expect("kind").is_none(),
        "failed registration leaves nothing"
    );

    // Managed table and view from queries.
    assert_eq!(
        w.create_table_as("main", "events_copy", "SELECT * FROM events")
            .expect("ctas"),
        5
    );
    w.create_view("main", "recent", "SELECT * FROM events WHERE year = 2026")
        .expect("view");
    assert!(
        w.create_table_as("main", "x", "DELETE FROM events_copy")
            .is_err()
    );
    assert!(
        w.create_table_as("main", "x", "SELECT 1; SELECT 2")
            .is_err()
    );
    let objects = w.objects().expect("objects");
    let kinds: Vec<(&str, ObjectKind)> =
        objects.iter().map(|o| (o.name.as_str(), o.kind)).collect();
    assert_eq!(
        kinds,
        vec![
            ("events", ObjectKind::External),
            ("events_copy", ObjectKind::Table),
            ("recent", ObjectKind::View),
        ]
    );
    let (preview, more) = w.preview("main", "events_copy", 2).expect("preview");
    assert_eq!(preview.rows.len(), 2);
    assert!(more);

    // Dropping an external table keeps its files.
    w.drop_object("main", "recent").expect("drop view");
    assert_eq!(
        w.drop_object("main", "events").expect("drop ext"),
        ObjectKind::External
    );
    assert!(lake.join("year=2025/data.parquet").is_file());
    assert!(matches!(
        w.drop_object("main", "events"),
        Err(WarehouseError::NotFound(_))
    ));

    // Schemas: only empty, non-main schemas can be dropped.
    w.create_schema("mart").expect("schema");
    w.create_table_as("mart", "t", "SELECT 1 AS x").expect("t");
    assert!(w.drop_schema("mart").is_err());
    w.drop_object("mart", "t").expect("drop t");
    w.drop_schema("mart").expect("drop schema");
    assert!(w.drop_schema("main").is_err());
}

#[test]
fn backup_restore_and_usage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path());
    let mut w = store.create("ops").expect("create");
    w.create_table_as(
        "main",
        "big",
        "SELECT range AS id, md5(range::VARCHAR) AS h FROM range(200000)",
    )
    .expect("big");
    w.create_table_as("main", "small", "SELECT 1 AS id")
        .expect("small");

    let b1 = w.backup().expect("backup");
    assert!(b1.size_bytes > 0);
    assert!(!b1.before_restore);
    assert_eq!(w.count_rows("main", "big").expect("still usable"), 200_000);

    // Change the data, then restore the backup.
    w.query(
        "DELETE FROM big WHERE id >= 100; DROP TABLE small; SELECT 1",
        1,
    )
    .expect("change");
    assert_eq!(w.count_rows("main", "big").expect("count"), 100);
    let safety = w.restore(&b1.id).expect("restore");
    assert!(safety.before_restore);
    assert_eq!(w.count_rows("main", "big").expect("restored"), 200_000);
    assert!(w.kind_of("main", "small").expect("kind").is_some());

    // The safety backup holds the pre-restore state and can itself be restored.
    let list = w.backups().expect("backups");
    assert_eq!(list.len(), 2);
    w.restore(&safety.id).expect("undo restore");
    assert_eq!(w.count_rows("main", "big").expect("undone"), 100);

    // Paths outside the backup folder are refused.
    for bad in ["../warehouse.duckdb", "/etc/passwd", "", "x.txt"] {
        assert!(w.restore(bad).is_err(), "{bad}");
        assert!(w.delete_backup(bad).is_err(), "{bad}");
    }
    w.delete_backup(&b1.id).expect("delete");
    assert_eq!(
        w.backups().expect("backups").len(),
        2,
        "one deleted, one safety added"
    );

    // Usage reports file, backup and per-table sizes.
    w.create_table_as("main", "small", "SELECT 1 AS id")
        .expect("small again");
    w.query(
        "INSERT INTO big SELECT range, 'x' FROM range(1000, 300000); CHECKPOINT; SELECT 1",
        1,
    )
    .expect("grow");
    let usage = w.usage().expect("usage");
    assert!(usage.database_bytes > 0);
    assert_eq!(usage.backup_count, 2);
    assert!(usage.backup_bytes > 0);
    assert!(usage.used_blocks > 0);
    assert_eq!(usage.tables[0].name, "big", "largest first");
    assert!(usage.tables[0].approx_bytes > usage.tables[1].approx_bytes);
}

#[test]
fn safety_rules() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path());
    let w = store.create("safe").expect("create");
    for stmt in [
        "INSTALL httpfs",
        "LOAD httpfs",
        "FORCE INSTALL x",
        "UPDATE EXTENSIONS",
    ] {
        assert!(w.query(stmt, 1).is_err(), "{stmt}");
    }
    assert!(
        w.query("SET autoinstall_known_extensions = true", 1)
            .is_err(),
        "configuration is locked"
    );
    // Identifiers are quoted, so odd names are data, not SQL.
    w.create_table_as("main", "a\"; DROP TABLE x; --", "SELECT 1 AS v")
        .expect("odd name");
    assert_eq!(
        w.objects().expect("objects")[0].name,
        "a\"; DROP TABLE x; --"
    );
    // The internal schema is hidden and protected.
    assert!(
        w.objects()
            .expect("objects")
            .iter()
            .all(|o| o.schema != "_hds")
    );
    assert!(w.drop_object("_hds", "loads").is_err());
    drop(w);

    // A read-only open refuses writes.
    let ro = store.open_read_only("safe").expect("ro");
    assert!(ro.read_only());
    assert_eq!(ro.objects().expect("objects").len(), 1);
    assert!(ro.create_schema("x").is_err());
    assert!(ro.query("CREATE TABLE t AS SELECT 1", 1).is_err());
}

#[test]
fn tables_and_queries_export_to_parquet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path().join("wh"));
    let w = store.create("nb").expect("create");
    w.create_table_as("main", "t", "SELECT range AS id FROM range(10)")
        .expect("table");
    let out = dir.path().join("t.parquet");
    let source = hds_warehouse::ExportSource::Table {
        schema: "main".into(),
        name: "t".into(),
        limit: Some(4),
    };
    assert_eq!(w.export_parquet(&source, &out).expect("export"), 4);
    let back = cell(
        &w,
        &format!("SELECT count(*) FROM read_parquet({})", quote(&out)),
    );
    assert_eq!(back, "4");

    let q = hds_warehouse::ExportSource::Query("SELECT sum(id) AS s FROM t".into());
    assert_eq!(w.export_parquet(&q, &out).expect("query"), 1);
    // Not a single row-returning query, or a missing table: refused.
    for bad in ["DROP TABLE t", "SELECT 1; SELECT 2"] {
        let src = hds_warehouse::ExportSource::Query(bad.into());
        assert!(w.export_parquet(&src, &out).is_err(), "{bad}");
    }
    let missing = hds_warehouse::ExportSource::Table {
        schema: "main".into(),
        name: "nope".into(),
        limit: None,
    };
    assert!(w.export_parquet(&missing, &out).is_err());
    assert_eq!(cell(&w, "SELECT count(*) FROM t"), "10");
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "''"))
}

/// What lineage reads from a warehouse: the history says what each load
/// read (files, and the tables a query names, never the query's text), and
/// a view's definition is kept.
#[test]
fn load_history_and_view_definitions_say_what_was_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = WarehouseStore::new(dir.path().join("warehouses"));
    let w = store.create("sales").expect("create");
    let file = write(&dir.path().join("o'rders.csv"), "id,amount\n1,10\n2,20\n");
    let load = |table: &str, source| {
        w.load(&LoadRequest {
            schema: "main".into(),
            table: table.into(),
            source,
            mode: LoadMode::Replace,
            create_if_missing: true,
        })
        .expect("load")
    };
    load("orders", csv(file.clone()));
    w.create_schema("Odd \"S\"").expect("schema");
    w.load(&LoadRequest {
        schema: "Odd \"S\"".into(),
        table: "big".into(),
        source: query(
            "WITH b AS (SELECT * FROM main.orders WHERE amount > 15) \
             SELECT b.* FROM b JOIN read_csv('/tmp/x, y.csv') x USING (id)",
        ),
        mode: LoadMode::Replace,
        create_if_missing: true,
    })
    .expect_err("the file does not exist");
    load(
        "totals",
        query("SELECT count(*) AS n, sum(amount) AS total FROM orders"),
    );
    load("one", query("SELECT 1 AS x"));

    let h = w.load_history(10).expect("history");
    assert_eq!(h.len(), 3, "a failed load is not recorded");
    let by_target = |name: &str| {
        h.iter()
            .find(|r| r.target_parts().is_some_and(|(_, t)| t == name))
            .expect(name)
    };
    let orders = by_target("orders");
    assert_eq!(
        orders.target_parts(),
        Some(("main".to_string(), "orders".to_string()))
    );
    assert_eq!(orders.inputs(), Some(vec![LoadInput::File(file)]));
    let totals = by_target("totals");
    assert_eq!(totals.source, "query reading \"orders\"");
    assert!(
        !totals.source.contains("sum("),
        "the query text is not kept"
    );
    assert_eq!(
        totals.inputs(),
        Some(vec![LoadInput::Relation(vec!["orders".into()])])
    );
    assert_eq!(by_target("one").inputs(), Some(Vec::new()));

    // Quotes and commas in names and paths survive the round trip.
    let w2 = store.create("other").expect("create");
    let odd = write(&dir.path().join("a, b.csv"), "id\n1\n");
    w2.load(&LoadRequest {
        schema: "main".into(),
        table: "t".into(),
        source: csv(odd.clone()),
        mode: LoadMode::Replace,
        create_if_missing: true,
    })
    .expect("load");
    w2.create_schema("Odd \"S\"").expect("schema");
    w2.load(&LoadRequest {
        schema: "Odd \"S\"".into(),
        table: "x, y".into(),
        source: query(&format!(
            "SELECT * FROM main.t JOIN read_csv('{}') f USING (id)",
            odd.replace('\'', "''")
        )),
        mode: LoadMode::Replace,
        create_if_missing: true,
    })
    .expect("load");
    let h2 = w2.load_history(10).expect("history");
    assert_eq!(
        h2[0].target_parts(),
        Some(("Odd \"S\"".to_string(), "x, y".to_string()))
    );
    assert_eq!(
        h2[0].inputs(),
        Some(vec![
            LoadInput::Relation(vec!["main".into(), "t".into()]),
            LoadInput::File(odd),
        ])
    );

    // A query the parser does not read is recorded as a query, with no
    // inputs claimed.
    // (A positional column reference.)
    load("firsts", query("SELECT #1 AS first_col FROM orders"));
    let h = w.load_history(1).expect("history");
    assert_eq!(h[0].source, "query");
    assert_eq!(h[0].inputs(), None);

    // A view keeps its definition; a table has none.
    w.create_view(
        "main",
        "big_orders",
        "SELECT id FROM main.orders WHERE amount > 15",
    )
    .expect("view");
    let sql = w
        .view_sql("main", "BIG_ORDERS")
        .expect("sql")
        .expect("a view");
    assert!(sql.contains("main.orders"), "{sql}");
    assert_eq!(w.view_sql("main", "orders").expect("sql"), None);
}
