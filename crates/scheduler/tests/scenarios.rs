//! Deterministic scheduler scenarios against a real `runtime.sqlite`, with
//! an injected clock: normal operation, downtime and missed runs, crashes
//! between detection and commit, competing schedulers, clock jumps, DST.

use chrono::{DateTime, Duration, TimeZone, Utc};
use hds_scheduler::{
    Clock, DetectedEvent, DstPolicy, FoldPolicy, GapPolicy, Ledger, LedgerError, MaintenanceWindow,
    ManualClock, MissedRunPolicy, Schedule, Scheduler, SchedulerConfig, TriggerDefinition,
    UpstreamOutcome, WindowAction, plan,
};

fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, 0)
        .single()
        .expect("valid time")
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("temp dir"),
        }
    }

    fn ledger(&self) -> Ledger {
        Ledger::open(
            &self.dir.path().join("runtime.sqlite"),
            &self.dir.path().join("backups"),
        )
        .expect("opens")
    }

    fn scheduler(&self, holder: &str, clock: &ManualClock) -> Scheduler<ManualClock> {
        Scheduler::new(self.ledger(), clock.clone(), SchedulerConfig::new(holder))
    }
}

fn every_15_min(missed: MissedRunPolicy) -> TriggerDefinition {
    let mut def = TriggerDefinition::new(Schedule::Cron {
        expression: "*/15 * * * *".into(),
        timezone: "UTC".into(),
        dst: DstPolicy::default(),
    });
    def.missed = missed;
    def
}

fn queued_keys(s: &Scheduler<ManualClock>) -> Vec<String> {
    s.ledger()
        .requests("queued", 1000)
        .expect("reads")
        .into_iter()
        .map(|r| r.occurrence_key)
        .collect()
}

#[test]
fn runs_each_occurrence_once_as_time_passes() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    let mut s = env.scheduler("a", &clock);
    s.ledger()
        .upsert_trigger(
            "t1",
            "Every 15 min",
            &every_15_min(MissedRunPolicy::RunLatest),
            true,
            clock.now_utc(),
        )
        .expect("saved");

    let r = s.tick().expect("ticks");
    assert!(r.leader);
    assert!(
        r.queued.is_empty(),
        "a new trigger does not run for the past"
    );
    assert_eq!(r.next_wake, Some(utc(2026, 6, 1, 9, 15)));

    for minute in [5, 15, 16, 29, 30, 44, 45] {
        clock.set(utc(2026, 6, 1, 9, minute));
        s.tick().expect("ticks");
    }
    assert_eq!(
        queued_keys(&s),
        vec![
            "2026-06-01T09:15:00Z",
            "2026-06-01T09:30:00Z",
            "2026-06-01T09:45:00Z"
        ]
    );
    let occ = s.ledger().occurrences("t1", 10).expect("reads");
    assert!(occ.iter().all(|o| o.decision == "run" && o.reason == "due"));
}

