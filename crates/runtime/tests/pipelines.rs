//! Behaviour of the pipeline executor and run store.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use chrono::{TimeZone, Utc};
use hds_runtime::*;
use hds_scheduler::ManualClock;
use parking_lot::Mutex;
use serde_json::json;

type Behaviour =
    dyn Fn(&Activity, &ActivityContext) -> Result<serde_json::Value, String> + Send + Sync;

struct Host(Box<Behaviour>);

impl ActivityHost for Host {
    fn run(&self, a: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String> {
        (self.0)(a, ctx)
    }
}

fn host(
    f: impl Fn(&Activity, &ActivityContext) -> Result<serde_json::Value, String> + Send + Sync + 'static,
) -> Arc<Host> {
    Arc::new(Host(Box::new(f)))
}

/// Records the waits it was asked for and returns at once.
#[derive(Default)]
struct FakeSleeper(Mutex<Vec<Duration>>);

impl Sleeper for FakeSleeper {
    fn sleep(&self, d: Duration, cancel: &CancelToken) -> bool {
        self.0.lock().push(d);
        !cancel.is_cancelled()
    }
}

#[derive(Default)]
struct Events(Mutex<Vec<RunEvent>>);

impl RunObserver for Events {
    fn event(&self, e: &RunEvent) {
        self.0.lock().push(e.clone());
    }
}

fn sql(id: &str) -> Activity {
    Activity::new(
        id,
        ActivityKind::Sql {
            connection_id: String::new(),
            database: String::new(),
            sql: "SELECT 1".into(),
        },
    )
}

fn pipeline(activities: Vec<Activity>) -> Pipeline {
    let mut p = Pipeline::new("p1", "Nightly");
    p.activities = activities;
    p
}

fn run(p: &Pipeline, h: Arc<Host>) -> RunOutcome {
    execute(
        p,
        h,
        Arc::new(FakeSleeper::default()),
        Arc::new(NoObserver),
        &CancelToken::new(),
        RunOptions::default(),
    )
    .expect("valid pipeline")
}

fn status(o: &RunOutcome, id: &str) -> ActivityStatus {
    o.activities[id].status
}

#[test]
fn validation_reports_every_problem() {
    let mut p = pipeline(vec![
        sql("a").after("missing", Condition::Succeeded),
        sql("a"),
        sql("b").after("b", Condition::Succeeded),
        sql("c").after("d", Condition::Succeeded),
        sql("d").after("c", Condition::Failed),
        Activity::new(
            "e",
            ActivityKind::SetVariable {
                variable: "nope".into(),
                value: json!(1),
            },
        ),
        Activity::new(
            "g",
            ActivityKind::Copy {
                connection_id: "c1".into(),
                database: String::new(),
                sql: "SELECT 1".into(),
                dest: "/out/a.parquet".into(),
                format: "parquet".into(),
                overwrite: false,
            },
        ),
        Activity::new(
            "f",
            ActivityKind::Copy {
                connection_id: String::new(),
                database: String::new(),
                sql: " ".into(),
                dest: String::new(),
                format: "xlsx".into(),
                overwrite: false,
            },
        ),
    ]);
    p.activities[2].timeout_secs = Some(0);
    p.activities[3].retry = RetryPolicy {
        count: 1000,
        backoff: 0.5,
        ..Default::default()
    };
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    for expected in [
        "a: depends on \"missing\", which does not exist",
        "a: another activity has the same id",
        "b: an activity cannot depend on itself",
        "b: a timeout must be at least one second",
        "c: at most 100 retries are allowed",
        "c: the retry backoff must be 1 or more",
        "e: there is no variable \"nope\"",
        "f: the query is empty",
        "f: choose a file to write",
        "f: \"xlsx\" is not a file format (csv, jsonl or parquet)",
        "g: Parquet is available for copies on Local DuckDB; choose CSV or JSON Lines for a connection",
        "c: the dependencies form a loop: c → d → c",
    ] {
        assert!(
            issues.contains(&expected.to_string()),
            "missing {expected:?} in {issues:#?}"
        );
    }
    assert!(
        execute(
            &p,
            host(|_, _| Ok(json!(null))),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
            RunOptions::default(),
        )
        .is_err()
    );
    assert_eq!(
        validate(&Pipeline::new("p", "P"))
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec!["the pipeline has no activities".to_string()]
    );
}

#[test]
fn documents_round_trip_and_newer_formats_are_refused() {
    let mut a = sql("load").after("extract", Condition::Completed);
    a.retry = RetryPolicy {
        count: 2,
        interval_secs: 30,
        backoff: 2.0,
        max_interval_secs: 0,
    };
    a.timeout_secs = Some(600);
    let p = pipeline(vec![sql("extract"), a]);
    let json = serde_json::to_string(&p).expect("json");
    assert!(json.contains("\"type\":\"sql\""), "{json}");
    assert!(json.contains("\"condition\":\"completed\""), "{json}");
    assert_eq!(Pipeline::from_json(&json).expect("parse"), p);
    let newer = json.replace("\"format\":1", "\"format\":2");
    assert!(
        Pipeline::from_json(&newer)
            .expect_err("newer")
            .contains("format 2")
    );
}

fn quality(id: &str, asset: &str, rule_ids: &[&str], fail_on: FailOn) -> Activity {
    Activity::new(
        id,
        ActivityKind::DataQuality {
            asset: asset.into(),
            rule_ids: rule_ids.iter().map(|s| (*s).to_string()).collect(),
            fail_on,
        },
    )
}

#[test]
fn data_quality_activities_round_trip_validate_and_reach_the_host() {
    // Defaults are left out of the document and read back.
    let all = quality("check", "", &[], FailOn::Failure);
    let json = serde_json::to_value(&all).expect("json");
    assert_eq!(
        json,
        json!({ "id": "check", "name": "check", "type": "data_quality" })
    );
    assert_eq!(all.kind.type_name(), "data_quality");
    let one = quality(
        "orders",
        "warehouse:sales/main/orders",
        &["r1", "r2"],
        FailOn::Warning,
    );
    let text = serde_json::to_string(&one).expect("json");
    assert!(text.contains("\"fail_on\":\"warning\""), "{text}");
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("parse"), one);

    let p = pipeline(vec![
        quality("a", "file:/data/orders.csv", &[], FailOn::Failure),
        quality(
            "b",
            " warehouse:sales/main/orders",
            &["r1", "r1", " "],
            FailOn::Failure,
        ),
        all.clone(),
        one.clone(),
    ]);
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    assert_eq!(
        issues,
        vec![
            "a: rules check warehouse or connection tables; choose one of those",
            "b: the table key has spaces around it",
            "b: rules check warehouse or connection tables; choose one of those",
            "b: the rule \"r1\" is chosen more than once",
            "b: a chosen rule has no id",
        ]
    );

