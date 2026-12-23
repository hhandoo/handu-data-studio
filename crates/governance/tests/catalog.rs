//! The catalogue against real sources: a project with files, a DuckDB
//! warehouse and a SQLite connection.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use hds_connectors::{ConnectionConfig, Driver, Password};
use hds_core::network::{NetworkPolicy, NetworkSettings};
use hds_governance::GovernanceError;
use hds_governance::catalog::{
    Annotation, AssetKind, CatalogFiles, Classification, ColumnAnnotation, ColumnChange, Filter,
    Harvest, Inventory, Retention, Sensitivity, SourceScan, Term, facets, harvest, keys, search,
    suggest,
};
use hds_project::Project;
use hds_warehouse::WarehouseStore;
use serde_json::json;

fn at(minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 9, minute, 0)
        .single()
        .expect("time")
}

/// A project with a dataset, a pipeline, a recipe, a notebook and a model.
fn sample_project(dir: &Path) -> Project {
    let p = Project::create(&dir.join("Sales"), "Sales").expect("project");
    let root = p.root().to_path_buf();
    let data = root.join("assets").join("orders.csv");
    std::fs::write(&data, "id,email\n1,a@example.com\n").expect("csv");
    p.add_dataset("orders", &data.display().to_string(), "csv")
        .expect("dataset");

    let mut pipe = hds_runtime::Pipeline::new("p1a2b3", "Nightly load");
    pipe.description = "loads orders".into();
    hds_runtime::files::save_pipeline(&root.join("pipelines"), &pipe).expect("pipeline");

    let source: hds_prep::Source = serde_json::from_value(json!({
        "id": "s1", "name": "orders", "path": data.display().to_string(), "format": "csv"
    }))
    .expect("source");
    let recipe = hds_prep::Recipe::new("r1", "Clean orders", source);
    hds_prep::save_recipe(&root.join("recipes"), &recipe).expect("recipe");

    std::fs::create_dir_all(root.join("notebooks")).expect("dir");
    std::fs::write(
        root.join("notebooks").join("Explore.ipynb"),
        r#"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    )
    .expect("notebook");

    let mut model =
        hds_modeler::DataModel::new("m1", "Sales model", hds_modeler::Dialect::Postgres);
    let mut customer: hds_modeler::Entity = serde_json::from_value(json!({
        "id": "e1", "name": "customer", "schema": "crm", "description": "people who buy"
    }))
    .expect("entity");
    let mut email = hds_modeler::Column::new("c1", "email", "varchar(200)");
    email.description = "login address".into();
    customer.columns = vec![hds_modeler::Column::new("c0", "id", "integer"), email];
    model.entities.push(customer);
    hds_modeler::save_model(&root.join("models"), &model).expect("model");
    p
}

fn scan_local(
    project: &Project,
    wh_store: &WarehouseStore,
    now: DateTime<Utc>,
) -> hds_governance::catalog::ScanReport {
    let mut h = harvest::project(project.root(), &project.datasets().expect("datasets"));
    for info in wh_store.list().expect("warehouses") {
        let wh = wh_store.open(&info.name).expect("open");
        h.extend(harvest::warehouse(&info.name, &wh));
    }
    Inventory::new(project.database())
        .apply_scan(&h.sources, &h.assets, now)
        .expect("scan")
}

#[test]
fn a_scan_lists_every_source_and_follows_their_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = sample_project(dir.path());
    let whs = WarehouseStore::new(dir.path().join("warehouses"));
    let wh = whs.create("sales").expect("warehouse");
    wh.create_table_as(
        "main",
        "orders",
        "SELECT 1::INTEGER AS id, 'x'::VARCHAR AS email, 2.5::DOUBLE AS amount",
    )
    .expect("table");
    wh.create_view(
        "main",
        "big_orders",
        "SELECT * FROM main.orders WHERE amount > 2",
    )
    .expect("view");
    drop(wh);

    let r = scan_local(&project, &whs, at(0));
    assert_eq!(r.added.len(), 7, "{:?}", r.added);
    assert!(r.drifted.is_empty() && r.missing.is_empty() && r.errors.is_empty());
    let inv = Inventory::new(project.database());
    let kinds: BTreeMap<String, AssetKind> = inv
        .entries()
        .expect("entries")
        .into_iter()
        .map(|e| (e.asset.key, e.asset.kind))
        .collect();
    let expected = [
        (keys::file("assets/orders.csv"), AssetKind::File),
        (keys::pipeline("p1a2b3"), AssetKind::Pipeline),
        (keys::recipe("r1"), AssetKind::Recipe),
        (
            keys::notebook("notebooks/Explore.ipynb"),
            AssetKind::Notebook,
        ),
        (
            keys::model_table("m1", "crm.customer"),
            AssetKind::ModelTable,
        ),
        (
            keys::warehouse("sales", "main", "orders"),
            AssetKind::WarehouseTable,
        ),
        (
            keys::warehouse("sales", "main", "big_orders"),
            AssetKind::WarehouseView,
        ),
    ];
    for (k, kind) in &expected {
        assert_eq!(kinds.get(k), Some(kind), "{k}");
    }
    let orders = keys::warehouse("sales", "main", "orders");
    let e = inv.entry(&orders).expect("entry").expect("orders");
    assert_eq!(e.asset.location, "warehouse sales · main");
    let cols: Vec<(&str, &str)> = e
        .asset
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(
        cols,
        vec![
            ("id", "INTEGER"),
            ("email", "VARCHAR"),
            ("amount", "DOUBLE")
        ]
    );
    // A model table carries the model's descriptions as the source's own.
    let customer = inv
        .entry(&keys::model_table("m1", "crm.customer"))
        .expect("entry")
        .expect("customer");
    assert_eq!(customer.asset.description, "people who buy");
    assert_eq!(customer.asset.columns[1].description, "login address");

    // The same scan again changes nothing.
    let r = scan_local(&project, &whs, at(1));
    assert!(r.added.is_empty() && r.drifted.is_empty() && r.missing.is_empty());

    // The table's columns change: drift is recorded once, until reviewed.
    let wh = whs.open("sales").expect("open");
    wh.query(
        "CREATE OR REPLACE TABLE main.orders AS SELECT 1::INTEGER AS id, 2::BIGINT AS amount, 'DE' AS country; SELECT 1",
        1,
    )
    .expect("change");
    wh.drop_object("main", "big_orders").expect("drop view");
    drop(wh);
    let r = scan_local(&project, &whs, at(2));
    assert_eq!(r.drifted, vec![orders.clone()]);
    assert_eq!(
        r.missing,
        vec![keys::warehouse("sales", "main", "big_orders")]
    );
    let drift = inv.drift(&orders, 10).expect("drift");
    assert_eq!(drift.len(), 1);
    assert_eq!(
        drift[0].changes,
        vec![
            ColumnChange::Removed {
                column: "email".into(),
                data_type: "VARCHAR".into()
            },
            ColumnChange::TypeChanged {
                column: "amount".into(),
                from: "DOUBLE".into(),
                to: "BIGINT".into()
            },
            ColumnChange::Added {
                column: "country".into(),
                data_type: "VARCHAR".into()
            },
        ]
    );
    assert_eq!(inv.entry(&orders).expect("e").expect("o").open_drift, 1);
    assert_eq!(inv.review_drift(&orders, at(3)).expect("review"), 1);
    assert_eq!(inv.entry(&orders).expect("e").expect("o").open_drift, 0);
    assert_eq!(
        inv.drift(&orders, 10).expect("drift")[0]
            .reviewed_at
            .as_deref(),
        Some("2026-12-20T09:03:00.000Z")
    );

    // A source that cannot be read leaves its assets alone.
    let failed = [SourceScan {
        source: keys::warehouse_source("sales"),
        complete: false,
        truncated: false,
        error: Some("locked".into()),
    }];
    let r = inv.apply_scan(&failed, &[], at(4)).expect("scan");
    assert!(r.missing.is_empty());
    assert_eq!(r.errors, vec!["warehouse:sales: locked".to_string()]);
    let scans = inv.scans().expect("scans");
    let s = scans
        .iter()
        .find(|s| s.source == "warehouse:sales")
        .expect("scan record");
    assert_eq!(s.error.as_deref(), Some("locked"));

    // A removed warehouse: its source is covered by name, so its assets
    // are marked missing.
    whs.retire("sales").expect("retire");
    let mut h = harvest::project(project.root(), &project.datasets().expect("datasets"));
    for s in inv.sources_with_prefix("warehouse:").expect("sources") {
        h.sources.push(SourceScan {
            source: s,
            complete: true,
            truncated: false,
            error: None,
        });
    }
    let r = inv.apply_scan(&h.sources, &h.assets, at(5)).expect("scan");
    assert_eq!(r.missing, vec![orders.clone()]);

    // A view that comes back is "returned"; forgetting needs it missing.
    let view = keys::warehouse("sales", "main", "big_orders");
    assert!(inv.forget(&keys::pipeline("p1a2b3")).is_err());
    inv.forget(&view).expect("forget");
    assert!(inv.entry(&view).expect("entry").is_none());

    // Files: a removed notebook is missing; it is back once restored.
    let nb = project.root().join("notebooks").join("Explore.ipynb");
    let text = std::fs::read(&nb).expect("read");
    std::fs::remove_file(&nb).expect("remove");
    let h = harvest::project(project.root(), &project.datasets().expect("datasets"));
    let r = inv.apply_scan(&h.sources, &h.assets, at(6)).expect("scan");
    assert_eq!(r.missing, vec![keys::notebook("notebooks/Explore.ipynb")]);
    std::fs::write(&nb, text).expect("restore");
    let h = harvest::project(project.root(), &project.datasets().expect("datasets"));
    let r = inv.apply_scan(&h.sources, &h.assets, at(7)).expect("scan");
    assert_eq!(r.returned, vec![keys::notebook("notebooks/Explore.ipynb")]);

    // A scan must say which sources it covers.
    let stray = Harvest::default();
    let mut assets = h.assets.clone();
    assets[0].source = "warehouse:other".into();
    assert!(inv.apply_scan(&stray.sources, &assets, at(8)).is_err());
}