#[test]
fn downtime_follows_the_missed_run_policy_and_explains_itself() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    let mut s = env.scheduler("a", &clock);
    let now = clock.now_utc();
    s.ledger()
        .upsert_trigger(
            "latest",
            "",
            &every_15_min(MissedRunPolicy::RunLatest),
            true,
            now,
        )
        .expect("saved");
    s.ledger()
        .upsert_trigger("skip", "", &every_15_min(MissedRunPolicy::Skip), true, now)
        .expect("saved");
    s.ledger()
        .upsert_trigger(
            "all",
            "",
            &every_15_min(MissedRunPolicy::RunAll { max: 2 }),
            true,
            now,
        )
        .expect("saved");
    s.tick().expect("ticks");

    // Off for over 2 hours: 09:15 … 11:00 (8 occurrences) were all missed.
    clock.set(utc(2026, 6, 1, 11, 10));
    let r = s.tick().expect("ticks");
    let per = |t: &str| {
        r.queued
            .iter()
            .filter(|(id, _)| id == t)
            .map(|(_, k)| k.as_str())
            .collect::<Vec<_>>()
    };
    assert!(per("skip").is_empty());
    assert_eq!(
        per("latest"),
        vec!["2026-06-01T11:00:00Z"],
        "one catch-up run"
    );
    assert_eq!(
        per("all"),
        vec!["2026-06-01T10:45:00Z", "2026-06-01T11:00:00Z"]
    );
    assert_eq!(r.skipped, 8 + 7 + 6);

    // "Why didn't it run at 09:30?"
    let skipped = s.ledger().occurrences("skip", 20).expect("reads");
    let at_930 = skipped
        .iter()
        .find(|o| o.key == "2026-06-01T09:30:00Z")
        .expect("recorded");
    assert_eq!(at_930.decision, "skipped");
    assert!(at_930.reason.contains("missed-run policy"));
    let caught_up = s.ledger().occurrences("latest", 20).expect("reads");
    assert_eq!(
        caught_up
            .iter()
            .find(|o| o.key == "2026-06-01T11:00:00Z")
            .map(|o| o.reason.as_str()),
        Some("missed; run by the missed-run policy")
    );
    let events = s.ledger().events(Some("skip"), 5).expect("reads");
    assert!(
        events[0].detail.starts_with("8 missed occurrence(s)"),
        "{}",
        events[0].detail
    );
}

#[test]
fn a_crash_before_commit_loses_nothing_and_a_repeat_duplicates_nothing() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    {
        let mut s = env.scheduler("a", &clock);
        s.ledger()
            .upsert_trigger(
                "t1",
                "",
                &every_15_min(MissedRunPolicy::RunAll { max: 10 }),
                true,
                clock.now_utc(),
            )
            .expect("saved");
        s.tick().expect("ticks");
        // The process "crashes" at 09:20 after computing a plan but before
        // committing it: nothing of it is in the ledger.
        clock.set(utc(2026, 6, 1, 9, 20));
        let t = s.ledger().trigger("t1").expect("exists");
        let compiled = t.definition.schedule.compile().expect("compiles");
        let p = plan(
            &t.definition,
            &compiled,
            t.last_evaluated_at.expect("evaluated"),
            clock.now_utc(),
            1000,
        );
        assert_eq!(p.run.len(), 1);
        drop(s);
    }
    // A new process starts with the same holder name after the lease expired.
    clock.set(utc(2026, 6, 1, 9, 25));
    let mut s = env.scheduler("a", &clock);
    let r = s.tick().expect("ticks");
    assert_eq!(
        r.queued,
        vec![("t1".to_string(), "2026-06-01T09:15:00Z".to_string())],
        "the 09:15 run is not lost"
    );

    // Committing the same plan again (a retried transaction) adds nothing.
    let t = s.ledger().trigger("t1").expect("exists");
    let compiled = t.definition.schedule.compile().expect("compiles");
    let replay = plan(
        &t.definition,
        &compiled,
        utc(2026, 6, 1, 9, 0),
        clock.now_utc(),
        1000,
    );
    let again = s
        .ledger_mut()
        .commit_plan("a", "t1", &replay, clock.now_utc())
        .expect("commits");
    assert!(again.queued.is_empty());
    assert_eq!(again.duplicates, 1);
    assert_eq!(queued_keys(&s).len(), 1);
}

