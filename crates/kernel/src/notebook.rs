//! `.ipynb` files (nbformat 4). Files are read from 4.0 to 4.5 and written
//! as 4.5 with cell ids, sorted keys, one-space indentation and sources as
//! line lists, as Jupyter writes them, so diffs stay small. Metadata the
//! app does not use is kept as it was.
//!
//! SQL cells are code cells with `metadata.hds.language = "sql"`; other
//! Jupyter front ends show them as code.

use std::fs;
use std::io::Write;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::error::{KernelError, KernelResult};

/// Larger files are refused rather than parsed into memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellType {
    Code,
    Sql,
    Markdown,
    Raw,
}

impl CellType {
    pub fn as_str(self) -> &'static str {
        match self {
            CellType::Code => "code",
            CellType::Sql => "sql",
            CellType::Markdown => "markdown",
            CellType::Raw => "raw",
        }
    }

    pub fn parse(s: &str) -> KernelResult<Self> {
        Ok(match s {
            "code" => CellType::Code,
            "sql" => CellType::Sql,
            "markdown" => CellType::Markdown,
            "raw" => CellType::Raw,
            other => return Err(KernelError::Invalid(format!("unknown cell type {other:?}"))),
        })
    }

    pub fn runs(self) -> bool {
        matches!(self, CellType::Code | CellType::Sql)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub id: String,
    pub cell_type: CellType,
    pub source: String,
    pub metadata: Map<String, Value>,
    pub execution_count: Option<i64>,
    pub outputs: Vec<Value>,
    /// Markdown and raw cell attachments, kept as they were.
    pub attachments: Option<Value>,
}

