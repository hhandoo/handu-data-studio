//! Scenario A, end to end (the Phase 5 exit): a published pipeline copies
//! orders from a SQLite database and customers from PostgreSQL to files,
//! loads them into a warehouse (merge and replace), checks the project's
//! data-quality rules there, and writes a summary only when the load added
//! rows. It runs through the run store, as a schedule runs it, with the
//! connections the background runtime may open. A second run after new
//! source rows merges them and records history for both.
//!
//! Needs `HDS_TEST_PG` (`host=… port=… user=… password=… dbname=…`);
//! skipped otherwise, like the other PostgreSQL tests.

use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use hds_connectors::profiles::set_profile_config;
use hds_connectors::{ConnectionConfig, Driver, TlsConfig, TlsMode};
use hds_credentials::{CredentialRef, Secret, SecretStore, SessionVault};
use hds_file_engine::sql_refs::SqlDialect;
use hds_governance::quality::{Check, QualityFiles, Rule};
use hds_metadata::{AppStore, StoredConnection};
use hds_project::Project;
use hds_runtime::{
    Activity, ActivityHost, ActivityKind, CancelToken, CompareOp, Condition, NoObserver, Pipeline,
    RunStatus, RunStore, ThreadSleeper,
};
use hds_service::unattended::set_connection_allowed;
use hds_service::{RunHost, RunWarehouses, UnattendedConnections};
use hds_warehouse::WarehouseStore;
use parking_lot::Mutex;
use serde_json::{Value, json};

