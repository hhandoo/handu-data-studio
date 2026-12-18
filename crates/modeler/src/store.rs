//! Model files in a project: `models/<id>.hdm.json`, written atomically.
//!
//! Version history lives in `models/.history/<id>/`: an explicit "save
//! version" writes a labelled snapshot there, and deleting a model moves its
//! file there instead of removing it, so a delete can be undone by hand.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::model::{DataModel, MODEL_FORMAT_VERSION};

pub const EXTENSION: &str = ".hdm.json";
/// Larger files are refused rather than parsed into memory.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const HISTORY: &str = ".history";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a valid model file: {0}")]
    Format(String),
    #[error(
        "this model was saved by a newer version of handu Data Studio (format {0}); update the app to open it"
    )]
    TooNew(u32),
    #[error("model file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("invalid model id {0:?}")]
    BadId(String),
    #[error("no model with id {0:?}")]
    NotFound(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub entities: usize,
    pub relationships: usize,
    pub modified: String,
    /// Set when the file could not be read; the other fields are then partial.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionFile {
    pub label: String,
    pub saved_at: String,
    pub model: DataModel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionSummary {
    pub path: String,
    pub label: String,
    pub saved_at: String,
}

/// Ids become file names, so only a conservative character set is allowed.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn check_id(id: &str) -> StoreResult<()> {
    if is_safe_id(id) {
        Ok(())
    } else {
        Err(StoreError::BadId(id.into()))
    }
}

pub fn model_path(dir: &Path, id: &str) -> StoreResult<PathBuf> {
    check_id(id)?;
    Ok(dir.join(format!("{id}{EXTENSION}")))
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> StoreResult<T> {
    if fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(StoreError::TooLarge);
    }
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|e| StoreError::Format(e.to_string()))
}

fn check_version(model: &DataModel) -> StoreResult<()> {
    if model.format_version > MODEL_FORMAT_VERSION {
        Err(StoreError::TooNew(model.format_version))
    } else {
        Ok(())
    }
}

pub fn load_model(path: &Path) -> StoreResult<DataModel> {
    let model: DataModel = read_json(path)?;
    check_version(&model)?;
    check_id(&model.id)?;
    Ok(model)
}

/// Write `value` to `path` via a temporary file in the same directory, so a
/// crash leaves either the old or the new file, never a partial one.
fn write_atomic<T: Serialize>(path: &Path, value: &T) -> StoreResult<()> {
    let dir = path
        .parent()
        .ok_or_else(|| StoreError::Format("no parent directory".into()))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, value).map_err(|e| StoreError::Format(e.to_string()))?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| StoreError::Io(e.error))?;
    Ok(())
}

pub fn save_model(dir: &Path, model: &DataModel) -> StoreResult<PathBuf> {
    let path = model_path(dir, &model.id)?;
    let mut model = model.clone();
    model.format_version = MODEL_FORMAT_VERSION;
    write_atomic(&path, &model)?;
    Ok(path)
}

pub fn list_models(dir: &Path) -> StoreResult<Vec<ModelSummary>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Some(file) = path.file_name().and_then(|f| f.to_str()) else {
            continue;
        };
        let Some(stem) = file.strip_suffix(EXTENSION) else {
            continue;
        };
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339())
            .unwrap_or_default();
        let summary = match load_model(&path) {
            Ok(m) => ModelSummary {
                id: m.id,
                name: m.name,
                path: path.display().to_string(),
                entities: m.entities.len(),
                relationships: m.relationships.len(),
                modified,
                error: None,
            },
            Err(e) => ModelSummary {
                id: stem.to_string(),
                name: stem.to_string(),
                path: path.display().to_string(),
                entities: 0,
                relationships: 0,
                modified,
                error: Some(e.to_string()),
            },
        };
        out.push(summary);
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    Ok(out)
}

fn history_dir(dir: &Path, id: &str) -> StoreResult<PathBuf> {
    check_id(id)?;
    Ok(dir.join(HISTORY).join(id))
}

fn stamp() -> String {
    Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string()
}

/// Write a labelled snapshot of `model` to its history.
pub fn save_version(dir: &Path, model: &DataModel, label: &str) -> StoreResult<PathBuf> {
    let path = history_dir(dir, &model.id)?.join(format!("{}{EXTENSION}", stamp()));
    let file = VersionFile {
        label: label.trim().to_string(),
        saved_at: Utc::now().to_rfc3339(),
        model: model.clone(),
    };
    write_atomic(&path, &file)?;
    Ok(path)
}

/// Snapshots of model `id`, newest first.
pub fn list_versions(dir: &Path, id: &str) -> StoreResult<Vec<VersionSummary>> {
    let hdir = history_dir(dir, id)?;
    let mut out = Vec::new();
    let entries = match fs::read_dir(&hdir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let path = entry?.path();
        if !path.to_string_lossy().ends_with(EXTENSION) {
            continue;
        }
        if let Ok(v) = read_json::<VersionFile>(&path) {
            out.push(VersionSummary {
                path: path.display().to_string(),
                label: v.label,
                saved_at: v.saved_at,
            });
        }
    }
    out.sort_by(|a, b| b.path.cmp(&a.path));
    Ok(out)
}