impl Cell {
    pub fn new(cell_type: CellType, source: &str) -> Self {
        let mut metadata = Map::new();
        if cell_type == CellType::Sql {
            metadata.insert("hds".into(), json!({"language": "sql"}));
        }
        Self {
            id: new_cell_id(),
            cell_type,
            source: source.to_string(),
            metadata,
            execution_count: None,
            outputs: Vec::new(),
            attachments: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notebook {
    pub cells: Vec<Cell>,
    pub metadata: Map<String, Value>,
}

pub fn new_cell_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn valid_cell_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn source_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

fn lines_of(s: &str) -> Value {
    Value::Array(
        s.split_inclusive('\n')
            .map(|l| Value::String(l.to_string()))
            .collect(),
    )
}

/// Stream text and mime bundles are also stored as line lists in files.
fn normalise_output(mut o: Value) -> Value {
    if let Some(t) = o.get("text").filter(|t| t.is_array()) {
        o["text"] = Value::String(source_of(Some(t)));
    }
    if let Some(data) = o.get_mut("data").and_then(Value::as_object_mut) {
        for (mime, v) in data.iter_mut() {
            if v.is_array() && !mime.ends_with("json") {
                *v = Value::String(source_of(Some(v)));
            }
        }
    }
    o
}

fn output_for_file(o: &Value) -> Value {
    let mut o = o.clone();
    if let Some(t) = o.get("text").and_then(Value::as_str) {
        o["text"] = lines_of(t);
    }
    if let Some(data) = o.get_mut("data").and_then(Value::as_object_mut) {
        for (mime, v) in data.iter_mut() {
            let textual = mime.starts_with("text/") || mime == "image/svg+xml";
            if let (true, Some(s)) = (textual, v.as_str()) {
                *v = lines_of(s);
            }
        }
    }
    o
}

impl Notebook {
    /// An empty notebook for the Python 3 kernel.
    pub fn new() -> Self {
        let mut metadata = Map::new();
        metadata.insert(
            "kernelspec".into(),
            json!({"display_name": "Python 3", "language": "python", "name": "python3"}),
        );
        metadata.insert("language_info".into(), json!({"name": "python"}));
        Self {
            cells: vec![Cell::new(CellType::Code, "")],
            metadata,
        }
    }

    pub fn parse(text: &str) -> KernelResult<Self> {
        let v: Value =
            serde_json::from_str(text).map_err(|e| KernelError::Notebook(e.to_string()))?;
        let major = v.get("nbformat").and_then(Value::as_u64).unwrap_or(0);
        if major != 4 {
            return Err(KernelError::Notebook(format!(
                "nbformat {major} is not supported; convert it to version 4 with Jupyter first"
            )));
        }
        let metadata = v
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let raw_cells = v
            .get("cells")
            .and_then(Value::as_array)
            .ok_or_else(|| KernelError::Notebook("it has no cell list".into()))?;
        let mut cells = Vec::with_capacity(raw_cells.len());
        let mut seen = std::collections::HashSet::new();
        for c in raw_cells {
            let meta = c
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let cell_type = match c.get("cell_type").and_then(Value::as_str) {
                Some("code") => {
                    let sql = meta
                        .get("hds")
                        .and_then(|h| h.get("language"))
                        .and_then(Value::as_str)
                        == Some("sql");
                    if sql { CellType::Sql } else { CellType::Code }
                }
                Some("markdown") => CellType::Markdown,
                Some("raw") => CellType::Raw,
                other => {
                    return Err(KernelError::Notebook(format!(
                        "unknown cell type {:?}",
                        other.unwrap_or("")
                    )));
                }
            };
            // Ids are added (format 4.5) or replaced when missing, invalid or repeated.
            let mut id = c
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| valid_cell_id(id))
                .map(str::to_string)
                .unwrap_or_else(new_cell_id);
            while !seen.insert(id.clone()) {
                id = new_cell_id();
            }
            cells.push(Cell {
                id,
                cell_type,
                source: source_of(c.get("source")),
                metadata: meta,
                execution_count: c.get("execution_count").and_then(Value::as_i64),
                outputs: c
                    .get("outputs")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().cloned().map(normalise_output).collect())
                    .unwrap_or_default(),
                attachments: c.get("attachments").cloned(),
            });
        }
        Ok(Self { cells, metadata })
    }

    pub fn read(path: &Path) -> KernelResult<Self> {
        let bytes = read_regular_bounded(path, MAX_FILE_BYTES)
            .map_err(|e| KernelError::io(path, e))?
            .ok_or_else(|| {
                KernelError::Notebook(format!(
                    "the file is larger than {} MB",
                    MAX_FILE_BYTES / 1024 / 1024
                ))
            })?;
        let text = String::from_utf8(bytes)
            .map_err(|_| KernelError::Notebook("the file is not UTF-8 text".into()))?;
        Self::parse(&text)
    }

    pub fn to_value(&self) -> Value {
        let cells: Vec<Value> = self
            .cells
            .iter()
            .map(|c| {
                let mut o = Map::new();
                o.insert("id".into(), json!(c.id));
                o.insert(
                    "cell_type".into(),
                    json!(match c.cell_type {
                        CellType::Code | CellType::Sql => "code",
                        CellType::Markdown => "markdown",
                        CellType::Raw => "raw",
                    }),
                );
                o.insert("metadata".into(), Value::Object(c.metadata.clone()));
                o.insert("source".into(), lines_of(&c.source));
                if c.cell_type.runs() {
                    o.insert("execution_count".into(), json!(c.execution_count));
                    o.insert(
                        "outputs".into(),
                        Value::Array(c.outputs.iter().map(output_for_file).collect()),
                    );
                } else if let Some(a) = &c.attachments {
                    o.insert("attachments".into(), a.clone());
                }
                Value::Object(o)
            })
            .collect();
        json!({
            "cells": cells,
            "metadata": self.metadata,
            "nbformat": 4,
            "nbformat_minor": 5,
        })
    }

    /// The file text: sorted keys, one-space indent, trailing newline.
    pub fn to_file_text(&self) -> KernelResult<String> {
        let v = sort_keys(self.to_value());
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        serde::Serialize::serialize(&v, &mut ser)
            .map_err(|e| KernelError::Notebook(e.to_string()))?;
        buf.push(b'\n');
        String::from_utf8(buf).map_err(|e| KernelError::Notebook(e.to_string()))
    }

    /// Write atomically: a temporary file in the same folder, then rename.
    pub fn write(&self, path: &Path) -> KernelResult<()> {
        let text = self.to_file_text()?;
        let dir = path
            .parent()
            .ok_or_else(|| KernelError::Invalid("the notebook path has no folder".into()))?;
        fs::create_dir_all(dir).map_err(|e| KernelError::io(dir, e))?;
        // Randomly named and created exclusively, never a guessable name
        // that could already exist as a link (HDS-087).
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| KernelError::io(dir, e))?;
        tmp.write_all(text.as_bytes())
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| KernelError::io(tmp.path(), e))?;
        tmp.persist(path)
            .map(|_| ())
            .map_err(|e| KernelError::io(path, e.error))
    }

    /// A hash of what can run: the type and source of every code and SQL
    /// cell, in order, the notebook's parameters (`hds.params()`), which
    /// trusted code reads, and its default warehouse and Python environment
    /// (`metadata.hds.warehouse` and `.environment`), which decide where
    /// that code reads and writes and what runs it (F27). Outputs, markdown
    /// and other metadata do not count. A notebook without a warehouse or
    /// environment hashes as in earlier versions, so trust and schedule
    /// pins recorded then stay valid.
    pub fn code_fingerprint(&self) -> String {
        let mut h = Sha256::new();
        for c in self.cells.iter().filter(|c| c.cell_type.runs()) {
            h.update(c.cell_type.as_str().as_bytes());
            h.update([0]);
            h.update((c.source.len() as u64).to_le_bytes());
            h.update(c.source.as_bytes());
        }
        if let Some(p) = self.metadata.get("hds").and_then(|m| m.get("parameters")) {
            let canonical = sort_keys(p.clone()).to_string();
            h.update(b"parameters\0");
            h.update((canonical.len() as u64).to_le_bytes());
            h.update(canonical.as_bytes());
        }
        for key in ["warehouse", "environment"] {
            if let Some(v) = self.metadata.get("hds").and_then(|m| m.get(key)) {
                let canonical = sort_keys(v.clone()).to_string();
                h.update(key.as_bytes());
                h.update([0]);
                h.update((canonical.len() as u64).to_le_bytes());
                h.update(canonical.as_bytes());
            }
        }
        hex::encode(h.finalize())
    }

    pub fn cell(&self, id: &str) -> Option<&Cell> {
        self.cells.iter().find(|c| c.id == id)
    }
}

