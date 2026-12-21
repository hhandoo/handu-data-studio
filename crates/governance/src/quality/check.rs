//! Running data-quality checks against a warehouse or an open connection.

use std::collections::BTreeSet;
use std::time::Instant;

use chrono::{DateTime, Local, TimeZone, Utc};
use hds_connectors::{ColumnMeta, Connector, ConnectorResult, Driver, ObjectPath, RowSink};
use hds_file_engine::sql_refs::{SqlDialect, check_read_query};
use hds_warehouse::Warehouse;
use regex::{Regex, RegexBuilder};
use rusqlite::Connection;

use crate::catalog::Annotation;
use crate::error::GovernanceResult;
use crate::quality::rules::{Check, Rule, Severity, ValueType};
use crate::quality::sql::{Location, Moment, Plan, SAMPLE_ROWS, is_type, parse_moment, plan};
use crate::quality::store;

/// A database a check can read: one warehouse, or one database of an open
/// connection.
pub trait QualitySource {
    fn dialect(&self) -> SqlDialect;
    /// Runs one query that reads; every row goes to `row`. Returns the
    /// column names.
    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String>;
    /// The table's columns and their types as the database names them.
    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String>;
}

/// Finds the source of a table, as the caller has them open.
pub trait Sources {
    fn source(&mut self, loc: &Location) -> Result<&mut dyn QualitySource, String>;

    /// Runs an approved Python rule's `code` against a warehouse table in a
    /// Python kernel (ADR-0048). Callers without Python say why.
    fn python(&mut self, loc: &Location, code: &str) -> Result<PythonFound, String> {
        let _ = (loc, code);
        Err("Python rules cannot run here".into())
    }
}

/// What a Python rule's `check(df)` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonFound {
    /// Rows in the table.
    pub checked: u64,
    /// Rows that break the rule.
    pub failed: u64,
    /// Some of them, when the check returned rows.
    pub sample: Option<Sample>,
}

/// A local warehouse.
pub struct WarehouseSource<'a> {
    pub warehouse: &'a Warehouse,
}

impl QualitySource for WarehouseSource<'_> {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Duckdb
    }

    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String> {
        self.warehouse
            .read_rows(sql, row)
            .map(|(names, _)| names)
            .map_err(|e| e.to_string())
    }

    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String> {
        let Location::Warehouse { schema, table, .. } = loc else {
            return Err("not a warehouse table".into());
        };
        if self
            .warehouse
            .kind_of(schema, table)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err(format!("{schema}.{table} is not in the warehouse"));
        }
        Ok(self
            .warehouse
            .columns(schema, table)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|c| (c.name, c.data_type))
            .collect())
    }
}

/// One database of a connection the person opened.
pub struct ConnectionSource<'a> {
    pub conn: &'a mut dyn Connector,
    pub database: String,
}

pub fn dialect_of(driver: Driver) -> SqlDialect {
    match driver {
        Driver::Postgres => SqlDialect::Postgres,
        Driver::MySql | Driver::MariaDb => SqlDialect::Mysql,
        Driver::Sqlite => SqlDialect::Sqlite,
        Driver::DuckDb => SqlDialect::Duckdb,
    }
}

struct Sink<'a> {
    names: Vec<String>,
    row: &'a mut dyn FnMut(&[Option<String>]),
}

impl RowSink for Sink<'_> {
    fn columns(&mut self, columns: &[ColumnMeta]) -> ConnectorResult<()> {
        self.names = columns.iter().map(|c| c.name.clone()).collect();
        Ok(())
    }

    fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()> {
        (self.row)(row);
        Ok(())
    }
}

