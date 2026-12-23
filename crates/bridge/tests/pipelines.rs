//! Debug runs through the bridge: a real app state in a temporary data
//! directory, a project, Local DuckDB activities, a recipe, a failure branch
//! and the recorded history. (A separate test binary, so the app state is
//! this test's alone.)

use std::time::{Duration, Instant};

use hds_bridge::api::{app, pipelines, prep, projects};
use serde_json::json;

fn wait_for_end(pipeline_id: &str, run_id: i64) -> pipelines::PipelineRunDto {
    let start = Instant::now();
    loop {
        let run = pipelines::pipeline_runs(pipeline_id.into(), 20)
            .expect("runs")
            .into_iter()
            .find(|r| r.id == run_id)
            .expect("the run is listed");
        if run.status != "running" {
            return run;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the run did not finish"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Approve what a run of `json` needs approved, as the person does when the
/// app asks; the ids of the activities listed.
fn approve(json: &str) -> Vec<String> {
    let items = pipelines::pipeline_run_review(json.to_string()).expect("review");
    let ids = items.iter().map(|i| i.activity_id.clone()).collect();
    pipelines::approve_pipeline_activities(items.into_iter().map(|i| i.fingerprint).collect())
        .expect("approve");
    ids
}

#[test]
fn debug_runs_execute_local_activities_and_record_history() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    assert!(
        pipelines::list_pipelines().is_err(),
        "pipelines need a project"
    );
    projects::create_project(dir.path().display().to_string(), "Runs".into()).expect("project");

    // A recipe the pipeline runs.
    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount\n1,10\n2,20\n3,30\n").expect("csv");
    let source = prep::new_recipe_source(csv.display().to_string(), None).expect("source");
    let recipe: serde_json::Value =
        serde_json::from_str(&prep::create_recipe("Orders".into(), source).expect("recipe"))
            .expect("json");

    let created = pipelines::create_pipeline("Nightly".into()).expect("create");
    let mut p: serde_json::Value = serde_json::from_str(&created).expect("json");
    let id = p["id"].as_str().expect("id").to_string();
    let out_csv = dir.path().join("big.csv");
    let out_recipe = dir.path().join("orders-out.csv");
    p["activities"] = json!([
        { "id": "make", "name": "Make", "type": "sql",
          "sql": "CREATE TABLE t AS SELECT range AS n FROM range(1000)" },
        { "id": "copy", "name": "Copy", "type": "copy", "sql": "SELECT * FROM t WHERE n % 2 = 0",
          "dest": out_csv.display().to_string(), "format": "csv",
          "depends_on": [{ "activity": "make" }] },
        { "id": "recipe", "name": "Recipe", "type": "run_recipe", "recipe_id": recipe["id"],
          "dest": out_recipe.display().to_string(), "format": "csv" },
        { "id": "broken", "name": "Broken", "type": "sql", "sql": "SELECT * FROM no_such_table",
          "depends_on": [{ "activity": "copy" }] },
        { "id": "handler", "name": "Handler", "type": "wait", "seconds": 0,
          "depends_on": [{ "activity": "broken", "condition": "failed" }] }
    ]);
    let json = p.to_string();
    assert!(pipelines::validate_pipeline(json.clone())
        .expect("validate")
        .is_empty());
    pipelines::save_pipeline(json.clone()).expect("save");
    assert_eq!(pipelines::list_pipelines().expect("list")[0].activities, 5);

    // Local DuckDB SQL and files outside the project run only once
    // approved (security scan F37, C3, C15).
    let refused = pipelines::start_pipeline_run(json.clone(), None).expect("start");
    let run = wait_for_end(&id, refused);
    assert_eq!(run.status, "failed");
    let attempts = pipelines::pipeline_run_attempts(refused).expect("attempts");
    let make = attempts
        .iter()
        .find(|x| x.activity_id == "make")
        .expect("make");
    assert!(
        make.message.contains("was not approved"),
        "{}",
        make.message
    );
    assert!(!out_csv.exists() && !out_recipe.exists());
    assert_eq!(approve(&json), ["make", "copy", "recipe", "broken"]);
    assert!(
        approve(&json).is_empty(),
        "approved activities are not listed again"
    );

    let run_id = pipelines::start_pipeline_run(json.clone(), None).expect("start");
    let run = wait_for_end(&id, run_id);
    assert_eq!(run.status, "succeeded", "{}", run.message);
    assert_eq!(run.version, 1);
    let attempts = pipelines::pipeline_run_attempts(run_id).expect("attempts");
    let by = |a: &str| attempts.iter().find(|x| x.activity_id == a).expect(a);
    assert_eq!(by("make").status, "succeeded");
    assert_eq!(by("copy").status, "succeeded");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&by("copy").output_json).expect("json")["rows"],
        json!(500)
    );
    assert_eq!(
        std::fs::read_to_string(&out_csv)
            .expect("csv")
            .lines()
            .count(),
        501
    );
    assert_eq!(by("recipe").status, "succeeded", "{}", by("recipe").message);
    assert_eq!(
        std::fs::read_to_string(&out_recipe)
            .expect("csv")
            .lines()
            .count(),
        4
    );
    assert_eq!(by("broken").status, "failed");
    assert!(
        by("broken").message.contains("no_such_table"),
        "{}",
        by("broken").message
    );
    assert_eq!(by("handler").status, "succeeded");

    // Running again: the copy refuses to replace its file, nothing is published twice.
    let again = pipelines::start_pipeline_run(json.clone(), None).expect("start");
    let run = wait_for_end(&id, again);
    assert_eq!(run.status, "failed");
    assert_eq!(run.version, 1, "an unchanged pipeline keeps its version");
    assert!(run.message.starts_with("copy: "), "{}", run.message);
    assert!(run.message.contains("already exists"), "{}", run.message);

    // Resume after allowing the copy to replace its file: make is reused.
    p["activities"][1]["overwrite"] = json!(true);
    assert_eq!(
        approve(&p.to_string()),
        ["copy"],
        "a changed activity is asked about again"
    );
    let resumed = pipelines::start_pipeline_run(p.to_string(), Some(again)).expect("resume");
    let run = wait_for_end(&id, resumed);
    assert_eq!(run.version, 2);
    assert_eq!(run.resumed_from, Some(again));
    let attempts = pipelines::pipeline_run_attempts(resumed).expect("attempts");
    let make = attempts
        .iter()
        .find(|x| x.activity_id == "make")
        .expect("make");
    assert_eq!(make.status, "reused");
    // The reused CREATE TABLE did not run in this run's fresh session, so the
    // copy now fails: resuming reuses outputs, not session state.
    let copy = attempts
        .iter()
        .find(|x| x.activity_id == "copy")
        .expect("copy");
    assert_eq!(copy.status, "failed");
    assert_eq!(run.status, "failed");

    // Cancelling a long wait.
    p["activities"] = json!([{ "id": "sleep", "name": "Sleep", "type": "wait", "seconds": 600 }]);
    let long = pipelines::start_pipeline_run(p.to_string(), None).expect("start");
    std::thread::sleep(Duration::from_millis(200));
    pipelines::cancel_pipeline_run(long).expect("cancel");
    let run = wait_for_end(&id, long);
    assert_eq!(run.status, "cancelled");

    assert_eq!(
        pipelines::pipeline_runs(id.clone(), 2).expect("runs").len(),
        2
    );
    pipelines::delete_pipeline(id).expect("delete");
    assert!(pipelines::list_pipelines().expect("list").is_empty());
}
