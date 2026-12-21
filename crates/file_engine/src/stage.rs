//! Loading rows that DuckDB cannot read itself (spreadsheet sheets, tables
//! of database connections) into temporary tables of an analytics session.
//!
//! Rows arrive as text and are appended to a raw table of `VARCHAR` columns
//! as they come, so nothing is collected in memory beyond DuckDB's own
//! storage. [`Stager::finish`] then builds the final table, casting each
//! column to the DuckDB type its source type maps to ([`duckdb_type_for`]).
//! A column with any value that does not convert stays text, so loading
//! never fails or loses a value because of a type guess.
//!
//! Each staged table records a fingerprint of what it was loaded from (see
//! [`AnalyticsSession::is_staged`]), so callers reload only when the source
//! changed.

use crate::cells::ColumnMeta;
use crate::error::{FileEngineError, FileEngineResult};
use crate::sql_text::{quote_ident, quote_literal};
use duckdb::{Appender, Connection, appender_params_from_iter};

const META: &str = "hds_stage_meta";

/// The temporary table name for a stage key: `hds_stage_` and the key's
/// letters, digits and underscores (others become `_`), in lower case.
pub fn table_name(key: &str) -> String {
    let clean: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("hds_stage_{clean}")
}

/// The DuckDB type for a column type as a database driver or the
/// spreadsheet reader reports it. Unknown types are `VARCHAR`.
pub fn duckdb_type_for(source_type: &str) -> &'static str {
    let t = source_type.trim().to_ascii_uppercase();
    let base = t.split('(').next().unwrap_or("").trim();
    if base.starts_with("BOOL") {
        "BOOLEAN"
    } else if matches!(
        base,
        "TINY" | "SHORT" | "LONG" | "LONGLONG" | "INT24" | "YEAR"
    ) || (base.contains("INT") && !base.contains("INTERVAL") && !base.contains("POINT"))
        || base.contains("SERIAL")
    {
        "BIGINT"
    } else if ["FLOAT", "DOUBLE", "REAL", "DECIMAL", "NUMERIC"]
        .iter()
        .any(|k| base.contains(k))
    {
        "DOUBLE"
    } else if base == "DATE" {
        "DATE"
    } else if base == "DATETIME" || base == "TIMESTAMP" || base == "TIMESTAMP WITHOUT TIME ZONE" {
        "TIMESTAMP"
    } else {
        "VARCHAR"
    }
}

/// What [`Stager::finish`] built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageOutcome {
    pub table: String,
    pub rows: u64,
    /// Columns kept as text because some value did not convert to the type
    /// their source reported.
    pub text_columns: Vec<String>,
}

/// Rows on their way into a staged table. Dropping it before
/// [`Stager::finish`] (an error, a cancellation) removes the partial data
/// and leaves any earlier copy of the table as it was.
pub struct Stager<'a> {
    conn: &'a Connection,
    table: String,
    raw: String,
    appender: Option<Appender<'a>>,
    columns: Vec<(String, &'static str)>,
    rows: u64,
}

fn unique_names(columns: &[ColumnMeta]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let base = if c.name.trim().is_empty() {
                format!("column{}", i + 1)
            } else {
                c.name.clone()
            };
            let mut name = base.clone();
            let mut n = 2;
            while !seen.insert(name.to_lowercase()) {
                name = format!("{base}_{n}");
                n += 1;
            }
            name
        })
        .collect()
}

impl<'a> Stager<'a> {
    pub(crate) fn new(conn: &'a Connection, key: &str) -> Self {
        let table = table_name(key);
        Self {
            conn,
            raw: format!("{table}__loading"),
            table,
            appender: None,
            columns: Vec::new(),
            rows: 0,
        }
    }