impl QualitySource for ConnectionSource<'_> {
    fn dialect(&self) -> SqlDialect {
        dialect_of(self.conn.driver())
    }

    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String> {
        let mut sink = Sink {
            names: Vec::new(),
            row,
        };
        let db = Some(self.database.as_str()).filter(|d| !d.is_empty());
        self.conn
            .stream_query(db, sql, &mut sink)
            .map_err(|e| e.to_string())?;
        Ok(sink.names)
    }

    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String> {
        let Location::Connection {
            database,
            schema,
            table,
            ..
        } = loc
        else {
            return Err("not a connection table".into());
        };
        let path = ObjectPath {
            database: database.clone(),
            schema: Some(schema.clone()).filter(|s| !s.is_empty()),
            name: table.clone(),
        };
        let details = self.conn.describe(&path).map_err(|e| e.to_string())?;
        if details.columns.is_empty() {
            return Err(format!("{table} was not found, or has no columns"));
        }
        Ok(details
            .columns
            .into_iter()
            .map(|c| (c.name, c.data_type))
            .collect())
    }
}

/// How a rule came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Passed,
    Warning,
    Failed,
    /// It could not be checked (a missing table, a query error).
    Error,
    /// It was not run (custom SQL or Python not approved here, or a check
    /// this version cannot read).
    Skipped,
}

impl Status {
    pub fn token(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Warning => "warning",
            Self::Failed => "failed",
            Self::Error => "error",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_token(t: &str) -> Option<Self> {
        match t {
            "passed" => Some(Self::Passed),
            "warning" => Some(Self::Warning),
            "failed" => Some(Self::Failed),
            "error" => Some(Self::Error),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }

    fn broken(severity: Severity) -> Self {
        match severity {
            Severity::Warning => Self::Warning,
            Severity::Failure => Self::Failed,
        }
    }
}

/// Examples of what broke a rule: at most [`SAMPLE_ROWS`] rows. Kept in
/// memory only, never in the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sample {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// The last column is the number of copies the check counted, not
    /// data from the table.
    pub counted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: Status,
    /// Rows or values looked at (or expected columns), when known.
    pub checked: Option<u64>,
    /// Rows or values that broke the rule (or differences), when counted.
    pub failed: Option<u64>,
    /// What was found, in words.
    pub observed: String,
    /// Why it could not be checked or was not run.
    pub message: String,
    pub sample: Option<Sample>,
    pub duration_ms: u64,
}

impl Outcome {
    fn not_run(status: Status, message: impl Into<String>) -> Self {
        Self {
            status,
            checked: None,
            failed: None,
            observed: String::new(),
            message: message.into(),
            sample: None,
            duration_ms: 0,
        }
    }
}

/// What a check found, before the rule's severity and threshold.
struct Found {
    checked: Option<u64>,
    failed: Option<u64>,
    /// For table checks: the rule does not hold.
    broken: bool,
    observed: String,
    sample: Option<Sample>,
}

/// A pattern, matched against the whole value.
pub fn compile_pattern(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .map_err(|e| format!("the pattern is not a valid regular expression: {e}"))
}

fn parse_count(cell: Option<&Option<String>>) -> Result<Option<u64>, String> {
    let Some(Some(text)) = cell else {
        return Ok(None);
    };
    let t = text.trim();
    if let Ok(n) = t.parse::<u64>() {
        return Ok(Some(n));
    }
    match t.parse::<f64>() {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Ok(f) if f.is_finite() && f >= 0.0 && f.fract() == 0.0 => Ok(Some(f as u64)),
        _ => Err(format!(
            "the database returned {t:?} where a count was expected"
        )),
    }
}

/// The first row of a query.
fn first_row(src: &mut dyn QualitySource, sql: &str) -> Result<Vec<Option<String>>, String> {
    let mut first = None;
    src.read(sql, &mut |row| {
        if first.is_none() {
            first = Some(row.to_vec());
        }
    })?;
    first.ok_or_else(|| "the check's query returned no row".to_string())
}

/// A sample value is for looking at: it is cut at this many characters.
const SAMPLE_VALUE_CHARS: usize = 1000;

fn sample(src: &mut dyn QualitySource, sql: &str) -> Result<Sample, String> {
    let mut rows = Vec::new();
    let columns = src.read(sql, &mut |row| {
        if rows.len() < SAMPLE_ROWS {
            rows.push(
                row.iter()
                    .map(|v| v.as_ref().map(|t| shorten(t.clone(), SAMPLE_VALUE_CHARS)))
                    .collect(),
            );
        }
    })?;
    Ok(Sample {
        columns,
        rows,
        counted: false,
    })
}

/// What a masked value shows.
pub const MASKED: &str = "••••••";

/// Hides the values of `sample` that the catalogue says are sensitive:
/// every column when the table itself is flagged, else the flagged columns
/// (by name, ignoring case). The count a check adds ([`Sample::counted`])
/// is not table data and stays. A custom query can rename columns, so when
/// the table holds anything sensitive every value of its sample is hidden.
/// NULLs stay NULL. Returns the hidden columns.
pub fn mask_sample(
    sample: &mut Sample,
    annotation: Option<&Annotation>,
    custom: bool,
) -> Vec<String> {
    let Some(ann) = annotation.filter(|a| a.is_sensitive()) else {
        return Vec::new();
    };
    let flagged: BTreeSet<String> = ann
        .columns
        .iter()
        .filter(|(_, c)| !c.sensitivity.is_empty())
        .map(|(name, _)| name.to_lowercase())
        .collect();
    let whole = !ann.sensitivity.is_empty();
    let count_at = sample
        .counted
        .then(|| sample.columns.len().checked_sub(1))
        .flatten();
    let hide: Vec<bool> = sample
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if custom {
                true
            } else if count_at == Some(i) {
                false
            } else {
                whole || flagged.contains(&c.to_lowercase())
            }
        })
        .collect();
    for row in &mut sample.rows {
        for (cell, hide) in row.iter_mut().zip(&hide) {
            if *hide && cell.is_some() {
                *cell = Some(MASKED.to_string());
            }
        }
    }
    sample
        .columns
        .iter()
        .zip(&hide)
        .filter(|(_, h)| **h)
        .map(|(c, _)| c.clone())
        .collect()
}