#[test]
fn a_connection_scan_reads_tables_and_views_up_to_its_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&db).expect("sqlite");
        c.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL, phone TEXT);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER, total REAL);
             CREATE VIEW big AS SELECT * FROM orders WHERE total > 100;",
        )
        .expect("schema");
    }
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let policy = NetworkPolicy::new(NetworkSettings::default());
    let mut conn = hds_connectors::connect(&cfg, &Password::none(), &policy).expect("connect");

    let h = harvest::connection("Shop", conn.as_mut(), "main", 100);
    assert_eq!(h.sources.len(), 1);
    assert!(h.sources[0].complete && !h.sources[0].truncated);
    assert_eq!(h.sources[0].source, "connection:Shop/main");
    let mut names: Vec<(String, AssetKind)> =
        h.assets.iter().map(|a| (a.key.clone(), a.kind)).collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            (
                keys::connection("Shop", "main", "", "big"),
                AssetKind::DbView
            ),
            (
                keys::connection("Shop", "main", "", "customers"),
                AssetKind::DbTable
            ),
            (
                keys::connection("Shop", "main", "", "orders"),
                AssetKind::DbTable
            ),
        ]
    );
    let customers = h
        .assets
        .iter()
        .find(|a| a.name == "customers")
        .expect("customers");
    assert_eq!(customers.location, "Shop · main");
    let email = &customers.columns[1];
    assert_eq!(
        (email.name.as_str(), email.nullable),
        ("email", Some(false))
    );

    let inv = Inventory::new(project.database());
    inv.apply_scan(&h.sources, &h.assets, at(0)).expect("scan");

    // A limit of 2: truncated, so the third is not marked missing.
    let h = harvest::connection("Shop", conn.as_mut(), "main", 2);
    assert!(h.sources[0].truncated);
    assert_eq!(h.assets.len(), 2);
    let r = inv.apply_scan(&h.sources, &h.assets, at(1)).expect("scan");
    assert!(r.missing.is_empty(), "{:?}", r.missing);
    assert!(inv.scans().expect("scans")[0].truncated);

    // Another database of the same connection is another source.
    assert_ne!(
        keys::connection_source("Shop", "main"),
        keys::connection_source("Shop", "other")
    );
    // Names with slashes stay unambiguous.
    assert_eq!(
        keys::connection("a/b", "d", "s", "t%1"),
        "connection:a%2Fb/d/s/t%251"
    );
}

