//! The `hds` Python module and its requests. The module asks the app for
//! things with `input()`: the prompt is a marker followed by a JSON
//! request, and the answer is a JSON reply. The kernel's stdin channel is
//! already signed and local, so no other channel or port is opened.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{KernelError, KernelResult};

pub const MARKER: &str = "\u{1e}[hds] ";
const SDK_SOURCE: &str = include_str!("../python/hds/__init__.py");

/// What a notebook asked of the app.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SdkRequest {
    /// Read a warehouse table (optionally `schema.table`) into Parquet.
    Table {
        name: String,
        warehouse: Option<String>,
        limit: Option<u64>,
    },
    /// Run a read-only query in a warehouse into Parquet.
    Sql {
        sql: String,
        warehouse: Option<String>,
    },
    /// A path where the notebook may write a Parquet file to load.
    Stage,
    /// Load a staged Parquet file into a warehouse table.
    Write {
        path: String,
        table: String,
        warehouse: Option<String>,
        mode: String,
    },
    Params,
    Output {
        values: Value,
    },
    /// Raise a custom event that schedules can wait for (ADR-0054).
    Emit {
        event: String,
    },
}

/// The request in an input prompt, if it is one. `Some(Err)` for a request
/// the app does not understand.
pub fn parse_prompt(prompt: &str) -> Option<KernelResult<SdkRequest>> {
    let body = prompt.strip_prefix(MARKER)?;
    Some(
        serde_json::from_str(body)
            .map_err(|e| KernelError::Invalid(format!("hds request not understood: {e}"))),
    )
}

pub fn reply_ok(value: Value) -> String {
    json!({ "ok": value }).to_string()
}

pub fn reply_err(message: &str) -> String {
    json!({ "error": message }).to_string()
}

/// Write the module to `<dir>/hds/__init__.py` (replacing an older copy)
/// and return `dir`, the folder to put on `PYTHONPATH`.
pub fn install(dir: &Path) -> KernelResult<PathBuf> {
    let pkg = dir.join("hds");
    fs::create_dir_all(&pkg).map_err(|e| KernelError::io(&pkg, e))?;
    let file = pkg.join("__init__.py");
    if fs::read_to_string(&file).ok().as_deref() != Some(SDK_SOURCE) {
        fs::write(&file, SDK_SOURCE).map_err(|e| KernelError::io(&file, e))?;
    }
    Ok(dir.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_are_parsed() {
        assert!(parse_prompt("Your name? ").is_none());
        let r = parse_prompt(&format!(
            "{MARKER}{{\"op\":\"table\",\"name\":\"sales.orders\"}}"
        ))
        .expect("hds")
        .expect("valid");
        assert_eq!(
            r,
            SdkRequest::Table {
                name: "sales.orders".into(),
                warehouse: None,
                limit: None
            }
        );
        assert!(
            parse_prompt(&format!("{MARKER}{{\"op\":\"rm_rf\"}}"))
                .expect("hds")
                .is_err()
        );
        assert_eq!(reply_ok(json!(1)), r#"{"ok":1}"#);
    }

    #[test]
    fn install_writes_the_module() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = install(dir.path()).expect("install");
        let text = std::fs::read_to_string(p.join("hds").join("__init__.py")).expect("read");
        assert!(text.contains("def table("));
    }
}
