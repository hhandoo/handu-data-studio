//! Accelerated soak test of the job service (Phase 11): a week of scheduled
//! work on a simulated clock, stepped one minute at a time, with a restart in
//! the middle of the week, a three-hour sleep, failing runs and a change of
//! clocks for summer time.
//!
//! The clock is simulated, so this checks the scheduling logic and the stored
//! state over a week of work in seconds. It does not show how a real process
//! behaves over seven real days (OS timers, sleep, memory over time); see
//! TEST_REPORT.md.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, TimeZone, Timelike, Utc};
use hds_runtime::*;
use hds_scheduler::{Clock, Ledger, ManualClock, Schedule, TargetRow, TriggerDefinition};
use parking_lot::Mutex;

struct Host {
    fail: bool,
}

impl ActivityHost for Host {
    fn run(&self, _: &Activity, _: &ActivityContext) -> Result<serde_json::Value, String> {
        if self.fail {
            Err("the source table is missing".into())
        } else {
            Ok(serde_json::json!({ "statements": 1 }))
        }
    }
}

#[derive(Default)]
struct Jobs {
    finished: Mutex<Vec<i64>>,
}

impl JobHost for Jobs {
    fn host_for(&self, _: i64, target: &TargetRow) -> Arc<dyn ActivityHost> {
        Arc::new(Host {
            fail: target.project_path == "/fail",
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

fn service(
    dir: &std::path::Path,
    clock: &ManualClock,
    store: &Arc<RunStore>,
    jobs: &Arc<Jobs>,
    holder: &str,
) -> Arc<JobService> {
    let ledger = Ledger::open(&dir.join("runtime.sqlite"), &dir.join("backups")).expect("ledger");
    Arc::new(JobService::new(
        ledger,
        store.clone(),
        Arc::new(clock.clone()),
        holder,
        jobs.clone(),
        Arc::new(NoSleep),
        4,
    ))
}

/// A line of `/proc/self/status` (Linux), for the report.
fn proc_status(field: &str) -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines()
        .find(|l| l.starts_with(field))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

#[test]
fn a_week_of_scheduled_work_runs_every_occurrence_once() {
    let dir = tempfile::tempdir().expect("tmp");
    // Wednesday 25 March 2026; the UK changes to summer time on Sunday 29th.
    let start = Utc.with_ymd_and_hms(2026, 3, 25, 0, 0, 0).unwrap();
    let end = start + Duration::days(7);
    let restart_at = start + Duration::days(3) + Duration::hours(12);
    let sleep_from = start + Duration::days(5) + Duration::hours(1);
    let sleep_to = sleep_from + Duration::hours(3);
    let clock = ManualClock::new(start);
    let store = Arc::new(
        RunStore::open(
            &dir.path().join("runtime.sqlite"),
            &dir.path().join("backups"),
            Arc::new(clock.clone()),
        )
        .expect("store"),
    );
    let jobs = Arc::new(Jobs::default());
    let mut svc = service(dir.path(), &clock, &store, &jobs, "app:1");

    let triggers: [(&str, Schedule, &str); 4] = [
        (
            "quarter",
            Schedule::Interval {
                every_secs: 15 * 60,
                anchor: start,
            },
            "/sales",
        ),
        (
            "six-hourly",
            Schedule::Cron {
                expression: "0 */6 * * *".into(),
                timezone: "UTC".into(),
                dst: Default::default(),
            },
            "/sales",
        ),
        (
            "london-morning",
            Schedule::Cron {
                expression: "0 6 * * *".into(),
                timezone: "Europe/London".into(),
                dst: Default::default(),
            },
            "/sales",
        ),
        (
            "hourly-failing",
            Schedule::Interval {
                every_secs: 3600,
                anchor: start,
            },
            "/fail",
        ),
    ];
    for (id, schedule, project) in &triggers {
        svc.save_trigger(
            id,
            id,
            &TriggerDefinition::new(schedule.clone()),
            true,
            &pipeline(id),
            project,
            1,
        )
        .expect("save");
    }

    let threads_before = proc_status("Threads:");
    let rss_before = proc_status("VmRSS:");
    let began = Instant::now();
    let mut steps = 0u32;
    let mut restarted = false;
    let mut slept = false;
    while clock.now() < end {
        if !slept && clock.now() == sleep_from {
            // The computer sleeps for three hours: no steps in between.
            clock.set(sleep_to);
            slept = true;
        } else {
            clock.advance(Duration::minutes(1));
        }
        if !restarted && clock.now() == restart_at {
            // The app is closed and started again (a clean stop).
            svc.stop(StdDuration::from_secs(5));
            svc = service(dir.path(), &clock, &store, &jobs, "app:2");
            svc.recover().expect("recover");
            restarted = true;
        }
        svc.step().expect("step");
        assert!(
            svc.wait_idle(StdDuration::from_secs(10)),
            "runs did not finish at {}",
            clock.now()
        );
        steps += 1;
    }
    let elapsed = began.elapsed();
    assert!(restarted && slept);

    // Every occurrence is decided once, and the decisions add up.
    let mut total_runs = 0usize;
    let mut expect = |id: &str, runs: usize, skipped: usize, status: &str| {
        let h = svc.history(id, 100_000).expect("history");
        let keys: HashSet<&str> = h.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys.len(), h.len(), "{id}: an occurrence was decided twice");
        let ran: Vec<_> = h.iter().filter(|r| r.decision == "run").collect();
        let skip = h.iter().filter(|r| r.decision == "skipped").count();
        assert_eq!(
            (ran.len(), skip),
            (runs, skipped),
            "{id}: runs and skipped occurrences"
        );
        for r in &ran {
            assert_eq!(
                r.request_state.as_deref(),
                Some(status),
                "{id} at {}",
                r.scheduled_for
            );
            assert_eq!(
                r.run_status.as_deref(),
                Some(status),
                "{id} at {}",
                r.scheduled_for
            );
        }
        let runs_stored = store.runs(id, 100_000).expect("runs");
        assert_eq!(runs_stored.len(), runs, "{id}: stored runs");
        assert!(runs_stored.iter().all(|r| r.status == status));
        total_runs += runs;
        ran.iter()
            .map(|r| r.scheduled_for)
            .collect::<Vec<DateTime<Utc>>>()
    };
    // 672 quarter hours; the 11 inside the sleep are skipped, and the one at
    // wake-up is on time, so it also serves as the catch-up.
    expect("quarter", 661, 11, "succeeded");
    // 4 a day, none of them in the sleep.
    expect("six-hourly", 28, 0, "succeeded");
    // 168 hours; 02:00 and 03:00 fall in the sleep, 04:00 is on time.
    expect("hourly-failing", 166, 2, "failed");
    // 06:00 in London: 06:00 UTC before the clocks change, 05:00 UTC after.
    let mut mornings = expect("london-morning", 7, 0, "succeeded");
    mornings.sort();
    let hours: Vec<u32> = mornings.iter().map(|t| t.hour()).collect();
    assert_eq!(hours, vec![6, 6, 6, 6, 5, 5, 5], "{mornings:?}");

    // Nothing is left running or waiting, and every run told the host.
    assert!(svc.running_runs().is_empty());
    assert_eq!(jobs.finished.lock().len(), total_runs);
    let finished: HashSet<i64> = jobs.finished.lock().iter().copied().collect();
    assert_eq!(finished.len(), total_runs, "a run was finished twice");
    svc.stop(StdDuration::from_secs(5));

    let threads_after = proc_status("Threads:");
    let rss_after = proc_status("VmRSS:");
    let db_bytes = std::fs::metadata(dir.path().join("runtime.sqlite"))
        .map(|m| m.len())
        .unwrap_or(0)
        + std::fs::metadata(dir.path().join("runtime.sqlite-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
    eprintln!(
        "soak: {steps} steps, {total_runs} runs in {:.1} s; runtime.sqlite {} KiB ({} bytes a run); \
         threads {:?} -> {:?}; RSS {:?} -> {:?} KiB",
        elapsed.as_secs_f64(),
        db_bytes / 1024,
        db_bytes / total_runs as u64,
        threads_before,
        threads_after,
        rss_before,
        rss_after,
    );
    // Run threads end with their runs: no more threads than at the start,
    // allowing for the test harness's own.
    if let (Some(b), Some(a)) = (threads_before, threads_after) {
        assert!(a <= b + 2, "threads grew from {b} to {a}");
    }
}
