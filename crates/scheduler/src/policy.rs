//! Trigger definitions and missed-run reconciliation.
//!
//! An occurrence is **on time** when it is detected within `grace_secs` of
//! when it was due; otherwise it was **missed** (the app or the computer was
//! off, asleep, or the clock jumped forward). On-time occurrences always run.
//! Missed ones follow the trigger's [`MissedRunPolicy`].

use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::maintenance::{MaintenanceWindow, WindowAction, compile_windows, window_at};
use crate::schedule::{Compiled, Occurrence, Schedule};

/// What to do with occurrences that were missed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum MissedRunPolicy {
    /// Do not run missed occurrences.
    Skip,
    /// Catch up once: run the most recent missed occurrence, unless an
    /// on-time occurrence in the same evaluation already runs (it serves as
    /// the catch-up).
    #[default]
    RunLatest,
    /// Run up to `max` of the most recent missed occurrences, oldest first
    /// (catch-up / backfill). Older ones are skipped.
    RunAll { max: u32 },
}

/// Most missed occurrences a trigger may catch up at once.
pub const MAX_CATCH_UP: u32 = 1000;

fn default_grace() -> u64 {
    60
}

/// A time-based trigger as stored in the ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerDefinition {
    pub schedule: Schedule,
    #[serde(default)]
    pub missed: MissedRunPolicy,
    /// How late an occurrence may be detected and still count as on time.
    #[serde(default = "default_grace")]
    pub grace_secs: u64,
    /// No occurrences before this instant.
    #[serde(default)]
    pub active_from: Option<DateTime<Utc>>,
    /// No occurrences after this instant.
    #[serde(default)]
    pub active_until: Option<DateTime<Utc>>,
    /// Where the first evaluation starts. By default a new trigger starts
    /// from when it was created, so it does not run for the past; set this
    /// to backfill (for example tumbling windows since their start).
    #[serde(default)]
    pub backfill_from: Option<DateTime<Utc>>,
    /// Times when runs do not start (ADR-0042).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maintenance: Vec<MaintenanceWindow>,
}

impl TriggerDefinition {
    pub fn new(schedule: Schedule) -> Self {
        Self {
            schedule,
            missed: MissedRunPolicy::default(),
            grace_secs: default_grace(),
            active_from: None,
            active_until: None,
            backfill_from: None,
            maintenance: Vec::new(),
        }
    }

    pub fn keep_missed(&self) -> usize {
        match self.missed {
            MissedRunPolicy::Skip => 0,
            MissedRunPolicy::RunLatest => 1,
            MissedRunPolicy::RunAll { max } => max.min(MAX_CATCH_UP) as usize,
        }
    }
}

/// Skipped occurrences recorded one by one per evaluation; older ones are
/// only counted.
pub const SKIP_DETAIL: usize = 100;

/// The decision for one evaluation of a trigger over `(from, evaluated_until]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// To run, in due order: first the missed ones the policy keeps
    /// ([`Plan::missed_runs`] of them), then the on-time ones.
    pub run: Vec<Occurrence>,
    pub missed_runs: usize,
    /// The most recent skipped occurrences (at most [`SKIP_DETAIL`]).
    pub skipped: Vec<Occurrence>,
    /// All skipped occurrences, including those not listed.
    pub skipped_total: u64,
    /// First and last skipped instants.
    pub skipped_range: Option<(DateTime<Utc>, DateTime<Utc>)>,
    /// The evaluation covered occurrences up to here. Less than `now` when
    /// the scan limit was reached; the next evaluation continues from here.
    pub evaluated_until: DateTime<Utc>,
    pub truncated: bool,
    /// The most recent occurrences due in a window that skips them, with
    /// the window (at most [`SKIP_DETAIL`]).
    pub in_window: Vec<(Occurrence, String)>,
    /// All occurrences skipped by a window, including those not listed.
    pub in_window_total: u64,
    /// Evaluation stopped at an occurrence due in a window that holds it;
    /// the trigger is looked at again when the window ends.
    pub held_until: Option<DateTime<Utc>>,
    /// Occurrence key → the window that held it, for occurrences decided
    /// now after being held.
    pub held_by: HashMap<String, String>,
}

impl Plan {
    fn skip(&mut self, o: Occurrence) {
        self.skipped_total += 1;
        self.skipped_range = Some(match self.skipped_range {
            None => (o.scheduled_for, o.scheduled_for),
            Some((a, _)) => (a, o.scheduled_for),
        });
        if self.skipped.len() == SKIP_DETAIL {
            self.skipped.remove(0);
        }
        self.skipped.push(o);
    }
}

