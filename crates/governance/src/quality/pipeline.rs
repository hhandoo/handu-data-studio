//! Data-quality checks run by a pipeline activity (ADR-0032).
//!
//! The rules are read from the project the pipeline belongs to and the
//! results are recorded in its database, as for a run from the Quality
//! view, so the Quality view, scorecards and data-quality triggers see
//! them. The run may happen in the background runtime while the app has
//! the project open: the database is opened on its own, never created or
//! migrated ([`Project::database_at`]).
//!
//! A run records who started it as `pipeline:<run id>:<pipeline id>`
//! ([`started_by`]), so a data-quality trigger can tell which pipeline run
//! recorded it ([`pipeline_run_of`]) and refuse to start remediation from
//! remediation. [`ProjectQualityRuns`] reads the runs for those triggers.

use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use hds_project::Project;
use hds_runtime::{QualityRun, QualityRuns};
use rusqlite::{Connection, params};

use crate::quality::check::{Sources, Status, check_rules, record};
use crate::quality::rules::{QualityFiles, Rule};
use crate::quality::sql::Location;
use crate::quality::store;

/// How a run started by a pipeline run is recorded.
pub fn started_by(pipeline_id: &str, run_id: i64) -> String {
    format!("pipeline:{run_id}:{pipeline_id}")
}

/// The pipeline run (its id and its pipeline's) that recorded a quality
/// run, from its `started_by`.
pub fn pipeline_run_of(started_by: &str) -> Option<(i64, &str)> {
    let rest = started_by.strip_prefix("pipeline:")?;
    let (run, pipeline) = rest.split_once(':')?;
    run.parse::<i64>().ok().map(|r| (r, pipeline))
}

/// The pipeline whose run recorded a quality run, from its `started_by`.
pub fn pipeline_of(started_by: &str) -> Option<&str> {
    pipeline_run_of(started_by).map(|(_, p)| p)
}

/// Quality runs recorded after `since` (oldest first, at most `limit`),
/// with the tables whose rules failed or warned.
pub fn finished_since(
    db: &Connection,
    since: DateTime<Utc>,
    limit: usize,
) -> rusqlite::Result<Vec<QualityRun>> {
    let since = since.to_rfc3339_opts(SecondsFormat::Millis, true);
    // Only runs recorded on this computer count (F64): a run without this
    // computer's mark came with the database file, or was changed since.
    // Rows are read until `limit` marked ones are found, so forged rows
    // cannot crowd the recorded ones out.
    let mut runs = db.prepare(
        "SELECT id, finished_at, started_by, mark FROM quality_runs
         WHERE finished_at > ?1 AND mark LIKE 'v1:%'
         ORDER BY finished_at, id",
    )?;
    let rows = runs.query_map(params![since], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        if out.len() >= limit {
            break;
        }
        let (id, finished, by, mark) = row?;
        if store::run_mark(db, id)? != mark {
            continue;
        }
        // A time that cannot be read is skipped: it was not written here.
        let Ok(finished_at) = DateTime::parse_from_rfc3339(&finished) else {
            continue;
        };
        let broken = store::broken_in_run(db, id)?;
        out.push(QualityRun {
            id,
            finished_at: finished_at.with_timezone(&Utc),
            pipeline_run: pipeline_run_of(&by).map(|(r, _)| r),
            broken,
        });
    }
    Ok(out)
}

/// Reads quality runs from a project's database for data-quality
/// triggers, without migrating it: a project not yet opened in this
/// version of the app is reported, not changed.
#[derive(Debug, Clone, Copy)]
pub struct ProjectQualityRuns;

impl QualityRuns for ProjectQualityRuns {
    fn finished_since(
        &self,
        project: &Path,
        since: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<QualityRun>, String> {
        let db = Project::database_at(project).map_err(|e| e.to_string())?;
        finished_since(&db, since, limit)
            .map_err(|e| format!("the project's data-quality results could not be read: {e}"))
    }
}

/// How many of the rules checked came out each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub passed: u32,
    pub warnings: u32,
    pub failed: u32,
    pub errors: u32,
    pub skipped: u32,
}

