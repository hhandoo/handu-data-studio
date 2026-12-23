//! Data-quality rules (ADR-0031): kept in the project, checked on a
//! warehouse and on connections (SQLite here; PostgreSQL and MySQL or
//! MariaDB with `HDS_TEST_PG` and `HDS_TEST_MYSQL`), with the same counts
//! on every database, and recorded with their history.

use std::collections::BTreeMap;

use chrono::{Duration, Local, Utc};
use hds_connectors::{ConnectionConfig, Connector, Driver, Password, TlsMode};
use hds_core::network::{NetworkPolicy, NetworkSettings};
use hds_file_engine::sql_refs::SqlDialect;
use hds_governance::GovernanceError;
use hds_governance::quality::rules::KINDS;
use hds_governance::quality::store;
use hds_governance::quality::{
    Check, ConnectionSource, ExpectedColumn, Location, PythonFound, QualityFiles, QualitySource,
    Rule, RunReport, Sample, Severity, Sources, Status, Threshold, ValueType, WarehouseSource,
    run_rules,
};
use hds_project::Project;
use hds_warehouse::WarehouseStore;

/// Sources for one warehouse and/or one connection database.
struct Open<'a> {
    warehouse: Option<WarehouseSource<'a>>,
    connection: Option<(String, ConnectionSource<'a>)>,
}

impl Sources for Open<'_> {
    fn source(&mut self, loc: &Location) -> Result<&mut dyn QualitySource, String> {
        match loc {
            Location::Warehouse { .. } => self
                .warehouse
                .as_mut()
                .map(|w| w as &mut dyn QualitySource)
                .ok_or_else(|| "no warehouse".to_string()),
            Location::Connection { connection, .. } => match &mut self.connection {
                Some((name, c)) if name == connection => Ok(c),
                _ => Err(format!("connect to {connection} first")),
            },
        }
    }
}

/// Table names and SQL types for one database.
struct Fixture {
    customers: String,
    orders: String,
    /// The type of `placed_at`.
    ts: &'static str,
    key: Box<dyn Fn(&str) -> String>,
}

fn fixture_sql(f: &Fixture) -> String {
    let recent = (Local::now() - Duration::hours(2)).format("%Y-%m-%d %H:%M:%S");
    let (c, o) = (&f.customers, &f.orders);
    format!(
        "CREATE TABLE {c} (id INTEGER, email VARCHAR(100), country VARCHAR(10), code VARCHAR(20));
         INSERT INTO {c} VALUES (1, 'ada@example.com', 'NL', 'AB-001'), (2, 'bob@example.com', 'DE', 'AB-002'),
           (3, NULL, 'FR', 'XX'), (4, 'dee@example.com', 'ZZ', 'AB-004'), (4, 'dee@example.com', 'ZZ', 'AB-004');
         CREATE TABLE {o} (id INTEGER, customer_id INTEGER, amount DECIMAL(10,2), qty VARCHAR(10), placed_at {ts});
         INSERT INTO {o} VALUES (1, 1, 10.50, '2', '{recent}'), (2, 2, 99.00, 'two', '2020-01-01 00:00:00'),
           (3, 9, -5.00, '3', '2020-01-01 00:00:00'), (4, NULL, 20.00, '4', '2020-01-01 00:00:00')",
        ts = f.ts
    )
}

