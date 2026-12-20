//! What this computer found, kept in the project database
//! (`catalog_assets`, `catalog_drift`, `catalog_scans`; project migration 2).
//!
//! A scan of a source replaces what is known about that source's assets.
//! Assets the scan no longer finds are marked missing, never removed:
//! their annotations and drift history stay until a person forgets them.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::drift::{self, ColumnChange};
use super::model::{Asset, AssetKind, Column};
use crate::error::{GovernanceError, GovernanceResult};

/// An asset as last seen here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub asset: Asset,
    pub first_seen: String,
    pub last_seen: String,
    /// Set when a scan of its source no longer found it.
    pub missing_since: Option<String>,
    /// Drift events not yet marked as reviewed.
    pub open_drift: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftEvent {
    pub id: i64,
    pub asset_key: String,
    pub detected_at: String,
    pub changes: Vec<ColumnChange>,
    pub reviewed_at: Option<String>,
}

/// One source's result in a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceScan {
    pub source: String,
    /// The source's assets are in the scan. `false` when it could not be
    /// read: its assets are then left as they were, not marked missing.
    pub complete: bool,
    /// More objects than the scan's limit: assets past it were not read,
    /// so none of the source's assets are marked missing.
    pub truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    pub seen: usize,
    pub added: Vec<String>,
    /// Columns changed since the last scan (a drift event was recorded).
    pub drifted: Vec<String>,
    pub missing: Vec<String>,
    /// Missing before, found again.
    pub returned: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRecord {
    pub source: String,
    pub scanned_at: String,
    pub assets: u32,
    pub truncated: bool,
    pub error: Option<String>,
}

fn stamp(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn columns_json(cols: &[Column]) -> String {
    serde_json::to_string(cols).unwrap_or_else(|_| "[]".into())
}

const ENTRY_COLUMNS: &str = "key, kind, name, source, location, detail, description, columns_json, \
     row_estimate, first_seen, last_seen, missing_since, \
     (SELECT count(*) FROM catalog_drift d WHERE d.asset_key = a.key AND d.reviewed_at IS NULL)";

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    let kind: String = row.get(1)?;
    let cols: String = row.get(7)?;
    Ok(Entry {
        asset: Asset {
            key: row.get(0)?,
            kind: AssetKind::from_token(&kind).unwrap_or(AssetKind::File),
            name: row.get(2)?,
            source: row.get(3)?,
            location: row.get(4)?,
            detail: row.get(5)?,
            description: row.get(6)?,
            columns: serde_json::from_str(&cols).unwrap_or_default(),
            row_estimate: row.get(8)?,
        },
        first_seen: row.get(9)?,
        last_seen: row.get(10)?,
        missing_since: row.get(11)?,
        open_drift: row.get(12)?,
    })
}

/// The catalogue tables of an open project database.
pub struct Inventory<'a> {
    conn: &'a Connection,
}