    // The host runs it, told which pipeline it belongs to; a failed check
    // routes to the activity that handles it.
    let p = pipeline(vec![one, sql("fix").after("orders", Condition::Failed)]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let out = run(
        &p,
        host(move |a, ctx| {
            s.lock().push((a.id.clone(), ctx.pipeline_id.clone()));
            match &a.kind {
                ActivityKind::DataQuality { .. } => Err("1 of 2 rules failed".into()),
                _ => Ok(json!(null)),
            }
        }),
    );
    assert_eq!(out.status, RunStatus::Succeeded, "the failure was handled");
    assert_eq!(status(&out, "orders"), ActivityStatus::Failed);
    assert_eq!(out.activities["orders"].message, "1 of 2 rules failed");
    assert_eq!(status(&out, "fix"), ActivityStatus::Succeeded);
    assert_eq!(
        *seen.lock(),
        vec![
            ("orders".to_string(), "p1".to_string()),
            ("fix".to_string(), "p1".to_string())
        ]
    );
}

fn notebook(id: &str, path: &str, parameters: serde_json::Value) -> Activity {
    let serde_json::Value::Object(parameters) = parameters else {
        panic!("an object")
    };
    Activity::new(
        id,
        ActivityKind::Notebook {
            notebook: path.into(),
            parameters,
            notebook_fingerprint: String::new(),
        },
    )
}

#[test]
fn notebook_activities_round_trip_validate_and_reach_the_host() {
    let plain = notebook("nb", "notebooks/daily.ipynb", json!({}));
    assert_eq!(
        serde_json::to_value(&plain).expect("json"),
        json!({ "id": "nb", "name": "nb", "type": "notebook", "notebook": "notebooks/daily.ipynb" })
    );
    assert_eq!(plain.kind.type_name(), "notebook");
    let with = notebook(
        "nb2",
        "notebooks/sub/x.ipynb",
        json!({"day": "2026-12-20", "n": 3}),
    );
    let text = serde_json::to_string(&with).expect("json");
    assert_eq!(
        serde_json::from_str::<Activity>(&text).expect("parse"),
        with
    );

    let p = pipeline(vec![
        notebook("a", "", json!({})),
        notebook("b", "notebooks/../secrets.ipynb", json!({})),
        notebook("c", "/abs/notebooks/x.ipynb", json!({})),
        notebook("d", "notebooks/.history/x.ipynb", json!({})),
        notebook("e", "notebooks/x.py", json!({" ": 1})),
        notebook("f", "notebooks\\x.ipynb", json!({})),
        plain.clone(),
        with,
    ]);
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    let bad = "choose a notebook of the project (notebooks/….ipynb)";
    assert_eq!(
        issues,
        vec![
            format!("a: {bad}"),
            format!("b: {bad}"),
            format!("c: {bad}"),
            format!("d: {bad}"),
            format!("e: {bad}"),
            "e: a parameter has no name".to_string(),
            format!("f: {bad}"),
        ]
    );

    let p = pipeline(vec![plain]);
    let out = run(
        &p,
        host(|a, _| match &a.kind {
            ActivityKind::Notebook { notebook, .. } => Ok(json!({ "ran": notebook })),
            _ => Err("not a notebook".into()),
        }),
    );
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(status(&out, "nb"), ActivityStatus::Succeeded);
}

fn test_if(id: &str, reference: &str, op: CompareOp, value: serde_json::Value) -> Activity {
    Activity::new(
        id,
        ActivityKind::If {
            reference: reference.into(),
            op,
            value,
        },
    )
}

#[test]
fn if_activities_choose_a_branch() {
    let check = test_if(
        "enough",
        "activities.load.output.rows",
        CompareOp::Ge,
        json!(100),
    );
    assert_eq!(
        serde_json::to_value(&check).expect("json"),
        json!({"id": "enough", "name": "enough", "type": "if",
               "reference": "activities.load.output.rows", "op": "ge", "value": 100})
    );
    let text =
        serde_json::to_string(&check.clone().after("load", Condition::Succeeded)).expect("json");
    assert_eq!(
        serde_json::from_str::<Activity>(&text).expect("parse"),
        check.clone().after("load", Condition::Succeeded)
    );

    let branches = |rows: i64| {
        let p = pipeline(vec![
            sql("load"),
            check.clone().after("load", Condition::Succeeded),
            sql("publish").after("enough", Condition::True),
            sql("alert").after("enough", Condition::False),
            sql("after_publish").after("publish", Condition::Succeeded),
        ]);
        run(
            &p,
            host(move |a, _| {
                Ok(if a.id == "load" {
                    json!({ "rows": rows })
                } else {
                    json!(null)
                })
            }),
        )
    };
    let out = branches(250);
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(out.activities["enough"].output, json!({"result": true}));
    assert_eq!(status(&out, "publish"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "after_publish"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "alert"), ActivityStatus::Skipped);
    assert_eq!(
        out.activities["alert"].message,
        "\"enough\" found its test true, and this activity runs when it is false"
    );
    let out = branches(3);
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(status(&out, "publish"), ActivityStatus::Skipped);
    assert_eq!(status(&out, "after_publish"), ActivityStatus::Skipped);
    assert_eq!(status(&out, "alert"), ActivityStatus::Succeeded);

    // Variables are tested too; a value that cannot be compared fails the
    // run instead of choosing a branch.
    let mut p = pipeline(vec![
        test_if("is_full", "variables.mode", CompareOp::Eq, json!("full")),
        sql("full").after("is_full", Condition::True),
        test_if("bad", "variables.mode", CompareOp::Gt, json!(3)),
        sql("never").after("bad", Condition::True),
    ]);
    p.variables.insert("mode".into(), json!("full"));
    let out = run(&p, host(|_, _| Ok(json!(null))));
    assert_eq!(status(&out, "full"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "bad"), ActivityStatus::Failed);
    assert_eq!(status(&out, "never"), ActivityStatus::Skipped);
    assert_eq!(out.status, RunStatus::Failed);
    assert!(
        out.message
            .starts_with("bad: a text and a number cannot be ordered"),
        "{}",
        out.message
    );

    // What validation refuses.
    let p = pipeline(vec![
        sql("load"),
        test_if("a", "rows", CompareOp::Eq, json!(1)),
        test_if("b", "variables.nope", CompareOp::Eq, json!(1)),
        test_if("c", "activities.load.output.rows", CompareOp::Eq, json!(1)),
        test_if("d", "activities.load.output", CompareOp::Empty, json!(1))
            .after("load", Condition::Succeeded),
        sql("e").after("load", Condition::True),
    ]);
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    assert_eq!(
        issues,
        vec![
            "a: \"rows\" is not a reference: use variables.<name> or activities.<id>.output",
            "b: there is no variable \"nope\"",
            "c: tests the output of \"load\", which this activity does not depend on",
            "d: \"is empty\" and \"is not empty\" take no value",
            "e: runs when \"load\" is true or false, but that is not an If activity",
        ]
    );
}

/// A host that runs SQL activities and holds other pipelines.
struct Library {
    pipelines: BTreeMap<String, Pipeline>,
    ran: Mutex<Vec<(String, BTreeMap<String, serde_json::Value>)>>,
}

impl ActivityHost for Library {
    fn run(&self, a: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String> {
        let mut ran = self.ran.lock();
        ran.push((a.id.clone(), ctx.variables.clone()));
        if a.id.starts_with("broken") || ctx.variables.get("table") == Some(&json!("locked_table"))
        {
            return Err("the table is locked".into());
        }
        if a.id.starts_with("count") {
            // How many times a counting step has run so far.
            let n = ran.iter().filter(|(id, _)| id.starts_with("count")).count();
            return Ok(json!({ "count": n }));
        }
        Ok(json!(null))
    }

    fn pipeline(&self, id: &str) -> Result<Pipeline, String> {
        self.pipelines
            .get(id)
            .cloned()
            .ok_or_else(|| format!("pipeline {id}: no such file"))
    }
}

fn call(id: &str, child: &str, parameters: serde_json::Value) -> Activity {
    let serde_json::Value::Object(parameters) = parameters else {
        panic!("an object")
    };
    Activity::new(
        id,
        ActivityKind::ExecutePipeline {
            pipeline_id: child.into(),
            parameters,
            pinned: None,
        },
    )
}

fn named(id: &str, activities: Vec<Activity>) -> Pipeline {
    let mut p = Pipeline::new(id, id);
    p.activities = activities;
    p
}

#[test]
fn execute_pipeline_runs_a_child_with_parameters() {
    let mut load = named(
        "load",
        vec![
            sql("extract"),
            sql("save").after("extract", Condition::Succeeded),
        ],
    );
    load.variables.insert("day".into(), json!("today"));
    let lib = Arc::new(Library {
        pipelines: BTreeMap::from([
            ("load".to_string(), load.clone()),
            (
                "fails".to_string(),
                named("fails", vec![sql("broken_step")]),
            ),
            (
                "loop_a".to_string(),
                named("loop_a", vec![call("go", "loop_b", json!({}))]),
            ),
            (
                "loop_b".to_string(),
                named("loop_b", vec![call("back", "loop_a", json!({}))]),
            ),
        ]),
        ran: Mutex::new(Vec::new()),
    });
    let go = |p: &Pipeline| {
        execute(
            p,
            lib.clone(),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
            RunOptions::default(),
        )
        .expect("valid")
    };

    // The child runs to the end with its variable set; its summary is the output.
    let parent = named(
        "nightly",
        vec![
            call("run_load", "load", json!({"day": "2026-12-20"})),
            sql("report").after("run_load", Condition::Succeeded),
        ],
    );
    let out = go(&parent);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    let summary = &out.activities["run_load"].output;
    assert_eq!(summary["status"], "succeeded");
    assert_eq!(
        summary["activities"],
        json!({"extract": "succeeded", "save": "succeeded"})
    );
    assert_eq!(summary["variables"], json!({"day": "2026-12-20"}));
    let ran = lib.ran.lock().clone();
    assert_eq!(
        ran.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(),
        ["extract", "save", "report"]
    );
    assert_eq!(ran[0].1["day"], json!("2026-12-20"));

    // A failed child fails the activity, which can be handled.
    let parent = named(
        "nightly",
        vec![
            call("run_fails", "fails", json!({})),
            sql("cleanup").after("run_fails", Condition::Failed),
        ],
    );
    let out = go(&parent);
    assert_eq!(status(&out, "run_fails"), ActivityStatus::Failed);
    assert_eq!(
        out.activities["run_fails"].message,
        "pipeline fails failed: broken_step: the table is locked"
    );
    assert_eq!(status(&out, "cleanup"), ActivityStatus::Succeeded);

    // A loop through other pipelines, an unknown variable and a missing
    // pipeline fail without running anything of the child.
    for (target, params, expected) in [
        (
            "loop_a",
            json!({}),
            "pipeline loop_a is already running in this run (nightly → loop_a → loop_b → loop_a); a pipeline cannot run itself",
        ),
        (
            "load",
            json!({"month": 12}),
            "pipeline load has no variable \"month\"",
        ),
        ("gone", json!({}), "pipeline gone: no such file"),
    ] {
        lib.ran.lock().clear();
        let out = go(&named("nightly", vec![call("c", target, params)]));
        assert_eq!(out.status, RunStatus::Failed);
        // For the loop, the innermost call reports it and each level wraps it.
        let msg = out.activities["c"].message.clone();
        assert!(msg.ends_with(expected), "{msg}");
    }

    // In a scheduled run a pinned copy is run instead of the host's current
    // file.
    let mut pinned = call("run_load", "load", json!({}));
    if let ActivityKind::ExecutePipeline { pinned: copy, .. } = &mut pinned.kind {
        *copy = Some(Box::new(named("load", vec![sql("pinned_step")])));
    }
    lib.ran.lock().clear();
    let out = execute(
        &named("nightly", vec![pinned.clone()]),
        lib.clone(),
        Arc::new(FakeSleeper::default()),
        Arc::new(NoObserver),
        &CancelToken::new(),
        RunOptions {
            scheduled: true,
            ..RunOptions::default()
        },
    )
    .expect("valid");
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(lib.ran.lock()[0].0, "pinned_step");

    // Any other run (from the editor) never runs an embedded copy that a
    // shared file could carry in place of the reviewed child file (F4).
    lib.ran.lock().clear();
    let out = go(&named("nightly", vec![pinned]));
    assert_eq!(out.status, RunStatus::Failed);
    assert!(lib.ran.lock().is_empty(), "{:?}", lib.ran.lock());
    assert!(
        out.activities["run_load"]
            .message
            .contains("only a schedule"),
        "{}",
        out.activities["run_load"].message
    );

    // Validation.
    let p = named(
        "nightly",
        vec![
            call("a", "", json!({})),
            call("b", "nightly", json!({" ": 1})),
        ],
    );
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    assert_eq!(
        issues,
        vec![
            "a: choose a pipeline to run",
            "b: a pipeline cannot run itself",
            "b: a parameter has no name",
        ]
    );
}

fn for_each(id: &str, items: &str, child: &str, parallel: u32) -> Activity {
    Activity::new(
        id,
        ActivityKind::ForEach {
            items: items.into(),
            pipeline_id: child.into(),
            item_variable: "table".into(),
            parameters: serde_json::Map::new(),
            parallel,
            pinned: None,
        },
    )
}

fn until(
    id: &str,
    child: &str,
    reference: &str,
    op: CompareOp,
    value: serde_json::Value,
) -> Activity {
    Activity::new(
        id,
        ActivityKind::Until {
            pipeline_id: child.into(),
            parameters: serde_json::Map::new(),
            reference: reference.into(),
            op,
            value,
            max_iterations: 5,
            delay_secs: 2,
            pinned: None,
        },
    )
}

#[test]
fn for_each_runs_a_child_per_item_and_until_repeats_one() {
    let mut copy_table = named("copy_table", vec![sql("copy")]);
    copy_table.variables.insert("table".into(), json!(""));
    // Counts, then marks itself done once it has counted three times.
    let mut poll = named(
        "poll",
        vec![
            sql("count"),
            test_if(
                "enough",
                "activities.count.output.count",
                CompareOp::Ge,
                json!(3),
            )
            .after("count", Condition::Succeeded),
            Activity::new(
                "mark",
                ActivityKind::SetVariable {
                    variable: "done".into(),
                    value: json!(true),
                },
            )
            .after("enough", Condition::True),
        ],
    );
    poll.variables.insert("done".into(), json!(false));
    let lib = Arc::new(Library {
        pipelines: BTreeMap::from([
            ("copy_table".to_string(), copy_table),
            ("poll".to_string(), poll),
        ]),
        ran: Mutex::new(Vec::new()),
    });
    let sleeper = Arc::new(FakeSleeper::default());
    let go = |p: &Pipeline| {
        execute(
            p,
            lib.clone(),
            sleeper.clone(),
            Arc::new(NoObserver),
            &CancelToken::new(),
            RunOptions::default(),
        )
        .expect("valid")
    };
    let tables = |p: &mut Pipeline, list: serde_json::Value| {
        p.variables.insert("tables".into(), list);
    };

    // One child run per item, in order when one runs at a time.
    let mut p = named(
        "nightly",
        vec![for_each("each", "variables.tables", "copy_table", 1)],
    );
    tables(&mut p, json!(["orders", "customers", "items"]));
    let out = go(&p);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    assert_eq!(
        out.activities["each"].output,
        json!({"pipeline": "copy_table", "items": 3, "succeeded": 3})
    );
    let seen: Vec<serde_json::Value> = lib
        .ran
        .lock()
        .iter()
        .map(|(_, v)| v["table"].clone())
        .collect();
    assert_eq!(seen, [json!("orders"), json!("customers"), json!("items")]);

    // Several at once: every item runs exactly once.
    lib.ran.lock().clear();
    let mut p = named(
        "nightly",
        vec![for_each("each", "variables.tables", "copy_table", 4)],
    );
    let many: Vec<String> = (0..20).map(|i| format!("t{i}")).collect();
    tables(&mut p, json!(many));
    let out = go(&p);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    let mut seen: Vec<String> = lib
        .ran
        .lock()
        .iter()
        .map(|(_, v)| v["table"].as_str().unwrap_or_default().to_string())
        .collect();
    seen.sort();
    let mut want = many.clone();
    want.sort();
    assert_eq!(seen, want);

    // A failed item fails the activity and no later item starts.
    lib.ran.lock().clear();
    let mut p = named(
        "nightly",
        vec![for_each("each", "variables.tables", "copy_table", 1)],
    );
    tables(&mut p, json!(["orders", "locked_table", "items"]));
    let out = go(&p);
    assert_eq!(status(&out, "each"), ActivityStatus::Failed);
    assert_eq!(
        out.activities["each"].message,
        "item 2 of 3: pipeline copy_table failed: copy: the table is locked"
    );
    assert_eq!(lib.ran.lock().len(), 2);

    // The list can come from an earlier activity's output; an empty list
    // runs nothing; a value that is not a list fails.
    for (list, expected) in [
        (
            json!([]),
            Ok(json!({"pipeline": "copy_table", "items": 0, "succeeded": 0})),
        ),
        (
            json!("orders"),
            Err("variables.tables is a text, not a list"),
        ),
        (json!(null), Err("variables.tables has no value")),
    ] {
        let mut p = named(
            "nightly",
            vec![for_each("each", "variables.tables", "copy_table", 2)],
        );
        tables(&mut p, list);
        let out = go(&p);
        match expected {
            Ok(v) => assert_eq!(out.activities["each"].output, v),
            Err(m) => assert_eq!(out.activities["each"].message, m),
        }
    }
    let p = named(
        "nightly",
        vec![
            Activity::new(
                "list",
                ActivityKind::SetVariable {
                    variable: "tables".into(),
                    value: json!(["a", "b"]),
                },
            ),
            for_each("each", "activities.list.output", "copy_table", 1)
                .after("list", Condition::Succeeded),
        ],
    );
    let mut p = p;
    tables(&mut p, json!([]));
    let out = go(&p);
    assert_eq!(out.activities["each"].output["succeeded"], json!(2));

    // Until: the child runs again, with what it ended with, until its test
    // holds; it waits between runs.
    lib.ran.lock().clear();
    let p = named(
        "nightly",
        vec![until(
            "wait_done",
            "poll",
            "variables.done",
            CompareOp::Eq,
            json!(true),
        )],
    );
    let out = go(&p);
    assert_eq!(out.status, RunStatus::Succeeded, "{}", out.message);
    assert_eq!(out.activities["wait_done"].output["iterations"], json!(3));
    assert_eq!(
        out.activities["wait_done"].output["variables"],
        json!({"done": true})
    );
    assert_eq!(
        sleeper
            .0
            .lock()
            .iter()
            .filter(|d| **d == Duration::from_secs(2))
            .count(),
        2
    );

    // A test of the child's output; one that never holds fails after the
    // last run.
    lib.ran.lock().clear();
    let p = named(
        "nightly",
        vec![until(
            "u",
            "poll",
            "activities.count.output.count",
            CompareOp::Ge,
            json!(2),
        )],
    );
    assert_eq!(go(&p).activities["u"].output["iterations"], json!(2));
    let p = named(
        "nightly",
        vec![until(
            "u",
            "poll",
            "variables.done",
            CompareOp::Eq,
            json!("never"),
        )],
    );
    let out = go(&p);
    assert_eq!(
        out.activities["u"].message,
        "the test still did not hold after 5 runs"
    );
    let p = named(
        "nightly",
        vec![until(
            "u",
            "poll",
            "variables.missing",
            CompareOp::Gt,
            json!(1),
        )],
    );
    assert_eq!(
        go(&p).activities["u"].message,
        "run 1: the reference has no value in this run"
    );

    // Validation.
    let mut bad_each = for_each("a", "variables.nope", "", 0);
    if let ActivityKind::ForEach {
        item_variable,
        parameters,
        ..
    } = &mut bad_each.kind
    {
        parameters.insert("table".into(), json!("x"));
        *item_variable = "table".into();
    }
    let mut bad_until = until("b", "nightly", "rows", CompareOp::Empty, json!(1));
    if let ActivityKind::Until { max_iterations, .. } = &mut bad_until.kind {
        *max_iterations = 0;
    }
    let p = named(
        "nightly",
        vec![
            bad_each,
            bad_until,
            for_each("c", "activities.b.output", "x", 1),
        ],
    );
    let issues: Vec<String> = validate(&p).iter().map(ToString::to_string).collect();
    assert_eq!(
        issues,
        vec![
            "a: choose a pipeline to run",
            "a: there is no variable \"nope\"",
            "a: \"table\" holds the item, so it cannot also be given a value",
            "a: between 1 and 8 items may run at once",
            "b: a pipeline cannot run itself",
            "b: \"rows\" is not a reference: use variables.<name> or activities.<id>.output",
            "b: \"is empty\" and \"is not empty\" take no value",
            "b: a loop runs between 1 and 1000 times",
            "c: goes through the output of \"b\", which this activity does not depend on",
        ]
    );

    // Documents round-trip, leaving defaults out.
    let a = for_each("each", "variables.tables", "copy_table", 1);
    let text = serde_json::to_string(&a).expect("json");
    assert!(!text.contains("parallel"), "{text}");
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), a);
    let a = until("u", "poll", "variables.done", CompareOp::Eq, json!(true));
    let text = serde_json::to_string(&a).expect("json");
    assert!(text.contains("\"type\":\"until\""), "{text}");
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), a);
}