#[test]
fn only_one_scheduler_holds_the_lease() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    let mut a = env.scheduler("a", &clock);
    let mut b = env.scheduler("b", &clock);
    a.ledger()
        .upsert_trigger(
            "t1",
            "",
            &every_15_min(MissedRunPolicy::RunLatest),
            true,
            clock.now_utc(),
        )
        .expect("saved");
    assert!(a.tick().expect("ticks").leader);
    assert!(
        !b.tick().expect("ticks").leader,
        "b waits while a's lease is valid"
    );

    clock.set(utc(2026, 6, 1, 9, 15));
    let ra = a.tick().expect("ticks");
    let rb = b.tick().expect("ticks");
    assert_eq!(ra.queued.len(), 1);
    assert!(!rb.leader && rb.queued.is_empty());

    // a stops renewing (crashed); after the TTL b takes over and continues.
    clock.set(utc(2026, 6, 1, 9, 30) + Duration::seconds(10));
    let rb = b.tick().expect("ticks");
    assert!(rb.leader);
    assert_eq!(
        rb.queued,
        vec![("t1".to_string(), "2026-06-01T09:30:00Z".to_string())]
    );
    // a comes back: it cannot write any more.
    let ra = a.tick().expect("ticks");
    assert!(!ra.leader);
    let t = a.ledger().trigger("t1").expect("exists");
    let p = plan(
        &t.definition,
        &t.definition.schedule.compile().expect("compiles"),
        utc(2026, 6, 1, 9, 0),
        clock.now_utc(),
        100,
    );
    assert!(matches!(
        a.ledger_mut().commit_plan("a", "t1", &p, clock.now_utc()),
        Err(LedgerError::LeaseLost)
    ));
    assert_eq!(queued_keys(&b).len(), 2);

    // A clean shutdown releases the lease at once.
    b.shutdown().expect("released");
    assert!(a.tick().expect("ticks").leader);
}

#[test]
fn clock_jumps_never_rerun_and_forward_jumps_count_as_missed() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    let mut s = env.scheduler("a", &clock);
    s.ledger()
        .upsert_trigger(
            "t1",
            "",
            &every_15_min(MissedRunPolicy::RunLatest),
            true,
            clock.now_utc(),
        )
        .expect("saved");
    s.tick().expect("ticks");
    clock.set(utc(2026, 6, 1, 9, 31));
    s.tick().expect("ticks");
    assert_eq!(
        queued_keys(&s),
        vec!["2026-06-01T09:30:00Z"],
        "09:15 was missed (no tick), latest only"
    );

    // The clock is set back an hour: nothing runs again, and it says why.
    clock.advance(Duration::hours(-1));
    let r = s.tick().expect("ticks");
    assert_eq!(r.clock_went_back, vec!["t1".to_string()]);
    assert!(r.queued.is_empty());
    assert_eq!(
        r.next_wake,
        Some(utc(2026, 6, 1, 9, 45)),
        "it waits for the next unseen occurrence"
    );
    let events = s.ledger().events(Some("t1"), 1).expect("reads");
    assert_eq!(events[0].kind, "clock_went_back");
    // Time catches up: the next new occurrence runs normally.
    clock.set(utc(2026, 6, 1, 9, 45));
    assert_eq!(s.tick().expect("ticks").queued.len(), 1);

    // A jump forward by a day is downtime: missed-run policy applies.
    clock.advance(Duration::days(1));
    let r = s.tick().expect("ticks");
    assert_eq!(
        r.queued,
        vec![("t1".to_string(), "2026-06-02T09:45:00Z".to_string())]
    );
    assert_eq!(r.skipped, 95);
}

#[test]
fn dst_policies_hold_through_the_ledger() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 10, 24, 12, 0));
    let mut s = env.scheduler("a", &clock);
    let def = TriggerDefinition::new(Schedule::Cron {
        expression: "30 2 * * *".into(),
        timezone: "Europe/Berlin".into(),
        dst: DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Both,
        },
    });
    s.ledger()
        .upsert_trigger("fold", "", &def, true, clock.now_utc())
        .expect("saved");
    s.tick().expect("ticks");
    // Tick every 10 minutes through the night of the fall-back change.
    let mut t = clock.now_utc();
    while t < utc(2026, 10, 25, 6, 0) {
        t += Duration::minutes(10);
        clock.set(t);
        s.tick().expect("ticks");
    }
    assert_eq!(
        queued_keys(&s),
        vec!["2026-10-25T00:30:00Z", "2026-10-25T01:30:00Z"],
        "02:30 happens twice and both run"
    );
}