impl<'a> Inventory<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn entries(&self) -> GovernanceResult<Vec<Entry>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {ENTRY_COLUMNS} FROM catalog_assets a ORDER BY lower(name), key"
        ))?;
        let rows = st.query_map([], entry)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn entry(&self, key: &str) -> GovernanceResult<Option<Entry>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {ENTRY_COLUMNS} FROM catalog_assets a WHERE key = ?1"),
                [key],
                entry,
            )
            .optional()?)
    }

    /// Records one scan. `sources` says which sources the scan covered and
    /// how far; `assets` is everything it found. In one transaction.
    pub fn apply_scan(
        &self,
        sources: &[SourceScan],
        assets: &[Asset],
        now: DateTime<Utc>,
    ) -> GovernanceResult<ScanReport> {
        let now_s = stamp(now);
        let mut report = ScanReport::default();
        let covered: HashMap<&str, &SourceScan> =
            sources.iter().map(|s| (s.source.as_str(), s)).collect();
        for a in assets {
            if !covered.contains_key(a.source.as_str()) {
                return Err(GovernanceError::Invalid(format!(
                    "{} comes from {}, which the scan does not cover",
                    a.key, a.source
                )));
            }
        }
        let tx = rusqlite::Transaction::new_unchecked(self.conn, TransactionBehavior::Immediate)?;
        let mut found = BTreeSet::new();
        for a in assets {
            if !found.insert(a.key.clone()) {
                // The same key twice in one scan: the first one counts.
                continue;
            }
            report.seen += 1;
            let fp = drift::fingerprint(&a.columns);
            let before: Option<(String, String, Option<String>)> = tx
                .query_row(
                    "SELECT fingerprint, columns_json, missing_since FROM catalog_assets WHERE key = ?1",
                    [&a.key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            match before {
                None => {
                    tx.execute(
                        "INSERT INTO catalog_assets (key, kind, name, source, location, detail, description, \
                         columns_json, row_estimate, fingerprint, first_seen, last_seen) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                        params![
                            a.key,
                            a.kind.token(),
                            a.name,
                            a.source,
                            a.location,
                            a.detail,
                            a.description,
                            columns_json(&a.columns),
                            a.row_estimate,
                            fp,
                            now_s
                        ],
                    )?;
                    report.added.push(a.key.clone());
                }
                Some((old_fp, old_cols, missing)) => {
                    if old_fp != fp && a.kind.has_columns() {
                        let old: Vec<Column> = serde_json::from_str(&old_cols).unwrap_or_default();
                        let changes = drift::diff(&old, &a.columns);
                        if !changes.is_empty() {
                            tx.execute(
                                "INSERT INTO catalog_drift (asset_key, detected_at, changes_json) \
                                 VALUES (?1, ?2, ?3)",
                                params![
                                    a.key,
                                    now_s,
                                    serde_json::to_string(&changes).unwrap_or_else(|_| "[]".into())
                                ],
                            )?;
                            report.drifted.push(a.key.clone());
                        }
                    }
                    if missing.is_some() {
                        report.returned.push(a.key.clone());
                    }
                    tx.execute(
                        "UPDATE catalog_assets SET kind = ?2, name = ?3, source = ?4, location = ?5, \
                         detail = ?6, description = ?7, columns_json = ?8, row_estimate = ?9, \
                         fingerprint = ?10, last_seen = ?11, missing_since = NULL WHERE key = ?1",
                        params![
                            a.key,
                            a.kind.token(),
                            a.name,
                            a.source,
                            a.location,
                            a.detail,
                            a.description,
                            columns_json(&a.columns),
                            a.row_estimate,
                            fp,
                            now_s
                        ],
                    )?;
                }
            }
        }
        for s in sources {
            if s.complete && !s.truncated {
                let mut st = tx.prepare(
                    "SELECT key FROM catalog_assets WHERE source = ?1 AND missing_since IS NULL",
                )?;
                let keys: Vec<String> = st
                    .query_map([&s.source], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                drop(st);
                for k in keys {
                    if !found.contains(&k) {
                        tx.execute(
                            "UPDATE catalog_assets SET missing_since = ?2 WHERE key = ?1",
                            params![k, now_s],
                        )?;
                        report.missing.push(k);
                    }
                }
            }
            if let Some(e) = &s.error {
                report.errors.push(format!("{}: {e}", s.source));
            }
            let count = assets.iter().filter(|a| a.source == s.source).count();
            tx.execute(
                "INSERT INTO catalog_scans (source, scanned_at, assets, truncated, error) \
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (source) DO UPDATE SET \
                 scanned_at = excluded.scanned_at, assets = excluded.assets, \
                 truncated = excluded.truncated, error = excluded.error",
                params![
                    s.source,
                    now_s,
                    u32::try_from(count).unwrap_or(u32::MAX),
                    s.truncated,
                    s.error
                ],
            )?;
        }
        tx.commit()?;
        Ok(report)
    }

    /// Sources in the inventory whose name starts with `prefix` (to cover
    /// warehouses removed since the last scan).
    pub fn sources_with_prefix(&self, prefix: &str) -> GovernanceResult<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT source FROM catalog_assets WHERE substr(source, 1, length(?1)) = ?1",
        )?;
        let rows = st.query_map([prefix], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn scans(&self) -> GovernanceResult<Vec<ScanRecord>> {
        let mut st = self.conn.prepare(
            "SELECT source, scanned_at, assets, truncated, error FROM catalog_scans ORDER BY source",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ScanRecord {
                source: r.get(0)?,
                scanned_at: r.get(1)?,
                assets: r.get(2)?,
                truncated: r.get(3)?,
                error: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Newest first.
    pub fn drift(&self, key: &str, limit: u32) -> GovernanceResult<Vec<DriftEvent>> {
        let mut st = self.conn.prepare(
            "SELECT id, asset_key, detected_at, changes_json, reviewed_at FROM catalog_drift \
             WHERE asset_key = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![key, limit], |r| {
            let changes: String = r.get(3)?;
            Ok(DriftEvent {
                id: r.get(0)?,
                asset_key: r.get(1)?,
                detected_at: r.get(2)?,
                changes: serde_json::from_str(&changes).unwrap_or_default(),
                reviewed_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Marks the asset's open drift as reviewed. Returns how many events.
    pub fn review_drift(&self, key: &str, now: DateTime<Utc>) -> GovernanceResult<usize> {
        Ok(self.conn.execute(
            "UPDATE catalog_drift SET reviewed_at = ?2 WHERE asset_key = ?1 AND reviewed_at IS NULL",
            params![key, stamp(now)],
        )?)
    }

    /// Removes a missing asset and its drift history from this computer's
    /// inventory. Refused while the asset is still found. Annotations are
    /// in the project files and are not touched.
    pub fn forget(&self, key: &str) -> GovernanceResult<()> {
        let missing: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT missing_since FROM catalog_assets WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        match missing {
            None => Err(GovernanceError::Invalid(format!(
                "{key} is not in this computer's catalogue"
            ))),
            Some(None) => Err(GovernanceError::Invalid(format!(
                "{key} was found by the last scan; only missing assets can be forgotten"
            ))),
            Some(Some(_)) => {
                let tx = rusqlite::Transaction::new_unchecked(
                    self.conn,
                    TransactionBehavior::Immediate,
                )?;
                tx.execute("DELETE FROM catalog_drift WHERE asset_key = ?1", [key])?;
                tx.execute("DELETE FROM catalog_assets WHERE key = ?1", [key])?;
                tx.commit()?;
                Ok(())
            }
        }
    }
}