/// Saves one rule of every kind (some twice, with other settings) about
/// the fixture, through the rules file.
fn save_rules(
    files: &QualityFiles,
    f: &Fixture,
    dialect: SqlDialect,
    custom_from: &str,
) -> Vec<Rule> {
    let cust = (f.key)(&f.customers);
    let ord = (f.key)(&f.orders);
    let now = Utc::now();
    let save = |asset: &str, name: &str, check: Check, change: &dyn Fn(&mut Rule)| {
        let mut r = Rule::new(asset, name, check);
        change(&mut r);
        files.save_rule(&r, dialect, now).expect(name)
    };
    let none = |_: &mut Rule| {};
    vec![
        save(
            &cust,
            "email present",
            Check::NotNull {
                column: "email".into(),
            },
            &none,
        ),
        save(
            &cust,
            "id unique",
            Check::Unique {
                columns: vec!["id".into()],
            },
            &none,
        ),
        save(
            &cust,
            "id unique, two allowed",
            Check::Unique {
                columns: vec!["id".into()],
            },
            &|r| {
                r.threshold = Threshold {
                    max_failed: Some(2),
                    max_failed_percent: None,
                }
            },
        ),
        save(
            &cust,
            "no copied rows",
            Check::Duplicates { columns: vec![] },
            &|r| r.severity = Severity::Warning,
        ),
        save(
            &cust,
            "one row per country",
            Check::Duplicates {
                columns: vec!["country".into()],
            },
            &none,
        ),
        save(
            &ord,
            "qty is a whole number",
            Check::Type {
                column: "qty".into(),
                expected: ValueType::Integer,
            },
            &none,
        ),
        save(
            &ord,
            "amount 0 to 100",
            Check::Range {
                column: "amount".into(),
                min: Some("0".into()),
                max: Some("100".into()),
            },
            &none,
        ),
        save(
            &cust,
            "known countries",
            Check::AllowedValues {
                column: "country".into(),
                // A quote and a backslash, which MySQL reads as an escape.
                values: vec!["NL".into(), "DE".into(), "FR".into(), r"it's \".into()],
            },
            &none,
        ),
        save(
            &cust,
            "codes look right",
            Check::Pattern {
                column: "code".into(),
                pattern: r"AB-\d{3}".into(),
            },
            &none,
        ),
        save(
            &ord,
            "orders have customers",
            Check::References {
                columns: vec!["customer_id".into()],
                asset: cust.clone(),
                ref_columns: vec!["id".into()],
            },
            &none,
        ),
        save(
            &ord,
            "orders within a day",
            Check::Freshness {
                column: "placed_at".into(),
                max_age_hours: 24.0,
            },
            &none,
        ),
        save(
            &ord,
            "orders within the hour",
            Check::Freshness {
                column: "placed_at".into(),
                max_age_hours: 1.0,
            },
            &none,
        ),
        save(
            &cust,
            "customer columns",
            Check::Schema {
                columns: vec![
                    ExpectedColumn {
                        name: "id".into(),
                        data_type: String::new(),
                    },
                    ExpectedColumn {
                        name: "email".into(),
                        data_type: String::new(),
                    },
                    ExpectedColumn {
                        name: "phone".into(),
                        data_type: String::new(),
                    },
                ],
                allow_extra: false,
            },
            &none,
        ),
        save(
            &cust,
            "1 to 4 customers",
            Check::RowCount {
                min: Some(1),
                max: Some(4),
            },
            &none,
        ),
        save(
            &ord,
            "orders near customers (30%)",
            Check::Reconcile {
                asset: cust.clone(),
                tolerance_percent: 30.0,
            },
            &none,
        ),
        save(
            &ord,
            "orders near customers (10%)",
            Check::Reconcile {
                asset: cust.clone(),
                tolerance_percent: 10.0,
            },
            &none,
        ),
        save(
            &ord,
            "no negative amounts",
            Check::CustomSql {
                sql: format!("SELECT id, amount FROM {custom_from} WHERE amount < 0;"),
            },
            &none,
        ),
    ]
}

fn by_name(report: &RunReport) -> BTreeMap<String, hds_governance::quality::Outcome> {
    report
        .results
        .iter()
        .map(|r| (r.rule.name.clone(), r.outcome.clone()))
        .collect()
}

/// The same rules give the same counts on every database.
fn check_scenario(project: &Project, rules: &[Rule], sources: &mut dyn Sources) {
    let db = project.database();
    let first = run_rules(rules, sources, db, "test", &|| false).expect("run");
    assert!(!first.cancelled && first.run_id > 0);
    let r = by_name(&first);
    let expect = |name: &str, status: Status, checked: Option<u64>, failed: Option<u64>| {
        let o = &r[name];
        assert_eq!(
            (o.status, o.checked, o.failed),
            (status, checked, failed),
            "{name}: {} {}",
            o.observed,
            o.message
        );
    };
    expect("email present", Status::Failed, Some(5), Some(1));
    assert_eq!(r["email present"].observed, "1 of 5 rows have no email");
    let sample = r["email present"].sample.as_ref().expect("sample");
    assert_eq!(sample.rows.len(), 1);
    assert_eq!(sample.columns.len(), 4);
    expect("id unique", Status::Failed, Some(5), Some(2));
    expect("id unique, two allowed", Status::Passed, Some(5), Some(2));
    expect("no copied rows", Status::Warning, Some(5), Some(1));
    expect("one row per country", Status::Failed, Some(5), Some(1));
    expect("qty is a whole number", Status::Failed, Some(4), Some(1));
    assert_eq!(
        r["qty is a whole number"]
            .sample
            .as_ref()
            .expect("values")
            .rows,
        vec![vec![Some("two".to_string())]]
    );
    expect("amount 0 to 100", Status::Failed, Some(4), Some(1));
    expect("known countries", Status::Failed, Some(5), Some(2));
    let rows = &r["known countries"].sample.as_ref().expect("grouped").rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0].as_deref(), Some("ZZ"));
    assert_eq!(rows[0][1].as_deref(), Some("2"));
    expect("codes look right", Status::Failed, Some(5), Some(1));
    expect("orders have customers", Status::Failed, Some(3), Some(1));
    assert!(
        r["orders have customers"]
            .observed
            .starts_with("1 of 3 rows have no match in"),
        "{}",
        r["orders have customers"].observed
    );
    expect("orders within a day", Status::Passed, Some(4), None);
    assert!(
        r["orders within a day"].observed.contains("hours old"),
        "{}",
        r["orders within a day"].observed
    );
    expect("orders within the hour", Status::Failed, Some(4), None);
    expect("customer columns", Status::Failed, Some(3), Some(3));
    assert_eq!(
        r["customer columns"].observed,
        "phone is missing; country is not expected; code is not expected"
    );
    expect("1 to 4 customers", Status::Failed, Some(5), None);
    assert_eq!(
        r["1 to 4 customers"].observed,
        "5 rows (expected at least 1 and at most 4)"
    );
    expect(
        "orders near customers (30%)",
        Status::Passed,
        Some(4),
        Some(1),
    );
    expect(
        "orders near customers (10%)",
        Status::Failed,
        Some(4),
        Some(1),
    );
    // Custom SQL runs only once approved here, and again only as approved.
    expect("no negative amounts", Status::Skipped, None, None);
    assert!(r["no negative amounts"].message.contains("approve"));

    let custom = rules
        .iter()
        .find(|r| r.name == "no negative amounts")
        .expect("custom");
    let Ok(Check::CustomSql { sql }) = &custom.check else {
        panic!("custom sql");
    };
    store::approve(db, custom, Utc::now()).expect("approve");
    let second =
        run_rules(std::slice::from_ref(custom), sources, db, "test", &|| false).expect("run");
    let o = &second.results[0].outcome;
    assert_eq!(
        (o.status, o.checked, o.failed),
        (Status::Failed, None, Some(1)),
        "{}",
        o.message
    );
    assert_eq!(o.observed, "the query returned 1 row");
    assert_eq!(o.sample.as_ref().expect("rows").rows.len(), 1);
    let mut changed = custom.clone();
    changed.check = Ok(Check::CustomSql {
        sql: format!("{sql} AND id > 0"),
    });
    let third = run_rules(&[changed], sources, db, "test", &|| false).expect("run");
    assert_eq!(third.results[0].outcome.status, Status::Skipped);
}

fn project(dir: &tempfile::TempDir) -> (Project, QualityFiles) {
    let p = Project::create(&dir.path().join("q"), "Q").expect("project");
    let files = QualityFiles::new(p.root());
    (p, files)
}

