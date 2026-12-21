//! Exporting query results to local files.
//!
//! Exports never clobber data silently: if the destination exists the caller
//! gets [`ExportOutcome::already_exists`] and must ask the user, then call
//! again with `overwrite = true`. Data is written to a temporary file next to
//! the destination and renamed into place only after the write succeeded, so
//! a failed export leaves any existing file untouched.

use crate::cells::ColumnMeta;
use crate::error::{FileEngineError, FileEngineResult};
use crate::sql_text::quote_literal;
use duckdb::Connection;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Csv,
    Parquet,
    JsonLines,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Parquet => "parquet",
            ExportFormat::JsonLines => "jsonl",
        }
    }

    fn copy_options(self) -> &'static str {
        match self {
            ExportFormat::Csv => "FORMAT csv, HEADER true",
            ExportFormat::Parquet => "FORMAT parquet, COMPRESSION zstd",
            ExportFormat::JsonLines => "FORMAT json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOutcome {
    pub path: String,
    /// False when nothing was written (see `already_exists`).
    pub written: bool,
    /// The destination exists and `overwrite` was false: nothing was written.
    pub already_exists: bool,
    pub rows: u64,
}

/// A destination prepared for writing: a temporary sibling path that is
/// moved over the destination by [`Target::commit`], or removed on drop.
pub struct Target {
    dest: PathBuf,
    tmp: PathBuf,
    committed: bool,
}

impl Target {
    /// `Ok(None)` when the destination exists and `overwrite` is false.
    pub fn prepare(dest: &Path, overwrite: bool) -> FileEngineResult<Option<Self>> {
        if dest.is_dir() {
            return Err(FileEngineError::Unsupported(format!(
                "{} is a folder",
                dest.display()
            )));
        }
        if dest.exists() && !overwrite {
            return Ok(None);
        }
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !parent.is_dir() {
            return Err(FileEngineError::NotFound(parent.display().to_string()));
        }
        let name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| {
                FileEngineError::Unsupported("the destination has no file name".into())
            })?;
        let tmp = parent.join(format!(".{name}.hds-partial"));
        let _ = std::fs::remove_file(&tmp);
        Ok(Some(Self {
            dest: dest.to_path_buf(),
            tmp,
            committed: false,
        }))
    }

    pub fn tmp(&self) -> &Path {
        &self.tmp
    }

    pub fn commit(mut self) -> FileEngineResult<()> {
        // `rename` replaces atomically on Unix; Windows refuses to replace, so
        // the old file is removed first (only reached when overwrite was confirmed).
        #[cfg(windows)]
        if self.dest.exists() {
            std::fs::remove_file(&self.dest).map_err(|e| FileEngineError::io(&self.dest, e))?;
        }
        std::fs::rename(&self.tmp, &self.dest).map_err(|e| FileEngineError::io(&self.dest, e))?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// The outcome when the destination exists and overwrite was not confirmed.
pub fn not_written(dest: &Path) -> ExportOutcome {
    ExportOutcome {
        path: dest.display().to_string(),
        written: false,
        already_exists: true,
        rows: 0,
    }
}

/// Write the result of `select_sql` (a single SELECT) to `dest` with DuckDB `COPY`.
pub(crate) fn copy_select(
    conn: &Connection,
    select_sql: &str,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
) -> FileEngineResult<ExportOutcome> {
    let Some(target) = Target::prepare(dest, overwrite)? else {
        return Ok(not_written(dest));
    };
    let sql = format!(
        "COPY ({select_sql}\n) TO {} ({})",
        quote_literal(&target.tmp().display().to_string()),
        format.copy_options()
    );
    let rows = conn.execute(&sql, [])?;
    target.commit()?;
    Ok(ExportOutcome {
        path: dest.display().to_string(),
        written: true,
        already_exists: false,
        rows: rows as u64,
    })
}

/// RFC 4180 field quoting for CSV writers that don't go through DuckDB.
/// One CSV field, quoted when it needs to be (RFC 4180).
pub fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) || v.starts_with(' ') || v.ends_with(' ') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// Writes rows of text cells to a CSV or JSON Lines file as they arrive, so
/// a result of any size passes through without being held in memory.
///
/// Uses the same safe write as the other exports: rows go to a temporary
/// sibling file, which replaces the destination only in [`RowFileWriter::finish`].
/// Dropping the writer before that (an error, a cancellation) removes the
/// temporary file and leaves any existing destination untouched.
///
/// In CSV, NULL is an empty field. In JSON Lines, NULL is `null`. Cells of
/// numeric and boolean columns are written as JSON numbers and booleans
/// when their text is one; everything else is a string. Repeated column
/// names get a `_2`, `_3`, … suffix as JSON keys.
pub struct RowFileWriter {
    dest: PathBuf,
    target: Target,
    format: ExportFormat,
    out: BufWriter<File>,
    keys: Vec<String>,
    kinds: Vec<JsonKind>,
    has_columns: bool,
    rows: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsonKind {
    Text,
    Number,
    Bool,
}

fn json_kind(data_type: &str) -> JsonKind {
    let t = data_type.to_ascii_uppercase();
    if t.starts_with("BOOL") || t == "BIT(1)" {
        JsonKind::Bool
    } else if [
        "INT", "FLOAT", "DOUBLE", "REAL", "DECIMAL", "NUMERIC", "SERIAL",
    ]
    .iter()
    .any(|k| t.contains(k))
        && !t.contains("INTERVAL")
        && !t.contains("POINT")
        // MySQL protocol type names.
        || matches!(t.as_str(), "TINY" | "SHORT" | "LONG" | "LONGLONG")
    {
        JsonKind::Number
    } else {
        JsonKind::Text
    }
}

impl RowFileWriter {
    /// `Ok(None)` when the destination exists and `overwrite` is false.
    /// Parquet is refused: it needs typed columns, and these rows are text.
    pub fn create(
        dest: &Path,
        format: ExportFormat,
        overwrite: bool,
    ) -> FileEngineResult<Option<Self>> {
        if format == ExportFormat::Parquet {
            return Err(FileEngineError::Unsupported(
                "Parquet export is available for local files and DuckDB; choose CSV or JSON Lines here".into(),
            ));
        }
        let Some(target) = Target::prepare(dest, overwrite)? else {
            return Ok(None);
        };
        let file = File::create(target.tmp()).map_err(|e| FileEngineError::io(target.tmp(), e))?;
        Ok(Some(Self {
            dest: dest.to_path_buf(),
            target,
            format,
            out: BufWriter::new(file),
            keys: Vec::new(),
            kinds: Vec::new(),
            has_columns: false,
            rows: 0,
        }))
    }

