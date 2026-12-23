//! Data quality (Phase 9, ADR-0031): DTOs and calls over
//! `hds_governance::quality`.
//!
//! Rules belong to the open project (`catalog/quality.json`) and their
//! results to its database. Checks read warehouse tables (which the app
//! opens, being their single writer) and connection tables through the
//! sessions the person opened: a closed connection's rules come back as
//! errors. Examples of failing rows go to the app only, with what the
//! catalogue flags as sensitive hidden, and are never stored.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use hds_connectors::ConnectionConfig;
use hds_file_engine::sql_refs::SqlDialect;
use hds_governance::catalog::{name_from_key, Annotation, CatalogFiles};
use hds_governance::quality::{
    self, check_rules, dialect_of, mask_sample, store, Check, ConnectionSource, ExpectedColumn,
    Location, PythonFound, QualityFiles, QualitySource, Rule, Sample, Severity, Sources,
    StoredResult, Threshold, ValueType, WarehouseSource,
};
use hds_project::Project;

use crate::state::{self, LiveSession, OpenWarehouse};

// ---- DTOs ---------------------------------------------------------------------------------

pub struct QualityExpectedColumnDto {
    pub name: String,
    /// Empty accepts any type.
    pub data_type: String,
}

/// A rule, with the settings of every kind of check side by side; only
/// those of its kind are used.
pub struct QualityRuleDto {
    /// Empty for a new rule.
    pub id: String,
    /// The catalogue key of the table it checks.
    pub asset: String,
    pub name: String,
    pub description: String,
    /// A kind token, or `unknown` for a check this version cannot read.
    pub kind: String,
    /// Why this version cannot run the check (it is kept as written).
    pub unreadable: Option<String>,
    pub column: String,
    /// Key columns (unique, duplicates, references).
    pub columns: Vec<String>,
    /// `integer`, `number`, `boolean`, `date` or `timestamp`.
    pub value_type: String,
    /// Range bounds, or row-count bounds (whole numbers).
    pub min: Option<String>,
    pub max: Option<String>,
    pub values: Vec<String>,
    pub pattern: String,
    /// The other table of a references or reconcile check.
    pub ref_asset: String,
    pub ref_columns: Vec<String>,
    pub max_age_hours: f64,
    pub expected_columns: Vec<QualityExpectedColumnDto>,
    pub allow_extra: bool,
    pub tolerance_percent: f64,
    pub sql: String,
    /// A Python rule's code, which defines `check(df)` (ADR-0048).
    pub code: String,
    /// `warning` or `failure`.
    pub severity: String,
    pub max_failed: Option<i64>,
    pub max_failed_percent: Option<f64>,
    pub enabled: bool,
    pub updated_at: String,
    /// The custom SQL, as it is now, was approved on this computer.
    pub approved: bool,
    /// The latest result, when it is about the rule as it is now.
    pub last: Option<QualityResultDto>,
}

pub struct QualityResultDto {
    pub run_id: i64,
    pub rule_id: String,
    pub asset: String,
    pub kind: String,
    pub severity: String,
    /// `passed`, `warning`, `failed`, `error` or `skipped`.
    pub status: String,
    pub checked: Option<i64>,
    pub failed: Option<i64>,
    pub observed: String,
    pub message: String,
    pub at: String,
    pub duration_ms: i64,
}

/// Examples of rows or values that broke a rule (at most 20).
pub struct QualitySampleDto {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// Columns whose values are hidden because the catalogue flags them as
    /// sensitive.
    pub masked: Vec<String>,
}

pub struct QualityRunResultDto {
    pub rule_name: String,
    pub result: QualityResultDto,
    pub sample: Option<QualitySampleDto>,
}

pub struct QualityRunDto {
    /// 0 when no rule was checked.
    pub run_id: i64,
    pub started_at: String,
    pub finished_at: String,
    /// Stopped before every rule was checked.
    pub cancelled: bool,
    pub results: Vec<QualityRunResultDto>,
}

