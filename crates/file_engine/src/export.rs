//! Exporting query results to local files.
//!
//! Exports never clobber data silently: if the destination exists the caller
//! gets [`ExportOutcome::already_exists`] and must ask the user, then call
//! again with `overwrite = true`. Data is written to a temporary file next to
//! the destination and renamed into place only after the write succeeded, so
//! a failed export leaves any existing file untouched.
//!
//! The temporary file has a random name and is created exclusively (it never
//! opens a file or link that is already there), and every write goes to that
//! file and no other: through its handle, or for DuckDB `COPY` through the
//! handle's own `/proc/self/fd` entry on Linux. macOS has no such entry, so
//! DuckDB writes into a folder only this user can open and the result is
//! copied through the handle (HDS-146). Before it is moved into place it must
//! still be the file that was created (HDS-122, F51). Windows is weaker:
//! DuckDB is given the file's name, and the check before the move refuses a
//! link or a folder there, but not another ordinary file.
//!
//! CSV is read by spreadsheet programs, which run a cell that starts with
//! `=`, `+`, `-` or `@` as a formula. Unless the caller turns it off
//! ([`ExportOptions::neutralise_formulas`]), text cells that start like that
//! (or with a tab or carriage return) get a leading `'`; numbers are never
//! changed (HDS-091 item 3).
//!
//! Destinations on a network share (`\\server\share`, `//server/share` and
//! the `\\?\UNC\`, `\\.\` and `\??\` forms) are refused before anything is
//! opened: on Windows, opening one contacts the server and sends the user's
//! credentials, which the network policy does not see (C47).

use crate::cells::ColumnMeta;
use crate::error::{FileEngineError, FileEngineResult};
use crate::sql_text::quote_literal;
use duckdb::Connection;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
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

/// Choices that change what an export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOptions {
    /// CSV only: text cells (and column names) that start with `=`, `+`,
    /// `-`, `@`, a tab or a carriage return are written with a leading `'`,
    /// so spreadsheet programs show them as text instead of running them as
    /// formulas. Numbers are not changed. On by default; turn it off only
    /// for files read by programs, not people.
    pub neutralise_formulas: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            neutralise_formulas: true,
        }
    }
}

impl ExportOptions {
    /// Cell text exactly as it is (formulas are not neutralised).
    pub const RAW: Self = Self {
        neutralise_formulas: false,
    };
}

/// Whether a spreadsheet program could read `text` as a formula: it starts
/// with `=`, `+`, `-`, `@`, a tab or a carriage return (OWASP CSV injection).
pub fn starts_like_formula(text: &str) -> bool {
    text.starts_with(['=', '+', '-', '@', '\t', '\r'])
}

/// `text` with a leading `'` when it [starts like a formula](starts_like_formula).
pub fn neutralise_formula(text: &str) -> Cow<'_, str> {
    if starts_like_formula(text) {
        Cow::Owned(format!("'{text}"))
    } else {
        Cow::Borrowed(text)
    }
}