/// A connector that cannot describe one table (permissions, a broken view)
/// but reads everything else through a real connection.
struct CannotDescribe {
    inner: Box<dyn hds_connectors::Connector>,
    table: &'static str,
}

impl hds_connectors::Connector for CannotDescribe {
    fn driver(&self) -> Driver {
        self.inner.driver()
    }
    fn server_info(&mut self) -> hds_connectors::ConnectorResult<hds_connectors::ServerInfo> {
        self.inner.server_info()
    }
    fn ping(&mut self) -> hds_connectors::ConnectorResult<()> {
        self.inner.ping()
    }
    fn list_databases(&mut self) -> hds_connectors::ConnectorResult<Vec<String>> {
        self.inner.list_databases()
    }
    fn list_schemas(&mut self, database: &str) -> hds_connectors::ConnectorResult<Vec<String>> {
        self.inner.list_schemas(database)
    }
    fn list_objects(
        &mut self,
        database: &str,
        schema: Option<&str>,
    ) -> hds_connectors::ConnectorResult<Vec<hds_connectors::DbObject>> {
        self.inner.list_objects(database, schema)
    }
    fn describe(
        &mut self,
        object: &hds_connectors::ObjectPath,
    ) -> hds_connectors::ConnectorResult<hds_connectors::TableDetails> {
        if object.name == self.table {
            return Err(hds_connectors::ConnectorError::Query(format!(
                "permission denied for table {}",
                object.name
            )));
        }
        self.inner.describe(object)
    }
    fn preview(
        &mut self,
        object: &hds_connectors::ObjectPath,
        limit: usize,
    ) -> hds_connectors::ConnectorResult<hds_connectors::RowSet> {
        self.inner.preview(object, limit)
    }
    fn execute_script(
        &mut self,
        database: Option<&str>,
        sql: &str,
        max_rows: usize,
    ) -> hds_connectors::ConnectorResult<hds_connectors::QueryOutcome> {
        self.inner.execute_script(database, sql, max_rows)
    }
    fn stream_query(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn hds_connectors::RowSink,
    ) -> hds_connectors::ConnectorResult<u64> {
        self.inner.stream_query(database, sql, sink)
    }
    fn stream_query_read_only(
        &mut self,
        database: Option<&str>,
        sql: &str,
        sink: &mut dyn hds_connectors::RowSink,
    ) -> hds_connectors::ConnectorResult<u64> {
        self.inner.stream_query_read_only(database, sql, sink)
    }
    fn cancel_handle(&self) -> Arc<dyn hds_connectors::CancelHandle> {
        self.inner.cancel_handle()
    }
}

