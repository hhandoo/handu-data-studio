//! Data-quality rules, kept in the project as `catalog/quality.json`.
//!
//! The file sits next to the catalogue's notes and is written the same way:
//! pretty JSON with sorted keys, re-read under the catalogue lock before
//! each change, written atomically. Each rule is about one warehouse or
//! connection table (its catalogue key). Its check is stored as an object
//! with a `kind`; a kind or a field this version does not know is kept as
//! it was, and such a rule is shown as needing a newer version rather than
//! run or dropped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{DateTime, SecondsFormat, Utc};
use hds_file_engine::sql_refs::{SqlDialect, check_read_query};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::catalog::annotations::{
    CatalogFiles, check_header, clean_text, read_file, term_id, write_atomic,
};
use crate::error::{GovernanceError, GovernanceResult};
use crate::quality::sql::{Location, parse_moment};

const QUALITY_FILE: &str = "quality.json";
const QUALITY_FORMAT: &str = "handuforge-quality";
const FILE_VERSION: u32 = 1;

const MAX_NAME: usize = 200;
const MAX_DESCRIPTION: usize = 4000;
const MAX_COLUMN: usize = 256;
const MAX_KEY_COLUMNS: usize = 16;
const MAX_VALUES: usize = 500;
const MAX_VALUE: usize = 1000;
const MAX_PATTERN: usize = 1000;
const MAX_SCHEMA_COLUMNS: usize = 1000;
const MAX_CUSTOM_SQL: usize = 100_000;
/// Ten years.
const MAX_AGE_HOURS: f64 = 87_600.0;

/// How much a rule matters when it does not hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    #[default]
    Failure,
}

impl Severity {
    pub fn token(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Failure => "failure",
        }
    }

    pub fn from_token(t: &str) -> Option<Self> {
        match t {
            "warning" => Some(Self::Warning),
            "failure" => Some(Self::Failure),
            _ => None,
        }
    }
}

/// The type a column's values should have, for [`Check::Type`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    Integer,
    Number,
    Boolean,
    Date,
    Timestamp,
}

impl ValueType {
    pub fn token(self) -> &'static str {
        match self {
            Self::Integer => "integer",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Date => "date",
            Self::Timestamp => "timestamp",
        }
    }

    pub fn from_token(t: &str) -> Option<Self> {
        match t {
            "integer" => Some(Self::Integer),
            "number" => Some(Self::Number),
            "boolean" => Some(Self::Boolean),
            "date" => Some(Self::Date),
            "timestamp" => Some(Self::Timestamp),
            _ => None,
        }
    }
}

/// A column a [`Check::Schema`] expects. An empty type accepts any type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedColumn {
    pub name: String,
    #[serde(default)]
    pub data_type: String,
}

/// What a rule checks. Row checks count the rows (or values) that break
/// the rule against those checked; table checks look at the table as a
/// whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    /// Rows where the column is NULL.
    NotNull { column: String },
    /// Rows whose key (NULLs left out) is shared with another row.
    Unique { columns: Vec<String> },
    /// Extra copies of rows: of whole rows when `columns` is empty, else
    /// of rows with the same values in `columns` (NULLs equal).
    Duplicates {
        #[serde(default)]
        columns: Vec<String>,
    },
    /// Values (not NULL) that are not of the expected type, read as text.
    Type { column: String, expected: ValueType },
    /// Values below `min` or above `max` (numbers, dates or timestamps).
    Range {
        column: String,
        min: Option<String>,
        max: Option<String>,
    },
    /// Values (not NULL) outside a list.
    AllowedValues { column: String, values: Vec<String> },
    /// Values (not NULL) that do not match a regular expression as a whole.
    Pattern { column: String, pattern: String },
    /// Rows whose key (not NULL) has no matching row in another table of
    /// the same warehouse or database.
    References {
        columns: Vec<String>,
        asset: String,
        ref_columns: Vec<String>,
    },
    /// The newest value of a date or time column is at most this old.
    Freshness { column: String, max_age_hours: f64 },
    /// The table has these columns (and types, where given), and no others
    /// unless `allow_extra`.
    Schema {
        columns: Vec<ExpectedColumn>,
        #[serde(default)]
        allow_extra: bool,
    },
    /// The number of rows is within bounds.
    RowCount { min: Option<u64>, max: Option<u64> },
    /// The number of rows matches another table's, within a percentage.
    Reconcile {
        asset: String,
        tolerance_percent: f64,
    },
    /// A query that returns the rows breaking the rule. It runs only once
    /// approved on this computer (ADR-0031).
    CustomSql { sql: String },
    /// Python code that defines `check(df)`. `df` is the whole table as a
    /// pandas DataFrame. The function returns the rows that break the rule
    /// (a DataFrame), a True/False Series (True where a row breaks it), or
    /// a count. Warehouse tables only. It runs in a Python kernel, only
    /// once approved on this computer (ADR-0048).
    CustomPython { code: String },
}