    /// Set the columns. Call once, before any row. Empty or repeated names
    /// are made unique (`column3`, `id_2`).
    pub fn columns(&mut self, columns: &[ColumnMeta]) -> FileEngineResult<()> {
        if self.appender.is_some() {
            return Err(FileEngineError::Query(
                "the source sent its columns twice".into(),
            ));
        }
        if columns.is_empty() {
            return Err(FileEngineError::Query("the source has no columns".into()));
        }
        let names = unique_names(columns);
        self.columns = names
            .into_iter()
            .zip(columns)
            .map(|(n, c)| (n, duckdb_type_for(&c.data_type)))
            .collect();
        let defs: Vec<String> = self
            .columns
            .iter()
            .map(|(n, _)| format!("{} VARCHAR", quote_ident(n)))
            .collect();
        self.conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {} ({})",
            quote_ident(&self.raw),
            defs.join(", ")
        ))?;
        self.appender = Some(self.conn.appender(&self.raw)?);
        Ok(())
    }

    /// Append one row of text cells; `None` is NULL.
    pub fn row(&mut self, row: &[Option<String>]) -> FileEngineResult<()> {
        let width = self.columns.len();
        let Some(appender) = self.appender.as_mut() else {
            return Err(FileEngineError::Query(
                "the source sent a row before its columns".into(),
            ));
        };
        let cells = (0..width).map(|i| row.get(i).cloned().flatten());
        appender.append_row(appender_params_from_iter(cells))?;
        self.rows += 1;
        Ok(())
    }

    /// Build the typed table, replacing any earlier copy, and record
    /// `fingerprint` for [`AnalyticsSession::is_staged`].
    pub fn finish(mut self, fingerprint: &str) -> FileEngineResult<StageOutcome> {
        let Some(mut appender) = self.appender.take() else {
            return Err(FileEngineError::Query("the source sent no columns".into()));
        };
        appender.flush()?;
        drop(appender);
        let raw = quote_ident(&self.raw);
        // Which typed columns have a value that does not convert?
        let typed: Vec<&(String, &'static str)> = self
            .columns
            .iter()
            .filter(|(_, t)| *t != "VARCHAR")
            .collect();
        let mut text_columns = Vec::new();
        if !typed.is_empty() {
            let checks: Vec<String> = typed
                .iter()
                .map(|(n, t)| {
                    let c = quote_ident(n);
                    format!(
                        "count(*) FILTER (WHERE {c} IS NOT NULL AND TRY_CAST({c} AS {t}) IS NULL)"
                    )
                })
                .collect();
            let failures: Vec<i64> = self.conn.query_row(
                &format!("SELECT {} FROM {raw}", checks.join(", ")),
                [],
                |r| (0..typed.len()).map(|i| r.get::<_, i64>(i)).collect(),
            )?;
            for ((n, _), bad) in typed.iter().zip(failures) {
                if bad > 0 {
                    text_columns.push(n.clone());
                }
            }
        }
        let select: Vec<String> = self
            .columns
            .iter()
            .map(|(n, t)| {
                let c = quote_ident(n);
                if *t == "VARCHAR" || text_columns.contains(n) {
                    c
                } else {
                    format!("CAST({c} AS {t}) AS {c}")
                }
            })
            .collect();
        self.conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {} AS SELECT {} FROM {raw};
             DROP TABLE {raw};
             CREATE TEMP TABLE IF NOT EXISTS {META} (name VARCHAR PRIMARY KEY, fingerprint VARCHAR);
             INSERT OR REPLACE INTO {META} VALUES ({}, {});",
            quote_ident(&self.table),
            select.join(", "),
            quote_literal(&self.table),
            quote_literal(fingerprint),
        ))?;
        Ok(StageOutcome {
            table: self.table.clone(),
            rows: self.rows,
            text_columns,
        })
    }
}

impl Drop for Stager<'_> {
    fn drop(&mut self) {
        // Still loading: discard the partial rows.
        if let Some(appender) = self.appender.take() {
            drop(appender);
            let _ = self
                .conn
                .execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(&self.raw)));
        }
    }
}

