//! The data-quality activity of a pipeline run (ADR-0032): the project's
//! rules checked on the run's warehouses and connections, and recorded in
//! the project.
//!
//! - A warehouse is opened when the first rule about it is checked and let
//!   go when the activity ends. The background runtime opens it read-only
//!   itself ([`RunWarehouses`]); the app lends the one it has open.
//! - A connection table is read through the run's connections, found by
//!   the connection name in the rule's table key ([`Connections::id_named`]):
//!   in the background runtime only connections allowed for runs without
//!   the app, in the app only connections it has open.
//! - Cancelling stops between rules and interrupts the query running.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hds_file_engine::sql_refs::SqlDialect;
use hds_governance::quality::pipeline::{PipelineChecks, started_by};
use hds_governance::quality::{
    ConnectionSource, Location, QualitySource, Sources, Status, WarehouseSource, dialect_of,
    run_for_pipeline,
};
use hds_runtime::{ActivityContext, FailOn};
use hds_warehouse::{Interrupter, Warehouse, WarehouseStore};
use parking_lot::Mutex;

use crate::activities::Connections;

/// Work to do on an open warehouse.
pub type WarehouseWork<'a> = dyn FnMut(&Warehouse) -> Result<(), String> + 'a;

/// One warehouse, open for an activity.
pub trait WarehouseHandle: Send + Sync {
    /// Run `work` on the warehouse; waits while other work uses it.
    fn with(&self, work: &mut WarehouseWork<'_>) -> Result<(), String>;
    /// Stop what runs on it now (from another thread).
    fn interrupt(&self);
}

/// Where a run's warehouses come from.
pub trait Warehouses: Send + Sync {
    /// Warehouse `name`, for one activity. The message of an error names
    /// the warehouse and what to do.
    fn open(&self, name: &str) -> Result<Arc<dyn WarehouseHandle>, String>;
}

/// Warehouses the background runtime opens itself, read-only, under the
/// app's data folder. Each is let go when the activity that opened it
/// ends, so the app can open it again.
pub struct RunWarehouses {
    store: WarehouseStore,
}

impl RunWarehouses {
    /// `root` is the folder of warehouses (`<data_dir>/warehouses`).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            store: WarehouseStore::new(root),
        }
    }
}

struct Opened {
    warehouse: Mutex<Warehouse>,
    interrupter: Interrupter,
}

impl WarehouseHandle for Opened {
    fn with(&self, work: &mut WarehouseWork<'_>) -> Result<(), String> {
        work(&self.warehouse.lock())
    }

    fn interrupt(&self) {
        self.interrupter.interrupt();
    }
}

impl Warehouses for RunWarehouses {
    fn open(&self, name: &str) -> Result<Arc<dyn WarehouseHandle>, String> {
        let w = self.store.open_read_only(name).map_err(|e| {
            format!(
                "the warehouse {name} could not be opened for this run: {e}. The background \
                 runtime cannot read a warehouse while the app has it open; close it in the \
                 app or run the pipeline from the app"
            )
        })?;
        Ok(Arc::new(Opened {
            interrupter: w.interrupter(),
            warehouse: Mutex::new(w),
        }))
    }
}

/// What to interrupt when the activity is cancelled.
#[derive(Default)]
pub(crate) struct InUse {
    warehouses: Mutex<Vec<Arc<dyn WarehouseHandle>>>,
    connections: Mutex<Vec<String>>,
}

impl InUse {
    pub(crate) fn interrupt(&self, connections: &dyn Connections) {
        for w in self.warehouses.lock().iter() {
            w.interrupt();
        }
        for id in self.connections.lock().iter() {
            connections.cancel(id);
        }
    }
}

struct RunWarehouse(Arc<dyn WarehouseHandle>);