/// HDS-051: a table whose columns cannot be read is left out of the scan
/// and its source is recorded as read partly, so nothing is marked missing
/// or changed because of it, and the next good read reports no drift.
#[test]
fn a_table_that_cannot_be_described_is_neither_missing_nor_drifted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&db).expect("sqlite");
        c.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER, total REAL);",
        )
        .expect("schema");
    }
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let policy = NetworkPolicy::new(NetworkSettings::default());
    let conn = hds_connectors::connect(&cfg, &Password::none(), &policy).expect("connect");
    let mut conn = CannotDescribe {
        inner: conn,
        table: "",
    };
    let inv = Inventory::new(project.database());
    let orders = keys::connection("Shop", "main", "", "orders");

    let h = harvest::connection("Shop", &mut conn, "main", 100);
    assert!(h.sources[0].complete, "{:?}", h.sources[0].error);
    inv.apply_scan(&h.sources, &h.assets, at(0)).expect("scan");
    let before = inv.entry(&orders).expect("entry").expect("orders");
    assert_eq!(before.asset.columns.len(), 3);

    // `orders` is listed but cannot be described.
    conn.table = "orders";
    let h = harvest::connection("Shop", &mut conn, "main", 100);
    assert!(!h.sources[0].complete, "a partial read is not complete");
    let error = h.sources[0].error.clone().unwrap_or_default();
    assert!(
        error.contains("1 object(s) could not be described") && error.contains("orders"),
        "{error}"
    );
    assert!(
        h.assets.iter().all(|a| a.key != orders),
        "it is not recorded without columns"
    );
    let r = inv.apply_scan(&h.sources, &h.assets, at(1)).expect("scan");
    assert!(r.missing.is_empty(), "{:?}", r.missing);
    assert!(r.drifted.is_empty(), "{:?}", r.drifted);
    let kept = inv.entry(&orders).expect("entry").expect("orders");
    assert_eq!(
        kept.asset.columns, before.asset.columns,
        "its columns are kept"
    );
    assert_eq!(kept.missing_since, None);
    assert!(inv.drift(&orders, 10).expect("drift").is_empty());

    // The next good read: nothing added, changed or missing.
    conn.table = "";
    let h = harvest::connection("Shop", &mut conn, "main", 100);
    assert!(h.sources[0].complete);
    let r = inv.apply_scan(&h.sources, &h.assets, at(2)).expect("scan");
    assert!(
        r.drifted.is_empty() && r.missing.is_empty() && r.added.is_empty(),
        "{r:?}"
    );
    assert!(inv.drift(&orders, 10).expect("drift").is_empty());
}