#[test]
fn every_check_runs_on_a_warehouse() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let wh = WarehouseStore::new(dir.path().join("warehouses"))
        .create("w")
        .expect("warehouse");
    let f = Fixture {
        customers: "customers".into(),
        orders: "orders".into(),
        ts: "TIMESTAMP",
        key: Box::new(|t| format!("warehouse:w/main/{t}")),
    };
    wh.query(&fixture_sql(&f), 1).expect("fixture");
    let rules = save_rules(&files, &f, SqlDialect::Duckdb, "main.orders");
    assert_eq!(rules.len(), 17);
    let mut open = Open {
        warehouse: Some(WarehouseSource { warehouse: &wh }),
        connection: None,
    };
    check_scenario(&p, &rules, &mut open);

    // A table that is gone, and a connection that is not open, are errors
    // with the reason; nothing connects by itself.
    let mut gone = Rule::new(
        "warehouse:w/main/nowhere",
        "gone",
        Check::RowCount {
            min: Some(1),
            max: None,
        },
    );
    gone.id = "gone".into();
    let mut closed = Rule::new(
        "connection:Shop/main//orders",
        "closed",
        Check::NotNull {
            column: "id".into(),
        },
    );
    closed.id = "closed".into();
    let report =
        run_rules(&[gone, closed], &mut open, p.database(), "test", &|| false).expect("run");
    assert_eq!(report.results[0].outcome.status, Status::Error);
    assert!(
        report.results[0].outcome.message.contains("nowhere"),
        "{}",
        report.results[0].outcome.message
    );
    assert_eq!(report.results[1].outcome.status, Status::Error);
    assert_eq!(report.results[1].outcome.message, "connect to Shop first");

    // Stopping between rules: the rest are not run and not recorded.
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 2
    };
    let part = run_rules(&rules, &mut open, p.database(), "test", &stop).expect("run");
    assert!(part.cancelled);
    assert_eq!(part.results.len(), 2);

    // History: every rule's latest result, scorecards and trends.
    let db = p.database();
    let latest = store::latest(db).expect("latest");
    assert_eq!(latest.len(), 17 + 2);
    assert_eq!(latest["email-present"].status, Status::Failed);
    assert_eq!(latest["email-present"].run_id, part.run_id);
    let all = files.rules().expect("rules");
    let cards = store::scorecards(&all, &latest);
    let cust = cards
        .iter()
        .find(|c| c.asset == "warehouse:w/main/customers")
        .expect("customers card");
    assert_eq!(cust.rules, 9);
    assert_eq!(
        (
            cust.passed,
            cust.warnings,
            cust.failed,
            cust.errors,
            cust.skipped,
            cust.not_run
        ),
        (1, 1, 7, 0, 0, 0)
    );
    let score = cust.score.expect("score");
    assert!((score - 100.0 / 9.0).abs() < 1e-9, "{score}");
    let ord = cards
        .iter()
        .find(|c| c.asset == "warehouse:w/main/orders")
        .expect("orders card");
    // The custom SQL last ran as a different query (and was skipped): that
    // result is not about the rule as saved.
    assert_eq!(
        (ord.rules, ord.passed, ord.failed, ord.skipped, ord.not_run),
        (8, 2, 5, 0, 1),
        "{ord:?}"
    );
    let trend = store::trend(db, Some("warehouse:w/main/customers"), 10).expect("trend");
    assert_eq!(trend.len(), 2, "the first run and the stopped one");
    assert_eq!(
        (trend[0].passed, trend[0].warnings, trend[0].failed),
        (1, 1, 7)
    );
    assert!(trend[0].run_id < trend[1].run_id);
    let history = store::rule_history(db, "email-present", 10).expect("history");
    assert_eq!(history.len(), 2);
    assert!(history[0].run_id > history[1].run_id, "newest first");
    assert_eq!(history[0].observed, "1 of 5 rows have no email");

    // A rule saved after its last run has not been run as it is now.
    let mut edited = all
        .iter()
        .find(|r| r.id == "email-present")
        .expect("rule")
        .clone();
    edited.severity = Severity::Warning;
    files
        .save_rule(&edited, SqlDialect::Duckdb, Utc::now())
        .expect("edit");
    let all = files.rules().expect("rules");
    let cards = store::scorecards(&all, &store::latest(db).expect("latest"));
    let cust = cards
        .iter()
        .find(|c| c.asset.ends_with("customers"))
        .expect("card");
    assert_eq!((cust.failed, cust.not_run), (6, 1));

    // Removing a rule removes what this computer recorded about it.
    assert!(files.delete_rule("email-present").expect("delete"));
    assert!(!files.delete_rule("email-present").expect("again"));
    store::forget(db, "email-present").expect("forget");
    assert!(
        store::rule_history(db, "email-present", 10)
            .expect("history")
            .is_empty()
    );
}

#[test]
fn rules_are_checked_before_they_are_saved_and_kept_as_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let now = Utc::now();
    let key = "warehouse:w/main/orders";
    let refuse = |rule: Rule, why: &str| {
        let e = files
            .save_rule(&rule, SqlDialect::Duckdb, now)
            .expect_err(why);
        assert!(e.to_string().contains(why), "{why}: {e}");
    };
    let not_null = Check::NotNull {
        column: "id".into(),
    };
    refuse(
        Rule::new(key, "  ", not_null.clone()),
        "give the rule a name",
    );
    refuse(
        Rule::new("pipeline:p1", "x", not_null.clone()),
        "rules check tables",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::NotNull {
                column: String::new(),
            },
        ),
        "choose the column",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Unique {
                columns: vec!["a".into(), "A".into()],
            },
        ),
        "listed twice",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Range {
                column: "a".into(),
                min: Some("10".into()),
                max: Some("2".into()),
            },
        ),
        "above the highest",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Range {
                column: "a".into(),
                min: Some("1".into()),
                max: Some("2026-01-01".into()),
            },
        ),
        "both bounds",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Range {
                column: "a".into(),
                min: Some("1; DROP TABLE t".into()),
                max: None,
            },
        ),
        "neither a number",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Pattern {
                column: "a".into(),
                pattern: "(".into(),
            },
        ),
        "not a valid regular expression",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::References {
                columns: vec!["a".into()],
                asset: "connection:Shop/main//customers".into(),
                ref_columns: vec!["id".into()],
            },
        ),
        "same warehouse or database",
    );
    let mut with_threshold = Rule::new(
        key,
        "x",
        Check::RowCount {
            min: Some(1),
            max: None,
        },
    );
    with_threshold.threshold.max_failed = Some(3);
    refuse(with_threshold, "only to checks that count rows");
    let mut custom_share = Rule::new(
        key,
        "x",
        Check::CustomSql {
            sql: "SELECT 1".into(),
        },
    );
    custom_share.threshold.max_failed_percent = Some(5.0);
    refuse(custom_share, "a share cannot be computed");
    refuse(
        Rule::new(
            key,
            "x",
            Check::CustomSql {
                sql: "DELETE FROM orders".into(),
            },
        ),
        "only a query that reads",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::CustomSql {
                sql: "SELECT 1; DROP TABLE orders".into(),
            },
        ),
        "exactly one query",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Reconcile {
                asset: key.into(),
                tolerance_percent: 1.0,
            },
        ),
        "another one",
    );
    refuse(
        Rule::new(
            key,
            "x",
            Check::Freshness {
                column: "t".into(),
                max_age_hours: 0.0,
            },
        ),
        "age limit",
    );
    let mut missing = Rule::new(key, "x", not_null.clone());
    missing.id = "nope".into();
    refuse(missing, "there is no rule");
    assert!(
        files.rules().expect("rules").is_empty(),
        "nothing was written"
    );

    // Ids come from names, and stay unique.
    let a = files
        .save_rule(
            &Rule::new(key, "Order ids present!", not_null.clone()),
            SqlDialect::Duckdb,
            now,
        )
        .expect("a");
    let b = files
        .save_rule(
            &Rule::new(key, "Order ids present", not_null.clone()),
            SqlDialect::Duckdb,
            now,
        )
        .expect("b");
    assert_eq!(
        (a.id.as_str(), b.id.as_str()),
        ("order-ids-present", "order-ids-present-2")
    );

    // Fields and kinds from a newer version are kept, and such a rule is
    // shown but not run.
    let path = p.root().join("catalog/quality.json");
    let mut file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    file["rules"]["order-ids-present"]["owner_note"] = serde_json::json!("kept");
    file["rules"]["order-ids-present"]["check"]["sample_limit"] = serde_json::json!(50);
    file["rules"]["future"] = serde_json::json!({
        "asset": key, "name": "Python rule", "check": {"kind": "python", "code": "..."},
        "severity": "warning", "enabled": true, "updated_at": ""
    });
    std::fs::write(&path, serde_json::to_string_pretty(&file).expect("json")).expect("write");
    let rules = files.rules().expect("rules");
    let future = rules.iter().find(|r| r.id == "future").expect("future");
    assert!(
        future
            .check
            .as_ref()
            .expect_err("unknown kind")
            .contains("newer version")
    );
    assert_eq!(future.kind(), "unknown");
    let mut a2 = rules
        .iter()
        .find(|r| r.id == "order-ids-present")
        .expect("a")
        .clone();
    a2.description = "Every order has an id.".into();
    files
        .save_rule(&a2, SqlDialect::Duckdb, now)
        .expect("save again");
    let text = std::fs::read_to_string(&path).expect("read");
    let file: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(file["rules"]["order-ids-present"]["owner_note"], "kept");
    assert_eq!(
        file["rules"]["order-ids-present"]["check"]["sample_limit"],
        50
    );
    assert_eq!(file["rules"]["future"]["check"]["kind"], "python");
    assert_eq!(file["format"], "handuforge-quality");
    // It cannot be saved by this version, and a run skips it with the reason.
    let e = files
        .save_rule(future, SqlDialect::Duckdb, now)
        .expect_err("future");
    assert!(
        e.to_string().contains("cannot be saved by this version"),
        "{e}"
    );
    let mut none = Open {
        warehouse: None,
        connection: None,
    };
    let report = run_rules(
        std::slice::from_ref(future),
        &mut none,
        p.database(),
        "test",
        &|| false,
    )
    .expect("run");
    assert_eq!(report.results[0].outcome.status, Status::Skipped);

    // A file from a newer version is reported and left alone.
    let mut newer = file.clone();
    newer["version"] = serde_json::json!(99);
    std::fs::write(&path, newer.to_string()).expect("write");
    assert!(matches!(
        files.rules(),
        Err(GovernanceError::NewerFormat { .. })
    ));
    assert!(files.save_rule(&a2, SqlDialect::Duckdb, now).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        newer.to_string()
    );
    assert_eq!(KINDS.len(), 14);
}

