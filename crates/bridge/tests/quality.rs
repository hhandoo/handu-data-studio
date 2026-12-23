//! Data quality through the bridge, with a real app state: rules about a
//! warehouse table and a SQLite connection table, run, recorded, scored,
//! with sensitive sample values hidden. (A separate test binary, so the app
//! state is this test's alone.)

use std::path::Path;

use hds_bridge::api::catalog::{self as cat, CatalogAnnotationDto, CatalogColumnNoteDto};
use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};
use hds_bridge::api::quality::{self as q, QualityRuleDto, QualityRunDto};
use hds_bridge::api::{app, projects, warehouse as wh};

fn failure<T>(r: anyhow::Result<T>) -> anyhow::Error {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn rule(asset: &str, name: &str, kind: &str) -> QualityRuleDto {
    QualityRuleDto {
        id: String::new(),
        asset: asset.into(),
        name: name.into(),
        description: String::new(),
        kind: kind.into(),
        unreadable: None,
        column: String::new(),
        columns: vec![],
        value_type: String::new(),
        min: None,
        max: None,
        values: vec![],
        pattern: String::new(),
        ref_asset: String::new(),
        ref_columns: vec![],
        max_age_hours: 0.0,
        expected_columns: vec![],
        allow_extra: false,
        tolerance_percent: 0.0,
        sql: String::new(),
        code: String::new(),
        severity: "failure".into(),
        max_failed: None,
        max_failed_percent: None,
        enabled: true,
        updated_at: String::new(),
        approved: false,
        last: None,
    }
}

fn save_sqlite(name: &str, file: &Path) -> String {
    conns::save_connection(SaveConnectionRequest {
        id: None,
        name: name.into(),
        folder_id: None,
        settings: ConnectionSettingsDto {
            driver: "sqlite".into(),
            host: String::new(),
            port: 0,
            database: String::new(),
            username: String::new(),
            file_path: file.display().to_string(),
            tls_mode: TlsModeDto::Disable,
            ca_cert_path: String::new(),
            client_cert_path: String::new(),
            client_key_path: String::new(),
            read_only: true,
            connect_timeout_secs: 15,
            query_timeout_secs: 0,
        },
        color: None,
        favorite: false,
        tags: vec![],
        description: String::new(),
        password_action: PasswordAction::Keep,
        password: None,
        password_store: "os".into(),
    })
    .expect("save connection")
    .id
}

fn by_name<'a>(run: &'a QualityRunDto, name: &str) -> &'a q::QualityRunResultDto {
    run.results
        .iter()
        .find(|r| r.rule_name == name)
        .unwrap_or_else(|| panic!("no result for {name}"))
}

