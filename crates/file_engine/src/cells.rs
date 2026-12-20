//! Conversion of Arrow record batches into display-ready rows.
//!
//! Values are formatted in Rust (using Arrow's display formatters) so the UI
//! receives compact strings plus an explicit null marker, and never has to
//! understand every Arrow type. Only the rows of the requested page cross the
//! bridge.

use duckdb::arrow::array::Array;
use duckdb::arrow::datatypes::SchemaRef;
use duckdb::arrow::record_batch::RecordBatch;
use duckdb::arrow::util::display::{ArrayFormatter, FormatOptions};
use serde::{Deserialize, Serialize};

/// Longest string kept for a single cell in grid pages. Longer values are
/// truncated with an ellipsis; the full value is available by querying it.
pub const MAX_CELL_CHARS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnMeta {
    pub name: String,
    /// Database type name as DuckDB reports it (e.g. `BIGINT`, `VARCHAR`).
    pub data_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowSet {
    pub columns: Vec<ColumnMeta>,
    /// Row-major cells; `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
}

pub fn arrow_type_label(dt: &duckdb::arrow::datatypes::DataType) -> String {
    use duckdb::arrow::datatypes::DataType as D;
    match dt {
        D::Boolean => "BOOLEAN".into(),
        D::Int8 => "TINYINT".into(),
        D::Int16 => "SMALLINT".into(),
        D::Int32 => "INTEGER".into(),
        D::Int64 => "BIGINT".into(),
        D::UInt8 => "UTINYINT".into(),
        D::UInt16 => "USMALLINT".into(),
        D::UInt32 => "UINTEGER".into(),
        D::UInt64 => "UBIGINT".into(),
        D::Float16 | D::Float32 => "FLOAT".into(),
        D::Float64 => "DOUBLE".into(),
        D::Utf8 | D::LargeUtf8 | D::Utf8View => "VARCHAR".into(),
        D::Date32 | D::Date64 => "DATE".into(),
        D::Timestamp(_, None) => "TIMESTAMP".into(),
        D::Timestamp(_, Some(_)) => "TIMESTAMPTZ".into(),
        D::Time32(_) | D::Time64(_) => "TIME".into(),
        D::Decimal128(p, s) | D::Decimal256(p, s) => format!("DECIMAL({p},{s})"),
        D::Binary | D::LargeBinary | D::BinaryView | D::FixedSizeBinary(_) => "BLOB".into(),
        D::List(_) | D::LargeList(_) | D::FixedSizeList(_, _) => "LIST".into(),
        D::Struct(_) => "STRUCT".into(),
        D::Map(_, _) => "MAP".into(),
        D::Interval(_) => "INTERVAL".into(),
        D::Null => "NULL".into(),
        other => format!("{other}"),
    }
}

fn truncate(mut s: String) -> String {
    if s.len() > MAX_CELL_CHARS {
        let mut cut = MAX_CELL_CHARS;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

pub fn columns_from_schema(schema: &SchemaRef) -> Vec<ColumnMeta> {
    schema
        .fields()
        .iter()
        .map(|f| ColumnMeta {
            name: f.name().clone(),
            data_type: arrow_type_label(f.data_type()),
        })
        .collect()
}

/// Append up to `limit` rows from `batch` to `out`. Returns rows appended.
pub fn append_batch(batch: &RecordBatch, out: &mut RowSet, limit: usize) -> usize {
    append_cells(batch, out, limit, true)
}

/// As [`append_batch`], but values are kept whole: for rows that are
/// exported or checked rather than shown.
pub fn append_batch_exact(batch: &RecordBatch, out: &mut RowSet, limit: usize) -> usize {
    append_cells(batch, out, limit, false)
}

fn append_cells(batch: &RecordBatch, out: &mut RowSet, limit: usize, shorten: bool) -> usize {
    let options = FormatOptions::default().with_null("");
    let take = batch.num_rows().min(limit);
    let formatters: Vec<Option<ArrayFormatter<'_>>> = batch
        .columns()
        .iter()
        .map(|c| ArrayFormatter::try_new(c.as_ref(), &options).ok())
        .collect();
    // Logical nulls: a column of type NULL (`SELECT NULL`) has no null
    // buffer, yet every value in it is null.
    let nulls: Vec<_> = batch.columns().iter().map(|c| c.logical_nulls()).collect();
    for row in 0..take {
        let mut cells = Vec::with_capacity(batch.num_columns());
        for (ci, nulls) in nulls.iter().enumerate() {
            if nulls.as_ref().is_some_and(|n| n.is_null(row)) {
                cells.push(None);
                continue;
            }
            let v = match &formatters[ci] {
                Some(f) => f.value(row).to_string(),
                None => "<unsupported value>".to_string(),
            };
            cells.push(Some(if shorten { truncate(v) } else { v }));
        }
        out.rows.push(cells);
    }
    take
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows_of(sql: &str, exact: bool) -> Vec<Vec<Option<String>>> {
        let conn = duckdb::Connection::open_in_memory().expect("duckdb");
        let mut stmt = conn.prepare(sql).expect("prepare");
        let mut out = RowSet::default();
        for batch in stmt.query_arrow([]).expect("query") {
            if exact {
                append_batch_exact(&batch, &mut out, usize::MAX);
            } else {
                append_batch(&batch, &mut out, usize::MAX);
            }
        }
        out.rows
    }

    #[test]
    fn a_column_of_null_type_reads_as_null() {
        // `SELECT NULL` has DuckDB's NULL type, with no null buffer.
        let rows = rows_of(
            "SELECT NULL AS n, 'x' AS t, CAST(NULL AS INTEGER) AS i",
            false,
        );
        assert_eq!(rows, vec![vec![None, Some("x".to_string()), None]]);
    }

    #[test]
    fn long_values_are_shortened_for_display_only() {
        let sql = "SELECT repeat('x', 5000) AS t";
        let shown = rows_of(sql, false);
        let shown = shown[0][0].as_deref().expect("shown");
        assert!(shown.ends_with('…') && shown.len() < 5000);
        assert_eq!(
            rows_of(sql, true)[0][0].as_deref(),
            Some("x".repeat(5000).as_str())
        );
    }
}
