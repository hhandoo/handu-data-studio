//! Schedules through the bridge: a real app state, a project with a recipe
//! and a pipeline, a trigger pinned to the published version, runs started
//! by the scheduler loop (also after the project was closed), and the
//! history that links occurrences to runs. (A separate test binary, so the
//! app state is this test's alone.)

use std::time::{Duration, Instant};

use hds_bridge::api::{app, pipelines, prep, projects, scheduler as sch};
use serde_json::json;

/// Approve what a schedule of the pipeline would run unasked, as the person
/// does when the app asks before saving it (security scan F37, C3, C15).
fn approve_schedule(pipeline_id: &str, source_commit: &str) {
    let items =
        sch::scheduler_review_pipeline(pipeline_id.into(), source_commit.into()).expect("review");
    pipelines::approve_pipeline_activities(items.into_iter().map(|i| i.fingerprint).collect())
        .expect("approve");
}

#[track_caller]
fn wait_for_runs(trigger: &str, n: usize) -> Vec<sch::OccurrenceDto> {
    let start = Instant::now();
    loop {
        let h = sch::scheduler_history(trigger.into(), 50).expect("history");
        let done = h
            .iter()
            .filter(|o| {
                matches!(
                    o.request_state.as_deref(),
                    Some("succeeded" | "failed" | "cancelled")
                )
            })
            .count();
        if done >= n {
            return h;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the runs did not finish: {:?}",
            h.iter()
                .map(|o| (&o.reason, &o.request_state, &o.run_message))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn triggers_run_pinned_pipelines_from_the_scheduler_loop() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    let summary = projects::create_project(dir.path().display().to_string(), "Sched".into())
        .expect("project");

    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount\n1,10\n2,20\n3,30\n").expect("csv");
    let source = prep::new_recipe_source(csv.display().to_string(), None).expect("source");
    let recipe: serde_json::Value =
        serde_json::from_str(&prep::create_recipe("Orders".into(), source).expect("recipe"))
            .expect("json");

    let created = pipelines::create_pipeline("Hourly".into()).expect("create");
    let mut p: serde_json::Value = serde_json::from_str(&created).expect("json");
    let pid = p["id"].as_str().expect("id").to_string();
    let out_recipe = dir.path().join("orders-out.csv");
    let out_copy = dir.path().join("numbers.csv");
    p["activities"] = json!([
        { "id": "copy", "name": "Copy", "type": "copy", "sql": "SELECT range AS n FROM range(10)",
          "dest": out_copy.display().to_string(), "format": "csv", "overwrite": true },
        { "id": "recipe", "name": "Recipe", "type": "run_recipe", "recipe_id": recipe["id"],
          "dest": out_recipe.display().to_string(), "format": "csv", "overwrite": true }
    ]);
    pipelines::save_pipeline(p.to_string()).expect("save");

    // Editing helpers.
    assert!(sch::scheduler_timezones()
        .iter()
        .any(|z| z == "Europe/Berlin"));
    assert!(sch::scheduler_save_trigger(
        None,
        "Bad".into(),
        "{}".into(),
        true,
        pid.clone(),
        1,
        String::new()
    )
    .is_err());
    let hourly = json!({
        "schedule": { "type": "interval", "every_secs": 3600, "anchor": "2026-01-01T00:00:00Z" },
        "missed": { "policy": "skip" }
    })
    .to_string();
    let preview = sch::scheduler_preview(hourly.clone(), 3).expect("preview");
    assert_eq!(preview.len(), 3);
    let bad_cron =
        json!({ "schedule": { "type": "cron", "expression": "61 * * * *", "timezone": "UTC" } })
            .to_string();
    assert!(sch::scheduler_preview(bad_cron, 3).is_err());

    // Saving asks first: the Local DuckDB copy and the files outside the
    // project need approval.
    let e = sch::scheduler_save_trigger(
        None,
        "Hourly load".into(),
        hourly.clone(),
        true,
        pid.clone(),
        1,
        String::new(),
    )
    .expect_err("not approved");
    assert!(
        e.to_string()
            .contains("approve what the pipeline does before scheduling it"),
        "{e}"
    );
    assert!(sch::scheduler_triggers().expect("triggers").is_empty());
    approve_schedule(&pid, "");
    let id = sch::scheduler_save_trigger(
        None,
        "Hourly load".into(),
        hourly.clone(),
        true,
        pid.clone(),
        1,
        String::new(),
    )
    .expect("save trigger");
    let listed = sch::scheduler_triggers().expect("triggers");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].pipeline_version, Some(1));
    assert_eq!(
        listed[0].project_path.as_deref(),
        Some(summary.path.as_str())
    );
    assert!(listed[0].next_run.is_some());

    let status = sch::scheduler_start().expect("start");
    assert!(status.running);
    assert!(!status.local_timezone.is_empty());

    sch::scheduler_run_now(id.clone()).expect("run now");
    let h = wait_for_runs(&id, 1);
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert_eq!(h[0].reason, "run now, by you");
    assert_eq!(
        std::fs::read_to_string(&out_recipe)
            .expect("recipe out")
            .lines()
            .count(),
        4
    );
    let runs = pipelines::pipeline_runs(pid.clone(), 5).expect("runs");
    assert_eq!(runs[0].started_by, "run now: Hourly load");

    // Event triggers: a second pipeline follows the first one's runs, and a
    // third waits for files in a folder.
    let follow = |name: &str, dest: &std::path::Path| -> String {
        let mut q: serde_json::Value =
            serde_json::from_str(&pipelines::create_pipeline(name.into()).expect("create"))
                .expect("json");
        q["activities"] = json!([
            { "id": "copy", "name": "Copy", "type": "copy", "sql": "SELECT 42 AS answer",
              "dest": dest.display().to_string(), "format": "csv", "overwrite": true }
        ]);
        pipelines::save_pipeline(q.to_string()).expect("save");
        q["id"].as_str().expect("id").to_string()
    };
    let after_out = dir.path().join("after.csv");
    let after_pid = follow("After", &after_out);
    let on_finish = json!({ "schedule": { "type": "pipeline_finished", "pipeline_id": pid,
        "on": "succeeded", "include_manual": true } })
    .to_string();
    // A pipeline cannot follow itself.
    assert!(sch::scheduler_save_trigger(
        None,
        "Loop".into(),
        on_finish.clone(),
        true,
        pid.clone(),
        1,
        String::new()
    )
    .is_err());
    approve_schedule(&after_pid, "");
    let after = sch::scheduler_save_trigger(
        None,
        "After load".into(),
        on_finish,
        true,
        after_pid,
        1,
        String::new(),
    )
    .expect("save after");
    // A debug run of the first pipeline counts (include_manual) and wakes the scheduler.
    // It is approved on its own: the schedule approved the pipeline with its
    // recipe pinned, which is a different definition.
    let review = pipelines::pipeline_run_review(p.to_string()).expect("review");
    assert_eq!(
        review
            .iter()
            .map(|i| i.activity_id.as_str())
            .collect::<Vec<_>>(),
        ["recipe"]
    );
    pipelines::approve_pipeline_activities(review.into_iter().map(|i| i.fingerprint).collect())
        .expect("approve");
    pipelines::start_pipeline_run(p.to_string(), None).expect("debug run");
    let h = wait_for_runs(&after, 1);
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert!(
        h[0].reason
            .contains("of the pipeline it waits for succeeded"),
        "{}",
        h[0].reason
    );
    assert!(after_out.exists());

    let inbox = dir.path().join("inbox");
    std::fs::create_dir(&inbox).expect("inbox");
    std::fs::write(inbox.join("before.csv"), "x\n").expect("before");
    let inbox_out = dir.path().join("inbox-out.csv");
    let inbox_pid = follow("Inbox", &inbox_out);
    let on_file = json!({ "schedule": { "type": "file_arrival",
        "folder": inbox.display().to_string(), "pattern": "*.csv", "stable_secs": 0 } })
    .to_string();
    approve_schedule(&inbox_pid, "");
    let watcher = sch::scheduler_save_trigger(
        None,
        "Inbox".into(),
        on_file,
        true,
        inbox_pid,
        1,
        String::new(),
    )
    .expect("save watcher");
    // The file already there is noted, not run.
    let start = Instant::now();
    while sch::scheduler_history(watcher.clone(), 10)
        .expect("history")
        .is_empty()
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the folder was not looked at"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let h = sch::scheduler_history(watcher.clone(), 10).expect("history");
    assert_eq!(h[0].decision, "skipped");
    // Written under a name the pattern does not match, then renamed, so the
    // file appears whole: with `stable_secs: 0` a file created empty and then
    // written can count as arriving twice (0 bytes, then 2), and the second
    // run would still be running when the first one is checked.
    std::fs::write(inbox.join("new.part"), "y\n").expect("new");
    std::fs::rename(inbox.join("new.part"), inbox.join("new.csv")).expect("rename");
    let h = wait_for_runs(&watcher, 1);
    assert_eq!(h[0].reason, "new.csv arrived (2 bytes)");
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert!(inbox_out.exists());
    sch::scheduler_delete_trigger(after).expect("delete");
    sch::scheduler_delete_trigger(watcher).expect("delete");

    // With the project closed, the trigger still runs its pinned version and
    // reads the recipe from the project it was saved in.
    projects::close_project().expect("close");
    std::fs::remove_file(&out_recipe).expect("rm");
    sch::scheduler_run_now(id.clone()).expect("run now");
    let h = wait_for_runs(&id, 2);
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert!(out_recipe.exists());
    assert!(sch::scheduler_status().expect("status").leader);

    // Turning it off and removing it.
    sch::scheduler_set_enabled(id.clone(), false).expect("off");
    assert!(sch::scheduler_triggers().expect("triggers")[0]
        .next_run
        .is_none());
    sch::scheduler_delete_trigger(id.clone()).expect("delete");
    assert!(sch::scheduler_triggers().expect("triggers").is_empty());
    assert_eq!(
        sch::scheduler_history(id.clone(), 10)
            .expect("history")
            .len(),
        2,
        "history is kept"
    );
    assert!(sch::scheduler_events(Some(id.clone()), 10)
        .expect("events")
        .iter()
        .any(|e| e.kind == "removed"));

    sch::scheduler_stop().expect("stop");
    assert!(!sch::scheduler_status().expect("status").running);
}
