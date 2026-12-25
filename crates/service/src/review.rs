//! What a pipeline may do only once a person approved it (security scan
//! F37, C3, C15, C45, C47).
//!
//! A pipeline file can come from someone else (a Git pull, an imported
//! file), so a run started from the editor carries out these activities
//! only when the person approved them, as SQL Studio asks before
//! data-changing statements (HDS-081):
//!
//! - a SQL activity on a writable connection whose statements change data
//!   or structure (anything a read-only connection refuses, and `INSERT`,
//!   `UPDATE`, `DELETE`, `MERGE` or `INTO` anywhere in a statement);
//! - a SQL or Copy activity on Local DuckDB, which can read and write any
//!   of the person's files;
//! - a Copy or Run-recipe activity that writes outside the project folder
//!   (or into its `.git` folder).
//!
//! An approval names one activity exactly as it was shown (a SHA-256 of its
//! definition), so any change asks again. Approvals are kept in the app's
//! data folder ([`ApprovalStore`]). Scheduled runs carry out the pipeline
//! pinned when the schedule was saved; saving a schedule asks the same
//! questions first, and a scheduled run carries out only what was approved
//! ([`RunApproval::recorded`]), so schedules saved by earlier versions are
//! reviewed when they are saved again.
//!
//! Whatever was approved, a destination or source on a network share, a
//! device path or a URL is refused ([`check_local_path`]), and a Copy
//! activity on a connection runs only a query that reads
//! ([`check_copy_reads`]), with the database refusing changes too where it
//! can (`hds_connectors::export_query_read_only`).

use std::collections::{BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};

use hds_connectors::{Driver, check_read_only};
use hds_file_engine::sql_text::{
    Dialect, TokenKind, leading_keyword_in, split_statements_in, tokenize, words_in,
};
use hds_runtime::{ActivityKind, Pipeline};
use sha2::{Digest, Sha256};

/// Which activities a host carries out without asking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RunApproval {
    /// Everything: for a caller that checked what the pipeline does itself
    /// (tests of the activities). The app's and the runtime's runs use
    /// [`RunApproval::Listed`].
    #[default]
    Pinned,
    /// Only the activities whose fingerprints are listed, of those that need
    /// approval: a run from the editor (what the person just approved), and
    /// a scheduled run ([`RunApproval::recorded`]: what was approved when
    /// the schedule was saved).
    Listed(HashSet<String>),
}

impl RunApproval {
    /// The approvals recorded in `store`, for a scheduled run. Saving a
    /// schedule records the approvals of its pinned pipeline, so a schedule
    /// saved by an earlier version, which did not ask, is refused what needs
    /// approval until it is saved again. A store that cannot be read
    /// approves nothing.
    pub fn recorded(store: &ApprovalStore) -> Self {
        match store.load() {
            Ok(set) => Self::Listed(set),
            Err(e) => {
                tracing::warn!("pipeline approvals could not be read: {e}");
                Self::Listed(HashSet::new())
            }
        }
    }

    pub fn allows(&self, fingerprint: &str) -> bool {
        match self {
            Self::Pinned => true,
            Self::Listed(set) => set.contains(fingerprint),
        }
    }
}

/// Why an activity needs approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// Statements that change data or structure (their kinds, such as
    /// `DELETE`), on a connection.
    ChangesData(Vec<String>),
    /// Runs on Local DuckDB, which can read and write the person's files.
    LocalDuckDb,
    /// Writes this file outside the project folder.
    OutsideProject(String),
}

impl Need {
    pub fn describe(&self) -> String {
        match self {
            Self::ChangesData(kinds) => format!("changes the database ({})", kinds.join(", ")),
            Self::LocalDuckDb => {
                "runs SQL on Local DuckDB, which can read and write your files".to_string()
            }
            Self::OutsideProject(dest) => format!("writes {dest}, outside the project folder"),
        }
    }
}

/// An activity a person must approve before a run carries it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewItem {
    /// The pipeline the activity belongs to (the run's own, or one it calls).
    pub pipeline_id: String,
    pub activity_id: String,
    pub activity_name: String,
    /// The connection the activity runs on; empty for Local DuckDB.
    pub connection_id: String,
    pub needs: Vec<Need>,
    /// What an approval of this activity records.
    pub fingerprint: String,
}