/// The model stored in a history snapshot. Only paths inside `dir`'s
/// history are accepted.
pub fn load_version(dir: &Path, path: &Path) -> StoreResult<DataModel> {
    let history = dir.join(HISTORY).canonicalize()?;
    let real = path.canonicalize()?;
    if !real.starts_with(&history) {
        return Err(StoreError::Format(
            "not a version of a model in this project".into(),
        ));
    }
    let v: VersionFile = read_json(&real)?;
    check_version(&v.model)?;
    Ok(v.model)
}

/// Move model `id` into its history instead of deleting it.
pub fn delete_model(dir: &Path, id: &str) -> StoreResult<PathBuf> {
    let path = model_path(dir, id)?;
    if !path.exists() {
        return Err(StoreError::NotFound(id.into()));
    }
    let hdir = history_dir(dir, id)?;
    fs::create_dir_all(&hdir)?;
    let dest = hdir.join(format!("deleted-{}{EXTENSION}", stamp()));
    let model = load_model(&path).ok();
    match model {
        Some(m) => {
            let file = VersionFile {
                label: "Deleted".into(),
                saved_at: Utc::now().to_rfc3339(),
                model: m,
            };
            write_atomic(&dest, &file)?;
            fs::remove_file(&path)?;
        }
        // Unreadable files are moved as they are, never destroyed.
        None => fs::rename(&path, &dest)?,
    }
    Ok(dest)
}

/// Copy a model file from anywhere into the project. A model whose id is
/// already taken gets a new id (`<id>-2`, …).
pub fn import_model(dir: &Path, source: &Path) -> StoreResult<DataModel> {
    let mut model = load_model(source)?;
    let base = model.id.clone();
    let mut n = 2;
    while model_path(dir, &model.id)?.exists() {
        model.id = format!("{}-{n}", &base[..base.len().min(56)]);
        n += 1;
    }
    save_model(dir, &model)?;
    Ok(model)
}

/// Write the model to `dest` (an export). Refuses to overwrite.
pub fn export_model(model: &DataModel, dest: &Path) -> StoreResult<()> {
    if dest.exists() {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "the file already exists",
        )));
    }
    write_atomic(dest, model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_support::shop;

    #[test]
    fn save_list_load_round_trip() {
        let dir = tempfile::tempdir().expect("tmp");
        let m = shop();
        save_model(dir.path(), &m).expect("save");
        fs::write(dir.path().join("broken.hdm.json"), "{").expect("write");
        let list = list_models(dir.path()).expect("list");
        assert_eq!(list.len(), 2);
        let shop_entry = list.iter().find(|s| s.id == "m1").expect("listed");
        assert_eq!((shop_entry.entities, shop_entry.relationships), (2, 1));
        assert!(
            list.iter()
                .find(|s| s.id == "broken")
                .expect("broken")
                .error
                .is_some()
        );
        assert_eq!(
            load_model(&model_path(dir.path(), "m1").expect("path")).expect("load"),
            m
        );
    }

    #[test]
    fn newer_formats_and_unsafe_ids_are_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut m = shop();
        m.id = "../escape".into();
        assert!(matches!(
            save_model(dir.path(), &m),
            Err(StoreError::BadId(_))
        ));
        m.id = "ok".into();
        let path = save_model(dir.path(), &m).expect("save");
        let text = fs::read_to_string(&path)
            .expect("read")
            .replace("\"format_version\": 1", "\"format_version\": 99");
        fs::write(&path, text).expect("write");
        assert!(matches!(load_model(&path), Err(StoreError::TooNew(99))));
    }

    #[test]
    fn versions_and_recoverable_delete() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut m = shop();
        save_model(dir.path(), &m).expect("save");
        save_version(dir.path(), &m, "first").expect("v1");
        std::thread::sleep(std::time::Duration::from_millis(5));
        m.name = "Shop v2".into();
        save_version(dir.path(), &m, "second").expect("v2");
        let versions = list_versions(dir.path(), "m1").expect("versions");
        assert_eq!(
            versions
                .iter()
                .map(|v| v.label.as_str())
                .collect::<Vec<_>>(),
            ["second", "first"]
        );
        let old = load_version(dir.path(), Path::new(&versions[1].path)).expect("load");
        assert_eq!(old.name, "Shop");

        let outside = dir.path().join("x.hdm.json");
        fs::write(&outside, "{}").expect("write");
        assert!(
            load_version(dir.path(), &outside).is_err(),
            "only history files are loaded"
        );

        delete_model(dir.path(), "m1").expect("delete");
        assert!(
            list_models(dir.path())
                .expect("list")
                .iter()
                .all(|s| s.id != "m1")
        );
        assert!(
            list_versions(dir.path(), "m1")
                .expect("versions")
                .iter()
                .any(|v| v.label == "Deleted")
        );
    }

    #[test]
    fn import_renames_on_collision_and_export_never_overwrites() {
        let dir = tempfile::tempdir().expect("tmp");
        let m = shop();
        let external = dir.path().join("out.hdm.json");
        export_model(&m, &external).expect("export");
        assert!(export_model(&m, &external).is_err());
        let project = dir.path().join("models");
        assert_eq!(import_model(&project, &external).expect("import").id, "m1");
        assert_eq!(
            import_model(&project, &external).expect("import").id,
            "m1-2"
        );
    }
}
