//! Tabular datasets (CSV, TSV, Parquet, JSON, JSON Lines) backed by DuckDB.
//!
//! Opening a dataset creates a DuckDB *view* over the file; nothing is copied.
//! Every page request is a bounded query (`LIMIT/OFFSET` with optional sort
//! and filters). Parquet pages read only the needed row groups and columns;
//! CSV/JSON pages are re-scanned by DuckDB's parallel reader, which keeps
//! memory flat at the cost of rescanning (see docs/architecture/data-explorer.md).

use crate::analytics::{InterruptHandle, collect, open_engine};
use crate::cells::{ColumnMeta, RowSet};
use crate::error::{FileEngineError, FileEngineResult};
use crate::export::{ExportFormat, ExportOptions, ExportOutcome, copy_select};
use crate::format::{FileKind, detect};
use crate::sql_text::{quote_ident, quote_literal};
use duckdb::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const VIEW: &str = "dataset";
pub const MAX_PAGE_SIZE: u32 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetInfo {
    pub path: String,
    pub kind: FileKind,
    pub columns: Vec<ColumnMeta>,
    pub row_count: u64,
    pub size_bytes: u64,
    /// The SQL expression that reads this file, for use in the SQL editor.
    pub source_sql: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Contains,
    Equals,
    NotEquals,
    GreaterThan,
    LessThan,
    IsNull,
    IsNotNull,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnFilter {
    pub column: String,
    pub op: FilterOp,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortKey {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRequest {
    pub offset: u64,
    pub limit: u32,
    pub sort: Vec<SortKey>,
    pub filters: Vec<ColumnFilter>,
    /// Case-insensitive search across all columns.
    pub search: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub offset: u64,
    pub rows: RowSet,
    /// Rows matching the current filters (equals `row_count` when unfiltered).
    pub matching_rows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnProfile {
    pub name: String,
    pub data_type: String,
    pub min: Option<String>,
    pub max: Option<String>,
    pub approx_distinct: Option<u64>,
    pub mean: Option<String>,
    pub std_dev: Option<String>,
    pub q25: Option<String>,
    pub median: Option<String>,
    pub q75: Option<String>,
    pub count: u64,
    pub null_percentage: f64,
}

pub struct TabularDataset {
    conn: Connection,
    info: DatasetInfo,
    /// Set for a confined session (a DuckDB file's table or view): the only
    /// folder its DuckDB may write to, used for exports.
    scratch: Option<tempfile::TempDir>,
}

/// DuckDB table function expression that reads `path` as `kind`.
///
/// `path` must be a regular file (links are followed). A FIFO, a device or a
/// link to one (for example from a shared project's recipe that names its
/// format, so [`detect`] is skipped) is refused here, before DuckDB would
/// block for ever reading it (F62).
pub fn reader_sql(path: &Path, kind: FileKind) -> FileEngineResult<String> {
    crate::format::check_local_path(path)?;
    hds_core::fs_guard::open_regular(path).map_err(|e| FileEngineError::io(path, e))?;
    let lit = quote_literal(&path.display().to_string());
    Ok(match kind {
        FileKind::Csv => format!("read_csv_auto({lit})"),
        FileKind::Tsv => format!("read_csv_auto({lit}, delim = '\\t')"),
        FileKind::Parquet => format!("read_parquet({lit})"),
        FileKind::Json => format!("read_json_auto({lit})"),
        FileKind::JsonLines => format!("read_json_auto({lit}, format = 'newline_delimited')"),
        other => {
            return Err(FileEngineError::NotTabular {
                kind: other.label().to_string(),
            });
        }
    })
}

impl TabularDataset {
    /// Open a file. The kind is detected unless given.
    pub fn open(path: &Path, kind: Option<FileKind>) -> FileEngineResult<Self> {
        let detection = detect(path)?;
        let kind = kind.unwrap_or(detection.kind);
        let source_sql = reader_sql(path, kind)?;
        let conn = open_engine()?;
        Self::from_source(
            conn,
            None,
            source_sql,
            path.display().to_string(),
            kind,
            detection.size_bytes,
        )
    }

    /// Open one table or view of a DuckDB database file, attached read-only.
    /// The file is never modified (DuckDB refuses writes to a read-only attach).
    pub fn open_duckdb_table(db_path: &Path, schema: &str, table: &str) -> FileEngineResult<Self> {
        let detection = detect(db_path)?;
        if detection.kind != FileKind::DuckDb {
            return Err(FileEngineError::Unsupported(format!(
                "{} is not a DuckDB database",
                db_path.display()
            )));
        }
        let (conn, scratch) = crate::database::attach_duckdb_read_only(db_path)?;
        let source_sql = format!(
            "{}.{}.{}",
            crate::database::DUCKDB_ALIAS,
            quote_ident(schema),
            quote_ident(table)
        );
        // A view of the file is SQL from its author: checked before DuckDB
        // binds it (see `crate::sql_guard`).
        crate::sql_guard::check(&conn, &format!("SELECT * FROM {source_sql}"))?;
        Self::from_source(
            conn,
            Some(scratch),
            source_sql,
            format!("{} › {}.{}", db_path.display(), schema, table),
            FileKind::DuckDb,
            detection.size_bytes,
        )
    }

    fn from_source(
        conn: Connection,
        scratch: Option<tempfile::TempDir>,
        source_sql: String,
        display_path: String,
        kind: FileKind,
        size_bytes: u64,
    ) -> FileEngineResult<Self> {
        conn.execute_batch(&format!("CREATE VIEW {VIEW} AS SELECT * FROM {source_sql}"))?;
        let (schema_rows, _) = collect(&conn, &format!("DESCRIBE {VIEW}"), usize::MAX)?;
        let columns = schema_rows
            .rows
            .iter()
            .map(|r| ColumnMeta {
                name: r.first().cloned().flatten().unwrap_or_default(),
                data_type: r.get(1).cloned().flatten().unwrap_or_default(),
            })
            .collect();
        let row_count: i64 =
            conn.query_row(&format!("SELECT count(*) FROM {VIEW}"), [], |r| r.get(0))?;
        Ok(Self {
            conn,
            scratch,
            info: DatasetInfo {
                path: display_path,
                kind,
                columns,
                row_count: row_count.max(0) as u64,
                size_bytes,
                source_sql,
            },
        })
    }

    pub fn info(&self) -> &DatasetInfo {
        &self.info
    }

    pub fn path(&self) -> PathBuf {
        PathBuf::from(&self.info.path)
    }

    pub fn interrupt_handle(&self) -> Arc<InterruptHandle> {
        Arc::new(InterruptHandle::new(self.conn.interrupt_handle()))
    }

    fn check_column(&self, name: &str) -> FileEngineResult<String> {
        if self.info.columns.iter().any(|c| c.name == name) {
            Ok(quote_ident(name))
        } else {
            Err(FileEngineError::UnknownColumn(name.to_string()))
        }
    }

    fn where_clause(&self, req: &PageRequest) -> FileEngineResult<String> {
        let mut preds = Vec::new();
        for f in &req.filters {
            let col = self.check_column(&f.column)?;
            let v = quote_literal(&f.value);
            preds.push(match f.op {
                FilterOp::Contains => format!("CAST({col} AS VARCHAR) ILIKE '%' || {v} || '%'"),
                FilterOp::Equals => format!("CAST({col} AS VARCHAR) = {v}"),
                FilterOp::NotEquals => format!("CAST({col} AS VARCHAR) IS DISTINCT FROM {v}"),
                // TRY_CAST to the column's own type gives typed comparisons
                // (numbers numerically, dates chronologically).
                FilterOp::GreaterThan => {
                    format!("{col} > TRY_CAST({v} AS {})", self.type_of(&f.column))
                }
                FilterOp::LessThan => {
                    format!("{col} < TRY_CAST({v} AS {})", self.type_of(&f.column))
                }
                FilterOp::IsNull => format!("{col} IS NULL"),
                FilterOp::IsNotNull => format!("{col} IS NOT NULL"),
            });
        }
        if let Some(term) = req.search.as_deref().filter(|s| !s.trim().is_empty()) {
            let cols: Vec<String> = self
                .info
                .columns
                .iter()
                .map(|c| format!("COALESCE(CAST({} AS VARCHAR), '')", quote_ident(&c.name)))
                .collect();
            if !cols.is_empty() {
                preds.push(format!(
                    "concat_ws(chr(31), {}) ILIKE '%' || {} || '%'",
                    cols.join(", "),
                    quote_literal(term.trim())
                ));
            }
        }
        Ok(if preds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", preds.join(" AND "))
        })
    }

    fn type_of(&self, column: &str) -> String {
        self.info
            .columns
            .iter()
            .find(|c| c.name == column)
            .map(|c| c.data_type.clone())
            .filter(|t| {
                t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "(), _".contains(c))
            })
            .unwrap_or_else(|| "VARCHAR".into())
    }

    fn order_clause(&self, req: &PageRequest) -> FileEngineResult<String> {
        let mut order = Vec::new();
        for s in &req.sort {
            order.push(format!(
                "{} {} NULLS LAST",
                self.check_column(&s.column)?,
                if s.descending { "DESC" } else { "ASC" }
            ));
        }
        Ok(if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", order.join(", "))
        })
    }

    /// Fetch one page.
    pub fn page(&self, req: &PageRequest) -> FileEngineResult<Page> {
        let limit = req.limit.clamp(1, MAX_PAGE_SIZE);
        let where_sql = self.where_clause(req)?;
        let order_sql = self.order_clause(req)?;
        let sql = format!(
            "SELECT * FROM {VIEW}{where_sql}{order_sql} LIMIT {limit} OFFSET {}",
            req.offset
        );
        let (rows, _) = collect(&self.conn, &sql, limit as usize)?;
        let matching_rows = if where_sql.is_empty() {
            self.info.row_count
        } else {
            let n: i64 = self.conn.query_row(
                &format!("SELECT count(*) FROM {VIEW}{where_sql}"),
                [],
                |r| r.get(0),
            )?;
            n.max(0) as u64
        };
        Ok(Page {
            offset: req.offset,
            rows,
            matching_rows,
        })
    }

    /// Export the rows matching `req` (filters, search and sort; offset and
    /// limit are ignored) with the given `columns` (all when empty).
    /// Formulas in CSV are neutralised (see [`TabularDataset::export_with`]).
    pub fn export(
        &self,
        req: &PageRequest,
        columns: &[String],
        dest: &Path,
        format: ExportFormat,
        overwrite: bool,
    ) -> FileEngineResult<ExportOutcome> {
        self.export_with(
            req,
            columns,
            dest,
            format,
            overwrite,
            ExportOptions::default(),
        )
    }

    /// [`TabularDataset::export`] with explicit [`ExportOptions`].
    pub fn export_with(
        &self,
        req: &PageRequest,
        columns: &[String],
        dest: &Path,
        format: ExportFormat,
        overwrite: bool,
        options: ExportOptions,
    ) -> FileEngineResult<ExportOutcome> {
        let select_list = if columns.is_empty() {
            "*".to_string()
        } else {
            columns
                .iter()
                .map(|c| self.check_column(c))
                .collect::<FileEngineResult<Vec<_>>>()?
                .join(", ")
        };
        let sql = format!(
            "SELECT {select_list} FROM {VIEW}{}{}",
            self.where_clause(req)?,
            self.order_clause(req)?
        );
        match &self.scratch {
            Some(scratch) => crate::confined::export(
                &self.conn,
                scratch.path(),
                &sql,
                dest,
                format,
                overwrite,
                options,
            ),
            None => copy_select(&self.conn, &sql, dest, format, overwrite, options),
        }
    }

    /// Column statistics computed by DuckDB's `SUMMARIZE`.
    pub fn profile(&self) -> FileEngineResult<Vec<ColumnProfile>> {
        let (set, _) = collect(&self.conn, &format!("SUMMARIZE {VIEW}"), usize::MAX)?;
        let idx = |name: &str| set.columns.iter().position(|c| c.name == name);
        let get = |row: &Vec<Option<String>>, name: &str| idx(name).and_then(|i| row[i].clone());
        Ok(set
            .rows
            .iter()
            .map(|r| ColumnProfile {
                name: get(r, "column_name").unwrap_or_default(),
                data_type: get(r, "column_type").unwrap_or_default(),
                min: get(r, "min"),
                max: get(r, "max"),
                approx_distinct: get(r, "approx_unique").and_then(|v| v.parse().ok()),
                mean: get(r, "avg"),
                std_dev: get(r, "std"),
                q25: get(r, "q25"),
                median: get(r, "q50"),
                q75: get(r, "q75"),
                count: get(r, "count").and_then(|v| v.parse().ok()).unwrap_or(0),
                null_percentage: get(r, "null_percentage")
                    .and_then(|v| v.trim_end_matches('%').parse().ok())
                    .unwrap_or(0.0),
            })
            .collect())
    }

    /// Run SQL in this dataset's session; the file is available as `dataset`.
    /// In a DuckDB file's session only queries run, after the check of
    /// [`crate::sql_guard`].
    pub fn query(&self, sql: &str, max_rows: usize) -> FileEngineResult<(RowSet, bool)> {
        let stmts = crate::sql_text::split_statements(sql);
        let Some((last, rest)) = stmts.split_last() else {
            return Err(FileEngineError::Query("nothing to execute".into()));
        };
        for s in &stmts {
            crate::analytics::check_statement_allowed(s)?;
            // A DuckDB file's session: its views and macros are SQL from
            // the file's author, followed by `crate::sql_guard`.
            if self.scratch.is_some() {
                crate::sql_guard::check(&self.conn, s)?;
            }
        }
        for s in rest {
            crate::analytics::execute_one(&self.conn, s)?;
        }
        collect(&self.conn, last, max_rows.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(dir: &Path) -> PathBuf {
        let p = dir.join("people.csv");
        let mut s = String::from("id,name,age,city\n");
        for i in 0..250 {
            let city = if i % 10 == 0 {
                String::new()
            } else {
                format!("City{}", i % 3)
            };
            s.push_str(&format!("{i},Person {i},{},{city}\n", 20 + i % 50));
        }
        s.push_str("250,Zoë Ünicode,33,Zürich\n");
        std::fs::write(&p, s).expect("write");
        p
    }

    #[test]
    fn exports_filtered_sorted_view_with_selected_columns() {
        let d = tempfile::tempdir().expect("tempdir");
        let src = d.path().join("in.csv");
        std::fs::write(&src, "id,name,score\n1,a,5\n2,b,9\n3,c,7\n4,d,1\n").expect("write");
        let ds = TabularDataset::open(&src, None).expect("open");
        let req = PageRequest {
            filters: vec![ColumnFilter {
                column: "score".into(),
                op: FilterOp::GreaterThan,
                value: "4".into(),
            }],
            sort: vec![SortKey {
                column: "score".into(),
                descending: true,
            }],
            ..Default::default()
        };
        let dest = d.path().join("out.csv");
        let out = ds
            .export(
                &req,
                &["name".into(), "score".into()],
                &dest,
                ExportFormat::Csv,
                false,
            )
            .expect("export");
        assert_eq!(out.rows, 3);
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "name,score\nb,9\nc,7\na,5\n"
        );
        let jl = d.path().join("out.jsonl");
        ds.export(&req, &[], &jl, ExportFormat::JsonLines, false)
            .expect("jsonl");
        assert_eq!(
            std::fs::read_to_string(&jl).expect("read").lines().count(),
            3
        );
        assert!(
            ds.export(&req, &["nope".into()], &dest, ExportFormat::Csv, true)
                .is_err()
        );
        // The source is never the target of an implicit overwrite.
        let again = ds
            .export(&req, &[], &src, ExportFormat::Csv, false)
            .expect("export");
        assert!(again.already_exists && !again.written);
    }

    #[test]
    fn open_schema_count_and_pages() {
        let d = tempfile::tempdir().expect("tempdir");
        let ds = TabularDataset::open(&csv(d.path()), None).expect("open");
        assert_eq!(ds.info().row_count, 251);
        assert_eq!(ds.info().columns.len(), 4);
        assert_eq!(ds.info().columns[0].data_type, "BIGINT");

        let p = ds
            .page(&PageRequest {
                offset: 100,
                limit: 25,
                ..Default::default()
            })
            .expect("page");
        assert_eq!(p.rows.rows.len(), 25);
        assert_eq!(p.rows.rows[0][0].as_deref(), Some("100"));
        // Empty CSV fields are NULL.
        assert_eq!(p.rows.rows[0][3], None);
    }

    #[test]
    fn sort_filter_and_search() {
        let d = tempfile::tempdir().expect("tempdir");
        let ds = TabularDataset::open(&csv(d.path()), None).expect("open");
        let p = ds
            .page(&PageRequest {
                limit: 5,
                sort: vec![SortKey {
                    column: "age".into(),
                    descending: true,
                }],
                filters: vec![ColumnFilter {
                    column: "age".into(),
                    op: FilterOp::GreaterThan,
                    value: "60".into(),
                }],
                ..Default::default()
            })
            .expect("page");
        assert!(p.matching_rows > 0 && p.matching_rows < 251);
        assert_eq!(p.rows.rows[0][2].as_deref(), Some("69"));

        let s = ds
            .page(&PageRequest {
                limit: 10,
                search: Some("zürich".into()),
                ..Default::default()
            })
            .expect("search");
        assert_eq!(s.matching_rows, 1);
        assert_eq!(s.rows.rows[0][1].as_deref(), Some("Zoë Ünicode"));

        let nulls = ds
            .page(&PageRequest {
                limit: 100,
                filters: vec![ColumnFilter {
                    column: "city".into(),
                    op: FilterOp::IsNull,
                    value: String::new(),
                }],
                ..Default::default()
            })
            .expect("nulls");
        assert_eq!(nulls.matching_rows, 25);
    }

    #[test]
    fn injection_through_column_names_is_rejected() {
        let d = tempfile::tempdir().expect("tempdir");
        let ds = TabularDataset::open(&csv(d.path()), None).expect("open");
        let r = ds.page(&PageRequest {
            limit: 5,
            sort: vec![SortKey {
                column: "age; DROP VIEW dataset".into(),
                descending: false,
            }],
            ..Default::default()
        });
        assert!(matches!(r, Err(FileEngineError::UnknownColumn(_))));
        // Filter values are literals, not SQL.
        let r = ds
            .page(&PageRequest {
                limit: 5,
                filters: vec![ColumnFilter {
                    column: "name".into(),
                    op: FilterOp::Equals,
                    value: "x' OR '1'='1".into(),
                }],
                ..Default::default()
            })
            .expect("page");
        assert_eq!(r.matching_rows, 0);
    }

    #[test]
    fn profile_reports_stats() {
        let d = tempfile::tempdir().expect("tempdir");
        let ds = TabularDataset::open(&csv(d.path()), None).expect("open");
        let prof = ds.profile().expect("profile");
        let age = prof.iter().find(|c| c.name == "age").expect("age");
        assert_eq!(age.min.as_deref(), Some("20"));
        assert_eq!(age.max.as_deref(), Some("69"));
        let city = prof.iter().find(|c| c.name == "city").expect("city");
        assert!(city.null_percentage > 9.0 && city.null_percentage < 11.0);
    }

    #[test]
    fn parquet_and_jsonl_round_trip() {
        let d = tempfile::tempdir().expect("tempdir");
        let pq = d.path().join("out.parquet");
        let jl = d.path().join("out.jsonl");
        let conn = open_engine().expect("engine");
        conn.execute_batch(&format!(
            "COPY (SELECT range AS id, {{'k': range}} AS nested FROM range(1000)) TO {} (FORMAT PARQUET);
             COPY (SELECT range AS id FROM range(10)) TO {} (FORMAT JSON);",
            quote_literal(&pq.display().to_string()),
            quote_literal(&jl.display().to_string())
        ))
        .expect("write files");
        let ds = TabularDataset::open(&pq, None).expect("parquet");
        assert_eq!(ds.info().kind, FileKind::Parquet);
        assert_eq!(ds.info().row_count, 1000);
        let p = ds
            .page(&PageRequest {
                offset: 998,
                limit: 10,
                ..Default::default()
            })
            .expect("page");
        assert_eq!(p.rows.rows.len(), 2);
        assert!(
            p.rows.rows[0][1]
                .as_deref()
                .unwrap_or_default()
                .contains("998")
        );
        let ds = TabularDataset::open(&jl, None).expect("jsonl");
        assert_eq!(ds.info().row_count, 10);
        let (q, _) = ds.query("SELECT sum(id) FROM dataset", 1).expect("query");
        assert_eq!(q.rows[0][0].as_deref(), Some("45"));
    }

    #[test]
    fn corrupted_and_non_tabular_files() {
        let d = tempfile::tempdir().expect("tempdir");
        let bad = d.path().join("bad.parquet");
        std::fs::write(&bad, b"PAR1 definitely not parquet").expect("write");
        assert!(TabularDataset::open(&bad, None).is_err());
        let txt = d.path().join("notes.txt");
        std::fs::write(&txt, "hello").expect("write");
        assert!(matches!(
            TabularDataset::open(&txt, None),
            Err(FileEngineError::NotTabular { .. })
        ));
    }

    #[test]
    fn wide_tables() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = d.path().join("wide.csv");
        let header: Vec<String> = (0..1500).map(|i| format!("c{i}")).collect();
        let row: Vec<String> = (0..1500).map(|i| i.to_string()).collect();
        std::fs::write(&p, format!("{}\n{}\n", header.join(","), row.join(","))).expect("write");
        let ds = TabularDataset::open(&p, None).expect("open");
        assert_eq!(ds.info().columns.len(), 1500);
        let pg = ds
            .page(&PageRequest {
                limit: 1,
                ..Default::default()
            })
            .expect("page");
        assert_eq!(pg.rows.rows[0][1499].as_deref(), Some("1499"));
    }
}
