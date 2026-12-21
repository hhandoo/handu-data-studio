//! Scheduled jobs: triggers dispatched to pipeline runs, limits, run now,
//! turning off and removing, recovery after a stop, and previews.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration as StdDuration;

use chrono::{Duration, TimeZone, Utc};
use hds_runtime::*;
use hds_scheduler::{
    Clock, Ledger, ManualClock, MissedRunPolicy, Schedule, TargetRow, TriggerDefinition,
};
use parking_lot::Mutex;

/// Activities wait while the gate is closed (or until cancelled).
struct GateHost {
    open: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    fail: bool,
}

impl ActivityHost for GateHost {
    fn run(&self, _: &Activity, ctx: &ActivityContext) -> Result<serde_json::Value, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        while !self.open.load(Ordering::SeqCst) {
            if ctx.cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            std::thread::sleep(StdDuration::from_millis(5));
        }
        if self.fail {
            Err("the table is missing".into())
        } else {
            Ok(serde_json::json!({ "statements": 1 }))
        }
    }
}

struct Jobs {
    open: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    fail: AtomicBool,
    hosted: Mutex<Vec<(i64, String)>>,
    finished: Mutex<Vec<i64>>,
}

impl Jobs {
    fn new(open: bool) -> Arc<Self> {
        Arc::new(Self {
            open: Arc::new(AtomicBool::new(open)),
            calls: Arc::new(AtomicUsize::new(0)),
            fail: AtomicBool::new(false),
            hosted: Mutex::new(Vec::new()),
            finished: Mutex::new(Vec::new()),
        })
    }
}

impl JobHost for Jobs {
    fn host_for(&self, run_id: i64, target: &TargetRow) -> Arc<dyn ActivityHost> {
        self.hosted
            .lock()
            .push((run_id, target.project_path.clone()));
        Arc::new(GateHost {
            open: self.open.clone(),
            calls: self.calls.clone(),
            fail: self.fail.load(Ordering::SeqCst),
        })
    }

    fn finished(&self, run_id: i64) {
        self.finished.lock().push(run_id);
    }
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

fn every_minute(clock: &ManualClock) -> TriggerDefinition {
    TriggerDefinition::new(Schedule::Interval {
        every_secs: 60,
        anchor: clock.now(),
    })
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    clock: ManualClock,
    store: Arc<RunStore>,
    jobs: Arc<Jobs>,
    svc: Arc<JobService>,
}

fn service(
    dir: &tempfile::TempDir,
    clock: &ManualClock,
    store: &Arc<RunStore>,
    jobs: &Arc<Jobs>,
    holder: &str,
    limit: usize,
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
        holder,
        jobs.clone(),
        Arc::new(NoSleep),
        limit,
    ))
}

fn fixture(open: bool, limit: usize) -> Fixture {
    let dir = tempfile::tempdir().expect("tmp");
    let clock = ManualClock::new(Utc.with_ymd_and_hms(2026, 3, 2, 8, 0, 0).unwrap());
    let path = dir.path().join("runtime.sqlite");
    let store = Arc::new(
        RunStore::open(&path, &dir.path().join("backups"), Arc::new(clock.clone())).expect("store"),
    );
    let jobs = Jobs::new(open);
    let svc = service(&dir, &clock, &store, &jobs, "app:1", limit);
    Fixture {
        _dir: dir,
        path,
        clock,
        store,
        jobs,
        svc,
    }
}

fn settle(svc: &JobService) {
    assert!(
        svc.wait_idle(StdDuration::from_secs(10)),
        "runs did not finish"
    );
}

