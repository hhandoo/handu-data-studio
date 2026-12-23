//! Schedules: triggers that run published pipeline versions. The scheduler
//! and dispatcher are `hds_runtime::JobService` over the app's
//! `runtime.sqlite`; this module converts DTOs and supplies the activity
//! host (`pipelines::ScheduledHosts`).
//!
//! Started by the app after the engine is ready ([`scheduler_start`]) and
//! stopped before it exits ([`scheduler_stop`]). Only one process leads at a
//! time (the lease). While the background runtime answers, the app defers
//! to it: the runtime runs the schedules, and the app passes on app starts,
//! "run now", finished debug runs and cancellations (`background`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use hds_runtime::{files, JobService, DEFAULT_GLOBAL_LIMIT};
use hds_scheduler::{Ledger, SystemClock, TriggerDefinition};
use parking_lot::Mutex;

use crate::api::background::{runtime_answers, tell_runtime};
use crate::api::pipelines::{
    pipelines_dir, process_holder, store, RunReviewItemDto, ScheduledHosts,
};
use crate::state;

pub struct SchedulerStatusDto {
    /// The scheduler is running in this app.
    pub running: bool,
    /// This app runs the schedules (false: another instance of the app does).
    pub leader: bool,
    pub runs_in_progress: u32,
    pub queued: u32,
    pub last_tick: Option<String>,
    pub next_wake: Option<String>,
    pub last_error: Option<String>,
    /// The app stands back: the background runtime runs the schedules.
    pub deferring: bool,
    /// The computer's IANA time zone, for new schedules.
    pub local_timezone: String,
}

pub struct TriggerDto {
    pub id: String,
    pub name: String,
    /// The definition as JSON (schedule, missed-run policy, grace, period).
    pub definition_json: String,
    pub enabled: bool,
    pub created_at: String,
    pub pipeline_id: Option<String>,
    /// The pinned (published) version of the pipeline.
    pub pipeline_version: Option<i64>,
    /// The Git commit the schedule runs (full id); empty when it runs the
    /// pipeline as it was in the working folder when saved (ADR-0049).
    pub source_commit: String,
    pub project_path: Option<String>,
    pub max_concurrent: u32,
    pub next_run: Option<String>,
    pub last: Option<OccurrenceDto>,
    pub runs_in_progress: u32,
    /// For a file-arrival trigger: why its folder cannot be watched now.
    pub problem: Option<String>,
}

/// One occurrence: when it was due, what was decided and why, and the
/// request and run it led to.
pub struct OccurrenceDto {
    pub key: String,
    pub scheduled_for: String,
    pub detected_at: String,
    /// `run` or `skipped`.
    pub decision: String,
    pub reason: String,
    pub request_state: Option<String>,
    pub run_id: Option<i64>,
    pub run_status: Option<String>,
    pub run_message: Option<String>,
    pub run_started_at: Option<String>,
    pub run_finished_at: Option<String>,
}

pub struct SchedulerEventDto {
    pub trigger_id: Option<String>,
    pub at: String,
    pub kind: String,
    pub detail: String,
}

/// One run due in the calendar.
pub struct CalendarEntryDto {
    pub trigger_id: String,
    pub trigger_name: String,
    pub at: String,
    /// What a maintenance window does to it, if one does.
    pub maintenance: Option<String>,
}

pub struct PreviewDto {
    pub at: String,
    pub window_start: Option<String>,
    pub window_end: Option<String>,
    /// Set when the occurrence falls in a maintenance window: what happens
    /// to it ("held by the maintenance window …").
    pub maintenance: Option<String>,
}

static SERVICE: Mutex<Option<Arc<JobService>>> = Mutex::new(None);

fn time(t: DateTime<Utc>) -> String {
    t.to_rfc3339()
}