    fn io(&self, e: std::io::Error) -> FileEngineError {
        FileEngineError::io(&self.dest, e)
    }

    /// Set the columns (and write the CSV header). Call once, before any row.
    pub fn columns(&mut self, columns: &[ColumnMeta]) -> FileEngineResult<()> {
        if self.has_columns {
            return Err(FileEngineError::Query(
                "the export received a second set of columns".into(),
            ));
        }
        self.has_columns = true;
        let mut seen = std::collections::HashMap::<String, usize>::new();
        self.keys = columns
            .iter()
            .map(|c| {
                let n = seen.entry(c.name.clone()).or_insert(0);
                *n += 1;
                if *n == 1 {
                    c.name.clone()
                } else {
                    format!("{}_{}", c.name, n)
                }
            })
            .collect();
        self.kinds = columns.iter().map(|c| json_kind(&c.data_type)).collect();
        if self.format == ExportFormat::Csv {
            let header: Vec<String> = columns.iter().map(|c| csv_field(&c.name)).collect();
            let r = writeln!(self.out, "{}", header.join(","));
            r.map_err(|e| self.io(e))?;
        }
        Ok(())
    }

    /// Write one row; `None` is SQL NULL.
    pub fn row(&mut self, row: &[Option<String>]) -> FileEngineResult<()> {
        if !self.has_columns {
            return Err(FileEngineError::Query(
                "the export received a row before its columns".into(),
            ));
        }
        let line = match self.format {
            ExportFormat::Csv => row
                .iter()
                .map(|c| c.as_deref().map(csv_field).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(","),
            _ => self.json_line(row),
        };
        let r = writeln!(self.out, "{line}");
        r.map_err(|e| self.io(e))?;
        self.rows += 1;
        Ok(())
    }

    fn json_line(&self, row: &[Option<String>]) -> String {
        let mut line = String::from("{");
        for (i, key) in self.keys.iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            line.push_str(&serde_json::Value::from(key.as_str()).to_string());
            line.push(':');
            let cell = row.get(i).and_then(|c| c.as_deref());
            line.push_str(&json_value(
                cell,
                self.kinds.get(i).copied().unwrap_or(JsonKind::Text),
            ));
        }
        line.push('}');
        line
    }