#[test]
fn annotations_and_the_glossary_live_in_the_project() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let files = CatalogFiles::new(project.root());
    let key = keys::warehouse("sales", "main", "customers");

    // Terms must exist before they are used.
    let mut ann = Annotation {
        description: "  One row per customer.\r\nKept by CRM sync.  ".into(),
        owner: " Data Platform ".into(),
        classification: Some(Classification::Confidential),
        tags: vec!["crm".into(), "CRM".into(), " gold ".into()],
        sensitivity: vec![Sensitivity::Personal, Sensitivity::Personal],
        terms: vec!["customer".into()],
        retention: Some(Retention {
            days: Some(3650),
            note: "ten years, by contract".into(),
        }),
        ..Annotation::default()
    };
    ann.columns.insert(
        "email".into(),
        ColumnAnnotation {
            description: "login address".into(),
            sensitivity: vec![Sensitivity::Contact],
            ..ColumnAnnotation::default()
        },
    );
    ann.columns
        .insert("unused".into(), ColumnAnnotation::default());
    let err = files
        .save_annotation(&key, &ann, at(0))
        .expect_err("unknown term");
    assert!(err.to_string().contains("no term \"customer\""), "{err}");

    let (id, term) = files
        .save_term(
            None,
            &Term {
                name: "Customer".into(),
                definition: "Someone who bought at least once.".into(),
                synonyms: vec!["client".into(), "Client".into(), "buyer".into()],
                owner: "Sales Ops".into(),
                ..Term::default()
            },
            at(0),
        )
        .expect("term");
    assert_eq!(id, "customer");
    assert_eq!(
        term.synonyms,
        vec!["client".to_string(), "buyer".to_string()]
    );
    // Another term with the same name is refused; a different one gets its
    // own id.
    let dup = Term {
        name: "customer".into(),
        ..Term::default()
    };
    assert!(files.save_term(None, &dup, at(0)).is_err());
    let (rev, _) = files
        .save_term(
            None,
            &Term {
                name: "Net revenue".into(),
                synonyms: vec!["turnover".into()],
                ..Term::default()
            },
            at(0),
        )
        .expect("term");
    assert_eq!(rev, "net-revenue");

    let stored = files
        .save_annotation(&key, &ann, at(1))
        .expect("save")
        .expect("stored");
    assert_eq!(
        stored.description,
        "One row per customer.\nKept by CRM sync."
    );
    assert_eq!(stored.owner, "Data Platform");
    assert_eq!(stored.tags, vec!["crm".to_string(), "gold".to_string()]);
    assert_eq!(stored.sensitivity, vec![Sensitivity::Personal]);
    assert_eq!(stored.columns.len(), 1, "empty column notes are dropped");
    assert_eq!(stored.updated_at, "2026-12-20T09:01:00Z");
    assert!(stored.is_sensitive());

    // The file is pretty JSON with sorted keys, so it diffs and merges.
    let path = project.root().join("catalog").join("assets.json");
    let text = std::fs::read_to_string(&path).expect("file");
    assert!(text.starts_with("{\n  \"format\": \"handuforge-catalog\""));
    assert!(text.contains("\"classification\": \"confidential\""));

    // Fields a newer version wrote are kept when this one saves.
    let mut v: serde_json::Value = serde_json::from_str(&text).expect("json");
    v["assets"][&key]["steward"] = json!("Ana");
    v["assets"][&key]["columns"]["email"]["masking"] = json!("hash");
    std::fs::write(&path, serde_json::to_string_pretty(&v).expect("json")).expect("write");
    let other = keys::pipeline("p1");
    files
        .save_annotation(
            &other,
            &Annotation {
                description: "Nightly".into(),
                ..Annotation::default()
            },
            at(2),
        )
        .expect("save other");
    let kept = files.annotation(&key).expect("read").expect("kept");
    assert_eq!(kept.extra.get("steward"), Some(&json!("Ana")));
    assert_eq!(
        kept.columns["email"].extra.get("masking"),
        Some(&json!("hash"))
    );

    // A term in use cannot be removed.
    match files.delete_term("customer") {
        Err(GovernanceError::TermInUse { assets, .. }) => assert_eq!(assets, vec![key.clone()]),
        other => panic!("expected TermInUse, got {other:?}"),
    }
    files.delete_term("net-revenue").expect("unused term");
    assert!(
        !files
            .glossary()
            .expect("glossary")
            .contains_key("net-revenue")
    );

    // Saving nothing removes the entry.
    assert_eq!(
        files
            .save_annotation(&other, &Annotation::default(), at(3))
            .expect("clear"),
        None
    );
    assert!(files.annotation(&other).expect("read").is_none());

    // Moving annotations to a renamed asset.
    let renamed = keys::warehouse("sales", "main", "clients");
    files.move_annotation(&key, &renamed).expect("move");
    assert!(files.annotation(&key).expect("read").is_none());
    assert!(files.annotation(&renamed).expect("read").is_some());
    files
        .delete_term("customer")
        .expect_err("still used after the move");

    // Bad input is refused with a reason.
    for (bad, why) in [
        (
            Annotation {
                tags: vec!["semi;colon".into()],
                ..Annotation::default()
            },
            "not a valid tag",
        ),
        (
            Annotation {
                retention: Some(Retention {
                    days: Some(0),
                    note: String::new(),
                }),
                ..Annotation::default()
            },
            "retention period",
        ),
        (
            Annotation {
                owner: "a\u{7}b".into(),
                ..Annotation::default()
            },
            "control characters",
        ),
    ] {
        let e = files
            .save_annotation(&renamed, &bad, at(4))
            .expect_err("bad");
        assert!(e.to_string().contains(why), "{e}");
    }
    assert!(files.save_annotation("nonsense", &ann, at(4)).is_err());

    // A file from a newer version is reported and left alone.
    let newer = r#"{"format":"handu-data-studio-glossary","version":9,"terms":{}}"#;
    let gpath = project.root().join("catalog").join("glossary.json");
    std::fs::write(&gpath, newer).expect("write");
    assert!(matches!(
        files.glossary(),
        Err(GovernanceError::NewerFormat { found: 9, .. })
    ));
    assert!(files.save_term(None, &dup, at(5)).is_err());
    assert_eq!(std::fs::read_to_string(&gpath).expect("read"), newer);
}