#[test]
fn tumbling_windows_backfill_in_order_and_backlogs_span_ticks() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 2, 0, 10));
    let mut s = Scheduler::new(
        env.ledger(),
        clock.clone(),
        SchedulerConfig {
            max_scan: 10,
            ..SchedulerConfig::new("a")
        },
    );
    let window = |missed| {
        let mut def = TriggerDefinition::new(Schedule::TumblingWindow {
            size_secs: 3600,
            start: utc(2026, 6, 1, 0, 0),
            delay_secs: 0,
        });
        def.missed = missed;
        def.backfill_from = Some(utc(2026, 6, 1, 0, 0));
        def
    };
    let now = clock.now_utc();
    s.ledger()
        .upsert_trigger(
            "backfill",
            "",
            &window(MissedRunPolicy::RunAll { max: 100 }),
            true,
            now,
        )
        .expect("saved");
    s.ledger()
        .upsert_trigger("skip", "", &window(MissedRunPolicy::Skip), true, now)
        .expect("saved");
    let mut ticks = 0;
    loop {
        let r = s.tick().expect("ticks");
        ticks += 1;
        if r.backlog.is_empty() {
            break;
        }
        assert_eq!(r.backlog, vec!["skip".to_string()]);
        assert_eq!(
            r.next_wake,
            Some(clock.now_utc()),
            "a backlog asks to be woken at once"
        );
        assert!(ticks < 10);
    }
    assert_eq!(ticks, 3, "24 skipped windows, 10 looked at per tick");
    let keys: Vec<String> = s
        .ledger()
        .requests("queued", 1000)
        .expect("reads")
        .into_iter()
        .filter(|r| r.trigger_id == "backfill")
        .map(|r| r.occurrence_key)
        .collect();
    assert_eq!(keys.len(), 24, "every window of the day is backfilled");
    assert_eq!(
        keys.first().map(String::as_str),
        Some("window:2026-06-01T00:00:00Z")
    );
    assert_eq!(
        keys.last().map(String::as_str),
        Some("window:2026-06-01T23:00:00Z")
    );
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "queued oldest first");
    let skipped = s.ledger().occurrences("skip", 100).expect("reads");
    assert_eq!(skipped.len(), 24);
    assert!(skipped.iter().all(|o| o.decision == "skipped"));
}

#[test]
fn disabled_and_invalid_triggers_and_request_states() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    let mut s = env.scheduler("a", &clock);
    let now = clock.now_utc();
    s.ledger()
        .upsert_trigger(
            "on",
            "",
            &every_15_min(MissedRunPolicy::RunLatest),
            true,
            now,
        )
        .expect("saved");
    s.ledger()
        .upsert_trigger(
            "off",
            "",
            &every_15_min(MissedRunPolicy::RunLatest),
            false,
            now,
        )
        .expect("saved");
    let bad = TriggerDefinition::new(Schedule::Cron {
        expression: "not cron".into(),
        timezone: "UTC".into(),
        dst: DstPolicy::default(),
    });
    s.ledger()
        .upsert_trigger("bad", "", &bad, true, now)
        .expect("saved");
    s.tick().expect("ticks");
    clock.set(utc(2026, 6, 1, 9, 15));
    let r = s.tick().expect("ticks");
    assert_eq!(
        r.queued.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
        vec!["on"]
    );
    assert_eq!(r.invalid.len(), 1);
    assert!(r.invalid[0].1.contains("invalid cron expression"));
    assert!(matches!(
        s.ledger().set_enabled("missing", true, now),
        Err(LedgerError::NoTrigger(_))
    ));

    let req = &s.ledger().requests("queued", 10).expect("reads")[0];
    assert!(
        s.ledger()
            .transition_request(req.id, "queued", "dispatched")
            .expect("updates")
    );
    assert!(
        !s.ledger()
            .transition_request(req.id, "queued", "dispatched")
            .expect("updates"),
        "taken only once"
    );
    assert!(
        s.ledger()
            .transition_request(req.id, "dispatched", "succeeded")
            .expect("updates")
    );
}

