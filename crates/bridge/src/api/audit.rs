//! The audit log, read and exported by the person at the computer.

use crate::state;
use anyhow::{Context, Result};
use hds_metadata::AuditFilter;
use std::io::Write;
use std::path::Path;

pub struct AuditEntryDto {
    pub id: i64,
    pub occurred_at: String,
    pub category: String,
    pub action: String,
    pub target: String,
    /// `ok`, `refused` or `failed`.
    pub outcome: String,
    pub detail: String,
    pub actor: String,
}

pub struct AuditVerificationDto {
    pub entries: u64,
    /// The first entry whose chain does not hold, if any.
    pub first_broken_id: Option<i64>,
}

/// Entries newest first; `before_id` pages back.
pub fn audit_list(
    category: Option<String>,
    text: Option<String>,
    before_id: Option<i64>,
    limit: u32,
) -> Result<Vec<AuditEntryDto>> {
    let st = state::get()?;
    let entries = st.store.lock().audit_list(&AuditFilter {
        category: category.filter(|c| !c.is_empty()),
        text,
        before_id,
        limit,
    })?;
    Ok(entries
        .into_iter()
        .map(|e| AuditEntryDto {
            id: e.id,
            occurred_at: e.occurred_at,
            category: e.category,
            action: e.action,
            target: e.target,
            outcome: e.outcome,
            detail: e.detail,
            actor: e.actor,
        })
        .collect())
}

pub fn audit_verify() -> Result<AuditVerificationDto> {
    let v = state::get()?.store.lock().audit_verify()?;
    Ok(AuditVerificationDto {
        entries: v.entries,
        first_broken_id: v.first_broken_id,
    })
}

/// Write every entry, oldest first, as JSON Lines to `dest` (a new file, or
/// an existing one when `overwrite`). Returns the number written.
pub fn audit_export(dest: String, overwrite: bool) -> Result<u64> {
    let dest = Path::new(&dest);
    if dest.exists() && !overwrite {
        anyhow::bail!("{} already exists", dest.display());
    }
    let dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("could not write in {}", dir.display()))?;
    let n = {
        let st = state::get()?;
        let store = st.store.lock();
        let mut w = std::io::BufWriter::new(tmp.as_file_mut());
        let n = store.audit_export_jsonl(&mut w)?;
        w.flush()?;
        n
    };
    tmp.as_file().sync_all()?;
    tmp.persist(dest)
        .map_err(|e| e.error)
        .with_context(|| format!("could not write {}", dest.display()))?;
    crate::audit_log::write(
        hds_metadata::AuditEvent::new("settings", "exported the audit log", "")
            .detail(format!("{n} entries")),
    );
    Ok(n)
}
