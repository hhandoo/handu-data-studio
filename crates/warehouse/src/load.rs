//! Loads into managed tables: replace, append, incremental by watermark,
//! merge by key, and slowly changing dimensions (type 2).
//!
//! Every load runs in one transaction with the source exposed as a
//! temporary view. If anything fails (a bad file, a duplicate key, a type
//! mismatch, a cancel) the transaction rolls back and the table is exactly
//! as it was. Each successful run is recorded in `_hds.loads`.

use crate::error::{WarehouseError, WarehouseResult};
use crate::warehouse::{
    ColumnInfo, ObjectKind, Warehouse, check_local_location, check_user_schema, columns_of,
    in_transaction, lit, qualified, single_query, validate_object_name,
};
use duckdb::{Connection, params};
use hds_file_engine::analytics::collect;
use hds_file_engine::sql_refs::{SqlDialect, read_refs};
use hds_file_engine::sql_text::quote_ident;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Temporary view holding the source of the running load.
const SRC: &str = "_hds_load_src";
/// SCD2 bookkeeping columns.
pub const VALID_FROM: &str = "valid_from";
pub const VALID_TO: &str = "valid_to";
pub const IS_CURRENT: &str = "is_current";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileFormat {
    Parquet,
    Csv,
    Json,
}

impl FileFormat {
    /// Guess from the file extension.
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = path.rsplit('.').next()?.to_ascii_lowercase();
        match ext.as_str() {
            "parquet" | "pq" => Some(Self::Parquet),
            "csv" | "tsv" | "txt" => Some(Self::Csv),
            "json" | "jsonl" | "ndjson" => Some(Self::Json),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Parquet => "parquet",
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }

