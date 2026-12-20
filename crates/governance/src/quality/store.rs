//! Results of data-quality runs, kept in the project database (migration
//! 4): counts and words, never sample rows or SQL text. Approvals of
//! custom SQL are kept there too, as a hash of the approved text, so they
//! stay on this computer and a changed query needs approving again.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::error::GovernanceResult;
use crate::quality::check::{RuleRun, Status};
use crate::quality::rules::{Check, Rule, Severity};

/// Older runs are removed past this many.
pub const KEEP_RUNS: i64 = 500;

/// A recorded result of one rule in one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResult {
    pub run_id: i64,
    pub rule_id: String,
    pub asset: String,
    pub kind: String,
    pub severity: Severity,
    pub status: Status,
    pub checked: Option<u64>,
    pub failed: Option<u64>,
    pub observed: String,
    pub message: String,
    pub at: String,
    pub duration_ms: u64,
    /// The rule's [`Rule::fingerprint`] when it ran.
    pub fingerprint: String,
}

fn to_i64(n: Option<u64>) -> Option<i64> {
    n.map(|v| i64::try_from(v).unwrap_or(i64::MAX))
}

/// Records a run and its results; returns the run's id (0 when no rule
/// was checked, and nothing is recorded). Runs past [`KEEP_RUNS`] are
/// removed, oldest first.
pub fn record_run(
    db: &Connection,
    started_at: &str,
    finished_at: &str,
    started_by: &str,
    results: &[RuleRun],
) -> GovernanceResult<i64> {
    if results.is_empty() {
        return Ok(0);
    }
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO quality_runs (started_at, finished_at, started_by, rules) VALUES (?1, ?2, ?3, ?4)",
        params![
            started_at,
            finished_at,
            started_by,
            i64::try_from(results.len()).unwrap_or(i64::MAX)
        ],
    )?;
    let run_id = tx.last_insert_rowid();
    {
        let mut insert = tx.prepare(
            "INSERT INTO quality_results (run_id, rule_id, asset, kind, severity, status, checked, failed, \
             observed, message, at, duration_ms, rule_fingerprint) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;
        for r in results {
            insert.execute(params![
                run_id,
                r.rule.id,
                r.rule.asset,
                r.rule.kind(),
                r.rule.severity.token(),
                r.outcome.status.token(),
                to_i64(r.outcome.checked),
                to_i64(r.outcome.failed),
                r.outcome.observed,
                r.outcome.message,
                r.at,
                i64::try_from(r.outcome.duration_ms).unwrap_or(i64::MAX),
                r.rule.fingerprint(),
            ])?;
        }
    }
    tx.execute(
        "DELETE FROM quality_results WHERE run_id IN \
         (SELECT id FROM quality_runs ORDER BY id DESC LIMIT -1 OFFSET ?1)",
        [KEEP_RUNS],
    )?;
    tx.execute(
        "DELETE FROM quality_runs WHERE id IN (SELECT id FROM quality_runs ORDER BY id DESC LIMIT -1 OFFSET ?1)",
        [KEEP_RUNS],
    )?;
    tx.commit()?;
    Ok(run_id)
}

const COLUMNS: &str = "run_id, rule_id, asset, kind, severity, status, checked, failed, observed, message, at, \
                       duration_ms, rule_fingerprint";

fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredResult> {
    let severity: String = row.get(4)?;
    let status: String = row.get(5)?;
    let n = |i: usize| -> rusqlite::Result<Option<u64>> {
        Ok(row
            .get::<_, Option<i64>>(i)?
            .map(|v| u64::try_from(v).unwrap_or(0)))
    };
    Ok(StoredResult {
        run_id: row.get(0)?,
        rule_id: row.get(1)?,
        asset: row.get(2)?,
        kind: row.get(3)?,
        severity: Severity::from_token(&severity).unwrap_or_default(),
        status: Status::from_token(&status).unwrap_or(Status::Error),
        checked: n(6)?,
        failed: n(7)?,
        observed: row.get(8)?,
        message: row.get(9)?,
        at: row.get(10)?,
        duration_ms: u64::try_from(row.get::<_, i64>(11)?).unwrap_or(0),
        fingerprint: row.get(12)?,
    })
}

/// The latest result of each rule that has one.
pub fn latest(db: &Connection) -> GovernanceResult<BTreeMap<String, StoredResult>> {
    let mut stmt = db.prepare(&format!(
        "SELECT {COLUMNS} FROM quality_results q WHERE run_id = \
         (SELECT MAX(run_id) FROM quality_results l WHERE l.rule_id = q.rule_id)"
    ))?;
    let rows = stmt.query_map([], read)?;
    let mut out = BTreeMap::new();
    for r in rows {
        let r = r?;
        out.insert(r.rule_id.clone(), r);
    }
    Ok(out)
}