    /// Flush, move the file into place and report the row count. Refused
    /// when the statement returned no columns (it was not a query).
    pub fn finish(mut self) -> FileEngineResult<ExportOutcome> {
        if !self.has_columns {
            return Err(FileEngineError::Query(
                "the statement returned no rows to export".into(),
            ));
        }
        let r = self.out.flush();
        r.map_err(|e| self.io(e))?;
        let Self {
            dest,
            target,
            out,
            rows,
            ..
        } = self;
        drop(out);
        target.commit()?;
        Ok(ExportOutcome {
            path: dest.display().to_string(),
            written: true,
            already_exists: false,
            rows,
        })
    }
}

fn json_value(cell: Option<&str>, kind: JsonKind) -> String {
    let Some(v) = cell else {
        return "null".into();
    };
    match kind {
        JsonKind::Number => {
            if let Ok(n) = serde_json::from_str::<serde_json::Number>(v.trim()) {
                return n.to_string();
            }
        }
        JsonKind::Bool => match v.to_ascii_lowercase().as_str() {
            "t" | "true" | "1" => return "true".into(),
            "f" | "false" | "0" => return "false".into(),
            _ => {}
        },
        JsonKind::Text => {}
    }
    serde_json::Value::from(v).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quoting() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("line\nbreak"), "\"line\nbreak\"");
    }

    #[test]
    fn existing_destination_is_not_replaced_without_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        std::fs::write(&dest, "precious").expect("write");
        let conn = crate::analytics::open_engine().expect("engine");
        let out =
            copy_select(&conn, "SELECT 1 AS a", &dest, ExportFormat::Csv, false).expect("export");
        assert!(out.already_exists && !out.written);
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");

        let out =
            copy_select(&conn, "SELECT 1 AS a", &dest, ExportFormat::Csv, true).expect("export");
        assert!(out.written);
        assert_eq!(out.rows, 1);
        assert_eq!(std::fs::read_to_string(&dest).expect("read").trim(), "a\n1");
    }

    #[test]
    fn failed_export_keeps_existing_file_and_leaves_no_partial() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        std::fs::write(&dest, "precious").expect("write");
        let conn = crate::analytics::open_engine().expect("engine");
        assert!(
            copy_select(
                &conn,
                "SELECT * FROM no_such_table",
                &dest,
                ExportFormat::Csv,
                true
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("ls")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("hds-partial"))
            .collect();
        assert!(leftovers.is_empty());
    }

    fn col(name: &str, ty: &str) -> ColumnMeta {
        ColumnMeta {
            name: name.into(),
            data_type: ty.into(),
        }
    }

    #[test]
    fn row_writer_streams_csv_and_json_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cols = [
            col("id", "INT4"),
            col("name", "TEXT"),
            col("ok", "BOOL"),
            col("id", "NUMERIC"),
        ];
        let rows = [
            vec![
                Some("1".to_string()),
                Some("a, \"b\"".to_string()),
                Some("t".to_string()),
                Some("2.50".to_string()),
            ],
            vec![
                Some("2".to_string()),
                None,
                Some("f".to_string()),
                Some("NaN".to_string()),
            ],
        ];

        let csv = dir.path().join("out.csv");
        let mut w = RowFileWriter::create(&csv, ExportFormat::Csv, false)
            .expect("create")
            .expect("new");
        w.columns(&cols).expect("columns");
        for r in &rows {
            w.row(r).expect("row");
        }
        let out = w.finish().expect("finish");
        assert_eq!(out.rows, 2);
        assert_eq!(
            std::fs::read_to_string(&csv).expect("read"),
            "id,name,ok,id\n1,\"a, \"\"b\"\"\",t,2.50\n2,,f,NaN\n"
        );

        let jsonl = dir.path().join("out.jsonl");
        let mut w = RowFileWriter::create(&jsonl, ExportFormat::JsonLines, false)
            .expect("create")
            .expect("new");
        w.columns(&cols).expect("columns");
        for r in &rows {
            w.row(r).expect("row");
        }
        w.finish().expect("finish");
        let text = std::fs::read_to_string(&jsonl).expect("read");
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        assert_eq!(
            lines[0],
            serde_json::json!({"id": 1, "name": "a, \"b\"", "ok": true, "id_2": 2.50})
        );
        assert_eq!(
            lines[1],
            serde_json::json!({"id": 2, "name": null, "ok": false, "id_2": "NaN"})
        );
    }

    #[test]
    fn row_writer_keeps_existing_files_and_cleans_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        std::fs::write(&dest, "precious").expect("write");
        assert!(
            RowFileWriter::create(&dest, ExportFormat::Csv, false)
                .expect("create")
                .is_none()
        );
        assert!(RowFileWriter::create(&dest, ExportFormat::Parquet, true).is_err());

        // Dropped before finish (an error or a cancellation): nothing changes.
        let mut w = RowFileWriter::create(&dest, ExportFormat::Csv, true)
            .expect("create")
            .expect("new");
        w.columns(&[col("a", "TEXT")]).expect("columns");
        w.row(&[Some("x".into())]).expect("row");
        drop(w);
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");
        assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 1);

        // A statement without columns is not exported.
        let w = RowFileWriter::create(&dest, ExportFormat::Csv, true)
            .expect("create")
            .expect("new");
        assert!(w.finish().is_err());
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");
    }
}
