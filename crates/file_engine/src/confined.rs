//! DuckDB sessions that can open only the files they were given.
//!
//! SQL that comes from someone else (a view stored in a DuckDB file, a SQL
//! step or a calculated column in a shared recipe) can call DuckDB's file
//! readers (`read_text`, `read_csv`, `glob`, `FROM 'x.csv'`, …) with any
//! path. On every platform that reads any file the user can read; on
//! Windows a network path (`\\host\share\x`) is also an SMB sign-in that
//! sends the user's hash to `host` (HDS-088), and checking the SQL text
//! cannot catch every way to spell a path.
//!
//! A confined session therefore turns DuckDB's own file access off:
//! `allowed_paths` lists the files the caller checked
//! ([`crate::check_local_path`]), `allowed_directories` holds only a private,
//! empty scratch folder (used for exports and for spilling to disk), any
//! database to browse is attached first, and then
//! `enable_external_access = false` and `lock_configuration = true` make
//! the list final. DuckDB then refuses to read any other path, whatever the
//! SQL looks like.
//!
//! The allowlist does not stop DuckDB from *looking a path up*: it
//! canonicalises the path first (on Windows `CreateFileW`, which for
//! `\\host\share\x` is an SMB sign-in) and compares it afterwards. SQL from
//! someone else is therefore also checked before DuckDB binds it
//! ([`crate::sql_guard`]); the confined sessions do so for every statement
//! they run.
//!
//! Exports write into the scratch folder and are then copied to the
//! destination the user chose, with the same never-replace-unasked rule as
//! every other export ([`crate::export::Target`]).

use crate::error::{FileEngineError, FileEngineResult};
use crate::export::{
    ExportFormat, ExportOptions, ExportOutcome, Target, copy_select_staged, not_written,
};
use crate::format::check_local_path;
use crate::sql_text::quote_literal;
use duckdb::Connection;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Extension settings applied before the file allowlist (the rest of
/// [`crate::analytics::SAFE_SETTINGS`] without its lock).
const EXTENSION_SETTINGS: &str = "
    SET autoinstall_known_extensions = false;
    SET autoload_known_extensions = false;
    SET allow_community_extensions = false;
";

fn list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|i| quote_literal(i)).collect();
    format!("[{}]", quoted.join(", "))
}

/// The files of `files` that pass [`check_local_path`], as DuckDB is given
/// them, sorted and without repeats. A file that fails the check is left
/// out, so DuckDB refuses it too.
pub fn allowed_files(files: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| !f.as_os_str().is_empty() && check_local_path(f).is_ok())
        .map(|f| f.display().to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// An in-memory DuckDB session that can open only `files` (already
/// filtered by [`allowed_files`]) and, when given, the database `attach`
/// (path, alias) attached read-only. Returns the connection and its private
/// scratch folder, which must live as long as the connection.
pub fn open(
    files: &[String],
    attach: Option<(&Path, &str)>,
) -> FileEngineResult<(Connection, TempDir)> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("hds-duckdb-");
    // Results pass through this folder, and the system's temporary folder
    // may be shared: only this user may open it (HDS-146).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let scratch = builder
        .tempdir()
        .map_err(|e| FileEngineError::io(std::env::temp_dir(), e))?;
    let spill = scratch.path().join("spill");
    std::fs::create_dir(&spill).map_err(|e| FileEngineError::io(&spill, e))?;
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(EXTENSION_SETTINGS)?;
    if !files.is_empty() {
        conn.execute_batch(&format!("SET allowed_paths = {}", list(files)))?;
    }
    conn.execute_batch(&format!(
        "SET allowed_directories = {}; SET temp_directory = {};",
        list(&[scratch.path().display().to_string()]),
        quote_literal(&spill.display().to_string())
    ))?;
    if let Some((path, alias)) = attach {
        check_local_path(path)?;
        conn.execute_batch(&format!(
            "ATTACH {} AS {} (READ_ONLY)",
            quote_literal(&path.display().to_string()),
            crate::sql_text::quote_ident(alias)
        ))?;
    }
    conn.execute_batch("SET enable_external_access = false; SET lock_configuration = true;")?;
    Ok((conn, scratch))
}

/// Write the result of `select_sql` to `dest` from a confined session: DuckDB
/// writes into `scratch` (the only folder it may write to), then the file is
/// moved into place. An existing `dest` is only replaced with `overwrite`.
pub fn export(
    conn: &Connection,
    scratch: &Path,
    select_sql: &str,
    dest: &Path,
    format: ExportFormat,
    overwrite: bool,
    options: ExportOptions,
) -> FileEngineResult<ExportOutcome> {
    let Some(target) = Target::prepare(dest, overwrite)? else {
        return Ok(not_written(dest));
    };
    let staged = scratch.join(format!("export.{}", format.extension()));
    let out = copy_select_staged(
        conn,
        select_sql,
        &staged,
        format,
        true,
        options,
        Some(scratch),
    );
    let result = out.and_then(|out| {
        copy_into(&staged, &target)?;
        target.commit()?;
        Ok(ExportOutcome {
            path: dest.display().to_string(),
            written: true,
            already_exists: false,
            rows: out.rows,
        })
    });
    let _ = std::fs::remove_file(&staged);
    result
}