fn type_words(t: ValueType) -> &'static str {
    match t {
        ValueType::Integer => "whole numbers",
        ValueType::Number => "numbers",
        ValueType::Boolean => "true or false",
        ValueType::Date => "dates (YYYY-MM-DD)",
        ValueType::Timestamp => "dates and times",
    }
}

fn of(failed: u64, checked: Option<u64>) -> String {
    match checked {
        Some(c) => format!("{failed} of {c}"),
        None => failed.to_string(),
    }
}

fn describe(check: &Check, checked: Option<u64>, failed: u64) -> String {
    let n = of(failed, checked);
    match check {
        Check::NotNull { column } => format!("{n} rows have no {column}"),
        Check::Unique { columns } => {
            format!(
                "{n} rows share their {} with another row",
                columns.join(", ")
            )
        }
        Check::Duplicates { columns } if columns.is_empty() => {
            format!(
                "{failed} extra copies of rows among {} rows",
                checked.unwrap_or(0)
            )
        }
        Check::Duplicates { columns } => format!(
            "{failed} extra copies by {} among {} rows",
            columns.join(", "),
            checked.unwrap_or(0)
        ),
        Check::Type { expected, .. } => format!("{n} values are not {}", type_words(*expected)),
        Check::Range { .. } => format!("{n} values are outside the range"),
        Check::AllowedValues { .. } => format!("{n} values are not in the list"),
        Check::Pattern { .. } => format!("{n} values do not match the pattern"),
        Check::References { asset, .. } => {
            let table = Location::of(asset)
                .map(|l| l.table().to_string())
                .unwrap_or_default();
            format!("{n} rows have no match in {table}")
        }
        Check::CustomSql { .. } => {
            format!(
                "the query returned {failed} {}",
                if failed == 1 { "row" } else { "rows" }
            )
        }
        Check::CustomPython { .. } => format!("check(df) found {n} rows that break the rule"),
        _ => String::new(),
    }
}

fn hours(h: f64) -> String {
    if h >= 48.0 {
        format!("{:.1} days", h / 24.0)
    } else {
        format!("{h:.1} hours")
    }
}

