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
//! Event-driven triggers (file arrival, upstream completion, SQL
//! conditions, startup, login, …) and the runtime process that hosts this
//! crate are later steps; see IMPLEMENTATION_PLAN.md, Phase 6.

pub mod clock;
pub mod engine;
pub mod ledger;
pub mod policy;
pub mod schedule;

pub use clock::{Clock, ManualClock, SystemClock};
pub use engine::{Scheduler, SchedulerConfig, TickReport};
pub use ledger::{
    Committed, EventRow, HistoryRow, Lease, Ledger, LedgerError, LedgerResult, OccurrenceRow,
    RUNTIME_MIGRATIONS, RequestRow, TargetRow, TriggerRow, fmt_time, parse_time,
};
pub use policy::{MissedRunPolicy, Plan, TriggerDefinition, plan};
pub use schedule::{
    Compiled, DstPolicy, FoldPolicy, GapPolicy, Occurrence, Schedule, ScheduleError,
};
