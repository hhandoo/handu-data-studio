//! Approving custom data-quality code through the bridge (F38, C8): only
//! what the person reviewed is approved, and turning a rule on or off
//! approves nothing. (A separate test binary, so the app state is this
//! test's alone.)

use hds_bridge::api::quality::{self as q, QualityRuleDto};
use hds_bridge::api::{app, projects, warehouse as wh};

fn rule(asset: &str, name: &str, sql: &str) -> QualityRuleDto {
    QualityRuleDto {
        id: String::new(),
        asset: asset.into(),
        name: name.into(),
        description: String::new(),
        kind: "custom_sql".into(),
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
        sql: sql.into(),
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

fn now(id: &str) -> QualityRuleDto {
    q::quality_rules(None)
        .expect("rules")
        .into_iter()
        .find(|r| r.id == id)
        .expect("rule")
}

#[test]
fn only_reviewed_code_is_approved() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    projects::create_project(dir.path().display().to_string(), "DQ".into()).expect("project");
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "orders".into(),
        "SELECT * FROM (VALUES (1, 5.0), (2, -1.0)) t(id, amount)".into(),
    )
    .expect("table");
    let orders = "warehouse:sales/main/orders";
    let first = "SELECT * FROM main.orders WHERE amount < 0";
    let saved = q::quality_save_rule(rule(orders, "negative", first)).expect("save");
    assert!(saved.approved, "written here, so reviewed");
    let file = dir
        .path()
        .join("DQ.hdw")
        .join("catalog")
        .join("quality.json");
    let text = std::fs::read_to_string(&file).expect("rules file");
    let pulled = "SELECT * FROM main.orders WHERE amount < 1";
    let later = "SELECT * FROM main.orders WHERE amount < 2";

    // A collaborator's change arrives; the person opens it for review.
    std::fs::write(&file, text.replace(first, pulled)).expect("pull");
    let shown = now(&saved.id);
    assert!(!shown.approved);
    assert_eq!(shown.sql, pulled);

    // Another change arrives before Approve is clicked: what is on disk now
    // was never shown, so it is not approved.
    std::fs::write(&file, text.replace(first, later)).expect("second pull");
    let e = q::quality_approve(shown).err().expect("refused");
    assert!(
        e.to_string()
            .contains("changed in the project since it was shown"),
        "{e}"
    );
    assert!(!now(&saved.id).approved, "unreviewed code was approved");

    // Approving what is shown works once it is what is on disk.
    let shown = now(&saved.id);
    assert!(q::quality_approve(shown).expect("approve").approved);

    // C8: turning the rule off and on approves nothing.
    std::fs::write(&file, text.replace(first, pulled)).expect("third pull");
    assert!(!now(&saved.id).approved);
    let off = q::quality_set_enabled(saved.id.clone(), false).expect("off");
    assert!(!off.enabled && !off.approved);
    let on = q::quality_set_enabled(saved.id.clone(), true).expect("on");
    assert!(
        on.enabled && !on.approved,
        "turning a rule on is not a review"
    );
    assert_eq!(on.sql, pulled, "only the switch changed");
    let run = q::quality_run(None, vec![saved.id.clone()]).expect("run");
    assert_eq!(run.results[0].result.status, "skipped");
    assert!(q::quality_set_enabled("nope".into(), true).is_err());
}
