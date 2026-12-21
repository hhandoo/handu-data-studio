//! Event triggers: app start, upstream pipeline completion and file
//! arrival, detected by the job service and recorded once per event.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration as StdDuration;

use chrono::{Duration, TimeZone, Utc};
use hds_runtime::*;
use hds_scheduler::{
    Clock, Ledger, ManualClock, Schedule, TargetRow, TriggerDefinition, UpstreamOutcome,
};

struct Host {
    fail: Arc<AtomicBool>,
}

impl ActivityHost for Host {
    fn run(&self, _: &Activity, _: &ActivityContext) -> Result<serde_json::Value, String> {
        if self.fail.load(Ordering::SeqCst) {
            Err("the table is missing".into())
        } else {
            Ok(serde_json::json!({ "statements": 1 }))
        }
    }
}

struct Jobs {
    fail: Arc<AtomicBool>,
}

impl JobHost for Jobs {
    fn host_for(&self, _: i64, _: &TargetRow) -> Arc<dyn ActivityHost> {
        Arc::new(Host {
            fail: self.fail.clone(),
        })
    }

    fn finished(&self, _: i64) {}
}

struct NoSleep;

impl Sleeper for NoSleep {
    fn sleep(&self, _: StdDuration, cancel: &CancelToken) -> bool {
        !cancel.is_cancelled()
    }
}

fn pipeline(id: &str) -> Pipeline {
    let mut p = Pipeline::new(id, format!("Pipeline {id}"));
    p.activities = vec![Activity::new(
        "load",
        ActivityKind::Sql {
            connection_id: String::new(),
            database: String::new(),
            sql: "SELECT 1".into(),
        },
    )];
    p
}

struct Fixture {
    dir: tempfile::TempDir,
    clock: ManualClock,
    store: Arc<RunStore>,
    fail: Arc<AtomicBool>,
    svc: Arc<JobService>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        let clock = ManualClock::new(Utc.with_ymd_and_hms(2026, 3, 2, 8, 0, 0).unwrap());
        let store = Arc::new(
            RunStore::open(
                &dir.path().join("runtime.sqlite"),
                &dir.path().join("backups"),
                Arc::new(clock.clone()),
            )
            .expect("store"),
        );
        let fail = Arc::new(AtomicBool::new(false));
        let svc = Self::service(&dir, &clock, &store, &fail);
        Self {
            dir,
            clock,
            store,
            fail,
            svc,
        }
    }

    /// A service on the same `runtime.sqlite`, as after an app restart.
    fn service(
        dir: &tempfile::TempDir,
        clock: &ManualClock,
        store: &Arc<RunStore>,
        fail: &Arc<AtomicBool>,
    ) -> Arc<JobService> {
        let ledger = Ledger::open(
            &dir.path().join("runtime.sqlite"),
            &dir.path().join("backups"),
        )
        .expect("ledger");
        Arc::new(JobService::new(
            ledger,
            store.clone(),
            Arc::new(clock.clone()),
            "app:1",
            Arc::new(Jobs { fail: fail.clone() }),
            Arc::new(NoSleep),
            4,
        ))
    }

    fn restart(&mut self) {
        self.svc.stop(StdDuration::from_secs(5));
        self.svc = Self::service(&self.dir, &self.clock, &self.store, &self.fail);
    }

    fn step(&self) -> StepReport {
        let r = self.svc.step().expect("step");
        assert!(
            self.svc.wait_idle(StdDuration::from_secs(10)),
            "runs did not finish"
        );
        r
    }

    fn reasons(&self, id: &str) -> Vec<(String, String)> {
        let mut h: Vec<_> = self
            .svc
            .history(id, 100)
            .expect("history")
            .into_iter()
            .map(|h| (h.decision, h.reason))
            .collect();
        h.reverse();
        h
    }
}

fn on_finish(upstream: &str, on: UpstreamOutcome, include_manual: bool) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::PipelineFinished {
        pipeline_id: upstream.into(),
        on,
        include_manual,
    })
}

fn files(folder: &std::path::Path, pattern: &str, stable_secs: u64) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::FileArrival {
        folder: folder.to_string_lossy().into_owned(),
        pattern: pattern.into(),
        stable_secs,
        recursive: false,
    })
}

#[test]
fn an_app_start_trigger_runs_once_per_start_of_the_app() {
    let mut f = Fixture::new();
    f.svc
        .save_trigger(
            "s",
            "Warm up",
            &TriggerDefinition::new(Schedule::AppStart),
            true,
            &pipeline("warm"),
            "/p",
            1,
        )
        .expect("save");
    let mut off = TriggerDefinition::new(Schedule::AppStart);
    off.active_until = Some(f.clock.now() - Duration::days(1));
    f.svc
        .save_trigger("old", "Ended", &off, true, &pipeline("warm"), "/p", 1)
        .expect("save");

    // Saving it does not count as a start.
    assert!(f.step().started.is_empty());
    assert!(f.svc.triggers().expect("list")[1].next_run.is_none());

    f.svc.note_app_start();
    let r = f.step();
    assert_eq!(r.detected.len(), 1);
    assert_eq!(r.started.len(), 1);
    let run = f.store.run(r.started[0].1).expect("run");
    assert_eq!(run.started_by, "app start: Warm up");
    assert_eq!(run.status, "succeeded");
    assert_eq!(
        f.reasons("s"),
        [("run".to_string(), "the app started".to_string())]
    );
    // Past its active period: recorded, not run.
    assert_eq!(f.reasons("old")[0].0, "skipped");
    assert!(f.reasons("old")[0].1.contains("active period"));

    // Later steps of the same start do nothing.
    f.clock.advance(Duration::minutes(5));
    assert!(f.step().started.is_empty());

    // The next start of the app runs it again; the loop notes the start.
    f.restart();
    f.clock.advance(Duration::hours(1));
    f.svc.start_loop().expect("loop");
    let deadline = std::time::Instant::now() + StdDuration::from_secs(10);
    while f.store.runs("warm", 10).expect("runs").len() < 2 {
        assert!(std::time::Instant::now() < deadline, "no second start");
        std::thread::sleep(StdDuration::from_millis(20));
    }
    f.svc.stop(StdDuration::from_secs(5));
    assert_eq!(f.store.runs("warm", 10).expect("runs").len(), 2);
}

