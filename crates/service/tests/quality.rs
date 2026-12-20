//! The data-quality activity (ADR-0032) as the background runtime runs it:
//! the project's rules checked on a warehouse it opens read-only and on a
//! saved connection it may open, recorded in the project as the pipeline's.

use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use hds_connectors::profiles::set_profile_config;
use hds_connectors::{ConnectionConfig, Driver};
use hds_credentials::{SecretStore, SessionVault};
use hds_file_engine::sql_refs::SqlDialect;
use hds_governance::quality::pipeline::pipeline_of;
use hds_governance::quality::{Check, QualityFiles, Rule, Severity};
use hds_metadata::{AppStore, StoredConnection};
use hds_project::Project;
use hds_runtime::{Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken, FailOn};
use hds_service::unattended::set_connection_allowed;
use hds_service::{RunHost, RunWarehouses, UnattendedConnections};
use hds_warehouse::WarehouseStore;
use parking_lot::Mutex;
use serde_json::{Value, json};

fn ctx() -> ActivityContext {
    ActivityContext {
        pipeline_id: "nightly".into(),
        run_id: 31,
        attempt: 1,
        variables: Default::default(),
        cancel: CancelToken::new(),
    }
}

fn check(asset: &str, rule_ids: &[&str], fail_on: FailOn) -> Activity {
    Activity::new(
        "check",
        ActivityKind::DataQuality {
            asset: asset.into(),
            rule_ids: rule_ids.iter().map(|s| (*s).to_string()).collect(),
            fail_on,
        },
    )
}

fn sqlite_profile(store: &AppStore, name: &str, file: &Path) -> StoredConnection {
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = file.display().to_string();
    let mut p = StoredConnection::new(name, "sqlite", Value::Null);
    set_profile_config(&mut p, &cfg).expect("config");
    store.save_connection(&p).expect("save")
}