#[test]
fn a_sqlite_connection_is_checked_through_its_connector() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let db = dir.path().join("shop.sqlite");
    let f = Fixture {
        customers: "customers".into(),
        orders: "orders".into(),
        ts: "TEXT",
        key: Box::new(|t| format!("connection:Shop/main//{t}")),
    };
    rusqlite::Connection::open(&db)
        .expect("sqlite")
        .execute_batch(&fixture_sql(&f))
        .expect("fixture");
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let policy = NetworkPolicy::new(NetworkSettings::default());
    let mut conn = hds_connectors::connect(&cfg, &Password::none(), &policy).expect("connect");
    let rules = save_rules(&files, &f, SqlDialect::Sqlite, "orders");
    let mut open = Open {
        warehouse: None,
        connection: Some((
            "Shop".into(),
            ConnectionSource {
                conn: conn.as_mut(),
                database: "main".into(),
            },
        )),
    };
    check_scenario(&p, &rules, &mut open);
}

#[test]
fn a_warehouse_table_is_reconciled_with_a_connection_table() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let wh = WarehouseStore::new(dir.path().join("warehouses"))
        .create("w")
        .expect("warehouse");
    wh.query(
        "CREATE TABLE orders AS SELECT range AS id FROM range(100)",
        1,
    )
    .expect("warehouse table");
    let db = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&db)
        .expect("sqlite")
        .execute_batch(
            "CREATE TABLE orders (id INTEGER);
             WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 96) INSERT INTO orders SELECT i FROM n;",
        )
        .expect("source");
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let mut conn = hds_connectors::connect(
        &cfg,
        &Password::none(),
        &NetworkPolicy::new(NetworkSettings::default()),
    )
    .expect("connect");
    let rule = files
        .save_rule(
            &Rule::new(
                "warehouse:w/main/orders",
                "loaded everything",
                Check::Reconcile {
                    asset: "connection:Shop/main//orders".into(),
                    tolerance_percent: 5.0,
                },
            ),
            SqlDialect::Duckdb,
            Utc::now(),
        )
        .expect("rule");
    let mut open = Open {
        warehouse: Some(WarehouseSource { warehouse: &wh }),
        connection: Some((
            "Shop".into(),
            ConnectionSource {
                conn: conn.as_mut(),
                database: "main".into(),
            },
        )),
    };
    let report = run_rules(
        std::slice::from_ref(&rule),
        &mut open,
        p.database(),
        "test",
        &|| false,
    )
    .expect("run");
    let o = &report.results[0].outcome;
    assert_eq!(o.status, Status::Passed, "{} {}", o.observed, o.message);
    assert_eq!(
        o.observed,
        "100 rows here, 97 in orders (a difference of 3.09%, tolerance 5%)"
    );
    // Without the connection open, it is an error, not a guess.
    open.connection = None;
    let report = run_rules(&[rule], &mut open, p.database(), "test", &|| false).expect("run");
    assert_eq!(report.results[0].outcome.status, Status::Error);
    assert_eq!(
        report.results[0].outcome.message,
        "orders: connect to Shop first"
    );
}

fn server_config(var: &str, driver: Driver) -> Option<(ConnectionConfig, Password)> {
    let raw = std::env::var(var).ok()?;
    let mut cfg = ConnectionConfig::new(driver);
    let mut pw = String::new();
    for kv in raw.split_whitespace() {
        if let Some((k, v)) = kv.split_once('=') {
            match k {
                "host" => cfg.host = v.into(),
                "port" => cfg.port = v.parse().ok()?,
                "user" => cfg.username = v.into(),
                "password" => pw = v.into(),
                "dbname" => cfg.database = v.into(),
                _ => {}
            }
        }
    }
    cfg.tls.mode = TlsMode::Disable;
    Some((cfg, Password::new(pw)))
}

/// With `HDS_TEST_PG`: the same counts on PostgreSQL, in a schema of its own.
#[test]
fn every_check_runs_on_postgres() {
    let Some((cfg, pw)) = server_config("HDS_TEST_PG", Driver::Postgres) else {
        eprintln!("HDS_TEST_PG not set; skipped");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let mut conn =
        hds_connectors::connect(&cfg, &pw, &NetworkPolicy::new(NetworkSettings::default()))
            .expect("connect");
    let schema = format!("hds_q_{}", std::process::id());
    let database = cfg.database.clone();
    let f = Fixture {
        customers: format!("{schema}.customers"),
        orders: format!("{schema}.orders"),
        ts: "TIMESTAMP",
        key: {
            let (db, schema) = (database.clone(), schema.clone());
            Box::new(move |t| {
                let table = t.rsplit('.').next().unwrap_or(t);
                format!("connection:Pg/{db}/{schema}/{table}")
            })
        },
    };
    conn.execute_script(
        None,
        &format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; {}",
            fixture_sql(&f)
        ),
        1,
    )
    .expect("fixture");
    let rules = save_rules(&files, &f, SqlDialect::Postgres, &f.orders);
    let mut open = Open {
        warehouse: None,
        connection: Some((
            "Pg".into(),
            ConnectionSource {
                conn: conn.as_mut(),
                database: database.clone(),
            },
        )),
    };
    check_scenario(&p, &rules, &mut open);
    drop(open);
    conn.execute_script(None, &format!("DROP SCHEMA {schema} CASCADE"), 1)
        .expect("drop");
}