fn pg_config() -> Option<(ConnectionConfig, String)> {
    let Ok(raw) = std::env::var("HDS_TEST_PG") else {
        eprintln!("HDS_TEST_PG not set; Scenario A skipped");
        return None;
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
    cfg.tls = TlsConfig {
        mode: TlsMode::Disable,
        ..Default::default()
    };
    Some((cfg, pw))
}

fn copy(id: &str, conn: &str, sql: &str, dest: &Path) -> Activity {
    Activity::new(
        id,
        ActivityKind::Copy {
            connection_id: conn.into(),
            database: String::new(),
            sql: sql.into(),
            dest: dest.display().to_string(),
            format: "csv".into(),
            overwrite: true,
        },
    )
}

fn load(id: &str, table: &str, source: &Path, mode: &str, keys: &[&str]) -> Activity {
    Activity::new(
        id,
        ActivityKind::WarehouseLoad {
            warehouse: "sales".into(),
            schema: "main".into(),
            table: table.into(),
            source: source.display().to_string(),
            format: "csv".into(),
            mode: mode.into(),
            watermark: String::new(),
            keys: keys.iter().map(|k| (*k).to_string()).collect(),
            delete_missing: false,
        },
    )
}

#[test]
fn scenario_a_sqlite_and_postgres_into_the_warehouse_with_checks() {
    let Some((pg_cfg, pg_pw)) = pg_config() else {
        return;
    };
    let dir = tempfile::tempdir().expect("tmp");
    let staging = dir.path().join("staging");
    std::fs::create_dir_all(&staging).expect("staging");

    // Sources: orders in SQLite, customers in a PostgreSQL schema of their own.
    let shop_db = dir.path().join("shop.sqlite");
    let shop = rusqlite::Connection::open(&shop_db).expect("sqlite");
    shop.execute_batch(
        "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER, amount REAL);
         INSERT INTO orders VALUES (1, 1, 10.5), (2, 2, 20.0), (3, 1, 30.0);",
    )
    .expect("orders");
    // Saved connections the background runtime may open; the PostgreSQL
    // password lives only in the (session) vault.
    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let mut sqlite_cfg = ConnectionConfig::new(Driver::Sqlite);
    sqlite_cfg.file_path = shop_db.display().to_string();
    let mut p = StoredConnection::new("Shop", "sqlite", Value::Null);
    set_profile_config(&mut p, &sqlite_cfg).expect("config");
    let shop_conn = store.save_connection(&p).expect("save");
    let vault: Arc<dyn SecretStore> = Arc::new(SessionVault::default());
    let key = CredentialRef::generate();
    vault.put(&key, &Secret::new(pg_pw.clone())).expect("put");
    let mut p = StoredConnection::new("CRM", "postgres", Value::Null);
    set_profile_config(&mut p, &pg_cfg).expect("config");
    p.credential_ref = Some(key.as_str().to_string());
    p.credential_store = "os".into();
    let crm_conn = store.save_connection(&p).expect("save");
    for id in [&shop_conn.id, &crm_conn.id] {
        set_connection_allowed(&store, id, true).expect("allow");
    }
    let store = Arc::new(Mutex::new(store));
    let schema = format!("hds_scenario_a_{}", std::process::id());
    // Statements on the PostgreSQL source, through the same saved connection.
    let pg = |sql: &str| {
        let host = RunHost::new(
            Arc::new(UnattendedConnections::new(store.clone(), vault.clone())),
            Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
            Err("no project".into()),
        );
        let setup = Activity::new(
            "setup",
            ActivityKind::Sql {
                connection_id: crm_conn.id.clone(),
                database: String::new(),
                sql: sql.into(),
            },
        );
        let ctx = hds_runtime::ActivityContext {
            pipeline_id: "setup".into(),
            run_id: 0,
            attempt: 1,
            variables: Default::default(),
            cancel: CancelToken::new(),
        };
        host.run(&setup, &ctx).expect(sql);
        host.close();
    };
    pg(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};
         CREATE TABLE {schema}.customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, country TEXT);
         INSERT INTO {schema}.customers VALUES (1, 'Ada', 'NO'), (2, 'Lin', 'SE');"
    ));

    // The warehouse and the project's rules on its tables.
    let warehouses = dir.path().join("warehouses");
    drop(
        WarehouseStore::new(&warehouses)
            .create("sales")
            .expect("warehouse"),
    );
    let project = Project::create(&dir.path().join("p.hdw"), "P").expect("project");
    let files = QualityFiles::new(project.root());
    for rule in [
        Rule::new(
            "warehouse:sales/main/orders",
            "amount set",
            Check::NotNull {
                column: "amount".into(),
            },
        ),
        Rule::new(
            "warehouse:sales/main/orders",
            "one row per order",
            Check::Unique {
                columns: vec!["id".into()],
            },
        ),
        Rule::new(
            "warehouse:sales/main/customers",
            "customers present",
            Check::RowCount {
                min: Some(1),
                max: None,
            },
        ),
    ] {
        files
            .save_rule(&rule, SqlDialect::Duckdb, Utc::now())
            .expect("rule");
    }
    let root = project.root().to_path_buf();
    drop(project);

    let orders_csv = staging.join("orders.csv");
    let customers_csv = staging.join("customers.csv");
    let summary_csv = staging.join("summary.csv");
    let mut pipe = Pipeline::new("nightly_sales", "Nightly sales");
    pipe.activities = vec![
        copy(
            "orders_csv",
            &shop_conn.id,
            "SELECT id, customer_id, amount FROM orders ORDER BY id",
            &orders_csv,
        ),
        copy(
            "customers_csv",
            &crm_conn.id,
            &format!("SELECT id, name, country FROM {schema}.customers ORDER BY id"),
            &customers_csv,
        ),
        load("load_orders", "orders", &orders_csv, "merge", &["id"])
            .after("orders_csv", Condition::Succeeded),
        load(
            "load_customers",
            "customers",
            &customers_csv,
            "replace",
            &[],
        )
        .after("customers_csv", Condition::Succeeded),
        Activity::new(
            "check",
            ActivityKind::DataQuality {
                asset: String::new(),
                rule_ids: vec![],
                fail_on: Default::default(),
            },
        )
        .after("load_orders", Condition::Succeeded)
        .after("load_customers", Condition::Succeeded),
        Activity::new(
            "added",
            ActivityKind::If {
                reference: "activities.load_orders.output.rows_inserted".into(),
                op: CompareOp::Gt,
                value: json!(0),
            },
        )
        .after("check", Condition::Succeeded),
        copy(
            "summary",
            "",
            &format!(
                "SELECT count(*) AS orders, sum(amount) AS total FROM read_csv_auto('{}')",
                orders_csv.display()
            ),
            &summary_csv,
        )
        .after("added", Condition::True),
    ];
    assert!(hds_runtime::validate(&pipe).is_empty(), "valid");

    let runs = Arc::new(
        RunStore::open(
            &dir.path().join("runtime.sqlite"),
            &dir.path().join("backups"),
            Arc::new(hds_scheduler::SystemClock),
        )
        .expect("runs"),
    );
    let snap = runs.publish(&pipe).expect("publish");
    let run = |runs: &Arc<RunStore>| {
        let host = Arc::new(RunHost::new(
            Arc::new(UnattendedConnections::new(store.clone(), vault.clone())),
            Arc::new(RunWarehouses::new(&warehouses)),
            Ok(root.clone()),
        ));
        let out = runs
            .run_snapshot(
                snap.id,
                "schedule:nightly",
                None,
                host.clone(),
                Arc::new(ThreadSleeper),
                Arc::new(NoObserver),
                &CancelToken::new(),
            )
            .expect("run");
        host.close();
        out
    };

    // First run: everything is new.
    let (run1, out) = run(&runs);
    assert_eq!(
        out.status,
        RunStatus::Succeeded,
        "{} {:?}",
        out.message,
        out.activities["check"]
    );
    assert_eq!(out.activities["orders_csv"].output["rows"], json!(3));
    assert_eq!(out.activities["customers_csv"].output["rows"], json!(2));
    assert_eq!(
        out.activities["load_orders"].output["rows_inserted"],
        json!(3)
    );
    assert_eq!(
        out.activities["load_customers"].output["rows_inserted"],
        json!(2)
    );
    assert_eq!(out.activities["summary"].output["rows"], json!(1));
    let summary = std::fs::read_to_string(&summary_csv).expect("summary");
    assert!(summary.contains("3,60.5"), "{summary}");

    // New and changed source rows: the merge updates one and adds one; the
    // customers are replaced as a whole.
    shop.execute_batch(
        "UPDATE orders SET amount = 25.0 WHERE id = 2; INSERT INTO orders VALUES (4, 2, 5.0);",
    )
    .expect("changes");
    pg(&format!(
        "INSERT INTO {schema}.customers VALUES (3, 'Mo', 'DK')"
    ));
    let (run2, out) = run(&runs);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    assert_eq!(
        out.activities["load_orders"].output["rows_inserted"],
        json!(1)
    );
    assert_eq!(
        out.activities["load_orders"].output["rows_updated"],
        json!(3)
    );
    let w = WarehouseStore::new(&warehouses)
        .open_read_only("sales")
        .expect("open");
    let cell = |sql: &str| {
        w.query(sql, 10).expect(sql).result.rows[0][0]
            .clone()
            .unwrap_or_default()
    };
    assert_eq!(cell("SELECT count(*) FROM orders"), "4");
    assert_eq!(cell("SELECT amount FROM orders WHERE id = 2"), "25.0");
    assert_eq!(cell("SELECT count(*) FROM customers"), "3");
    drop(w);

    // A third run with nothing new: the checks pass, nothing is added, and
    // the summary is skipped on the false branch.
    let (_, out) = run(&runs);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    assert_eq!(
        out.activities["load_orders"].output["rows_inserted"],
        json!(0)
    );
    assert_eq!(
        out.activities["summary"].status,
        hds_runtime::ActivityStatus::Skipped
    );

    // History: both earlier runs are recorded against the published version.
    for id in [run1, run2] {
        let row = runs.run(id).expect("row");
        assert_eq!(row.status, "succeeded");
        assert_eq!(row.snapshot_id, snap.id);
        assert!(
            runs.attempts(id)
                .expect("attempts")
                .iter()
                .any(|a| a.activity_id == "check" && a.status == "succeeded")
        );
    }

    // Bad data fails the run at the checks: a NULL amount arrives.
    shop.execute_batch("INSERT INTO orders VALUES (5, 1, NULL);")
        .expect("bad row");
    let (_, out) = run(&runs);
    assert_eq!(out.status, RunStatus::Failed);
    assert!(out.message.starts_with("check: "), "{}", out.message);
    assert_eq!(
        out.activities["added"].status,
        hds_runtime::ActivityStatus::Skipped
    );

    pg(&format!("DROP SCHEMA {schema} CASCADE"));
}