#[test]
fn the_runtime_checks_a_projects_rules_on_warehouses_and_allowed_connections() {
    let dir = tempfile::tempdir().expect("tmp");
    // A warehouse with one table, and a SQLite database behind a saved
    // connection named "Shop".
    let warehouses = dir.path().join("warehouses");
    {
        let wh = WarehouseStore::new(&warehouses)
            .create("w")
            .expect("warehouse");
        wh.query(
            "CREATE TABLE orders (id INTEGER, email VARCHAR);
             INSERT INTO orders VALUES (1, 'a@example.com'), (2, NULL), (2, 'c@example.com')",
            1,
        )
        .expect("fixture");
    }
    let shop_db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&shop_db).expect("sqlite");
        c.execute_batch(
            "CREATE TABLE customers (id INTEGER); INSERT INTO customers VALUES (1), (2);",
        )
        .expect("fixture");
    }
    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let shop = sqlite_profile(&store, "Shop", &shop_db);
    let store = Arc::new(Mutex::new(store));
    let vault: Arc<dyn SecretStore> = Arc::new(SessionVault::default());

    // The project's rules: one that fails, one that warns, two that pass.
    let project = Project::create(&dir.path().join("p.hdw"), "P").expect("project");
    let files = QualityFiles::new(project.root());
    let save = |r: Rule| {
        files
            .save_rule(&r, SqlDialect::Duckdb, Utc::now())
            .expect("save")
    };
    let orders = "warehouse:w/main/orders";
    let customers = "connection:Shop/main//customers";
    let email = save(Rule::new(
        orders,
        "email set",
        Check::NotNull {
            column: "email".into(),
        },
    ));
    let mut unique = Rule::new(
        orders,
        "id unique",
        Check::Unique {
            columns: vec!["id".into()],
        },
    );
    unique.severity = Severity::Warning;
    let unique = save(unique);
    let rows = save(Rule::new(
        orders,
        "has rows",
        Check::RowCount {
            min: Some(1),
            max: None,
        },
    ));
    let count = save(Rule::new(
        customers,
        "two customers",
        Check::RowCount {
            min: Some(2),
            max: Some(2),
        },
    ));
    let root = project.root().to_path_buf();
    drop(project);

    let host = || {
        RunHost::new(
            Arc::new(UnattendedConnections::new(store.clone(), vault.clone())),
            Arc::new(RunWarehouses::new(&warehouses)),
            Ok(root.clone()),
        )
    };
    let h = host();

    // Warehouse rules that pass (a warning does not fail the activity by
    // default): the output counts them and names the quality run.
    let out = h
        .run(
            &check(orders, &[&rows.id, &unique.id], FailOn::Failure),
            &ctx(),
        )
        .expect("passes");
    assert_eq!(out["rules"], json!(2));
    assert_eq!(
        (out["passed"].clone(), out["warnings"].clone()),
        (json!(1), json!(1))
    );
    let first_run = out["quality_run"].as_i64().expect("run id");
    assert!(first_run > 0);
    // Warnings fail it when asked.
    let e = h
        .run(&check(orders, &[&unique.id], FailOn::Warning), &ctx())
        .expect_err("warning");
    assert!(
        e.starts_with("1 of 1 data-quality rules did not pass: \"id unique\" warned"),
        "{e}"
    );
    // The warehouse was let go: the app can open it for writing again.
    drop(
        WarehouseStore::new(&warehouses)
            .open("w")
            .expect("released"),
    );

    // The connection is not allowed for runs without the app: its rule
    // cannot be checked, and the activity fails saying so.
    let e = h
        .run(&check(customers, &[], FailOn::Failure), &ctx())
        .expect_err("not allowed");
    assert!(e.contains("\"two customers\" could not be checked"), "{e}");
    let message: String = Project::database_at(&root)
        .expect("db")
        .query_row(
            "SELECT message FROM quality_results WHERE rule_id = ?1 ORDER BY run_id DESC LIMIT 1",
            [&count.id],
            |r| r.get(0),
        )
        .expect("recorded");
    assert!(
        message.contains("\"Shop\" may not be opened without the app"),
        "{message}"
    );
    set_connection_allowed(&store.lock(), &shop.id, true).expect("allow");
    let out = host()
        .run(&check(customers, &[], FailOn::Failure), &ctx())
        .expect("allowed");
    assert_eq!(out["passed"], json!(1));

    // Every rule: the failure is named, and the run is the pipeline's.
    let e = host()
        .run(&check("", &[], FailOn::Failure), &ctx())
        .expect_err("fails");
    assert!(
        e.starts_with("1 of 4 data-quality rules did not pass: \"email set\" failed"),
        "{e}"
    );
    let db = Project::database_at(&root).expect("db");
    let (status, by): (String, String) = db
        .query_row(
            "SELECT r.status, q.started_by FROM quality_results r JOIN quality_runs q ON q.id = r.run_id \
             WHERE r.rule_id = ?1 ORDER BY r.run_id DESC LIMIT 1",
            [&email.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("recorded");
    assert_eq!(status, "failed");
    assert_eq!(pipeline_of(&by), Some("nightly"));
    drop(db);

    // A cancelled attempt does nothing; a pipeline outside a project, and
    // a project this build has not upgraded, are refused.
    let stopped = ctx();
    stopped.cancel.cancel();
    assert_eq!(
        h.run(&check("", &[], FailOn::Failure), &stopped)
            .expect_err("stopped"),
        "cancelled"
    );
    let none = RunHost::new(
        Arc::new(UnattendedConnections::new(store.clone(), vault.clone())),
        Arc::new(RunWarehouses::new(&warehouses)),
        Err("open or create a project".into()),
    );
    assert_eq!(
        none.run(&check("", &[], FailOn::Failure), &ctx())
            .expect_err("no project"),
        "open or create a project"
    );
    let db = rusqlite::Connection::open(root.join("metadata.sqlite")).expect("raw");
    db.pragma_update(None, "user_version", 3).expect("older");
    drop(db);
    let e = host()
        .run(&check("", &[], FailOn::Failure), &ctx())
        .expect_err("older");
    assert!(
        e.contains("open it in the application once to upgrade it"),
        "{e}"
    );
    h.close();
}
