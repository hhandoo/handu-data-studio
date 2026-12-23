//! File type detection and viewer selection.

use crate::error::{FileEngineError, FileEngineResult};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Csv,
    Tsv,
    Parquet,
    Json,
    JsonLines,
    Xlsx,
    Xls,
    Ods,
    Xml,
    Yaml,
    Text,
    Log,
    Avro,
    Orc,
    ArrowIpc,
    Sqlite,
    DuckDb,
    Pdf,
    Image,
    Zip,
    Unknown,
}

/// Which viewer the UI should use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewerKind {
    /// Paged data grid backed by DuckDB.
    Table,
    /// Workbook with sheet tabs.
    Spreadsheet,
    /// Paged plain-text viewer (also used for XML / YAML source).
    Text,
    /// Rendered natively by the UI.
    Image,
    /// Local database file (SQLite / DuckDB): browse tables read-only.
    Database,
    /// Recognised, but no viewer exists yet in this build.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    pub kind: FileKind,
    pub viewer: ViewerKind,
    pub size_bytes: u64,
    /// Present when `viewer` is `Unsupported`: what the user can do instead.
    pub note: Option<String>,
}

impl FileKind {
    pub fn label(self) -> &'static str {
        match self {
            FileKind::Csv => "CSV",
            FileKind::Tsv => "TSV",
            FileKind::Parquet => "Parquet",
            FileKind::Json => "JSON",
            FileKind::JsonLines => "JSON Lines",
            FileKind::Xlsx => "Excel workbook",
            FileKind::Xls => "Excel 97-2003 workbook",
            FileKind::Ods => "OpenDocument spreadsheet",
            FileKind::Xml => "XML",
            FileKind::Yaml => "YAML",
            FileKind::Text => "Text",
            FileKind::Log => "Log",
            FileKind::Avro => "Avro",
            FileKind::Orc => "ORC",
            FileKind::ArrowIpc => "Arrow IPC / Feather",
            FileKind::Sqlite => "SQLite database",
            FileKind::DuckDb => "DuckDB database",
            FileKind::Pdf => "PDF",
            FileKind::Image => "Image",
            FileKind::Zip => "ZIP archive",
            FileKind::Unknown => "Unknown",
        }
    }

    pub fn viewer(self) -> ViewerKind {
        match self {
            FileKind::Csv
            | FileKind::Tsv
            | FileKind::Parquet
            | FileKind::Json
            | FileKind::JsonLines => ViewerKind::Table,
            FileKind::Xlsx | FileKind::Xls | FileKind::Ods => ViewerKind::Spreadsheet,
            FileKind::Xml | FileKind::Yaml | FileKind::Text | FileKind::Log => ViewerKind::Text,
            FileKind::Image => ViewerKind::Image,
            FileKind::Sqlite | FileKind::DuckDb => ViewerKind::Database,
            FileKind::Avro
            | FileKind::Orc
            | FileKind::ArrowIpc
            | FileKind::Pdf
            | FileKind::Zip
            | FileKind::Unknown => ViewerKind::Unsupported,
        }
    }

    fn unsupported_note(self) -> Option<&'static str> {
        Some(match self {
            FileKind::Avro | FileKind::Orc | FileKind::ArrowIpc => {
                "A reader for this columnar format is planned; it is not available in this build."
            }
            FileKind::Pdf => "A PDF viewer is planned; it is not available in this build.",
            FileKind::Zip => "An archive browser is planned; it is not available in this build.",
            FileKind::Unknown => "This file type is not recognised.",
            _ => return None,
        })
    }
}

/// Extensions that open in a viewer (anything but `Unsupported`). The desktop
/// app's Open Data File filter must list exactly these (checked by a bridge test).
pub const VIEWABLE_EXTENSIONS: &[&str] = &[
    "csv", "tsv", "tab", "parquet", "pq", "json", "jsonl", "ndjson", "xlsx", "xlsm", "xlsb", "xls",
    "ods", "xml", "yaml", "yml", "txt", "md", "ini", "cfg", "toml", "sql", "log", "sqlite",
    "sqlite3", "db", "duckdb", "ddb", "png", "jpg", "jpeg", "gif", "webp", "bmp",
];