/// Every kind this version knows, in the order the app offers them.
pub const KINDS: [&str; 14] = [
    "not_null",
    "unique",
    "duplicates",
    "type",
    "range",
    "allowed_values",
    "pattern",
    "references",
    "freshness",
    "schema",
    "row_count",
    "reconcile",
    "custom_sql",
    "custom_python",
];

impl Check {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotNull { .. } => "not_null",
            Self::Unique { .. } => "unique",
            Self::Duplicates { .. } => "duplicates",
            Self::Type { .. } => "type",
            Self::Range { .. } => "range",
            Self::AllowedValues { .. } => "allowed_values",
            Self::Pattern { .. } => "pattern",
            Self::References { .. } => "references",
            Self::Freshness { .. } => "freshness",
            Self::Schema { .. } => "schema",
            Self::RowCount { .. } => "row_count",
            Self::Reconcile { .. } => "reconcile",
            Self::CustomSql { .. } => "custom_sql",
            Self::CustomPython { .. } => "custom_python",
        }
    }

    /// The SQL or Python a person wrote, which runs only once approved on
    /// this computer.
    pub fn custom_code(&self) -> Option<&str> {
        match self {
            Self::CustomSql { sql } => Some(sql),
            Self::CustomPython { code } => Some(code),
            _ => None,
        }
    }

    /// Counts rows or values, so a threshold applies.
    pub fn counts_rows(&self) -> bool {
        !matches!(
            self,
            Self::Freshness { .. }
                | Self::Schema { .. }
                | Self::RowCount { .. }
                | Self::Reconcile { .. }
        )
    }

    /// Another table the check reads.
    pub fn other_asset(&self) -> Option<&str> {
        match self {
            Self::References { asset, .. } | Self::Reconcile { asset, .. } => Some(asset),
            _ => None,
        }
    }
}

/// How many breaking rows a row check accepts before it counts as broken.
/// With neither limit set, none is accepted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Threshold {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_failed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_failed_percent: Option<f64>,
}

impl Threshold {
    pub fn is_none(&self) -> bool {
        self.max_failed.is_none() && self.max_failed_percent.is_none()
    }

    /// Whether `failed` breaking rows out of `checked` are within limits.
    pub fn allows(&self, failed: u64, checked: Option<u64>) -> bool {
        if self.is_none() {
            return failed == 0;
        }
        let by_count = self.max_failed.is_none_or(|m| failed <= m);
        let by_share = self.max_failed_percent.is_none_or(|p| match checked {
            Some(0) => true,
            #[allow(clippy::cast_precision_loss)]
            Some(c) => failed as f64 * 100.0 / c as f64 <= p,
            None => failed == 0,
        });
        by_count && by_share
    }
}

/// One rule. `check` is an error, with the reason, when the file holds a
/// check this version cannot read (a newer kind): such a rule is kept and
/// shown, but not run.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: String,
    pub asset: String,
    pub name: String,
    pub description: String,
    pub check: Result<Check, String>,
    pub severity: Severity,
    pub threshold: Threshold,
    pub enabled: bool,
    pub updated_at: String,
}

impl Rule {
    /// A new rule (no id yet) with defaults: a failure when any row breaks it.
    pub fn new(asset: &str, name: &str, check: Check) -> Self {
        Self {
            id: String::new(),
            asset: asset.into(),
            name: name.into(),
            description: String::new(),
            check: Ok(check),
            severity: Severity::Failure,
            threshold: Threshold::default(),
            enabled: true,
            updated_at: String::new(),
        }
    }

    /// What decides the rule's result: its table, check, severity and
    /// threshold (not its name, description or whether it is on), as a
    /// SHA-256 in hex.
    pub fn fingerprint(&self) -> String {
        let check = match &self.check {
            Ok(c) => serde_json::to_value(c).unwrap_or(Value::Null),
            Err(reason) => Value::String(reason.clone()),
        };
        let what = serde_json::json!({
            "asset": self.asset,
            "check": check,
            "severity": self.severity.token(),
            "threshold": self.threshold,
        });
        hex::encode(Sha256::digest(what.to_string().as_bytes()))
    }

