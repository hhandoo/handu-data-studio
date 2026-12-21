use crate::error::{ProjectError, ProjectResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Version of the on-disk project layout (independent of the SQLite schema version).
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectManifest {
    /// Always "handu-data-studio-project".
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

pub const FORMAT_TAG: &str = "handu-data-studio-project";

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
        let text = std::fs::read_to_string(path).map_err(|e| ProjectError::io(path, e))?;
        let m: Self = serde_json::from_str(&text).map_err(|e| ProjectError::InvalidManifest {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        if m.format != FORMAT_TAG {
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
