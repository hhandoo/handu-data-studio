//! Text and log viewer backend: pages lines by byte offset so a multi-GB log
//! is never loaded fully. Invalid UTF-8 is replaced, not rejected.

use crate::error::{FileEngineError, FileEngineResult};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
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

/// Most lines returned in one page.
pub const MAX_PAGE_LINES: u32 = 10_000;

/// Most bytes of text returned in one page (lines are cut first).
pub const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// Skip to just after the next `\n` (or the end of the file) without
/// keeping what is skipped; returns the number of bytes skipped.
fn skip_line(reader: &mut impl BufRead) -> std::io::Result<u64> {
    let mut skipped = 0u64;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(skipped);
        }
        if let Some(i) = buf.iter().position(|b| *b == b'\n') {
            reader.consume(i + 1);
            return Ok(skipped + i as u64 + 1);
        }
        let n = buf.len();
        reader.consume(n);
        skipped += n as u64;
    }
}

/// Read a page of at most `max_lines` lines (and [`MAX_PAGE_LINES`],
/// [`MAX_PAGE_BYTES`]) from `start_offset`. Memory stays bounded whatever
/// the file holds: a line longer than [`MAX_LINE_BYTES`] is cut and the
/// rest of it skipped unread into memory. Only regular files are read, so a
/// link to a device or a pipe cannot make the viewer wait forever.
pub fn read_lines(path: &Path, start_offset: u64, max_lines: u32) -> FileEngineResult<TextPage> {
    // Opened without blocking, then checked on the handle (F62).
    let file = hds_core::fs_guard::open_regular(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FileEngineError::NotFound(path.display().to_string()),
        _ => FileEngineError::io(path, e),
    })?;
    let meta = file.metadata().map_err(|e| FileEngineError::io(path, e))?;
    if !meta.is_file() {
        return Err(FileEngineError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"),
        ));
    }
    let file_size = meta.len();
    let mut reader = BufReader::new(file);
    let start = start_offset.min(file_size);
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|e| FileEngineError::io(path, e))?;

    let io = |e| FileEngineError::io(path, e);
    let max_lines = max_lines.clamp(1, MAX_PAGE_LINES) as usize;
    let mut lines = Vec::new();
    let mut truncated_lines = 0;
    let mut page_bytes = 0usize;
    let mut pos = start;
    let mut buf = Vec::new();
    while lines.len() < max_lines && page_bytes < MAX_PAGE_BYTES {
        buf.clear();
        // One byte over the limit tells a cut line from one that fits.
        let n = (&mut reader)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut buf)
            .map_err(io)?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        if buf.last() != Some(&b'\n') && n > MAX_LINE_BYTES {
            pos += skip_line(&mut reader).map_err(io)?;
            buf.truncate(MAX_LINE_BYTES);
            truncated_lines += 1;
        }
        while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            buf.pop();
        }
        page_bytes += buf.len();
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
    fn a_huge_line_is_cut_without_being_read_into_memory() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = d.path().join("one-line.json");
        // 3 MiB on one line, then two short lines.
        let mut body = vec![b'x'; 3 * 1024 * 1024];
        body.extend_from_slice(b"\nsecond\r\nthird");
        std::fs::write(&p, &body).expect("write");
        let page = read_lines(&p, 0, 1_000_000).expect("page");
        assert_eq!(page.lines.len(), 3);
        assert_eq!(page.lines[0].len(), MAX_LINE_BYTES);
        assert_eq!(page.truncated_lines, 1);
        assert_eq!(page.lines[1], "second");
        assert_eq!(page.lines[2], "third");
        assert!(page.next_offset.is_none());
        // A line of exactly the limit is not cut.
        let exact = d.path().join("exact.txt");
        let mut body = vec![b'y'; MAX_LINE_BYTES];
        body.extend_from_slice(b"\nz\n");
        std::fs::write(&exact, &body).expect("write");
        let page = read_lines(&exact, 0, 10).expect("page");
        assert_eq!((page.lines.len(), page.truncated_lines), (2, 0));
        assert_eq!(page.lines[1], "z");
    }

    #[test]
    fn pages_are_bounded_and_only_regular_files_are_read() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = d.path().join("many.log");
        let body: String = (0..(MAX_PAGE_LINES + 5))
            .map(|i| format!("{i}\n"))
            .collect();
        std::fs::write(&p, body).expect("write");
        let page = read_lines(&p, 0, u32::MAX).expect("page");
        assert_eq!(page.lines.len(), MAX_PAGE_LINES as usize);
        assert!(page.next_offset.is_some());
        assert!(read_lines(d.path(), 0, 10).is_err(), "a folder");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/dev/zero", d.path().join("zero")).expect("link");
            assert!(
                read_lines(&d.path().join("zero"), 0, 10).is_err(),
                "a device"
            );
        }
    }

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
