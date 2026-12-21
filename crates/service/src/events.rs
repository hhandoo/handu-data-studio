//! Custom events raised from the command line (ADR-0044):
//! `hds-runtime raise-event NAME` records the event in the shared
//! `runtime.sqlite` and wakes the background runtime if it runs. Whichever
//! process leads the schedules starts the triggers waiting for it; the app
//! also looks every few seconds.

use std::path::Path;

use hds_core::AppPaths;
use hds_scheduler::{Ledger, check_event_name};

use crate::ipc::{Client, IpcError, RuntimeDir};

/// Raise `name` from the command line. Returns the event's id and whether
/// the background runtime was woken (it was not running otherwise).
pub fn raise_from_cli(paths: &AppPaths, name: &str) -> Result<(i64, bool), String> {
    check_event_name(name)?;
    paths
        .ensure()
        .map_err(|e| format!("the data folder cannot be used: {e}"))?;
    raise(&paths.data_dir, name, "from the command line")
}

/// Raise `name` in the schedules kept in `data_dir`, `source` saying from
/// where; for a pipeline run, `hds_runtime::event_source_of_pipeline`
/// (ADR-0054). Wakes the background runtime if it runs. Returns the event's
/// id and whether the runtime was woken.
pub fn raise(data_dir: &Path, name: &str, source: &str) -> Result<(i64, bool), String> {
    check_event_name(name)?;
    let ledger = Ledger::open(&data_dir.join("runtime.sqlite"), &data_dir.join("backups"))
        .map_err(|e| format!("the schedules cannot be opened: {e}"))?;
    let id = ledger
        .raise_event(name, source, chrono::Utc::now())
        .map_err(|e| format!("the event could not be recorded: {e}"))?;
    let woke = match Client::new(RuntimeDir::new(data_dir)).call("poke", serde_json::Value::Null) {
        Ok(_) => true,
        Err(IpcError::NotRunning) => false,
        // Recorded all the same; the leader finds it within seconds.
        Err(e) => {
            tracing::warn!("the background runtime could not be woken: {e}");
            false
        }
    };
    Ok((id, woke))
}
