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
//! pinned when the schedule was saved, and saving a schedule asks the same
//! questions first.
//!
//! Whatever was approved, a destination or source on a network share, a
//! device path or a URL is refused ([`check_local_path`]), and a Copy
//! activity on a connection runs only a query that reads
//! ([`check_copy_reads`]).

use std::collections::{BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};

use hds_connectors::{Driver, check_read_only};
use hds_file_engine::sql_text::{leading_keyword_in, split_statements_in, words_in};
use hds_runtime::{ActivityKind, Pipeline};
use sha2::{Digest, Sha256};

/// Which activities a host carries out without asking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RunApproval {
    /// A scheduled run of a pinned pipeline: what it does was approved when
    /// the schedule was saved.
    #[default]
    Pinned,
    /// A run from the editor: only the activities whose fingerprints are
    /// listed, of those that need approval.
    Listed(HashSet<String>),
}

impl RunApproval {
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
pub fn data_changes(sql: &str, drivers: &[Driver]) -> Vec<String> {
    let mut kinds = BTreeSet::new();
    for &d in drivers {
        for s in split_statements_in(sql, d.dialect()) {
            if check_read_only(d, &s).is_err() {
                let kw = leading_keyword_in(&s, d.dialect()).to_ascii_uppercase();
                kinds.insert(if kw.is_empty() { "SQL".into() } else { kw });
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

/// Every driver, for checking SQL whose connection is not known yet.
pub const ALL_DRIVERS: [Driver; 4] = [
    Driver::Postgres,
    Driver::MySql,
    Driver::Sqlite,
    Driver::DuckDb,
];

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

/// Whether `dest` is inside the project folder `project` (and not in its
/// `.git` folder), by its spelling: an absolute path below the project with
/// no `..` part. A relative path is not (it would be read from the
/// process's own folder).
pub fn inside_project(dest: &str, project: Option<&Path>) -> bool {
    let Some(project) = project else {
        return false;
    };
    let dest = Path::new(dest);
    if !dest.is_absolute() || dest.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let Ok(rest) = dest.strip_prefix(project) else {
        return false;
    };
    let mut parts = rest.components();
    match parts.next() {
        Some(Component::Normal(first)) => !first.to_string_lossy().eq_ignore_ascii_case(".git"),
        _ => false,
    }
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

    #[test]
    fn destinations_inside_the_project() {
        let p = Path::new("/work/proj");
        assert!(inside_project("/work/proj/out/a.csv", Some(p)));
        assert!(!inside_project("/work/proj/../secret.csv", Some(p)));
        assert!(!inside_project(
            "/work/proj/.git/hooks/post-checkout",
            Some(p)
        ));
        assert!(!inside_project("/work/proj/.GIT/config", Some(p)));
        assert!(!inside_project("/work/projx/a.csv", Some(p)));
        assert!(!inside_project("/work/proj", Some(p)));
        assert!(!inside_project("out/a.csv", Some(p)));
        assert!(!inside_project("/work/proj/a.csv", None));
        assert!(!inside_project("/home/me/.bashrc", Some(p)));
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
