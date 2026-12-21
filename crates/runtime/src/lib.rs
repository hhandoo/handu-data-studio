//! Pipeline execution for the background runtime (IMPLEMENTATION_PLAN
//! D2–D4, Phase 5). A library first: the app runs pipelines in process for
//! debug runs, and the runtime process will host the same code.
//!
//! - [`pipeline`]: the pipeline document (activities, dependencies with
//!   conditions, retry and timeout policies).
//! - [`validate`](mod@validate): names, references, loops and bounds.
//! - [`exec`]: the DAG executor: parallel branches, dependency conditions,
//!   retries with backoff, timeouts, cancellation, resume.
//! - [`files`]: pipeline files in a project (`pipelines/<id>.hdp.json`).
//! - [`store`]: immutable published snapshots and run history in
//!   `runtime.sqlite`, written as the run goes.
//! - [`jobs`]: triggers and the executor joined: timed and event triggers,
//!   dispatch within limits, the background loop.
//! - [`watch`]: folder scans for file-arrival triggers.
//!
//! Activities that need connections, sessions or the project (`sql`,
//! `copy`, `run_recipe`, `data_quality`) are carried out by an [`ActivityHost`] the caller
//! provides; this crate holds no connection or credential.

pub mod condition;
pub mod exec;
pub mod files;
pub mod jobs;
pub mod pipeline;
pub mod sessions;
pub mod store;
pub mod validate;
pub mod watch;

pub use condition::CompareOp;
pub use exec::{
    ActivityContext, ActivityHost, ActivityResult, ActivityStatus, CancelToken, MAX_PIPELINE_DEPTH,
    NoObserver, RunEvent, RunObserver, RunOptions, RunOutcome, RunStatus, Sleeper, ThreadSleeper,
    execute,
};
pub use jobs::{
    CALENDAR_MAX_PER_TRIGGER, ConditionProbe, DEFAULT_GLOBAL_LIMIT, DeferCheck, FILE_POLL_SECS,
    JobError, JobHost, JobResult, JobService, JobStatus, QualityRun, QualityRuns, StepReport,
    TriggerInfo, calendar, condition_holds, event_source_of_pipeline, next_due, preview,
};
pub use pipeline::{
    Activity, ActivityKind, Condition, Dependency, FailOn, PIPELINE_FORMAT_VERSION, Pipeline,
    Position, RetryPolicy,
};
pub use sessions::{
    LoginSession, LoginSessions, LogindSessions, RESUME_MIN_SLEEP, describe_span, parse_session,
    slept,
};
pub use store::{
    AttemptRow, Recorder, RunRow, RunStore, Snapshot, StoreError, StoreResult, content_hash,
};
pub use validate::{
    Issue, MAX_FOR_EACH_ITEMS, MAX_FOR_EACH_PARALLEL, MAX_UNTIL_ITERATIONS, notebook_path_ok,
    script_path_ok, validate,
};