/// With `HDS_TEST_MYSQL`: the same counts on MySQL or MariaDB, whose
/// strings read backslashes as escapes.
#[test]
fn every_check_runs_on_mysql() {
    let Some((cfg, pw)) = server_config("HDS_TEST_MYSQL", Driver::MySql) else {
        eprintln!("HDS_TEST_MYSQL not set; skipped");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let mut conn: Box<dyn Connector> =
        hds_connectors::connect(&cfg, &pw, &NetworkPolicy::new(NetworkSettings::default()))
            .expect("connect");
    let prefix = format!("hds_q_{}_", std::process::id());
    let database = cfg.database.clone();
    let f = Fixture {
        customers: format!("{prefix}customers"),
        orders: format!("{prefix}orders"),
        ts: "DATETIME",
        key: {
            let db = database.clone();
            Box::new(move |t| format!("connection:My/{db}//{t}"))
        },
    };
    let drop_sql = format!("DROP TABLE IF EXISTS {0}, {1}", f.customers, f.orders);
    conn.execute_script(None, &format!("{drop_sql}; {}", fixture_sql(&f)), 1)
        .expect("fixture");
    let rules = save_rules(&files, &f, SqlDialect::Mysql, &f.orders);
    // The table names carry the prefix: expected words name them.
    let mut open = Open {
        warehouse: None,
        connection: Some((
            "My".into(),
            ConnectionSource {
                conn: conn.as_mut(),
                database: database.clone(),
            },
        )),
    };
    check_scenario(&p, &rules, &mut open);
    drop(open);
    conn.execute_script(None, &drop_sql, 1).expect("drop");
}

#[test]
fn samples_hide_what_the_catalogue_flags_as_sensitive() {
    use hds_governance::catalog::{Annotation, ColumnAnnotation, Sensitivity};
    use hds_governance::quality::{MASKED, Sample, mask_sample};

    let sample = || Sample {
        columns: vec!["id".into(), "Email".into(), "copies".into()],
        rows: vec![
            vec![
                Some("1".into()),
                Some("ada@example.com".into()),
                Some("2".into()),
            ],
            vec![Some("2".into()), None, Some("3".into())],
        ],
        counted: true,
    };
    let hidden = |s: &Sample| -> Vec<Vec<Option<String>>> { s.rows.clone() };
    let m = || Some(MASKED.to_string());

    // Nothing flagged: nothing hidden.
    let mut s = sample();
    assert!(mask_sample(&mut s, None, false).is_empty());
    assert!(mask_sample(&mut s, Some(&Annotation::default()), true).is_empty());
    assert_eq!(s, sample());

    // A flagged column, matched without regard to case; NULLs stay NULL.
    let mut ann = Annotation::default();
    ann.columns.insert(
        "email".into(),
        ColumnAnnotation {
            sensitivity: vec![Sensitivity::Contact],
            ..ColumnAnnotation::default()
        },
    );
    let mut s = sample();
    assert_eq!(
        mask_sample(&mut s, Some(&ann), false),
        vec!["Email".to_string()]
    );
    assert_eq!(
        hidden(&s),
        vec![
            vec![Some("1".into()), m(), Some("2".into())],
            vec![Some("2".into()), None, Some("3".into())],
        ]
    );

    // Custom SQL can rename columns: every value is hidden.
    let mut s = sample();
    assert_eq!(mask_sample(&mut s, Some(&ann), true).len(), 3);
    assert_eq!(hidden(&s)[0], vec![m(), m(), m()]);

    // The table itself flagged: every column but the count.
    let table = Annotation {
        sensitivity: vec![Sensitivity::Personal],
        ..Annotation::default()
    };
    let mut s = sample();
    assert_eq!(
        mask_sample(&mut s, Some(&table), false),
        vec!["id".to_string(), "Email".to_string()]
    );
    assert_eq!(hidden(&s)[0], vec![m(), m(), Some("2".into())]);

    // A column of the table that happens to be called "copies" is data.
    let mut s = Sample {
        counted: false,
        ..sample()
    };
    assert_eq!(mask_sample(&mut s, Some(&table), false).len(), 3);
    assert_eq!(hidden(&s)[0], vec![m(), m(), m()]);
    let mut s = Sample {
        counted: false,
        ..sample()
    };
    let mut copies = ann.clone();
    copies
        .columns
        .insert("COPIES".into(), copies.columns["email"].clone());
    assert_eq!(
        mask_sample(&mut s, Some(&copies), false),
        vec!["Email".to_string(), "copies".to_string()]
    );
    // The count a check added stays, even with a flagged column of that name.
    let mut s = sample();
    assert_eq!(
        mask_sample(&mut s, Some(&copies), false),
        vec!["Email".to_string()]
    );
}

/// A pipeline's data-quality activity (ADR-0032): its rules are chosen by
/// table or id, checked as in the Quality view (custom SQL only once
/// approved), and recorded as started by the pipeline run.
#[test]
fn a_pipeline_checks_the_rules_it_chose_and_records_them() {
    use hds_governance::quality::pipeline::{pipeline_of, rules_for, started_by};
    use hds_governance::quality::run_for_pipeline;

    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let wh = WarehouseStore::new(dir.path().join("warehouses"))
        .create("w")
        .expect("warehouse");
    wh.query(
        "CREATE TABLE orders (id INTEGER, email VARCHAR);
         INSERT INTO orders VALUES (1, 'a@example.com'), (2, NULL), (2, 'c@example.com');
         CREATE TABLE customers (id INTEGER);
         INSERT INTO customers VALUES (1)",
        1,
    )
    .expect("fixture");
    let orders = "warehouse:w/main/orders";
    let customers = "warehouse:w/main/customers";
    let save = |r: Rule| {
        files
            .save_rule(&r, SqlDialect::Duckdb, Utc::now())
            .expect("save")
    };
    let not_null = save(Rule::new(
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
    let sql = "SELECT * FROM main.orders WHERE id < 0";
    let approved = save(Rule::new(
        orders,
        "approved sql",
        Check::CustomSql { sql: sql.into() },
    ));
    store::approve(p.database(), &approved, Utc::now()).expect("approve");
    save(Rule::new(
        orders,
        "new sql",
        Check::CustomSql {
            sql: "SELECT * FROM main.orders WHERE id > 100".into(),
        },
    ));
    let mut off = Rule::new(
        customers,
        "customers off",
        Check::RowCount {
            min: Some(5),
            max: None,
        },
    );
    off.enabled = false;
    let off = save(off);
    let mut open = Open {
        warehouse: Some(WarehouseSource { warehouse: &wh }),
        connection: None,
    };

    // Every enabled rule: each status is counted, and the run is recorded
    // as the pipeline's.
    let by = started_by("nightly", 7);
    assert_eq!(pipeline_of(&by), Some("nightly"));
    let all = run_for_pipeline(p.root(), "", &[], &mut open, &by, &|| false).expect("run");
    assert!(!all.cancelled);
    assert_eq!(
        (
            all.counts.passed,
            all.counts.warnings,
            all.counts.failed,
            all.counts.errors,
            all.counts.skipped
        ),
        (2, 1, 1, 0, 1),
        "{all:#?}"
    );
    assert_eq!(all.counts.total(), 5, "the rule turned off is not checked");
    let not_passed: Vec<(&str, Status)> = all
        .not_passed
        .iter()
        .map(|n| (n.name.as_str(), n.status))
        .collect();
    assert_eq!(
        not_passed,
        vec![
            ("email set", Status::Failed),
            ("id unique", Status::Warning),
            ("new sql", Status::Skipped)
        ]
    );
    let (recorded_by, n): (String, i64) = p
        .database()
        .query_row(
            "SELECT started_by, rules FROM quality_runs WHERE id = ?1",
            [all.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("run row");
    assert_eq!((recorded_by.as_str(), n), (by.as_str(), 5));
    let latest = store::latest(p.database()).expect("latest");
    assert_eq!(latest[&not_null.id].status, Status::Failed);
    assert_eq!(latest[&rows.id].run_id, all.run_id);

    // Chosen rules only, and stopping between rules keeps what was checked.
    let ids = vec![rows.id.clone(), unique.id.clone()];
    let some = run_for_pipeline(p.root(), orders, &ids, &mut open, &by, &|| false).expect("run");
    assert_eq!((some.counts.passed, some.counts.warnings), (1, 1));
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    let stopped = run_for_pipeline(p.root(), orders, &[], &mut open, &by, &stop).expect("run");
    assert!(stopped.cancelled);
    assert_eq!(stopped.counts.total(), 1);
    assert!(stopped.run_id > some.run_id);

    // Choices a person must fix are refused before anything is checked.
    let runs_before: i64 = p
        .database()
        .query_row("SELECT count(*) FROM quality_runs", [], |r| r.get(0))
        .expect("count");
    let refused = |asset: &str, ids: &[String]| {
        run_for_pipeline(
            p.root(),
            asset,
            ids,
            &mut Open {
                warehouse: None,
                connection: None,
            },
            &by,
            &|| false,
        )
        .expect_err("refused")
    };
    assert!(refused("", &["gone".into()]).contains("\"gone\" no longer exists"));
    assert_eq!(
        refused("warehouse:w/main/empty", &[]),
        "there are no data-quality rules about empty"
    );
    assert_eq!(refused(customers, &[]), "every chosen rule is turned off");
    assert!(refused("file:/data/a.csv", &[]).contains("not a warehouse or connection table"));
    assert_eq!(
        rules_for(p.root(), customers, std::slice::from_ref(&off.id)).expect_err("off"),
        "every chosen rule is turned off"
    );
    let runs_after: i64 = p
        .database()
        .query_row("SELECT count(*) FROM quality_runs", [], |r| r.get(0))
        .expect("count");
    assert_eq!(runs_before, runs_after);
}

/// Data-quality triggers read the runs of a project with the tables whose
/// rules broke, and which pipeline run recorded each (ADR-0032).
#[test]
fn triggers_read_recorded_runs_with_the_tables_that_broke() {
    use hds_governance::quality::ProjectQualityRuns;
    use hds_governance::quality::pipeline::started_by;
    use hds_runtime::QualityRuns;

    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let wh = WarehouseStore::new(dir.path().join("warehouses"))
        .create("w")
        .expect("warehouse");
    wh.query(
        "CREATE TABLE orders (id INTEGER, email VARCHAR);
         INSERT INTO orders VALUES (1, NULL), (1, 'b@example.com')",
        1,
    )
    .expect("fixture");
    let orders = "warehouse:w/main/orders";
    let save = |r: Rule| {
        files
            .save_rule(&r, SqlDialect::Duckdb, Utc::now())
            .expect("save")
    };
    let mut unique = Rule::new(
        orders,
        "id unique",
        Check::Unique {
            columns: vec!["id".into()],
        },
    );
    unique.severity = Severity::Warning;
    let unique = save(unique);
    save(Rule::new(
        orders,
        "email set",
        Check::NotNull {
            column: "email".into(),
        },
    ));
    let mut open = Open {
        warehouse: Some(WarehouseSource { warehouse: &wh }),
        connection: None,
    };
    let before = Utc::now() - Duration::seconds(1);
    let from_app = run_rules(
        std::slice::from_ref(&unique),
        &mut open,
        p.database(),
        "app",
        &|| false,
    )
    .expect("app run");
    let from_pipeline = hds_governance::quality::run_for_pipeline(
        p.root(),
        orders,
        &[],
        &mut open,
        &started_by("nightly", 41),
        &|| false,
    )
    .expect("pipeline run");

    let runs = ProjectQualityRuns
        .finished_since(p.root(), before, 10)
        .expect("read");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].id, from_app.run_id);
    assert_eq!(runs[0].pipeline_run, None);
    assert_eq!(
        runs[0].broken,
        vec![(orders.to_string(), "warning".to_string())]
    );
    assert_eq!(runs[1].id, from_pipeline.run_id);
    assert_eq!(runs[1].pipeline_run, Some(41));
    assert_eq!(
        runs[1].broken,
        vec![
            (orders.to_string(), "failed".to_string()),
            (orders.to_string(), "warning".to_string())
        ]
    );
    // Only runs after the watermark, and at most `limit`.
    let later = ProjectQualityRuns
        .finished_since(p.root(), runs[0].finished_at, 10)
        .expect("read");
    assert!(later.iter().all(|r| r.finished_at > runs[0].finished_at));
    assert!(later.iter().all(|r| r.id != from_app.run_id));
    assert_eq!(
        ProjectQualityRuns
            .finished_since(p.root(), before, 1)
            .expect("read")
            .len(),
        1
    );

    // A project this version has not upgraded is reported, not changed.
    p.database()
        .pragma_update(None, "user_version", 3)
        .expect("older");
    let e = ProjectQualityRuns
        .finished_since(p.root(), before, 10)
        .expect_err("older");
    assert!(e.contains("open it in the application once"), "{e}");
}

/// An approval belongs to this computer and this project's place: a
/// `metadata.sqlite` copied with a project (or committed by someone else)
/// arrives with no approval that counts.
#[test]
fn approvals_do_not_travel_with_a_copied_project_database() {
    let dir = tempfile::tempdir().expect("tmp");
    let here = dir.path().join("here.sqlite");
    let make = |path: &std::path::Path| {
        let db = rusqlite::Connection::open(path).expect("open");
        db.execute_batch(
            "CREATE TABLE quality_approvals (rule_id TEXT PRIMARY KEY, sql_sha256 TEXT NOT NULL, \
             approved_at TEXT NOT NULL)",
        )
        .expect("table");
        db
    };
    let sql = "SELECT * FROM orders WHERE amount < 0";
    let custom = |id: &str, sql: &str| {
        let mut r = Rule::new(
            "warehouse:w/main/orders",
            "r",
            Check::CustomSql { sql: sql.into() },
        );
        r.id = id.into();
        r
    };
    let db = make(&here);
    store::approve(&db, &custom("r1", sql), Utc::now()).expect("approve");
    assert!(store::is_approved(&db, &custom("r1", sql)).expect("read"));
    assert!(!store::is_approved(&db, &custom("r1", "SELECT 1")).expect("read"));
    assert!(!store::is_approved(&db, &custom("r2", sql)).expect("read"));
    drop(db);

    // The same file in another place: the mark does not match there.
    let copy = dir.path().join("copied.sqlite");
    std::fs::copy(&here, &copy).expect("copy");
    let copied = rusqlite::Connection::open(&copy).expect("open copy");
    assert!(!store::is_approved(&copied, &custom("r1", sql)).expect("read"));

    // An unkeyed SHA-256 of the SQL (what an earlier version stored, and
    // what anyone can compute) is not an approval either.
    use sha2::Digest;
    let plain = hex::encode(sha2::Sha256::digest(sql.as_bytes()));
    copied
        .execute(
            "UPDATE quality_approvals SET sql_sha256 = ?1 WHERE rule_id = 'r1'",
            [plain],
        )
        .expect("forge");
    assert!(!store::is_approved(&copied, &custom("r1", sql)).expect("read"));
}

/// A stand-in for the Python kernel: answers as `check(df)` would, and
/// records what it was asked to run.
struct FakePython {
    ran: Vec<(String, String)>,
    answer: Result<PythonFound, String>,
}

impl Sources for FakePython {
    fn source(&mut self, _loc: &Location) -> Result<&mut dyn QualitySource, String> {
        Err("Python rules read no SQL source".into())
    }

    fn python(&mut self, loc: &Location, code: &str) -> Result<PythonFound, String> {
        self.ran.push((loc.table().to_string(), code.to_string()));
        self.answer.clone()
    }
}

/// ADR-0048: Python rules are kept like other rules, run only once their
/// code is approved here (and again only as approved), count rows against
/// the whole table so a share threshold applies, and check warehouse tables
/// only.
#[test]
fn python_rules_run_only_as_approved_and_count_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let db = p.database();
    let asset = "warehouse:sales/main/orders";
    let code = "def check(df):\n    return df[df.amount < 0]\n";
    let now = Utc::now();

    // Saving checks the code and the table.
    let save = |asset: &str, code: &str, change: &dyn Fn(&mut Rule)| {
        let mut r = Rule::new(
            asset,
            "no negative amounts (Python)",
            Check::CustomPython { code: code.into() },
        );
        change(&mut r);
        files.save_rule(&r, SqlDialect::Duckdb, now)
    };
    assert!(save(asset, "", &|_| {}).is_err(), "empty code");
    assert!(save(asset, "print('hi')", &|_| {}).is_err(), "no check(df)");
    assert!(
        save("connection:Shop/main//orders", code, &|_| {}).is_err(),
        "warehouse tables only"
    );
    let rule = save(asset, code, &|r| {
        r.threshold.max_failed_percent = Some(30.0);
    })
    .expect("save");
    assert_eq!(rule.kind(), "custom_python");
    assert_eq!(files.rules().expect("rules")[0].check, rule.check);

    let mut py = FakePython {
        ran: vec![],
        answer: Ok(PythonFound {
            checked: 4,
            failed: 1,
            sample: Some(Sample {
                columns: vec!["id".into(), "amount".into()],
                rows: vec![vec![Some("3".into()), Some("-5.0".into())]],
                counted: false,
            }),
        }),
    };
    // Not approved here: not run.
    let first =
        run_rules(std::slice::from_ref(&rule), &mut py, db, "test", &|| false).expect("run");
    let o = &first.results[0].outcome;
    assert_eq!(o.status, Status::Skipped);
    assert!(
        o.message.contains("Python has not been approved"),
        "{}",
        o.message
    );
    assert!(py.ran.is_empty(), "nothing ran");

    // Approved: run, 1 of 4 rows is within 30%.
    store::approve(db, &rule, now).expect("approve");
    let second =
        run_rules(std::slice::from_ref(&rule), &mut py, db, "test", &|| false).expect("run");
    let o = &second.results[0].outcome;
    assert_eq!(
        (o.status, o.checked, o.failed),
        (Status::Passed, Some(4), Some(1)),
        "{}",
        o.message
    );
    assert_eq!(
        o.observed,
        "check(df) found 1 of 4 rows that break the rule"
    );
    assert_eq!(py.ran, vec![("orders".to_string(), code.to_string())]);

    // Without a threshold the same answer fails, with its sample.
    let mut strict = rule.clone();
    strict.threshold = Threshold::default();
    let strict = files
        .save_rule(&strict, SqlDialect::Duckdb, now)
        .expect("save");
    let third = run_rules(std::slice::from_ref(&strict), &mut py, db, "test", &|| {
        false
    })
    .expect("run");
    let o = &third.results[0].outcome;
    assert_eq!(o.status, Status::Failed);
    assert_eq!(o.sample.as_ref().expect("sample").rows.len(), 1);

    // Code changed after approval (a pull, say): not run.
    let mut changed = strict.clone();
    changed.check = Ok(Check::CustomPython {
        code: format!("{code}# changed\n"),
    });
    let fourth = run_rules(&[changed], &mut py, db, "test", &|| false).expect("run");
    assert_eq!(fourth.results[0].outcome.status, Status::Skipped);
    assert_eq!(py.ran.len(), 2);

    // An error in the code is the rule's error, not the run's.
    py.answer = Err("check(df) failed: NameError: name 'x' is not defined".into());
    let fifth = run_rules(std::slice::from_ref(&strict), &mut py, db, "test", &|| {
        false
    })
    .expect("run");
    let o = &fifth.results[0].outcome;
    assert_eq!(o.status, Status::Error);
    assert!(o.message.contains("NameError"), "{}", o.message);
}

/// F24: an approval is for the check as it was reviewed: its kind, its
/// table and its code. The same text approved as read-only SQL is not an
/// approval of Python code (a polyglot that is both), and an approval does
/// not follow the rule to another table.
#[test]
fn an_approval_binds_the_kind_and_the_table_of_the_check() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, _files) = project(&dir);
    let db = p.database();
    let text = "--1;\"\"\"\nSELECT * FROM orders WHERE amount < 0\n--\"\"\";print('x')";
    let mut sql_rule = Rule::new(
        "warehouse:sales/main/orders",
        "neg",
        Check::CustomSql { sql: text.into() },
    );
    sql_rule.id = "neg".into();
    store::approve(db, &sql_rule, Utc::now()).expect("approve");
    assert!(
        store::approved_rules(db, std::slice::from_ref(&sql_rule))
            .expect("read")
            .contains("neg")
    );

    let mut as_python = sql_rule.clone();
    as_python.check = Ok(Check::CustomPython { code: text.into() });
    assert!(
        store::approved_rules(db, std::slice::from_ref(&as_python))
            .expect("read")
            .is_empty(),
        "approved SQL is not approved Python"
    );
    let mut elsewhere = sql_rule.clone();
    elsewhere.asset = "warehouse:finance/main/orders".into();
    assert!(
        store::approved_rules(db, std::slice::from_ref(&elsewhere))
            .expect("read")
            .is_empty(),
        "an approval does not follow the rule to another table"
    );

    // F38: Approve approves only the rule as it was reviewed.
    let reviewed = |kind, asset, code| store::Reviewed { kind, asset, code };
    let shown = reviewed("custom_sql", sql_rule.asset.as_str(), text);
    for (rule, why) in [(&as_python, "another kind"), (&elsewhere, "another table")] {
        let e = store::approve_reviewed(db, rule, shown, Utc::now()).expect_err(why);
        assert!(
            e.to_string()
                .contains("changed in the project since it was shown"),
            "{e}"
        );
    }
    let mut changed = sql_rule.clone();
    changed.check = Ok(Check::CustomSql {
        sql: "SELECT * FROM orders".into(),
    });
    assert!(store::approve_reviewed(db, &changed, shown, Utc::now()).is_err());
    assert!(!store::is_approved(db, &changed).expect("read"));
    store::approve_reviewed(
        db,
        &as_python,
        reviewed("custom_python", as_python.asset.as_str(), text),
        Utc::now(),
    )
    .expect("approve as shown");
    assert!(store::is_approved(db, &as_python).expect("read"));
    assert!(
        !store::is_approved(db, &sql_rule).expect("read"),
        "one approval per rule: now for the Python"
    );
    let not_custom = Rule::new(
        "warehouse:sales/main/orders",
        "n",
        Check::NotNull {
            column: "id".into(),
        },
    );
    assert!(store::approve(db, &not_custom, Utc::now()).is_err());
}