#[test]
fn branches_run_in_parallel_up_to_the_limit() {
    // a → (b, c, d) → e
    let acts = vec![
        sql("a"),
        sql("b").after("a", Condition::Succeeded),
        sql("c").after("a", Condition::Succeeded),
        sql("d").after("a", Condition::Succeeded),
        sql("e")
            .after("b", Condition::Succeeded)
            .after("c", Condition::Succeeded)
            .after("d", Condition::Succeeded),
    ];
    for (limit, expected) in [(1u32, 1usize), (2, 2), (4, 3)] {
        let mut p = pipeline(acts.clone());
        p.max_parallel = limit;
        let now = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let (n, pk, o) = (now.clone(), peak.clone(), order.clone());
        let out = run(
            &p,
            host(move |a, _| {
                let c = n.fetch_add(1, Ordering::SeqCst) + 1;
                pk.fetch_max(c, Ordering::SeqCst);
                // The branches wait (up to a bound) until as many run at once
                // as the limit allows, so a slow runner that starts a thread
                // late cannot make them miss each other; then they stay a
                // while, so going over the limit would show.
                if ["b", "c", "d"].contains(&a.id.as_str()) {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while pk.load(Ordering::SeqCst) < expected && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
                std::thread::sleep(Duration::from_millis(60));
                o.lock().push(a.id.clone());
                n.fetch_sub(1, Ordering::SeqCst);
                Ok(json!({ "rows": 1 }))
            }),
        );
        assert_eq!(out.status, RunStatus::Succeeded);
        assert_eq!(peak.load(Ordering::SeqCst), expected, "limit {limit}");
        let order = order.lock().clone();
        assert_eq!(order.first().map(String::as_str), Some("a"));
        assert_eq!(order.last().map(String::as_str), Some("e"));
        assert_eq!(out.activities["e"].output, json!({ "rows": 1 }));
    }
}

#[test]
fn conditions_route_success_failure_and_skips() {
    let p = pipeline(vec![
        sql("load"),
        sql("publish").after("load", Condition::Succeeded),
        sql("alert").after("load", Condition::Failed),
        sql("cleanup").after("load", Condition::Completed),
        sql("note_skip").after("publish", Condition::Skipped),
        sql("after_publish").after("publish", Condition::Succeeded),
    ]);
    let out = run(
        &p,
        host(|a, _| {
            if a.id == "load" {
                Err("table is locked".into())
            } else {
                Ok(json!(null))
            }
        }),
    );
    assert_eq!(status(&out, "load"), ActivityStatus::Failed);
    assert_eq!(out.activities["load"].message, "table is locked");
    assert_eq!(status(&out, "publish"), ActivityStatus::Skipped);
    assert!(
        out.activities["publish"]
            .message
            .contains("\"load\" ended failed")
    );
    assert_eq!(status(&out, "alert"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "cleanup"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "note_skip"), ActivityStatus::Succeeded);
    assert_eq!(status(&out, "after_publish"), ActivityStatus::Skipped);
    // The failure is handled by "alert" and "cleanup", so the run succeeds.
    assert_eq!(out.status, RunStatus::Succeeded);

    // Without a handler, the run fails with the activity's message.
    let p = pipeline(vec![
        sql("load"),
        sql("publish").after("load", Condition::Succeeded),
    ]);
    let out = run(&p, host(|_, _| Err("table is locked".into())));
    assert_eq!(out.status, RunStatus::Failed);
    assert_eq!(out.message, "load: table is locked");

    // The success path skips the failure branch.
    let p = pipeline(vec![
        sql("load"),
        sql("alert").after("load", Condition::Failed),
    ]);
    let out = run(&p, host(|_, _| Ok(json!(null))));
    assert_eq!(status(&out, "alert"), ActivityStatus::Skipped);
    assert_eq!(out.status, RunStatus::Succeeded);
}

#[test]
fn retries_back_off_and_stop_at_success() {
    let mut a = sql("flaky");
    a.retry = RetryPolicy {
        count: 4,
        interval_secs: 2,
        backoff: 2.0,
        max_interval_secs: 5,
    };
    let p = pipeline(vec![a]);
    let tries = Arc::new(AtomicU32::new(0));
    let t = tries.clone();
    let sleeper = Arc::new(FakeSleeper::default());
    let events = Arc::new(Events::default());
    let out = execute(
        &p,
        host(move |_, ctx| {
            t.fetch_add(1, Ordering::SeqCst);
            if ctx.attempt < 4 {
                Err(format!("attempt {} failed", ctx.attempt))
            } else {
                Ok(json!("done"))
            }
        }),
        sleeper.clone(),
        events.clone(),
        &CancelToken::new(),
        RunOptions::default(),
    )
    .expect("valid");
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(out.activities["flaky"].attempts, 4);
    assert_eq!(tries.load(Ordering::SeqCst), 4);
    // 2 s, 4 s, then 8 s capped at 5 s.
    assert_eq!(
        *sleeper.0.lock(),
        vec![
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(5)
        ]
    );
    let finished: Vec<(u32, ActivityStatus)> = events
        .0
        .lock()
        .iter()
        .filter_map(|e| match e {
            RunEvent::AttemptFinished {
                attempt, status, ..
            } => Some((*attempt, *status)),
            _ => None,
        })
        .collect();
    assert_eq!(
        finished,
        vec![
            (1, ActivityStatus::Failed),
            (2, ActivityStatus::Failed),
            (3, ActivityStatus::Failed),
            (4, ActivityStatus::Succeeded)
        ]
    );

    // Out of retries: the last error is kept.
    let mut a = sql("broken");
    a.retry.count = 1;
    let out = run(
        &pipeline(vec![a]),
        host(|_, ctx| Err(format!("no luck {}", ctx.attempt))),
    );
    assert_eq!(out.activities["broken"].attempts, 2);
    assert_eq!(out.message, "broken: no luck 2");
}

#[test]
fn timeouts_signal_the_activity_and_are_retried() {
    let mut a = sql("slow");
    a.timeout_secs = Some(1);
    a.retry.count = 1;
    let p = pipeline(vec![a, sql("next").after("slow", Condition::Failed)]);
    let stopped = Arc::new(AtomicU32::new(0));
    let s = stopped.clone();
    let start = Instant::now();
    let out = run(
        &p,
        host(move |a, ctx| {
            if a.id == "next" {
                return Ok(json!(null));
            }
            while !ctx.cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(10));
            }
            s.fetch_add(1, Ordering::SeqCst);
            Err("stopped".into())
        }),
    );
    assert_eq!(status(&out, "slow"), ActivityStatus::TimedOut);
    assert_eq!(out.activities["slow"].attempts, 2);
    assert_eq!(out.activities["slow"].message, "timed out after 1 s");
    assert_eq!(
        stopped.load(Ordering::SeqCst),
        2,
        "each attempt saw its token cancelled"
    );
    assert_eq!(
        status(&out, "next"),
        ActivityStatus::Succeeded,
        "a timeout counts as a failure"
    );
    assert!(start.elapsed() < Duration::from_secs(5));

    // An activity that ignores the signal is given up on after the grace period.
    let mut a = sql("stuck");
    a.timeout_secs = Some(1);
    let start = Instant::now();
    let out = execute(
        &pipeline(vec![a]),
        host(|_, _| {
            std::thread::sleep(Duration::from_secs(4));
            Ok(json!(null))
        }),
        Arc::new(FakeSleeper::default()),
        Arc::new(NoObserver),
        &CancelToken::new(),
        RunOptions {
            grace: Some(Duration::from_millis(200)),
            ..Default::default()
        },
    )
    .expect("valid");
    assert_eq!(status(&out, "stuck"), ActivityStatus::TimedOut);
    assert_eq!(out.status, RunStatus::Failed);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn cancelling_stops_running_and_pending_activities() {
    let p = pipeline(vec![
        Activity::new("wait", ActivityKind::Wait { seconds: 60 }),
        sql("after").after("wait", Condition::Completed),
        sql("parallel"),
    ]);
    let cancel = CancelToken::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        c.cancel();
    });
    let start = Instant::now();
    let out = execute(
        &p,
        host(|_, ctx| {
            while !ctx.cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err("stopped".into())
        }),
        Arc::new(ThreadSleeper),
        Arc::new(NoObserver),
        &cancel,
        RunOptions::default(),
    )
    .expect("valid");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(out.status, RunStatus::Cancelled);
    assert_eq!(status(&out, "wait"), ActivityStatus::Cancelled);
    assert_eq!(status(&out, "parallel"), ActivityStatus::Cancelled);
    assert_eq!(status(&out, "after"), ActivityStatus::Cancelled);
    assert_eq!(out.activities["after"].attempts, 0);
}

