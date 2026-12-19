//! Diffs for the Source Control panel: unified line hunks for text files,
//! and for Jupyter notebooks a cell-by-cell comparison of their parsed JSON.

use serde::{Deserialize, Serialize};
use similar::{Algorithm, ChangeTag, DiffOp, TextDiff, capture_diff_slices};

use crate::scan::is_binary;

/// Files larger than this are not compared line by line.
pub const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// `' '` context, `'+'` added, `'-'` removed.
    pub kind: char,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellStatus {
    Added,
    Removed,
    Modified,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellDiff {
    pub status: CellStatus,
    /// Position of the cell in the old and new notebook (0-based).
    pub old_index: Option<u32>,
    pub new_index: Option<u32>,
    /// `code`, `markdown` or `raw`.
    pub cell_type: String,
    /// Line hunks of the cell's source (all of it for added or removed cells).
    pub hunks: Vec<Hunk>,
    /// The cell's outputs differ. Outputs are not shown line by line.
    pub outputs_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileDiff {
    Text {
        hunks: Vec<Hunk>,
        added: u32,
        removed: u32,
    },
    Notebook {
        cells: Vec<CellDiff>,
        /// Notebook-level metadata (kernel, language) changed.
        metadata_changed: bool,
    },
    Binary {
        old_size: u64,
        new_size: u64,
    },
    TooLarge {
        old_size: u64,
        new_size: u64,
    },
}

/// Compare two versions of a file; `None` means the file does not exist on
/// that side.
pub fn diff_contents(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> FileDiff {
    let (o, n) = (old.unwrap_or_default(), new.unwrap_or_default());
    let sizes = (o.len() as u64, n.len() as u64);
    if is_binary(o) || is_binary(n) {
        return FileDiff::Binary {
            old_size: sizes.0,
            new_size: sizes.1,
        };
    }
    if o.len() > MAX_DIFF_BYTES || n.len() > MAX_DIFF_BYTES {
        return FileDiff::TooLarge {
            old_size: sizes.0,
            new_size: sizes.1,
        };
    }
    let (ot, nt) = (String::from_utf8_lossy(o), String::from_utf8_lossy(n));
    if path.ends_with(".ipynb")
        && let Some(d) = notebook_diff(old.map(|_| ot.as_ref()), new.map(|_| nt.as_ref()))
    {
        return d;
    }
    let hunks = line_hunks(&ot, &nt, 3);
    let (mut added, mut removed) = (0, 0);
    for l in hunks.iter().flat_map(|h| &h.lines) {
        match l.kind {
            '+' => added += 1,
            '-' => removed += 1,
            _ => {}
        }
    }
    FileDiff::Text {
        hunks,
        added,
        removed,
    }
}

/// Unified hunks with `context` lines around each change.
pub fn line_hunks(old: &str, new: &str, context: usize) -> Vec<Hunk> {
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .diff_lines(old, new);
    let mut out = Vec::new();
    for group in diff.grouped_ops(context) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old_start = first.old_range().start;
        let new_start = first.new_range().start;
        let old_len = last.old_range().end - old_start;
        let new_len = last.new_range().end - new_start;
        let mut lines = Vec::new();
        for op in &group {
            for change in diff.iter_changes(op) {
                let kind = match change.tag() {
                    ChangeTag::Equal => ' ',
                    ChangeTag::Insert => '+',
                    ChangeTag::Delete => '-',
                };
                lines.push(DiffLine {
                    kind,
                    old_line: change.old_index().and_then(|i| u32::try_from(i + 1).ok()),
                    new_line: change.new_index().and_then(|i| u32::try_from(i + 1).ok()),
                    text: change.value().trim_end_matches(['\n', '\r']).to_string(),
                });
            }
        }
        out.push(Hunk {
            header: format!(
                "@@ -{},{} +{},{} @@",
                old_start + usize::from(old_len > 0),
                old_len,
                new_start + usize::from(new_len > 0),
                new_len
            ),
            lines,
        });
    }
    out
}

struct Cell {
    id: Option<String>,
    cell_type: String,
    source: String,
    outputs: String,
}

fn source_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts.iter().filter_map(|p| p.as_str()).collect(),
        _ => String::new(),
    }
}