#[test]
fn due_occurrences_run_the_pinned_version_and_the_history_explains_them() {
    let f = fixture(true, 2);
    let mut p = pipeline("nightly");
    let version = f
        .svc
        .save_trigger(
            "t1",
            "Every minute",
            &every_minute(&f.clock),
            true,
            &p,
            "/projects/sales",
            1,
        )
        .expect("save");
    assert_eq!(version, 1);

    // Nothing is due yet.
    let r = f.svc.step().expect("step");
    assert!(r.tick.leader);
    assert!(r.started.is_empty());
    let info = f.svc.triggers().expect("list");
    assert_eq!(
        info[0].next_run,
        Some(f.clock.now() + Duration::seconds(60))
    );
    assert_eq!(info[0].version, Some(1));

    // The pipeline is edited and published again; the trigger keeps version 1.
    p.activities[0].name = "Load the table".into();
    p.description = "changed".into();
    let v2 = f.store.publish(&p).expect("publish");
    assert_eq!(v2.version, 2);

    f.clock.advance(Duration::seconds(61));
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    settle(&f.svc);
    let (_, run_id) = r.started[0];
    let run = f.store.run(run_id).expect("run");
    assert_eq!(run.version, 1, "the pinned version runs, not the latest");
    assert_eq!(run.status, "succeeded");
    assert_eq!(run.started_by, "schedule: Every minute");
    assert_eq!(
        f.jobs.hosted.lock().as_slice(),
        &[(run_id, "/projects/sales".to_string())]
    );
    assert_eq!(f.jobs.finished.lock().as_slice(), &[run_id]);

    let h = f.svc.history("t1", 10).expect("history");
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].decision, "run");
    assert_eq!(h[0].reason, "due");
    assert_eq!(h[0].request_state.as_deref(), Some("succeeded"));
    assert_eq!(h[0].run_id, Some(run_id));
    assert_eq!(h[0].run_status.as_deref(), Some("succeeded"));

    // A failing run fails its request too, with the run's message.
    f.jobs.fail.store(true, Ordering::SeqCst);
    f.clock.advance(Duration::seconds(60));
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    settle(&f.svc);
    let h = f.svc.history("t1", 10).expect("history");
    assert_eq!(h[0].request_state.as_deref(), Some("failed"));
    assert_eq!(h[0].run_status.as_deref(), Some("failed"));
    assert!(
        h[0].run_message
            .as_deref()
            .unwrap_or("")
            .contains("the table is missing")
    );
    assert_eq!(
        f.svc.triggers().expect("list")[0]
            .last
            .as_ref()
            .and_then(|l| l.run_status.clone()),
        Some("failed".into())
    );

    // Saving the trigger again pins the latest version.
    let v = f
        .svc
        .save_trigger(
            "t1",
            "Every minute",
            &every_minute(&f.clock),
            true,
            &p,
            "/projects/sales",
            1,
        )
        .expect("save");
    assert_eq!(v, 2);
}

#[test]
fn runs_wait_for_the_global_and_per_trigger_limits() {
    let f = fixture(false, 2);
    let mut catch_up = every_minute(&f.clock);
    catch_up.missed = MissedRunPolicy::RunAll { max: 3 };
    f.svc
        .save_trigger("a", "A", &catch_up, true, &pipeline("pa"), "/p", 1)
        .expect("save a");
    f.svc
        .save_trigger(
            "b",
            "B",
            &every_minute(&f.clock),
            true,
            &pipeline("pb"),
            "/p",
            1,
        )
        .expect("save b");
    f.svc
        .save_trigger(
            "c",
            "C",
            &every_minute(&f.clock),
            true,
            &pipeline("pc"),
            "/p",
            1,
        )
        .expect("save c");

    // Three minutes pass: a has 3 runs queued (catch-up), b and c one each.
    f.clock.advance(Duration::seconds(181));
    let r = f.svc.step().expect("step");
    assert_eq!(r.tick.queued.len(), 5);
    // Global limit 2: the oldest request of `a` and then `b` (a's second
    // waits for its first because a allows one run at a time).
    assert_eq!(r.started.len(), 2);
    let running: Vec<String> = f.svc.running_runs().into_iter().map(|(t, _)| t).collect();
    assert!(
        running.contains(&"a".to_string()) && running.contains(&"b".to_string()),
        "{running:?}"
    );
    assert_eq!(f.svc.status().queued, 3);

    // Nothing more starts while they run.
    assert!(f.svc.step().expect("step").started.is_empty());

    f.jobs.open.store(true, Ordering::SeqCst);
    settle(&f.svc);
    let mut started = 0;
    for _ in 0..5 {
        started += f.svc.step().expect("step").started.len();
        settle(&f.svc);
    }
    assert_eq!(started, 3);
    assert_eq!(f.store.runs("pa", 10).expect("runs").len(), 3);
    assert_eq!(f.store.runs("pc", 10).expect("runs").len(), 1);
    assert_eq!(f.svc.status().queued, 0);
}