#[test]
fn disabled_activities_pass_and_variables_flow_downstream() {
    let mut p = pipeline(vec![
        Activity::new(
            "mark",
            ActivityKind::SetVariable {
                variable: "batch".into(),
                value: json!("2026-12-19"),
            },
        ),
        {
            let mut a = sql("optional").after("mark", Condition::Succeeded);
            a.enabled = false;
            a
        },
        sql("use").after("optional", Condition::Succeeded),
        Activity::new(
            "guard",
            ActivityKind::Fail {
                message: "should not run".into(),
            },
        )
        .after("use", Condition::Failed),
    ]);
    p.variables.insert("batch".into(), json!(null));
    let seen = Arc::new(Mutex::new(BTreeMap::new()));
    let ran = Arc::new(Mutex::new(Vec::new()));
    let (s, r) = (seen.clone(), ran.clone());
    let out = run(
        &p,
        host(move |a, ctx| {
            r.lock().push(a.id.clone());
            *s.lock() = ctx.variables.clone();
            Ok(json!(null))
        }),
    );
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(status(&out, "optional"), ActivityStatus::Disabled);
    assert_eq!(
        *ran.lock(),
        vec!["use".to_string()],
        "disabled activities do not run"
    );
    assert_eq!(seen.lock()["batch"], json!("2026-12-19"));
    assert_eq!(out.variables["batch"], json!("2026-12-19"));
    assert_eq!(status(&out, "guard"), ActivityStatus::Skipped);

    // A fail activity fails with its message.
    let p = pipeline(vec![Activity::new(
        "stop",
        ActivityKind::Fail {
            message: "no input file".into(),
        },
    )]);
    let out = run(&p, host(|_, _| Ok(json!(null))));
    assert_eq!(out.message, "stop: no input file");
}