pub struct QualityScorecardDto {
    pub asset: String,
    pub name: String,
    pub rules: u32,
    pub passed: u32,
    pub warnings: u32,
    pub failed: u32,
    pub errors: u32,
    pub skipped: u32,
    pub not_run: u32,
    /// Passed as a share of the rules checked (0 to 100).
    pub score: Option<f64>,
    pub last_run_at: Option<String>,
}

pub struct QualityTrendPointDto {
    pub run_id: i64,
    pub at: String,
    pub passed: u32,
    pub warnings: u32,
    pub failed: u32,
    pub errors: u32,
}

// ---- helpers -------------------------------------------------------------------------------

fn with_project<T>(f: impl FnOnce(&Project) -> Result<T>) -> Result<T> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep data-quality rules")?;
    f(p)
}

fn to_i64(n: Option<u64>) -> Option<i64> {
    n.map(|v| i64::try_from(v).unwrap_or(i64::MAX))
}

fn result_dto(r: StoredResult) -> QualityResultDto {
    QualityResultDto {
        run_id: r.run_id,
        rule_id: r.rule_id,
        asset: r.asset,
        kind: r.kind,
        severity: r.severity.token().into(),
        status: r.status.token().into(),
        checked: to_i64(r.checked),
        failed: to_i64(r.failed),
        observed: r.observed,
        message: r.message,
        at: r.at,
        duration_ms: i64::try_from(r.duration_ms).unwrap_or(i64::MAX),
    }
}

fn rule_dto(rule: Rule, approved: bool, last: Option<StoredResult>) -> QualityRuleDto {
    let mut d = QualityRuleDto {
        id: rule.id.clone(),
        asset: rule.asset.clone(),
        name: rule.name.clone(),
        description: rule.description.clone(),
        kind: rule.kind(),
        unreadable: rule.check.as_ref().err().cloned(),
        column: String::new(),
        columns: vec![],
        value_type: String::new(),
        min: None,
        max: None,
        values: vec![],
        pattern: String::new(),
        ref_asset: String::new(),
        ref_columns: vec![],
        max_age_hours: 0.0,
        expected_columns: vec![],
        allow_extra: false,
        tolerance_percent: 0.0,
        sql: String::new(),
        code: String::new(),
        severity: rule.severity.token().into(),
        max_failed: to_i64(rule.threshold.max_failed),
        max_failed_percent: rule.threshold.max_failed_percent,
        enabled: rule.enabled,
        updated_at: rule.updated_at.clone(),
        approved,
        last: last.filter(|r| store::is_current(&rule, r)).map(result_dto),
    };
    let Ok(check) = rule.check else {
        return d;
    };
    match check {
        Check::NotNull { column } => d.column = column,
        Check::Unique { columns } | Check::Duplicates { columns } => d.columns = columns,
        Check::Type { column, expected } => {
            d.column = column;
            d.value_type = expected.token().into();
        }
        Check::Range { column, min, max } => {
            d.column = column;
            d.min = min;
            d.max = max;
        }
        Check::AllowedValues { column, values } => {
            d.column = column;
            d.values = values;
        }
        Check::Pattern { column, pattern } => {
            d.column = column;
            d.pattern = pattern;
        }
        Check::References {
            columns,
            asset,
            ref_columns,
        } => {
            d.columns = columns;
            d.ref_asset = asset;
            d.ref_columns = ref_columns;
        }
        Check::Freshness {
            column,
            max_age_hours,
        } => {
            d.column = column;
            d.max_age_hours = max_age_hours;
        }
        Check::Schema {
            columns,
            allow_extra,
        } => {
            d.expected_columns = columns
                .into_iter()
                .map(|c| QualityExpectedColumnDto {
                    name: c.name,
                    data_type: c.data_type,
                })
                .collect();
            d.allow_extra = allow_extra;
        }
        Check::RowCount { min, max } => {
            d.min = min.map(|n| n.to_string());
            d.max = max.map(|n| n.to_string());
        }
        Check::Reconcile {
            asset,
            tolerance_percent,
        } => {
            d.ref_asset = asset;
            d.tolerance_percent = tolerance_percent;
        }
        Check::CustomSql { sql } => d.sql = sql,
        Check::CustomPython { code } => d.code = code,
    }
    d
}