fn find(
    check: &Check,
    loc: &Location,
    sources: &mut dyn Sources,
    now: DateTime<Utc>,
) -> Result<Found, String> {
    if let Check::CustomPython { code } = check {
        if !matches!(loc, Location::Warehouse { .. }) {
            return Err("Python rules check warehouse tables only".into());
        }
        let f = sources.python(loc, code)?;
        let sample = f.sample.map(|s| Sample {
            rows: s
                .rows
                .into_iter()
                .take(SAMPLE_ROWS)
                .map(|r| {
                    r.into_iter()
                        .map(|v| v.map(|t| shorten(t, SAMPLE_VALUE_CHARS)))
                        .collect()
                })
                .collect(),
            ..s
        });
        return Ok(Found {
            checked: Some(f.checked),
            failed: Some(f.failed),
            broken: f.failed > 0,
            observed: describe(check, Some(f.checked), f.failed),
            sample: sample.filter(|_| f.failed > 0),
        });
    }
    let src = sources.source(loc)?;
    let d = src.dialect();
    if let Check::CustomSql { sql } = check {
        // Checked again with the database's own dialect before it runs.
        check_read_query(sql, d)?;
    }
    match plan(check, loc, d)? {
        Plan::Counts { sql, sample: s } => {
            let row = first_row(src, &sql)?;
            let checked = parse_count(row.first())?;
            let failed = parse_count(row.get(1))?.unwrap_or(0);
            let sample = match s {
                Some(s) if failed > 0 => Some(Sample {
                    // These group rows and add `COUNT(*) AS copies` last.
                    counted: matches!(
                        check,
                        Check::Unique { .. }
                            | Check::Duplicates { .. }
                            | Check::AllowedValues { .. }
                    ),
                    ..sample(src, &s)?
                }),
                _ => None,
            };
            Ok(Found {
                checked,
                failed: Some(failed),
                broken: failed > 0,
                observed: describe(check, checked, failed),
                sample,
            })
        }
        Plan::Values { sql } => {
            let test: Box<dyn Fn(&str) -> bool> = match check {
                Check::Type { expected, .. } => {
                    let t = *expected;
                    Box::new(move |v| is_type(v, t))
                }
                Check::Pattern { pattern, .. } => {
                    let re = compile_pattern(pattern)?;
                    Box::new(move |v| re.is_match(v))
                }
                _ => return Err("not a value check".into()),
            };
            let (mut checked, mut failed) = (0u64, 0u64);
            let mut rows = Vec::new();
            let columns = src.read(&sql, &mut |row| {
                let Some(Some(v)) = row.first() else {
                    return;
                };
                checked += 1;
                if !test(v) {
                    failed += 1;
                    if rows.len() < SAMPLE_ROWS {
                        rows.push(vec![Some(shorten(v.clone(), SAMPLE_VALUE_CHARS))]);
                    }
                }
            })?;
            Ok(Found {
                checked: Some(checked),
                failed: Some(failed),
                broken: failed > 0,
                observed: describe(check, Some(checked), failed),
                sample: (failed > 0).then_some(Sample {
                    columns,
                    rows,
                    counted: false,
                }),
            })
        }
        Plan::Newest { sql } => {
            let Check::Freshness {
                column,
                max_age_hours,
            } = check
            else {
                return Err("not a freshness check".into());
            };
            let row = first_row(src, &sql)?;
            let rows = parse_count(row.first())?.unwrap_or(0);
            let Some(Some(newest)) = row.get(1) else {
                return Ok(Found {
                    checked: Some(rows),
                    failed: None,
                    broken: true,
                    observed: if rows == 0 {
                        "the table has no rows".into()
                    } else {
                        format!("{column} has no values")
                    },
                    sample: None,
                });
            };
            let at = match parse_moment(newest) {
                Some(Moment::Exact(t)) => t,
                // A time without an offset is read in this computer's
                // time zone.
                Some(Moment::Local(n)) => Local
                    .from_local_datetime(&n)
                    .earliest()
                    .map_or_else(|| n.and_utc(), |t| t.with_timezone(&Utc)),
                None => {
                    return Err(format!(
                        "the newest {column} ({newest}) is not a date or time"
                    ));
                }
            };
            #[allow(clippy::cast_precision_loss)]
            let age = (now - at).num_seconds() as f64 / 3600.0;
            let observed = if age < 0.0 {
                format!("newest {column} {newest} is in the future")
            } else {
                format!(
                    "newest {column} {newest}, {} old (limit {})",
                    hours(age),
                    hours(*max_age_hours)
                )
            };
            Ok(Found {
                checked: Some(rows),
                failed: None,
                broken: age > *max_age_hours,
                observed,
                sample: None,
            })
        }
        Plan::Columns => {
            let Check::Schema {
                columns,
                allow_extra,
            } = check
            else {
                return Err("not a schema check".into());
            };
            let live = src.columns(loc)?;
            let norm = |t: &str| {
                t.split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_uppercase()
            };
            let mut diffs = Vec::new();
            for want in columns {
                let found = live.iter().find(|(n, _)| *n == want.name).or_else(|| {
                    live.iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&want.name))
                });
                match found {
                    None => diffs.push(format!("{} is missing", want.name)),
                    Some((_, t))
                        if !want.data_type.is_empty() && norm(t) != norm(&want.data_type) =>
                    {
                        diffs.push(format!("{} is {t}, not {}", want.name, want.data_type));
                    }
                    Some(_) => {}
                }
            }
            if !allow_extra {
                for (n, _) in &live {
                    if !columns.iter().any(|c| c.name.eq_ignore_ascii_case(n)) {
                        diffs.push(format!("{n} is not expected"));
                    }
                }
            }
            Ok(Found {
                checked: Some(columns.len() as u64),
                failed: Some(diffs.len() as u64),
                broken: !diffs.is_empty(),
                observed: if diffs.is_empty() {
                    "the columns are as expected".into()
                } else {
                    diffs.join("; ")
                },
                sample: None,
            })
        }
        Plan::RowCount { sql } => {
            let Check::RowCount { min, max } = check else {
                return Err("not a row count check".into());
            };
            let n = parse_count(first_row(src, &sql)?.first())?.unwrap_or(0);
            let low = min.is_some_and(|m| n < m);
            let high = max.is_some_and(|m| n > m);
            let mut want = Vec::new();
            if let Some(m) = min {
                want.push(format!("at least {m}"));
            }
            if let Some(m) = max {
                want.push(format!("at most {m}"));
            }
            Ok(Found {
                checked: Some(n),
                failed: None,
                broken: low || high,
                observed: format!("{n} rows (expected {})", want.join(" and ")),
                sample: None,
            })
        }
        Plan::Reconcile { sql, other } => {
            let Check::Reconcile {
                tolerance_percent, ..
            } = check
            else {
                return Err("not a reconciliation".into());
            };
            let here = parse_count(first_row(src, &sql)?.first())?.unwrap_or(0);
            let there_src = sources
                .source(&other)
                .map_err(|e| format!("{}: {e}", other.table()))?;
            let other_sql = format!(
                "SELECT COUNT(*) FROM {}",
                other.table_sql(there_src.dialect())
            );
            let there = parse_count(first_row(there_src, &other_sql)?.first())?.unwrap_or(0);
            #[allow(clippy::cast_precision_loss)]
            let diff = if there == 0 {
                if here == 0 { 0.0 } else { 100.0 }
            } else {
                here.abs_diff(there) as f64 * 100.0 / there as f64
            };
            Ok(Found {
                checked: Some(here),
                failed: Some(here.abs_diff(there)),
                broken: diff > *tolerance_percent,
                observed: format!(
                    "{here} rows here, {there} in {} (a difference of {diff:.2}%, tolerance {tolerance_percent}%)",
                    other.table()
                ),
                sample: None,
            })
        }
    }
}