pub(crate) fn is_staged(conn: &Connection, key: &str, fingerprint: &str) -> FileEngineResult<bool> {
    let exists: i64 = conn.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE temporary AND table_name = ?",
        [META],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(false);
    }
    let n: i64 = conn.query_row(
        &format!("SELECT count(*) FROM {META} WHERE name = ? AND fingerprint = ?"),
        [table_name(key), fingerprint.to_string()],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

#[cfg(test)]
mod tests {
    use crate::analytics::AnalyticsSession;
    use crate::cells::ColumnMeta;

    fn col(name: &str, ty: &str) -> ColumnMeta {
        ColumnMeta {
            name: name.into(),
            data_type: ty.into(),
        }
    }

    fn cells(v: &[Option<&str>]) -> Vec<Option<String>> {
        v.iter().map(|c| c.map(str::to_string)).collect()
    }

    #[test]
    fn maps_driver_types() {
        use super::duckdb_type_for as t;
        assert_eq!(t("INT4"), "BIGINT");
        assert_eq!(t("LONGLONG"), "BIGINT");
        assert_eq!(t("INTEGER"), "BIGINT");
        assert_eq!(t("NUMERIC"), "DOUBLE");
        assert_eq!(t("decimal(10,2)"), "DOUBLE");
        assert_eq!(t("BOOL"), "BOOLEAN");
        assert_eq!(t("DATE"), "DATE");
        assert_eq!(t("DATETIME"), "TIMESTAMP");
        assert_eq!(t("TIMESTAMPTZ"), "VARCHAR");
        assert_eq!(t("INTERVAL"), "VARCHAR");
        assert_eq!(t("TEXT"), "VARCHAR");
        assert_eq!(t(""), "VARCHAR");
    }

    #[test]
    fn stages_typed_tables_and_keeps_bad_columns_as_text() {
        let s = AnalyticsSession::new().expect("session");
        assert!(!s.is_staged("orders", "v1").expect("check"));
        let mut st = s.stage("orders");
        st.columns(&[
            col("id", "INT4"),
            col("amount", "NUMERIC"),
            col("placed", "DATE"),
            col("code", "INTEGER"),
            col("", "TEXT"),
            col("id", "TEXT"),
        ])
        .expect("columns");
        st.row(&cells(&[
            Some("1"),
            Some("2.50"),
            Some("2024-01-31"),
            Some("7"),
            Some("x"),
            Some("a"),
        ]))
        .expect("row");
        st.row(&cells(&[
            Some("2"),
            None,
            Some("2024-02-01"),
            Some("n/a"),
            None,
            Some("b"),
        ]))
        .expect("row");
        let out = st.finish("v1").expect("finish");
        assert_eq!(out.table, "hds_stage_orders");
        assert_eq!(out.rows, 2);
        assert_eq!(out.text_columns, vec!["code".to_string()]);
        assert!(s.is_staged("orders", "v1").expect("check"));
        assert!(!s.is_staged("orders", "v2").expect("check"));

        let r = s
            .run(
                "SELECT typeof(id), typeof(amount), typeof(placed), typeof(code), column5, id_2, amount * 2 \
                 FROM hds_stage_orders ORDER BY id",
                10,
            )
            .expect("query");
        assert_eq!(
            r.result.rows[0],
            cells(&[
                Some("BIGINT"),
                Some("DOUBLE"),
                Some("DATE"),
                Some("VARCHAR"),
                Some("x"),
                Some("a"),
                Some("5.0")
            ])
        );
        assert_eq!(r.result.rows[1][6], None);
    }

    #[test]
    fn an_abandoned_load_keeps_the_earlier_copy() {
        let s = AnalyticsSession::new().expect("session");
        let mut st = s.stage("t");
        st.columns(&[col("a", "TEXT")]).expect("columns");
        st.row(&cells(&[Some("old")])).expect("row");
        st.finish("v1").expect("finish");

        let mut st = s.stage("t");
        st.columns(&[col("a", "TEXT")]).expect("columns");
        st.row(&cells(&[Some("new")])).expect("row");
        drop(st);
        assert!(s.is_staged("t", "v1").expect("check"));
        let r = s.run("SELECT a FROM hds_stage_t", 10).expect("query");
        assert_eq!(r.result.rows, vec![cells(&[Some("old")])]);
        let leftovers = s
            .run(
                "SELECT count(*) FROM duckdb_tables() WHERE table_name LIKE '%loading'",
                1,
            )
            .expect("query");
        assert_eq!(leftovers.result.rows[0][0].as_deref(), Some("0"));

        // A source without columns is refused.
        let st = s.stage("empty");
        assert!(st.finish("v1").is_err());
    }
}
