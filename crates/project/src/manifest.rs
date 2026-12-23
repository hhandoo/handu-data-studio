use crate::error::{ProjectError, ProjectResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Version of the on-disk project layout (independent of the SQLite schema version).
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectManifest {
    /// [`FORMAT_TAG`], or [`LEGACY_FORMAT_TAG`] in a project created before
    /// the rename, which keeps it so earlier versions can still open it.
    pub format: String,
    pub format_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    pub created_with: String,
    pub last_saved_with: String,
}

/// The format tag of projects created by handuFORGE (ADR-0057).
pub const FORMAT_TAG: &str = "handuforge-project";

/// The format tag of projects created before the rename. Such projects are
/// read as before and keep this tag when saved, so a project shared through
/// Git still opens in the versions released before the rename.
pub const LEGACY_FORMAT_TAG: &str = "handu-data-studio-project";

impl ProjectManifest {
    pub fn new(name: &str) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            format: FORMAT_TAG.to_string(),
            format_version: FORMAT_VERSION,
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            description: String::new(),
            created_at: now.clone(),
            updated_at: now,
            created_with: hds_core::APP_VERSION.to_string(),
            last_saved_with: hds_core::APP_VERSION.to_string(),
        }
    }

    pub fn read(path: &Path) -> ProjectResult<Self> {
        // A regular file of at most 1 MiB: a manifest that is a link to a
        // device or a pipe is refused instead of read without end.
        const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
        let bytes = hds_core::fs_guard::read_regular_bounded(path, MAX_MANIFEST_BYTES)
            .map_err(|e| ProjectError::io(path, e))?
            .ok_or_else(|| ProjectError::InvalidManifest {
                path: path.display().to_string(),
                reason: "the file is larger than 1 MiB".into(),
            })?;
        let text = String::from_utf8(bytes).map_err(|_| ProjectError::InvalidManifest {
            path: path.display().to_string(),
            reason: "the file is not UTF-8 text".into(),
        })?;
        let m: Self = serde_json::from_str(&text).map_err(|e| ProjectError::InvalidManifest {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        if m.format != FORMAT_TAG && m.format != LEGACY_FORMAT_TAG {
            return Err(ProjectError::InvalidManifest {
                path: path.display().to_string(),
                reason: format!("unexpected format tag {:?}", m.format),
            });
        }
        if m.format_version > FORMAT_VERSION {
            return Err(ProjectError::NewerFormat {
                found: m.format_version,
                supported: FORMAT_VERSION,
            });
        }
        Ok(m)
    }

    /// Atomic write: write to a temporary sibling then rename over the target,
    /// so a crash never leaves a truncated manifest.
    pub fn write(&self, path: &Path) -> ProjectResult<()> {
        // A fresh, randomly named file created exclusively: a fixed name
        // could be pre-created as a link to somewhere else (HDS-087).
        use std::io::Write as _;
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        let text = serde_json::to_string_pretty(self)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| ProjectError::io(dir, e))?;
        tmp.write_all(text.as_bytes())
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| ProjectError::io(tmp.path(), e))?;
        tmp.persist(path)
            .map_err(|e| ProjectError::io(path, e.error))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_projects_get_the_new_tag() {
        let dir = tempfile::tempdir().expect("test step");
        let path = dir.path().join("project.json");
        ProjectManifest::new("Sales")
            .write(&path)
            .expect("test step");
        let text = std::fs::read_to_string(&path).expect("test step");
        assert!(
            text.contains("\"format\": \"handuforge-project\""),
            "{text}"
        );
        assert!(!text.contains("handu-data-studio"), "{text}");
    }

    #[test]
    fn projects_from_before_the_rename_open_and_keep_their_tag() {
        let dir = tempfile::tempdir().expect("test step");
        let path = dir.path().join("project.json");
        let mut old = ProjectManifest::new("Sales");
        old.format = LEGACY_FORMAT_TAG.to_string();
        old.write(&path).expect("test step");

        let read = ProjectManifest::read(&path).expect("test step");
        assert_eq!(read.format, LEGACY_FORMAT_TAG);
        read.write(&path).expect("test step");
        assert_eq!(
            ProjectManifest::read(&path).expect("test step").format,
            LEGACY_FORMAT_TAG
        );
    }

    #[test]
    fn other_tags_are_refused() {
        let dir = tempfile::tempdir().expect("test step");
        let path = dir.path().join("project.json");
        let mut other = ProjectManifest::new("Sales");
        other.format = "something-else".to_string();
        other.write(&path).expect("test step");
        assert!(ProjectManifest::read(&path).is_err());
    }
}