#[test]
fn quality_rules_run_on_warehouses_and_open_connections() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");

    // Without a project there are no rules.
    let e = failure(q::quality_rules(None));
    assert!(e.to_string().contains("open or create a project"), "{e}");

    projects::create_project(dir.path().display().to_string(), "DQ".into()).expect("project");
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "customers".into(),
        "SELECT * FROM (VALUES (1, 'ada@example.com', 'NL'), (2, NULL, 'DE'), \
         (3, 'cy@example.com', 'ZZ')) t(id, email, country)"
            .into(),
    )
    .expect("table");
    let customers = "warehouse:sales/main/customers";

    // The email column is flagged as sensitive in the catalogue.
    cat::catalog_save_annotation(
        customers.into(),
        CatalogAnnotationDto {
            description: String::new(),
            owner: String::new(),
            classification: None,
            tags: vec![],
            sensitivity: vec![],
            terms: vec![],
            retention_days: None,
            retention_note: String::new(),
            updated_at: String::new(),
            columns: vec![CatalogColumnNoteDto {
                column: "email".into(),
                description: String::new(),
                sensitivity: vec!["contact".into()],
                tags: vec![],
                terms: vec![],
            }],
        },
    )
    .expect("annotate");

    // Rules are checked when saved.
    let mut bad = rule(customers, "no column", "not_null");
    let e = failure(q::quality_save_rule(bad));
    assert!(e.to_string().contains("choose the column"), "{e}");
    bad = rule(customers, "bad count", "row_count");
    bad.min = Some("many".into());
    let e = failure(q::quality_save_rule(bad));
    assert!(e.to_string().contains("whole number"), "{e}");
    bad = rule(customers, "bad sql", "custom_sql");
    bad.sql = "DELETE FROM customers".into();
    let e = failure(q::quality_save_rule(bad));
    assert!(e.to_string().contains("only a query that reads"), "{e}");

    let mut not_null = rule(customers, "email present", "not_null");
    not_null.column = "email".into();
    let saved = q::quality_save_rule(not_null).expect("save");
    assert_eq!(saved.id, "email-present");
    assert!(saved.last.is_none());
    let mut allowed = rule(customers, "known countries", "allowed_values");
    allowed.column = "country".into();
    allowed.values = vec!["NL".into(), "DE".into(), "FR".into()];
    allowed.severity = "warning".into();
    q::quality_save_rule(allowed).expect("save");
    let mut custom = rule(customers, "example addresses only", "custom_sql");
    custom.sql = "SELECT * FROM main.customers WHERE email NOT LIKE '%@example.com'".into();
    let custom = q::quality_save_rule(custom).expect("save");
    assert!(custom.approved, "saving custom SQL here approves it");
    let mut count = rule(customers, "three customers", "row_count");
    count.min = Some("3".into());
    count.max = Some("3".into());
    q::quality_save_rule(count).expect("save");

    let run = q::quality_run(Some(customers.into()), vec![]).expect("run");
    assert!(run.run_id > 0 && !run.cancelled);
    assert_eq!(run.results.len(), 4);
    let r = by_name(&run, "email present");
    assert_eq!(r.result.status, "failed");
    assert_eq!((r.result.checked, r.result.failed), (Some(3), Some(1)));
    // The failing row is shown, its email hidden (it is NULL here, so it
    // stays NULL) and listed as hidden.
    let sample = r.sample.as_ref().expect("sample");
    assert_eq!(sample.columns, vec!["id", "email", "country"]);
    assert_eq!(sample.masked, vec!["email".to_string()]);
    assert_eq!(
        sample.rows,
        vec![vec![Some("2".to_string()), None, Some("DE".to_string())]]
    );
    let r = by_name(&run, "known countries");
    assert_eq!(r.result.status, "warning");
    assert_eq!(r.result.failed, Some(1));
    assert_eq!(
        by_name(&run, "example addresses only").result.status,
        "passed"
    );
    assert_eq!(by_name(&run, "three customers").result.status, "passed");

    // A query whose rows carry the flagged column: every value is hidden.
    let mut leak = rule(customers, "any email", "custom_sql");
    leak.sql = "SELECT email AS e FROM main.customers WHERE email IS NOT NULL".into();
    leak.max_failed = Some(5);
    let leak = q::quality_save_rule(leak).expect("save");
    let mut strict = q::quality_rules(Some(customers.into()))
        .expect("rules")
        .into_iter()
        .find(|r| r.id == leak.id)
        .expect("rule");
    strict.max_failed = None;
    q::quality_save_rule(strict).expect("save");
    let run = q::quality_run(None, vec![leak.id.clone()]).expect("run");
    let r = by_name(&run, "any email");
    assert_eq!(r.result.status, "failed");
    let sample = r.sample.as_ref().expect("sample");
    assert_eq!(sample.masked, vec!["e".to_string()]);
    assert!(sample
        .rows
        .iter()
        .all(|row| row[0].as_deref() == Some(hds_governance::quality::MASKED)));

    // Results are kept with each rule, and in a scorecard and a trend.
    let rules = q::quality_rules(Some(customers.into())).expect("rules");
    assert_eq!(rules.len(), 5);
    assert!(rules.iter().all(|r| r.last.is_some()));
    let cards = q::quality_scorecards().expect("cards");
    assert_eq!(cards.len(), 1);
    let c = &cards[0];
    assert_eq!(c.name, "customers");
    assert_eq!(
        (c.rules, c.passed, c.warnings, c.failed, c.not_run),
        (5, 2, 1, 2, 0)
    );
    assert!((c.score.expect("score") - 40.0).abs() < 1e-9);
    let trend = q::quality_trend(Some(customers.into()), 10).expect("trend");
    assert_eq!(trend.len(), 2);
    assert_eq!(
        (trend[0].passed, trend[0].warnings, trend[0].failed),
        (2, 1, 1)
    );
    let history = q::quality_history("email-present".into(), 10).expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].observed, "1 of 3 rows have no email");

    // Custom SQL changed in the file (say, by a pull) needs approving again.
    let file = dir
        .path()
        .join("DQ.hdw")
        .join("catalog")
        .join("quality.json");
    let text = std::fs::read_to_string(&file).expect("rules file");
    assert!(
        !text.contains("approved"),
        "approvals stay on this computer"
    );
    std::fs::write(
        &file,
        text.replace("NOT LIKE '%@example.com'", "NOT LIKE '%@example.org'"),
    )
    .expect("edit");
    let shown = q::quality_rules(None)
        .expect("rules")
        .into_iter()
        .find(|r| r.id == custom.id)
        .expect("rule");
    assert!(!shown.approved);
    assert!(shown.last.is_none(), "the result was about the old query");
    let run = q::quality_run(None, vec![custom.id.clone()]).expect("run");
    let r = by_name(&run, "example addresses only");
    assert_eq!(r.result.status, "skipped");
    assert!(r.result.message.contains("approve"), "{}", r.result.message);
    assert!(q::quality_approve(shown).expect("approve").approved);
    let run = q::quality_run(None, vec![custom.id.clone()]).expect("run");
    assert_eq!(
        by_name(&run, "example addresses only").result.status,
        "failed"
    );
    let not_custom = q::quality_rules(None)
        .expect("rules")
        .into_iter()
        .find(|r| r.id == "email-present")
        .expect("rule");
    let e = failure(q::quality_approve(not_custom));
    assert!(e.to_string().contains("only custom SQL"), "{e}");

    // A connection table is checked through the open session only.
    let db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&db).expect("sqlite");
        c.execute_batch(
            "CREATE TABLE orders (id INTEGER, customer_id INTEGER, total REAL);
             INSERT INTO orders VALUES (1, 1, 10), (2, 1, 20), (2, 3, 30);",
        )
        .expect("schema");
    }
    let shop = save_sqlite("Shop", &db);
    let orders = "connection:Shop/main//orders";
    let mut unique = rule(orders, "order ids", "unique");
    unique.columns = vec!["id".into()];
    q::quality_save_rule(unique).expect("save");
    let run = q::quality_run(Some(orders.into()), vec![]).expect("run");
    let r = by_name(&run, "order ids");
    assert_eq!(r.result.status, "error");
    assert!(
        r.result.message.contains("connect to Shop first"),
        "{}",
        r.result.message
    );
    conns::connect(shop.clone(), None, false, "os".into()).expect("connect");
    let run = q::quality_run(Some(orders.into()), vec![]).expect("run");
    let r = by_name(&run, "order ids");
    assert_eq!(r.result.status, "failed");
    assert_eq!(r.result.failed, Some(2));
    let sample = r.sample.as_ref().expect("sample");
    assert_eq!(sample.columns, vec!["id", "copies"]);
    assert!(sample.masked.is_empty());
    conns::disconnect(shop).expect("disconnect");

    // A stop asked for while nothing runs is ignored: the next run is whole.
    q::quality_cancel();
    let run = q::quality_run(None, vec![]).expect("run");
    assert!(
        !run.cancelled,
        "a stop asked for before a run does not stop it"
    );

    // Deleting a rule forgets its results here.
    q::quality_delete_rule("email-present".into()).expect("delete");
    assert!(q::quality_history("email-present".into(), 10)
        .expect("history")
        .is_empty());
    let e = failure(q::quality_delete_rule("email-present".into()));
    assert!(e.to_string().contains("there is no rule"), "{e}");
}