impl ReviewItem {
    pub fn describe(&self) -> String {
        self.needs
            .iter()
            .map(Need::describe)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The fingerprint an approval records: SHA-256 of the activity's whole
/// definition (SQL, connection, database, destination, format…).
pub fn fingerprint(kind: &ActivityKind) -> String {
    let mut h = Sha256::new();
    h.update(b"hds-run-review-v1\0");
    // Serialising an activity kind cannot fail (strings, numbers, maps).
    h.update(serde_json::to_vec(kind).unwrap_or_default());
    hex::encode(h.finalize())
}

/// Words that write wherever they appear in a statement that otherwise
/// reads: a data-modifying `WITH` (PostgreSQL), `EXPLAIN ANALYZE DELETE`,
/// `SELECT … INTO new_table`.
const WRITING_WORDS: [&str; 5] = ["insert", "update", "delete", "merge", "into"];

/// The kinds of the statements of `sql` that change data or structure, as
/// each of `drivers` reads them: those a read-only connection refuses, and
/// reading statements that hold a [`WRITING_WORDS`] word.
///
/// A carriage return is read as a line break: PostgreSQL and DuckDB end a
/// `--` comment there, so what follows it runs (scan F11). Where a dialect
/// does not, this finds more, never less.
pub fn data_changes(sql: &str, drivers: &[Driver]) -> Vec<String> {
    let sql = sql.replace('\r', "\n");
    let mut kinds = BTreeSet::new();
    for &d in drivers {
        for s in split_statements_in(&sql, d.dialect()) {
            if check_read_only(d, &s).is_err() {
                let kw = leading_keyword_in(&s, d.dialect()).to_ascii_uppercase();
                kinds.insert(if kw.is_empty() { "SQL".into() } else { kw });
            } else if pragma_changes(&s, d.dialect()) {
                // SQLite's read-only check lets every PRAGMA through (its
                // read-only mode refuses those that write); on a writable
                // connection a PRAGMA that sets a value changes the file.
                kinds.insert("PRAGMA".into());
            } else if let Some(w) = words_in(&s, d.dialect())
                .into_iter()
                .find(|w| WRITING_WORDS.contains(&w.as_str()))
            {
                kinds.insert(w.to_ascii_uppercase());
            }
        }
    }
    kinds.into_iter().collect()
}

/// PRAGMAs whose argument names what to read (a table, an index, a row
/// count to report), not a value to set.
const PRAGMAS_READING_AN_ARGUMENT: [&str; 10] = [
    "table_info",
    "table_xinfo",
    "table_list",
    "index_list",
    "index_info",
    "index_xinfo",
    "foreign_key_list",
    "foreign_key_check",
    "integrity_check",
    "quick_check",
];

/// PRAGMAs that change the database file even without an argument.
const PRAGMAS_WRITING_WITHOUT_ARGUMENT: [&str; 3] =
    ["optimize", "wal_checkpoint", "incremental_vacuum"];

/// Whether a `PRAGMA` statement may change the database: it sets a value
/// (`PRAGMA [schema.]name = value`, or `name(value)` for a PRAGMA that does
/// not read its argument), or it is one that writes anyway
/// ([`PRAGMAS_WRITING_WITHOUT_ARGUMENT`]). Anything not understood counts
/// as a change. False for statements that are not PRAGMAs.
///
/// A leading `EXPLAIN` or `EXPLAIN QUERY PLAN` is skipped: SQLite applies
/// flag PRAGMAs (`foreign_keys`, `ignore_check_constraints`,
/// `writable_schema`, `query_only`, …) while it compiles the statement, so
/// explaining one changes the session as running it does. A bare `EXPLAIN`
/// with nothing after it counts as a change, as anything not understood.
pub fn pragma_changes(statement: &str, dialect: Dialect) -> bool {
    let all: Vec<_> = tokenize(statement, dialect)
        .into_iter()
        .filter(|t| !t.is_trivia())
        .collect();
    let is_word = |i: usize, w: &str| {
        all.get(i)
            .is_some_and(|t| t.kind == TokenKind::Word && t.text(statement).eq_ignore_ascii_case(w))
    };
    let mut start = 0;
    let mut explained = false;
    while is_word(start, "explain") {
        explained = true;
        start += 1;
        if is_word(start, "query") && is_word(start + 1, "plan") {
            start += 2;
        }
    }
    let tokens = &all[start..];
    let Some(first) = tokens.first() else {
        return explained;
    };
    if first.kind != TokenKind::Word || !first.text(statement).eq_ignore_ascii_case("pragma") {
        return false;
    }
    let name_of = |i: usize| {
        tokens.get(i).and_then(|t| match t.kind {
            TokenKind::Word => Some(t.text(statement).to_ascii_lowercase()),
            TokenKind::QuotedIdent | TokenKind::Str => {
                let text = t.text(statement);
                let inner = text.get(1..text.len().saturating_sub(1)).unwrap_or("");
                Some(inner.to_ascii_lowercase())
            }
            _ => None,
        })
    };
    let Some(mut name) = name_of(1) else {
        return true;
    };
    let mut rest = 2;
    if tokens.get(2).is_some_and(|t| t.text(statement) == ".") {
        let Some(n) = name_of(3) else {
            return true;
        };
        name = n;
        rest = 4;
    }
    match tokens.get(rest) {
        None => PRAGMAS_WRITING_WITHOUT_ARGUMENT.contains(&name.as_str()),
        Some(t) if t.kind == TokenKind::Open => {
            !PRAGMAS_READING_AN_ARGUMENT.contains(&name.as_str())
        }
        // `=` or anything else after the name.
        Some(_) => true,
    }
}

/// Every driver, for checking SQL whose connection is not known yet.
pub const ALL_DRIVERS: [Driver; Driver::ALL.len()] = Driver::ALL;

/// A Copy activity exports what one query reads: refuse a query that
/// would also change data (a data-modifying `WITH` passes the read-only
/// check, whose first word is all it looks at).
pub fn check_copy_reads(sql: &str, driver: Driver) -> Result<(), String> {
    let kinds = data_changes(sql, &[driver]);
    if kinds.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "a Copy activity runs one query that only reads, and this one also has {}",
            kinds.join(", ")
        ))
    }
}