/// The service, created on first use (not started).
fn service() -> Result<Arc<JobService>> {
    let mut guard = SERVICE.lock();
    if let Some(s) = guard.as_ref() {
        return Ok(s.clone());
    }
    let st = state::get()?;
    let ledger = Ledger::open(
        &st.paths.data_dir.join("runtime.sqlite"),
        &st.paths.backups_dir(),
    )?;
    let s = Arc::new(JobService::new(
        ledger,
        store()?,
        Arc::new(SystemClock),
        process_holder(),
        Arc::new(ScheduledHosts::default()),
        Arc::new(hds_runtime::ThreadSleeper),
        DEFAULT_GLOBAL_LIMIT,
    ));
    s.set_defer(Some(Box::new(runtime_answers)));
    s.set_quality_runs(Some(Arc::new(hds_governance::quality::ProjectQualityRuns)));
    // In the app, SQL conditions are checked on its open connections.
    s.set_condition_probe(Some(Arc::new(hds_service::SqlConditions::new(Arc::new(
        crate::api::pipelines::OpenSessions,
    )))));
    #[cfg(target_os = "linux")]
    match hds_runtime::LogindSessions::system() {
        Ok(l) => s.set_login_sessions(Some(Arc::new(l))),
        Err(e) => tracing::warn!("login triggers cannot see sessions: {e}"),
    }
    *guard = Some(s.clone());
    Ok(s)
}

/// Wake this app's scheduler, if it runs.
pub(crate) fn poke_local() {
    let s = SERVICE.lock().clone();
    if let Some(s) = s {
        s.poke();
    }
}

/// Wake the scheduler that leads, here or in the background runtime (a run
/// was queued, a trigger changed, or a debug run finished: triggers that
/// wait for that pipeline may count it).
pub(crate) fn poke_scheduler() {
    poke_local();
    if runtime_answers() {
        tell_runtime("poke", serde_json::Value::Null);
    }
}