fn store(dir: &tempfile::TempDir, clock: &ManualClock) -> Arc<RunStore> {
    Arc::new(
        RunStore::open(
            &dir.path().join("runtime.sqlite"),
            &dir.path().join("backups"),
            Arc::new(clock.clone()),
        )
        .expect("open"),
    )
}

#[test]
fn snapshots_are_versioned_immutable_and_deduplicated() {
    let dir = tempfile::tempdir().expect("tmp");
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let s = store(&dir, &clock);
    let mut p = pipeline(vec![sql("a")]);
    let v1 = s.publish(&p).expect("publish");
    assert_eq!(v1.version, 1);
    assert_eq!(
        s.publish(&p).expect("again").id,
        v1.id,
        "unchanged content is not republished"
    );
    p.layout.insert("a".into(), Position { x: 40.0, y: 80.0 });
    assert_eq!(
        s.publish(&p).expect("moved").id,
        v1.id,
        "moving a box is not a new version"
    );
    p.activities.push(sql("b").after("a", Condition::Succeeded));
    let v2 = s.publish(&p).expect("publish 2");
    assert_eq!(v2.version, 2);
    assert_ne!(v2.content_hash, v1.content_hash);
    assert_eq!(
        s.snapshot(v1.id).expect("v1").pipeline.activities.len(),
        1,
        "v1 keeps its content"
    );
    assert_eq!(
        s.latest_snapshot("p1").expect("latest").map(|x| x.version),
        Some(2)
    );
    assert_eq!(s.latest_snapshot("other").expect("none"), None);

    p.activities.push(sql("b"));
    let e = s.publish(&p).expect_err("invalid");
    assert!(
        e.to_string().contains("another activity has the same id"),
        "{e}"
    );
}

