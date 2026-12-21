//! Scheduling core for the background runtime (IMPLEMENTATION_PLAN D4/D5).
//!
//! - [`clock`]: an injectable time source, so every behaviour is testable
//!   deterministically, including DST changes and clock jumps.
//! - [`schedule`]: one-time, cron (with IANA time zones and an explicit DST
//!   policy), fixed-interval and tumbling-window schedules, and the
//!   occurrences they produce, each with a stable key.
//! - [`policy`]: trigger definitions and missed-run reconciliation.
//! - [`ledger`]: `runtime.sqlite`: triggers, a scheduler lease, the
//!   occurrence ledger with `UNIQUE(trigger_id, occurrence_key)`, and
//!   execution requests written in the same transaction.
//! - [`engine`]: the tick that ties them together.
//!
//! Event triggers (app start, upstream completion, file arrival) are
//! [`Schedule`] variants with no occurrences on the clock: `hds-runtime`
//! detects their events and records them with [`Ledger::commit_events`],
//! with the same once-only keys, lease and transaction as timed ones. SQL
//! conditions, login and the separate runtime process are later steps; see
//! IMPLEMENTATION_PLAN.md, Phase 6.

pub mod clock;
pub mod engine;
pub mod ledger;
pub mod maintenance;
pub mod policy;
pub mod schedule;

pub use clock::{Clock, ManualClock, SystemClock};
pub use engine::{Scheduler, SchedulerConfig, TickReport};
pub use ledger::{
    Committed, DetectedEvent, EventRow, FinishedRun, HistoryRow, Lease, Ledger, LedgerError,
    LedgerResult, OccurrenceRow, RUNTIME_MIGRATIONS, RaisedEvent, RequestRow, TargetRow,
    TriggerRow, fmt_time, parse_time,
};
pub use maintenance::{MAX_WINDOWS, MaintenanceWindow, WindowAction, compile_windows};
pub use policy::{MissedRunPolicy, Plan, TriggerDefinition, plan};
pub use schedule::{
    Compiled, DstPolicy, FoldPolicy, GapPolicy, MAX_CONDITION_SQL, MAX_EVENT_NAME,
    MAX_SQL_CHECK_SECS, MAX_STABLE_SECS, MIN_SQL_CHECK_SECS, Occurrence, QualityOutcome, Schedule,
    ScheduleError, SqlConditionOn, UpstreamOutcome, check_event_name,
};