#[test]
fn edits_from_several_windows_at_once_are_all_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let root = Arc::new(project.root().to_path_buf());
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let root = root.clone();
            std::thread::spawn(move || {
                // Each thread is its own "window": its own CatalogFiles.
                let files = CatalogFiles::new(root.as_path());
                for j in 0..5 {
                    let key = keys::pipeline(&format!("p{i}-{j}"));
                    files
                        .save_annotation(
                            &key,
                            &Annotation {
                                owner: format!("team {i}"),
                                ..Annotation::default()
                            },
                            at(0),
                        )
                        .expect("save");
                }
            })
        })
        .collect();
    for t in threads {
        t.join().expect("thread");
    }
    let all = CatalogFiles::new(root.as_path())
        .annotations()
        .expect("read");
    assert_eq!(all.len(), 40);
}

#[test]
fn search_ranks_names_columns_tags_and_terms() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = sample_project(dir.path());
    let whs = WarehouseStore::new(dir.path().join("warehouses"));
    let wh = whs.create("sales").expect("warehouse");
    wh.create_table_as(
        "main",
        "revenue_daily",
        "SELECT DATE '2026-01-01' AS day, 10.0 AS amount",
    )
    .expect("table");
    wh.create_table_as("main", "customer_contacts", "SELECT 1 AS id, 'x' AS phone")
        .expect("table");
    drop(wh);
    scan_local(&project, &whs, at(0));
    let inv = Inventory::new(project.database());
    let files = CatalogFiles::new(project.root());
    files
        .save_term(
            None,
            &Term {
                name: "Net revenue".into(),
                synonyms: vec!["turnover".into()],
                ..Term::default()
            },
            at(0),
        )
        .expect("term");
    let rev = keys::warehouse("sales", "main", "revenue_daily");
    let contacts = keys::warehouse("sales", "main", "customer_contacts");
    files
        .save_annotation(
            &rev,
            &Annotation {
                terms: vec!["net-revenue".into()],
                tags: vec!["gold".into()],
                owner: "Finance".into(),
                classification: Some(Classification::Internal),
                ..Annotation::default()
            },
            at(0),
        )
        .expect("annotate");
    let mut ca = Annotation::default();
    ca.columns.insert(
        "phone".into(),
        ColumnAnnotation {
            sensitivity: vec![Sensitivity::Contact],
            tags: vec!["pii".into()],
            ..ColumnAnnotation::default()
        },
    );
    files
        .save_annotation(&contacts, &ca, at(0))
        .expect("annotate");
    // Said about a table this computer has never seen.
    let elsewhere = keys::connection("Prod", "erp", "public", "invoices");
    files
        .save_annotation(
            &elsewhere,
            &Annotation {
                description: "Posted invoices".into(),
                ..Annotation::default()
            },
            at(0),
        )
        .expect("annotate");

    let entries = inv.entries().expect("entries");
    let anns = files.annotations().expect("annotations");
    let gloss = files.glossary().expect("glossary");
    let find = |q: &str, f: &Filter| -> Vec<String> {
        search(&entries, &anns, &gloss, q, f, 50)
            .hits
            .into_iter()
            .map(|h| h.key)
            .collect()
    };
    let none = Filter::default();

    // By a glossary synonym.
    let r = search(&entries, &anns, &gloss, "turnover", &none, 50);
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].key, rev);
    assert_eq!(r.hits[0].matched, vec!["term Net revenue".to_string()]);
    // By column: only the model table has an email column.
    let r = find("email", &none);
    assert_eq!(r, vec![keys::model_table("m1", "crm.customer")]);
    // A name match ranks above a column match.
    let r = find("customer", &none);
    assert_eq!(r[0], keys::model_table("m1", "crm.customer"));
    assert!(r.contains(&contacts));
    // Every word must match.
    assert_eq!(find("customer phone", &none), vec![contacts.clone()]);
    assert!(find("customer turnover", &none).is_empty());
    // Annotations of assets not seen here are searchable too.
    assert_eq!(find("invoices", &none), vec![elsewhere.clone()]);

    // Filters.
    let sensitive = Filter {
        sensitive_only: true,
        ..Filter::default()
    };
    assert_eq!(find("", &sensitive), vec![contacts.clone()]);
    let tagged = Filter {
        tags: vec!["PII".into()],
        ..Filter::default()
    };
    assert_eq!(
        find("", &tagged),
        vec![contacts.clone()],
        "column tags count"
    );
    let internal = Filter {
        classifications: vec![Classification::Internal],
        owner: Some("finance".into()),
        ..Filter::default()
    };
    assert_eq!(find("", &internal), vec![rev.clone()]);
    let tables = Filter {
        kinds: vec![AssetKind::WarehouseTable],
        ..Filter::default()
    };
    assert_eq!(find("", &tables).len(), 2);
    let here = Filter {
        hide_missing: true,
        ..Filter::default()
    };
    assert!(!find("", &here).contains(&elsewhere));
    let by_term = Filter {
        term: Some("net-revenue".into()),
        ..Filter::default()
    };
    assert_eq!(find("", &by_term), vec![rev.clone()]);

    // An empty query lists everything by name; the limit cuts, the total
    // does not.
    let r = search(&entries, &anns, &gloss, "", &none, 3);
    assert_eq!(r.hits.len(), 3);
    assert_eq!(r.total, entries.len() + 1);

    let f = facets(&anns);
    assert_eq!(
        f.tags,
        vec![("gold".to_string(), 1), ("pii".to_string(), 1)]
    );
    assert_eq!(f.owners, vec![("Finance".to_string(), 1)]);

    // Suggestions from column names.
    let s = suggest::for_column("phone");
    assert_eq!(s[0].sensitivity, Sensitivity::Contact);
}