/// Copy `from` into the target's own temporary file, through its handle:
/// the temporary file is created exclusively and [`Target::commit`] checks
/// that its name still names that file, so it is written, never replaced.
fn copy_into(from: &Path, target: &Target) -> FileEngineResult<()> {
    use std::io::Write;
    let mut src = std::fs::File::open(from).map_err(|e| FileEngineError::io(from, e))?;
    let mut w = target.writer()?;
    std::io::copy(&mut src, &mut w).map_err(|e| FileEngineError::io(target.tmp(), e))?;
    w.flush()
        .map_err(|e| FileEngineError::io(target.tmp(), e))?;
    w.into_inner()
        .map_err(|e| FileEngineError::io(target.tmp(), e.into_error()))?
        .sync_all()
        .map_err(|e| FileEngineError::io(target.tmp(), e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_files_and_the_scratch_folder_can_be_opened() {
        let d = tempfile::tempdir().expect("tempdir");
        let allowed = d.path().join("a.csv");
        std::fs::write(&allowed, "x\n1\n2\n").expect("write");
        let secret = d.path().join("secret.txt");
        std::fs::write(&secret, "s\n").expect("write");
        let sibling = d.path().join("a.csv.bak");
        std::fs::write(&sibling, "x\n9\n").expect("write");
        let files = allowed_files(&[
            allowed.clone(),
            allowed.clone(),
            PathBuf::from(r"\\attacker\share\x.csv"),
            PathBuf::from("//attacker/share/x.csv"),
        ]);
        assert_eq!(files, vec![allowed.display().to_string()]);
        let (conn, scratch) = open(&files, None).expect("open");
        let lit = |p: &Path| quote_literal(&p.display().to_string());
        let n: i64 = conn
            .query_row(
                &format!("SELECT count(*) FROM read_csv_auto({})", lit(&allowed)),
                [],
                |r| r.get(0),
            )
            .expect("allowed file");
        assert_eq!(n, 2);
        for sql in [
            format!("SELECT * FROM read_text({})", lit(&secret)),
            format!("SELECT * FROM read_csv_auto({})", lit(&sibling)),
            format!("SELECT * FROM {}", lit(&secret)),
            format!(
                "SELECT * FROM glob({})",
                quote_literal(&format!("{}/*", d.path().display()))
            ),
            format!(
                "SELECT * FROM read_text({})",
                quote_literal(&format!(
                    "{}/../{}",
                    scratch.path().display(),
                    secret.display()
                ))
            ),
            "SET enable_external_access = true".to_string(),
            "SET allowed_paths = ['/']".to_string(),
            format!("ATTACH {} AS x", lit(&d.path().join("new.duckdb"))),
            format!("COPY (SELECT 1) TO {}", lit(&d.path().join("out.csv"))),
        ] {
            assert!(conn.execute_batch(&sql).is_err(), "{sql}");
        }
        assert!(!d.path().join("new.duckdb").exists());
        assert!(!d.path().join("out.csv").exists());
        // Large sorts can still spill into the scratch folder.
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM (SELECT * FROM range(2000000) ORDER BY random())",
                [],
                |r| r.get(0),
            )
            .expect("sort");
        assert_eq!(n, 2_000_000);
        let dest = d.path().join("out.parquet");
        let out = export(
            &conn,
            scratch.path(),
            "SELECT * FROM range(10)",
            &dest,
            ExportFormat::Parquet,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        assert!(out.written);
        assert_eq!(out.rows, 10);
        assert!(dest.is_file());
        let again = export(
            &conn,
            scratch.path(),
            "SELECT 1",
            &dest,
            ExportFormat::Parquet,
            false,
            ExportOptions::default(),
        )
        .expect("export");
        assert!(again.already_exists && !again.written);
        // CSV text that starts like a formula is still marked when the
        // session is confined (the export is staged in the scratch folder).
        let csv = d.path().join("out.csv");
        let out = export(
            &conn,
            scratch.path(),
            "SELECT '=1+1' AS f, 2 AS n",
            &csv,
            ExportFormat::Csv,
            false,
            ExportOptions::default(),
        )
        .expect("csv export");
        assert!(out.written);
        let text = std::fs::read_to_string(&csv).expect("read csv");
        assert!(text.contains("'=1+1"), "{text}");
        let leftovers: Vec<_> = std::fs::read_dir(scratch.path())
            .expect("scratch")
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .filter(|n| n != "spill")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn a_network_database_is_never_attached() {
        assert!(open(&[], Some((Path::new(r"\\attacker\share\x.duckdb"), "db"))).is_err());
        assert!(open(&[], Some((Path::new("//attacker/share/x.duckdb"), "db"))).is_err());
    }

    /// HDS-146: on a system without `/proc/self/fd` (macOS) DuckDB writes
    /// into a private folder, which must be one this session may write to.
    #[cfg(unix)]
    #[test]
    fn exports_work_without_handle_paths() {
        crate::export::NO_HANDLE_PATHS.set(true);
        let d = tempfile::tempdir().expect("tempdir");
        let (conn, scratch) = open(&[], None).expect("open");
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(scratch.path())
                .expect("scratch")
                .permissions(),
        );
        assert_eq!(
            mode & 0o777,
            0o700,
            "only this user may open the scratch folder"
        );
        for format in [
            ExportFormat::Csv,
            ExportFormat::Parquet,
            ExportFormat::JsonLines,
        ] {
            let dest = d.path().join(format!("out.{}", format.extension()));
            let out = export(
                &conn,
                scratch.path(),
                "SELECT range AS n, '=' || range AS s FROM range(1000)",
                &dest,
                format,
                false,
                ExportOptions::default(),
            )
            .expect("export");
            assert_eq!(out.rows, 1000, "{format:?}");
            assert!(std::fs::metadata(&dest).expect("written").len() > 1000);
        }
        let csv = std::fs::read_to_string(d.path().join("out.csv")).expect("read");
        assert!(
            csv.starts_with(
                "n,s
0,'=0
"
            ),
            "{}",
            &csv[..40]
        );
        assert_eq!(csv.lines().count(), 1001);
        let left = std::fs::read_dir(scratch.path()).expect("ls").count();
        assert_eq!(left, 1, "only the spill folder is left");
        crate::export::NO_HANDLE_PATHS.set(false);
    }
}