#[test]
fn run_now_turning_off_and_removing_a_trigger() {
    let f = fixture(true, 2);
    f.svc
        .save_trigger(
            "t",
            "Hourly load",
            &every_minute(&f.clock),
            false,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    assert_eq!(
        f.svc.triggers().expect("list")[0].next_run,
        None,
        "off: never due"
    );

    // Run now works while the trigger is off (to try it out).
    f.svc.run_now("t").expect("run now");
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    settle(&f.svc);
    let run = f.store.run(r.started[0].1).expect("run");
    assert_eq!(run.started_by, "run now: Hourly load");
    let h = f.svc.history("t", 5).expect("history");
    assert!(h[0].key.starts_with("manual:"));
    assert_eq!(h[0].reason, "run now, by you");

    // Turned on, a scheduled run is queued; turned off before it starts, it
    // is cancelled with a reason.
    f.svc.set_enabled("t", true).expect("on");
    f.clock.advance(Duration::seconds(61));
    f.jobs.open.store(false, Ordering::SeqCst);
    // A run now holds the only slot, so the scheduled one waits in the queue.
    f.svc.run_now("t").expect("run now");
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    assert_eq!(f.svc.status().queued, 1);
    f.svc.set_enabled("t", false).expect("off");
    f.jobs.open.store(true, Ordering::SeqCst);
    settle(&f.svc);
    let r = f.svc.step().expect("step");
    assert!(r.started.is_empty());
    assert_eq!(r.dropped.len(), 1);
    assert!(r.dropped[0].1.contains("turned off"));
    let events = f.svc.events(Some("t"), 20).expect("events");
    assert!(
        events.iter().any(|e| e.kind == "request_cancelled"),
        "{events:?}"
    );
    assert!(events.iter().any(|e| e.kind == "disabled"));

    // Removing it cancels a run in progress; its history stays.
    f.svc.set_enabled("t", true).expect("on");
    f.jobs.open.store(false, Ordering::SeqCst);
    f.svc.run_now("t").expect("run now");
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    f.svc.delete_trigger("t").expect("delete");
    settle(&f.svc);
    assert_eq!(
        f.store.run(r.started[0].1).expect("run").status,
        "cancelled"
    );
    assert!(f.svc.triggers().expect("list").is_empty());
    assert!(f.svc.history("t", 50).expect("history").len() >= 3);
    assert!(f.svc.run_now("t").is_err(), "a removed trigger cannot run");
}

#[test]
fn requests_left_running_by_a_stopped_process_are_failed_on_start() {
    let f = fixture(false, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            true,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    f.svc.run_now("t").expect("run now");
    let r = f.svc.step().expect("step");
    let run_id = r.started[0].1;
    // The process "stops" with the run in progress: nothing is closed, but
    // the OS lets its host lock go, as it does for a process that exits.
    f.store.release_host();
    std::mem::forget(f.svc);

    let dir = f._dir;
    let store = Arc::new(
        RunStore::open(
            &f.path,
            &dir.path().join("backups"),
            Arc::new(f.clock.clone()),
        )
        .expect("reopen"),
    );
    assert_eq!(store.run(run_id).expect("run").status, "interrupted");
    // The old process's lease has to expire before the new one leads.
    f.clock.advance(Duration::seconds(120));
    let jobs = Jobs::new(true);
    let svc = service(&dir, &f.clock, &store, &jobs, "app:2", 2);
    assert_eq!(svc.recover().expect("recover"), 1);
    let h = svc.history("t", 5).expect("history");
    assert_eq!(h[0].request_state.as_deref(), Some("failed"));
    assert_eq!(h[0].run_status.as_deref(), Some("interrupted"));
    assert!(
        svc.events(Some("t"), 5)
            .expect("events")
            .iter()
            .any(|e| e.kind == "abandoned")
    );
    f.jobs.open.store(true, Ordering::SeqCst);
}

#[test]
fn a_second_instance_does_not_dispatch_while_the_first_holds_the_lease() {
    let f = fixture(true, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            true,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    assert!(f.svc.step().expect("step").tick.leader);
    let other = service(&f._dir, &f.clock, &f.store, &f.jobs, "app:2", 2);
    f.svc.run_now("t").expect("run now");
    let r = other.step().expect("step");
    assert!(!r.tick.leader);
    assert!(r.started.is_empty());
    assert!(!other.status().leader);
    let r = f.svc.step().expect("step");
    assert_eq!(r.started.len(), 1);
    settle(&f.svc);

    // A clean stop gives the lease up at once.
    f.svc.stop(StdDuration::from_secs(5));
    assert!(other.step().expect("step").tick.leader);
}

#[test]
fn the_loop_runs_due_work_and_stops_cleanly() {
    let f = fixture(true, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            false,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    f.svc.start_loop().expect("start");
    assert!(f.svc.status().looping);
    f.svc.run_now("t").expect("run now");
    let deadline = std::time::Instant::now() + StdDuration::from_secs(10);
    while f
        .store
        .runs("p", 5)
        .expect("runs")
        .first()
        .map(|r| r.status.as_str())
        != Some("succeeded")
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the loop did not run the request"
        );
        std::thread::sleep(StdDuration::from_millis(20));
    }
    f.svc.stop(StdDuration::from_secs(5));
    assert!(!f.svc.status().looping);

    // Started again in the same process, a run of its own that is still going
    // is not mistaken for one a stopped process abandoned.
    f.jobs.open.store(false, Ordering::SeqCst);
    f.svc.run_now("t").expect("run now");
    assert_eq!(f.svc.step().expect("step").started.len(), 1);
    f.svc.start_loop().expect("start again");
    f.jobs.open.store(true, Ordering::SeqCst);
    settle(&f.svc);
    let h = f.svc.history("t", 5).expect("history");
    assert_eq!(h[0].request_state.as_deref(), Some("succeeded"));
    assert!(
        !f.svc
            .events(Some("t"), 20)
            .expect("events")
            .iter()
            .any(|e| e.kind == "abandoned")
    );
    f.svc.stop(StdDuration::from_secs(5));
}

#[test]
fn saving_checks_the_trigger_and_previews_follow_the_active_period() {
    let f = fixture(true, 2);
    let cron = |expr: &str| {
        TriggerDefinition::new(Schedule::Cron {
            expression: expr.into(),
            timezone: "Europe/Berlin".into(),
            dst: Default::default(),
        })
    };
    let p = pipeline("p");
    assert!(
        f.svc
            .save_trigger("t", "  ", &cron("0 9 * * *"), true, &p, "/p", 1)
            .is_err()
    );
    assert!(
        f.svc
            .save_trigger("t", "Bad", &cron("61 9 * * *"), true, &p, "/p", 1)
            .is_err()
    );
    assert!(
        f.svc
            .save_trigger("t", "Many", &cron("0 9 * * *"), true, &p, "/p", 17)
            .is_err()
    );
    let mut broken = p.clone();
    broken.activities.push(broken.activities[0].clone());
    assert!(
        f.svc
            .save_trigger("t", "Dup", &cron("0 9 * * *"), true, &broken, "/p", 1)
            .is_err()
    );
    let mut backwards = cron("0 9 * * *");
    backwards.active_from = Some(f.clock.now() + Duration::days(2));
    backwards.active_until = Some(f.clock.now() + Duration::days(1));
    assert!(
        f.svc
            .save_trigger("t", "Backwards", &backwards, true, &p, "/p", 1)
            .is_err()
    );
    assert!(
        f.svc.triggers().expect("list").is_empty(),
        "nothing was saved"
    );

    // 09:00 in Berlin is 08:00 UTC in winter (CET) and 07:00 UTC from 29 March (CEST).
    let mut def = cron("0 9 * * 1-5");
    def.active_until = Some(Utc.with_ymd_and_hms(2026, 3, 31, 0, 0, 0).unwrap());
    let next = preview(
        &def,
        Utc.with_ymd_and_hms(2026, 3, 26, 12, 0, 0).unwrap(),
        10,
    )
    .expect("preview");
    let at: Vec<String> = next.iter().map(|o| o.scheduled_for.to_rfc3339()).collect();
    assert_eq!(
        at,
        vec![
            "2026-03-27T08:00:00+00:00", // Friday
            "2026-03-30T07:00:00+00:00", // Monday, after the change to summer time
        ]
    );
    def.active_from = Some(Utc.with_ymd_and_hms(2026, 3, 30, 0, 0, 0).unwrap());
    let next = preview(
        &def,
        Utc.with_ymd_and_hms(2026, 3, 26, 12, 0, 0).unwrap(),
        10,
    )
    .expect("preview");
    assert_eq!(next.len(), 1);
    assert!(preview(&cron("not cron"), f.clock.now(), 3).is_err());
}

#[test]
fn a_process_that_starts_leaves_the_runs_of_a_live_process_alone() {
    let f = fixture(false, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            true,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    f.svc.run_now("t").expect("run now");
    let run_id = f.svc.step().expect("step").started[0].1;
    assert_eq!(
        f.store.run_host(run_id).expect("host").as_deref(),
        Some(f.store.host())
    );

    // A second process (say, the app while the background runtime runs)
    // opens the same database and recovers: the run is not its to end.
    let store2 = Arc::new(
        RunStore::open_as(
            &f.path,
            &f._dir.path().join("backups"),
            Arc::new(f.clock.clone()),
            "app:2",
        )
        .expect("second store"),
    );
    assert_eq!(store2.run(run_id).expect("run").status, "running");
    let other = service(&f._dir, &f.clock, &store2, &f.jobs, "app:2", 2);
    assert_eq!(other.recover().expect("recover"), 0);
    assert!(store2.recover_orphans().expect("recover").is_empty());
    assert_eq!(
        other.history("t", 5).expect("history")[0]
            .request_state
            .as_deref(),
        Some("dispatched")
    );

    // The first process finishes its run as usual.
    f.jobs.open.store(true, Ordering::SeqCst);
    settle(&f.svc);
    let h = other.history("t", 5).expect("history");
    assert_eq!(h[0].request_state.as_deref(), Some("succeeded"));
    assert_eq!(h[0].run_status.as_deref(), Some("succeeded"));

    // Two stores cannot claim the same host.
    assert!(
        RunStore::open_as(
            &f.path,
            &f._dir.path().join("backups"),
            Arc::new(f.clock.clone()),
            "app:2",
        )
        .is_err()
    );
}

#[test]
fn a_deferring_service_hands_the_lease_over_once_its_runs_end() {
    let f = fixture(false, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            true,
            &pipeline("p"),
            "/p",
            1,
        )
        .expect("save");
    f.svc.run_now("t").expect("run now");
    assert_eq!(f.svc.step().expect("step").started.len(), 1);

    let defer = Arc::new(AtomicBool::new(true));
    let d = defer.clone();
    f.svc
        .set_defer(Some(Box::new(move || d.load(Ordering::SeqCst))));
    let other = service(&f._dir, &f.clock, &f.store, &f.jobs, "runtime:1", 2);

    // With a run in progress the lease is kept (not renewed) ...
    let r = f.svc.step().expect("step");
    assert!(!r.tick.leader && r.started.is_empty());
    assert!(f.svc.status().deferred);
    assert!(!other.step().expect("step").tick.leader);

    // ... and given up at the first step once the run ended.
    f.jobs.open.store(true, Ordering::SeqCst);
    settle(&f.svc);
    f.svc.step().expect("step");
    assert!(other.step().expect("step").tick.leader);

    // While deferring, queued requests wait for the leader.
    f.svc.run_now("t").expect("run now");
    assert!(f.svc.step().expect("step").started.is_empty());
    assert_eq!(other.step().expect("step").started.len(), 1);
    settle(&other);

    // Once the other process is gone, the service leads again.
    other.stop(StdDuration::from_secs(5));
    defer.store(false, Ordering::SeqCst);
    assert!(f.svc.step().expect("step").tick.leader);
    assert!(!f.svc.status().deferred);
}

#[test]
fn the_calendar_lists_runs_in_range_with_window_notes_and_saving_checks_windows() {
    let at = |d: u32, h: u32| {
        Utc.with_ymd_and_hms(2027, 1, d, h, 0, 0)
            .single()
            .expect("t")
    };
    let mut def = TriggerDefinition::new(Schedule::Cron {
        expression: "0 */6 * * *".into(),
        timezone: "UTC".into(),
        dst: Default::default(),
    });
    def.maintenance = vec![hds_scheduler::MaintenanceWindow {
        name: "Backups".into(),
        days: vec!["sun".into()],
        start: "05:00".into(),
        end: "07:00".into(),
        time_zone: "UTC".into(),
        action: hds_scheduler::WindowAction::Skip,
    }];
    // Saturday 2 January 18:00 to Sunday 3 January 18:00 (exclusive start).
    let list = calendar(&def, at(2, 18), at(3, 18), 100).expect("calendar");
    let times: Vec<_> = list.iter().map(|(o, _)| o.scheduled_for).collect();
    assert_eq!(times, [at(3, 0), at(3, 6), at(3, 12), at(3, 18)]);
    assert_eq!(list[0].1, None);
    assert_eq!(
        list[1].1.as_deref(),
        Some("skipped: due in the maintenance window \"Backups\"")
    );
    // The limit and the active period cut the list; event triggers have none.
    assert_eq!(
        calendar(&def, at(2, 18), at(3, 18), 2).expect("cut").len(),
        2
    );
    def.active_until = Some(at(3, 6));
    assert_eq!(
        calendar(&def, at(2, 18), at(3, 18), 100).expect("ok").len(),
        2
    );
    let event = TriggerDefinition::new(Schedule::AppStart);
    assert!(
        calendar(&event, at(2, 18), at(3, 18), 100)
            .expect("ok")
            .is_empty()
    );

    // Saving refuses a broken window, and windows on event triggers.
    let f = fixture(true, 2);
    let p = pipeline("p");
    let mut bad = def.clone();
    bad.active_until = None;
    bad.maintenance[0].start = "5am".into();
    let e = f
        .svc
        .save_trigger("t", "Bad window", &bad, true, &p, "/p", 1)
        .expect_err("refused");
    assert!(e.to_string().contains("is not HH:MM"), "{e}");
    let mut on_event = TriggerDefinition::new(Schedule::AppStart);
    on_event.maintenance = def.maintenance.clone();
    let e = f
        .svc
        .save_trigger("t", "Event", &on_event, true, &p, "/p", 1)
        .expect_err("refused");
    assert!(e.to_string().contains("timed schedules only"), "{e}");
}

#[test]
fn draining_starts_nothing_new_and_waits_for_runs_in_progress() {
    let f = fixture(false, 2);
    f.svc
        .save_trigger(
            "t",
            "T",
            &every_minute(&f.clock),
            true,
            &pipeline("p"),
            "/p",
            2,
        )
        .expect("save");
    f.svc.run_now("t").expect("run now");
    assert_eq!(f.svc.step().expect("step").started.len(), 1);

    // A run that does not end in time: the drain says so.
    assert!(!f.svc.drain(StdDuration::from_millis(100)));
    // Draining, it starts nothing new, even what is queued.
    f.svc.run_now("t").expect("run now");
    let r = f.svc.step().expect("step");
    assert!(r.started.is_empty() && !r.tick.leader);
    assert!(f.svc.status().deferred);

    // The run in progress ends during a drain: it returns true.
    let svc = f.svc.clone();
    let waiter = std::thread::spawn(move || svc.drain(StdDuration::from_secs(10)));
    std::thread::sleep(StdDuration::from_millis(50));
    f.jobs.open.store(true, Ordering::SeqCst);
    assert!(waiter.join().expect("join"));
    assert_eq!(f.store.runs("p", 10).expect("runs")[0].status, "succeeded");

    // The lease is handed over, and another process runs what was queued.
    f.svc.step().expect("step");
    let other = service(&f._dir, &f.clock, &f.store, &f.jobs, "runtime:2", 2);
    assert_eq!(other.step().expect("step").started.len(), 1);
    settle(&other);
}
