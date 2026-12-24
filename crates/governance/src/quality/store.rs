//! Results of data-quality runs, kept in the project database (migration
//! 4): counts and words, never sample rows or SQL text. Approvals of
//! custom SQL are kept there too, as a hash of the approved text, so they
//! stay on this computer and a changed query needs approving again.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::error::{GovernanceError, GovernanceResult};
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
    let mark = run_mark(&tx, run_id)?;
    tx.execute(
        "UPDATE quality_runs SET mark = ?1 WHERE id = ?2",
        params![mark, run_id],
    )?;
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

static APPROVAL_KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

/// Set this computer's approval key (`hds_core::paths::load_or_create_key`)
/// once, at start-up, before any approval is read or written. Without it a
/// random key for this process is used, so approvals last until it exits.
pub fn set_approval_key(key: [u8; 32]) {
    let _ = APPROVAL_KEY.set(key);
}

fn approval_key() -> &'static [u8; 32] {
    APPROVAL_KEY.get_or_init(|| {
        let mut k = [0u8; 32];
        if getrandom::fill(&mut k).is_err() {
            // Never a key shared by every computer: fall back to this
            // process's identity and start time.
            let seed = format!("{}:{:?}", std::process::id(), std::time::SystemTime::now());
            k.copy_from_slice(&Sha256::digest(seed.as_bytes()));
        }
        k
    })
}

/// An HMAC, under this computer's key, of the project's database path and
/// `parts`, each with its length. A `metadata.sqlite` that arrives with a
/// project (a copy, an old commit, a pull) carries marks made under another
/// key or for another place, which never match here.
fn mac(db: &Connection, parts: &[&str]) -> String {
    use hmac::{KeyInit, Mac};
    let place = db
        .path()
        .map(|p| {
            std::fs::canonicalize(p)
                .map(|c| c.display().to_string())
                .unwrap_or_else(|_| p.to_string())
        })
        .unwrap_or_default();
    // HMAC pads a short key with zeros to the block size: the same MAC as
    // the 32-byte key, without a fallible constructor.
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(approval_key());
    let mut m = <hmac::Hmac<Sha256> as KeyInit>::new(&block.into());
    for part in std::iter::once(place.as_str()).chain(parts.iter().copied()) {
        m.update(&(part.len() as u64).to_le_bytes());
        m.update(part.as_bytes());
    }
    hex::encode(m.finalize().into_bytes())
}

/// The stored mark of an approval: an HMAC ([`mac`]) of the rule's id and
/// of the check as it was reviewed: its kind, its table and its code (F24).
/// The same text approved as SQL is not approved as Python, and an
/// approval does not follow the rule to another table. Marks written by
/// earlier versions (`v2:`, of the id and the text only) no longer count:
/// such a rule asks for approval once more.
fn approval_mark(db: &Connection, rule: &Rule, code: &str) -> String {
    let kind = rule.kind();
    let parts = [
        "quality approval",
        rule.id.as_str(),
        kind.as_str(),
        rule.asset.as_str(),
        code.trim(),
    ];
    format!("v3:{}", mac(db, &parts))
}

/// Approves the custom SQL or Python of `rule`, as the rule is now, on
/// this computer.
pub fn approve(db: &Connection, rule: &Rule, now: DateTime<Utc>) -> GovernanceResult<()> {
    let Some(code) = rule.check.as_ref().ok().and_then(Check::custom_code) else {
        return Err(GovernanceError::Invalid(
            "only custom SQL and Python rules need approving".into(),
        ));
    };
    db.execute(
        "INSERT INTO quality_approvals (rule_id, sql_sha256, approved_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (rule_id) DO UPDATE SET sql_sha256 = excluded.sql_sha256, approved_at = excluded.approved_at",
        params![rule.id, approval_mark(db, rule, code), now.to_rfc3339_opts(SecondsFormat::Secs, true)],
    )?;
    Ok(())
}

/// What a person reviewed before choosing Approve: the check's kind, its
/// table and its code, as they were shown.
#[derive(Debug, Clone, Copy)]
pub struct Reviewed<'a> {
    pub kind: &'a str,
    pub asset: &'a str,
    pub code: &'a str,
}

/// Approves `rule` (as read from the project now) only if it is what was
/// reviewed (F38): a change that arrived after the rule was shown (a pull,
/// a synced folder) is not approved unseen.
pub fn approve_reviewed(
    db: &Connection,
    rule: &Rule,
    reviewed: Reviewed<'_>,
    now: DateTime<Utc>,
) -> GovernanceResult<()> {
    let Some(code) = rule.check.as_ref().ok().and_then(Check::custom_code) else {
        return Err(GovernanceError::Invalid(
            "only custom SQL and Python rules need approving".into(),
        ));
    };
    if rule.kind() != reviewed.kind || rule.asset != reviewed.asset || code != reviewed.code {
        return Err(GovernanceError::Invalid(
            "the rule changed in the project since it was shown: read it again and review it \
             before approving it"
                .into(),
        ));
    }
    approve(db, rule, now)
}

/// Whether the custom SQL or Python of `rule`, as the rule is now, was
/// approved on this computer.
pub fn is_approved(db: &Connection, rule: &Rule) -> GovernanceResult<bool> {
    let Some(code) = rule.check.as_ref().ok().and_then(Check::custom_code) else {
        return Ok(false);
    };
    let stored: Option<String> = db
        .query_row(
            "SELECT sql_sha256 FROM quality_approvals WHERE rule_id = ?1",
            [&rule.id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored.is_some_and(|h| h == approval_mark(db, rule, code)))
}

/// The ids of the custom SQL and Python rules among `rules` that, as they
/// are now, were approved on this computer.
pub fn approved_rules(db: &Connection, rules: &[Rule]) -> GovernanceResult<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for rule in rules {
        if is_approved(db, rule)? {
            out.insert(rule.id.clone());
        }
    }
    Ok(out)
}

/// The tables whose rules failed or warned in run `run_id`, with how
/// (each pair once, in order).
pub(crate) fn broken_in_run(
    db: &Connection,
    run_id: i64,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = db.prepare_cached(
        "SELECT DISTINCT asset, status FROM quality_results \
         WHERE run_id = ?1 AND status IN ('failed', 'warning') ORDER BY asset, status",
    )?;
    let rows = stmt.query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The mark of a quality run recorded here (F64): an HMAC ([`mac`]) of
/// the run as recorded (its id, times, origin and rule count) and of the
/// tables that broke in it. Data-quality triggers act only on runs whose
/// mark matches, so runs written into the project database elsewhere (a
/// `metadata.sqlite` from a pull or a shared folder), or changed since,
/// start nothing.
pub(crate) fn run_mark(db: &Connection, run_id: i64) -> rusqlite::Result<String> {
    let (started, finished, by, rules): (String, String, String, i64) = db.query_row(
        "SELECT started_at, finished_at, started_by, rules FROM quality_runs WHERE id = ?1",
        [run_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let broken = broken_in_run(db, run_id)?;
    let (id, rules) = (run_id.to_string(), rules.to_string());
    let mut parts: Vec<&str> = vec!["quality run", &id, &started, &finished, &by, &rules];
    for (asset, status) in &broken {
        parts.push(asset);
        parts.push(status);
    }
    Ok(format!("v1:{}", mac(db, &parts)))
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
