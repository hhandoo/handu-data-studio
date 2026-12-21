//! Time-based schedules and the occurrences they produce.
//!
//! An occurrence is identified by a stable **key** so the ledger can record
//! it exactly once (`UNIQUE(trigger_id, occurrence_key)`), however many
//! times it is computed: after a crash, after the clock went backwards, or by
//! two evaluations that overlap.
//!
//! Cron schedules are evaluated on the **local wall clock** of their time
//! zone (so `0 9 * * *` in `Europe/Berlin` is always 09:00 Berlin time), and
//! the wall time is then mapped to an instant with an explicit DST policy:
//!
//! - a local time that does not exist (spring-forward gap) is skipped, or
//!   run once at the first valid instant after the gap ([`GapPolicy`]);
//! - a local time that exists twice (fall-back fold) runs on its first
//!   instance, or on both ([`FoldPolicy`]).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::str::FromStr;

use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ScheduleError {
    #[error("invalid cron expression \"{expression}\": {reason}")]
    Cron { expression: String, reason: String },
    #[error("unknown time zone \"{0}\" (use an IANA name such as Europe/Berlin or UTC)")]
    TimeZone(String),
    #[error("{0} must be at least one second")]
    TooShort(&'static str),
    #[error("{0} is too long")]
    TooLong(&'static str),
    #[error("{0}")]
    Event(&'static str),
}

/// What to do with a local time that falls in a spring-forward gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapPolicy {
    /// The occurrence does not happen that day.
    Skip,
    /// Run once at the first instant after the gap (02:30 → 03:00).
    #[default]
    RunAfter,
}

/// What to do with a local time that occurs twice in a fall-back fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldPolicy {
    /// Run on the first (earlier) instance only.
    #[default]
    First,
    /// Run on both instances.
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DstPolicy {
    #[serde(default)]
    pub gap: GapPolicy,
    #[serde(default)]
    pub fold: FoldPolicy,
}

/// Longest interval or window accepted (about 10 years).
const MAX_SPAN_SECS: u64 = 10 * 366 * 24 * 3600;

/// Longest a file must stay unchanged before it counts as arrived.
pub const MAX_STABLE_SECS: u64 = 24 * 3600;

fn default_stable_secs() -> u64 {
    10
}

/// Which finished runs of an upstream pipeline start a
/// [`Schedule::PipelineFinished`] trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamOutcome {
    /// Runs that succeeded.
    #[default]
    Succeeded,
    /// Runs that failed or were interrupted.
    Failed,
    /// Runs that succeeded, failed or were interrupted (not cancelled ones).
    Completed,
}

impl UpstreamOutcome {
    /// The `pipeline_runs.status` values this outcome matches.
    pub fn statuses(self) -> &'static [&'static str] {
        match self {
            UpstreamOutcome::Succeeded => &["succeeded"],
            UpstreamOutcome::Failed => &["failed", "interrupted"],
            UpstreamOutcome::Completed => &["succeeded", "failed", "interrupted"],
        }
    }
}

/// Which data-quality runs start a [`Schedule::QualityResult`] trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityOutcome {
    /// Runs in which a rule of severity failure did not hold.
    #[default]
    Failed,
    /// Runs in which any rule did not hold, warnings included.
    Warning,
}

impl QualityOutcome {
    /// The `quality_results.status` values this outcome matches.
    pub fn statuses(self) -> &'static [&'static str] {
        match self {
            QualityOutcome::Failed => &["failed"],
            QualityOutcome::Warning => &["failed", "warning"],
        }
    }
}

/// When a [`Schedule::SqlCondition`] trigger starts a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlConditionOn {
    /// The value turns true (not empty, NULL, 0, false, f, no or off)
    /// after a check that found it false.
    #[default]
    BecomesTrue,
    /// The value differs from the previous check's.
    Changes,
}

/// Shortest and longest time between two checks of a SQL condition.
pub const MIN_SQL_CHECK_SECS: u64 = 60;
pub const MAX_SQL_CHECK_SECS: u64 = 86_400;
/// Longest SQL of a condition, in bytes.
pub const MAX_CONDITION_SQL: usize = 16 * 1024;

fn default_sql_check_secs() -> u64 {
    300
}