    /// The kind token, also for a check this version cannot read.
    pub fn kind(&self) -> String {
        match &self.check {
            Ok(c) => c.kind().to_string(),
            Err(_) => "unknown".into(),
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRule {
    asset: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    check: Value,
    #[serde(default)]
    severity: Severity,
    #[serde(default, skip_serializing_if = "Threshold::is_none")]
    threshold: Threshold,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    updated_at: String,
    /// Fields written by a newer version, kept as they were.
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct QualityFile {
    format: String,
    version: u32,
    #[serde(default)]
    rules: BTreeMap<String, StoredRule>,
}

fn read_check(v: &Value) -> Result<Check, String> {
    serde_json::from_value::<Check>(v.clone()).map_err(|e| {
        let kind = v.get("kind").and_then(Value::as_str).unwrap_or("");
        if KINDS.contains(&kind) {
            format!("this {kind} check cannot be read: {e}")
        } else {
            format!(
                "this check ({kind:?}) needs a newer version of handuFORGE; it is kept and not run"
            )
        }
    })
}

fn to_rule(id: &str, s: &StoredRule) -> Rule {
    Rule {
        id: id.to_string(),
        asset: s.asset.clone(),
        name: s.name.clone(),
        description: s.description.clone(),
        check: read_check(&s.check),
        severity: s.severity,
        threshold: s.threshold,
        enabled: s.enabled,
        updated_at: s.updated_at.clone(),
    }
}

fn invalid(msg: impl Into<String>) -> GovernanceError {
    GovernanceError::Invalid(msg.into())
}

fn clean_column(what: &str, c: &str) -> GovernanceResult<String> {
    if c.trim().is_empty() {
        return Err(invalid(format!("choose the {what}")));
    }
    if c.chars().count() > MAX_COLUMN || c.chars().any(char::is_control) {
        return Err(invalid(format!(
            "the {what} {c:?} is longer than {MAX_COLUMN} characters or has control characters"
        )));
    }
    Ok(c.to_string())
}

fn clean_columns(what: &str, cols: &[String], allow_empty: bool) -> GovernanceResult<Vec<String>> {
    if cols.is_empty() && !allow_empty {
        return Err(invalid(format!("choose at least one {what}")));
    }
    if cols.len() > MAX_KEY_COLUMNS {
        return Err(invalid(format!("choose at most {MAX_KEY_COLUMNS} {what}s")));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for c in cols {
        let c = clean_column(what, c)?;
        if !seen.insert(c.to_lowercase()) {
            return Err(invalid(format!("the {what} {c:?} is listed twice")));
        }
        out.push(c);
    }
    Ok(out)
}

/// A bound of a range: a number, or a date or time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bound {
    Number(f64),
    Moment,
}

/// Reads a range bound: a finite number, or an ISO date or timestamp.
pub fn parse_bound(text: &str) -> Result<Bound, String> {
    let t = text.trim();
    if let Ok(n) = t.parse::<f64>()
        && n.is_finite()
    {
        return Ok(Bound::Number(n));
    }
    if parse_moment(t).is_some() {
        return Ok(Bound::Moment);
    }
    Err(format!(
        "{t:?} is neither a number nor a date or time (like 2026-12-31 or 2026-12-31 23:59:59)"
    ))
}

fn same_source(a: &str, b: &str) -> GovernanceResult<()> {
    let la = Location::of(a).map_err(invalid)?;
    let lb = Location::of(b).map_err(invalid)?;
    if la.source_key() != lb.source_key() {
        return Err(invalid(
            "the referenced table must be in the same warehouse or database",
        ));
    }
    Ok(())
}

/// Checks and tidies a rule before it is saved. `dialect` is the SQL of
/// the database the rule's table is in, for custom SQL.
fn clean_rule(rule: &Rule, dialect: SqlDialect) -> GovernanceResult<Check> {
    Location::of(&rule.asset).map_err(invalid)?;
    let check = rule
        .check
        .as_ref()
        .map_err(|e| invalid(format!("this rule cannot be saved by this version: {e}")))?;
    if !check.counts_rows() && !rule.threshold.is_none() {
        return Err(invalid(
            "a threshold applies only to checks that count rows",
        ));
    }
    if let Some(p) = rule.threshold.max_failed_percent
        && !(0.0..=100.0).contains(&p)
    {
        return Err(invalid(
            "the allowed share of rows is between 0 and 100 percent",
        ));
    }
    if matches!(check, Check::CustomSql { .. }) && rule.threshold.max_failed_percent.is_some() {
        return Err(invalid(
            "custom SQL returns only the rows that break the rule, so a share cannot be computed; set a number of rows instead",
        ));
    }
    let col = |c: &str| clean_column("column", c);
    Ok(match check {
        Check::NotNull { column } => Check::NotNull {
            column: col(column)?,
        },
        Check::Unique { columns } => Check::Unique {
            columns: clean_columns("column", columns, false)?,
        },
        Check::Duplicates { columns } => Check::Duplicates {
            columns: clean_columns("column", columns, true)?,
        },
        Check::Type { column, expected } => Check::Type {
            column: col(column)?,
            expected: *expected,
        },
        Check::Range { column, min, max } => {
            let tidy = |b: &Option<String>| {
                b.as_ref()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            let (min, max) = (tidy(min), tidy(max));
            if min.is_none() && max.is_none() {
                return Err(invalid("give a lowest value, a highest value or both"));
            }
            let lo = min
                .as_deref()
                .map(parse_bound)
                .transpose()
                .map_err(invalid)?;
            let hi = max
                .as_deref()
                .map(parse_bound)
                .transpose()
                .map_err(invalid)?;
            match (lo, hi) {
                (Some(Bound::Number(a)), Some(Bound::Number(b))) if a > b => {
                    return Err(invalid("the lowest value is above the highest"));
                }
                (Some(Bound::Moment), Some(Bound::Moment)) => {
                    let at =
                        |s: &Option<String>| s.as_deref().and_then(parse_moment).map(|m| m.naive());
                    if at(&min) > at(&max) {
                        return Err(invalid("the earliest value is after the latest"));
                    }
                }
                (Some(a), Some(b)) if std::mem::discriminant(&a) != std::mem::discriminant(&b) => {
                    return Err(invalid(
                        "both bounds must be numbers, or both dates or times",
                    ));
                }
                _ => {}
            }
            Check::Range {
                column: col(column)?,
                min,
                max,
            }
        }
        Check::AllowedValues { column, values } => {
            let mut seen = BTreeSet::new();
            let mut list = Vec::new();
            for v in values {
                if v.chars().count() > MAX_VALUE || v.chars().any(char::is_control) {
                    return Err(invalid(format!(
                        "allowed values are at most {MAX_VALUE} characters, without control characters"
                    )));
                }
                if seen.insert(v.clone()) {
                    list.push(v.clone());
                }
            }
            if list.is_empty() || list.len() > MAX_VALUES {
                return Err(invalid(format!(
                    "list between 1 and {MAX_VALUES} allowed values"
                )));
            }
            Check::AllowedValues {
                column: col(column)?,
                values: list,
            }
        }
        Check::Pattern { column, pattern } => {
            if pattern.is_empty() || pattern.chars().count() > MAX_PATTERN {
                return Err(invalid(format!(
                    "the pattern is between 1 and {MAX_PATTERN} characters"
                )));
            }
            crate::quality::check::compile_pattern(pattern).map_err(invalid)?;
            Check::Pattern {
                column: col(column)?,
                pattern: pattern.clone(),
            }
        }
        Check::References {
            columns,
            asset,
            ref_columns,
        } => {
            let columns = clean_columns("column", columns, false)?;
            let ref_columns = clean_columns("referenced column", ref_columns, false)?;
            if columns.len() != ref_columns.len() {
                return Err(invalid(
                    "give as many referenced columns as columns, in the same order",
                ));
            }
            same_source(&rule.asset, asset)?;
            Check::References {
                columns,
                asset: asset.clone(),
                ref_columns,
            }
        }
        Check::Freshness {
            column,
            max_age_hours,
        } => {
            if !(max_age_hours.is_finite()
                && *max_age_hours > 0.0
                && *max_age_hours <= MAX_AGE_HOURS)
            {
                return Err(invalid(format!(
                    "the age limit is more than 0 and at most {MAX_AGE_HOURS} hours"
                )));
            }
            Check::Freshness {
                column: col(column)?,
                max_age_hours: *max_age_hours,
            }
        }
        Check::Schema {
            columns,
            allow_extra,
        } => {
            if columns.is_empty() || columns.len() > MAX_SCHEMA_COLUMNS {
                return Err(invalid(format!(
                    "list between 1 and {MAX_SCHEMA_COLUMNS} expected columns"
                )));
            }
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for c in columns {
                let name = col(&c.name)?;
                if !seen.insert(name.to_lowercase()) {
                    return Err(invalid(format!("the column {name:?} is listed twice")));
                }
                let data_type = clean_text("column type", &c.data_type, MAX_NAME, false)?;
                out.push(ExpectedColumn { name, data_type });
            }
            Check::Schema {
                columns: out,
                allow_extra: *allow_extra,
            }
        }
        Check::RowCount { min, max } => {
            if min.is_none() && max.is_none() {
                return Err(invalid("give a smallest count, a largest count or both"));
            }
            if let (Some(a), Some(b)) = (min, max)
                && a > b
            {
                return Err(invalid("the smallest count is above the largest"));
            }
            Check::RowCount {
                min: *min,
                max: *max,
            }
        }
        Check::Reconcile {
            asset,
            tolerance_percent,
        } => {
            Location::of(asset).map_err(invalid)?;
            if asset == &rule.asset {
                return Err(invalid("compare the table with another one"));
            }
            if !(0.0..=100.0).contains(tolerance_percent) {
                return Err(invalid("the tolerance is between 0 and 100 percent"));
            }
            Check::Reconcile {
                asset: asset.clone(),
                tolerance_percent: *tolerance_percent,
            }
        }
        Check::CustomPython { code } => {
            if !matches!(Location::of(&rule.asset), Ok(Location::Warehouse { .. })) {
                return Err(invalid("Python rules check warehouse tables only"));
            }
            if code.trim().is_empty() || code.len() > MAX_CUSTOM_SQL {
                return Err(invalid(format!(
                    "the Python code is between 1 and {MAX_CUSTOM_SQL} bytes"
                )));
            }
            if !code.contains("def check(") {
                return Err(invalid(
                    "the Python code must define check(df), which returns the rows that break the rule",
                ));
            }
            Check::CustomPython { code: code.clone() }
        }
        Check::CustomSql { sql } => {
            let sql = sql.trim();
            if sql.is_empty() || sql.len() > MAX_CUSTOM_SQL {
                return Err(invalid(format!(
                    "the SQL is between 1 and {MAX_CUSTOM_SQL} bytes"
                )));
            }
            check_read_query(sql, dialect).map_err(invalid)?;
            Check::CustomSql {
                sql: sql.to_string(),
            }
        }
    })
}

/// The rules file of one project.
#[derive(Debug, Clone)]
pub struct QualityFiles {
    catalog: CatalogFiles,
}

impl QualityFiles {
    /// `project_root` is the `.hdw` folder.
    pub fn new(project_root: impl Into<PathBuf>) -> Self {
        Self {
            catalog: CatalogFiles::new(project_root),
        }
    }

    fn path(&self) -> PathBuf {
        self.catalog.dir().join(QUALITY_FILE)
    }

    fn read(&self) -> GovernanceResult<QualityFile> {
        let path = self.path();
        let file: Option<QualityFile> = read_file(&path)?;
        let file = file.unwrap_or(QualityFile {
            format: QUALITY_FORMAT.into(),
            version: FILE_VERSION,
            rules: BTreeMap::new(),
        });
        check_header(&path, &file.format, QUALITY_FORMAT, file.version)?;
        Ok(file)
    }

    /// Every rule, by table and then name.
    pub fn rules(&self) -> GovernanceResult<Vec<Rule>> {
        let file = self.read()?;
        let mut out: Vec<Rule> = file.rules.iter().map(|(id, s)| to_rule(id, s)).collect();
        out.sort_by(|a, b| {
            (a.asset.as_str(), a.name.to_lowercase(), a.id.as_str()).cmp(&(
                b.asset.as_str(),
                b.name.to_lowercase(),
                b.id.as_str(),
            ))
        });
        Ok(out)
    }

    pub fn rule(&self, id: &str) -> GovernanceResult<Option<Rule>> {
        Ok(self.read()?.rules.get(id).map(|s| to_rule(id, s)))
    }

    /// Saves `rule`: a new one when its id is empty (the id is made from
    /// its name), else the rule with that id, which must exist. Fields and
    /// check settings this version does not know are kept. Returns the
    /// rule as stored.
    pub fn save_rule(
        &self,
        rule: &Rule,
        dialect: SqlDialect,
        now: DateTime<Utc>,
    ) -> GovernanceResult<Rule> {
        let name = clean_text("rule name", &rule.name, MAX_NAME, false)?;
        if name.is_empty() {
            return Err(invalid("give the rule a name"));
        }
        let description = clean_text("description", &rule.description, MAX_DESCRIPTION, true)?;
        let check = clean_rule(rule, dialect)?;
        let mut new_check = serde_json::to_value(&check).map_err(|e| invalid(e.to_string()))?;
        let _lock = self.catalog.lock()?;
        let mut file = self.read()?;
        let (id, extra) = if rule.id.is_empty() {
            let base = match term_id(&name) {
                s if s.is_empty() => "rule".to_string(),
                s => s,
            };
            let mut id = base.clone();
            let mut n = 2;
            while file.rules.contains_key(&id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            (id, BTreeMap::new())
        } else {
            let Some(old) = file.rules.get(&rule.id) else {
                return Err(invalid(format!("there is no rule {:?}", rule.id)));
            };
            // Keep check settings a newer version wrote, when the kind is
            // the same.
            if let (Some(old_obj), Some(new_obj)) =
                (old.check.as_object(), new_check.as_object_mut())
                && old_obj.get("kind") == new_obj.get("kind")
            {
                for (k, v) in old_obj {
                    new_obj.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            (rule.id.clone(), old.extra.clone())
        };
        let stored = StoredRule {
            asset: rule.asset.clone(),
            name,
            description,
            check: new_check,
            severity: rule.severity,
            threshold: rule.threshold,
            enabled: rule.enabled,
            // Milliseconds, like run times, so a save and a run in the
            // same second are told apart.
            updated_at: now.to_rfc3339_opts(SecondsFormat::Millis, true),
            extra,
        };
        let out = to_rule(&id, &stored);
        file.rules.insert(id, stored);
        file.version = FILE_VERSION;
        write_atomic(self.catalog.root(), &self.path(), &file)?;
        Ok(out)
    }

    /// Turns rule `id` on or off, changing nothing else (C8): no check is
    /// read, cleaned or approved. Returns the rule as stored, or none when
    /// there is no such rule.
    pub fn set_enabled(
        &self,
        id: &str,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> GovernanceResult<Option<Rule>> {
        let _lock = self.catalog.lock()?;
        let mut file = self.read()?;
        let Some(stored) = file.rules.get_mut(id) else {
            return Ok(None);
        };
        stored.enabled = enabled;
        stored.updated_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let out = to_rule(id, stored);
        file.version = FILE_VERSION;
        write_atomic(self.catalog.root(), &self.path(), &file)?;
        Ok(Some(out))
    }

    /// Removes a rule; false when there was none.
    pub fn delete_rule(&self, id: &str) -> GovernanceResult<bool> {
        let _lock = self.catalog.lock()?;
        let mut file = self.read()?;
        if file.rules.remove(id).is_none() {
            return Ok(false);
        }
        write_atomic(self.catalog.root(), &self.path(), &file)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_accept_what_they_say() {
        let none = Threshold::default();
        assert!(none.allows(0, Some(10)) && !none.allows(1, Some(10)));
        let count = Threshold {
            max_failed: Some(2),
            max_failed_percent: None,
        };
        assert!(count.allows(2, Some(10)) && !count.allows(3, Some(1000)));
        let share = Threshold {
            max_failed: None,
            max_failed_percent: Some(1.0),
        };
        assert!(share.allows(10, Some(1000)) && !share.allows(11, Some(1000)));
        assert!(share.allows(5, Some(0)), "nothing checked, nothing broken");
        assert!(!share.allows(1, None), "no total: no share");
        let both = Threshold {
            max_failed: Some(5),
            max_failed_percent: Some(50.0),
        };
        assert!(!both.allows(6, Some(100)) && !both.allows(3, Some(4)) && both.allows(3, Some(10)));
    }

    #[test]
    fn bounds_are_numbers_or_moments() {
        assert_eq!(parse_bound(" -2.5 "), Ok(Bound::Number(-2.5)));
        assert_eq!(parse_bound("2026-12-31"), Ok(Bound::Moment));
        assert_eq!(parse_bound("2026-12-31T23:59:59Z"), Ok(Bound::Moment));
        assert!(parse_bound("inf").is_err());
        assert!(parse_bound("NaN").is_err());
        assert!(parse_bound("2026-02-30").is_err());
        assert!(parse_bound("soon").is_err());
    }
}
