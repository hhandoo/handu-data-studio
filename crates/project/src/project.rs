use crate::error::{ProjectError, ProjectResult};
use crate::manifest::ProjectManifest;
use hds_metadata::{Migration, MigrationReport, MigrationSet, open_and_migrate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PROJECT_EXTENSION: &str = "hdw";
const MANIFEST: &str = "project.json";
const METADATA: &str = "metadata.sqlite";
const SUBDIRS: [&str; 6] = [
    "models",
    "diagrams",
    "queries",
    "documentation",
    "history",
    "assets",
];

pub static PROJECT_MIGRATIONS: MigrationSet = MigrationSet {
    name: "project",
    migrations: &[
        Migration {
            version: 1,
            name: "datasets, saved queries, query history",
            sql: r#"
            CREATE TABLE datasets (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                source_path TEXT NOT NULL,
                format TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                added_at TEXT NOT NULL
            );
            CREATE UNIQUE INDEX datasets_by_path ON datasets (source_path);
            CREATE TABLE saved_queries (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                sql TEXT NOT NULL,
                target TEXT NOT NULL,           -- e.g. 'local-duckdb' or a connection id
                description TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE query_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                sql TEXT NOT NULL,
                target TEXT NOT NULL,
                started_at TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                row_count INTEGER,
                status TEXT NOT NULL CHECK (status IN ('ok', 'error', 'cancelled')),
                error TEXT
            );
            CREATE INDEX query_history_by_time ON query_history (started_at DESC);
        "#,
        },
        Migration {
            version: 2,
            name: "catalogue inventory and schema drift",
            // Owned by `hds-governance` (ADR-0029). What this computer found
            // in its warehouses, connections and project files; the
            // descriptions, tags and glossary are files under `catalog/`.
            sql: r#"
            CREATE TABLE catalog_assets (
                key TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                source TEXT NOT NULL,
                location TEXT NOT NULL DEFAULT '',
                detail TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                columns_json TEXT NOT NULL DEFAULT '[]',
                row_estimate INTEGER,
                fingerprint TEXT NOT NULL,
                first_seen TEXT NOT NULL,
                last_seen TEXT NOT NULL,
                missing_since TEXT
            );
            CREATE INDEX catalog_assets_by_source ON catalog_assets (source);
            CREATE TABLE catalog_drift (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                asset_key TEXT NOT NULL,
                detected_at TEXT NOT NULL,
                changes_json TEXT NOT NULL,
                reviewed_at TEXT
            );
            CREATE INDEX catalog_drift_by_asset ON catalog_drift (asset_key, id DESC);
            CREATE TABLE catalog_scans (
                source TEXT PRIMARY KEY,
                scanned_at TEXT NOT NULL,
                assets INTEGER NOT NULL,
                truncated INTEGER NOT NULL DEFAULT 0,
                error TEXT
            );
        "#,
        },
        Migration {
            version: 3,
            name: "lineage seen when notebooks run",
            // Owned by `hds-governance` (ADR-0030). One row per notebook,
            // direction and asset: what a notebook read or wrote through the
            // `hds` module, when first and last, and how often. No SQL text.
            sql: r#"
            CREATE TABLE lineage_observed (
                process TEXT NOT NULL,
                direction TEXT NOT NULL CHECK (direction IN ('read', 'write')),
                asset TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                first_at TEXT NOT NULL,
                last_at TEXT NOT NULL,
                times INTEGER NOT NULL DEFAULT 1,
                PRIMARY KEY (process, direction, asset)
            );
            CREATE INDEX lineage_observed_by_asset ON lineage_observed (asset);
        "#,
        },
        Migration {
            version: 4,
            name: "data quality results",
            // Owned by `hds-governance` (ADR-0031). Rules live in the
            // project's `catalog/quality.json`; this computer keeps how they
            // came out (counts and words, never sample rows or SQL text) and
            // which custom SQL it approved, as a hash.
            sql: r#"
            CREATE TABLE quality_runs (
                id INTEGER PRIMARY KEY,
                started_at TEXT NOT NULL,
                finished_at TEXT NOT NULL,
                started_by TEXT NOT NULL DEFAULT '',
                rules INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE quality_results (
                run_id INTEGER NOT NULL,
                rule_id TEXT NOT NULL,
                asset TEXT NOT NULL,
                kind TEXT NOT NULL,
                severity TEXT NOT NULL,
                status TEXT NOT NULL CHECK (status IN ('passed', 'warning', 'failed', 'error', 'skipped')),
                checked INTEGER,
                failed INTEGER,
                observed TEXT NOT NULL DEFAULT '',
                message TEXT NOT NULL DEFAULT '',
                at TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                rule_fingerprint TEXT NOT NULL DEFAULT '',
                PRIMARY KEY (run_id, rule_id)
            );
            CREATE INDEX quality_results_by_rule ON quality_results (rule_id, run_id);
            CREATE INDEX quality_results_by_asset ON quality_results (asset, run_id);
            CREATE TABLE quality_approvals (
                rule_id TEXT PRIMARY KEY,
                sql_sha256 TEXT NOT NULL,
                approved_at TEXT NOT NULL
            );
        "#,
        },
        Migration {
            version: 5,
            name: "quality runs marked by this computer",
            // Owned by `hds-governance` (F64): an HMAC, under this computer's
            // approval key, of each quality run recorded here. Data-quality
            // triggers act only on runs whose mark matches, never on rows a
            // `metadata.sqlite` brought from elsewhere. Runs recorded before
            // keep an empty mark: they stay in the history and scorecards,
            // but start no trigger.
            sql: r#"
            ALTER TABLE quality_runs ADD COLUMN mark TEXT NOT NULL DEFAULT '';
        "#,
        },
    ],
};

/// An open project. All edits are written to `metadata.sqlite` immediately
/// (WAL mode), which provides autosave and crash safety without a separate
/// "dirty" in-memory copy.
pub struct Project {
    root: PathBuf,
    manifest: ProjectManifest,
    pub(crate) conn: Connection,
    migration: MigrationReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegrityIssue {
    MissingDirectory(String),
    DatabaseCorrupt(String),
    MissingDatasetSource {
        dataset: String,
        path: String,
    },
    /// The dataset's path names a network share, a device or a URL. It is
    /// reported without being looked up: on Windows a lookup of
    /// `\\host\share` signs in to `host` and sends the user's hash
    /// (HDS-088), and the path may come from someone else's project.
    NonLocalDatasetSource {
        dataset: String,
        path: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub issues: Vec<IntegrityIssue>,
}

impl IntegrityReport {
    pub fn is_ok(&self) -> bool {
        self.issues.is_empty()
    }
}

fn backups_dir(root: &Path) -> PathBuf {
    root.join("history").join("backups")
}

/// The project database and its migration backups must be the project's
/// own: a shared project whose `metadata.sqlite`, `history` or
/// `history/backups` is a symbolic link would have the app migrate another
/// database, or write the backup copy outside the project (F46).
fn check_own_files(root: &Path) -> ProjectResult<()> {
    for p in [root.join(METADATA), backups_dir(root)] {
        hds_core::fs_guard::check_within(root, &p).map_err(|e| ProjectError::io(&p, e))?;
    }
    Ok(())
}

impl Project {
    /// Create a new project folder. Appends `.hdw` if the path lacks it.
    /// Refuses to overwrite anything that already exists.
    pub fn create(path: &Path, name: &str) -> ProjectResult<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ProjectError::EmptyName);
        }
        let root = if path.extension().and_then(|e| e.to_str()) == Some(PROJECT_EXTENSION) {
            path.to_path_buf()
        } else {
            path.with_extension(PROJECT_EXTENSION)
        };
        if root.exists() {
            return Err(ProjectError::AlreadyExists {
                path: root.display().to_string(),
            });
        }
        std::fs::create_dir_all(&root).map_err(|e| ProjectError::io(&root, e))?;
        for d in SUBDIRS {
            let p = root.join(d);
            std::fs::create_dir_all(&p).map_err(|e| ProjectError::io(&p, e))?;
        }
        let manifest = ProjectManifest::new(name);
        manifest.write(&root.join(MANIFEST))?;
        let (conn, migration) = open_and_migrate(
            &root.join(METADATA),
            &PROJECT_MIGRATIONS,
            &backups_dir(&root),
        )?;
        tracing::info!(path = %root.display(), "created project");
        Ok(Self {
            root,
            manifest,
            conn,
            migration,
        })
    }

    /// Open an existing project, migrating its metadata if required (with a
    /// backup in `history/backups/`). Missing standard folders are recreated.
    pub fn open(path: &Path) -> ProjectResult<Self> {
        let manifest_path = path.join(MANIFEST);
        if !manifest_path.is_file() {
            return Err(ProjectError::NotAProject {
                path: path.display().to_string(),
            });
        }
        let manifest = ProjectManifest::read(&manifest_path)?;
        check_own_files(path)?;
        for d in SUBDIRS {
            let p = path.join(d);
            if !p.exists() {
                std::fs::create_dir_all(&p).map_err(|e| ProjectError::io(&p, e))?;
            }
        }
        let (conn, migration) = open_and_migrate(
            &path.join(METADATA),
            &PROJECT_MIGRATIONS,
            &backups_dir(path),
        )?;
        Ok(Self {
            root: path.to_path_buf(),
            manifest,
            conn,
            migration,
        })
    }

    /// The metadata database of the project at `path` alone, for a second
    /// writer next to the app (pipeline runs in the background runtime).
    /// It is never created or migrated here: a project whose metadata is
    /// not at this build's schema version is refused, unchanged.
    pub fn database_at(path: &Path) -> ProjectResult<Connection> {
        if !path.join(MANIFEST).is_file() {
            return Err(ProjectError::NotAProject {
                path: path.display().to_string(),
            });
        }
        check_own_files(path)?;
        Ok(hds_metadata::open_current(
            &path.join(METADATA),
            &PROJECT_MIGRATIONS,
        )?)
    }

    /// The project database, for crates that own tables in it (the
    /// catalogue in `hds-governance`). Its schema is migrated here.
    pub fn database(&self) -> &Connection {
        &self.conn
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &ProjectManifest {
        &self.manifest
    }

    pub fn migration_report(&self) -> &MigrationReport {
        &self.migration
    }

    pub fn rename(&mut self, name: &str) -> ProjectResult<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ProjectError::EmptyName);
        }
        self.manifest.name = name.to_string();
        self.save_manifest()
    }

    fn save_manifest(&mut self) -> ProjectResult<()> {
        self.manifest.updated_at = chrono::Utc::now().to_rfc3339();
        self.manifest.last_saved_with = hds_core::APP_VERSION.to_string();
        self.manifest.write(&self.root.join(MANIFEST))
    }

    /// Verify structure, database integrity and dataset source availability.
    pub fn check_integrity(&self) -> ProjectResult<IntegrityReport> {
        let mut report = IntegrityReport::default();
        for d in SUBDIRS {
            if !self.root.join(d).is_dir() {
                report
                    .issues
                    .push(IntegrityIssue::MissingDirectory(d.to_string()));
            }
        }
        if let Err(e) = hds_metadata::migrate::validate(&self.conn, METADATA) {
            report
                .issues
                .push(IntegrityIssue::DatabaseCorrupt(e.to_string()));
        }
        for ds in self.datasets()? {
            // The path comes from metadata.sqlite, which a shared project
            // carries: check it before any filesystem call.
            if hds_core::local_path::check_str(&ds.source_path).is_err() {
                report.issues.push(IntegrityIssue::NonLocalDatasetSource {
                    dataset: ds.name,
                    path: ds.source_path,
                });
            } else if !Path::new(&ds.source_path).exists() {
                report.issues.push(IntegrityIssue::MissingDatasetSource {
                    dataset: ds.name,
                    path: ds.source_path,
                });
            }
        }
        Ok(report)
    }

    /// Copy the project (consistent database snapshot + files) to `dest`.
    /// Used for "Save As" and for manual backups. `dest` must not exist.
    pub fn copy_to(&self, dest: &Path) -> ProjectResult<PathBuf> {
        if dest.exists() {
            return Err(ProjectError::AlreadyExists {
                path: dest.display().to_string(),
            });
        }
        // copy_tree creates `dest` before walking the source, so a destination
        // inside the project would be copied into itself without end.
        if resolve_new_path(dest)?.starts_with(canonical(&self.root)?) {
            return Err(ProjectError::DestinationInsideProject {
                path: dest.display().to_string(),
            });
        }
        copy_tree(
            &self.root,
            dest,
            &[METADATA, "metadata.sqlite-wal", "metadata.sqlite-shm"],
        )?;
        hds_metadata::migrate::backup_to(&self.conn, &dest.join(METADATA))?;
        Ok(dest.to_path_buf())
    }

    /// Create a timestamped backup inside `backup_root`.
    pub fn backup(&self, backup_root: &Path) -> ProjectResult<PathBuf> {
        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
        let stem = self
            .root
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project");
        self.copy_to(&backup_root.join(format!("{stem}-{stamp}.{PROJECT_EXTENSION}")))
    }
}