/// A time-based schedule, as stored in a trigger definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Schedule {
    /// Once, at `at`.
    OneTime { at: DateTime<Utc> },
    /// A five-field cron expression (minute hour day-of-month month
    /// day-of-week; `@daily` style nicknames allowed) in an IANA time zone.
    /// Recurring "every weekday at 09:00" style schedules are stored as cron.
    Cron {
        expression: String,
        timezone: String,
        #[serde(default)]
        dst: DstPolicy,
    },
    /// Every `every_secs` seconds, at `anchor + k * every`. Not affected by
    /// DST: it is a fixed duration.
    Interval {
        every_secs: u64,
        anchor: DateTime<Utc>,
    },
    /// Consecutive, non-overlapping windows `[start + k*size, start + (k+1)*size)`.
    /// Each window fires once when it has closed, `delay_secs` after its end.
    TumblingWindow {
        size_secs: u64,
        start: DateTime<Utc>,
        #[serde(default)]
        delay_secs: u64,
    },
    /// Event: when the app's scheduler starts (once per start of the app).
    AppStart,
    /// Event: when a run of another pipeline finishes with `on`. By default
    /// only runs started by a trigger count; `include_manual` adds runs
    /// started by hand (debug runs and "run now" of other triggers count as
    /// trigger runs).
    PipelineFinished {
        pipeline_id: String,
        #[serde(default)]
        on: UpstreamOutcome,
        #[serde(default)]
        include_manual: bool,
    },
    /// Event: when a file matching `pattern` arrives in `folder`, or an
    /// existing one changes. A file counts as arrived once its size and
    /// modification time have stayed the same for `stable_secs`.
    FileArrival {
        folder: String,
        pattern: String,
        #[serde(default = "default_stable_secs")]
        stable_secs: u64,
        #[serde(default)]
        recursive: bool,
    },
    /// Event: when data-quality checks of the trigger's project record
    /// rules that do not hold (`on`), about the table `asset` (its
    /// catalogue key) or, when empty, any table. Results recorded by runs
    /// that a data-quality trigger started, directly or through
    /// pipeline-finished triggers, do not count, so remediation cannot
    /// loop.
    QualityResult {
        #[serde(default)]
        asset: String,
        #[serde(default)]
        on: QualityOutcome,
    },
    /// Event: every `every_secs`, one query that reads runs on a saved
    /// connection (ADR-0043); its first value decides (`on`). The first
    /// check after the trigger is saved or changed only notes the value.
    SqlCondition {
        connection_id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        database: String,
        sql: String,
        #[serde(default = "default_sql_check_secs")]
        every_secs: u64,
        #[serde(default)]
        on: SqlConditionOn,
    },
    /// Event: each time an event called `name` is raised, from the app or
    /// with `hds-runtime raise-event` (ADR-0044).
    CustomEvent { name: String },
    /// Event: when this user logs in to the computer (ADR-0045); sessions
    /// over the network count only with `remote`.
    Login {
        #[serde(default)]
        remote: bool,
    },
    /// Event: when the computer wakes from sleep (ADR-0045).
    Resume,
}

/// The longest custom event name.
pub const MAX_EVENT_NAME: usize = 64;

/// Check a custom event name: 1 to 64 letters, digits, `_`, `.` or `-`,
/// starting with a letter or digit.
pub fn check_event_name(name: &str) -> Result<(), &'static str> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    if !first_ok
        || name.len() > MAX_EVENT_NAME
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return Err(
            "name the event with 1 to 64 letters, digits, _, . or -, starting with a letter or digit",
        );
    }
    Ok(())
}

impl Schedule {
    /// Event triggers are not evaluated on the clock: the runtime detects
    /// their events and records them with `Ledger::commit_events`.
    pub fn is_event(&self) -> bool {
        matches!(
            self,
            Schedule::AppStart
                | Schedule::PipelineFinished { .. }
                | Schedule::FileArrival { .. }
                | Schedule::QualityResult { .. }
                | Schedule::SqlCondition { .. }
                | Schedule::CustomEvent { .. }
                | Schedule::Login { .. }
                | Schedule::Resume
        )
    }
}

/// One computed occurrence of a schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// Stable identity within the trigger.
    pub key: String,
    /// When it is due.
    pub scheduled_for: DateTime<Utc>,
    /// For tumbling windows: the window `[start, end)` it covers.
    pub window: Option<(DateTime<Utc>, DateTime<Utc>)>,
}

