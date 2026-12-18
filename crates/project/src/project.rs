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
    migrations: &[Migration {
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
    }],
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
    MissingDatasetSource { dataset: String, path: String },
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
            if !Path::new(&ds.source_path).exists() {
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
}