impl QualitySource for RunWarehouse {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Duckdb
    }

    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String> {
        let mut out = Ok(Vec::new());
        self.0.with(&mut |w| {
            out = WarehouseSource { warehouse: w }.read(sql, row);
            Ok(())
        })?;
        out
    }

    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String> {
        let mut out = Ok(Vec::new());
        self.0.with(&mut |w| {
            out = WarehouseSource { warehouse: w }.columns(loc);
            Ok(())
        })?;
        out
    }
}

struct RunConnection {
    connections: Arc<dyn Connections>,
    id: String,
    database: String,
    dialect: SqlDialect,
}

impl RunConnection {
    fn with<T>(
        &self,
        mut f: impl FnMut(&mut ConnectionSource<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut out = None;
        self.connections.with_conn(&self.id, &mut |c, _| {
            out = Some(f(&mut ConnectionSource {
                conn: c,
                database: self.database.clone(),
            }));
            Ok(serde_json::Value::Null)
        })?;
        out.unwrap_or_else(|| Err("the connection did not run the check".into()))
    }
}

impl QualitySource for RunConnection {
    fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String> {
        self.with(|c| c.read(sql, row))
    }

    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String> {
        self.with(|c| c.columns(loc))
    }
}

/// The run's warehouses and connections, opened as rules need them.
pub(crate) struct RunSources {
    pub(crate) connections: Arc<dyn Connections>,
    pub(crate) warehouses: Arc<dyn Warehouses>,
    pub(crate) in_use: Arc<InUse>,
    open: HashMap<String, Result<Box<dyn QualitySource>, String>>,
}

impl RunSources {
    pub(crate) fn new(
        connections: Arc<dyn Connections>,
        warehouses: Arc<dyn Warehouses>,
        in_use: Arc<InUse>,
    ) -> Self {
        Self {
            connections,
            warehouses,
            in_use,
            open: HashMap::new(),
        }
    }

    fn open_source(&self, loc: &Location) -> Result<Box<dyn QualitySource>, String> {
        match loc {
            Location::Warehouse { warehouse, .. } => {
                let handle = self.warehouses.open(warehouse)?;
                self.in_use.warehouses.lock().push(handle.clone());
                Ok(Box::new(RunWarehouse(handle)))
            }
            Location::Connection {
                connection,
                database,
                ..
            } => {
                let id = self.connections.id_named(connection)?;
                self.in_use.connections.lock().push(id.clone());
                let mut driver = None;
                self.connections.with_conn(&id, &mut |c, _| {
                    driver = Some(c.driver());
                    Ok(serde_json::Value::Null)
                })?;
                let driver =
                    driver.ok_or_else(|| format!("connection \"{connection}\" did not answer"))?;
                Ok(Box::new(RunConnection {
                    connections: self.connections.clone(),
                    id,
                    database: database.clone(),
                    dialect: dialect_of(driver),
                }))
            }
        }
    }
}

impl Sources for RunSources {
    fn source(&mut self, loc: &Location) -> Result<&mut dyn QualitySource, String> {
        let key = loc.source_key();
        if !self.open.contains_key(&key) {
            let opened = self.open_source(loc);
            self.open.insert(key.clone(), opened);
        }
        match self.open.get_mut(&key) {
            Some(Ok(s)) => Ok(s.as_mut()),
            Some(Err(e)) => Err(e.clone()),
            None => Err("the source was not opened".into()),
        }
    }
}

/// At most this many rules are named in the message of a failed activity.
const NAMED: usize = 5;

fn status_words(s: Status) -> &'static str {
    match s {
        Status::Passed => "passed",
        Status::Warning => "warned",
        Status::Failed => "failed",
        Status::Error => "could not be checked",
        Status::Skipped => "was skipped",
    }
}