/// Decide what to run for occurrences in `(from, now]`, looking at no more
/// than `max_scan` occurrences. The trigger's maintenance windows must have
/// been checked ([`compile_windows`]); windows that do not compile are not
/// applied.
pub fn plan(
    def: &TriggerDefinition,
    compiled: &Compiled,
    from: DateTime<Utc>,
    now: DateTime<Utc>,
    max_scan: usize,
) -> Plan {
    let mut out = Plan {
        evaluated_until: now.max(from),
        ..Plan::default()
    };
    if now <= from {
        return out;
    }
    let after = match def.active_from {
        Some(start) => from.max(start - Duration::milliseconds(1)),
        None => from,
    };
    let until = def.active_until.map_or(now, |end| end.min(now));
    let grace = Duration::seconds(def.grace_secs.min(i64::MAX as u64) as i64);
    let keep = def.keep_missed();
    // Each evaluation must decide at least one occurrence to make progress.
    let max_scan = max_scan.max(keep + 1);
    // Missed occurrences that may still run: the latest `keep` seen so far.
    let mut candidates: VecDeque<Occurrence> = VecDeque::new();
    let mut on_time: Vec<Occurrence> = Vec::new();
    let mut scanned = 0usize;
    let mut last_seen: Option<DateTime<Utc>> = None;
    let windows = compile_windows(&def.maintenance).unwrap_or_default();
    let mut held: Option<(DateTime<Utc>, DateTime<Utc>)> = None;

    compiled.scan(after, until, &mut |o| {
        if scanned == max_scan {
            return false;
        }
        if let Some((w, end)) = window_at(&windows, o.scheduled_for) {
            match w.action {
                WindowAction::Skip => {
                    scanned += 1;
                    last_seen = Some(o.scheduled_for);
                    out.in_window_total += 1;
                    if out.in_window.len() == SKIP_DETAIL {
                        out.in_window.remove(0);
                    }
                    out.in_window.push((o, w.label()));
                    return true;
                }
                WindowAction::Hold if now < end => {
                    // Not decided yet: stop just before it until the window ends.
                    held = Some((o.scheduled_for, end));
                    return false;
                }
                WindowAction::Hold => {
                    out.held_by.insert(o.key.clone(), w.label());
                }
            }
        }
        scanned += 1;
        last_seen = Some(o.scheduled_for);
        if now - o.scheduled_for <= grace {
            on_time.push(o);
        } else if keep == 0 {
            out.skip(o);
        } else {
            candidates.push_back(o);
            if candidates.len() > keep
                && let Some(old) = candidates.pop_front()
            {
                out.skip(old);
            }
        }
        true
    });

    if scanned == max_scan && last_seen.is_some_and(|t| t < until) {
        // More occurrences remain. Leave the undecided candidates for the
        // next evaluation, which starts just before the oldest of them.
        out.truncated = true;
        out.evaluated_until = match candidates.front() {
            Some(first) => first.scheduled_for - Duration::milliseconds(1),
            None => last_seen.unwrap_or(from),
        };
        out.run = on_time;
        return out;
    }
    if let Some((due, end)) = held {
        out.evaluated_until = due - Duration::milliseconds(1);
        out.held_until = Some(end);
    }
    if def.missed == MissedRunPolicy::RunLatest && !on_time.is_empty() {
        for o in candidates.drain(..) {
            out.skip(o);
        }
    }
    out.missed_runs = candidates.len();
    out.run = candidates.into_iter().chain(on_time).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 6, 1, h, m, 0)
            .single()
            .expect("valid")
    }

    fn every_10_min(missed: MissedRunPolicy) -> (TriggerDefinition, Compiled) {
        let mut def = TriggerDefinition::new(Schedule::Interval {
            every_secs: 600,
            anchor: utc(0, 0),
        });
        def.missed = missed;
        let c = def.schedule.compile().expect("compiles");
        (def, c)
    }

    fn keys(o: &[Occurrence]) -> Vec<String> {
        o.iter()
            .map(|o| o.scheduled_for.format("%H:%M").to_string())
            .collect()
    }

    #[test]
    fn on_time_occurrences_always_run() {
        let (def, c) = every_10_min(MissedRunPolicy::Skip);
        let p = plan(&def, &c, utc(0, 55), utc(1, 0), 1000);
        assert_eq!(keys(&p.run), vec!["01:00"]);
        assert_eq!(p.skipped_total, 0);
        assert_eq!(p.evaluated_until, utc(1, 0));
    }

    #[test]
    fn missed_skip_latest_and_all() {
        // Off from 00:05 to 01:00: 00:10 … 00:50 were missed, 01:00 is on time.
        let (skip, c) = every_10_min(MissedRunPolicy::Skip);
        let p = plan(&skip, &c, utc(0, 5), utc(1, 0), 1000);
        assert_eq!(keys(&p.run), vec!["01:00"]);
        assert_eq!(p.skipped_total, 5);
        assert_eq!(p.skipped_range, Some((utc(0, 10), utc(0, 50))));

        let (latest, c) = every_10_min(MissedRunPolicy::RunLatest);
        let p = plan(&latest, &c, utc(0, 5), utc(1, 0), 1000);
        assert_eq!(
            keys(&p.run),
            vec!["01:00"],
            "the on-time run serves as the catch-up"
        );
        assert_eq!(p.missed_runs, 0);
        assert_eq!(p.skipped_total, 5);
        // Back at 01:05, after 01:00 too was missed: catch up once.
        let p = plan(&latest, &c, utc(0, 5), utc(1, 5), 1000);
        assert_eq!(keys(&p.run), vec!["01:00"]);
        assert_eq!(p.missed_runs, 1);
        assert_eq!(
            keys(&p.skipped),
            vec!["00:10", "00:20", "00:30", "00:40", "00:50"]
        );

        let (all, c) = every_10_min(MissedRunPolicy::RunAll { max: 3 });
        let p = plan(&all, &c, utc(0, 5), utc(1, 0), 1000);
        assert_eq!(keys(&p.run), vec!["00:30", "00:40", "00:50", "01:00"]);
        assert_eq!(p.skipped_total, 2);
    }

    #[test]
    fn grace_decides_what_counts_as_missed() {
        let (mut def, c) = every_10_min(MissedRunPolicy::Skip);
        def.grace_secs = 0;
        assert!(
            plan(&def, &c, utc(0, 55), utc(1, 0) + Duration::seconds(1), 10)
                .run
                .is_empty()
        );
        def.grace_secs = 120;
        assert_eq!(plan(&def, &c, utc(0, 55), utc(1, 1), 10).run.len(), 1);
    }

    #[test]
    fn active_period_bounds_occurrences() {
        let (mut def, c) = every_10_min(MissedRunPolicy::RunAll { max: 100 });
        def.active_from = Some(utc(0, 20));
        def.active_until = Some(utc(0, 40));
        let p = plan(&def, &c, utc(0, 0), utc(1, 0), 1000);
        assert_eq!(keys(&p.run), vec!["00:20", "00:30", "00:40"]);
    }

    #[test]
    fn scan_limit_continues_without_losing_the_latest() {
        // 100 missed occurrences, scanning 30 at a time, RunLatest: only the
        // very latest runs, however many evaluations it takes.
        let (def, c) = every_10_min(MissedRunPolicy::RunLatest);
        let now = utc(0, 0) + Duration::minutes(10 * 100) + Duration::minutes(5);
        let mut from = utc(0, 0);
        let mut runs = Vec::new();
        let mut skipped = 0;
        for _ in 0..10 {
            let p = plan(&def, &c, from, now, 30);
            runs.extend(p.run.clone());
            skipped += p.skipped_total;
            from = p.evaluated_until;
            if !p.truncated {
                break;
            }
        }
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].scheduled_for, utc(0, 0) + Duration::minutes(1000));
        assert_eq!(skipped, 99);
        assert_eq!(from, now);
    }

    #[test]
    fn nothing_when_time_has_not_moved_forward() {
        let (def, c) = every_10_min(MissedRunPolicy::RunLatest);
        let p = plan(&def, &c, utc(1, 0), utc(0, 30), 10);
        assert!(p.run.is_empty());
        assert_eq!(p.evaluated_until, utc(1, 0), "never moves backwards");
    }

    #[test]
    fn definitions_round_trip_with_defaults() {
        let json =
            r#"{"schedule":{"type":"interval","every_secs":60,"anchor":"2026-01-01T00:00:00Z"}}"#;
        let def: TriggerDefinition = serde_json::from_str(json).expect("parses");
        assert_eq!(def.missed, MissedRunPolicy::RunLatest);
        assert_eq!(def.grace_secs, 60);
        let mut d2 = def.clone();
        d2.missed = MissedRunPolicy::RunAll { max: 5 };
        let s = serde_json::to_string(&d2).expect("serialises");
        assert!(
            s.contains(r#""missed":{"policy":"run_all","max":5}"#),
            "{s}"
        );
        assert_eq!(
            serde_json::from_str::<TriggerDefinition>(&s).expect("parses"),
            d2
        );
    }
}