fn by_extension(path: &Path) -> FileKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "csv" => FileKind::Csv,
        "tsv" | "tab" => FileKind::Tsv,
        "parquet" | "pq" => FileKind::Parquet,
        "json" => FileKind::Json,
        "jsonl" | "ndjson" => FileKind::JsonLines,
        "xlsx" | "xlsm" | "xlsb" => FileKind::Xlsx,
        "xls" => FileKind::Xls,
        "ods" => FileKind::Ods,
        "xml" => FileKind::Xml,
        "yaml" | "yml" => FileKind::Yaml,
        "txt" | "md" | "ini" | "cfg" | "toml" | "sql" => FileKind::Text,
        "log" => FileKind::Log,
        "avro" => FileKind::Avro,
        "orc" => FileKind::Orc,
        "arrow" | "feather" | "ipc" => FileKind::ArrowIpc,
        "sqlite" | "sqlite3" | "db" => FileKind::Sqlite,
        "duckdb" | "ddb" => FileKind::DuckDb,
        "pdf" => FileKind::Pdf,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => FileKind::Image,
        "zip" => FileKind::Zip,
        _ => FileKind::Unknown,
    }
}

fn by_magic(head: &[u8], ext_kind: FileKind) -> Option<FileKind> {
    let starts = |m: &[u8]| head.starts_with(m);
    if starts(b"PAR1") {
        return Some(FileKind::Parquet);
    }
    if starts(b"SQLite format 3\0") {
        return Some(FileKind::Sqlite);
    }
    if head.len() >= 12 && &head[8..12] == b"DUCK" {
        return Some(FileKind::DuckDb);
    }
    if starts(b"%PDF-") {
        return Some(FileKind::Pdf);
    }
    if starts(b"Obj\x01") {
        return Some(FileKind::Avro);
    }
    if starts(b"ORC") {
        return Some(FileKind::Orc);
    }
    if starts(b"ARROW1") {
        return Some(FileKind::ArrowIpc);
    }
    if starts(b"\x89PNG") || starts(b"\xFF\xD8\xFF") || starts(b"GIF8") || starts(b"BM") {
        return Some(FileKind::Image);
    }
    if head.len() >= 12 && starts(b"RIFF") && &head[8..12] == b"WEBP" {
        return Some(FileKind::Image);
    }
    if starts(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        return Some(FileKind::Xls);
    }
    if starts(b"PK\x03\x04") {
        // XLSX and ODS are ZIP containers; trust the extension to tell them apart.
        return Some(match ext_kind {
            FileKind::Xlsx | FileKind::Ods => ext_kind,
            _ => FileKind::Zip,
        });
    }
    None
}

/// Detect the kind of a file and the viewer to use.
/// Refuse paths that would reach beyond this computer's own disks: Windows
/// network shares (`\\server\share`, `//server/share`), device and
/// verbatim paths (`\\?\`, `\\.\`) and URLs (`scheme://`). Opening a
/// share makes Windows send the user's sign-in hash to that server, so a
/// recipe or query pulled from someone else's repository must not be able to
/// name one (HDS-088).
pub fn check_local_path(path: &Path) -> FileEngineResult<()> {
    let text = path.to_string_lossy();
    let refuse = |what: &str| {
        Err(FileEngineError::Unsupported(format!(
            "{} is {what}; only files on this computer's own disks can be opened",
            path.display()
        )))
    };
    if text.starts_with("\\\\")
        || text.starts_with("//")
        || text.starts_with("\\/")
        || text.starts_with("/\\")
    {
        return refuse("a network or device path");
    }
    if let Some((scheme, _)) = text.split_once("://") {
        // One letter is a Windows drive (`C://data`), not a scheme.
        if scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            return refuse("a URL");
        }
    }
    Ok(())
}

pub fn detect(path: &Path) -> FileEngineResult<Detection> {
    check_local_path(path)?;
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FileEngineError::NotFound(path.display().to_string()),
        _ => FileEngineError::io(path, e),
    })?;
    if meta.is_dir() {
        return Err(FileEngineError::Unsupported(format!(
            "{} is a folder",
            path.display()
        )));
    }
    // Opened without blocking and checked on the handle: a FIFO or a link
    // to a device such as /dev/ptmx (from a shared project) would otherwise
    // block this worker in open() or read() for ever (F62).
    let mut head = [0u8; 16];
    let n = hds_core::fs_guard::open_regular(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| FileEngineError::io(path, e))?;
    let ext_kind = by_extension(path);
    let mut kind = by_magic(&head[..n], ext_kind).unwrap_or(ext_kind);
    // Unknown extension but looks like text: offer the text viewer.
    if kind == FileKind::Unknown && n > 0 && std::str::from_utf8(&head[..n]).is_ok() {
        kind = FileKind::Text;
    }
    Ok(Detection {
        kind,
        viewer: kind.viewer(),
        size_bytes: meta.len(),
        note: kind.unsupported_note().map(str::to_string),
    })
}