#[test]
fn a_finished_upstream_run_starts_the_downstream_pipeline() {
    let f = Fixture::new();
    // `up` runs every minute; `down` follows its successes, `alert` its failures.
    f.svc
        .save_trigger(
            "up",
            "Upstream",
            &TriggerDefinition::new(Schedule::Interval {
                every_secs: 60,
                anchor: f.clock.now(),
            }),
            true,
            &pipeline("up"),
            "/p",
            1,
        )
        .expect("save up");
    f.svc
        .save_trigger(
            "down",
            "Downstream",
            &on_finish("up", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("down"),
            "/p",
            1,
        )
        .expect("save down");
    f.svc
        .save_trigger(
            "alert",
            "Alert",
            &on_finish("up", UpstreamOutcome::Failed, false),
            true,
            &pipeline("alert"),
            "/p",
            1,
        )
        .expect("save alert");

    f.clock.advance(Duration::seconds(61));
    let r = f.step();
    assert_eq!(r.started.len(), 1, "the upstream run");
    let up_run = r.started[0].1;
    // The next step sees it finished and starts the downstream pipeline.
    let r = f.step();
    assert_eq!(r.detected, [("down".to_string(), format!("run:{up_run}"))]);
    assert_eq!(r.started.len(), 1);
    let run = f.store.run(r.started[0].1).expect("run");
    assert_eq!(run.pipeline_id, "down");
    assert_eq!(run.started_by, "pipeline finished: Downstream");
    assert_eq!(
        f.reasons("down"),
        [(
            "run".to_string(),
            format!("run {up_run} of the pipeline it waits for succeeded")
        )]
    );
    // Counted once, however many steps look at it.
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().detected.is_empty());
    assert_eq!(f.store.runs("down", 10).expect("runs").len(), 1);

    // A failed upstream run starts the alert, not the downstream pipeline.
    f.fail.store(true, Ordering::SeqCst);
    f.clock.advance(Duration::seconds(60));
    f.step();
    f.fail.store(false, Ordering::SeqCst);
    let r = f.step();
    assert_eq!(r.detected.len(), 1);
    assert_eq!(r.detected[0].0, "alert");
    assert_eq!(f.store.runs("down", 10).expect("runs").len(), 1);
    assert_eq!(f.store.runs("alert", 10).expect("runs").len(), 1);

    // A run started by hand counts only with include_manual.
    let snap = f.store.publish(&pipeline("up")).expect("publish");
    f.svc.set_enabled("up", false).expect("off");
    let (manual, _) = f
        .store
        .run_snapshot(
            snap.id,
            "debug",
            None,
            Arc::new(Host {
                fail: f.fail.clone(),
            }),
            Arc::new(NoSleep),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("debug run");
    assert!(f.step().detected.is_empty());
    f.svc
        .save_trigger(
            "down",
            "Downstream",
            &on_finish("up", UpstreamOutcome::Completed, true),
            true,
            &pipeline("down"),
            "/p",
            1,
        )
        .expect("include manual runs");
    // Changing what it waits for starts from now: the earlier manual run
    // does not count, the next one does.
    f.clock.advance(Duration::seconds(5));
    assert!(f.step().detected.is_empty());
    let (manual2, _) = f
        .store
        .run_snapshot(
            snap.id,
            "debug",
            None,
            Arc::new(Host {
                fail: f.fail.clone(),
            }),
            Arc::new(NoSleep),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("debug run");
    assert!(manual2 > manual);
    let r = f.step();
    assert_eq!(r.detected, [("down".to_string(), format!("run:{manual2}"))]);

    // While turned off, finished runs are not counted, even after it is on again.
    f.svc.set_enabled("down", false).expect("off");
    f.clock.advance(Duration::seconds(5));
    f.store
        .run_snapshot(
            snap.id,
            "debug",
            None,
            Arc::new(Host {
                fail: f.fail.clone(),
            }),
            Arc::new(NoSleep),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("debug run");
    f.step();
    f.clock.advance(Duration::seconds(5));
    f.svc.set_enabled("down", true).expect("on");
    assert!(f.step().detected.is_empty());
}

#[test]
fn many_runs_started_by_hand_do_not_hide_a_trigger_run() {
    let f = Fixture::new();
    f.svc
        .save_trigger(
            "up",
            "Upstream",
            &TriggerDefinition::new(Schedule::AppStart),
            false,
            &pipeline("up"),
            "/p",
            1,
        )
        .expect("save up");
    f.svc
        .save_trigger(
            "down",
            "Downstream",
            &on_finish("up", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("down"),
            "/p",
            1,
        )
        .expect("save down");
    f.clock.advance(Duration::seconds(1));
    let snap = f.store.publish(&pipeline("up")).expect("publish");
    for _ in 0..150 {
        f.store
            .run_snapshot(
                snap.id,
                "debug",
                None,
                Arc::new(Host {
                    fail: f.fail.clone(),
                }),
                Arc::new(NoSleep),
                Arc::new(NoObserver),
                &CancelToken::new(),
            )
            .expect("debug run");
    }
    // A trigger-started run of the upstream pipeline, after 150 started by hand.
    f.svc.run_now("up").expect("run now");
    assert_eq!(f.step().started.len(), 1);
    let up_run = f.store.runs("up", 1).expect("runs")[0].id;
    let r = f.step();
    assert_eq!(r.detected, [("down".to_string(), format!("run:{up_run}"))]);
    assert_eq!(f.svc.history("down", 5).expect("history").len(), 1);
}

#[test]
fn upstream_chains_that_would_loop_are_refused() {
    let f = Fixture::new();
    let err = f
        .svc
        .save_trigger(
            "self",
            "Self",
            &on_finish("a", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("a"),
            "/p",
            1,
        )
        .expect_err("a pipeline cannot follow itself");
    assert!(err.to_string().contains("its own runs"), "{err}");
    // a → b → c, then c → a closes the loop.
    f.svc
        .save_trigger(
            "ab",
            "B after A",
            &on_finish("a", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("b"),
            "/p",
            1,
        )
        .expect("a → b");
    f.svc
        .save_trigger(
            "bc",
            "C after B",
            &on_finish("b", UpstreamOutcome::Completed, false),
            false,
            &pipeline("c"),
            "/p",
            1,
        )
        .expect("b → c");
    let err = f
        .svc
        .save_trigger(
            "ca",
            "A after C",
            &on_finish("c", UpstreamOutcome::Failed, false),
            true,
            &pipeline("a"),
            "/p",
            1,
        )
        .expect_err("loop");
    assert!(err.to_string().contains("loop"), "{err}");
    // Re-saving a link of the chain is not a loop with itself.
    f.svc
        .save_trigger(
            "bc",
            "C after B",
            &on_finish("b", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("c"),
            "/p",
            1,
        )
        .expect("resave b → c");
    // Once a link is removed, c → a is allowed.
    f.svc.delete_trigger("ab").expect("remove");
    f.svc
        .save_trigger(
            "ca",
            "A after C",
            &on_finish("c", UpstreamOutcome::Failed, false),
            true,
            &pipeline("a"),
            "/p",
            1,
        )
        .expect("c → a");
}

#[test]
fn arriving_files_start_runs_once_they_settle() {
    let mut f = Fixture::new();
    let inbox = tempfile::tempdir().expect("inbox");
    let dir = inbox.path();
    std::fs::write(dir.join("old.csv"), b"a\n1\n").expect("write");
    f.svc
        .save_trigger(
            "in",
            "Inbox",
            &files(dir, "*.csv", 10),
            true,
            &pipeline("load"),
            "/p",
            1,
        )
        .expect("save");

    // The first look notes what is already there; it does not run it.
    let r = f.step();
    assert!(r.started.is_empty());
    assert_eq!(
        f.reasons("in"),
        [(
            "skipped".to_string(),
            "old.csv was already in the folder when the trigger started watching".to_string()
        )]
    );
    assert!(
        r.tick
            .next_wake
            .is_some_and(|w| w <= f.clock.now() + Duration::seconds(5))
    );
    let events = f.svc.events(Some("in"), 10).expect("events");
    assert!(events.iter().any(|e| e.kind == "watching"));

    // A new file runs once it has not changed for 10 seconds.
    std::fs::write(dir.join("new.csv"), b"a\n1\n").expect("write");
    std::fs::write(dir.join("notes.txt"), b"not matched").expect("write");
    assert!(f.step().started.is_empty());
    f.clock.advance(Duration::seconds(6));
    assert!(f.step().started.is_empty());
    // It is still being written: the wait starts again.
    std::fs::write(dir.join("new.csv"), b"a\n1\n2\n").expect("write");
    f.clock.advance(Duration::seconds(6));
    assert!(f.step().started.is_empty());
    f.clock.advance(Duration::seconds(6));
    assert!(f.step().started.is_empty());
    f.clock.advance(Duration::seconds(5));
    let r = f.step();
    assert_eq!(r.started.len(), 1);
    assert!(r.detected[0].1.starts_with("file:new.csv:6:"));
    let run = f.store.run(r.started[0].1).expect("run");
    assert_eq!(run.started_by, "file arrival: Inbox");
    assert_eq!(f.reasons("in")[1].1, "new.csv arrived (6 bytes)");
    // Once only.
    f.clock.advance(Duration::seconds(30));
    assert!(f.step().started.is_empty());

    // After a restart nothing runs again; a file that arrived meanwhile does.
    std::fs::write(dir.join("later.csv"), b"x").expect("write");
    f.restart();
    assert!(f.step().started.is_empty());
    f.clock.advance(Duration::seconds(11));
    let r = f.step();
    assert_eq!(r.detected.len(), 1);
    assert!(r.detected[0].1.starts_with("file:later.csv:1:"));

    // Replacing a file with new content is a new arrival.
    std::fs::write(dir.join("old.csv"), b"a\n1\n2\n3\n").expect("write");
    f.step();
    f.clock.advance(Duration::seconds(11));
    let r = f.step();
    assert_eq!(r.detected.len(), 1);
    assert!(r.detected[0].1.starts_with("file:old.csv:8:"));
    assert_eq!(f.store.runs("load", 10).expect("runs").len(), 3);
}

#[test]
fn watching_a_folder_that_is_missing_or_turned_off() {
    let f = Fixture::new();
    let root = tempfile::tempdir().expect("root");
    let dir = root.path().join("drop");
    f.svc
        .save_trigger(
            "in",
            "Drop",
            &files(&dir, "*.csv", 0),
            true,
            &pipeline("load"),
            "/p",
            1,
        )
        .expect("save");
    f.step();
    let info = &f.svc.triggers().expect("list")[0];
    assert_eq!(
        info.problem.as_deref(),
        Some("the folder does not exist yet")
    );

    // Files in the folder once it exists all count as arrivals.
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("a.csv"), b"1").expect("write");
    let r = f.step();
    assert_eq!(r.started.len(), 1, "settle time 0: runs on sight");
    assert!(f.svc.triggers().expect("list")[0].problem.is_none());
    let kinds: Vec<String> = f
        .svc
        .events(Some("in"), 10)
        .expect("events")
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(kinds.contains(&"watch_ok".to_string()), "{kinds:?}");

    // Files that arrive while it is off are not run when it is turned on.
    f.svc.set_enabled("in", false).expect("off");
    std::fs::write(dir.join("b.csv"), b"2").expect("write");
    assert!(f.step().started.is_empty());
    f.svc.set_enabled("in", true).expect("on");
    assert!(f.step().started.is_empty());
    std::fs::write(dir.join("c.csv"), b"3").expect("write");
    let r = f.step();
    assert_eq!(r.detected.len(), 1);
    assert!(r.detected[0].1.starts_with("file:c.csv:"));

    // Bad definitions are refused when saved.
    for (folder, pattern, why) in [
        ("relative/folder", "*.csv", "full path"),
        (dir.to_str().unwrap_or_default(), "[a", "not valid"),
        (dir.to_str().unwrap_or_default(), " ", "pattern"),
        ("", "*.csv", "folder"),
    ] {
        let def = TriggerDefinition::new(Schedule::FileArrival {
            folder: folder.into(),
            pattern: pattern.into(),
            stable_secs: 10,
            recursive: false,
        });
        let err = f
            .svc
            .save_trigger("bad", "Bad", &def, true, &pipeline("load"), "/p", 1)
            .expect_err("refused");
        assert!(err.to_string().contains(why), "{err}");
    }
}

/// Data-quality runs of a project, as a test sets them.
#[derive(Default)]
struct FakeQuality {
    runs: parking_lot::Mutex<Vec<QualityRun>>,
    error: parking_lot::Mutex<Option<String>>,
    asked: parking_lot::Mutex<Vec<String>>,
}

impl QualityRuns for FakeQuality {
    fn finished_since(
        &self,
        project: &std::path::Path,
        since: chrono::DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<QualityRun>, String> {
        self.asked.lock().push(project.display().to_string());
        if let Some(e) = self.error.lock().clone() {
            return Err(e);
        }
        Ok(self
            .runs
            .lock()
            .iter()
            .filter(|r| r.finished_at > since)
            .take(limit)
            .cloned()
            .collect())
    }
}

fn on_quality(asset: &str, on: hds_scheduler::QualityOutcome) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::QualityResult {
        asset: asset.into(),
        on,
    })
}

#[test]
fn quality_results_start_remediation_that_does_not_start_itself_again() {
    use hds_scheduler::QualityOutcome;
    let f = Fixture::new();
    let customers = "warehouse:w/main/customers";
    f.svc
        .save_trigger(
            "fix",
            "Fix data",
            &on_quality("", QualityOutcome::Failed),
            true,
            &pipeline("fix"),
            "/projects/sales",
            1,
        )
        .expect("save fix");
    f.svc
        .save_trigger(
            "warn",
            "Customers warned",
            &on_quality(customers, QualityOutcome::Warning),
            true,
            &pipeline("notify"),
            "/projects/sales",
            1,
        )
        .expect("save warn");
    // A pipeline-finished trigger after the remediation, to check chains.
    f.svc
        .save_trigger(
            "after",
            "After fixing",
            &on_finish("fix", UpstreamOutcome::Succeeded, false),
            true,
            &pipeline("chain"),
            "/projects/sales",
            1,
        )
        .expect("save after");

    // Without a way to read results, the triggers say so and run nothing.
    f.clock.advance(Duration::seconds(5));
    assert!(f.step().detected.is_empty());
    let problem = |id: &str| {
        f.svc
            .triggers()
            .expect("list")
            .into_iter()
            .find(|t| t.trigger.id == id)
            .and_then(|t| t.problem)
    };
    assert_eq!(
        problem("fix").as_deref(),
        Some("data-quality results cannot be read by this process")
    );
    let quality = Arc::new(FakeQuality::default());
    f.svc.set_quality_runs(Some(quality.clone()));

    let add = |id: i64, broken: &[(&str, &str)], pipeline_run: Option<i64>| {
        quality.runs.lock().push(QualityRun {
            id,
            finished_at: f.clock.now(),
            pipeline_run,
            broken: broken
                .iter()
                .map(|(a, s)| ((*a).to_string(), (*s).to_string()))
                .collect(),
        });
    };
    // A failure on orders starts the remediation; a warning on customers
    // only the trigger that asked for warnings there.
    add(1, &[("warehouse:w/main/orders", "failed")], None);
    add(2, &[(customers, "warning")], None);
    add(3, &[("warehouse:w/main/orders", "warning")], None);
    f.clock.advance(Duration::seconds(61));
    let r = f.step();
    let mut detected = r.detected.clone();
    detected.sort();
    assert_eq!(
        detected,
        [
            ("fix".to_string(), "quality:1".to_string()),
            ("warn".to_string(), "quality:2".to_string())
        ]
    );
    assert!(problem("fix").is_none());
    assert!(quality.asked.lock().iter().all(|p| p == "/projects/sales"));
    let fix_run = f.store.runs("fix", 10).expect("runs")[0].clone();
    assert_eq!(fix_run.started_by, "data quality: Fix data");
    assert_eq!(
        f.reasons("fix"),
        [(
            "run".to_string(),
            "quality run 1 found rules that do not hold on orders".to_string()
        )]
    );
    // Counted once.
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().detected.iter().all(|(t, _)| t == "after"));
    let chain_run = f.store.runs("chain", 10).expect("runs")[0].clone();
    assert_eq!(chain_run.started_by, "pipeline finished: After fixing");

    // Failures found by the remediation run, or by a run it led to through
    // a pipeline-finished trigger, are noted but start nothing.
    add(
        4,
        &[("warehouse:w/main/orders", "failed")],
        Some(fix_run.id),
    );
    add(
        5,
        &[("warehouse:w/main/orders", "failed")],
        Some(chain_run.id),
    );
    f.clock.advance(Duration::seconds(61));
    let r = f.step();
    assert!(r.started.is_empty(), "{r:?}");
    assert_eq!(f.store.runs("fix", 10).expect("runs").len(), 1);
    let reasons = f.reasons("fix");
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    for (decision, reason) in &reasons[1..] {
        assert_eq!(decision, "skipped");
        assert!(
            reason.ends_with(
                "it was checked by a run a data-quality trigger started, which does not start remediation again"
            ),
            "{reason}"
        );
    }

    // Failures found by a run started by hand count again.
    let snap = f.store.publish(&pipeline("check")).expect("publish");
    let (manual, _) = f
        .store
        .run_snapshot(
            snap.id,
            "debug",
            None,
            Arc::new(Host {
                fail: f.fail.clone(),
            }),
            Arc::new(NoSleep),
            Arc::new(NoObserver),
            &CancelToken::new(),
        )
        .expect("debug run");
    add(6, &[("warehouse:w/main/orders", "failed")], Some(manual));
    f.clock.advance(Duration::seconds(61));
    assert_eq!(
        f.step().detected,
        [("fix".to_string(), "quality:6".to_string())]
    );

    // Results that cannot be read are reported, and nothing is lost.
    *quality.error.lock() = Some("open the project in the application once".into());
    add(7, &[("warehouse:w/main/orders", "failed")], None);
    f.clock.advance(Duration::seconds(61));
    assert!(f.step().detected.iter().all(|(t, _)| t != "fix"));
    assert_eq!(
        problem("fix").as_deref(),
        Some("open the project in the application once")
    );
    *quality.error.lock() = None;
    let r = f.step();
    assert!(
        r.detected
            .contains(&("fix".to_string(), "quality:7".to_string())),
        "{r:?}"
    );
    assert!(problem("fix").is_none());

    // A trigger saved with another table starts from then.
    f.svc
        .save_trigger(
            "warn",
            "Customers warned",
            &on_quality("warehouse:w/main/orders", QualityOutcome::Warning),
            true,
            &pipeline("notify"),
            "/projects/sales",
            1,
        )
        .expect("resave");
    f.clock.advance(Duration::seconds(61));
    assert!(
        f.step().detected.iter().all(|(t, _)| t != "warn"),
        "earlier results do not count"
    );
    add(8, &[("warehouse:w/main/orders", "warning")], None);
    f.clock.advance(Duration::seconds(61));
    assert!(
        f.step()
            .detected
            .contains(&("warn".to_string(), "quality:8".to_string()))
    );
}

/// A SQL condition's value, as a test sets it.
struct FakeProbe {
    value: parking_lot::Mutex<Result<Option<String>, String>>,
    calls: std::sync::atomic::AtomicUsize,
}

impl Default for FakeProbe {
    fn default() -> Self {
        Self {
            value: parking_lot::Mutex::new(Ok(None)),
            calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl FakeProbe {
    fn set(&self, v: Result<Option<&str>, &str>) {
        *self.value.lock() = v.map(|o| o.map(str::to_string)).map_err(str::to_string);
    }
}

impl ConditionProbe for FakeProbe {
    fn first_value(
        &self,
        project: &std::path::Path,
        connection_id: &str,
        database: &str,
        sql: &str,
    ) -> Result<Option<String>, String> {
        assert_eq!(project, std::path::Path::new("/projects/sales"));
        assert_eq!((connection_id, database), ("c1", "shop"));
        assert!(sql.starts_with("SELECT"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.value.lock().clone()
    }
}

fn on_sql(on: hds_scheduler::SqlConditionOn) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::SqlCondition {
        connection_id: "c1".into(),
        database: "shop".into(),
        sql: "SELECT count(*) > 0 FROM staging".into(),
        every_secs: 60,
        on,
    })
}

#[test]
fn sql_conditions_start_runs_when_they_turn_true_or_change_and_keep_no_values() {
    use hds_scheduler::SqlConditionOn;
    assert!(condition_holds(Some("1")) && condition_holds(Some(" yes ")));
    assert!(condition_holds(Some("t")) && condition_holds(Some("0.5")));
    for no in [
        None,
        Some(""),
        Some("0"),
        Some("0.0"),
        Some("FALSE"),
        Some("f"),
        Some("No"),
        Some("off"),
    ] {
        assert!(!condition_holds(no), "{no:?}");
    }

    let f = Fixture::new();
    for (id, on) in [
        ("turns", SqlConditionOn::BecomesTrue),
        ("changes", SqlConditionOn::Changes),
    ] {
        f.svc
            .save_trigger(
                id,
                id,
                &on_sql(on),
                true,
                &pipeline(id),
                "/projects/sales",
                1,
            )
            .expect("save");
    }
    let problem = |id: &str| {
        f.svc
            .triggers()
            .expect("list")
            .into_iter()
            .find(|t| t.trigger.id == id)
            .and_then(|t| t.problem)
    };
    // Without a probe, the triggers say so.
    f.clock.advance(Duration::seconds(1));
    assert!(f.step().detected.is_empty());
    assert_eq!(
        problem("turns").as_deref(),
        Some("SQL conditions cannot be checked by this process")
    );

    let probe = Arc::new(FakeProbe::default());
    f.svc.set_condition_probe(Some(probe.clone()));
    // One check: start it, let it end, and handle what it found.
    let check = |value: Result<Option<&str>, &str>| -> Vec<(String, String)> {
        probe.set(value);
        let before = probe.calls.load(Ordering::SeqCst);
        f.clock.advance(Duration::seconds(61));
        let mut detected = f.step().detected;
        let deadline = std::time::Instant::now() + StdDuration::from_secs(10);
        while probe.calls.load(Ordering::SeqCst) < before + 2 {
            assert!(std::time::Instant::now() < deadline, "checks did not run");
            std::thread::sleep(StdDuration::from_millis(5));
        }
        std::thread::sleep(StdDuration::from_millis(30));
        detected.extend(f.step().detected);
        detected.sort();
        detected
    };

    // The first value is noted, not run.
    assert!(check(Ok(Some("0"))).is_empty());
    assert_eq!(problem("turns"), None);
    // Not due again before the interval: no new check.
    let calls = probe.calls.load(Ordering::SeqCst);
    f.clock.advance(Duration::seconds(10));
    f.step();
    std::thread::sleep(StdDuration::from_millis(30));
    assert_eq!(probe.calls.load(Ordering::SeqCst), calls);

    // 0 → 1: both start a run.
    let d = check(Ok(Some("1")));
    assert_eq!(d.len(), 2, "{d:?}");
    assert!(d.iter().all(|(_, k)| k.starts_with("sql:")));
    // Still 1: nothing.
    assert!(check(Ok(Some("1"))).is_empty());
    // 1 → 2: only "changes" runs, "turns" was already true.
    let d = check(Ok(Some("2")));
    assert_eq!(
        d.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
        ["changes"]
    );
    // An error is the trigger's problem, and runs nothing.
    assert!(
        check(Err(
            "connection Prod is not allowed for runs without the app"
        ))
        .is_empty()
    );
    assert_eq!(
        problem("turns").as_deref(),
        Some("connection Prod is not allowed for runs without the app")
    );
    // NULL is false for "turns" and a change for "changes"; then true again.
    let d = check(Ok(None));
    assert_eq!(
        d.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
        ["changes"]
    );
    assert_eq!(problem("turns"), None);
    let d = check(Ok(Some("yes")));
    assert_eq!(d.len(), 2, "{d:?}");

    let reasons = f.reasons("turns");
    assert_eq!(
        reasons
            .iter()
            .filter(|(d, r)| d == "run" && r == "the condition became true")
            .count(),
        2,
        "{reasons:?}"
    );
    // The ledger keeps whether it held and a fingerprint, never the value.
    let ledger = Ledger::open(
        &f.dir.path().join("runtime.sqlite"),
        &f.dir.path().join("backups"),
    )
    .expect("ledger");
    let state = ledger
        .latest_event("turns", "sql_state")
        .expect("read")
        .expect("state");
    let parts: Vec<&str> = state.detail.split(' ').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1], "1");
    assert!(!state.detail.contains("yes"));

    // Changing the query starts afresh: the next value is only noted.
    let mut changed = on_sql(SqlConditionOn::BecomesTrue);
    if let Schedule::SqlCondition { sql, .. } = &mut changed.schedule {
        *sql = "SELECT 1".into();
    }
    f.svc
        .save_trigger(
            "turns",
            "turns",
            &changed,
            true,
            &pipeline("turns"),
            "/projects/sales",
            1,
        )
        .expect("save");
    let d = check(Ok(Some("0")));
    let d2 = check(Ok(Some("1")));
    assert!(d.iter().all(|(t, _)| t != "turns"), "{d:?}");
    assert!(d2.iter().any(|(t, _)| t == "turns"), "{d2:?}");
}

fn on_event(name: &str) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::CustomEvent { name: name.into() })
}

#[test]
fn custom_events_start_the_triggers_waiting_for_them_once_each() {
    let f = Fixture::new();
    // Raised before the trigger exists: not counted.
    f.svc
        .raise_event("orders_ready", "from the app")
        .expect("raise");
    f.clock.advance(Duration::seconds(1));
    f.svc
        .save_trigger(
            "e",
            "Orders",
            &on_event("orders_ready"),
            true,
            &pipeline("orders"),
            "/p",
            2,
        )
        .expect("save");
    f.svc
        .save_trigger(
            "x",
            "Other",
            &on_event("other"),
            true,
            &pipeline("other"),
            "/p",
            1,
        )
        .expect("save");
    let r = f.step();
    assert!(r.started.is_empty());
    assert!(r.tick.next_wake.is_some(), "it looks again soon");

    // Raised from the app: one run, said why.
    f.clock.advance(Duration::seconds(1));
    f.svc
        .raise_event("orders_ready", "from the app")
        .expect("raise");
    let r = f.step();
    assert_eq!(r.started.len(), 1);
    let run = f.store.run(r.started[0].1).expect("run");
    assert_eq!(run.started_by, "event: Orders");
    assert_eq!(
        f.reasons("e"),
        [(
            "run".to_string(),
            "the event \"orders_ready\" was raised from the app".to_string()
        )]
    );
    // Seen once only, though later steps look back over a minute.
    f.clock.advance(Duration::seconds(5));
    assert!(f.step().started.is_empty());

    // From another process on the same ledger, as `hds-runtime raise-event` does.
    let other = Ledger::open(
        &f.dir.path().join("runtime.sqlite"),
        &f.dir.path().join("backups"),
    )
    .expect("ledger");
    other
        .raise_event("orders_ready", "from the command line", f.clock.now())
        .expect("raise");
    f.clock.advance(Duration::seconds(1));
    other
        .raise_event("orders_ready", "from the command line", f.clock.now())
        .expect("raise");
    f.clock.advance(Duration::seconds(1));
    let r = f.step();
    assert_eq!(r.started.len(), 2, "each event runs once");
    assert!(
        f.reasons("e")[1]
            .1
            .ends_with("raised from the command line")
    );
    // Names match exactly, not by prefix.
    other
        .raise_event("orders_ready_2", "from the command line", f.clock.now())
        .expect("raise");
    f.clock.advance(Duration::seconds(1));
    assert!(f.step().started.is_empty());
    assert!(f.reasons("x").is_empty());

    // Raised while the trigger is off: not counted when it is turned back on.
    f.svc.set_enabled("e", false).expect("off");
    f.clock.advance(Duration::seconds(1));
    f.svc
        .raise_event("orders_ready", "from the app")
        .expect("raise");
    f.clock.advance(Duration::seconds(1));
    f.svc.set_enabled("e", true).expect("on");
    f.clock.advance(Duration::seconds(1));
    assert!(f.step().started.is_empty());
    assert_eq!(f.reasons("e").len(), 3);

    // The history lists the events raised.
    let events = f.svc.events(None, 100).expect("events");
    assert!(
        events
            .iter()
            .any(|e| e.kind == "custom_event" && e.detail == "orders_ready raised from the app")
    );

    // Names are checked when raised and when saved.
    for bad in ["", "two words", "-lead", "a;b", &"x".repeat(65)] {
        let e = f.svc.raise_event(bad, "from the app").expect_err(bad);
        assert!(e.to_string().contains("name the event"), "{bad}: {e}");
        let e = f
            .svc
            .save_trigger("bad", "Bad", &on_event(bad), true, &pipeline("o"), "/p", 1)
            .expect_err(bad);
        assert!(e.to_string().contains("name the event"), "{bad}: {e}");
    }
}

struct FakeSessions(parking_lot::Mutex<Result<Vec<LoginSession>, String>>);

impl LoginSessions for FakeSessions {
    fn sessions(&self) -> Result<Vec<LoginSession>, String> {
        self.0.lock().clone()
    }
}

fn session(id: &str, at: chrono::DateTime<Utc>, remote: bool) -> LoginSession {
    LoginSession {
        id: id.into(),
        started_at: at,
        remote,
        kind: if remote { "tty" } else { "wayland" }.into(),
    }
}

#[test]
fn logins_and_waking_from_sleep_start_their_triggers_once() {
    let f = Fixture::new();
    let save = |id: &str, name: &str, schedule: Schedule| {
        f.svc
            .save_trigger(
                id,
                name,
                &TriggerDefinition::new(schedule),
                true,
                &pipeline(id),
                "/p",
                1,
            )
            .expect("save");
    };
    let problem = |id: &str| {
        f.svc
            .triggers()
            .expect("list")
            .into_iter()
            .find(|t| t.trigger.id == id)
            .and_then(|t| t.problem)
    };
    let before = f.clock.now() - Duration::minutes(5);
    save("l", "At login", Schedule::Login { remote: false });
    save("lr", "Any login", Schedule::Login { remote: true });
    save("r", "On wake", Schedule::Resume);

    // Without a reader, the trigger says logins cannot be seen.
    let r = f.step();
    assert!(r.started.is_empty());
    assert_eq!(
        problem("l").as_deref(),
        Some("logins cannot be seen on this system yet")
    );

    // A session that began before the trigger was saved does not count.
    let source = Arc::new(FakeSessions(parking_lot::Mutex::new(Ok(vec![session(
        "1", before, false,
    )]))));
    f.svc.set_login_sessions(Some(source.clone()));
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().started.is_empty());
    assert_eq!(problem("l"), None);

    // A new local session starts both login triggers.
    f.clock.advance(Duration::seconds(10));
    let at = f.clock.now() - Duration::seconds(2);
    source
        .0
        .lock()
        .as_mut()
        .expect("ok")
        .push(session("2", at, false));
    let r = f.step();
    assert_eq!(r.started.len(), 2);
    assert_eq!(
        f.reasons("l"),
        [("run".to_string(), "you logged in (session 2)".to_string())]
    );
    let run = f.store.run(r.started[0].1).expect("run");
    assert!(run.started_by.starts_with("login: "), "{}", run.started_by);
    // Seen once.
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().started.is_empty());

    // A remote session starts only the trigger that counts them.
    let at = f.clock.now() - Duration::seconds(1);
    source
        .0
        .lock()
        .as_mut()
        .expect("ok")
        .push(session("3", at, true));
    let r = f.step();
    assert_eq!(r.started.len(), 1);
    assert_eq!(f.reasons("lr")[1].1, "you logged in (remote session 3)");
    assert_eq!(f.reasons("l").len(), 1);

    // Sessions that cannot be read are the trigger's problem.
    *source.0.lock() = Err("login sessions cannot be read from /run/systemd/sessions".into());
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().started.is_empty());
    assert!(problem("l").expect("problem").contains("cannot be read"));

    // Waking from sleep runs the resume trigger once.
    assert!(f.reasons("r").is_empty());
    f.svc
        .note_resume(f.clock.now(), StdDuration::from_secs(2 * 3600 + 600));
    let r = f.step();
    assert_eq!(r.started.len(), 1);
    assert_eq!(
        f.reasons("r"),
        [(
            "run".to_string(),
            "the computer woke after about 2 h 10 min asleep".to_string()
        )]
    );
    f.clock.advance(Duration::seconds(10));
    assert!(f.step().started.is_empty());
}