    pub(crate) fn reader(self, location: &str, hive: bool) -> String {
        let f = match self {
            Self::Parquet => "read_parquet",
            Self::Csv => "read_csv_auto",
            Self::Json => "read_json_auto",
        };
        if hive {
            format!("{f}({}, hive_partitioning = true)", lit(location))
        } else {
            format!("{f}({})", lit(location))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoadSource {
    /// A local file or glob.
    File { path: String, format: FileFormat },
    /// One query over the warehouse (or over files via `read_parquet`, …).
    Query { sql: String },
}

impl LoadSource {
    fn select(&self, conn: &Connection) -> WarehouseResult<String> {
        match self {
            LoadSource::File { path, format } => {
                check_local_location(conn, path.trim())?;
                Ok(format!(
                    "SELECT * FROM {}",
                    format.reader(path.trim(), false)
                ))
            }
            LoadSource::Query { sql } => single_query(sql),
        }
    }

    fn describe(&self) -> String {
        match self {
            LoadSource::File { path, format } => format!("{} file {path}", format.label()),
            LoadSource::Query { sql } => describe_query(sql),
        }
    }
}

/// `query reading "main"."orders", file 'a.csv'` for a query whose text
/// says what it reads; `query` when the text could not be read. The SQL
/// itself is not kept.
fn describe_query(sql: &str) -> String {
    let refs = read_refs(sql, SqlDialect::Duckdb);
    if !refs.complete() {
        return "query".into();
    }
    let mut items: Vec<String> = refs
        .reads()
        .iter()
        .map(|r| {
            r.parts
                .iter()
                .map(|p| quote_ident(p))
                .collect::<Vec<_>>()
                .join(".")
        })
        .collect();
    items.extend(refs.files_read().iter().map(|f| format!("file {}", lit(f))));
    if items.is_empty() {
        "query reading nothing".into()
    } else {
        format!("query reading {}", items.join(", "))
    }
}

/// Something a load read, as its history entry records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadInput {
    /// A local file or glob.
    File(String),
    /// A table or view of the warehouse, as the query named it (one to
    /// three parts).
    Relation(Vec<String>),
}

impl LoadRecord {
    /// The schema and name of the loaded table.
    pub fn target_parts(&self) -> Option<(String, String)> {
        match parse_quoted_list(&self.target)?.as_slice() {
            [Token::Ident(parts)] if parts.len() == 2 => Some((parts[0].clone(), parts[1].clone())),
            _ => None,
        }
    }

    /// What the load read, or `None` when its history entry does not say
    /// (a query whose text could not be read, or one recorded before
    /// queries were described).
    pub fn inputs(&self) -> Option<Vec<LoadInput>> {
        let s = self.source.as_str();
        if let Some(rest) = s.strip_prefix("query reading ") {
            if rest == "nothing" {
                return Some(Vec::new());
            }
            return parse_quoted_list(rest).map(|tokens| {
                tokens
                    .into_iter()
                    .map(|t| match t {
                        Token::Ident(parts) => LoadInput::Relation(parts),
                        Token::File(p) => LoadInput::File(p),
                    })
                    .collect()
            });
        }
        for f in [FileFormat::Parquet, FileFormat::Csv, FileFormat::Json] {
            if let Some(path) = s.strip_prefix(&format!("{} file ", f.label())) {
                return Some(vec![LoadInput::File(path.to_string())]);
            }
        }
        None
    }
}

enum Token {
    Ident(Vec<String>),
    File(String),
}

/// Reads `"a"."b", file 'x', "c"` as written by `describe_query` and
/// `qualified`. `None` for anything else.
fn parse_quoted_list(s: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    let quoted = |i: &mut usize, q: char| -> Option<String> {
        if chars.get(*i) != Some(&q) {
            return None;
        }
        *i += 1;
        let mut v = String::new();
        loop {
            match chars.get(*i)? {
                c if *c == q => {
                    if chars.get(*i + 1) == Some(&q) {
                        v.push(q);
                        *i += 2;
                    } else {
                        *i += 1;
                        return Some(v);
                    }
                }
                c => {
                    v.push(*c);
                    *i += 1;
                }
            }
        }
    };
    loop {
        if chars[i..].starts_with(&['f', 'i', 'l', 'e', ' ']) {
            i += 5;
            out.push(Token::File(quoted(&mut i, '\'')?));
        } else {
            let mut parts = vec![quoted(&mut i, '"')?];
            while chars.get(i) == Some(&'.') {
                i += 1;
                parts.push(quoted(&mut i, '"')?);
            }
            out.push(Token::Ident(parts));
        }
        if i == chars.len() {
            return Some(out);
        }
        if chars[i..].starts_with(&[',', ' ']) {
            i += 2;
        } else {
            return None;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoadMode {
    /// Replace the table's contents (and columns) with the source.
    Replace,
    /// Add every source row.
    Append,
    /// Add only source rows whose watermark column is greater than the
    /// table's current maximum. Rows with a NULL watermark are skipped.
    Incremental { watermark: String },
    /// Update rows whose key matches, insert the rest. With
    /// `delete_missing`, rows whose key is absent from the source are
    /// deleted (a full sync).
    Merge {
        keys: Vec<String>,
        delete_missing: bool,
    },
}

impl LoadMode {
    fn label(&self) -> &'static str {
        match self {
            LoadMode::Replace => "replace",
            LoadMode::Append => "append",
            LoadMode::Incremental { .. } => "incremental",
            LoadMode::Merge { .. } => "merge",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadRequest {
    pub schema: String,
    pub table: String,
    pub source: LoadSource,
    pub mode: LoadMode,
    /// Create the table from the source if it does not exist.
    pub create_if_missing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadReport {
    pub created: bool,
    pub rows_inserted: i64,
    pub rows_updated: i64,
    pub rows_deleted: i64,
    /// Incremental loads: the table's maximum watermark before and after.
    pub watermark_before: Option<String>,
    pub watermark_after: Option<String>,
    pub elapsed_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scd2Request {
    pub schema: String,
    pub table: String,
    pub source: LoadSource,
    /// Business key columns; must be unique and non-null in the source.
    pub keys: Vec<String>,
    /// Columns whose change opens a new version. Empty: every non-key
    /// source column.
    pub tracked: Vec<String>,
    /// Close the current version of keys missing from the source.
    pub close_missing: bool,
    /// Effective time of this run (a DuckDB timestamp such as
    /// `2026-12-01 00:00:00`). `None`: now.
    pub as_of: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scd2Report {
    pub created: bool,
    /// Keys seen for the first time.
    pub inserted: i64,
    /// Keys whose tracked columns changed: old version closed, new opened.
    pub versioned: i64,
    /// Keys closed because they were missing from the source.
    pub closed: i64,
    pub unchanged: i64,
    pub as_of: String,
    pub elapsed_ms: i64,
}

/// One entry of the load history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadRecord {
    pub id: i64,
    pub at: String,
    pub target: String,
    pub operation: String,
    pub source: String,
    pub rows_inserted: i64,
    pub rows_updated: i64,
    pub rows_deleted: i64,
    pub watermark: Option<String>,
    pub elapsed_ms: i64,
}

impl Warehouse {
    pub fn load(&self, req: &LoadRequest) -> WarehouseResult<LoadReport> {
        let started = Instant::now();
        validate_object_name("table", &req.table)?;
        check_user_schema(&req.schema)?;
        let conn = self.writable()?;
        let select = req.source.select(conn)?;
        let exists = match self.kind_of(&req.schema, &req.table)? {
            Some(ObjectKind::Table) => true,
            Some(_) => {
                return Err(WarehouseError::Invalid(format!(
                    "{} is a view; loads write to managed tables only",
                    qualified(&req.schema, &req.table)
                )));
            }
            None if req.create_if_missing => false,
            None => return Err(WarehouseError::NotFound(qualified(&req.schema, &req.table))),
        };
        if !exists && !self.schema_exists(&req.schema)? {
            return Err(WarehouseError::NotFound(format!("schema {:?}", req.schema)));
        }
        let target = qualified(&req.schema, &req.table);
        let mut report = in_transaction(conn, |c| {
            c.execute_batch(&format!("CREATE OR REPLACE TEMP VIEW {SRC} AS {select}"))?;
            let src_cols = source_columns(c)?;
            let report = if exists {
                let tgt_cols = columns_of(c, &req.schema, &req.table)?;
                load_existing(c, &target, &req.mode, &src_cols, &tgt_cols)?
            } else {
                if let LoadMode::Incremental { watermark } = &req.mode {
                    require_columns(&src_cols, std::slice::from_ref(watermark), "source")?;
                }
                if let LoadMode::Merge { keys, .. } = &req.mode {
                    require_columns(&src_cols, keys, "source")?;
                    check_unique_keys(c, keys)?;
                }
                let n =
                    c.execute(&format!("CREATE TABLE {target} AS SELECT * FROM {SRC}"), [])? as i64;
                let watermark_after = match &req.mode {
                    LoadMode::Incremental { watermark } => max_of(c, &target, watermark)?,
                    _ => None,
                };
                LoadReport {
                    created: true,
                    rows_inserted: n,
                    watermark_after,
                    ..Default::default()
                }
            };
            c.execute_batch(&format!("DROP VIEW {SRC}"))?;
            record(
                c,
                &target,
                req.mode.label(),
                &req.source.describe(),
                (
                    report.rows_inserted,
                    report.rows_updated,
                    report.rows_deleted,
                ),
                report.watermark_after.as_deref(),
                started.elapsed().as_millis() as i64,
            )?;
            Ok(report)
        });
        drop_source_view(conn);
        if let Ok(r) = report.as_mut() {
            r.elapsed_ms = started.elapsed().as_millis() as i64;
        }
        report
    }

    /// Maintain a type-2 slowly changing dimension: every change to a
    /// tracked column closes the current version (`valid_to`,
    /// `is_current = false`) and opens a new one.
    pub fn scd2(&self, req: &Scd2Request) -> WarehouseResult<Scd2Report> {
        let started = Instant::now();
        validate_object_name("table", &req.table)?;
        check_user_schema(&req.schema)?;
        if req.keys.is_empty() {
            return Err(WarehouseError::Invalid(
                "choose at least one key column".into(),
            ));
        }
        let conn = self.writable()?;
        let select = req.source.select(conn)?;
        let exists = match self.kind_of(&req.schema, &req.table)? {
            Some(ObjectKind::Table) => true,
            Some(_) => {
                return Err(WarehouseError::Invalid(
                    "an SCD2 target must be a managed table".into(),
                ));
            }
            None => false,
        };
        if !exists && !self.schema_exists(&req.schema)? {
            return Err(WarehouseError::NotFound(format!("schema {:?}", req.schema)));
        }
        let target = qualified(&req.schema, &req.table);
        let mut report = in_transaction(conn, |c| {
            let as_of = resolve_as_of(c, req.as_of.as_deref())?;
            let ts = format!("CAST({} AS TIMESTAMP)", lit(&as_of));
            c.execute_batch(&format!("CREATE OR REPLACE TEMP VIEW {SRC} AS {select}"))?;
            let src_cols = source_columns(c)?;
            for reserved in [VALID_FROM, VALID_TO, IS_CURRENT] {
                if src_cols
                    .iter()
                    .any(|s| s.name.eq_ignore_ascii_case(reserved))
                {
                    return Err(WarehouseError::Invalid(format!(
                        "the source has a column named {reserved:?}, which SCD2 maintains itself; rename it in the source query"
                    )));
                }
            }
            require_columns(&src_cols, &req.keys, "source")?;
            check_unique_keys(c, &req.keys)?;
            let tracked: Vec<String> = if req.tracked.is_empty() {
                src_cols
                    .iter()
                    .filter(|s| !req.keys.iter().any(|k| k.eq_ignore_ascii_case(&s.name)))
                    .map(|s| s.name.clone())
                    .collect()
            } else {
                require_columns(&src_cols, &req.tracked, "source")?;
                req.tracked.clone()
            };
            let versioned_cols = format!(
                "{ts} AS {VALID_FROM}, CAST(NULL AS TIMESTAMP) AS {VALID_TO}, true AS {IS_CURRENT}"
            );
            let report = if !exists {
                let n = c.execute(
                    &format!("CREATE TABLE {target} AS SELECT *, {versioned_cols} FROM {SRC}"),
                    [],
                )? as i64;
                Scd2Report {
                    created: true,
                    inserted: n,
                    ..Default::default()
                }
            } else {
                let tgt_cols = columns_of(c, &req.schema, &req.table)?;
                let needed: Vec<String> = [VALID_FROM, VALID_TO, IS_CURRENT]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                require_columns(&tgt_cols, &needed, "table")?;
                require_columns(&tgt_cols, &req.keys, "table")?;
                require_columns(&tgt_cols, &tracked, "table")?;
                let latest: Option<bool> = c.query_row(
                    &format!("SELECT max({VALID_FROM}) > {ts} FROM {target}"),
                    [],
                    |r| r.get(0),
                )?;
                if latest == Some(true) {
                    return Err(WarehouseError::Invalid(format!(
                        "{as_of} is earlier than the latest version in the table; SCD2 runs must move forward in time"
                    )));
                }
                let key_match = |l: &str, r: &str| {
                    req.keys
                        .iter()
                        .map(|k| format!("{l}.{q} = {r}.{q}", q = quote_ident(k)))
                        .collect::<Vec<_>>()
                        .join(" AND ")
                };
                let differs = if tracked.is_empty() {
                    "false".to_string()
                } else {
                    tracked
                        .iter()
                        .map(|k| format!("s.{q} IS DISTINCT FROM t.{q}", q = quote_ident(k)))
                        .collect::<Vec<_>>()
                        .join(" OR ")
                };
                let key_list = req
                    .keys
                    .iter()
                    .map(|k| format!("s.{}", quote_ident(k)))
                    .collect::<Vec<_>>()
                    .join(", ");
                c.execute_batch(&format!(
                    "CREATE OR REPLACE TEMP TABLE _hds_scd_changed AS SELECT {key_list} FROM {SRC} s \
                     JOIN {target} t ON {m} AND t.{IS_CURRENT} WHERE {differs};
                     CREATE OR REPLACE TEMP TABLE _hds_scd_new AS SELECT {key_list} FROM {SRC} s \
                     WHERE NOT EXISTS (SELECT 1 FROM {target} t WHERE {m} AND t.{IS_CURRENT});",
                    m = key_match("s", "t"),
                ))?;
                let versioned = c.execute(
                    &format!(
                        "UPDATE {target} AS t SET {VALID_TO} = {ts}, {IS_CURRENT} = false WHERE t.{IS_CURRENT} \
                         AND EXISTS (SELECT 1 FROM _hds_scd_changed s WHERE {m})",
                        m = key_match("s", "t")
                    ),
                    [],
                )? as i64;
                let closed = if req.close_missing {
                    c.execute(
                        &format!(
                            "UPDATE {target} AS t SET {VALID_TO} = {ts}, {IS_CURRENT} = false WHERE t.{IS_CURRENT} \
                             AND NOT EXISTS (SELECT 1 FROM {SRC} s WHERE {m})",
                            m = key_match("s", "t")
                        ),
                        [],
                    )? as i64
                } else {
                    0
                };
                let inserted = c.query_row("SELECT count(*) FROM _hds_scd_new", [], |r| {
                    r.get::<_, i64>(0)
                })?;
                c.execute(
                    &format!(
                        "INSERT INTO {target} BY NAME SELECT s.*, {versioned_cols} FROM {SRC} s \
                         WHERE EXISTS (SELECT 1 FROM _hds_scd_changed x WHERE {a}) \
                         OR EXISTS (SELECT 1 FROM _hds_scd_new x WHERE {a})",
                        a = key_match("x", "s")
                    ),
                    [],
                )?;
                let total = c.query_row(&format!("SELECT count(*) FROM {SRC}"), [], |r| {
                    r.get::<_, i64>(0)
                })?;
                c.execute_batch("DROP TABLE _hds_scd_changed; DROP TABLE _hds_scd_new;")?;
                Scd2Report {
                    created: false,
                    inserted,
                    versioned,
                    closed,
                    unchanged: total - inserted - versioned,
                    ..Default::default()
                }
            };
            c.execute_batch(&format!("DROP VIEW {SRC}"))?;
            record(
                c,
                &target,
                "scd2",
                &req.source.describe(),
                (
                    report.inserted + report.versioned,
                    report.versioned + report.closed,
                    0,
                ),
                Some(&as_of),
                started.elapsed().as_millis() as i64,
            )?;
            Ok(Scd2Report { as_of, ..report })
        });
        drop_source_view(conn);
        if let Ok(r) = report.as_mut() {
            r.elapsed_ms = started.elapsed().as_millis() as i64;
        }
        report
    }

    /// Most recent loads first.
    pub fn load_history(&self, limit: usize) -> WarehouseResult<Vec<LoadRecord>> {
        let conn = self.conn()?;
        let has = conn.query_row(
            "SELECT count(*) FROM duckdb_tables() WHERE database_name = current_database() \
             AND schema_name = '_hds' AND table_name = 'loads'",
            [],
            |r| r.get::<_, i64>(0),
        )?;
        if has == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT id, CAST(loaded_at AS VARCHAR), target, operation, source, rows_inserted, rows_updated, rows_deleted, \
             watermark, elapsed_ms FROM _hds.loads ORDER BY id DESC LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(LoadRecord {
                id: r.get(0)?,
                at: r.get(1)?,
                target: r.get(2)?,
                operation: r.get(3)?,
                source: r.get(4)?,
                rows_inserted: r.get(5)?,
                rows_updated: r.get(6)?,
                rows_deleted: r.get(7)?,
                watermark: r.get(8)?,
                elapsed_ms: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn schema_exists(&self, schema: &str) -> WarehouseResult<bool> {
        Ok(self
            .schemas()?
            .iter()
            .any(|s| s.eq_ignore_ascii_case(schema)))
    }
}

fn load_existing(
    c: &Connection,
    target: &str,
    mode: &LoadMode,
    src: &[ColumnInfo],
    tgt: &[ColumnInfo],
) -> WarehouseResult<LoadReport> {
    if !matches!(mode, LoadMode::Replace) {
        let names: Vec<String> = src.iter().map(|s| s.name.clone()).collect();
        require_columns(tgt, &names, "table").map_err(|e| {
            WarehouseError::Invalid(format!("{e}. Use Replace to change the table's columns"))
        })?;
    }
    match mode {
        LoadMode::Replace => {
            let deleted = c.query_row(&format!("SELECT count(*) FROM {target}"), [], |r| {
                r.get::<_, i64>(0)
            })?;
            let n = c.execute(
                &format!("CREATE OR REPLACE TABLE {target} AS SELECT * FROM {SRC}"),
                [],
            )? as i64;
            Ok(LoadReport {
                rows_inserted: n,
                rows_deleted: deleted,
                ..Default::default()
            })
        }
        LoadMode::Append => {
            let n = c.execute(
                &format!("INSERT INTO {target} BY NAME SELECT * FROM {SRC}"),
                [],
            )? as i64;
            Ok(LoadReport {
                rows_inserted: n,
                ..Default::default()
            })
        }
        LoadMode::Incremental { watermark } => {
            require_columns(src, std::slice::from_ref(watermark), "source")?;
            let w = quote_ident(watermark);
            let before = max_of(c, target, watermark)?;
            c.execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE _hds_wm AS SELECT max({w}) AS w FROM {target}"
            ))?;
            let n = c.execute(
                &format!(
                    "INSERT INTO {target} BY NAME SELECT * FROM {SRC} \
                     WHERE {w} IS NOT NULL AND ((SELECT w FROM _hds_wm) IS NULL OR {w} > (SELECT w FROM _hds_wm))"
                ),
                [],
            )? as i64;
            c.execute_batch("DROP TABLE _hds_wm")?;
            Ok(LoadReport {
                rows_inserted: n,
                watermark_before: before,
                watermark_after: max_of(c, target, watermark)?,
                ..Default::default()
            })
        }
        LoadMode::Merge {
            keys,
            delete_missing,
        } => {
            if keys.is_empty() {
                return Err(WarehouseError::Invalid(
                    "choose at least one key column".into(),
                ));
            }
            require_columns(src, keys, "source")?;
            check_unique_keys(c, keys)?;
            let m = keys
                .iter()
                .map(|k| format!("t.{q} = s.{q}", q = quote_ident(k)))
                .collect::<Vec<_>>()
                .join(" AND ");
            let sets: Vec<String> = src
                .iter()
                .filter(|s| !keys.iter().any(|k| k.eq_ignore_ascii_case(&s.name)))
                .map(|s| format!("{q} = s.{q}", q = quote_ident(&s.name)))
                .collect();
            let updated = if sets.is_empty() {
                c.query_row(
                    &format!("SELECT count(*) FROM {target} t WHERE EXISTS (SELECT 1 FROM {SRC} s WHERE {m})"),
                    [],
                    |r| r.get::<_, i64>(0),
                )?
            } else {
                c.execute(
                    &format!(
                        "UPDATE {target} AS t SET {} FROM {SRC} s WHERE {m}",
                        sets.join(", ")
                    ),
                    [],
                )? as i64
            };
            let inserted = c.execute(
                &format!(
                    "INSERT INTO {target} BY NAME SELECT * FROM {SRC} s \
                     WHERE NOT EXISTS (SELECT 1 FROM {target} t WHERE {m})"
                ),
                [],
            )? as i64;
            let deleted = if *delete_missing {
                c.execute(
                    &format!("DELETE FROM {target} AS t WHERE NOT EXISTS (SELECT 1 FROM {SRC} s WHERE {m})"),
                    [],
                )? as i64
            } else {
                0
            };
            Ok(LoadReport {
                rows_inserted: inserted,
                rows_updated: updated,
                rows_deleted: deleted,
                ..Default::default()
            })
        }
    }
}

fn source_columns(c: &Connection) -> WarehouseResult<Vec<ColumnInfo>> {
    let (rows, _) = collect(c, &format!("SELECT * FROM {SRC} LIMIT 0"), 1)?;
    Ok(rows
        .columns
        .into_iter()
        .map(|c| ColumnInfo {
            name: c.name,
            data_type: c.data_type,
            nullable: true,
        })
        .collect())
}

fn require_columns(have: &[ColumnInfo], want: &[String], side: &str) -> WarehouseResult<()> {
    let missing: Vec<&str> = want
        .iter()
        .filter(|w| !have.iter().any(|h| h.name.eq_ignore_ascii_case(w)))
        .map(String::as_str)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(WarehouseError::Invalid(format!(
            "the {side} has no column {}",
            missing.join(", ")
        )))
    }
}

/// Merge and SCD2 keys must identify one source row each.
fn check_unique_keys(c: &Connection, keys: &[String]) -> WarehouseResult<()> {
    let cols = keys.iter().map(|k| quote_ident(k)).collect::<Vec<_>>();
    let nulls = c.query_row(
        &format!(
            "SELECT count(*) FROM {SRC} WHERE {}",
            cols.iter()
                .map(|k| format!("{k} IS NULL"))
                .collect::<Vec<_>>()
                .join(" OR ")
        ),
        [],
        |r| r.get::<_, i64>(0),
    )?;
    if nulls > 0 {
        return Err(WarehouseError::Invalid(format!(
            "{nulls} source row(s) have an empty key ({}); keys must not be NULL",
            keys.join(", ")
        )));
    }
    let dups = c.query_row(
        &format!(
            "SELECT count(*) FROM (SELECT {k} FROM {SRC} GROUP BY {k} HAVING count(*) > 1)",
            k = cols.join(", ")
        ),
        [],
        |r| r.get::<_, i64>(0),
    )?;
    if dups > 0 {
        return Err(WarehouseError::Invalid(format!(
            "{dups} key value(s) appear more than once in the source ({}); each key must identify one row",
            keys.join(", ")
        )));
    }
    Ok(())
}

fn max_of(c: &Connection, target: &str, column: &str) -> WarehouseResult<Option<String>> {
    Ok(c.query_row(
        &format!(
            "SELECT CAST(max({}) AS VARCHAR) FROM {target}",
            quote_ident(column)
        ),
        [],
        |r| r.get(0),
    )?)
}

fn resolve_as_of(c: &Connection, as_of: Option<&str>) -> WarehouseResult<String> {
    match as_of.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(c.query_row(
            "SELECT CAST(CAST(now() AS TIMESTAMP) AS VARCHAR)",
            [],
            |r| r.get(0),
        )?),
        Some(text) => {
            let parsed: Option<String> = c.query_row(
                &format!(
                    "SELECT CAST(TRY_CAST({} AS TIMESTAMP) AS VARCHAR)",
                    lit(text)
                ),
                [],
                |r| r.get(0),
            )?;
            parsed.ok_or_else(|| {
                WarehouseError::Invalid(format!("{text:?} is not a date or timestamp"))
            })
        }
    }
}

fn record(
    c: &Connection,
    target: &str,
    operation: &str,
    source: &str,
    (ins, upd, del): (i64, i64, i64),
    watermark: Option<&str>,
    elapsed_ms: i64,
) -> WarehouseResult<()> {
    c.execute(
        "INSERT INTO _hds.loads VALUES (nextval('_hds.load_seq'), now()::TIMESTAMP, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![target, operation, source, ins, upd, del, watermark, elapsed_ms],
    )?;
    Ok(())
}

/// Drop the session-temporary objects of a run. A rolled-back transaction
/// already removed those created in it, so this is a no-op in practice; a
/// failure here cannot affect stored data (temporary objects live only in
/// this connection), so its result is deliberately not reported.
fn drop_source_view(c: &Connection) {
    let _ = c.execute_batch(&format!(
        "DROP VIEW IF EXISTS {SRC}; DROP TABLE IF EXISTS _hds_wm; \
         DROP TABLE IF EXISTS _hds_scd_changed; DROP TABLE IF EXISTS _hds_scd_new;"
    ));
}