#[cfg(test)]
mod tests {

    #[cfg(unix)]
    fn returns_in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("blocked instead of refusing a file that is not a regular file")
    }

    /// F62: a FIFO, or a link to a terminal device such as `/dev/ptmx`, from
    /// a shared project is refused at once instead of blocking a worker in
    /// `open()` or `read()`; so are the text viewer and the workbook reader.
    #[cfg(unix)]
    #[test]
    fn pipes_and_devices_are_refused_without_blocking() {
        let dir = tempfile::tempdir().expect("tmp");
        let fifo = dir.path().join("orders.csv");
        let ok = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(ok.success());
        let ptmx = dir.path().join("events.csv");
        std::os::unix::fs::symlink("/dev/ptmx", &ptmx).expect("link");
        let xlsx = dir.path().join("book.xlsx");
        std::os::unix::fs::symlink(&fifo, &xlsx).expect("link");
        for p in [fifo.clone(), ptmx.clone()] {
            let q = p.clone();
            let r = returns_in_time(move || detect(&q));
            let e = r.expect_err("not a regular file");
            assert!(e.to_string().contains("not a regular file"), "{e}");
            let q = p.clone();
            assert!(returns_in_time(
                move || crate::text::read_lines(&q, 0, 10).is_err()
            ));
        }
        assert!(returns_in_time(move || crate::spreadsheet::Workbook::open(
            &xlsx
        )
        .is_err()));
    }

    #[test]
    fn only_local_paths_are_opened() {
        for bad in [
            r"\\attacker\share\orders.csv",
            r"\\?\C:\data\orders.csv",
            r"\\.\pipe\x",
            "//attacker/share/orders.csv",
            r"\/attacker/share",
            "http://example.com/orders.csv",
            "s3://bucket/orders.parquet",
        ] {
            let e = check_local_path(Path::new(bad)).expect_err(bad);
            assert!(
                e.to_string().contains("only files on this computer"),
                "{bad}: {e}"
            );
            assert!(detect(Path::new(bad)).is_err(), "{bad}");
        }
        for good in [
            "/data/orders.csv",
            r"C:\data\orders.csv",
            "C://data/orders.csv",
            "orders.csv",
            "a:b.csv",
        ] {
            check_local_path(Path::new(good)).expect(good);
        }
    }

    use super::*;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).expect("write");
        p
    }

    #[test]
    fn detection_prefers_magic_bytes() {
        let d = tempfile::tempdir().expect("tempdir");
        // Parquet content with a misleading extension.
        let p = write(d.path(), "data.csv", b"PAR1....");
        assert_eq!(detect(&p).expect("detect").kind, FileKind::Parquet);
        let p = write(d.path(), "x.db", b"SQLite format 3\0rest");
        assert_eq!(detect(&p).expect("detect").kind, FileKind::Sqlite);
        let p = write(d.path(), "book.xlsx", b"PK\x03\x04zipdata");
        assert_eq!(detect(&p).expect("detect").viewer, ViewerKind::Spreadsheet);
        let p = write(d.path(), "archive.bin", b"PK\x03\x04zipdata");
        assert_eq!(detect(&p).expect("detect").kind, FileKind::Zip);
    }

    #[test]
    fn extension_fallback_and_text_sniffing() {
        let d = tempfile::tempdir().expect("tempdir");
        let p = write(d.path(), "a.tsv", b"a\tb\n1\t2\n");
        assert_eq!(detect(&p).expect("detect").kind, FileKind::Tsv);
        let p = write(d.path(), "README", b"hello world");
        assert_eq!(detect(&p).expect("detect").viewer, ViewerKind::Text);
        let p = write(d.path(), "blob.bin", &[0xff, 0xfe, 0x00, 0x81]);
        let det = detect(&p).expect("detect");
        assert_eq!(det.viewer, ViewerKind::Unsupported);
        assert!(det.note.is_some());
    }

    #[test]
    fn viewable_extensions_open_in_a_viewer() {
        for ext in VIEWABLE_EXTENSIONS {
            let kind = by_extension(Path::new(&format!("file.{ext}")));
            assert_ne!(kind.viewer(), ViewerKind::Unsupported, "{ext}");
        }
        for ext in ["avro", "orc", "arrow", "feather", "pdf", "zip", "bin"] {
            assert!(!VIEWABLE_EXTENSIONS.contains(&ext), "{ext}");
        }
    }

    #[test]
    fn missing_file() {
        assert!(matches!(
            detect(Path::new("/definitely/not/here.csv")),
            Err(FileEngineError::NotFound(_))
        ));
    }
}