/// Approvals made by earlier versions (`v2:`, an HMAC of the place, the
/// rule id and the text only) are not accepted: the rule is approved once
/// more (F24), never silently trusted for another kind or table.
#[test]
fn approvals_of_earlier_versions_ask_once_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (p, _files) = project(&dir);
    let db = p.database();
    let mut rule = Rule::new(
        "warehouse:sales/main/orders",
        "neg",
        Check::CustomSql {
            sql: "SELECT 1".into(),
        },
    );
    rule.id = "neg".into();
    db.execute(
        "INSERT INTO quality_approvals (rule_id, sql_sha256, approved_at) VALUES ('neg', ?1, '2026-12-01T00:00:00Z')",
        ["v2:".to_string() + &"0".repeat(64)],
    )
    .expect("old approval");
    assert!(!store::is_approved(db, &rule).expect("read"));
    store::approve(db, &rule, Utc::now()).expect("approve");
    assert!(store::is_approved(db, &rule).expect("read"));
}

/// F64: data-quality triggers act only on runs this computer recorded. Runs
/// written into the project database by anyone else (a `metadata.sqlite`
/// from a pull or a shared folder), or recorded runs whose times, origin or
/// results were changed afterwards, are not acted on.
#[test]
fn triggers_ignore_quality_runs_this_computer_did_not_record() {
    use hds_governance::quality::ProjectQualityRuns;
    use hds_runtime::QualityRuns;

    let dir = tempfile::tempdir().expect("tempdir");
    let (p, files) = project(&dir);
    let wh = WarehouseStore::new(dir.path().join("warehouses"))
        .create("w")
        .expect("warehouse");
    wh.query(
        "CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1), (1)",
        1,
    )
    .expect("fixture");
    let orders = "warehouse:w/main/orders";
    let unique = files
        .save_rule(
            &Rule::new(
                orders,
                "id unique",
                Check::Unique {
                    columns: vec!["id".into()],
                },
            ),
            SqlDialect::Duckdb,
            Utc::now(),
        )
        .expect("save");
    let mut open = Open {
        warehouse: Some(WarehouseSource { warehouse: &wh }),
        connection: None,
    };
    let before = Utc::now() - Duration::seconds(1);
    let real = run_rules(
        std::slice::from_ref(&unique),
        &mut open,
        p.database(),
        "app",
        &|| false,
    )
    .expect("run");

    // Forged runs: one failing run per id, inside any window wanted.
    let db = p.database();
    let soon = (Utc::now() + Duration::seconds(5)).to_rfc3339();
    for id in 1000..1005 {
        db.execute(
            "INSERT INTO quality_runs (id, started_at, finished_at, started_by, rules) \
             VALUES (?1, ?2, ?2, '', 1)",
            rusqlite::params![id, soon],
        )
        .expect("forge run");
        db.execute(
            "INSERT INTO quality_results (run_id, rule_id, asset, kind, severity, status, at) \
             VALUES (?1, 'x', ?2, 'unique', 'failure', 'failed', ?3)",
            rusqlite::params![id, orders, soon],
        )
        .expect("forge result");
    }
    // Some even carry a mark, made without this computer's key.
    db.execute(
        "UPDATE quality_runs SET mark = 'v1:' || lower(hex(randomblob(32))) WHERE id >= 1003",
        [],
    )
    .expect("forge marks");
    let runs = ProjectQualityRuns
        .finished_since(p.root(), before, 100)
        .expect("read");
    assert_eq!(
        runs.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![real.run_id],
        "only the run recorded here"
    );
    // Forged rows do not crowd the recorded run out of a small limit.
    db.execute(
        "UPDATE quality_runs SET finished_at = ?1 WHERE id >= 1000",
        [(before + Duration::milliseconds(1)).to_rfc3339()],
    )
    .expect("forge earlier");
    let one = ProjectQualityRuns
        .finished_since(p.root(), before, 1)
        .expect("read");
    assert_eq!(
        one.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![real.run_id]
    );

    // A recorded run whose origin is changed afterwards is not acted on.
    db.execute(
        "UPDATE quality_runs SET started_by = 'pipeline:7:nightly' WHERE id = ?1",
        [real.run_id],
    )
    .expect("tamper");
    assert!(
        ProjectQualityRuns
            .finished_since(p.root(), before, 100)
            .expect("read")
            .is_empty()
    );
}
