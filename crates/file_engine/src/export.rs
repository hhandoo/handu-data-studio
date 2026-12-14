//! Exporting query results to local files.
//!
//! Exports never clobber data silently: if the destination exists the caller
//! gets [`ExportOutcome::already_exists`] and must ask the user, then call
//! again with `overwrite = true`. Data is written to a temporary file next to
//! the destination and renamed into place only after the write succeeded, so
//! a failed export leaves any existing file untouched.

use crate::error::{FileEngineError, FileEngineResult};
use crate::sql_text::quote_literal;
use duckdb::Connection;
use serde::{Deserialize, Serialize};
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
pub(crate) struct Target {
    dest: PathBuf,
    tmp: PathBuf,
    committed: bool,
}

impl Target {
    /// `Ok(None)` when the destination exists and `overwrite` is false.
    pub(crate) fn prepare(dest: &Path, overwrite: bool) -> FileEngineResult<Option<Self>> {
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

    pub(crate) fn tmp(&self) -> &Path {
        &self.tmp
    }

    pub(crate) fn commit(mut self) -> FileEngineResult<()> {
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

pub(crate) fn not_written(dest: &Path) -> ExportOutcome {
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
pub(crate) fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) || v.starts_with(' ') || v.ends_with(' ') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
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
}