impl Occurrence {
    fn at(t: DateTime<Utc>) -> Self {
        Self {
            key: instant_key(t),
            scheduled_for: t,
            window: None,
        }
    }
}

/// The canonical text form of an instant: RFC 3339, UTC, whole seconds.
pub fn instant_key(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Schedule {
    /// Check the schedule and prepare it for evaluation.
    pub fn compile(&self) -> Result<Compiled, ScheduleError> {
        Ok(match self {
            Schedule::OneTime { at } => Compiled::OneTime(*at),
            Schedule::Cron {
                expression,
                timezone,
                dst,
            } => {
                let parser = CronParser::builder()
                    .seconds(Seconds::Disallowed)
                    .year(Year::Disallowed)
                    .build();
                let cron = parser.parse(expression).map_err(|e| ScheduleError::Cron {
                    expression: expression.clone(),
                    reason: e.to_string(),
                })?;
                let tz = Tz::from_str(timezone.trim())
                    .map_err(|_| ScheduleError::TimeZone(timezone.clone()))?;
                Compiled::Cron {
                    cron: Box::new(cron),
                    tz,
                    dst: *dst,
                }
            }
            Schedule::Interval { every_secs, anchor } => Compiled::Interval {
                every: span(*every_secs, "the interval")?,
                anchor: *anchor,
            },
            Schedule::TumblingWindow {
                size_secs,
                start,
                delay_secs,
            } => {
                if *delay_secs > MAX_SPAN_SECS {
                    return Err(ScheduleError::TooLong("the window delay"));
                }
                Compiled::Tumbling {
                    size: span(*size_secs, "the window size")?,
                    start: *start,
                    delay: Duration::seconds(*delay_secs as i64),
                }
            }
            Schedule::AppStart => Compiled::Event,
            Schedule::PipelineFinished { pipeline_id, .. } => {
                if pipeline_id.trim().is_empty() {
                    return Err(ScheduleError::Event("choose the pipeline to wait for"));
                }
                Compiled::Event
            }
            Schedule::FileArrival {
                folder,
                pattern,
                stable_secs,
                ..
            } => {
                if folder.trim().is_empty() {
                    return Err(ScheduleError::Event("choose the folder to watch"));
                }
                if pattern.trim().is_empty() {
                    return Err(ScheduleError::Event(
                        "give a file name pattern, such as *.csv",
                    ));
                }
                if *stable_secs > MAX_STABLE_SECS {
                    return Err(ScheduleError::TooLong("the wait for a file to settle"));
                }
                Compiled::Event
            }
            Schedule::QualityResult { asset, .. } => {
                if !asset.is_empty()
                    && (asset.trim() != asset
                        || !(asset.starts_with("warehouse:") || asset.starts_with("connection:")))
                {
                    return Err(ScheduleError::Event(
                        "choose a warehouse or connection table, or every table",
                    ));
                }
                Compiled::Event
            }
            Schedule::SqlCondition {
                connection_id,
                sql,
                every_secs,
                ..
            } => {
                if connection_id.trim().is_empty() {
                    return Err(ScheduleError::Event("choose the connection to check"));
                }
                if sql.trim().is_empty() {
                    return Err(ScheduleError::Event("write the query to check"));
                }
                if sql.len() > MAX_CONDITION_SQL {
                    return Err(ScheduleError::Event(
                        "the query of a condition is at most 16 KiB",
                    ));
                }
                if !(MIN_SQL_CHECK_SECS..=MAX_SQL_CHECK_SECS).contains(every_secs) {
                    return Err(ScheduleError::Event(
                        "check a condition every 60 seconds to once a day",
                    ));
                }
                Compiled::Event
            }
            Schedule::CustomEvent { name } => {
                check_event_name(name).map_err(ScheduleError::Event)?;
                Compiled::Event
            }
            Schedule::Login { .. } | Schedule::Resume => Compiled::Event,
        })
    }
}

fn span(secs: u64, what: &'static str) -> Result<Duration, ScheduleError> {
    if secs == 0 {
        return Err(ScheduleError::TooShort(what));
    }
    if secs > MAX_SPAN_SECS {
        return Err(ScheduleError::TooLong(what));
    }
    Ok(Duration::seconds(secs as i64))
}

/// A checked schedule.
#[derive(Debug, Clone)]
pub enum Compiled {
    OneTime(DateTime<Utc>),
    Cron {
        cron: Box<Cron>,
        tz: Tz,
        dst: DstPolicy,
    },
    Interval {
        every: Duration,
        anchor: DateTime<Utc>,
    },
    Tumbling {
        size: Duration,
        start: DateTime<Utc>,
        delay: Duration,
    },
    /// An event trigger: it has no occurrences on the clock.
    Event,
}

/// Largest UTC offset in either direction (with margin). Any wall time `n`
/// maps to an instant within this distance of `n` read as UTC.
const MAX_OFFSET: Duration = Duration::hours(15);

/// Longest DST gap searched for the first valid instant after it.
const MAX_GAP_MINUTES: i64 = 24 * 60;

impl Compiled {
    /// Visit occurrences with `after < scheduled_for <= until` in
    /// ascending order, until `visit` returns false.
    pub fn scan(
        &self,
        after: DateTime<Utc>,
        until: DateTime<Utc>,
        visit: &mut dyn FnMut(Occurrence) -> bool,
    ) {
        if until <= after {
            return;
        }
        match self {
            Compiled::OneTime(at) => {
                if after < *at && *at <= until {
                    visit(Occurrence::at(*at));
                }
            }
            Compiled::Interval { every, anchor } => {
                let mut k = first_step(after, *anchor, *every);
                loop {
                    let t = *anchor + *every * k;
                    if t > until || !visit(Occurrence::at(t)) {
                        return;
                    }
                    k += 1;
                }
            }
            Compiled::Tumbling { size, start, delay } => {
                // Window k fires at start + (k+1)*size + delay.
                let first_fire = *start + *size + *delay;
                let mut k = first_step(after, first_fire, *size);
                loop {
                    let ws = *start + *size * k;
                    let we = ws + *size;
                    let fire = we + *delay;
                    if fire > until {
                        return;
                    }
                    let occ = Occurrence {
                        key: format!("window:{}", instant_key(ws)),
                        scheduled_for: fire,
                        window: Some((ws, we)),
                    };
                    if !visit(occ) {
                        return;
                    }
                    k += 1;
                }
            }
            Compiled::Cron { cron, tz, dst } => scan_cron(cron, *tz, *dst, after, until, visit),
            Compiled::Event => {}
        }
    }

    /// Occurrences in `(after, until]`, at most `limit`.
    pub fn between(
        &self,
        after: DateTime<Utc>,
        until: DateTime<Utc>,
        limit: usize,
    ) -> Vec<Occurrence> {
        let mut out = Vec::new();
        if limit == 0 {
            return out;
        }
        self.scan(after, until, &mut |o| {
            out.push(o);
            out.len() < limit
        });
        out
    }

    /// The first occurrence strictly after `after`, looking at most `horizon`
    /// ahead.
    pub fn next_after(&self, after: DateTime<Utc>, horizon: Duration) -> Option<Occurrence> {
        let mut found = None;
        self.scan(after, after + horizon, &mut |o| {
            found = Some(o);
            false
        });
        found
    }
}

/// Smallest k >= 0 with `base + k*step > after`.
fn first_step(after: DateTime<Utc>, base: DateTime<Utc>, step: Duration) -> i32 {
    if after < base {
        return 0;
    }
    let elapsed = (after - base).num_milliseconds();
    let step_ms = step.num_milliseconds().max(1);
    let k = elapsed / step_ms + 1;
    i32::try_from(k).unwrap_or(i32::MAX)
}

/// Instants of a wall time under the DST policy.
fn instants(tz: Tz, dst: DstPolicy, n: NaiveDateTime) -> Vec<DateTime<Utc>> {
    match tz.from_local_datetime(&n) {
        LocalResult::Single(t) => vec![t.with_timezone(&Utc)],
        LocalResult::Ambiguous(a, b) => match dst.fold {
            FoldPolicy::First => vec![a.with_timezone(&Utc).min(b.with_timezone(&Utc))],
            FoldPolicy::Both => {
                let (a, b) = (a.with_timezone(&Utc), b.with_timezone(&Utc));
                vec![a.min(b), a.max(b)]
            }
        },
        LocalResult::None => match dst.gap {
            GapPolicy::Skip => Vec::new(),
            GapPolicy::RunAfter => (1..=MAX_GAP_MINUTES)
                .find_map(|m| {
                    tz.from_local_datetime(&(n + Duration::minutes(m)))
                        .earliest()
                })
                .map(|t| {
                    // The first valid wall minute after the gap; its instant
                    // is the moment the clocks jumped (seconds trimmed).
                    vec![t.with_timezone(&Utc)]
                })
                .unwrap_or_default(),
        },
    }
}

/// Walk cron matches on the wall clock and emit their instants in order.
/// Wall times map to instants within [`MAX_OFFSET`] of their UTC reading,
/// so a min-heap that releases instants older than `n - MAX_OFFSET` emits
/// them in ascending order even across folds.
fn scan_cron(
    cron: &Cron,
    tz: Tz,
    dst: DstPolicy,
    after: DateTime<Utc>,
    until: DateTime<Utc>,
    visit: &mut dyn FnMut(Occurrence) -> bool,
) {
    let start = (after - MAX_OFFSET).naive_utc();
    let end = (until + MAX_OFFSET).naive_utc();
    let mut heap: BinaryHeap<Reverse<DateTime<Utc>>> = BinaryHeap::new();
    let mut last: Option<DateTime<Utc>> = None;

    let mut emit_until =
        |bound: Option<DateTime<Utc>>, heap: &mut BinaryHeap<Reverse<DateTime<Utc>>>| -> bool {
            while let Some(Reverse(t)) = heap.peek().copied() {
                if bound.is_some_and(|b| t >= b) {
                    break;
                }
                heap.pop();
                if last == Some(t) {
                    continue;
                }
                last = Some(t);
                if !visit(Occurrence::at(t)) {
                    return false;
                }
            }
            true
        };

    for n in cron.iter_after(start) {
        if n > end {
            break;
        }
        for t in instants(tz, dst, n) {
            if after < t && t <= until {
                heap.push(Reverse(t));
            }
        }
        let safe = DateTime::<Utc>::from_naive_utc_and_offset(n, Utc) - MAX_OFFSET;
        if !emit_until(Some(safe), &mut heap) {
            return;
        }
    }
    emit_until(None, &mut heap);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0)
            .single()
            .expect("valid time")
    }

    fn cron(expr: &str, tz: &str, dst: DstPolicy) -> Compiled {
        Schedule::Cron {
            expression: expr.into(),
            timezone: tz.into(),
            dst,
        }
        .compile()
        .expect("compiles")
    }

    fn times(c: &Compiled, after: DateTime<Utc>, until: DateTime<Utc>) -> Vec<DateTime<Utc>> {
        c.between(after, until, 1000)
            .into_iter()
            .map(|o| o.scheduled_for)
            .collect()
    }

    #[test]
    fn rejects_bad_definitions() {
        let bad_cron = Schedule::Cron {
            expression: "61 * * * *".into(),
            timezone: "UTC".into(),
            dst: DstPolicy::default(),
        };
        assert!(matches!(
            bad_cron.compile(),
            Err(ScheduleError::Cron { .. })
        ));
        let seconds = Schedule::Cron {
            expression: "0 0 9 * * *".into(),
            timezone: "UTC".into(),
            dst: DstPolicy::default(),
        };
        assert!(
            seconds.compile().is_err(),
            "six fields (seconds) are not accepted"
        );
        let bad_tz = Schedule::Cron {
            expression: "0 9 * * *".into(),
            timezone: "Mars/Olympus".into(),
            dst: DstPolicy::default(),
        };
        assert_eq!(
            bad_tz.compile().err(),
            Some(ScheduleError::TimeZone("Mars/Olympus".into()))
        );
        let zero = Schedule::Interval {
            every_secs: 0,
            anchor: utc(2026, 1, 1, 0, 0),
        };
        assert_eq!(
            zero.compile().err(),
            Some(ScheduleError::TooShort("the interval"))
        );
        let huge = Schedule::TumblingWindow {
            size_secs: u64::MAX,
            start: utc(2026, 1, 1, 0, 0),
            delay_secs: 0,
        };
        assert_eq!(
            huge.compile().err(),
            Some(ScheduleError::TooLong("the window size"))
        );
    }

    #[test]
    fn schedules_round_trip_as_json() {
        let s = Schedule::Cron {
            expression: "30 2 * * *".into(),
            timezone: "Europe/Berlin".into(),
            dst: DstPolicy {
                gap: GapPolicy::Skip,
                fold: FoldPolicy::Both,
            },
        };
        let json = serde_json::to_string(&s).expect("serialises");
        assert!(json.contains("\"type\":\"cron\""));
        assert_eq!(serde_json::from_str::<Schedule>(&json).expect("parses"), s);
        let defaults: Schedule =
            serde_json::from_str(r#"{"type":"cron","expression":"@daily","timezone":"UTC"}"#)
                .expect("parses");
        assert!(matches!(defaults, Schedule::Cron { dst, .. } if dst == DstPolicy::default()));
    }

    #[test]
    fn quality_triggers_are_events_about_a_table_or_all() {
        let any: Schedule = serde_json::from_str(r#"{"type":"quality_result"}"#).expect("defaults");
        assert_eq!(
            any,
            Schedule::QualityResult {
                asset: String::new(),
                on: QualityOutcome::Failed
            }
        );
        assert!(any.is_event());
        assert!(matches!(any.compile(), Ok(Compiled::Event)));
        let one = Schedule::QualityResult {
            asset: "warehouse:sales/main/orders".into(),
            on: QualityOutcome::Warning,
        };
        let json = serde_json::to_string(&one).expect("json");
        assert!(json.contains("\"on\":\"warning\""), "{json}");
        assert_eq!(
            serde_json::from_str::<Schedule>(&json).expect("parses"),
            one
        );
        assert_eq!(QualityOutcome::Warning.statuses(), &["failed", "warning"]);
        for bad in ["file:/a.csv", " warehouse:a/main/b", "orders"] {
            let err = Schedule::QualityResult {
                asset: bad.into(),
                on: QualityOutcome::Failed,
            }
            .compile()
            .expect_err(bad);
            assert!(
                err.to_string()
                    .contains("choose a warehouse or connection table")
            );
        }
    }

    #[test]
    fn one_time_fires_once_inside_the_range() {
        let at = utc(2026, 5, 1, 12, 0);
        let c = Schedule::OneTime { at }.compile().expect("compiles");
        assert_eq!(
            times(&c, utc(2026, 5, 1, 0, 0), utc(2026, 5, 2, 0, 0)),
            vec![at]
        );
        assert!(
            times(&c, at, utc(2026, 5, 2, 0, 0)).is_empty(),
            "the lower bound is exclusive"
        );
        assert_eq!(
            times(&c, utc(2026, 4, 1, 0, 0), at),
            vec![at],
            "the upper bound is inclusive"
        );
    }

    #[test]
    fn interval_steps_from_its_anchor() {
        let anchor = utc(2026, 1, 1, 0, 7);
        let c = Schedule::Interval {
            every_secs: 900,
            anchor,
        }
        .compile()
        .expect("compiles");
        let got = times(&c, utc(2026, 1, 1, 0, 30), utc(2026, 1, 1, 1, 30));
        assert_eq!(
            got,
            vec![
                utc(2026, 1, 1, 0, 37),
                utc(2026, 1, 1, 0, 52),
                utc(2026, 1, 1, 1, 7),
                utc(2026, 1, 1, 1, 22)
            ]
        );
        // Before the anchor, the anchor itself is the first occurrence.
        assert_eq!(
            c.next_after(utc(2025, 12, 31, 0, 0), Duration::days(2))
                .map(|o| o.scheduled_for),
            Some(anchor)
        );
    }

    #[test]
    fn tumbling_windows_fire_after_they_close() {
        let start = utc(2026, 1, 1, 0, 0);
        let c = Schedule::TumblingWindow {
            size_secs: 3600,
            start,
            delay_secs: 300,
        }
        .compile()
        .expect("compiles");
        let occ = c.between(start, utc(2026, 1, 1, 3, 4), 100);
        assert_eq!(
            occ.len(),
            2,
            "the third window closes at 03:00 but fires at 03:05"
        );
        assert_eq!(occ[0].window, Some((start, utc(2026, 1, 1, 1, 0))));
        assert_eq!(occ[0].scheduled_for, utc(2026, 1, 1, 1, 5));
        assert_eq!(occ[0].key, "window:2026-01-01T00:00:00Z");
        assert_eq!(occ[1].key, "window:2026-01-01T01:00:00Z");
    }

    #[test]
    fn cron_runs_on_local_wall_time() {
        let c = cron("0 9 * * MON-FRI", "America/New_York", DstPolicy::default());
        // Week of 2026-03-02 (EST, UTC-5): Mon-Fri at 14:00 UTC.
        let got = times(&c, utc(2026, 3, 1, 0, 0), utc(2026, 3, 8, 0, 0));
        assert_eq!(got.len(), 5);
        assert!(got.iter().all(|t| t.format("%H:%M").to_string() == "14:00"));
        // After the US switch on 2026-03-08 (EDT, UTC-4): 13:00 UTC.
        let next = c
            .next_after(utc(2026, 3, 8, 0, 0), Duration::days(7))
            .expect("found");
        assert_eq!(next.scheduled_for, utc(2026, 3, 9, 13, 0));
    }

    #[test]
    fn spring_forward_gap_skip_or_run_after() {
        // Europe/Berlin jumps from 02:00 to 03:00 local on 2026-03-29 (01:00 UTC).
        let day = (utc(2026, 3, 28, 12, 0), utc(2026, 3, 30, 12, 0));
        let skip = cron(
            "30 2 * * *",
            "Europe/Berlin",
            DstPolicy {
                gap: GapPolicy::Skip,
                fold: FoldPolicy::First,
            },
        );
        // The 28th's 02:30 is before the range; the 29th has no 02:30.
        assert_eq!(times(&skip, day.0, day.1), vec![utc(2026, 3, 30, 0, 30)]);
        let after = cron("30 2 * * *", "Europe/Berlin", DstPolicy::default());
        assert_eq!(
            times(&after, day.0, day.1),
            vec![utc(2026, 3, 29, 1, 0), utc(2026, 3, 30, 0, 30)],
            "runs at 03:00 local instead"
        );
        // Every 30 minutes across the gap: 02:00 and 02:30 both map to 03:00, which runs once.
        let half = cron("*/30 * * * *", "Europe/Berlin", DstPolicy::default());
        let got = times(&half, utc(2026, 3, 29, 0, 0), utc(2026, 3, 29, 2, 0));
        assert_eq!(
            got,
            vec![
                utc(2026, 3, 29, 0, 30),
                utc(2026, 3, 29, 1, 0),
                utc(2026, 3, 29, 1, 30),
                utc(2026, 3, 29, 2, 0)
            ]
        );
    }

    #[test]
    fn fall_back_fold_first_or_both() {
        // Europe/Berlin repeats 02:00-03:00 local on 2026-10-25 (00:00-02:00 UTC).
        let range = (utc(2026, 10, 24, 12, 0), utc(2026, 10, 25, 12, 0));
        let first = cron("30 2 * * *", "Europe/Berlin", DstPolicy::default());
        assert_eq!(
            times(&first, range.0, range.1),
            vec![utc(2026, 10, 25, 0, 30)]
        );
        let both = cron(
            "30 2 * * *",
            "Europe/Berlin",
            DstPolicy {
                gap: GapPolicy::RunAfter,
                fold: FoldPolicy::Both,
            },
        );
        assert_eq!(
            times(&both, range.0, range.1),
            vec![utc(2026, 10, 25, 0, 30), utc(2026, 10, 25, 1, 30)]
        );
        // Interleaving inside the fold stays in instant order.
        let quarter = cron(
            "*/30 2 * * *",
            "Europe/Berlin",
            DstPolicy {
                gap: GapPolicy::RunAfter,
                fold: FoldPolicy::Both,
            },
        );
        assert_eq!(
            times(&quarter, range.0, range.1),
            vec![
                utc(2026, 10, 25, 0, 0),
                utc(2026, 10, 25, 0, 30),
                utc(2026, 10, 25, 1, 0),
                utc(2026, 10, 25, 1, 30)
            ]
        );
    }

    #[test]
    fn limits_and_keys_are_stable() {
        let c = cron("* * * * *", "UTC", DstPolicy::default());
        let a = c.between(utc(2026, 1, 1, 0, 0), utc(2026, 2, 1, 0, 0), 3);
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].key, "2026-01-01T00:01:00Z");
        let again = c.between(utc(2026, 1, 1, 0, 0), utc(2026, 2, 1, 0, 0), 3);
        assert_eq!(a, again);
        assert!(
            c.between(utc(2026, 1, 1, 0, 0), utc(2026, 1, 1, 0, 0), 10)
                .is_empty()
        );
        assert!(
            c.between(utc(2026, 1, 1, 0, 0), utc(2025, 1, 1, 0, 0), 10)
                .is_empty()
        );
    }
}