/// The activity's outcome: its output, or why it failed.
pub(crate) fn verdict(
    checks: &PipelineChecks,
    fail_on: FailOn,
) -> Result<serde_json::Value, String> {
    if checks.cancelled {
        return Err("cancelled".into());
    }
    let c = &checks.counts;
    let failing: Vec<_> = checks
        .not_passed
        .iter()
        .filter(|n| n.status != Status::Warning || fail_on == FailOn::Warning)
        .collect();
    if failing.is_empty() {
        return Ok(serde_json::json!({
            "quality_run": checks.run_id,
            "rules": c.total(),
            "passed": c.passed,
            "warnings": c.warnings,
            "failed": c.failed,
            "errors": c.errors,
            "skipped": c.skipped,
        }));
    }
    let mut named: Vec<String> = failing
        .iter()
        .take(NAMED)
        .map(|n| format!("\"{}\" {}", n.name, status_words(n.status)))
        .collect();
    if failing.len() > NAMED {
        named.push(format!("and {} more", failing.len() - NAMED));
    }
    let mut message = format!(
        "{} of {} data-quality rules did not pass: {} (quality run {}; see Catalogue, Quality)",
        failing.len(),
        c.total(),
        named.join(", "),
        checks.run_id
    );
    if c.skipped > 0 {
        message.push_str(
            ". A skipped custom SQL rule runs once its query is approved on this computer",
        );
    }
    Err(message)
}

/// Runs the activity's checks in the project at `root`.
pub(crate) fn run_checks(
    root: &Path,
    asset: &str,
    rule_ids: &[String],
    sources: &mut RunSources,
    ctx: &ActivityContext,
) -> Result<PipelineChecks, String> {
    let cancel = ctx.cancel.clone();
    run_for_pipeline(
        root,
        asset,
        rule_ids,
        sources,
        &started_by(&ctx.pipeline_id, ctx.run_id),
        &move || cancel.is_cancelled(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hds_governance::quality::{Counts, NotPassed};

    fn checks(statuses: &[Status]) -> PipelineChecks {
        let mut counts = Counts::default();
        let mut not_passed = Vec::new();
        for (i, s) in statuses.iter().enumerate() {
            match s {
                Status::Passed => counts.passed += 1,
                Status::Warning => counts.warnings += 1,
                Status::Failed => counts.failed += 1,
                Status::Error => counts.errors += 1,
                Status::Skipped => counts.skipped += 1,
            }
            if *s != Status::Passed {
                not_passed.push(NotPassed {
                    rule_id: format!("r{i}"),
                    name: format!("rule {i}"),
                    status: *s,
                });
            }
        }
        PipelineChecks {
            run_id: 9,
            counts,
            not_passed,
            cancelled: false,
        }
    }

    #[test]
    fn warnings_fail_the_activity_only_when_asked() {
        let warned = checks(&[Status::Passed, Status::Warning]);
        let out = verdict(&warned, FailOn::Failure).expect("passes");
        assert_eq!(out["quality_run"], 9);
        assert_eq!(
            (out["rules"].as_u64(), out["warnings"].as_u64()),
            (Some(2), Some(1))
        );
        assert_eq!(
            verdict(&warned, FailOn::Warning).expect_err("fails"),
            "1 of 2 data-quality rules did not pass: \"rule 1\" warned (quality run 9; see \
             Catalogue, Quality)"
        );
    }

    #[test]
    fn failures_errors_and_skips_fail_it_and_are_named() {
        let bad = checks(&[
            Status::Failed,
            Status::Error,
            Status::Skipped,
            Status::Warning,
            Status::Failed,
            Status::Failed,
            Status::Failed,
            Status::Failed,
        ]);
        let e = verdict(&bad, FailOn::Failure).expect_err("fails");
        assert!(e.starts_with("7 of 8 data-quality rules did not pass: \"rule 0\" failed, \"rule 1\" could not be checked, \"rule 2\" was skipped, \"rule 4\" failed, \"rule 5\" failed, and 2 more"), "{e}");
        assert!(
            e.ends_with("runs once its query is approved on this computer"),
            "{e}"
        );
        let mut stopped = checks(&[Status::Passed]);
        stopped.cancelled = true;
        assert_eq!(
            verdict(&stopped, FailOn::Failure).expect_err("stopped"),
            "cancelled"
        );
    }
}