/// Whether `text` names a place beyond this computer's own disks: a
/// Windows network share or device path in any of its spellings
/// (`\\host\share`, `//host/share`, `\\?\UNC\…`, `\\.\…`, `\??\UNC\…`), or a
/// URL. Opening a share makes Windows send the person's sign-in hash to
/// that server. Checked as text, the same on every platform.
// TODO(unify): replace with the shared local-path check of hds_core once
// it exists (another change of the same scan adds `hds_core::local_path`).
pub fn is_network_or_device_path(text: &str) -> bool {
    let t = text.trim_start();
    let sep = |c: char| c == '\\' || c == '/';
    let mut chars = t.chars();
    let (a, b) = (chars.next(), chars.next());
    if a.is_some_and(sep) && b.is_some_and(sep) {
        return true;
    }
    // NT object-manager paths: `\??\UNC\host\share`, `\??\C:\…`.
    if a.is_some_and(sep) && t.get(1..3) == Some("??") && t[3..].starts_with(sep) {
        return true;
    }
    if let Some((scheme, _)) = t.split_once("://") {
        // One letter is a Windows drive (`C://data`), not a scheme.
        return scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    }
    false
}

/// Refuse a file path that is not on this computer's own disks.
pub fn check_local_path(what: &str, text: &str) -> Result<(), String> {
    if is_network_or_device_path(text) {
        Err(format!(
            "the {what} {text} is a network share, device path or URL; pipelines read and write \
             only files on this computer's own disks"
        ))
    } else {
        Ok(())
    }
}

/// Whether `dest` is inside the project folder `project` and not in a
/// `.git` folder: an absolute path with no `..` part, below the project
/// once folder links are followed. A relative path is not (it would be
/// read from the process's own folder).
///
/// A project from someone else can hold a folder link (`out ->
/// ~/.config/autostart`, `h -> .git/hooks`), so both paths are compared
/// as their nearest existing folder resolves ([`resolved`]). Windows reads
/// `.git.`, `.git ` and the short name `GIT~1` as `.git` ([`is_git_name`]).
/// The check is made just before an activity writes; a link created in
/// between (by another program) is not seen.
pub fn inside_project(dest: &str, project: Option<&Path>) -> bool {
    let Some(project) = project else {
        return false;
    };
    let dest = Path::new(dest);
    if !dest.is_absolute() || dest.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let (Some(dest), Some(root)) = (resolved(dest), resolved(project)) else {
        return false;
    };
    let Ok(rest) = dest.strip_prefix(&root) else {
        return false;
    };
    let mut parts = rest.components().peekable();
    parts.peek().is_some()
        && parts.all(|c| match c {
            Component::Normal(name) => !is_git_name(&name.to_string_lossy()),
            _ => false,
        })
}

