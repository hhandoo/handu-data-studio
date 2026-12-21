//! Python data-quality rules (ADR-0048) through the bridge, with a real app
//! state and a real Python kernel: saved and approved here, run against a
//! warehouse table, with their failing rows. Needs `HDS_TEST_PYTHON` (a
//! Python with ipykernel, pyarrow and pandas); skipped otherwise. (A
//! separate test binary, so the app state is this test's alone.)

use hds_bridge::api::notebooks as nb;
use hds_bridge::api::quality::{self as q, QualityRuleDto};
use hds_bridge::api::{app, projects, warehouse as wh};

fn python_rule(asset: &str, code: &str) -> QualityRuleDto {
    QualityRuleDto {
        id: String::new(),
        asset: asset.into(),
        name: "No negative amounts".into(),
        description: String::new(),
        kind: "custom_python".into(),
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
        code: code.into(),
        severity: "failure".into(),
        max_failed: None,
        max_failed_percent: None,
        enabled: true,
        updated_at: String::new(),
        approved: false,
        last: None,
    }
}

#[test]
fn python_rules_run_in_a_kernel_against_a_warehouse_table() {
    let Some(py) = std::env::var("HDS_TEST_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        eprintln!("skipped: set HDS_TEST_PYTHON to a Python with ipykernel, pyarrow and pandas");
        return;
    };
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    projects::create_project(dir.path().display().to_string(), "Q".into()).expect("project");
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "orders".into(),
        "SELECT * FROM (VALUES (1, 5.0), (2, -20.0), (3, 30.0)) t(id, amount)".into(),
    )
    .expect("orders");
    let asset = "warehouse:sales/main/orders";
    let code = "def check(df):\n    return df[df.amount < 0]\n";

    // Without Python set up, the rule says so.
    let saved = q::quality_save_rule(python_rule(asset, code)).expect("save");
    assert!(saved.approved, "saved here, so approved here");
    let run = q::quality_run(None, vec![]).expect("run");
    assert_eq!(run.results[0].result.status, "error");
    assert!(
        run.results[0].result.message.contains("Python"),
        "{}",
        run.results[0].result.message
    );

    nb::python_set_interpreter(Some(py)).expect("python");
    let run = q::quality_run(None, vec![]).expect("run");
    let r = &run.results[0].result;
    assert_eq!(r.status, "failed", "{}", r.message);
    assert_eq!((r.checked, r.failed), (Some(3), Some(1)));
    assert_eq!(
        r.observed,
        "check(df) found 1 of 3 rows that break the rule"
    );
    let sample = run.results[0].sample.as_ref().expect("sample");
    assert_eq!(
        sample.rows,
        vec![vec![Some("2".into()), Some("-20.0".into())]]
    );

    // Python rules are for warehouse tables.
    assert!(q::quality_save_rule(python_rule("connection:Shop/main//orders", code)).is_err());
}