impl Default for Notebook {
    fn default() -> Self {
        Self::new()
    }
}

fn sort_keys(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> = m.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sort_keys(v)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// Read at most `max` bytes of a regular file (`None` when it is larger).
/// A symlink to a device or a pipe (`/dev/zero`, a FIFO) in a shared project
/// is refused instead of read without end.
fn read_regular_bounded(path: &Path, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    if !fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

#[cfg(test)]
mod tests {

    /// HDS-073: a notebook that is a symlink to a device is refused.
    #[cfg(unix)]
    #[test]
    fn a_notebook_that_is_not_a_regular_file_is_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let link = dir.path().join("zero.ipynb");
        std::os::unix::fs::symlink("/dev/zero", &link).expect("link");
        assert!(Notebook::read(&link).is_err());
    }

    use super::*;

    const OLD: &str = r##"{
 "cells": [
  {"cell_type": "markdown", "metadata": {}, "source": ["# Title\n", "text"]},
  {"cell_type": "code", "execution_count": 3, "metadata": {"tags": ["x"]},
   "outputs": [{"name": "stdout", "output_type": "stream", "text": ["1\n", "2\n"]},
               {"data": {"text/plain": ["a\n", "b"], "image/png": "iVBOR"}, "metadata": {},
                "output_type": "display_data"}],
   "source": "print(1)\nprint(2)"},
  {"cell_type": "code", "id": "sql1", "execution_count": null,
   "metadata": {"hds": {"language": "sql"}}, "outputs": [], "source": "select 1"}
 ],
 "metadata": {"custom": {"keep": true}},
 "nbformat": 4, "nbformat_minor": 2
}"##;

    #[test]
    fn reads_old_files_and_writes_4_5() {
        let nb = Notebook::parse(OLD).expect("parse");
        assert_eq!(nb.cells.len(), 3);
        assert_eq!(nb.cells[0].cell_type, CellType::Markdown);
        assert_eq!(nb.cells[0].source, "# Title\ntext");
        assert_eq!(nb.cells[1].outputs[0]["text"], "1\n2\n");
        assert_eq!(nb.cells[1].outputs[1]["data"]["text/plain"], "a\nb");
        assert_eq!(nb.cells[2].cell_type, CellType::Sql);
        assert_eq!(nb.cells[2].id, "sql1");
        assert!(valid_cell_id(&nb.cells[0].id), "ids are added");

        let text = nb.to_file_text().expect("text");
        assert!(text.contains("\"nbformat_minor\": 5"));
        assert!(text.contains("\n \"cells\": ["), "one-space indent");
        assert!(text.ends_with("}\n"));
        let back = Notebook::parse(&text).expect("reparse");
        assert_eq!(back, nb, "a round trip keeps everything");
        assert_eq!(back.metadata["custom"]["keep"], true);
    }

    #[test]
    fn refuses_other_formats_and_repeated_ids() {
        assert!(Notebook::parse(r#"{"nbformat": 3, "worksheets": []}"#).is_err());
        assert!(Notebook::parse("not json").is_err());
        let nb = Notebook::parse(
            r#"{"nbformat": 4, "nbformat_minor": 5, "metadata": {}, "cells": [
              {"cell_type": "code", "id": "a", "metadata": {}, "outputs": [], "source": "", "execution_count": null},
              {"cell_type": "code", "id": "a", "metadata": {}, "outputs": [], "source": "", "execution_count": null}]}"#,
        )
        .expect("parse");
        assert_ne!(nb.cells[0].id, nb.cells[1].id);
    }

    #[test]
    fn fingerprint_counts_only_code() {
        let mut nb = Notebook::parse(OLD).expect("parse");
        let f = nb.code_fingerprint();
        nb.cells[0].source = "changed markdown".into();
        nb.cells[1].outputs.clear();
        assert_eq!(nb.code_fingerprint(), f);
        nb.cells[2].source = "select 2".into();
        assert_ne!(nb.code_fingerprint(), f);
        // Parameters change what trusted code does; other metadata does not.
        let f = nb.code_fingerprint();
        nb.metadata.insert("title".into(), json!("anything"));
        assert_eq!(nb.code_fingerprint(), f);
        nb.metadata.insert(
            "hds".into(),
            json!({"parameters": {"table": "orders", "days": 7}}),
        );
        let with = nb.code_fingerprint();
        assert_ne!(with, f);
        nb.metadata.insert(
            "hds".into(),
            json!({"parameters": {"days": 7, "table": "orders"}}),
        );
        assert_eq!(nb.code_fingerprint(), with, "key order does not matter");
        nb.metadata.insert(
            "hds".into(),
            json!({"parameters": {"table": "customers", "days": 7}}),
        );
        assert_ne!(nb.code_fingerprint(), with);
    }

    /// F27/F48: the notebook's default warehouse and Python environment
    /// decide where trusted code reads and writes and which interpreter
    /// runs it, so a change to them needs review again (and breaks a
    /// schedule's pin). A notebook without them keeps the fingerprint
    /// earlier versions recorded, so its trust and pins stay valid.
    #[test]
    fn fingerprint_covers_the_warehouse_and_the_environment() {
        let mut nb = Notebook::parse(OLD).expect("parse");
        // What earlier versions computed for this notebook, without and
        // with parameters.
        assert_eq!(
            nb.code_fingerprint(),
            "03562c22c59704c00ffa18bb63069a3a7e095a575733ab0779710072b7c5b509"
        );
        nb.metadata
            .insert("hds".into(), json!({"parameters": {"days": 7}}));
        assert_eq!(
            nb.code_fingerprint(),
            "6d416eb2ebcc409103a26c706e1301b0bddf10df1c293c125419cced4709ec01"
        );
        let base = nb.code_fingerprint();
        let mut seen = std::collections::BTreeSet::from([base.clone()]);
        for hds in [
            json!({"parameters": {"days": 7}, "warehouse": "scratch"}),
            json!({"parameters": {"days": 7}, "warehouse": "prod"}),
            json!({"parameters": {"days": 7}, "environment": "analytics"}),
            json!({"parameters": {"days": 7}, "environment": "other"}),
            json!({"parameters": {"days": 7}, "warehouse": "prod", "environment": "other"}),
            // The same words in another field are another notebook.
            json!({"parameters": {"days": 7}, "warehouse": "other"}),
        ] {
            nb.metadata.insert("hds".into(), hds.clone());
            assert!(
                seen.insert(nb.code_fingerprint()),
                "{hds} has its own fingerprint"
            );
        }
        // Other `hds` metadata still does not count.
        nb.metadata.insert(
            "hds".into(),
            json!({"parameters": {"days": 7}, "layout": "wide"}),
        );
        assert_eq!(nb.code_fingerprint(), base);
    }

    #[test]
    fn writes_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("a.ipynb");
        Notebook::new().write(&p).expect("write");
        let nb = Notebook::read(&p).expect("read");
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 1);
    }
}