/// Cancel a run a schedule started, here or in the background runtime.
pub(crate) fn cancel_scheduled_run(run_id: i64) -> bool {
    let s = SERVICE.lock().clone();
    if s.is_some_and(|s| s.cancel_run(run_id)) {
        return true;
    }
    tell_runtime("cancel_run", serde_json::json!({ "run_id": run_id }))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Cancel a trigger's runs in the background runtime. Returns how many.
fn cancel_runtime_runs(id: &str) -> usize {
    tell_runtime(
        "cancel_trigger_runs",
        serde_json::json!({ "trigger_id": id }),
    )
    .and_then(|v| v.as_u64())
    .map_or(0, |n| n as usize)
}

fn local_timezone() -> String {
    iana_time_zone::get_timezone()
        .ok()
        .filter(|z| z.parse::<chrono_tz::Tz>().is_ok())
        .unwrap_or_else(|| "UTC".to_string())
}

fn status_dto(s: &JobService) -> SchedulerStatusDto {
    let st = s.status();
    SchedulerStatusDto {
        running: st.looping,
        leader: st.leader,
        runs_in_progress: st.running as u32,
        queued: st.queued as u32,
        last_tick: st.last_tick.map(time),
        next_wake: st.next_wake.map(time),
        last_error: st.last_error,
        deferring: st.deferred,
        local_timezone: local_timezone(),
    }
}

/// Start running schedules in this app (requests a previous run of the app
/// left in progress are marked failed first).
pub fn scheduler_start() -> Result<SchedulerStatusDto> {
    let s = service()?;
    s.start_loop()?;
    // While the background runtime runs the schedules, it counts the app's
    // start (this app's own note is dropped when it defers).
    if runtime_answers() {
        tell_runtime("app_started", serde_json::Value::Null);
    }
    // The first step runs on the loop thread; report what is known now.
    Ok(status_dto(&s))
}

/// Stop running schedules: runs in progress are cancelled (waiting up to
/// five seconds) and the lease is given up.
pub fn scheduler_stop() -> Result<()> {
    let s = SERVICE.lock().clone();
    if let Some(s) = s {
        s.stop(Duration::from_secs(5));
    }
    Ok(())
}

pub fn scheduler_status() -> Result<SchedulerStatusDto> {
    let s = service()?;
    Ok(status_dto(&s))
}

fn occurrence_dto(h: hds_scheduler::HistoryRow) -> OccurrenceDto {
    OccurrenceDto {
        key: h.key,
        scheduled_for: time(h.scheduled_for),
        detected_at: time(h.detected_at),
        decision: h.decision,
        reason: h.reason,
        request_state: h.request_state,
        run_id: h.run_id,
        run_status: h.run_status,
        run_message: h.run_message,
        run_started_at: h.run_started_at.map(time),
        run_finished_at: h.run_finished_at.map(time),
    }
}

pub fn scheduler_triggers() -> Result<Vec<TriggerDto>> {
    let s = service()?;
    let mut out = Vec::new();
    for t in s.triggers()? {
        out.push(TriggerDto {
            id: t.trigger.id,
            name: t.trigger.name,
            definition_json: serde_json::to_string(&t.trigger.definition)?,
            enabled: t.trigger.enabled,
            created_at: time(t.trigger.created_at),
            pipeline_id: t.target.as_ref().map(|g| g.pipeline_id.clone()),
            pipeline_version: t.version,
            source_commit: t.source_commit,
            project_path: t.target.as_ref().map(|g| g.project_path.clone()),
            max_concurrent: t.target.as_ref().map_or(1, |g| g.max_concurrent),
            next_run: t.next_run.map(time),
            last: t.last.map(occurrence_dto),
            runs_in_progress: t.running as u32,
            problem: t.problem,
        });
    }
    Ok(out)
}

fn parse_definition(json: &str) -> Result<TriggerDefinition> {
    serde_json::from_str(json).map_err(|e| anyhow!("the schedule is not valid: {e}"))
}

/// Create (no `id`) or update a trigger for pipeline `pipeline_id` of the
/// open project. The pipeline is published as it is now and that version is
/// pinned. Returns the trigger id.
pub fn scheduler_save_trigger(
    id: Option<String>,
    name: String,
    definition_json: String,
    enabled: bool,
    pipeline_id: String,
    max_concurrent: u32,
    source_commit: String,
) -> Result<String> {
    let target = name.clone();
    let action = if id.is_none() {
        "created a schedule"
    } else {
        "changed a schedule"
    };
    let detail = format!(
        "pipeline {pipeline_id}{}; {}",
        if source_commit.trim().is_empty() {
            String::new()
        } else {
            format!(" at commit {}", source_commit.trim())
        },
        if enabled { "on" } else { "off" }
    );
    crate::audit_log::record(
        "schedules",
        action,
        &target,
        detail,
        scheduler_save_trigger_unaudited(
            id,
            name,
            definition_json,
            enabled,
            pipeline_id,
            max_concurrent,
            source_commit,
        ),
    )
}

fn scheduler_save_trigger_unaudited(
    id: Option<String>,
    name: String,
    definition_json: String,
    enabled: bool,
    pipeline_id: String,
    max_concurrent: u32,
    source_commit: String,
) -> Result<String> {
    let def = parse_definition(&definition_json)?;
    if let hds_scheduler::Schedule::SqlCondition {
        connection_id, sql, ..
    } = &def.schedule
    {
        // Checked now when the connection is open; otherwise at its first check.
        hds_service::SqlConditions::new(Arc::new(crate::api::pipelines::OpenSessions))
            .check_query(connection_id, sql)
            .map_err(|e| anyhow!(e))?;
    }
    let project_root = {
        let st = state::get()?;
        let guard = st.project.lock();
        guard
            .as_ref()
            .context("open the project the pipeline belongs to")?
            .root()
            .to_string_lossy()
            .into_owned()
    };
    let id = id.unwrap_or_else(|| {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        format!("t{}", &hex[..12])
    });
    let root = std::path::Path::new(&project_root);
    let pipeline = pinned_pipeline(root, &pipeline_id, &source_commit)?;
    // An unattended run carries out the pinned pipeline without asking, so
    // what needs approval must be approved now (security scan F37, C3).
    let waiting = schedule_review_of(root, &pipeline)?;
    if !waiting.is_empty() {
        anyhow::bail!(
            "approve what the pipeline does before scheduling it: {}",
            waiting
                .iter()
                .map(|i| format!("{} ({})", i.activity_name, i.message))
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    let s = service()?;
    s.save_trigger(
        &id,
        &name,
        &def,
        enabled,
        &pipeline,
        &project_root,
        max_concurrent,
    )?;
    poke_scheduler();
    Ok(id)
}

/// What the unattended run reads from the project is pinned when the
/// schedule is saved: as the working folder holds it, or as a Git commit
/// holds it (ADR-0049).
fn pinned_pipeline(
    root: &std::path::Path,
    pipeline_id: &str,
    source_commit: &str,
) -> Result<hds_runtime::Pipeline> {
    if source_commit.trim().is_empty() {
        let path = files::pipeline_path(&pipelines_dir()?, pipeline_id)?;
        let pipeline = files::load_pipeline(&path)
            .with_context(|| format!("pipeline {pipeline_id} could not be read"))?;
        hds_service::pin_inputs(&pipeline, root).map_err(|e| anyhow!(e))
    } else {
        hds_service::pin_inputs_at_commit(root, pipeline_id, source_commit.trim())
            .map_err(|e| anyhow!(e))
    }
}

/// The activities of a pinned pipeline (and the pipelines it runs, all
/// pinned) that need approval and do not have it.
fn schedule_review_of(
    root: &std::path::Path,
    pipeline: &hds_runtime::Pipeline,
) -> Result<Vec<RunReviewItemDto>> {
    // Pinned children are part of the pipeline; nothing is read from disk.
    let load = |id: &str| -> Result<hds_runtime::Pipeline, String> {
        Err(format!("pipeline {id} is not pinned"))
    };
    crate::api::pipelines::unapproved(
        hds_service::review::review(pipeline, Some(root), &load),
        &crate::api::pipelines::scheduled_read_only,
    )
}

/// What the person must approve before a schedule of pipeline `pipeline_id`
/// (as the working folder holds it, or as `source_commit` does) can be
/// saved; empty when nothing.
pub fn scheduler_review_pipeline(
    pipeline_id: String,
    source_commit: String,
) -> Result<Vec<RunReviewItemDto>> {
    let project_root = {
        let st = state::get()?;
        let guard = st.project.lock();
        guard
            .as_ref()
            .context("open the project the pipeline belongs to")?
            .root()
            .to_path_buf()
    };
    let pipeline = pinned_pipeline(&project_root, &pipeline_id, &source_commit)?;
    schedule_review_of(&project_root, &pipeline)
}

pub fn scheduler_set_enabled(id: String, enabled: bool) -> Result<()> {
    let target = id.clone();
    let action = if enabled {
        "turned a schedule on"
    } else {
        "turned a schedule off"
    };
    crate::audit_log::record(
        "schedules",
        action,
        &target,
        "",
        scheduler_set_enabled_unaudited(id, enabled),
    )
}

fn scheduler_set_enabled_unaudited(id: String, enabled: bool) -> Result<()> {
    let s = service()?;
    s.set_enabled(&id, enabled)?;
    poke_scheduler();
    Ok(())
}

/// Remove a trigger. Its queued runs and runs in progress are cancelled;
/// its history is kept.
pub fn scheduler_delete_trigger(id: String) -> Result<()> {
    let target = id.clone();
    crate::audit_log::record(
        "schedules",
        "deleted a schedule",
        &target,
        "",
        scheduler_delete_trigger_unaudited(id),
    )
}

fn scheduler_delete_trigger_unaudited(id: String) -> Result<()> {
    service()?.delete_trigger(&id)?;
    cancel_runtime_runs(&id);
    Ok(())
}

/// Queue a run of the trigger now. Returns the request id.
pub fn scheduler_run_now(id: String) -> Result<i64> {
    let target = id.clone();
    crate::audit_log::record(
        "schedules",
        "ran a schedule now",
        &target,
        "",
        scheduler_run_now_unaudited(id),
    )
}

fn scheduler_run_now_unaudited(id: String) -> Result<i64> {
    let request = service()?.run_now(&id)?;
    poke_scheduler();
    Ok(request)
}

/// Raise the custom event `name` from the app (ADR-0044): triggers waiting
/// for it start, here or in the background runtime. Returns the event id.
pub fn scheduler_raise_event(name: String) -> Result<i64> {
    let target = name.clone();
    crate::audit_log::record(
        "schedules",
        "raised an event",
        &target,
        "",
        scheduler_raise_event_unaudited(name),
    )
}

fn scheduler_raise_event_unaudited(name: String) -> Result<i64> {
    let id = service()?.raise_event(&name, "from the app")?;
    poke_scheduler();
    Ok(id)
}

/// Raise the custom event `name` from a notebook cell (`hds.emit`,
/// ADR-0054), recorded as raised `source`. Audit-logged like the app's own.
pub(crate) fn raise_event_from(name: &str, source: &str) -> Result<i64> {
    crate::audit_log::record("schedules", "raised an event", name, source, {
        let id = service().and_then(|s| Ok(s.raise_event(name, source)?));
        if id.is_ok() {
            poke_scheduler();
        }
        id
    })
}

/// Cancel the trigger's runs in progress. Returns how many.
pub fn scheduler_cancel_runs(id: String) -> Result<u32> {
    let here = service()?.cancel_runs(&id);
    Ok((here + cancel_runtime_runs(&id)) as u32)
}

/// The trigger's occurrences, newest first.
pub fn scheduler_history(id: String, limit: u32) -> Result<Vec<OccurrenceDto>> {
    Ok(service()?
        .history(&id, limit as usize)?
        .into_iter()
        .map(occurrence_dto)
        .collect())
}

/// Scheduler events (clock changes, removals, cancelled or failed requests),
/// newest first; of one trigger or of all.
pub fn scheduler_events(trigger_id: Option<String>, limit: u32) -> Result<Vec<SchedulerEventDto>> {
    Ok(service()?
        .events(trigger_id.as_deref(), limit as usize)?
        .into_iter()
        .map(|e| SchedulerEventDto {
            trigger_id: e.trigger_id,
            at: time(e.at),
            kind: e.kind,
            detail: e.detail,
        })
        .collect())
}

/// The next `count` occurrences of a definition from now (the editor's
/// preview). An invalid schedule is an error with the reason.
pub fn scheduler_preview(definition_json: String, count: u32) -> Result<Vec<PreviewDto>> {
    let def = parse_definition(&definition_json)?;
    let windows = hds_scheduler::compile_windows(&def.maintenance).map_err(anyhow::Error::msg)?;
    let next = hds_runtime::preview(&def, Utc::now(), count.clamp(1, 50) as usize)
        .map_err(anyhow::Error::msg)?;
    Ok(next
        .into_iter()
        .map(|o| PreviewDto {
            at: time(o.scheduled_for),
            window_start: o.window.map(|w| time(w.0)),
            window_end: o.window.map(|w| time(w.1)),
            maintenance: hds_scheduler::maintenance::note_at(&windows, o.scheduled_for),
        })
        .collect())
}

/// The runs that turned-on timed triggers are due to start over the next
/// `days` days (1 to 31), oldest first, at most 500 per trigger and 5000 in
/// all. A trigger whose schedule cannot be read is left out (its problem
/// shows on the trigger).
pub fn scheduler_calendar(days: u32) -> Result<Vec<CalendarEntryDto>> {
    let s = service()?;
    let now = Utc::now();
    let until = now + chrono::Duration::days(i64::from(days.clamp(1, 31)));
    let mut out = Vec::new();
    for t in s.triggers()? {
        if !t.trigger.enabled {
            continue;
        }
        let Ok(list) = hds_runtime::calendar(
            &t.trigger.definition,
            now,
            until,
            hds_runtime::CALENDAR_MAX_PER_TRIGGER,
        ) else {
            continue;
        };
        for (o, note) in list {
            out.push((
                o.scheduled_for,
                CalendarEntryDto {
                    trigger_id: t.trigger.id.clone(),
                    trigger_name: t.trigger.name.clone(),
                    at: time(o.scheduled_for),
                    maintenance: note,
                },
            ));
        }
    }
    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.trigger_name.cmp(&b.1.trigger_name))
    });
    Ok(out.into_iter().take(5000).map(|(_, e)| e).collect())
}

/// IANA time zone names, for the schedule editor.
pub fn scheduler_timezones() -> Vec<String> {
    chrono_tz::TZ_VARIANTS
        .iter()
        .map(|z| z.name().to_string())
        .collect()
}
