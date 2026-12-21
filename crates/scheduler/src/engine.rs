//! One scheduler evaluation ("tick"): take the lease, evaluate every enabled
//! trigger from where it was last evaluated up to now, and record the
//! decisions in the ledger. The caller (the background runtime) calls
//! [`Scheduler::tick`] on a timer and sleeps until [`TickReport::next_wake`]
//! or its own maximum interval, whichever is sooner.

use chrono::{DateTime, Duration, Utc};

use crate::clock::Clock;
use crate::ledger::{Ledger, LedgerError, LedgerResult, fmt_time};
use crate::maintenance::compile_windows;
use crate::policy::plan;

#[derive(Debug, Clone)]
pub struct SchedulerConfig {
    /// Identifies this process in the lease (for example `runtime:<pid>:<boot id>`).
    pub holder: String,
    /// How long a lease lasts without renewal. Ticks must come more often.
    pub lease_ttl: Duration,
    /// Most occurrences one trigger evaluation looks at; a larger backlog
    /// is worked through over several ticks.
    pub max_scan: usize,
    /// How far ahead the next wake-up time is searched.
    pub horizon: Duration,
}

impl SchedulerConfig {
    pub fn new(holder: impl Into<String>) -> Self {
        Self {
            holder: holder.into(),
            lease_ttl: Duration::seconds(90),
            max_scan: 100_000,
            horizon: Duration::days(400),
        }
    }
}

/// What one tick did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TickReport {
    /// False when another process holds the lease; nothing was evaluated.
    pub leader: bool,
    /// (trigger id, occurrence key) newly queued to run.
    pub queued: Vec<(String, String)>,
    pub skipped: u64,
    /// Occurrences that were already recorded (for example after a crash).
    pub duplicates: usize,
    /// Triggers whose definition could not be used, with the reason.
    pub invalid: Vec<(String, String)>,
    /// Triggers last evaluated after "now": the clock went backwards.
    /// They wait until the clock passes their last evaluation again, so
    /// nothing runs twice.
    pub clock_went_back: Vec<String>,
    /// Triggers with more backlog than one tick looks at.
    pub backlog: Vec<String>,
    /// Triggers waiting for a maintenance window to end.
    pub held: Vec<String>,
    /// When the next occurrence of any trigger is due.
    pub next_wake: Option<DateTime<Utc>>,
}

pub struct Scheduler<C: Clock> {
    ledger: Ledger,
    clock: C,
    config: SchedulerConfig,
}

impl<C: Clock> Scheduler<C> {
    pub fn new(ledger: Ledger, clock: C, config: SchedulerConfig) -> Self {
        Self {
            ledger,
            clock,
            config,
        }
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn ledger_mut(&mut self) -> &mut Ledger {
        &mut self.ledger
    }

    pub fn clock(&self) -> &C {
        &self.clock
    }

    /// Who this scheduler takes the lease as.
    pub fn holder(&self) -> &str {
        &self.config.holder
    }

    /// Release the lease (clean shutdown).
    pub fn shutdown(&self) -> LedgerResult<()> {
        self.ledger.release_lease(&self.config.holder)
    }

    pub fn tick(&mut self) -> LedgerResult<TickReport> {
        let now = self.clock.now();
        let mut report = TickReport::default();
        if !self
            .ledger
            .acquire_lease(&self.config.holder, now, self.config.lease_ttl)?
        {
            return Ok(report);
        }
        report.leader = true;
        for trigger in self.ledger.triggers(true)? {
            if trigger.definition.schedule.is_event() {
                // Detected and recorded by the runtime, not on the clock.
                continue;
            }
            let compiled = match trigger.definition.schedule.compile() {
                Ok(c) => c,
                Err(e) => {
                    report.invalid.push((trigger.id.clone(), e.to_string()));
                    continue;
                }
            };
            if let Err(e) = compile_windows(&trigger.definition.maintenance) {
                report.invalid.push((trigger.id.clone(), e));
                continue;
            }
            let from = trigger.last_evaluated_at.unwrap_or_else(|| {
                trigger
                    .definition
                    .backfill_from
                    .unwrap_or(trigger.created_at)
            });
            if now < from {
                if trigger.last_evaluated_at.is_some() {
                    report.clock_went_back.push(trigger.id.clone());
                    self.ledger.record_event(
                        Some(&trigger.id),
                        "clock_went_back",
                        &format!(
                            "the clock reads {} but this trigger was evaluated up to {}; waiting until then",
                            fmt_time(now),
                            fmt_time(from)
                        ),
                        now,
                    )?;
                }
                self.note_next(&mut report, &compiled, from);
                continue;
            }
            let p = plan(
                &trigger.definition,
                &compiled,
                from,
                now,
                self.config.max_scan,
            );
            let committed = match self
                .ledger
                .commit_plan(&self.config.holder, &trigger.id, &p, now)
            {
                Ok(c) => c,
                Err(LedgerError::LeaseLost) => {
                    // Another process took over mid-tick; stop writing.
                    report.leader = false;
                    return Ok(report);
                }
                Err(e) => return Err(e),
            };
            report.skipped += p.skipped_total + p.in_window_total;
            report.duplicates += committed.duplicates;
            report.queued.extend(
                committed
                    .queued
                    .into_iter()
                    .map(|k| (trigger.id.clone(), k)),
            );
            if p.truncated {
                report.backlog.push(trigger.id.clone());
                report.next_wake = Some(now);
            } else if let Some(end) = p.held_until {
                report.held.push(trigger.id.clone());
                report.next_wake = Some(report.next_wake.map_or(end, |w| w.min(end)));
            } else {
                self.note_next(&mut report, &compiled, p.evaluated_until);
            }
        }
        Ok(report)
    }

    fn note_next(
        &self,
        report: &mut TickReport,
        compiled: &crate::schedule::Compiled,
        after: DateTime<Utc>,
    ) {
        if let Some(o) = compiled.next_after(after, self.config.horizon) {
            report.next_wake = Some(
                report
                    .next_wake
                    .map_or(o.scheduled_for, |w| w.min(o.scheduled_for)),
            );
        }
    }
}