#[test]
fn logind_session_files_and_sleep_gaps_are_read_carefully() {
    let text = "# This is private data. Do not parse.\nUID=1000\nUSER=ana\nACTIVE=1\nREMOTE=0\nTYPE=wayland\nCLASS=user\nREALTIME=1767225600000000\n";
    let s = parse_session("2", text, 1000).expect("session");
    assert_eq!(
        s.started_at,
        Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
    );
    assert!(!s.remote);
    assert_eq!(s.kind, "wayland");
    // Another user, the login screen, or no start time: not counted.
    assert!(parse_session("2", text, 1001).is_none());
    assert!(parse_session("2", &text.replace("CLASS=user", "CLASS=greeter"), 1000).is_none());
    assert!(parse_session("2", &text.replace("REALTIME=1767225600000000\n", ""), 1000).is_none());
    assert!(parse_session("2", "garbage", 1000).is_none());

    // The reader skips other files and unreadable sessions.
    let dir = tempfile::tempdir().expect("tmp");
    std::fs::write(dir.path().join("2"), text).expect("write");
    std::fs::write(dir.path().join("3"), text.replace("UID=1000", "UID=0")).expect("write");
    std::fs::write(dir.path().join("2.ref"), "").expect("write");
    std::fs::create_dir(dir.path().join("4")).expect("dir");
    let all = LogindSessions::new(dir.path(), 1000)
        .sessions()
        .expect("read");
    assert_eq!(all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["2"]);
    let missing = LogindSessions::new(dir.path().join("none"), 1000).sessions();
    assert!(missing.expect_err("missing").contains("cannot be read"));

    // Sleep: the wall clock moved further than the monotonic clock.
    assert_eq!(
        slept(Duration::seconds(30), StdDuration::from_secs(30)),
        None
    );
    assert_eq!(
        slept(Duration::seconds(100), StdDuration::from_secs(30)),
        None
    );
    assert_eq!(
        slept(Duration::seconds(3630), StdDuration::from_secs(30)),
        Some(StdDuration::from_secs(3600))
    );
    assert_eq!(
        slept(Duration::seconds(-5), StdDuration::from_secs(1)),
        None
    );
    assert_eq!(describe_span(StdDuration::from_secs(20)), "1 min");
    assert_eq!(describe_span(StdDuration::from_secs(3 * 3600)), "3 h");
    assert_eq!(
        describe_span(StdDuration::from_secs(26 * 3600)),
        "1 day 2 h"
    );
}