#[test]
fn the_ledger_survives_reopening_and_refuses_newer_schemas() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 9, 0));
    {
        let mut s = env.scheduler("a", &clock);
        s.ledger()
            .upsert_trigger(
                "t1",
                "Name",
                &every_15_min(MissedRunPolicy::Skip),
                true,
                clock.now_utc(),
            )
            .expect("saved");
        s.tick().expect("ticks");
        clock.set(utc(2026, 6, 1, 9, 15));
        s.tick().expect("ticks");
        s.shutdown().expect("released");
    }
    let s = env.scheduler("b", &clock);
    let t = s.ledger().trigger("t1").expect("exists");
    assert_eq!(t.name, "Name");
    assert_eq!(t.last_evaluated_at, Some(utc(2026, 6, 1, 9, 15)));
    assert_eq!(queued_keys(&s), vec!["2026-06-01T09:15:00Z"]);
    drop(s);

    let path = env.dir.path().join("runtime.sqlite");
    let conn = rusqlite::Connection::open(&path).expect("opens");
    conn.pragma_update(None, "user_version", 99).expect("set");
    drop(conn);
    assert!(
        Ledger::open(&path, &env.dir.path().join("backups")).is_err(),
        "a newer runtime database is not touched"
    );
}

trait NowUtc {
    fn now_utc(&self) -> DateTime<Utc>;
}

impl NowUtc for ManualClock {
    fn now_utc(&self) -> DateTime<Utc> {
        hds_scheduler::Clock::now(self)
    }
}

#[test]
fn run_now_removal_and_abandoned_requests_keep_the_history() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 10, 0));
    let mut s = env.scheduler("app:1", &clock);
    s.ledger()
        .upsert_trigger(
            "t1",
            "Nightly",
            &every_15_min(MissedRunPolicy::Skip),
            true,
            clock.now(),
        )
        .expect("adds");

    // Run now is an occurrence with its reason and a queued request.
    let a = s
        .ledger_mut()
        .queue_manual("t1", clock.now(), "run now by the person")
        .expect("queues");
    let b = s
        .ledger_mut()
        .queue_manual("t1", clock.now(), "run now by the person")
        .expect("queues a second in the same instant");
    assert_ne!(a, b);
    let occ = s.ledger().occurrences("t1", 10).expect("reads");
    assert_eq!(occ.len(), 2);
    assert!(
        occ.iter()
            .all(|o| o.reason == "run now by the person" && o.decision == "run")
    );
    assert_eq!(queued_keys(&s).len(), 2);
    assert!(matches!(
        s.ledger_mut().queue_manual("nope", clock.now(), "x"),
        Err(LedgerError::NoTrigger(_))
    ));

    // A request still dispatched when the process stopped is marked failed.
    assert!(
        s.ledger()
            .transition_request(a, "queued", "dispatched")
            .expect("moves")
    );
    assert_eq!(
        s.ledger_mut().fail_abandoned(clock.now()).expect("marks"),
        1
    );
    assert!(
        s.ledger()
            .requests("failed", 10)
            .expect("reads")
            .iter()
            .any(|r| r.id == a)
    );
    assert!(
        s.ledger()
            .events(Some("t1"), 10)
            .expect("reads")
            .iter()
            .any(|e| e.kind == "abandoned")
    );

    // Removal cancels what is still queued, stops scheduling, keeps history.
    s.ledger_mut()
        .delete_trigger("t1", clock.now())
        .expect("removes");
    assert!(
        s.ledger()
            .requests("cancelled", 10)
            .expect("reads")
            .iter()
            .any(|r| r.id == b)
    );
    assert!(s.ledger().triggers(false).expect("reads").is_empty());
    assert_eq!(
        s.ledger()
            .occurrences("t1", 10)
            .expect("history stays")
            .len(),
        2
    );
    assert!(matches!(
        s.ledger().set_enabled("t1", true, clock.now()),
        Err(LedgerError::NoTrigger(_))
    ));
    assert!(matches!(
        s.ledger_mut().delete_trigger("t1", clock.now()),
        Err(LedgerError::NoTrigger(_))
    ));
    clock.advance(Duration::hours(1));
    let r = s.tick().expect("ticks");
    assert!(r.queued.is_empty(), "a removed trigger is not evaluated");
}