fn trimmed(list: &[String]) -> Vec<String> {
    list.iter()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

fn text(v: &Option<String>) -> Option<String> {
    v.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn count(v: &Option<String>, which: &str) -> Result<Option<u64>> {
    text(v)
        .map(|s| {
            s.parse::<u64>()
                .map_err(|_| anyhow!("give the {which} count as a whole number"))
        })
        .transpose()
}

fn check_from(d: &QualityRuleDto) -> Result<Check> {
    let column = d.column.trim().to_string();
    Ok(match d.kind.as_str() {
        "not_null" => Check::NotNull { column },
        "unique" => Check::Unique {
            columns: trimmed(&d.columns),
        },
        "duplicates" => Check::Duplicates {
            columns: trimmed(&d.columns),
        },
        "type" => Check::Type {
            column,
            expected: ValueType::from_token(&d.value_type)
                .ok_or_else(|| anyhow!("choose the type the values should have"))?,
        },
        "range" => Check::Range {
            column,
            min: text(&d.min),
            max: text(&d.max),
        },
        "allowed_values" => Check::AllowedValues {
            column,
            values: d.values.clone(),
        },
        "pattern" => Check::Pattern {
            column,
            pattern: d.pattern.clone(),
        },
        "references" => Check::References {
            columns: trimmed(&d.columns),
            asset: d.ref_asset.trim().into(),
            ref_columns: trimmed(&d.ref_columns),
        },
        "freshness" => Check::Freshness {
            column,
            max_age_hours: d.max_age_hours,
        },
        "schema" => Check::Schema {
            columns: d
                .expected_columns
                .iter()
                .filter(|c| !c.name.trim().is_empty())
                .map(|c| ExpectedColumn {
                    name: c.name.trim().into(),
                    data_type: c.data_type.trim().into(),
                })
                .collect(),
            allow_extra: d.allow_extra,
        },
        "row_count" => Check::RowCount {
            min: count(&d.min, "smallest")?,
            max: count(&d.max, "largest")?,
        },
        "reconcile" => Check::Reconcile {
            asset: d.ref_asset.trim().into(),
            tolerance_percent: d.tolerance_percent,
        },
        "custom_sql" => Check::CustomSql { sql: d.sql.clone() },
        "custom_python" => Check::CustomPython {
            code: d.code.clone(),
        },
        "unknown" => bail!(
            "this rule's check needs a newer version of handuFORGE; it cannot be changed here"
        ),
        k => bail!("{k:?} is not a kind of check this version knows"),
    })
}

fn threshold_from(d: &QualityRuleDto) -> Result<Threshold> {
    let max_failed = d
        .max_failed
        .map(|n| u64::try_from(n).map_err(|_| anyhow!("the allowed number of rows is 0 or more")))
        .transpose()?;
    Ok(Threshold {
        max_failed,
        max_failed_percent: d.max_failed_percent,
    })
}

/// Saved connections named `name`, with their settings.
pub(crate) fn profiles_named(name: &str) -> Result<Vec<(String, ConnectionConfig)>> {
    let st = state::get()?;
    let list = st.store.lock().list_connections()?;
    Ok(list
        .into_iter()
        .filter(|c| c.name == name)
        .filter_map(|c| {
            serde_json::from_value::<ConnectionConfig>(c.config)
                .ok()
                .map(|cfg| (c.id, cfg))
        })
        .collect())
}

/// How the SQL of a rule about `asset` is read: by the database it runs on
/// when that is known here.
fn dialect_for(asset: &str) -> Result<SqlDialect> {
    Ok(match Location::of(asset).map_err(|e| anyhow!(e))? {
        Location::Warehouse { .. } => SqlDialect::Duckdb,
        Location::Connection { connection, .. } => {
            let found = profiles_named(&connection)?;
            match found.as_slice() {
                [(_, cfg)] => dialect_of(cfg.driver),
                _ => SqlDialect::Generic,
            }
        }
    })
}

fn load_rules(p: &Project, asset: Option<&str>) -> Result<Vec<QualityRuleDto>> {
    let rules = QualityFiles::new(p.root()).rules()?;
    let rules: Vec<Rule> = rules
        .into_iter()
        .filter(|r| asset.is_none_or(|a| r.asset == a))
        .collect();
    let approved = store::approved_rules(p.database(), &rules)?;
    let mut latest = store::latest(p.database())?;
    Ok(rules
        .into_iter()
        .map(|r| {
            let ok = approved.contains(&r.id);
            let last = latest.remove(&r.id);
            rule_dto(r, ok, last)
        })
        .collect())
}

fn one_rule(p: &Project, id: &str) -> Result<QualityRuleDto> {
    load_rules(p, None)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| anyhow!("there is no rule {id:?}"))
}

// ---- sources -------------------------------------------------------------------------------

/// How long a check waits for a warehouse or connection busy with other
/// work.
const WAIT: Duration = Duration::from_secs(30);

/// A warehouse the app has open; locked for each query only.
struct AppWarehouse {
    name: String,
    open: Arc<OpenWarehouse>,
}

impl AppWarehouse {
    fn with<T>(
        &self,
        f: impl FnOnce(&mut WarehouseSource<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let wh = self.open.warehouse.try_lock_for(WAIT).ok_or_else(|| {
            format!(
                "the warehouse {} is busy with other work; run the checks again later",
                self.name
            )
        })?;
        f(&mut WarehouseSource { warehouse: &wh })
    }
}

impl QualitySource for AppWarehouse {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Duckdb
    }

    fn read(
        &mut self,
        sql: &str,
        row: &mut dyn FnMut(&[Option<String>]),
    ) -> Result<Vec<String>, String> {
        self.with(|w| w.read(sql, row))
    }

    fn columns(&mut self, loc: &Location) -> Result<Vec<(String, String)>, String> {
        self.with(|w| w.columns(loc))
    }
}

/// One database of a connection the person opened.
struct AppSession {
    name: String,
    session: Arc<LiveSession>,
    database: String,
}

impl AppSession {
    fn with<T>(
        &self,
        f: impl FnOnce(&mut ConnectionSource<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.session.connector.try_lock_for(WAIT).ok_or_else(|| {
            format!(
                "{} is busy with other work; run the checks again later",
                self.name
            )
        })?;
        let conn = guard
            .as_mut()
            .ok_or_else(|| format!("{} was closed; connect to it again", self.name))?;
        f(&mut ConnectionSource {
            conn: conn.as_mut(),
            database: self.database.clone(),
        })
    }
}

impl QualitySource for AppSession {
    fn dialect(&self) -> SqlDialect {
        dialect_of(self.session.config.driver)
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

/// Warehouses and open connections, found as the rules name them.
struct AppSources {
    open: HashMap<String, Result<Box<dyn QualitySource>, String>>,
}

fn open_source(loc: &Location) -> Result<Box<dyn QualitySource>, String> {
    match loc {
        Location::Warehouse { warehouse, .. } => {
            let open = crate::api::warehouse::open_warehouse(warehouse)
                .map_err(|e| format!("the warehouse {warehouse} could not be opened: {e}"))?;
            Ok(Box::new(AppWarehouse {
                name: warehouse.clone(),
                open,
            }))
        }
        Location::Connection {
            connection,
            database,
            ..
        } => {
            let st = state::get().map_err(|e| e.to_string())?;
            let ids: Vec<String> = profiles_named(connection)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            let open: Vec<Arc<LiveSession>> = {
                let sessions = st.sessions.lock();
                ids.iter()
                    .filter_map(|id| sessions.get(id).cloned())
                    .collect()
            };
            match open.as_slice() {
                [] => Err(format!(
                    "connect to {connection} first; checks read only open connections"
                )),
                [session] => Ok(Box::new(AppSession {
                    name: connection.clone(),
                    session: session.clone(),
                    database: database.clone(),
                })),
                _ => Err(format!(
                    "more than one open connection is named {connection}; close all but one"
                )),
            }
        }
    }
}

impl Sources for AppSources {
    fn source(&mut self, loc: &Location) -> Result<&mut dyn QualitySource, String> {
        let source = self
            .open
            .entry(loc.source_key())
            .or_insert_with(|| open_source(loc));
        match source {
            Ok(s) => Ok(s.as_mut()),
            Err(e) => Err(e.clone()),
        }
    }

    /// In a fresh kernel of the Python set up in Notebooks > Python, with
    /// its limits and network block; Stop ends it at once.
    fn python(&mut self, loc: &Location, code: &str) -> Result<PythonFound, String> {
        let Location::Warehouse {
            warehouse,
            schema,
            table,
        } = loc
        else {
            return Err("Python rules check warehouse tables only".into());
        };
        let setup = crate::api::notebooks::notebook_setup().map_err(|e| e.to_string())?;
        setup.base_python.clone()?;
        let cancel = hds_runtime::CancelToken::new();
        let ctx = hds_runtime::ActivityContext {
            pipeline_id: "quality".into(),
            run_id: 0,
            attempt: 1,
            cancel: cancel.clone(),
            variables: Default::default(),
        };
        let done = Arc::new(AtomicBool::new(false));
        let watcher = {
            let done = done.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    if CANCEL.load(Ordering::SeqCst) {
                        cancel.cancel();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        let found = hds_service::notebook::run_python_rule(
            &setup,
            Arc::new(crate::api::pipelines::AppWarehouses),
            warehouse,
            &format!("{schema}.{table}"),
            code,
            &ctx,
        );
        done.store(true, Ordering::SeqCst);
        let _ = watcher.join();
        found
    }
}

// ---- runs ----------------------------------------------------------------------------------

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

/// Marks a run as over, however it ends.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

fn sample_dto(mut s: Sample, ann: Option<&Annotation>, custom: bool) -> QualitySampleDto {
    let masked = mask_sample(&mut s, ann, custom);
    QualitySampleDto {
        columns: s.columns,
        rows: s.rows,
        masked,
    }
}

// ---- calls ---------------------------------------------------------------------------------

/// The project's rules, all or those about `asset`, each with its latest
/// result when that is about the rule as it is now.
pub fn quality_rules(asset: Option<String>) -> Result<Vec<QualityRuleDto>> {
    with_project(|p| load_rules(p, asset.as_deref()))
}

/// Saves a rule (a new one when its id is empty). Custom SQL saved here is
/// approved on this computer: the person wrote or read it to save it.
pub fn quality_save_rule(rule: QualityRuleDto) -> Result<QualityRuleDto> {
    let target = rule.name.clone();
    let action = if rule.id.is_empty() {
        "created a rule"
    } else {
        "changed a rule"
    };
    crate::audit_log::record(
        "quality",
        action,
        &target,
        "",
        quality_save_rule_unaudited(rule),
    )
}

fn quality_save_rule_unaudited(rule: QualityRuleDto) -> Result<QualityRuleDto> {
    let dialect = dialect_for(&rule.asset)?;
    let severity = Severity::from_token(&rule.severity)
        .ok_or_else(|| anyhow!("choose warning or failure as the severity"))?;
    let mut r = Rule::new(rule.asset.trim(), rule.name.trim(), check_from(&rule)?);
    r.id = rule.id.clone();
    r.description = rule.description.clone();
    r.severity = severity;
    r.threshold = threshold_from(&rule)?;
    r.enabled = rule.enabled;
    with_project(|p| {
        let saved = QualityFiles::new(p.root()).save_rule(&r, dialect, Utc::now())?;
        if saved
            .check
            .as_ref()
            .ok()
            .and_then(Check::custom_code)
            .is_some()
        {
            store::approve(p.database(), &saved, Utc::now())?;
        }
        one_rule(p, &saved.id)
    })
}

/// Removes a rule and, on this computer, its results and approval.
pub fn quality_delete_rule(id: String) -> Result<()> {
    let target = id.clone();
    crate::audit_log::record(
        "quality",
        "deleted a rule",
        &target,
        "",
        quality_delete_rule_unaudited(id),
    )
}

fn quality_delete_rule_unaudited(id: String) -> Result<()> {
    with_project(|p| {
        if !QualityFiles::new(p.root()).delete_rule(&id)? {
            bail!("there is no rule {id:?}");
        }
        store::forget(p.database(), &id)?;
        Ok(())
    })
}

/// Turns a rule on or off. Nothing else changes, and nothing is approved
/// (C8): a rule's custom SQL or Python is approved only by saving it from
/// the rule dialog or by Approve, after the person read it.
pub fn quality_set_enabled(id: String, enabled: bool) -> Result<QualityRuleDto> {
    let target = id.clone();
    let action = if enabled {
        "turned a rule on"
    } else {
        "turned a rule off"
    };
    crate::audit_log::record(
        "quality",
        action,
        &target,
        "",
        with_project(|p| {
            QualityFiles::new(p.root())
                .set_enabled(&id, enabled, Utc::now())?
                .ok_or_else(|| anyhow!("there is no rule {id:?}"))?;
            one_rule(p, &id)
        }),
    )
}

/// Approves a custom SQL rule's query, or a Python rule's code, on this
/// computer. `reviewed` is the rule as it was shown to the person: only if
/// the rule in the project still has that kind, table and code is it
/// approved (F38), so a change that arrived meanwhile is never approved
/// unseen.
pub fn quality_approve(reviewed: QualityRuleDto) -> Result<QualityRuleDto> {
    let target = reviewed.id.clone();
    crate::audit_log::record(
        "quality",
        "approved custom SQL or Python",
        &target,
        "",
        quality_approve_unaudited(reviewed),
    )
}

fn quality_approve_unaudited(reviewed: QualityRuleDto) -> Result<QualityRuleDto> {
    let id = reviewed.id.as_str();
    let code = match reviewed.kind.as_str() {
        "custom_sql" => reviewed.sql.as_str(),
        "custom_python" => reviewed.code.as_str(),
        _ => bail!("only custom SQL and Python rules need approving"),
    };
    with_project(|p| {
        let rule = QualityFiles::new(p.root())
            .rule(id)?
            .ok_or_else(|| anyhow!("there is no rule {id:?}"))?;
        store::approve_reviewed(
            p.database(),
            &rule,
            store::Reviewed {
                kind: &reviewed.kind,
                asset: &reviewed.asset,
                code,
            },
            Utc::now(),
        )?;
        one_rule(p, id)
    })
}

/// Checks the enabled rules about `asset` (every table when none), or only
/// `rule_ids` when given, and records the run. The project is not held
/// while the checks read. One run at a time.
pub fn quality_run(asset: Option<String>, rule_ids: Vec<String>) -> Result<QualityRunDto> {
    if RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        bail!("checks are already running; wait for them or stop them");
    }
    let _running = Running;
    CANCEL.store(false, Ordering::SeqCst);
    let (root, rules, approved, notes): (PathBuf, Vec<Rule>, _, BTreeMap<String, Annotation>) =
        with_project(|p| {
            let rules: Vec<Rule> = QualityFiles::new(p.root())
                .rules()?
                .into_iter()
                .filter(|r| asset.as_deref().is_none_or(|a| r.asset == a))
                .filter(|r| rule_ids.is_empty() || rule_ids.contains(&r.id))
                .collect();
            let approved = store::approved_rules(p.database(), &rules)?;
            let notes = CatalogFiles::new(p.root()).annotations()?;
            Ok((p.root().to_path_buf(), rules, approved, notes))
        })?;
    if rules.is_empty() {
        bail!("there are no rules to check");
    }
    if !rules.iter().any(|r| r.enabled) {
        bail!("every rule here is turned off");
    }
    let mut sources = AppSources {
        open: HashMap::new(),
    };
    let checked = check_rules(
        &rules,
        &mut sources,
        &|id, _| approved.contains(id),
        &|| CANCEL.load(Ordering::SeqCst),
    );
    drop(sources);
    let report = with_project(|p| {
        if p.root() != root {
            bail!("the project was closed while the checks ran; their results were not kept");
        }
        Ok(quality::record(p.database(), checked, "app")?)
    })?;
    Ok(QualityRunDto {
        run_id: report.run_id,
        started_at: report.started_at,
        finished_at: report.finished_at,
        cancelled: report.cancelled,
        results: report
            .results
            .into_iter()
            .map(|r| {
                let custom = r
                    .rule
                    .check
                    .as_ref()
                    .is_ok_and(|c| c.custom_code().is_some());
                let sample = r
                    .outcome
                    .sample
                    .map(|s| sample_dto(s, notes.get(&r.rule.asset), custom));
                QualityRunResultDto {
                    rule_name: r.rule.name.clone(),
                    result: QualityResultDto {
                        run_id: report.run_id,
                        rule_id: r.rule.id.clone(),
                        asset: r.rule.asset.clone(),
                        kind: r.rule.kind(),
                        severity: r.rule.severity.token().into(),
                        status: r.outcome.status.token().into(),
                        checked: to_i64(r.outcome.checked),
                        failed: to_i64(r.outcome.failed),
                        observed: r.outcome.observed,
                        message: r.outcome.message,
                        at: r.at,
                        duration_ms: i64::try_from(r.outcome.duration_ms).unwrap_or(i64::MAX),
                    },
                    sample,
                }
            })
            .collect(),
    })
}

/// Asks a running check to stop after the rule it is on.
pub fn quality_cancel() {
    if RUNNING.load(Ordering::SeqCst) {
        CANCEL.store(true, Ordering::SeqCst);
    }
}

/// One scorecard per table with enabled rules.
pub fn quality_scorecards() -> Result<Vec<QualityScorecardDto>> {
    with_project(|p| {
        let rules = QualityFiles::new(p.root()).rules()?;
        let latest = store::latest(p.database())?;
        Ok(store::scorecards(&rules, &latest)
            .into_iter()
            .map(|c| QualityScorecardDto {
                name: name_from_key(&c.asset).to_string(),
                asset: c.asset,
                rules: c.rules,
                passed: c.passed,
                warnings: c.warnings,
                failed: c.failed,
                errors: c.errors,
                skipped: c.skipped,
                not_run: c.not_run,
                score: c.score,
                last_run_at: c.last_run_at,
            })
            .collect())
    })
}

/// The last `limit` runs (1 to 500) that checked `asset`, or any table,
/// oldest first.
pub fn quality_trend(asset: Option<String>, limit: u32) -> Result<Vec<QualityTrendPointDto>> {
    with_project(|p| {
        Ok(
            store::trend(p.database(), asset.as_deref(), limit.clamp(1, 500))?
                .into_iter()
                .map(|t| QualityTrendPointDto {
                    run_id: t.run_id,
                    at: t.at,
                    passed: t.passed,
                    warnings: t.warnings,
                    failed: t.failed,
                    errors: t.errors,
                })
                .collect(),
        )
    })
}

/// A rule's last `limit` results (1 to 500), newest first.
pub fn quality_history(rule_id: String, limit: u32) -> Result<Vec<QualityResultDto>> {
    with_project(|p| {
        Ok(
            store::rule_history(p.database(), &rule_id, limit.clamp(1, 500))?
                .into_iter()
                .map(result_dto)
                .collect(),
        )
    })
}