/// A rule's results, newest first.
pub fn rule_history(
    db: &Connection,
    rule_id: &str,
    limit: u32,
) -> GovernanceResult<Vec<StoredResult>> {
    let mut stmt = db.prepare(&format!(
        "SELECT {COLUMNS} FROM quality_results WHERE rule_id = ?1 ORDER BY run_id DESC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![rule_id, limit], read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// How the rules checked in one run came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendPoint {
    pub run_id: i64,
    pub at: String,
    pub passed: u32,
    pub warnings: u32,
    pub failed: u32,
    pub errors: u32,
}

/// The last `limit` runs that checked `asset` (or any asset), oldest first.
pub fn trend(
    db: &Connection,
    asset: Option<&str>,
    limit: u32,
) -> GovernanceResult<Vec<TrendPoint>> {
    let mut stmt = db.prepare(
        "SELECT r.id, r.finished_at, \
           SUM(q.status = 'passed'), SUM(q.status = 'warning'), SUM(q.status = 'failed'), SUM(q.status = 'error') \
         FROM quality_results q JOIN quality_runs r ON r.id = q.run_id \
         WHERE ?1 IS NULL OR q.asset = ?1 \
         GROUP BY r.id ORDER BY r.id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![asset, limit], |row| {
        let n = |i: usize| -> rusqlite::Result<u32> {
            Ok(u32::try_from(row.get::<_, i64>(i)?).unwrap_or(0))
        };
        Ok(TrendPoint {
            run_id: row.get(0)?,
            at: row.get(1)?,
            passed: n(2)?,
            warnings: n(3)?,
            failed: n(4)?,
            errors: n(5)?,
        })
    })?;
    let mut out: Vec<TrendPoint> = rows.collect::<Result<_, _>>()?;
    out.reverse();
    Ok(out)
}

fn sql_hash(sql: &str) -> String {
    hex::encode(Sha256::digest(sql.trim().as_bytes()))
}

/// Approves the custom SQL `sql` of rule `rule_id` on this computer.
pub fn approve(
    db: &Connection,
    rule_id: &str,
    sql: &str,
    now: DateTime<Utc>,
) -> GovernanceResult<()> {
    db.execute(
        "INSERT INTO quality_approvals (rule_id, sql_sha256, approved_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (rule_id) DO UPDATE SET sql_sha256 = excluded.sql_sha256, approved_at = excluded.approved_at",
        params![rule_id, sql_hash(sql), now.to_rfc3339_opts(SecondsFormat::Secs, true)],
    )?;
    Ok(())
}

/// Whether exactly this SQL was approved for the rule on this computer.
pub fn is_approved(db: &Connection, rule_id: &str, sql: &str) -> GovernanceResult<bool> {
    let stored: Option<String> = db
        .query_row(
            "SELECT sql_sha256 FROM quality_approvals WHERE rule_id = ?1",
            [rule_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored.is_some_and(|h| h == sql_hash(sql)))
}

/// The ids of the custom SQL rules among `rules` whose SQL, as it is now,
/// was approved on this computer.
pub fn approved_rules(db: &Connection, rules: &[Rule]) -> GovernanceResult<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for rule in rules {
        if let Ok(Check::CustomSql { sql }) = &rule.check
            && is_approved(db, &rule.id, sql)?
        {
            out.insert(rule.id.clone());
        }
    }
    Ok(out)
}

/// Removes what this computer recorded about a removed rule: its results
/// and its approval.
pub fn forget(db: &Connection, rule_id: &str) -> GovernanceResult<()> {
    db.execute("DELETE FROM quality_results WHERE rule_id = ?1", [rule_id])?;
    db.execute(
        "DELETE FROM quality_approvals WHERE rule_id = ?1",
        [rule_id],
    )?;
    db.execute(
        "DELETE FROM quality_runs WHERE id NOT IN (SELECT DISTINCT run_id FROM quality_results)",
        [],
    )?;
    Ok(())
}

/// How one table's enabled rules last came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Scorecard {
    pub asset: String,
    pub rules: u32,
    pub passed: u32,
    pub warnings: u32,
    pub failed: u32,
    pub errors: u32,
    pub skipped: u32,
    /// Never run, or changed since their last run.
    pub not_run: u32,
    /// The share of checked rules that passed (errors and skipped rules
    /// left out), or none when no rule was checked.
    pub score: Option<f64>,
    pub last_run_at: Option<String>,
}

/// Whether `result` is about the rule as it is now: a rule whose check,
/// table, severity or threshold changed since (here or in the file, say by
/// a pull) has not been run since.
pub fn is_current(rule: &Rule, result: &StoredResult) -> bool {
    result.fingerprint == rule.fingerprint()
}

/// One scorecard per table with enabled rules, by key.
pub fn scorecards(rules: &[Rule], latest: &BTreeMap<String, StoredResult>) -> Vec<Scorecard> {
    let mut cards: BTreeMap<&str, Scorecard> = BTreeMap::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let c = cards
            .entry(rule.asset.as_str())
            .or_insert_with(|| Scorecard {
                asset: rule.asset.clone(),
                rules: 0,
                passed: 0,
                warnings: 0,
                failed: 0,
                errors: 0,
                skipped: 0,
                not_run: 0,
                score: None,
                last_run_at: None,
            });
        c.rules += 1;
        match latest.get(&rule.id).filter(|r| is_current(rule, r)) {
            None => c.not_run += 1,
            Some(r) => {
                match r.status {
                    Status::Passed => c.passed += 1,
                    Status::Warning => c.warnings += 1,
                    Status::Failed => c.failed += 1,
                    Status::Error => c.errors += 1,
                    Status::Skipped => c.skipped += 1,
                }
                if c.last_run_at.as_deref().is_none_or(|t| t < r.at.as_str()) {
                    c.last_run_at = Some(r.at.clone());
                }
            }
        }
    }
    cards
        .into_values()
        .map(|mut c| {
            let checked = c.passed + c.warnings + c.failed;
            c.score = (checked > 0).then(|| f64::from(c.passed) * 100.0 / f64::from(checked));
            c
        })
        .collect()
}