#[test]
fn event_triggers_are_recorded_once_under_the_lease_and_never_ticked() {
    // The stored JSON forms, with their defaults.
    let app: Schedule = serde_json::from_str(r#"{"type":"app_start"}"#).expect("app start");
    assert_eq!(app, Schedule::AppStart);
    let up: Schedule =
        serde_json::from_str(r#"{"type":"pipeline_finished","pipeline_id":"load"}"#).expect("up");
    assert_eq!(
        up,
        Schedule::PipelineFinished {
            pipeline_id: "load".into(),
            on: UpstreamOutcome::Succeeded,
            include_manual: false
        }
    );
    let file: Schedule =
        serde_json::from_str(r#"{"type":"file_arrival","folder":"/in","pattern":"*.csv"}"#)
            .expect("file");
    assert!(matches!(
        file,
        Schedule::FileArrival {
            stable_secs: 10,
            recursive: false,
            ..
        }
    ));
    for s in [&app, &up, &file] {
        assert!(s.is_event());
        let c = s.compile().expect("compiles");
        assert!(
            c.next_after(utc(2026, 1, 1, 0, 0), Duration::days(400))
                .is_none()
        );
    }
    assert!(
        Schedule::PipelineFinished {
            pipeline_id: " ".into(),
            on: UpstreamOutcome::Failed,
            include_manual: false
        }
        .compile()
        .is_err()
    );
    assert_eq!(
        UpstreamOutcome::Failed.statuses(),
        ["failed", "interrupted"]
    );

    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 3, 2, 8, 0));
    let mut a = env.scheduler("a", &clock);
    let mut b = env.scheduler("b", &clock);
    a.ledger()
        .upsert_trigger(
            "e",
            "Inbox",
            &TriggerDefinition::new(file),
            true,
            clock.now(),
        )
        .expect("saves");

    // The clock never produces occurrences for it.
    clock.advance(Duration::days(2));
    let r = a.tick().expect("ticks");
    assert!(r.leader && r.queued.is_empty() && r.next_wake.is_none());
    assert!(
        a.ledger()
            .trigger("e")
            .expect("reads")
            .last_evaluated_at
            .is_none()
    );

    let now = clock.now();
    let events = [
        DetectedEvent {
            key: "file:a.csv:1:1".into(),
            at: now,
            run: true,
            reason: "a.csv arrived".into(),
        },
        DetectedEvent {
            key: "file:b.csv:1:1".into(),
            at: now,
            run: false,
            reason: "b.csv was already there".into(),
        },
    ];
    // Only the lease holder may record them.
    assert!(matches!(
        b.ledger_mut()
            .commit_events("b", "e", &events, now, None, now),
        Err(LedgerError::LeaseLost)
    ));
    let c = a
        .ledger_mut()
        .commit_events("a", "e", &events, now, Some(("watching", "started")), now)
        .expect("commits");
    assert_eq!(c.queued, ["file:a.csv:1:1"]);
    assert_eq!(queued_keys(&a), ["file:a.csv:1:1"]);
    // Recorded once, however often they are detected.
    let again = a
        .ledger_mut()
        .commit_events("a", "e", &events, now, None, now)
        .expect("commits");
    assert!(again.queued.is_empty());
    assert_eq!(again.duplicates, 2);
    assert_eq!(
        a.ledger()
            .occurrence_keys("e", "file:")
            .expect("keys")
            .len(),
        2
    );
    assert_eq!(
        a.ledger().trigger("e").expect("reads").last_evaluated_at,
        Some(now)
    );
    // Restarting the evaluation never lowers it by a commit, but can reset it.
    a.ledger().restart_evaluation("e", None).expect("restarts");
    assert!(
        a.ledger()
            .trigger("e")
            .expect("reads")
            .last_evaluated_at
            .is_none()
    );
    a.ledger_mut().delete_trigger("e", now).expect("removes");
    assert!(matches!(
        a.ledger_mut()
            .commit_events("a", "e", &events, now, None, now),
        Err(LedgerError::NoTrigger(_))
    ));
}

#[test]
fn maintenance_windows_hold_or_skip_runs_and_say_why() {
    let env = Env::new();
    let clock = ManualClock::new(utc(2026, 6, 1, 1, 0));
    let mut s = env.scheduler("a", &clock);
    let hourly = |action: WindowAction, missed: MissedRunPolicy| {
        let mut def = TriggerDefinition::new(Schedule::Cron {
            expression: "0 * * * *".into(),
            timezone: "UTC".into(),
            dst: DstPolicy::default(),
        });
        def.missed = missed;
        def.maintenance = vec![MaintenanceWindow {
            name: "backups".into(),
            days: vec![],
            start: "02:00".into(),
            end: "04:00".into(),
            time_zone: "UTC".into(),
            action,
        }];
        def
    };
    let now = clock.now_utc();
    s.ledger()
        .upsert_trigger(
            "hold",
            "Held",
            &hourly(WindowAction::Hold, MissedRunPolicy::RunLatest),
            true,
            now,
        )
        .expect("saved");
    s.ledger()
        .upsert_trigger(
            "hold_all",
            "Held, all",
            &hourly(WindowAction::Hold, MissedRunPolicy::RunAll { max: 5 }),
            true,
            now,
        )
        .expect("saved");
    s.ledger()
        .upsert_trigger(
            "skip",
            "Skipped",
            &hourly(WindowAction::Skip, MissedRunPolicy::RunLatest),
            true,
            now,
        )
        .expect("saved");

    // 02:00 and 03:00 fall in the window: nothing starts, the held
    // triggers wake when it ends, the skipping one records why.
    for h in [2, 3] {
        clock.set(utc(2026, 6, 1, h, 0));
        let r = s.tick().expect("ticks");
        assert!(r.queued.is_empty(), "{h}:00 {:?}", r.queued);
        assert_eq!(r.held, ["hold", "hold_all"], "{h}:00");
        // The skipping trigger's next hour, or the window's end.
        assert_eq!(r.next_wake, Some(utc(2026, 6, 1, h + 1, 0)), "{h}:00");
    }
    let skipped = s.ledger().history("skip", 10).expect("history");
    assert_eq!(skipped.len(), 2);
    assert!(skipped.iter().all(|o| o.decision == "skipped"
        && o.reason == "due in the maintenance window \"backups\", which skips runs"));

    // 04:00: the window is over. The default policy runs 04:00 and skips
    // the held ones; "run all" catches them up first.
    clock.set(utc(2026, 6, 1, 4, 0));
    let r = s.tick().expect("ticks");
    assert!(r.held.is_empty());
    let queued = |t: &str| -> Vec<String> {
        r.queued
            .iter()
            .filter(|(id, _)| id == t)
            .map(|(_, k)| k.clone())
            .collect()
    };
    assert_eq!(queued("hold").len(), 1);
    assert_eq!(queued("hold_all").len(), 3);
    assert_eq!(queued("skip").len(), 1);
    let held = s.ledger().history("hold", 10).expect("history");
    let reasons: Vec<(&str, &str)> = held
        .iter()
        .map(|o| (o.decision.as_str(), o.reason.as_str()))
        .collect();
    assert!(reasons.contains(&("run", "due")), "{reasons:?}");
    assert_eq!(
        reasons
            .iter()
            .filter(|(d, r)| *d == "skipped"
                && *r == "held by the maintenance window \"backups\"; skipped by the missed-run policy when it ended")
            .count(),
        2,
        "{reasons:?}"
    );
    let caught_up = s.ledger().history("hold_all", 10).expect("history");
    assert_eq!(
        caught_up
            .iter()
            .filter(|o| o.reason
                == "held by the maintenance window \"backups\"; run by the missed-run policy when it ended")
            .count(),
        2
    );

    // A window that does not compile makes the trigger invalid, not ignored.
    let mut bad = hourly(WindowAction::Hold, MissedRunPolicy::RunLatest);
    bad.maintenance[0].end = "02:00".into();
    s.ledger()
        .upsert_trigger("bad", "Bad", &bad, true, clock.now_utc())
        .expect("saved");
    clock.set(utc(2026, 6, 1, 5, 0));
    let r = s.tick().expect("ticks");
    assert_eq!(
        r.invalid,
        [(
            "bad".to_string(),
            "a maintenance window needs different start and end times".to_string()
        )]
    );
}
