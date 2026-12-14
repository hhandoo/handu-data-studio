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
    let options = FormatOptions::default().with_null("");
    let take = batch.num_rows().min(limit);
    let formatters: Vec<Option<ArrayFormatter<'_>>> = batch
        .columns()
        .iter()
        .map(|c| ArrayFormatter::try_new(c.as_ref(), &options).ok())
        .collect();
    for row in 0..take {
        let mut cells = Vec::with_capacity(batch.num_columns());
        for (ci, col) in batch.columns().iter().enumerate() {
            if col.is_null(row) {
                cells.push(None);
                continue;
            }
            let v = match &formatters[ci] {
                Some(f) => f.value(row).to_string(),
                None => "<unsupported value>".to_string(),
            };
            cells.push(Some(truncate(v)));
        }
        out.rows.push(cells);
    }
    take
}