/// Canonical form of a path that may not exist yet: the deepest existing
/// ancestor is canonicalized and the remaining components are appended.
fn resolve_new_path(path: &Path) -> ProjectResult<PathBuf> {
    let absolute = std::path::absolute(path).map_err(|e| ProjectError::io(path, e))?;
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => break,
        }
    }
    let mut resolved = canonical(existing)?;
    resolved.extend(rest.iter().rev());
    Ok(resolved)
}

fn canonical(path: &Path) -> ProjectResult<PathBuf> {
    std::fs::canonicalize(path).map_err(|e| ProjectError::io(path, e))
}

fn copy_tree(src: &Path, dst: &Path, skip_root_files: &[&str]) -> ProjectResult<()> {
    std::fs::create_dir_all(dst).map_err(|e| ProjectError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| ProjectError::io(src, e))? {
        let entry = entry.map_err(|e| ProjectError::io(src, e))?;
        let name = entry.file_name();
        if skip_root_files.iter().any(|s| name == *s) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ft = entry.file_type().map_err(|e| ProjectError::io(&from, e))?;
        if ft.is_dir() {
            copy_tree(&from, &to, &[])?;
        } else if ft.is_file() {
            std::fs::copy(&from, &to).map_err(|e| ProjectError::io(&from, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_open_and_integrity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = Project::create(&dir.path().join("sales"), "Sales").expect("create");
        assert!(p.root().ends_with("sales.hdw"));
        let root = p.root().to_path_buf();
        drop(p);

        let mut p = Project::open(&root).expect("open");
        assert_eq!(p.manifest().name, "Sales");
        assert!(p.check_integrity().expect("check").is_ok());
        p.rename("Sales Platform").expect("rename");
        drop(p);
        assert_eq!(
            Project::open(&root).expect("reopen").manifest().name,
            "Sales Platform"
        );
    }

    #[test]
    fn create_refuses_to_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        Project::create(&dir.path().join("a.hdw"), "A").expect("create");
        assert!(matches!(
            Project::create(&dir.path().join("a.hdw"), "A"),
            Err(ProjectError::AlreadyExists { .. })
        ));
    }

    #[test]
    fn open_rejects_non_project_and_newer_format() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            Project::open(dir.path()),
            Err(ProjectError::NotAProject { .. })
        ));
        let p = Project::create(&dir.path().join("n"), "N").expect("create");
        let mut m = p.manifest().clone();
        m.format_version = 999;
        m.write(&p.root().join(MANIFEST)).expect("write");
        let root = p.root().to_path_buf();
        drop(p);
        assert!(matches!(
            Project::open(&root),
            Err(ProjectError::NewerFormat { found: 999, .. })
        ));
    }

    #[test]
    fn backup_is_an_openable_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = Project::create(&dir.path().join("b"), "B").expect("create");
        p.save_query("q", "SELECT 1", "local-duckdb").expect("save");
        let backup = p.backup(&dir.path().join("backups")).expect("backup");
        let copy = Project::open(&backup).expect("open backup");
        assert_eq!(copy.saved_queries().expect("list").len(), 1);
        assert_eq!(copy.manifest().id, p.manifest().id);
    }

    /// Migration 2 (catalogue tables) on a project the previous release
    /// wrote: a backup is taken, and datasets, saved queries and history
    /// are kept.
    #[test]
    fn a_project_from_before_the_catalogue_keeps_its_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("old.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        ProjectManifest::new("Old")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        let v1 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..1],
        };
        let (conn, _) =
            open_and_migrate(&root.join(METADATA), &v1, &backups_dir(&root)).expect("version 1");
        conn.execute_batch(
            "INSERT INTO datasets VALUES ('d1', 'orders', '/data/orders.csv', 'csv', 'all orders', '2026-12-01T00:00:00Z');
             INSERT INTO saved_queries VALUES ('q1', 'Top', 'SELECT 1', 'local-duckdb', '', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
             INSERT INTO query_history (sql, target, started_at, duration_ms, row_count, status)
               VALUES ('SELECT 1', 'local-duckdb', '2026-12-01T00:00:00Z', 3, 1, 'ok');",
        )
        .expect("data");
        drop(conn);

        let p = Project::open(&root).expect("open and migrate");
        assert_eq!(
            p.migration_report().to_version,
            PROJECT_MIGRATIONS.migrations.len() as u32
        );
        let backup = p
            .migration_report()
            .backup_path
            .clone()
            .expect("a backup was taken first");
        assert!(backup.is_file());
        let ds = p.datasets().expect("datasets");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].description, "all orders");
        assert_eq!(p.saved_queries().expect("queries")[0].name, "Top");
        assert_eq!(p.history(10).expect("history").len(), 1);
        let n: i64 = p
            .database()
            .query_row("SELECT count(*) FROM catalog_assets", [], |r| r.get(0))
            .expect("catalogue table");
        assert_eq!(n, 0);
    }

    /// F46: a shared project whose `history` or `history/backups` folder is
    /// a symbolic link does not get its migration backup written through
    /// it, outside the project; a linked `metadata.sqlite` is not migrated.
    #[cfg(unix)]
    #[test]
    fn migration_backups_never_follow_links_out_of_the_project() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).expect("dir");
        let v1 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..1],
        };
        let old_project = |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(&root).expect("dir");
            ProjectManifest::new("Old")
                .write(&root.join(MANIFEST))
                .expect("manifest");
            let elsewhere = dir.path().join(format!("{name}-unused-backups"));
            drop(open_and_migrate(&root.join(METADATA), &v1, &elsewhere).expect("v1"));
            root
        };

        let root = old_project("a.hdw");
        symlink(&outside, root.join("history")).expect("link");
        assert!(Project::open(&root).is_err());
        assert_eq!(std::fs::read_dir(&outside).expect("ls").count(), 0);

        let root = old_project("b.hdw");
        std::fs::create_dir_all(root.join("history")).expect("dir");
        symlink(&outside, backups_dir(&root)).expect("link");
        assert!(Project::open(&root).is_err());
        assert_eq!(std::fs::read_dir(&outside).expect("ls").count(), 0);

        // metadata.sqlite itself a link to another project's database.
        let other = old_project("other.hdw");
        let root = dir.path().join("c.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        ProjectManifest::new("C")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        symlink(other.join(METADATA), root.join(METADATA)).expect("link");
        assert!(Project::open(&root).is_err());
        let version: u32 = Connection::open(other.join(METADATA))
            .expect("db")
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(version, 1, "the other project's database was not migrated");

        // The same old project without links opens and is backed up inside.
        let root = old_project("d.hdw");
        let p = Project::open(&root).expect("open");
        assert!(p.migration_report().backup_path.is_some());
    }

    /// The database alone opens only at this build's schema; an older
    /// project is left as it is, with no backup or migration.
    #[test]
    fn the_database_alone_is_never_migrated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("old.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        let not_yet = Project::database_at(&root).expect_err("no manifest");
        assert!(matches!(not_yet, ProjectError::NotAProject { .. }));
        ProjectManifest::new("Old")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        let v1 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..1],
        };
        drop(open_and_migrate(&root.join(METADATA), &v1, &backups_dir(&root)).expect("v1"));
        let older = Project::database_at(&root).expect_err("older");
        assert!(older.to_string().contains("open it in the application"));
        assert!(
            !backups_dir(&root).exists()
                || std::fs::read_dir(backups_dir(&root))
                    .expect("dir")
                    .next()
                    .is_none()
        );
        drop(Project::open(&root).expect("the app migrates"));
        let db = Project::database_at(&root).expect("current");
        let n: i64 = db
            .query_row("SELECT count(*) FROM datasets", [], |r| r.get(0))
            .expect("read");
        assert_eq!(n, 0);
    }

    /// Migration 3 (lineage seen when notebooks run) on a project with a
    /// catalogue: a backup is taken and the catalogue is kept.
    #[test]
    fn a_project_with_a_catalogue_keeps_it_when_lineage_is_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("cat.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        ProjectManifest::new("Cat")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        let v2 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..2],
        };
        let (conn, _) =
            open_and_migrate(&root.join(METADATA), &v2, &backups_dir(&root)).expect("version 2");
        conn.execute_batch(
            "INSERT INTO catalog_assets (key, kind, name, source, fingerprint, first_seen, last_seen)
               VALUES ('pipeline:p1', 'pipeline', 'Nightly', 'project', 'f', '2026-12-01T00:00:00Z', '2026-12-02T00:00:00Z');
             INSERT INTO catalog_drift (asset_key, detected_at, changes_json)
               VALUES ('pipeline:p1', '2026-12-02T00:00:00Z', '[]');
             INSERT INTO catalog_scans VALUES ('project', '2026-12-02T00:00:00Z', 1, 0, NULL);",
        )
        .expect("data");
        drop(conn);

        let p = Project::open(&root).expect("open and migrate");
        let report = p.migration_report();
        assert_eq!(report.from_version, 2);
        assert_eq!(
            report.to_version,
            PROJECT_MIGRATIONS.migrations.len() as u32
        );
        assert!(report.backup_path.as_ref().expect("a backup").is_file());
        let count = |table: &str| -> i64 {
            p.database()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .expect(table)
        };
        assert_eq!(count("catalog_assets"), 1);
        assert_eq!(count("catalog_drift"), 1);
        assert_eq!(count("catalog_scans"), 1);
        assert_eq!(count("lineage_observed"), 0);
    }

    /// Migration 4 (data quality results) on a project with lineage
    /// observations: a backup is taken and they are kept.
    #[test]
    fn a_project_with_lineage_keeps_it_when_quality_results_are_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("q.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        ProjectManifest::new("Q")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        let v3 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..3],
        };
        let (conn, _) =
            open_and_migrate(&root.join(METADATA), &v3, &backups_dir(&root)).expect("version 3");
        conn.execute_batch(
            "INSERT INTO lineage_observed (process, direction, asset, detail, first_at, last_at, times)
               VALUES ('notebook:a.ipynb', 'read', 'warehouse:w/main/t', 'hds.table', '2026-12-01T00:00:00Z', '2026-12-02T00:00:00Z', 2);
             INSERT INTO catalog_scans VALUES ('project', '2026-12-02T00:00:00Z', 1, 0, NULL);",
        )
        .expect("data");
        drop(conn);

        let p = Project::open(&root).expect("open and migrate");
        let report = p.migration_report();
        assert_eq!(report.from_version, 3);
        assert_eq!(
            report.to_version,
            PROJECT_MIGRATIONS.migrations.len() as u32
        );
        assert!(report.backup_path.as_ref().expect("a backup").is_file());
        let count = |table: &str| -> i64 {
            p.database()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .expect(table)
        };
        assert_eq!(count("lineage_observed"), 1);
        assert_eq!(count("catalog_scans"), 1);
        assert_eq!(count("quality_runs"), 0);
        assert_eq!(count("quality_results"), 0);
        assert_eq!(count("quality_approvals"), 0);
    }

    /// Migration 5 (F64) on a project with quality runs: a backup is taken,
    /// the runs and results are kept, and they carry no mark, so they start
    /// no data-quality trigger.
    #[test]
    fn quality_runs_are_kept_unmarked_when_marks_are_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("q.hdw");
        std::fs::create_dir_all(&root).expect("dir");
        ProjectManifest::new("Q")
            .write(&root.join(MANIFEST))
            .expect("manifest");
        let v4 = MigrationSet {
            name: PROJECT_MIGRATIONS.name,
            migrations: &PROJECT_MIGRATIONS.migrations[..4],
        };
        let (conn, _) =
            open_and_migrate(&root.join(METADATA), &v4, &backups_dir(&root)).expect("version 4");
        conn.execute_batch(
            "INSERT INTO quality_runs (id, started_at, finished_at, started_by, rules)
               VALUES (7, '2026-12-01T00:00:00Z', '2026-12-01T00:00:01Z', 'app', 1);
             INSERT INTO quality_results (run_id, rule_id, asset, kind, severity, status, at)
               VALUES (7, 'r', 'warehouse:w/main/t', 'unique', 'failure', 'failed', '2026-12-01T00:00:01Z');
             INSERT INTO quality_approvals VALUES ('r', 'v2:00', '2026-12-01T00:00:00Z');",
        )
        .expect("data");
        drop(conn);

        let p = Project::open(&root).expect("open and migrate");
        let report = p.migration_report();
        assert_eq!(report.from_version, 4);
        assert_eq!(report.to_version, 5);
        assert!(report.backup_path.as_ref().expect("a backup").is_file());
        let one = |sql: &str| -> String {
            p.database()
                .query_row(sql, [], |r| r.get::<_, String>(0))
                .expect(sql)
        };
        assert_eq!(
            one("SELECT started_by || ':' || mark FROM quality_runs WHERE id = 7"),
            "app:"
        );
        assert_eq!(
            one("SELECT status FROM quality_results WHERE run_id = 7"),
            "failed"
        );
        assert_eq!(
            one("SELECT sql_sha256 FROM quality_approvals WHERE rule_id = 'r'"),
            "v2:00"
        );
    }

    #[test]
    fn copy_into_own_folder_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = Project::create(&dir.path().join("c"), "C").expect("create");
        for dest in [
            p.root().join("copy.hdw"),
            p.root().join("nested").join("deeper").join("copy.hdw"),
        ] {
            assert!(matches!(
                p.copy_to(&dest),
                Err(ProjectError::DestinationInsideProject { .. })
            ));
            assert!(!dest.exists());
        }
        let sibling = dir.path().join("c-copy.hdw");
        p.copy_to(&sibling).expect("copy next to the project");
        Project::open(&sibling).expect("open copy");
    }

    /// F5: a dataset path from a shared project's metadata.sqlite that names
    /// a network share is reported without being looked up. `//tmp` exists
    /// on Linux (it is `/tmp`), so a lookup would find it and report
    /// nothing: on Windows the same lookup of `//host/share` is an SMB
    /// sign-in to `host`.
    #[test]
    fn integrity_check_never_probes_network_dataset_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = Project::create(&dir.path().join("shared"), "Shared").expect("create");
        let local = dir.path().join("orders.csv");
        std::fs::write(&local, "a\n1\n").expect("write");
        p.add_dataset("local", &local.display().to_string(), "csv")
            .expect("add");
        for bad in [
            "//tmp",
            r"\\attacker.example\s\orders.csv",
            r"\??\UNC\attacker.example\s\orders.csv",
        ] {
            p.add_dataset(bad, bad, "csv").expect("add");
        }
        let report = p.check_integrity().expect("check");
        let shown = format!("{:?}", report.issues);
        assert_eq!(report.issues.len(), 3, "{shown}");
        for issue in &report.issues {
            let text = format!("{issue:?}");
            assert!(text.contains("NonLocalDatasetSource"), "{text}");
        }
    }
}