/// One CSV field holding text: neutralised when `options` say so, then quoted.
pub fn csv_text_field(text: &str, options: ExportOptions) -> String {
    if options.neutralise_formulas {
        csv_field(&neutralise_formula(text))
    } else {
        csv_field(text)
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

/// Whether `path` is reached through the network or a device namespace on
/// Windows: `\\server\share`, `//server/share` (any mix of separators),
/// `\\?\UNC\…`, `\\.\…` (devices, pipes and `\\.\UNC\…`), `\\?\GLOBALROOT\…`,
/// `\\?\Volume{…}` and the NT forms `\??\…`. Only `\\?\X:\…`, the verbatim
/// form of a local drive, is accepted among them. Pure, so the Windows forms
/// are tested on every platform.
fn is_network_or_device_path(path: &str) -> bool {
    let c: Vec<char> = path.chars().take(7).collect();
    let sep = |i: usize| c.get(i).is_some_and(|&ch| ch == '\\' || ch == '/');
    let at = |i: usize, ch: char| c.get(i) == Some(&ch);
    if sep(0) && sep(1) {
        // \\?\X: or \\?\X:\… is a local drive.
        let verbatim_drive = at(2, '?')
            && sep(3)
            && c.get(4).is_some_and(char::is_ascii_alphabetic)
            && at(5, ':')
            && (c.len() == 6 || sep(6));
        return !verbatim_drive;
    }
    // \??\… is passed through to the NT object manager as it is.
    sep(0) && at(1, '?') && at(2, '?') && sep(3)
}

/// Refuse a destination on a network share before anything touches it.
fn check_local_destination(dest: &Path) -> FileEngineResult<()> {
    if is_network_or_device_path(&dest.to_string_lossy()) {
        return Err(FileEngineError::Unsupported(format!(
            "{} is on a network share or a device path; exports are written to folders on this \
             computer only (choose a local folder or a mapped drive)",
            dest.display()
        )));
    }
    Ok(())
}

/// At most this many characters of the destination's name go into the
/// temporary file's name, so it stays within file name limits.
const TMP_NAME_CHARS: usize = 64;

/// A file created exclusively, with a random name, in the destination's
/// folder; removed on drop unless it is moved into place.
struct PrivateFile {
    /// The open file. `None` once [`PrivateFile::engine_path`] closed it.
    file: Option<File>,
    path: tempfile::TempPath,
    /// Where [`PrivateFile::stage`] makes its folder; the system's temporary
    /// folder when `None`.
    #[cfg(unix)]
    stage_in: Option<PathBuf>,
    /// The folder a database engine writes into when it cannot write through
    /// the handle.
    #[cfg(unix)]
    staged: Option<tempfile::TempDir>,
}

/// The file's name in the folder made by [`PrivateFile::stage`].
#[cfg(unix)]
const STAGED_NAME: &str = "data";

#[cfg(all(test, unix))]
thread_local! {
    /// Makes this thread's exports take the way of systems without
    /// `/proc/self/fd` (macOS), so it is tested on Linux too.
    pub(crate) static NO_HANDLE_PATHS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl PrivateFile {
    fn create(parent: &Path, name: &str, suffix: &str) -> FileEngineResult<Self> {
        let prefix = format!(".{name}.");
        let mut b = tempfile::Builder::new();
        b.prefix(&prefix).suffix(suffix).rand_bytes(12);
        // The same permissions as an ordinary new file (the umask applies),
        // not the owner-only default of temporary files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            b.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let (file, path) = b
            .tempfile_in(parent)
            .map_err(|e| FileEngineError::io(parent, e))?
            .into_parts();
        Ok(Self {
            file: Some(file),
            path,
            #[cfg(unix)]
            stage_in: None,
            #[cfg(unix)]
            staged: None,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn handle(&self) -> FileEngineResult<File> {
        match &self.file {
            Some(f) => f.try_clone(),
            None => return Err(replaced(self.path())),
        }
        .map_err(|e| FileEngineError::io(self.path(), e))
    }

    /// The path a database engine should write to: on Linux the handle's
    /// `/proc/self/fd` entry, which always opens this file even if its name
    /// was replaced. On macOS, and on Linux without `/proc`, a file in a
    /// private folder, which [`PrivateFile::settle`] copies through the
    /// handle: an engine given this file's name would write through a link
    /// put there. On Windows the file's path, checked again before use.
    ///
    /// On Windows this closes the handle: DuckDB opens the file it writes
    /// without sharing it, which fails while any other handle is open.
    #[cfg(unix)]
    fn engine_path(&mut self) -> FileEngineResult<PathBuf> {
        if self.staged.is_none()
            && let Some(p) = self.handle_path()
        {
            return Ok(p);
        }
        self.stage()
    }

    #[cfg(not(unix))]
    fn engine_path(&mut self) -> FileEngineResult<PathBuf> {
        self.file = None;
        Ok(self.path().to_path_buf())
    }

    /// The handle's own path, when the system has one.
    #[cfg(target_os = "linux")]
    fn handle_path(&self) -> Option<PathBuf> {
        use std::os::fd::AsRawFd;
        #[cfg(test)]
        if NO_HANDLE_PATHS.get() {
            return None;
        }
        let file = self.file.as_ref()?;
        let p = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        let same = same_file(&std::fs::metadata(&p).ok()?, &file.metadata().ok()?);
        same.then_some(p)
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    fn handle_path(&self) -> Option<PathBuf> {
        None
    }

    /// A path in a new folder that only this user can open.
    #[cfg(unix)]
    fn stage(&mut self) -> FileEngineResult<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        if let Some(dir) = &self.staged {
            return Ok(dir.path().join(STAGED_NAME));
        }
        let parent = self.stage_in.clone().unwrap_or_else(std::env::temp_dir);
        let dir = tempfile::Builder::new()
            .prefix("hds-export-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(&parent)
            .map_err(|e| FileEngineError::io(&parent, e))?;
        let path = dir.path().join(STAGED_NAME);
        self.staged = Some(dir);
        Ok(path)
    }

    /// Copy what an engine wrote in the private folder, if it was given one,
    /// into this file through its handle, and remove the folder. Not synced
    /// to disk, like the other exports: macOS refuses that on some mounts.
    #[cfg(unix)]
    fn settle(&mut self) -> FileEngineResult<()> {
        use std::io::{Seek, SeekFrom};
        let Some(dir) = self.staged.take() else {
            return Ok(());
        };
        let from = dir.path().join(STAGED_NAME);
        let mut src = File::open(&from).map_err(|e| FileEngineError::io(&from, e))?;
        let mut to = self.handle()?;
        to.set_len(0)
            .and_then(|()| to.seek(SeekFrom::Start(0)))
            .and_then(|_| std::io::copy(&mut src, &mut to))
            .map(|_| ())
            .map_err(|e| FileEngineError::io(self.path(), e))
    }

    /// Whether the file's name still names this file: a regular file, not
    /// a link or a file put there by someone else.
    fn in_place(&self) -> bool {
        let Ok(on_disk) = std::fs::symlink_metadata(self.path()) else {
            return false;
        };
        #[cfg(unix)]
        let same = self
            .file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|held| same_file(&on_disk, &held));
        #[cfg(not(unix))]
        let same = true;
        on_disk.file_type().is_file() && same
    }
}

/// A file written by DuckDB, read back through its own handle.
pub(crate) struct Scratch(PrivateFile);

impl Scratch {
    pub(crate) fn engine_path(&mut self) -> FileEngineResult<PathBuf> {
        self.0.engine_path()
    }

    /// Reads what the engine wrote, from the start, at the path it was given
    /// (see [`PrivateFile::engine_path`]). The name must still be the file
    /// created for it.
    pub(crate) fn reader(&mut self) -> FileEngineResult<File> {
        use std::io::{Seek, SeekFrom};
        if !self.0.in_place() {
            return Err(replaced(self.0.path()));
        }
        // A fresh open of the engine path: the original handle's offset is
        // still at the start on Linux, but the platforms differ.
        let mut f =
            File::open(self.engine_path()?).map_err(|e| FileEngineError::io(self.0.path(), e))?;
        f.seek(SeekFrom::Start(0))
            .map_err(|e| FileEngineError::io(self.0.path(), e))?;
        Ok(f)
    }
}

fn replaced(path: &Path) -> FileEngineError {
    FileEngineError::Unsupported(format!(
        "the temporary file {} was replaced while the export was written, so nothing was \
         saved (another program or user changes files in that folder)",
        path.display()
    ))
}

/// A destination prepared for writing: a temporary sibling file, created
/// exclusively with a random name, that is moved over the destination by
/// [`Target::commit`], or removed on drop.
pub struct Target {
    dest: PathBuf,
    parent: PathBuf,
    name: String,
    overwrite: bool,
    tmp: PrivateFile,
}

impl Target {
    /// `Ok(None)` when the destination exists and `overwrite` is false.
    pub fn prepare(dest: &Path, overwrite: bool) -> FileEngineResult<Option<Self>> {
        check_local_destination(dest)?;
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
        let name: String = dest
            .file_name()
            .map(|n| n.to_string_lossy().chars().take(TMP_NAME_CHARS).collect())
            .ok_or_else(|| {
                FileEngineError::Unsupported("the destination has no file name".into())
            })?;
        let tmp = PrivateFile::create(parent, &name, ".hds-partial")?;
        Ok(Some(Self {
            dest: dest.to_path_buf(),
            parent: parent.to_path_buf(),
            name,
            overwrite,
            tmp,
        }))
    }

    /// The temporary file's path (for messages and checks; write through
    /// [`Target::writer`] or [`Target::engine_path`]).
    pub fn tmp(&self) -> &Path {
        self.tmp.path()
    }

    /// A buffered writer on the temporary file's own handle.
    pub fn writer(&self) -> FileEngineResult<BufWriter<File>> {
        Ok(BufWriter::new(self.tmp.handle()?))
    }

    /// The path a database engine should write the temporary file through:
    /// on Linux the handle's `/proc/self/fd` entry, which always opens the
    /// created file even if its name was replaced; on macOS a file in a
    /// private folder, which [`Target::commit`] copies through the handle; on
    /// Windows its path, checked again in [`Target::commit`]. On Windows this
    /// closes the file's own handle, so [`Target::writer`] is not available
    /// afterwards.
    pub fn engine_path(&mut self) -> FileEngineResult<PathBuf> {
        self.tmp.engine_path()
    }

    /// Make the private folders of [`Target::engine_path`] in `dir`, for an
    /// engine that may write only there.
    fn stage_in(&mut self, dir: &Path) {
        #[cfg(unix)]
        {
            self.tmp.stage_in = Some(dir.to_path_buf());
        }
        #[cfg(not(unix))]
        let _ = dir;
    }

    /// A second private file beside the temporary one, removed on drop.
    pub(crate) fn scratch(&self) -> FileEngineResult<Scratch> {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut file = PrivateFile::create(&self.parent, &self.name, ".hds-raw")?;
        #[cfg(unix)]
        {
            file.stage_in.clone_from(&self.tmp.stage_in);
        }
        Ok(Scratch(file))
    }

    /// Move the temporary file over the destination. Refused when its name
    /// no longer names the file that was written. An existing destination
    /// is replaced only when `overwrite` was confirmed; one that appeared
    /// since [`Target::prepare`] is not.
    pub fn commit(self) -> FileEngineResult<()> {
        #[cfg(unix)]
        let mut this = self;
        #[cfg(not(unix))]
        let this = self;
        #[cfg(unix)]
        this.tmp.settle()?;
        this.move_into_place()
    }

    fn move_into_place(self) -> FileEngineResult<()> {
        if !self.tmp.in_place() {
            return Err(replaced(self.tmp.path()));
        }
        let Self {
            dest,
            overwrite,
            tmp,
            ..
        } = self;
        // The written file stays private until the move: `tmp` removes it when
        // the move fails and finds nothing to remove when it worked.
        #[cfg(windows)]
        let (moved, to) = (
            tempfile::TempPath::try_from_path(long_path(&tmp.path))
                .map_err(|e| FileEngineError::io(&dest, e))?,
            long_path(&dest),
        );
        #[cfg(not(windows))]
        let (moved, to) = (tmp.path, &dest);
        let r = if overwrite {
            moved.persist(to)
        } else {
            moved.persist_noclobber(to)
        };
        r.map_err(|e| FileEngineError::io(&dest, e.error))?;
        Ok(())
    }
}

/// `path` in the verbatim form (`\\?\C:\…`), which Windows accepts beyond 260
/// characters. Moving a file by its ordinary path fails there. A path that
/// is not on a drive letter is returned as it is.
#[cfg(windows)]
fn long_path(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let Ok(full) = std::path::absolute(path) else {
        return path.to_path_buf();
    };
    match full.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => {
            let mut s = std::ffi::OsString::from(r"\\?\");
            s.push(full.as_os_str());
            PathBuf::from(s)
        }
        _ => path.to_path_buf(),
    }
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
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

/// DuckDB column types whose CSV text is the value itself, so it can start
/// like a formula. Numbers, dates, booleans, lists (`[…]`), structs and maps
/// (`{…}`) cannot.
fn is_text_type(column_type: &str) -> bool {
    let t = column_type.trim().to_ascii_uppercase();
    t == "VARCHAR"
        || t.starts_with("VARCHAR(")
        || t == "BLOB"
        || t.starts_with("ENUM(")
        || t.starts_with("UNION(")
}

/// Which columns of `select_sql` hold text (see [`is_text_type`]); `None`
/// when DuckDB cannot describe the query, and then every field is treated
/// as text.
fn text_columns(conn: &Connection, select_sql: &str) -> Option<Vec<bool>> {
    let mut stmt = conn.prepare(&format!("DESCRIBE {select_sql}\n")).ok()?;
    let types = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(types.iter().map(|t| is_text_type(t)).collect())
}

/// Copy DuckDB's CSV from `src` to `out`, putting a `'` before every text
/// field (and header field) whose value starts like a formula. Everything
/// else is copied byte for byte, so the query's order, quoting and NULLs are
/// kept. DuckDB quotes a field that holds a quote, comma or line break and
/// doubles quotes inside it; a carriage return is only ever inside quotes.
fn neutralise_csv(
    src: impl std::io::Read,
    out: &mut impl Write,
    text: Option<&[bool]>,
) -> std::io::Result<()> {
    let mut src = std::io::BufReader::with_capacity(256 * 1024, src);
    let mut buf = Vec::with_capacity(256 * 1024);
    let (mut record, mut field) = (0usize, 0usize);
    let (mut at_start, mut in_quotes, mut first_quoted) = (true, false, false);
    loop {
        let chunk = std::io::BufRead::fill_buf(&mut src)?;
        if chunk.is_empty() {
            break;
        }
        buf.clear();
        for &b in chunk {
            if at_start {
                at_start = false;
                let is_text =
                    record == 0 || text.is_none_or(|t| t.get(field).copied().unwrap_or(true));
                if b == b'"' {
                    in_quotes = true;
                    first_quoted = is_text;
                    buf.push(b);
                    continue;
                }
                if is_text && matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t') {
                    buf.push(b'\'');
                }
            } else if first_quoted {
                first_quoted = false;
                if matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r') {
                    buf.push(b'\'');
                }
            }
            buf.push(b);
            match b {
                // Inside a quoted field `""` toggles twice and stays inside.
                b'"' => in_quotes = !in_quotes,
                b',' if !in_quotes => {
                    field += 1;
                    at_start = true;
                }
                b'\n' if !in_quotes => {
                    record += 1;
                    field = 0;
                    at_start = true;
                }
                _ => {}
            }
        }
        let n = chunk.len();
        std::io::BufRead::consume(&mut src, n);
        out.write_all(&buf)?;
    }
    Ok(())
}

/// Write the result of `select_sql` (a single SELECT) to `dest` with DuckDB `COPY`.
pub(crate) fn copy_select(
    conn: &Connection,
    select_sql: &str,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
    options: ExportOptions,
) -> FileEngineResult<ExportOutcome> {
    copy_select_staged(conn, select_sql, dest, format, overwrite, options, None)
}

/// [`copy_select`] for a session that may write only below `stage_in`.
pub(crate) fn copy_select_staged(
    conn: &Connection,
    select_sql: &str,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
    options: ExportOptions,
    stage_in: Option<&Path>,
) -> FileEngineResult<ExportOutcome> {
    let Some(mut target) = Target::prepare(dest, overwrite)? else {
        return Ok(not_written(dest));
    };
    if let Some(dir) = stage_in {
        target.stage_in(dir);
    }
    // USE_TMP_FILE false: DuckDB writes into the file created for it, not
    // into a `<name>.tmp` of its own beside it.
    let copy_to = |path: &Path| {
        format!(
            "COPY ({select_sql}\n) TO {} ({}, USE_TMP_FILE false)",
            quote_literal(&path.display().to_string()),
            format.copy_options()
        )
    };
    let rows = if format == ExportFormat::Csv && options.neutralise_formulas {
        // DuckDB writes the CSV as it is into a second private file, which
        // is then copied with formulas neutralised. (Rewriting the query
        // instead would lose its ORDER BY: DuckDB does not keep the order of
        // a subquery.)
        let text = text_columns(conn, select_sql);
        let mut raw = target.scratch()?;
        let rows = conn.execute(&copy_to(&raw.engine_path()?), [])?;
        let mut out = target.writer()?;
        let io = |e| FileEngineError::io(dest, e);
        neutralise_csv(raw.reader()?, &mut out, text.as_deref()).map_err(io)?;
        out.flush().map_err(io)?;
        rows
    } else {
        conn.execute(&copy_to(&target.engine_path()?), [])?
    };
    target.commit()?;
    Ok(ExportOutcome {
        path: dest.display().to_string(),
        written: true,
        already_exists: false,
        rows: rows as u64,
    })
}

/// One CSV field, quoted when it needs to be (RFC 4180), for CSV writers
/// that don't go through DuckDB. Text cells go through [`csv_text_field`],
/// which also neutralises formulas.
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
/// In CSV, NULL is an empty field, and text cells (and column names) that
/// start like a formula are neutralised unless [`ExportOptions`] say not to;
/// cells of numeric columns that hold a number are written as they are.
/// In JSON Lines, NULL is `null`. Cells of
/// numeric and boolean columns are written as JSON numbers and booleans
/// when their text is one; everything else is a string. Repeated column
/// names get a `_2`, `_3`, … suffix as JSON keys.
pub struct RowFileWriter {
    dest: PathBuf,
    target: Target,
    format: ExportFormat,
    options: ExportOptions,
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
    /// Formulas in CSV are neutralised (see [`RowFileWriter::create_with`]).
    pub fn create(
        dest: &Path,
        format: ExportFormat,
        overwrite: bool,
    ) -> FileEngineResult<Option<Self>> {
        Self::create_with(dest, format, overwrite, ExportOptions::default())
    }

    /// [`RowFileWriter::create`] with explicit [`ExportOptions`].
    pub fn create_with(
        dest: &Path,
        format: ExportFormat,
        overwrite: bool,
        options: ExportOptions,
    ) -> FileEngineResult<Option<Self>> {
        if format == ExportFormat::Parquet {
            return Err(FileEngineError::Unsupported(
                "Parquet export is available for local files and DuckDB; choose CSV or JSON Lines here".into(),
            ));
        }
        let Some(target) = Target::prepare(dest, overwrite)? else {
            return Ok(None);
        };
        let out = target.writer()?;
        Ok(Some(Self {
            dest: dest.to_path_buf(),
            target,
            format,
            options,
            out,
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
            let header: Vec<String> = columns
                .iter()
                .map(|c| csv_text_field(&c.name, self.options))
                .collect();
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
                .enumerate()
                .map(|(i, c)| match c.as_deref() {
                    None => String::new(),
                    Some(v) => self.csv_cell(i, v),
                })
                .collect::<Vec<_>>()
                .join(","),
            _ => self.json_line(row),
        };
        let r = writeln!(self.out, "{line}");
        r.map_err(|e| self.io(e))?;
        self.rows += 1;
        Ok(())
    }

    /// A number in a numeric column (`-5`, `+1e3`) is data, not a formula,
    /// and is written as it is; any other cell is text.
    fn csv_cell(&self, i: usize, v: &str) -> String {
        let numeric =
            self.kinds.get(i) == Some(&JsonKind::Number) && v.trim().parse::<f64>().is_ok();
        if numeric {
            csv_field(v)
        } else {
            csv_text_field(v, self.options)
        }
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
    fn formula_cells_are_recognised_and_neutralised() {
        for f in ["=1+1", "+1", "-x", "@SUM(A1)", "\tx", "\rx", "=", "-"] {
            assert!(starts_like_formula(f), "{f:?}");
            assert_eq!(neutralise_formula(f), format!("'{f}"));
        }
        for t in ["plain", " =x", "'=x", "", "1-2", "a=b"] {
            assert!(!starts_like_formula(t), "{t:?}");
            assert_eq!(neutralise_formula(t), t);
        }
        let on = ExportOptions::default();
        assert!(on.neutralise_formulas, "on by default");
        assert_eq!(csv_text_field("=a,b", on), "\"'=a,b\"");
        assert_eq!(csv_text_field("\rx", on), "\"'\rx\"");
        assert_eq!(csv_text_field("=a,b", ExportOptions::RAW), "\"=a,b\"");
    }

    #[test]
    fn csv_rewrite_touches_only_text_fields_that_start_like_formulas() {
        let run = |input: &str, text: Option<&[bool]>| {
            let mut out = Vec::new();
            neutralise_csv(input.as_bytes(), &mut out, text).expect("rewrite");
            String::from_utf8(out).expect("utf8")
        };
        let input = "a,=b\n\"=x,y\",-1\n\"\",=z\n\"multi\n=line\",@\n\"q\"\"=\",\"-\"\n,\n";
        assert_eq!(
            run(input, Some(&[true, false])),
            "a,'=b\n\"'=x,y\",-1\n\"\",=z\n\"multi\n=line\",@\n\"q\"\"=\",\"-\"\n,\n"
        );
        // Columns that cannot be described count as text.
        assert_eq!(
            run(input, None),
            "a,'=b\n\"'=x,y\",'-1\n\"\",'=z\n\"multi\n=line\",'@\n\"q\"\"=\",\"'-\"\n,\n"
        );
        // A quoted carriage return or tab at the start, and Windows line ends.
        assert_eq!(
            run("h\r\n\"\rx\"\r\n\tx\r\n", Some(&[true])),
            "h\r\n\"'\rx\"\r\n'\tx\r\n"
        );
    }

    const FORMULA_SELECT: &str = "SELECT '=HYPERLINK(\"https://x.example/?\"&B2)' AS t, \
         '+1' AS plus, '-x' AS minus, '@x' AS at, chr(9) || 'tab' AS tab, \
         'plain' AS plain, -5 AS i, -1.5::DOUBLE AS d, -2.25::DECIMAL(5,2) AS dec, \
         '=b'::BLOB AS bl, NULL::VARCHAR AS n, 'ok' AS \"=h\"";

    #[test]
    fn csv_exports_neutralise_formulas_by_default_and_keep_numbers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = crate::analytics::open_engine().expect("engine");
        let dest = dir.path().join("out.csv");
        copy_select(
            &conn,
            FORMULA_SELECT,
            &dest,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        let text = std::fs::read_to_string(&dest).expect("read");
        assert_eq!(
            text,
            "t,plus,minus,at,tab,plain,i,d,dec,bl,n,'=h\n\
             \"'=HYPERLINK(\"\"https://x.example/?\"\"&B2)\",'+1,'-x,'@x,'\ttab,plain,-5,-1.5,-2.25,'=b,,ok\n"
        );

        // Turned off: the text as it is (the header is DuckDB's own).
        let raw = dir.path().join("raw.csv");
        copy_select(
            &conn,
            FORMULA_SELECT,
            &raw,
            ExportFormat::Csv,
            false,
            ExportOptions::RAW,
        )
        .expect("export");
        let text = std::fs::read_to_string(&raw).expect("read");
        assert!(
            text.lines().nth(1).expect("row").starts_with(
                "\"=HYPERLINK(\"\"https://x.example/?\"\"&B2)\",+1,-x,@x,\ttab,plain,-5,"
            ),
            "{text}"
        );

        // JSON Lines and Parquet are not spreadsheet formats: unchanged.
        let jl = dir.path().join("out.jsonl");
        copy_select(
            &conn,
            FORMULA_SELECT,
            &jl,
            ExportFormat::JsonLines,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        let v: serde_json::Value =
            serde_json::from_str(std::fs::read_to_string(&jl).expect("read").trim()).expect("json");
        assert_eq!(v["minus"], "-x");
        let pq = dir.path().join("out.parquet");
        copy_select(
            &conn,
            FORMULA_SELECT,
            &pq,
            ExportFormat::Parquet,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        let back: String = conn
            .query_row(
                &format!(
                    "SELECT minus FROM read_parquet({})",
                    quote_literal(&pq.display().to_string())
                ),
                [],
                |r| r.get(0),
            )
            .expect("read back");
        assert_eq!(back, "-x");
    }

    #[test]
    fn duckdb_csv_with_a_leading_carriage_return_or_tab_is_marked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = crate::analytics::open_engine().expect("engine");
        let dest = dir.path().join("cr.csv");
        copy_select(
            &conn,
            "SELECT chr(13) || '=cr' AS a, chr(9) || '=tab' AS b, '' AS c, 'x' AS d",
            &dest,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        let text = std::fs::read_to_string(&dest).expect("read");
        let row = text.split_once('\n').expect("header").1;
        // However DuckDB quotes them, the value starts with `'`.
        let fields: Vec<&str> = row.trim_end_matches('\n').split(',').collect();
        assert_eq!(fields.len(), 4, "{text:?}");
        for f in &fields[..2] {
            assert!(f.trim_start_matches('"').starts_with('\''), "{text:?}");
        }
        assert_eq!(fields[3], "x", "{text:?}");
    }

    #[test]
    fn neutralised_csv_keeps_order_repeated_names_and_other_types() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = crate::analytics::open_engine().expect("engine");
        conn.execute_batch("CREATE TYPE mood AS ENUM ('=bad', 'ok')")
            .expect("enum");
        let dest = dir.path().join("out.csv");
        let out = copy_select(
            &conn,
            "SELECT range AS a, '-' || range::VARCHAR AS a, \
             CASE WHEN range % 2 = 0 THEN '=bad' ELSE 'ok' END::mood AS m, \
             [range] AS l, DATE '2024-01-02' AS dt, true AS b \
             FROM range(200000) ORDER BY range DESC -- the end",
            &dest,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        assert_eq!(out.rows, 200_000);
        let text = std::fs::read_to_string(&dest).expect("read");
        let lines: Vec<&str> = text.lines().collect();
        // The header is the one DuckDB writes without neutralising.
        let raw = dir.path().join("raw.csv");
        copy_select(
            &conn,
            "SELECT 1 AS a, '-' AS a, 'ok'::mood AS m, [1] AS l, DATE '2024-01-02' AS dt, \
             true AS b",
            &raw,
            ExportFormat::Csv,
            false,
            ExportOptions::RAW,
        )
        .expect("export");
        let raw = std::fs::read_to_string(&raw).expect("read");
        assert_eq!(raw.lines().next(), Some(lines[0]), "{raw}");
        assert_eq!(lines[1], "199999,'-199999,ok,[199999],2024-01-02,true");
        assert_eq!(lines[2], "199998,'-199998,'=bad,[199998],2024-01-02,true");
        assert_eq!(lines[200_000], "0,'-0,'=bad,[0],2024-01-02,true");
        let descending = lines[1..].windows(2).all(|w| {
            let n = |l: &str| l.split(',').next().and_then(|x| x.parse::<u64>().ok());
            n(w[0]) > n(w[1])
        });
        assert!(descending, "the query's order is kept");

        // Other forms of query.
        for (sql, want) in [
            ("VALUES ('=a', 1)", "col0,col1\n'=a,1\n"),
            ("WITH q AS (SELECT '@x' AS v) SELECT * FROM q", "v\n'@x\n"),
            ("FROM (SELECT '+x' AS v)", "v\n'+x\n"),
        ] {
            let p = dir.path().join("forms.csv");
            copy_select(
                &conn,
                sql,
                &p,
                ExportFormat::Csv,
                true,
                ExportOptions::default(),
            )
            .expect(sql);
            assert_eq!(std::fs::read_to_string(&p).expect("read"), want, "{sql}");
        }

        // Without text columns the query runs as it is.
        let nums = dir.path().join("nums.csv");
        copy_select(
            &conn,
            "SELECT -1 AS x",
            &nums,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        assert_eq!(std::fs::read_to_string(&nums).expect("read"), "x\n-1\n");
    }

    #[test]
    fn row_writer_neutralises_text_but_not_numbers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cols = [
            col("=name", "TEXT"),
            col("amount", "NUMERIC"),
            col("phone", "VARCHAR"),
            col("odd", "INT4"),
        ];
        let row = [
            Some("=cmd|' /C calc'!A0".to_string()),
            Some("-12.5".to_string()),
            Some("+44 20".to_string()),
            Some("-oops".to_string()),
        ];
        let write = |name: &str, options: ExportOptions| {
            let dest = dir.path().join(name);
            let mut w = RowFileWriter::create_with(&dest, ExportFormat::Csv, false, options)
                .expect("create")
                .expect("new");
            w.columns(&cols).expect("columns");
            w.row(&row).expect("row");
            w.finish().expect("finish");
            std::fs::read_to_string(&dest).expect("read")
        };
        assert_eq!(
            write("safe.csv", ExportOptions::default()),
            "'=name,amount,phone,odd\n'=cmd|' /C calc'!A0,-12.5,'+44 20,'-oops\n"
        );
        assert_eq!(
            write("raw.csv", ExportOptions::RAW),
            "=name,amount,phone,odd\n=cmd|' /C calc'!A0,-12.5,+44 20,-oops\n"
        );
        // The plain constructor neutralises too.
        let dest = dir.path().join("default.csv");
        let mut w = RowFileWriter::create(&dest, ExportFormat::Csv, false)
            .expect("create")
            .expect("new");
        w.columns(&cols[..1]).expect("columns");
        w.row(&row[..1]).expect("row");
        w.finish().expect("finish");
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "'=name\n'=cmd|' /C calc'!A0\n"
        );
    }

    #[test]
    fn temporary_files_are_random_and_created_exclusively() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        // A file (or link) at the name older versions used is left alone.
        let old_name = dir.path().join(".out.csv.hds-partial");
        std::fs::write(&old_name, "someone else's").expect("write");
        let a = Target::prepare(&dest, false)
            .expect("prepare")
            .expect("new");
        let b = Target::prepare(&dest, false)
            .expect("prepare")
            .expect("new");
        assert_ne!(a.tmp(), b.tmp());
        for t in [&a, &b] {
            assert_ne!(t.tmp(), old_name.as_path());
            assert_eq!(t.tmp().parent(), Some(dir.path()));
            let name = t
                .tmp()
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            assert!(
                name.starts_with(".out.csv.") && name.ends_with(".hds-partial"),
                "{name}"
            );
            let meta = std::fs::symlink_metadata(t.tmp()).expect("created at once");
            assert!(meta.file_type().is_file());
        }
        drop((a, b));
        assert_eq!(
            std::fs::read_to_string(&old_name).expect("read"),
            "someone else's"
        );
        assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 1);

        // A very long name still fits.
        let long = dir.path().join(format!("{}.csv", "n".repeat(240)));
        let t = Target::prepare(&long, false)
            .expect("prepare")
            .expect("new");
        let mut w = t.writer().expect("writer");
        w.write_all(b"x").expect("write");
        drop(w);
        t.commit().expect("commit");
        assert_eq!(std::fs::read(&long).expect("read"), b"x");
    }

    #[test]
    fn a_destination_that_appeared_meanwhile_is_not_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        let t = Target::prepare(&dest, false)
            .expect("prepare")
            .expect("new");
        std::fs::write(&dest, "precious").expect("write");
        assert!(t.commit().is_err());
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");
        assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 1);
    }

    /// Another user of a shared folder swaps the temporary name for a link
    /// to one of the victim's files while the export is written.
    #[cfg(unix)]
    fn swap_for_link(t: &Target, victim: &Path) {
        let aside = t.tmp().with_extension("moved");
        std::fs::rename(t.tmp(), &aside).expect("move");
        std::os::unix::fs::symlink(victim, t.tmp()).expect("link");
    }

    /// Runs `f` as on a system without `/proc/self/fd` (macOS).
    #[cfg(unix)]
    fn without_handle_paths(f: impl FnOnce()) {
        NO_HANDLE_PATHS.set(true);
        f();
        NO_HANDLE_PATHS.set(false);
    }

    /// HDS-146: without `/proc/self/fd`, DuckDB writes into a folder only
    /// this user can open, never through a name in the destination's folder.
    #[cfg(unix)]
    #[test]
    fn without_handle_paths_the_engine_writes_in_a_private_folder() {
        use std::os::unix::fs::PermissionsExt;
        without_handle_paths(|| {
            let dir = tempfile::tempdir().expect("tempdir");
            let dest = dir.path().join("out.csv");
            let mut t = Target::prepare(&dest, false)
                .expect("prepare")
                .expect("new");
            let p = t.engine_path().expect("path");
            assert_eq!(t.engine_path().expect("path"), p, "one file per target");
            let folder = p.parent().expect("folder").to_path_buf();
            assert!(!folder.starts_with(dir.path()), "{}", folder.display());
            let mode = std::fs::metadata(&folder)
                .expect("folder")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
            std::fs::write(&p, "a\n1\n").expect("write");
            t.commit().expect("commit");
            assert_eq!(std::fs::read_to_string(&dest).expect("read"), "a\n1\n");
            assert!(!folder.exists(), "the private folder is removed");

            // Nothing is left behind by an export that is given up either.
            let mut t = Target::prepare(&dest, true).expect("prepare").expect("new");
            let p = t.engine_path().expect("path");
            std::fs::write(&p, "x").expect("write");
            drop(t);
            assert!(!p.parent().expect("folder").exists());
            assert_eq!(std::fs::read_to_string(&dest).expect("read"), "a\n1\n");
            assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 1);
        });
    }

    #[cfg(unix)]
    #[test]
    fn without_handle_paths_writes_never_go_through_a_link() {
        without_handle_paths(check_writes_never_go_through_a_link);
    }

    #[cfg(unix)]
    #[test]
    fn without_handle_paths_every_format_is_exported() {
        without_handle_paths(check_copy_writes_every_format);
    }

    #[cfg(unix)]
    #[test]
    fn writes_never_go_through_a_link_put_at_the_temporary_name() {
        check_writes_never_go_through_a_link();
    }

    #[cfg(unix)]
    fn check_writes_never_go_through_a_link() {
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "keep").expect("write");
        let dest = dir.path().join("out.csv");

        // Row writer (connections, SQLite): writes go through the handle.
        let mut w = RowFileWriter::create(&dest, ExportFormat::Csv, false)
            .expect("create")
            .expect("new");
        swap_for_link(&w.target, &victim);
        w.columns(&[col("a", "TEXT")]).expect("columns");
        w.row(&[Some("x".into())]).expect("row");
        let e = w
            .finish()
            .expect_err("a swapped file is not moved into place");
        assert!(e.to_string().contains("was replaced"), "{e}");
        assert_eq!(std::fs::read_to_string(&victim).expect("read"), "keep");
        assert!(!dest.exists());

        // DuckDB COPY writes to the engine path.
        let conn = crate::analytics::open_engine().expect("engine");
        let mut t = Target::prepare(&dest, false)
            .expect("prepare")
            .expect("new");
        swap_for_link(&t, &victim);
        let sql = format!(
            "COPY (SELECT 1 AS a) TO {} (FORMAT csv, HEADER true, USE_TMP_FILE false)",
            quote_literal(&t.engine_path().expect("path").display().to_string())
        );
        conn.execute(&sql, []).expect("copy");
        assert_eq!(std::fs::read_to_string(&victim).expect("read"), "keep");
        let created = t.tmp().with_extension("moved");
        assert!(t.commit().is_err());
        assert_eq!(
            std::fs::read_to_string(&created).expect("read"),
            "a\n1\n",
            "the export went into the file created for it"
        );
        assert_eq!(std::fs::read_to_string(&victim).expect("read"), "keep");
        assert!(!dest.exists());
    }

    #[test]
    fn copy_writes_every_format_through_the_created_file() {
        check_copy_writes_every_format();
    }

    fn check_copy_writes_every_format() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = crate::analytics::open_engine().expect("engine");
        for format in [
            ExportFormat::Csv,
            ExportFormat::Parquet,
            ExportFormat::JsonLines,
        ] {
            let dest = dir.path().join(format!("out.{}", format.extension()));
            let out = copy_select(
                &conn,
                "SELECT range AS n, 'v' || range AS s FROM range(1000)",
                &dest,
                format,
                false,
                ExportOptions::default(),
            )
            .expect("export");
            assert_eq!(out.rows, 1000);
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM {}({})",
                        match format {
                            ExportFormat::Csv => "read_csv",
                            ExportFormat::Parquet => "read_parquet",
                            ExportFormat::JsonLines => "read_json",
                        },
                        quote_literal(&dest.display().to_string())
                    ),
                    [],
                    |r| r.get(0),
                )
                .expect("read back");
            assert_eq!(n, 1000, "{format:?}");
        }
        // Overwriting an existing file (confirmed) still works.
        let dest = dir.path().join("out.csv");
        copy_select(
            &conn,
            "SELECT 2 AS a",
            &dest,
            ExportFormat::Csv,
            true,
            ExportOptions::default(),
        )
        .expect("export");
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "a\n2\n");
        let partial = std::fs::read_dir(dir.path())
            .expect("ls")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("hds-partial"))
            .count();
        assert_eq!(partial, 0);
    }

    #[test]
    fn network_and_device_destinations_are_recognised() {
        for bad in [
            r"\\attacker\share\out.csv",
            "//attacker/share/out.csv",
            r"\/attacker/share/out.csv",
            r"/\attacker\share\out.csv",
            r"\\?\UNC\attacker\share\out.csv",
            r"\\.\UNC\attacker\share\out.csv",
            r"\??\UNC\attacker\share\out.csv",
            "/??/UNC/attacker/share/out.csv",
            r"\\.\pipe\name",
            r"\\.\C:\out.csv",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\Mup\attacker\share\out.csv",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\out.csv",
            r"\\?\pipe\name",
            r"\??\C:\out.csv",
            r"\\",
            "//",
        ] {
            assert!(is_network_or_device_path(bad), "{bad}");
        }
        for good in [
            r"C:\data\out.csv",
            "C:/data/out.csv",
            r"\\?\C:\data\out.csv",
            r"\\?\c:",
            "/home/me/out.csv",
            r"\data\out.csv",
            "out.csv",
            "relative/out.csv",
            r"\?\x",
            "",
        ] {
            assert!(!is_network_or_device_path(good), "{good}");
        }
    }

    #[test]
    fn exports_to_a_network_share_are_refused_before_anything_is_opened() {
        let conn = crate::analytics::open_engine().expect("engine");
        for bad in [
            r"\\attacker\share\out.csv",
            "//attacker/share/out.csv",
            r"\\?\UNC\attacker\share\out.csv",
        ] {
            let e = copy_select(
                &conn,
                "SELECT 1 AS a",
                Path::new(bad),
                ExportFormat::Csv,
                true,
                ExportOptions::default(),
            )
            .expect_err(bad);
            assert!(e.to_string().contains("network share"), "{bad}: {e}");
            assert!(RowFileWriter::create(Path::new(bad), ExportFormat::Csv, true).is_err());
        }
    }

    #[test]
    fn existing_destination_is_not_replaced_without_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("out.csv");
        std::fs::write(&dest, "precious").expect("write");
        let conn = crate::analytics::open_engine().expect("engine");
        let out = copy_select(
            &conn,
            "SELECT 1 AS a",
            &dest,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        assert!(out.already_exists && !out.written);
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "precious");

        let out = copy_select(
            &conn,
            "SELECT 1 AS a",
            &dest,
            ExportFormat::Csv,
            true,
            ExportOptions::default(),
        )
        .expect("export");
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
                true,
                ExportOptions::default()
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
