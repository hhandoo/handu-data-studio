//! A schedule pinned to a Git commit (ADR-0049): it runs the pipeline as
//! the commit holds it, not as the working folder holds it, and says which
//! commit it runs. (A separate test binary, so the app state is its own.)

use std::time::{Duration, Instant};

use hds_bridge::api::{app, git, pipelines, projects, scheduler as sch};
use serde_json::json;

/// Approve what a schedule of the pipeline would run unasked, as the person
/// does when the app asks before saving it (security scan F37, C3, C15).
fn approve_schedule(pipeline_id: &str, source_commit: &str) {
    let items =
        sch::scheduler_review_pipeline(pipeline_id.into(), source_commit.into()).expect("review");
    pipelines::approve_pipeline_activities(items.into_iter().map(|i| i.fingerprint).collect())
        .expect("approve");
}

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
            "the runs did not finish"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_schedule_runs_the_pipeline_its_commit_holds() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    projects::create_project(dir.path().display().to_string(), "Pinned".into()).expect("project");

    let created = pipelines::create_pipeline("Nightly".into()).expect("create");
    let mut p: serde_json::Value = serde_json::from_str(&created).expect("json");
    let pid = p["id"].as_str().expect("id").to_string();
    let out = dir.path().join("out.csv");
    let copy = |sql: &str| {
        json!([{ "id": "copy", "name": "Copy", "type": "copy", "sql": sql,
                 "dest": out.display().to_string(), "format": "csv", "overwrite": true }])
    };
    p["activities"] = copy("SELECT 'committed' AS v");
    pipelines::save_pipeline(p.to_string()).expect("save");

    let daily = json!({
        "schedule": { "type": "interval", "every_secs": 86400, "anchor": "2026-01-01T00:00:00Z" },
        "missed": { "policy": "skip" }
    })
    .to_string();

    // Without version control there is no commit to pin to.
    let e = sch::scheduler_save_trigger(
        None,
        "Nightly".into(),
        daily.clone(),
        true,
        pid.clone(),
        1,
        "HEAD".into(),
    )
    .expect_err("no repository");
    assert!(e.to_string().contains("not under version control"), "{e}");

    git::git_init(String::new()).expect("git init");
    git::git_set_identity("Ada".into(), "ada@example.com".into()).expect("identity");
    git::git_stage_all().expect("stage");
    let c = git::git_commit("Nightly pipeline".into(), false)
        .expect("commit")
        .commit
        .expect("made");

    // Uncommitted work changes the pipeline.
    p["activities"] = copy("SELECT 'working copy' AS v");
    pipelines::save_pipeline(p.to_string()).expect("save");

    let e = sch::scheduler_save_trigger(
        None,
        "Nightly".into(),
        daily.clone(),
        true,
        pid.clone(),
        1,
        "nope".into(),
    )
    .expect_err("unknown commit");
    assert!(e.to_string().contains("no commit nope"), "{e}");

    approve_schedule(&pid, &c.short_id);
    let pinned = sch::scheduler_save_trigger(
        None,
        "Nightly".into(),
        daily.clone(),
        true,
        pid.clone(),
        1,
        c.short_id.clone(),
    )
    .expect("pinned to the commit");
    approve_schedule(&pid, "");
    let working = sch::scheduler_save_trigger(
        None,
        "Working".into(),
        daily,
        true,
        pid.clone(),
        1,
        String::new(),
    )
    .expect("working");
    let listed = sch::scheduler_triggers().expect("triggers");
    let get = |id: &str| listed.iter().find(|t| t.id == id).expect("listed");
    assert_eq!(get(&pinned).source_commit, c.id);
    assert_eq!(get(&working).source_commit, "");
    assert_ne!(
        get(&pinned).pipeline_version,
        get(&working).pipeline_version
    );

    sch::scheduler_start().expect("scheduler");
    sch::scheduler_run_now(pinned.clone()).expect("run now");
    let h = wait_for_runs(&pinned, 1);
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert!(std::fs::read_to_string(&out)
        .expect("out")
        .contains("committed"));

    sch::scheduler_run_now(working.clone()).expect("run now");
    let h = wait_for_runs(&working, 1);
    assert_eq!(
        h[0].run_status.as_deref(),
        Some("succeeded"),
        "{:?}",
        h[0].run_message
    );
    assert!(std::fs::read_to_string(&out)
        .expect("out")
        .contains("working copy"));
    sch::scheduler_stop().expect("stop");
}