impl Counts {
    pub fn total(&self) -> u32 {
        self.passed + self.warnings + self.failed + self.errors + self.skipped
    }

    fn add(&mut self, status: Status) {
        let n = match status {
            Status::Passed => &mut self.passed,
            Status::Warning => &mut self.warnings,
            Status::Failed => &mut self.failed,
            Status::Error => &mut self.errors,
            Status::Skipped => &mut self.skipped,
        };
        *n += 1;
    }
}

/// One rule that did not pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotPassed {
    pub rule_id: String,
    pub name: String,
    pub status: Status,
}

/// What a pipeline's checks found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineChecks {
    /// The quality run recorded (0 when stopped before any rule).
    pub run_id: i64,
    pub counts: Counts,
    /// In the order the rules were checked.
    pub not_passed: Vec<NotPassed>,
    /// Stopped before every rule was checked.
    pub cancelled: bool,
}

/// The rules a pipeline activity checks: every enabled rule, or those
/// about `asset`, or only `rule_ids`. A chosen rule that no longer exists,
/// or a choice that leaves nothing enabled, is an error a person can act on.
pub fn rules_for(root: &Path, asset: &str, rule_ids: &[String]) -> Result<Vec<Rule>, String> {
    if !asset.is_empty() {
        Location::of(asset)?;
    }
    let all = QualityFiles::new(root).rules().map_err(|e| e.to_string())?;
    if let Some(gone) = rule_ids.iter().find(|id| !all.iter().any(|r| &r.id == *id)) {
        return Err(format!(
            "the rule {gone:?} no longer exists in this project; choose the rules again"
        ));
    }
    let chosen: Vec<Rule> = all
        .into_iter()
        .filter(|r| asset.is_empty() || r.asset == asset)
        .filter(|r| rule_ids.is_empty() || rule_ids.contains(&r.id))
        .collect();
    if chosen.is_empty() {
        return Err(if asset.is_empty() {
            "the project has no data-quality rules to check".into()
        } else {
            format!(
                "there are no data-quality rules about {}",
                crate::catalog::name_from_key(asset)
            )
        });
    }
    if !chosen.iter().any(|r| r.enabled) {
        return Err("every chosen rule is turned off".into());
    }
    Ok(chosen)
}

/// Checks the rules a pipeline activity chose in the project at `root`
/// and records the run there. Custom SQL runs only where it was approved
/// on this computer; other rules run as in the Quality view. `cancelled`
/// is asked between rules.
pub fn run_for_pipeline(
    root: &Path,
    asset: &str,
    rule_ids: &[String],
    sources: &mut dyn Sources,
    started_by: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<PipelineChecks, String> {
    // Opened first: a project this build cannot write is refused before
    // anything is read.
    let db = Project::database_at(root).map_err(|e| e.to_string())?;
    let rules = rules_for(root, asset, rule_ids)?;
    let approved = store::approved_rules(&db, &rules).map_err(|e| e.to_string())?;
    let checked = check_rules(&rules, sources, &|id, _| approved.contains(id), cancelled);
    let report = record(&db, checked, started_by)
        .map_err(|e| format!("the results could not be recorded in the project: {e}"))?;
    let mut counts = Counts::default();
    let mut not_passed = Vec::new();
    for r in &report.results {
        counts.add(r.outcome.status);
        if r.outcome.status != Status::Passed {
            not_passed.push(NotPassed {
                rule_id: r.rule.id.clone(),
                name: r.rule.name.clone(),
                status: r.outcome.status,
            });
        }
    }
    Ok(PipelineChecks {
        run_id: report.run_id,
        counts,
        not_passed,
        cancelled: report.cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_by_names_the_pipeline_whatever_its_id() {
        for id in ["nightly", "a:b", "x:1:y", ""] {
            assert_eq!(pipeline_of(&started_by(id, 42)), Some(id));
        }
        assert_eq!(pipeline_of("app"), None);
        assert_eq!(pipeline_of("pipeline:x:nightly"), None);
        assert_eq!(pipeline_of("pipeline:12"), None);
        assert_eq!(pipeline_run_of(&started_by("a:b", 7)), Some((7, "a:b")));
    }
}