#[test]
fn runs_are_recorded_as_they_go_and_resume_from_failures() {
    let dir = tempfile::tempdir().expect("tmp");
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let s = store(&dir, &clock);
    let p = pipeline(vec![
        sql("extract"),
        sql("transform").after("extract", Condition::Succeeded),
        sql("load").after("transform", Condition::Succeeded),
    ]);
    let snap = s.publish(&p).expect("publish");
    let fail_transform = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let make_host = || {
        let (f, c) = (fail_transform.clone(), calls.clone());
        host(move |a, _| {
            c.lock().push(a.id.clone());
            if a.id == "transform" && f.load(Ordering::SeqCst) {
                Err("division by zero".into())
            } else {
                Ok(json!({ "rows": a.id.len() }))
            }
        })
    };
    let (first, out) = s
        .run_snapshot(
            snap.id,
            "manual",
            None,
            make_host(),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("run");
    assert_eq!(out.status, RunStatus::Failed);
    let row = s.run(first).expect("row");
    assert_eq!(
        (row.status.as_str(), row.message.as_str()),
        ("failed", "transform: division by zero")
    );
    assert_eq!(row.version, 1);
    assert!(row.finished_at.is_some());
    let attempts = s.attempts(first).expect("attempts");
    let summary: Vec<(String, u32, String)> = attempts
        .iter()
        .map(|a| (a.activity_id.clone(), a.attempt, a.status.clone()))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("extract".into(), 1, "succeeded".into()),
            ("transform".into(), 1, "failed".into()),
            ("load".into(), 0, "skipped".into()),
        ]
    );
    assert_eq!(attempts[0].output, json!({ "rows": 7 }));

    // Resume: extract is reused with its output, the rest run.
    fail_transform.store(false, Ordering::SeqCst);
    calls.lock().clear();
    let (second, out) = s
        .run_snapshot(
            snap.id,
            "manual",
            Some(first),
            make_host(),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("resume");
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(
        *calls.lock(),
        vec!["transform".to_string(), "load".to_string()]
    );
    assert_eq!(out.activities["extract"].status, ActivityStatus::Reused);
    assert_eq!(out.activities["extract"].output, json!({ "rows": 7 }));
    assert_eq!(s.run(second).expect("row").resumed_from, Some(first));
    assert_eq!(
        s.runs("p1", 10)
            .expect("runs")
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        vec![second, first]
    );

    // A succeeded run cannot be resumed; nor can another pipeline's run.
    assert!(s.checkpoint(second).is_err());
    let mut other = pipeline(vec![sql("x")]);
    other.id = "p2".into();
    let other = s.publish(&other).expect("publish other");
    let e = s
        .run_snapshot(
            other.id,
            "manual",
            Some(first),
            make_host(),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect_err("other pipeline");
    assert!(e.to_string().contains("another pipeline"), "{e}");
}

#[test]
fn runs_a_crash_left_running_are_marked_interrupted_and_can_resume() {
    let dir = tempfile::tempdir().expect("tmp");
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let (run_id, snap_id) = {
        let s = store(&dir, &clock);
        let snap = s
            .publish(&pipeline(vec![
                sql("a"),
                sql("b").after("a", Condition::Succeeded),
            ]))
            .expect("publish");
        let run_id = s.start_run(snap.id, "schedule", None).expect("start");
        let rec = s.recorder(run_id, Arc::new(NoObserver));
        for e in [
            RunEvent::AttemptStarted {
                activity: "a".into(),
                attempt: 1,
            },
            RunEvent::AttemptFinished {
                activity: "a".into(),
                attempt: 1,
                status: ActivityStatus::Succeeded,
                message: String::new(),
                output: json!(1),
            },
            RunEvent::AttemptStarted {
                activity: "b".into(),
                attempt: 1,
            },
        ] {
            rec.event(&e);
        }
        assert!(rec.errors().is_empty());
        (run_id, snap.id)
        // Dropped without finishing, as after a crash.
    };
    clock.advance(chrono::Duration::minutes(5));
    let s = store(&dir, &clock);
    let row = s.run(run_id).expect("row");
    assert_eq!(row.status, "interrupted");
    assert_eq!(row.finished_at, Some(clock.now_utc()));
    let b = s
        .attempts(run_id)
        .expect("attempts")
        .into_iter()
        .find(|a| a.activity_id == "b")
        .expect("b");
    assert_eq!(b.status, "interrupted");
    assert_eq!(
        s.checkpoint(run_id).expect("checkpoint"),
        BTreeMap::from([("a".to_string(), json!(1))])
    );
    let (_, out) = s
        .run_snapshot(
            snap_id,
            "manual",
            Some(run_id),
            host(|_, _| Ok(json!(2))),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("resume");
    assert_eq!(out.activities["a"].status, ActivityStatus::Reused);
    assert_eq!(out.activities["b"].status, ActivityStatus::Succeeded);
}

trait NowUtc {
    fn now_utc(&self) -> chrono::DateTime<Utc>;
}

impl NowUtc for ManualClock {
    fn now_utc(&self) -> chrono::DateTime<Utc> {
        hds_scheduler::Clock::now(self)
    }
}

#[test]
fn an_existing_scheduler_database_is_backed_up_and_migrated() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("runtime.sqlite");
    let backups = dir.path().join("backups");
    {
        let v1 = hds_metadata::MigrationSet {
            name: "runtime",
            migrations: &hds_scheduler::RUNTIME_MIGRATIONS.migrations[..1],
        };
        let (conn, _) = hds_metadata::open_and_migrate(&path, &v1, &backups).expect("v1");
        conn.execute(
            "INSERT INTO triggers (id, name, definition, created_at, updated_at) VALUES ('t1', 'Nightly', '{}', 'x', 'x')",
            [],
        )
        .expect("trigger");
    }
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let s = store(&dir, &clock);
    assert_eq!(
        s.publish(&pipeline(vec![sql("a")]))
            .expect("publish")
            .version,
        1
    );
    drop(s);
    let conn = rusqlite::Connection::open(&path).expect("open");
    let name: String = conn
        .query_row("SELECT name FROM triggers WHERE id = 't1'", [], |r| {
            r.get(0)
        })
        .expect("kept");
    assert_eq!(name, "Nightly");
    assert_eq!(
        std::fs::read_dir(&backups).expect("backups").count(),
        1,
        "a backup was taken before migrating"
    );
}

#[test]
fn run_history_from_before_run_hosts_is_kept_and_its_leftover_runs_end() {
    // A runtime.sqlite at version 3, as the previous release left it: one
    // finished run and one left `running` by a process that is gone.
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("runtime.sqlite");
    let backups = dir.path().join("backups");
    {
        let v3 = hds_metadata::MigrationSet {
            name: "runtime",
            migrations: &hds_scheduler::RUNTIME_MIGRATIONS.migrations[..3],
        };
        let (conn, _) = hds_metadata::open_and_migrate(&path, &v3, &backups).expect("v3");
        conn.execute_batch(
            "INSERT INTO pipeline_snapshots (id, pipeline_id, version, content_hash, document, published_at)
                 VALUES (1, 'p', 1, 'h', '{}', '2026-12-18T08:00:00.000000Z');
             INSERT INTO pipeline_runs (id, snapshot_id, pipeline_id, started_by, started_at, finished_at, status, message)
                 VALUES (1, 1, 'p', 'debug run', '2026-12-18T08:00:00.000000Z', '2026-12-18T08:01:00.000000Z', 'succeeded', 'done'),
                        (2, 1, 'p', 'schedule: t', '2026-12-18T09:00:00.000000Z', NULL, 'running', '');",
        )
        .expect("rows");
    }
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let s = store(&dir, &clock);
    assert_eq!(
        std::fs::read_dir(&backups).expect("backups").count(),
        1,
        "a backup was taken before migrating"
    );
    let done = s.run(1).expect("run 1");
    assert_eq!(
        (done.status.as_str(), done.message.as_str()),
        ("succeeded", "done")
    );
    assert_eq!(s.run_host(1).expect("host"), None);
    // No process is recorded for it, so it cannot be live: interrupted.
    assert_eq!(s.run(2).expect("run 2").status, "interrupted");
    // New runs record their host.
    let snap = s.publish(&pipeline(vec![sql("a")])).expect("publish");
    let id = s.start_run(snap.id, "debug run", None).expect("start");
    assert_eq!(s.run_host(id).expect("host").as_deref(), Some(s.host()));
}

#[test]
fn resuming_after_an_edit_reruns_the_edited_activity_and_what_follows() {
    let dir = tempfile::tempdir().expect("tmp");
    let clock = ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
            .single()
            .expect("time"),
    );
    let s = store(&dir, &clock);
    let mut p = pipeline(vec![
        sql("a"),
        sql("b").after("a", Condition::Succeeded),
        sql("c").after("b", Condition::Succeeded),
        sql("side"),
        sql("last").after("c", Condition::Succeeded),
    ]);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let make_host = |fail: &'static str| {
        let c = calls.clone();
        host(move |a, _| {
            c.lock().push(a.id.clone());
            if a.id == fail {
                Err("boom".into())
            } else {
                Ok(json!(a.id))
            }
        })
    };
    let go = |snap: i64, resume: Option<i64>, fail: &'static str| {
        s.run_snapshot(
            snap,
            "manual",
            resume,
            make_host(fail),
            Arc::new(FakeSleeper::default()),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("run")
    };
    let first_snap = s.publish(&p).expect("publish");
    let (first, out) = go(first_snap.id, None, "last");
    assert_eq!(out.status, RunStatus::Failed);

    // "b" changes: "a" and "side" are reused; "b", "c" (after it) and "last" run.
    p.activities[1].kind = ActivityKind::Sql {
        connection_id: String::new(),
        database: String::new(),
        sql: "SELECT 2".into(),
    };
    p.activities[3].name = "Renamed".into();
    let edited = s.publish(&p).expect("publish edited");
    calls.lock().clear();
    let (_, out) = go(edited.id, Some(first), "none");
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(
        *calls.lock(),
        vec!["b".to_string(), "c".to_string(), "last".to_string()]
    );
    assert_eq!(out.activities["a"].status, ActivityStatus::Reused);
    assert_eq!(out.activities["side"].status, ActivityStatus::Reused);

    // Changed variables: nothing is reused.
    let (third, _) = go(edited.id, None, "last");
    p.variables.insert("day".into(), json!("monday"));
    let with_var = s.publish(&p).expect("publish variables");
    calls.lock().clear();
    let (_, out) = go(with_var.id, Some(third), "none");
    assert_eq!(out.status, RunStatus::Succeeded);
    assert_eq!(calls.lock().len(), 5);
}