/// ADR-0054: an event raised by a run of the pipeline a trigger starts is
/// recorded but does not start that pipeline again; from another pipeline
/// it does.
#[test]
fn an_event_raised_by_a_run_of_the_same_pipeline_does_not_start_it_again() {
    let f = Fixture::new();
    f.svc
        .save_trigger(
            "e",
            "Orders",
            &on_event("orders_ready"),
            true,
            &pipeline("orders"),
            "/p",
            2,
        )
        .expect("save");
    f.clock.advance(Duration::seconds(1));
    let own = format!(
        "{} (notebooks/load.ipynb)",
        hds_runtime::event_source_of_pipeline("orders")
    );
    f.svc.raise_event("orders_ready", &own).expect("raise");
    let r = f.step();
    assert!(r.started.is_empty(), "a loop is not started");
    let (decision, reason) = f.reasons("e")[0].clone();
    assert_eq!(decision, "skipped");
    assert!(
        reason.contains("a run of this pipeline raised it"),
        "{reason}"
    );

    // A pipeline whose id only starts the same is another pipeline.
    f.clock.advance(Duration::seconds(1));
    let other = format!(
        "{} (scripts/x.py)",
        hds_runtime::event_source_of_pipeline("orders_daily")
    );
    f.svc.raise_event("orders_ready", &other).expect("raise");
    let r = f.step();
    assert_eq!(r.started.len(), 1);
    assert!(
        f.reasons("e")[1]
            .1
            .ends_with("from a run of pipeline orders_daily (scripts/x.py)")
    );
}
