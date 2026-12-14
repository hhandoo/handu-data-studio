//! Text and log viewer backend: pages lines by byte offset so a multi-GB log
//! is never loaded fully. Invalid UTF-8 is replaced, not rejected.

use crate::error::{FileEngineError, FileEngineResult};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

/// Longest single line returned; longer lines are cut (and flagged).
pub const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPage {
    pub start_offset: u64,
    /// Byte offset to request the next page from; `None` at end of file.
    pub next_offset: Option<u64>,
    pub lines: Vec<String>,
    pub truncated_lines: u32,
    pub file_size: u64,
}

pub fn read_lines(path: &Path, start_offset: u64, max_lines: u32) -> FileEngineResult<TextPage> {
    let file = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FileEngineError::NotFound(path.display().to_string()),
        _ => FileEngineError::io(path, e),
    })?;
    let file_size = file
        .metadata()
        .map_err(|e| FileEngineError::io(path, e))?
        .len();
    let mut reader = BufReader::new(file);
    let start = start_offset.min(file_size);
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|e| FileEngineError::io(path, e))?;

    let mut lines = Vec::new();
    let mut truncated_lines = 0;
    let mut pos = start;
    let mut buf = Vec::new();
    while lines.len() < max_lines.max(1) as usize {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| FileEngineError::io(path, e))?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            buf.pop();
        }
        if buf.len() > MAX_LINE_BYTES {
            buf.truncate(MAX_LINE_BYTES);
            truncated_lines += 1;
        }
        lines.push(String::from_utf8_lossy(&buf).into_owned());
    }
    Ok(TextPage {
        start_offset: start,
        next_offset: (pos < file_size).then_some(pos),
        lines,
        truncated_lines,
        file_size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_through_file() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = d.path().join("app.log");
        let body: String = (0..100).map(|i| format!("line {i}\r\n")).collect();
        std::fs::write(&p, body).expect("write");
        let a = read_lines(&p, 0, 40).expect("a");
        assert_eq!(a.lines.len(), 40);
        assert_eq!(a.lines[39], "line 39");
        let b = read_lines(&p, a.next_offset.expect("more"), 100).expect("b");
        assert_eq!(b.lines.len(), 60);
        assert_eq!(b.lines[0], "line 40");
        assert!(b.next_offset.is_none());
    }

    #[test]
    fn invalid_utf8_is_replaced() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = d.path().join("bin.txt");
        std::fs::write(&p, [b'o', b'k', 0xff, b'\n']).expect("write");
        let page = read_lines(&p, 0, 10).expect("read");
        assert_eq!(page.lines[0], "ok\u{fffd}");
    }
}