#[test]
fn python_script_activities_round_trip_and_validate_their_path() {
    let py = |script: &str, environment: &str| {
        Activity::new(
            "py",
            ActivityKind::Python {
                script: script.into(),
                parameters: serde_json::Map::new(),
                warehouse: String::new(),
                environment: environment.into(),
                script_fingerprint: String::new(),
            },
        )
    };
    let a = py("scripts/jobs/clean.py", "");
    let text = serde_json::to_string(&a).expect("json");
    assert_eq!(
        text,
        r#"{"id":"py","name":"py","type":"python","script":"scripts/jobs/clean.py"}"#
    );
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), a);
    assert!(validate(&pipeline(vec![a])).is_empty());
    for bad in [
        "",
        "clean.py",
        "scripts/clean.txt",
        "scripts/../clean.py",
        "/scripts/clean.py",
        "scripts\\clean.py",
        "notebooks/clean.py",
    ] {
        let issues: Vec<String> = validate(&pipeline(vec![py(bad, "")]))
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            issues,
            ["py: choose a Python script of the project (scripts/….py)"],
            "{bad}"
        );
    }
    let issues: Vec<String> = validate(&pipeline(vec![py("scripts/a.py", " env")]))
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(issues, ["py: the environment name has spaces around it"]);
}

#[test]
fn spark_activities_round_trip_and_validate_like_python_scripts() {
    let spark = |script: &str, cores: u32| {
        Activity::new(
            "sp",
            ActivityKind::Spark {
                script: script.into(),
                cores,
                parameters: serde_json::Map::new(),
                warehouse: String::new(),
                environment: String::new(),
                script_fingerprint: String::new(),
            },
        )
    };
    let a = spark("scripts/big.py", 0);
    let text = serde_json::to_string(&a).expect("json");
    assert_eq!(
        text,
        r#"{"id":"sp","name":"sp","type":"spark","script":"scripts/big.py"}"#
    );
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), a);
    let four = spark("scripts/big.py", 4);
    let text = serde_json::to_string(&four).expect("json");
    assert!(text.contains(r#""cores":4"#), "{text}");
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), four);
    assert_eq!(four.kind.type_name(), "spark");
    assert!(validate(&pipeline(vec![a])).is_empty());
    let issues: Vec<String> = validate(&pipeline(vec![spark("notebooks/x.py", 0)]))
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        issues,
        ["sp: choose a Python script of the project (scripts/….py)"]
    );
}