fn shorten(mut s: String, max: usize) -> String {
    if s.chars().count() > max {
        s = s.chars().take(max).collect();
        s.push('…');
    }
    s
}

/// Checks one rule. Errors (a missing table, a closed connection, a query
/// the database refuses) come back as [`Status::Error`] with the reason.
pub fn evaluate(rule: &Rule, sources: &mut dyn Sources, now: DateTime<Utc>) -> Outcome {
    let started = Instant::now();
    let check = match &rule.check {
        Ok(c) => c,
        Err(reason) => return Outcome::not_run(Status::Skipped, reason.clone()),
    };
    let found = Location::of(&rule.asset).and_then(|loc| find(check, &loc, sources, now));
    #[allow(clippy::cast_possible_truncation)]
    let duration_ms = started.elapsed().as_millis() as u64;
    match found {
        Err(e) => Outcome {
            duration_ms,
            ..Outcome::not_run(Status::Error, shorten(e, 1000))
        },
        Ok(f) => {
            let holds = if check.counts_rows() {
                rule.threshold.allows(f.failed.unwrap_or(0), f.checked)
            } else {
                !f.broken
            };
            Outcome {
                status: if holds {
                    Status::Passed
                } else {
                    Status::broken(rule.severity)
                },
                checked: f.checked,
                failed: f.failed,
                observed: f.observed,
                message: String::new(),
                sample: f.sample,
                duration_ms,
            }
        }
    }
}