/// Parse a notebook; `None` if it is not nbformat JSON.
fn cells(text: &str) -> Option<(Vec<Cell>, String)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let list = v.get("cells")?.as_array()?;
    let cells = list
        .iter()
        .map(|c| Cell {
            id: c.get("id").and_then(|i| i.as_str()).map(str::to_string),
            cell_type: c
                .get("cell_type")
                .and_then(|t| t.as_str())
                .unwrap_or("code")
                .to_string(),
            source: c.get("source").map(source_text).unwrap_or_default(),
            outputs: c.get("outputs").map(|o| o.to_string()).unwrap_or_default(),
        })
        .collect();
    let meta = v.get("metadata").map(|m| m.to_string()).unwrap_or_default();
    Some((cells, meta))
}

fn whole(cell: &Cell, kind: char) -> Vec<Hunk> {
    if cell.source.is_empty() {
        return Vec::new();
    }
    let (old, new) = if kind == '+' {
        ("", cell.source.as_str())
    } else {
        (cell.source.as_str(), "")
    };
    line_hunks(old, new, 0)
}

fn notebook_diff(old: Option<&str>, new: Option<&str>) -> Option<FileDiff> {
    let (old_cells, old_meta) = match old {
        Some(t) => cells(t)?,
        None => (Vec::new(), String::new()),
    };
    let (new_cells, new_meta) = match new {
        Some(t) => cells(t)?,
        None => (Vec::new(), String::new()),
    };
    // Cells are matched by id when both sides have ids, otherwise by their
    // source text; unmatched cells in the same place count as modified.
    let key = |c: &Cell| match &c.id {
        Some(id) if old_cells.iter().chain(&new_cells).all(|x| x.id.is_some()) => {
            format!("id:{id}")
        }
        _ => format!("src:{}:{}", c.cell_type, c.source),
    };
    let ok: Vec<String> = old_cells.iter().map(key).collect();
    let nk: Vec<String> = new_cells.iter().map(key).collect();
    let mut out = Vec::new();
    let pair = |out: &mut Vec<CellDiff>, i: usize, j: usize| {
        let (a, b) = (&old_cells[i], &new_cells[j]);
        let hunks = line_hunks(&a.source, &b.source, 2);
        let outputs_changed = a.outputs != b.outputs;
        let same = hunks.is_empty() && !outputs_changed && a.cell_type == b.cell_type;
        out.push(CellDiff {
            status: if same {
                CellStatus::Unchanged
            } else {
                CellStatus::Modified
            },
            old_index: u32::try_from(i).ok(),
            new_index: u32::try_from(j).ok(),
            cell_type: b.cell_type.clone(),
            hunks,
            outputs_changed,
        });
    };
    let removed = |out: &mut Vec<CellDiff>, i: usize| {
        out.push(CellDiff {
            status: CellStatus::Removed,
            old_index: u32::try_from(i).ok(),
            new_index: None,
            cell_type: old_cells[i].cell_type.clone(),
            hunks: whole(&old_cells[i], '-'),
            outputs_changed: false,
        });
    };
    let added = |out: &mut Vec<CellDiff>, j: usize| {
        out.push(CellDiff {
            status: CellStatus::Added,
            old_index: None,
            new_index: u32::try_from(j).ok(),
            cell_type: new_cells[j].cell_type.clone(),
            hunks: whole(&new_cells[j], '+'),
            outputs_changed: false,
        });
    };
    for op in capture_diff_slices(Algorithm::Myers, &ok, &nk) {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for k in 0..len {
                    pair(&mut out, old_index + k, new_index + k);
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => (old_index..old_index + old_len).for_each(|i| removed(&mut out, i)),
            DiffOp::Insert {
                new_index, new_len, ..
            } => (new_index..new_index + new_len).for_each(|j| added(&mut out, j)),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let both = old_len.min(new_len);
                for k in 0..both {
                    pair(&mut out, old_index + k, new_index + k);
                }
                (old_index + both..old_index + old_len).for_each(|i| removed(&mut out, i));
                (new_index + both..new_index + new_len).for_each(|j| added(&mut out, j));
            }
        }
    }
    Some(FileDiff::Notebook {
        cells: out,
        metadata_changed: old.is_some() && new.is_some() && old_meta != new_meta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_hunks_number_lines_and_count_changes() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\n";
        let new = "a\nb\nC\nd\ne\nf\ng\nh\ni\n";
        let FileDiff::Text {
            hunks,
            added,
            removed,
        } = diff_contents("x.txt", Some(old.as_bytes()), Some(new.as_bytes()))
        else {
            panic!("text")
        };
        assert_eq!((added, removed), (2, 1));
        // The two changes are six lines apart, so their context joins them.
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].header, "@@ -1,8 +1,9 @@");
        let changed: Vec<_> = hunks[0].lines.iter().filter(|l| l.kind != ' ').collect();
        assert_eq!(changed[0].kind, '-');
        assert_eq!(
            (changed[0].old_line, changed[0].text.as_str()),
            (Some(3), "c")
        );
        assert_eq!(
            (changed[1].new_line, changed[1].text.as_str()),
            (Some(3), "C")
        );
        assert_eq!(hunks[0].lines.last().map(|l| l.text.as_str()), Some("i"));
        let far = line_hunks(
            "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n",
            "x\n2\n3\n4\n5\n6\n7\n8\n9\ny\n",
            1,
        );
        assert_eq!(far.len(), 2);
        assert_eq!(far[1].header, "@@ -9,2 +9,2 @@");
    }

    #[test]
    fn new_and_deleted_files_and_binaries() {
        let FileDiff::Text { added, .. } = diff_contents("n.sql", None, Some(b"select 1\n")) else {
            panic!("text")
        };
        assert_eq!(added, 1);
        assert!(matches!(
            diff_contents("a.bin", Some(b"x\0y"), Some(b"x\0z")),
            FileDiff::Binary { .. }
        ));
    }

    fn nb(cells: &[(&str, &str, &str, &str)]) -> String {
        let cells: Vec<serde_json::Value> = cells
            .iter()
            .map(|(id, t, src, out)| {
                serde_json::json!({
                    "id": id, "cell_type": t, "metadata": {},
                    "source": src.split_inclusive('\n').collect::<Vec<_>>(),
                    "outputs": if out.is_empty() { serde_json::json!([]) } else { serde_json::json!([{"output_type": "stream", "text": out}]) }
                })
            })
            .collect();
        serde_json::json!({"cells": cells, "metadata": {"kernelspec": {"name": "python3"}}, "nbformat": 4, "nbformat_minor": 5}).to_string()
    }

    #[test]
    fn notebooks_are_compared_cell_by_cell() {
        let old = nb(&[
            ("a", "markdown", "# Sales\n", ""),
            ("b", "code", "df = load()\ndf.head()\n", "rows"),
            ("c", "code", "print(1)\n", "1"),
        ]);
        let new = nb(&[
            ("a", "markdown", "# Sales\n", ""),
            ("b", "code", "df = load()\ndf.tail()\n", "rows"),
            ("d", "code", "plot(df)\n", ""),
            ("c", "code", "print(1)\n", "2"),
        ]);
        let FileDiff::Notebook {
            cells,
            metadata_changed,
        } = diff_contents("s.ipynb", Some(old.as_bytes()), Some(new.as_bytes()))
        else {
            panic!("notebook")
        };
        assert!(!metadata_changed);
        let status: Vec<_> = cells.iter().map(|c| c.status.clone()).collect();
        assert_eq!(
            status,
            vec![
                CellStatus::Unchanged,
                CellStatus::Modified,
                CellStatus::Added,
                CellStatus::Modified
            ]
        );
        assert!(!cells[1].outputs_changed);
        assert!(
            cells[1].hunks[0]
                .lines
                .iter()
                .any(|l| l.kind == '+' && l.text == "df.tail()")
        );
        assert_eq!(cells[2].new_index, Some(2));
        assert!(cells[3].hunks.is_empty() && cells[3].outputs_changed);
    }

    #[test]
    fn a_notebook_that_does_not_parse_falls_back_to_text() {
        assert!(matches!(
            diff_contents("bad.ipynb", Some(b"{"), Some(b"{}")),
            FileDiff::Text { .. }
        ));
    }
}