/// With `HDS_TEST_PG` set: schemas become part of the key and the
/// location, and drift is seen on a real server.
#[test]
fn a_postgres_scan_keeps_schemas_apart() {
    let Ok(raw) = std::env::var("HDS_TEST_PG") else {
        eprintln!("HDS_TEST_PG not set; skipped");
        return;
    };
    let mut cfg = ConnectionConfig::new(Driver::Postgres);
    let mut pw = String::new();
    for kv in raw.split_whitespace() {
        if let Some((k, v)) = kv.split_once('=') {
            match k {
                "host" => cfg.host = v.into(),
                "port" => cfg.port = v.parse().expect("port"),
                "user" => cfg.username = v.into(),
                "password" => pw = v.into(),
                "dbname" => cfg.database = v.into(),
                _ => {}
            }
        }
    }
    cfg.tls = hds_connectors::TlsConfig {
        mode: hds_connectors::TlsMode::Disable,
        ..Default::default()
    };
    let policy = NetworkPolicy::new(NetworkSettings::default());
    let mut conn = hds_connectors::connect(&cfg, &Password::new(pw), &policy).expect("connect");
    let schema = format!("hds_cat_{}", std::process::id());
    let db = cfg.database.clone();
    let run = |conn: &mut Box<dyn hds_connectors::Connector>, sql: &str| {
        conn.execute_script(None, sql, 1).expect("sql");
    };
    run(
        &mut conn,
        &format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; \
             CREATE TABLE {schema}.people (id integer PRIMARY KEY, email text NOT NULL); \
             CREATE VIEW {schema}.people_v AS SELECT id FROM {schema}.people"
        ),
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let inv = Inventory::new(project.database());

    let h = harvest::connection("PG", conn.as_mut(), &db, 5000);
    assert!(h.sources[0].complete, "{:?}", h.sources[0].error);
    let key = keys::connection("PG", &db, &schema, "people");
    let people = h.assets.iter().find(|a| a.key == key).expect("people");
    assert_eq!(people.kind, AssetKind::DbTable);
    assert_eq!(people.location, format!("PG · {db} · {schema}"));
    assert!(h.assets.iter().any(
        |a| a.key == keys::connection("PG", &db, &schema, "people_v")
            && a.kind == AssetKind::DbView
    ));
    inv.apply_scan(&h.sources, &h.assets, at(0)).expect("scan");

    run(
        &mut conn,
        &format!("ALTER TABLE {schema}.people ADD COLUMN phone text"),
    );
    let h = harvest::connection("PG", conn.as_mut(), &db, 5000);
    let r = inv.apply_scan(&h.sources, &h.assets, at(1)).expect("scan");
    assert!(r.drifted.contains(&key), "{:?}", r.drifted);
    assert_eq!(
        inv.drift(&key, 1).expect("drift")[0].changes,
        vec![ColumnChange::Added {
            column: "phone".into(),
            data_type: "text".into()
        }]
    );
    run(&mut conn, &format!("DROP SCHEMA {schema} CASCADE"));
}