/// One rule's result in a run.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleRun {
    pub rule: Rule,
    pub outcome: Outcome,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub run_id: i64,
    pub started_at: String,
    pub finished_at: String,
    pub results: Vec<RuleRun>,
    /// Stopped before every rule was checked; the rest were not run.
    pub cancelled: bool,
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// What [`check_rules`] found, before it is recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub started_at: String,
    pub finished_at: String,
    pub results: Vec<RuleRun>,
    /// Stopped before every rule was checked.
    pub cancelled: bool,
}

/// Checks the enabled rules in order, without recording anything. Custom
/// SQL runs only when `approved(rule_id, sql)` says it was approved on
/// this computer ([`store::approve`]). `cancelled` is asked between rules;
/// once it says yes, the rest are not run.
pub fn check_rules(
    rules: &[Rule],
    sources: &mut dyn Sources,
    approved: &dyn Fn(&str, &str) -> bool,
    cancelled: &dyn Fn() -> bool,
) -> Checked {
    let started_at = stamp(Utc::now());
    let mut results = Vec::new();
    let mut stopped = false;
    for rule in rules.iter().filter(|r| r.enabled) {
        if cancelled() {
            stopped = true;
            break;
        }
        let outcome = match &rule.check {
            Ok(Check::CustomSql { sql }) if !approved(&rule.id, sql) => Outcome::not_run(
                Status::Skipped,
                "this rule's SQL has not been approved on this computer; review and approve it to run it",
            ),
            Ok(Check::CustomPython { code }) if !approved(&rule.id, code) => Outcome::not_run(
                Status::Skipped,
                "this rule's Python has not been approved on this computer; review and approve it to run it",
            ),
            _ => evaluate(rule, sources, Utc::now()),
        };
        results.push(RuleRun {
            rule: rule.clone(),
            outcome,
            at: stamp(Utc::now()),
        });
    }
    Checked {
        started_at,
        finished_at: stamp(Utc::now()),
        results,
        cancelled: stopped,
    }
}

/// Records what [`check_rules`] found in the project database `db`.
pub fn record(db: &Connection, checked: Checked, started_by: &str) -> GovernanceResult<RunReport> {
    let run_id = store::record_run(
        db,
        &checked.started_at,
        &checked.finished_at,
        started_by,
        &checked.results,
    )?;
    Ok(RunReport {
        run_id,
        started_at: checked.started_at,
        finished_at: checked.finished_at,
        results: checked.results,
        cancelled: checked.cancelled,
    })
}

/// [`check_rules`] then [`record`], with approvals read from `db`.
pub fn run_rules(
    rules: &[Rule],
    sources: &mut dyn Sources,
    db: &Connection,
    started_by: &str,
    cancelled: &dyn Fn() -> bool,
) -> GovernanceResult<RunReport> {
    let approved = store::approved_rules(db, rules)?;
    let checked = check_rules(rules, sources, &|id, _| approved.contains(id), cancelled);
    record(db, checked, started_by)
}