/// `path` with its nearest existing ancestor (or itself, when it exists)
/// resolved: links followed, `.` parts dropped. The parts below that
/// ancestor, not made yet, are kept as spelled. `None` when the ancestor
/// cannot be resolved (a dangling link, no permission).
fn resolved(path: &Path) -> Option<PathBuf> {
    let existing = path
        .ancestors()
        .find(|a| !a.as_os_str().is_empty() && std::fs::symlink_metadata(a).is_ok())?;
    let rest = path.strip_prefix(existing).ok()?;
    let mut out = std::fs::canonicalize(existing).ok()?;
    for c in rest.components() {
        match c {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Whether a path part names a `.git` folder as Windows reads it too:
/// trailing dots and spaces dropped, an alternate data stream
/// (`.git::$INDEX_ALLOCATION`) ignored, and the short names `GIT~1`, `GIT~2`….
/// Compared without case.
pub fn is_git_name(part: &str) -> bool {
    let base = part.split(':').next().unwrap_or(part);
    let base = base.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    base == ".git"
        || base
            .strip_prefix("git~")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What `kind` needs approval for, apart from the data changes of a SQL
/// activity on a connection (those depend on the connection: see
/// [`data_changes`]).
pub fn needs_without_connection(kind: &ActivityKind, project: Option<&Path>) -> Vec<Need> {
    let mut needs = Vec::new();
    match kind {
        ActivityKind::Sql { connection_id, .. } if connection_id.is_empty() => {
            needs.push(Need::LocalDuckDb);
        }
        ActivityKind::Copy {
            connection_id,
            dest,
            ..
        } => {
            if connection_id.is_empty() {
                needs.push(Need::LocalDuckDb);
            }
            if !inside_project(dest, project) {
                needs.push(Need::OutsideProject(dest.clone()));
            }
        }
        ActivityKind::RunRecipe { dest, .. } if !inside_project(dest, project) => {
            needs.push(Need::OutsideProject(dest.clone()));
        }
        _ => {}
    }
    needs
}

/// Everything `kind` may need approval for, whatever its connection is.
pub fn needs(kind: &ActivityKind, project: Option<&Path>) -> Vec<Need> {
    let mut out = Vec::new();
    if let ActivityKind::Sql {
        connection_id, sql, ..
    } = kind
        && !connection_id.is_empty()
    {
        let kinds = data_changes(sql, &ALL_DRIVERS);
        if !kinds.is_empty() {
            out.push(Need::ChangesData(kinds));
        }
    }
    out.extend(needs_without_connection(kind, project));
    out
}

/// How deep [`review`] follows pipelines that run other pipelines.
const MAX_DEPTH: usize = hds_runtime::MAX_PIPELINE_DEPTH + 1;

/// The activities of `pipeline`, and of the pipelines it runs (their
/// pinned copies, or else as `load` reads them), that need approval.
/// Called before a run from the editor and before a schedule is saved.
pub fn review(
    pipeline: &Pipeline,
    project: Option<&Path>,
    load: &dyn Fn(&str) -> Result<Pipeline, String>,
) -> Vec<ReviewItem> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk(pipeline, project, load, 0, &mut seen, &mut out);
    out
}

fn walk(
    pipeline: &Pipeline,
    project: Option<&Path>,
    load: &dyn Fn(&str) -> Result<Pipeline, String>,
    depth: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<ReviewItem>,
) {
    for a in &pipeline.activities {
        let needs = needs(&a.kind, project);
        if !needs.is_empty() {
            let fingerprint = fingerprint(&a.kind);
            if seen.insert(fingerprint.clone()) {
                out.push(ReviewItem {
                    pipeline_id: pipeline.id.clone(),
                    activity_id: a.id.clone(),
                    activity_name: a.name.clone(),
                    connection_id: match &a.kind {
                        ActivityKind::Sql { connection_id, .. }
                        | ActivityKind::Copy { connection_id, .. } => connection_id.clone(),
                        _ => String::new(),
                    },
                    needs,
                    fingerprint,
                });
            }
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let mut kind = a.kind.clone();
        if let Some((child_id, pinned)) = kind.pinned_child_mut() {
            // A child that cannot be read fails the run anyway.
            let child = match pinned.take() {
                Some(p) => Some(*p),
                None => load(child_id).ok(),
            };
            if let Some(child) = child {
                walk(&child, project, load, depth + 1, seen, out);
            }
        }
    }
}

/// The activities a person approved, kept in the app's data folder.
pub struct ApprovalStore {
    file: PathBuf,
}

/// At most this many approvals are kept; the oldest go first.
const MAX_APPROVALS: usize = 5000;

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Stored {
    version: u32,
    /// Oldest first.
    approved: Vec<String>,
}

impl ApprovalStore {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into() }
    }

    /// The store in the app's data folder.
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join("approved-pipeline-activities.json"))
    }

    fn read(&self) -> Result<Stored, String> {
        match std::fs::read_to_string(&self.file) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| {
                format!(
                    "{} is damaged ({e}); no pipeline activity is approved until it is fixed or \
                     removed",
                    self.file.display()
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Stored::default()),
            Err(e) => Err(format!("{}: {e}", self.file.display())),
        }
    }

    /// The approved fingerprints.
    pub fn load(&self) -> Result<HashSet<String>, String> {
        Ok(self.read()?.approved.into_iter().collect())
    }

    /// Record approvals of `fingerprints` (SHA-256 hex digests only).
    pub fn approve(&self, fingerprints: &[String]) -> Result<(), String> {
        if let Some(bad) = fingerprints
            .iter()
            .find(|f| f.len() != 64 || !f.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!("{bad:?} is not an activity fingerprint"));
        }
        // Read, change and write as one step, so approvals made at the same
        // time are all kept. Only the app records approvals.
        static WRITING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _writing = WRITING.lock();
        let mut stored = self.read()?;
        stored.version = 1;
        for f in fingerprints {
            stored.approved.retain(|x| x != f);
            stored.approved.push(f.to_ascii_lowercase());
        }
        let extra = stored.approved.len().saturating_sub(MAX_APPROVALS);
        stored.approved.drain(..extra);
        let dir = self
            .file
            .parent()
            .ok_or("the approvals file has no folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(&stored).map_err(|e| e.to_string())?;
        // Randomly named, created exclusively with owner-only permissions.
        let mut tmp =
            tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::io::Write::write_all(&mut tmp, text.as_bytes())
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| format!("{}: {e}", tmp.path().display()))?;
        tmp.persist(&self.file)
            .map(|_| ())
            .map_err(|e| format!("{}: {}", self.file.display(), e.error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hds_runtime::Activity;

    fn sql(conn: &str, text: &str) -> ActivityKind {
        ActivityKind::Sql {
            connection_id: conn.into(),
            database: String::new(),
            sql: text.into(),
        }
    }

    #[test]
    fn data_changes_are_found_past_comments_and_inside_with() {
        for (text, kind) in [
            ("DROP TABLE orders", "DROP"),
            ("-- note\nDELETE FROM t", "DELETE"),
            ("/* x */ update t set a = 1", "UPDATE"),
            (
                "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
                "DELETE",
            ),
            ("WITH x AS (SELECT 1) DELETE FROM t", "DELETE"),
            ("EXPLAIN ANALYZE DELETE FROM t", "DELETE"),
            ("SELECT * INTO copy_of_t FROM t", "INTO"),
            ("INSERT INTO t VALUES (1)", "INSERT"),
            ("CREATE TABLE t (x INT)", "CREATE"),
            ("TRUNCATE t", "TRUNCATE"),
            ("SET search_path = x", "SET"),
            ("SELECT 1; GRANT ALL ON t TO bob", "GRANT"),
        ] {
            let kinds = data_changes(text, &ALL_DRIVERS);
            assert!(kinds.contains(&kind.to_string()), "{text}: {kinds:?}");
        }
        for text in [
            "SELECT * FROM t",
            "-- DROP TABLE t\nSELECT 1",
            "SELECT 'DELETE FROM t'",
            "WITH a AS (SELECT 1) SELECT * FROM a",
        ] {
            assert!(data_changes(text, &ALL_DRIVERS).is_empty(), "{text}");
        }
    }

    /// F37 (review): SQLite PRAGMAs that set a value are data changes for
    /// SQLite too, whose read-only check lets every PRAGMA through.
    #[test]
    fn sqlite_pragmas_that_set_values_change_data() {
        for text in [
            "PRAGMA schema_version = 1",
            "PRAGMA user_version = 7",
            "PRAGMA journal_mode = OFF",
            "pragma main.user_version=7",
            "PRAGMA \"main\".\"user_version\" = 7",
            "PRAGMA [user_version] = 7",
            "PRAGMA /* x */ user_version -- y\n = 7",
            "PRAGMA user_version(7)",
            "PRAGMA journal_mode('off')",
            "PRAGMA writable_schema = ON",
            "PRAGMA query_only = OFF",
            "PRAGMA wal_checkpoint(TRUNCATE)",
            "PRAGMA incremental_vacuum",
            "PRAGMA optimize",
            "PRAGMA",
            "SELECT 1; PRAGMA user_version = 7",
            "EXPLAIN PRAGMA foreign_keys=OFF",
            "EXPLAIN QUERY PLAN PRAGMA ignore_check_constraints=ON",
            "EXPLAIN PRAGMA writable_schema=ON",
            "EXPLAIN PRAGMA query_only=1",
            "explain -- x\n query /* y */ plan pragma main.foreign_keys(0)",
            "EXPLAIN",
            "EXPLAIN QUERY PLAN",
        ] {
            let kinds = data_changes(text, &[Driver::Sqlite]);
            assert_eq!(kinds, ["PRAGMA"], "{text}");
            assert!(check_copy_reads(text, Driver::Sqlite).is_err(), "{text}");
        }
        for text in [
            "PRAGMA user_version",
            "PRAGMA main.journal_mode",
            "PRAGMA table_info(users)",
            "PRAGMA main.index_list('users')",
            "PRAGMA integrity_check",
            "PRAGMA quick_check(10)",
            "SELECT 'PRAGMA user_version = 7'",
            "EXPLAIN PRAGMA user_version",
            "EXPLAIN QUERY PLAN PRAGMA table_info(users)",
            "EXPLAIN SELECT 1",
            "EXPLAIN QUERY PLAN SELECT * FROM users",
        ] {
            assert!(data_changes(text, &[Driver::Sqlite]).is_empty(), "{text}");
        }
        assert!(!pragma_changes("SELECT 1", Dialect::Sqlite));
    }

    /// Security scan C45: a Copy activity's query must only read.
    #[test]
    fn copy_queries_only_read() {
        let cte = "WITH d AS (DELETE FROM orders RETURNING *) SELECT * FROM d";
        let e = check_copy_reads(cte, Driver::Postgres).expect_err("writes");
        assert!(e.contains("DELETE"), "{e}");
        assert!(check_copy_reads("SELECT * FROM orders", Driver::Postgres).is_ok());
        assert!(
            check_copy_reads("WITH x AS (SELECT 1) UPDATE t SET a = 1", Driver::Sqlite).is_err()
        );
    }

    /// Security scan C15 / C47: the Windows spellings of shares and
    /// devices, checked the same on every platform.
    #[test]
    fn network_and_device_paths_are_recognised() {
        for bad in [
            r"\\attacker\share\out.csv",
            "//attacker/share/out.csv",
            r"\/attacker/share",
            r"/\attacker\share",
            r"\\?\UNC\attacker\share\out.csv",
            r"\\?\C:\data\out.csv",
            r"\\.\pipe\x",
            r"\\.\C:\out.csv",
            r"\??\UNC\attacker\share\out.csv",
            r"\??\C:\out.csv",
            "/??/UNC/attacker/share",
            "  \\\\attacker\\share",
            "smb://attacker/share/out.csv",
            "file://attacker/share/out.csv",
            "http://example.com/x.csv",
        ] {
            assert!(is_network_or_device_path(bad), "{bad}");
            assert!(check_local_path("destination", bad).is_err(), "{bad}");
        }
        for good in [
            "/home/me/out.csv",
            r"C:\data\out.csv",
            "C:/data/out.csv",
            "C://data/out.csv",
            "out.csv",
            r"data\out.csv",
            "/data/??/x.csv",
        ] {
            assert!(!is_network_or_device_path(good), "{good}");
        }
    }

    /// `path` as an absolute path on this system: on a drive on Windows.
    fn at(path: &str) -> String {
        format!("{}{path}", if cfg!(windows) { "C:" } else { "" })
    }

    fn absolute(path: &str) -> PathBuf {
        PathBuf::from(at(path))
    }

    #[test]
    fn destinations_inside_the_project() {
        let p = absolute("/work/proj");
        let p = p.as_path();
        assert!(inside_project(&at("/work/proj/out/a.csv"), Some(p)));
        assert!(!inside_project(&at("/work/proj/../secret.csv"), Some(p)));
        assert!(!inside_project(
            &at("/work/proj/.git/hooks/post-checkout"),
            Some(p)
        ));
        assert!(!inside_project(&at("/work/proj/.GIT/config"), Some(p)));
        assert!(!inside_project(&at("/work/projx/a.csv"), Some(p)));
        assert!(!inside_project(&at("/work/proj"), Some(p)));
        assert!(!inside_project("out/a.csv", Some(p)));
        assert!(!inside_project(&at("/work/proj/a.csv"), None));
        assert!(!inside_project(&at("/home/me/.bashrc"), Some(p)));
    }

    /// Review C15: Windows reads `.git.`, `.git ` (trailing dots and
    /// spaces dropped) and the short name `GIT~1` as the `.git` folder; a
    /// `.git` folder deeper down (a nested repository) runs hooks too.
    #[test]
    fn windows_spellings_of_git_are_not_inside() {
        let p = absolute("/work/proj");
        let p = p.as_path();
        for dest in [
            "/work/proj/.git./hooks/post-checkout",
            "/work/proj/.git /hooks/post-checkout",
            "/work/proj/.git. . /hooks/x",
            "/work/proj/GIT~1/hooks/post-checkout",
            "/work/proj/git~2/config",
            "/work/proj/.git::$INDEX_ALLOCATION/hooks/post-checkout",
            "/work/proj/vendor/lib/.git/hooks/post-checkout",
        ] {
            assert!(!inside_project(&at(dest), Some(p)), "{dest}");
        }
        for dest in [
            "/work/proj/.github/x.csv",
            "/work/proj/git/x.csv",
            "/work/proj/.gitx",
        ] {
            assert!(inside_project(&at(dest), Some(p)), "{dest}");
        }
    }

    /// Review C15: a folder link committed to the project (`out ->
    /// ~/.config/autostart`, `h -> .git/hooks`) takes a destination spelled
    /// inside the project out of it.
    #[cfg(unix)]
    #[test]
    fn folder_links_are_followed() {
        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path().join("proj");
        let outside = tmp.path().join("autostart");
        std::fs::create_dir_all(root.join(".git/hooks")).expect("git");
        std::fs::create_dir_all(root.join("data")).expect("data");
        std::fs::create_dir_all(&outside).expect("outside");
        std::os::unix::fs::symlink(&outside, root.join("out")).expect("link");
        std::os::unix::fs::symlink(root.join(".git/hooks"), root.join("h")).expect("link");
        std::os::unix::fs::symlink("data", root.join("inner")).expect("link");
        std::os::unix::fs::symlink(outside.join("x.csv"), root.join("data/file.csv"))
            .expect("link");
        let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
        assert!(!inside_project(&at("out/x.desktop"), Some(&root)));
        assert!(!inside_project(&at("out/new/deeper/x.csv"), Some(&root)));
        assert!(!inside_project(&at("h/post-checkout"), Some(&root)));
        assert!(
            !inside_project(&at("data/file.csv"), Some(&root)),
            "a file link"
        );
        // A link that stays in the project, and folders not made yet.
        assert!(inside_project(&at("inner/x.csv"), Some(&root)));
        assert!(inside_project(&at("data/x.csv"), Some(&root)));
        assert!(inside_project(&at("data/new/x.csv"), Some(&root)));
        // The project folder itself reached through a link.
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&root, &alias).expect("link");
        assert!(inside_project(&at("data/x.csv"), Some(&alias)));
        assert!(!inside_project(&at("out/x.csv"), Some(&alias)));
    }

    /// Review F11: PostgreSQL and DuckDB end a `--` comment at a carriage
    /// return too, so what follows it runs.
    #[test]
    fn comments_ended_by_a_carriage_return_hide_nothing() {
        for text in [
            "SELECT 1 --\r; DROP TABLE t",
            "SELECT 1 -- x\rDELETE FROM t",
        ] {
            assert!(
                !data_changes(text, &[Driver::Postgres]).is_empty(),
                "{text:?}"
            );
            assert!(
                !data_changes(text, &[Driver::DuckDb]).is_empty(),
                "{text:?}"
            );
            assert!(
                check_copy_reads(text, Driver::Postgres).is_err(),
                "{text:?}"
            );
        }
        assert!(data_changes("SELECT '--\r; DROP TABLE t'", &ALL_DRIVERS).is_empty());
    }

    #[test]
    fn every_driver_is_checked() {
        assert!(ALL_DRIVERS.contains(&Driver::MariaDb));
        assert_eq!(ALL_DRIVERS.len(), Driver::ALL.len());
    }

    /// Review: two approvals at once both stay recorded.
    #[test]
    fn concurrent_approvals_are_all_kept() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = std::sync::Arc::new(ApprovalStore::in_data_dir(dir.path()));
        let threads: Vec<_> = (0..16)
            .map(|i| {
                let store = store.clone();
                std::thread::spawn(move || {
                    for j in 0..8 {
                        let f = fingerprint(&sql("c", &format!("DELETE FROM t{i}_{j}")));
                        store.approve(&[f]).expect("approve");
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().expect("thread");
        }
        assert_eq!(store.load().expect("load").len(), 16 * 8);
    }

    #[test]
    fn review_lists_what_needs_approval_in_called_pipelines_too() {
        let mut child = Pipeline::new("child", "Child");
        child
            .activities
            .push(Activity::new("drop", sql("c1", "DROP TABLE users")));
        let mut top = Pipeline::new("top", "Top");
        top.activities
            .push(Activity::new("read", sql("c1", "SELECT 1")));
        top.activities
            .push(Activity::new("local", sql("", "SELECT 1")));
        top.activities.push(Activity::new(
            "call",
            ActivityKind::ExecutePipeline {
                pipeline_id: "child".into(),
                parameters: Default::default(),
                pinned: None,
            },
        ));
        let load = |id: &str| {
            if id == "child" {
                Ok(child.clone())
            } else {
                Err("missing".to_string())
            }
        };
        let items = review(&top, Some(Path::new("/p")), &load);
        let ids: Vec<_> = items
            .iter()
            .map(|i| (i.pipeline_id.as_str(), i.activity_id.as_str()))
            .collect();
        assert_eq!(ids, [("top", "local"), ("child", "drop")]);
        assert_eq!(items[1].needs, [Need::ChangesData(vec!["DROP".into()])]);
        assert_eq!(
            items[1].fingerprint,
            fingerprint(&sql("c1", "DROP TABLE users"))
        );
        assert_ne!(
            fingerprint(&sql("c1", "DROP TABLE users")),
            fingerprint(&sql("c2", "DROP TABLE users")),
            "the connection is part of what is approved"
        );
    }

    #[test]
    fn approvals_are_kept_and_checked() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = ApprovalStore::in_data_dir(dir.path());
        assert!(store.load().expect("empty").is_empty());
        let f = fingerprint(&sql("c1", "DELETE FROM t"));
        store.approve(std::slice::from_ref(&f)).expect("approve");
        store.approve(std::slice::from_ref(&f)).expect("again");
        let set = store.load().expect("load");
        assert_eq!(set.len(), 1);
        assert!(RunApproval::Listed(set).allows(&f));
        assert!(!RunApproval::Listed(HashSet::new()).allows(&f));
        assert!(store.approve(&["not a fingerprint".into()]).is_err());
        std::fs::write(dir.path().join("approved-pipeline-activities.json"), "{").expect("damage");
        assert!(store.load().expect_err("damaged").contains("damaged"));
    }
}