#[test]
fn warehouse_load_activities_round_trip_and_validate_their_mode() {
    let load = |mode: &str, watermark: &str, keys: &[&str], format: &str| {
        Activity::new(
            "load",
            ActivityKind::WarehouseLoad {
                warehouse: "sales".into(),
                schema: "main".into(),
                table: "orders".into(),
                source: "/data/orders.csv".into(),
                format: format.into(),
                mode: mode.into(),
                watermark: watermark.into(),
                keys: keys.iter().map(|k| (*k).to_string()).collect(),
                delete_missing: false,
            },
        )
    };
    let a = load("replace", "", &[], "csv");
    let text = serde_json::to_string(&a).expect("json");
    assert_eq!(
        text,
        r#"{"id":"load","name":"load","type":"warehouse_load","warehouse":"sales","schema":"main","table":"orders","source":"/data/orders.csv","format":"csv","mode":"replace"}"#
    );
    assert_eq!(serde_json::from_str::<Activity>(&text).expect("back"), a);
    // Schema and mode default when left out.
    let short: Activity = serde_json::from_str(
        r#"{"id":"load","name":"load","type":"warehouse_load","warehouse":"sales","table":"orders","source":"/data/orders.csv","format":"csv"}"#,
    )
    .expect("short");
    assert_eq!(short.kind, a.kind);
    for good in [
        load("append", "", &[], "parquet"),
        load("incremental", "updated_at", &[], "jsonl"),
        load("merge", "", &["id"], "csv"),
    ] {
        assert!(validate(&pipeline(vec![good])).is_empty());
    }
    let issues = |a: Activity| -> Vec<String> {
        validate(&pipeline(vec![a]))
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(
        issues(load("incremental", " ", &[], "csv")),
        ["load: an incremental load needs its watermark column"]
    );
    assert_eq!(
        issues(load("merge", "", &[" "], "csv")),
        ["load: a merge load needs its key columns"]
    );
    assert_eq!(
        issues(load("upsert", "", &[], "xlsx")),
        [
            "load: \"xlsx\" is not a file format (csv, jsonl or parquet)",
            "load: \"upsert\" is not a load mode (replace, append, incremental or merge)"
        ]
    );
    let mut empty = load("replace", "", &[], "csv");
    if let ActivityKind::WarehouseLoad {
        warehouse,
        table,
        source,
        ..
    } = &mut empty.kind
    {
        warehouse.clear();
        table.clear();
        source.clear();
    }
    assert_eq!(
        issues(empty),
        [
            "load: choose a warehouse",
            "load: name the table to load",
            "load: choose a file to load"
        ]
    );
}
