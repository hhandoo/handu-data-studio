//! Recipe files in a project: `recipes/<id>.hdr.json`, written atomically.
//!
//! Deleting a recipe moves its file to `recipes/.history/<id>/` instead of
//! removing it, so a delete can be undone by hand.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::recipe::{RECIPE_FORMAT_VERSION, Recipe};

pub const EXTENSION: &str = ".hdr.json";
/// Larger files are refused rather than parsed into memory.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const HISTORY: &str = ".history";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a valid recipe file: {0}")]
    Format(String),
    #[error(
        "this recipe was saved by a newer version of handu Data Studio (format {0}); update the app to open it"
    )]
    TooNew(u32),
    #[error("recipe file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("invalid recipe id {0:?}")]
    BadId(String),
    #[error("no recipe with id {0:?}")]
    NotFound(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    /// The input source's name.
    pub input: String,
    pub steps: usize,
    pub modified: String,
    /// Set when the file could not be read; the other fields are then partial.
    pub error: Option<String>,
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

pub fn recipe_path(dir: &Path, id: &str) -> StoreResult<PathBuf> {
    check_id(id)?;
    Ok(dir.join(format!("{id}{EXTENSION}")))
}

/// Read at most `max` bytes of a regular file (`None` when it is larger).
/// A symlink to a device or a pipe (`/dev/zero`, a FIFO) in a shared project
/// is refused instead of read without end.
fn read_regular_bounded(path: &Path, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    if !fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

pub fn load_recipe(path: &Path) -> StoreResult<Recipe> {
    Ok(load_recipe_with_digest(path)?.0)
}

/// [`load_recipe`], with the SHA-256 (hex) of the exact bytes it parsed.
pub fn load_recipe_with_digest(path: &Path) -> StoreResult<(Recipe, String)> {
    use sha2::Digest;
    let bytes = read_regular_bounded(path, MAX_FILE_BYTES)?.ok_or(StoreError::TooLarge)?;
    let digest = hex::encode(sha2::Sha256::digest(&bytes));
    let recipe: Recipe =
        serde_json::from_slice(&bytes).map_err(|e| StoreError::Format(e.to_string()))?;
    if recipe.format > RECIPE_FORMAT_VERSION {
        return Err(StoreError::TooNew(recipe.format));
    }
    check_id(&recipe.id)?;
    Ok((recipe, digest))
}

/// Write `value` via a temporary file in the same directory, so a crash
/// leaves either the old or the new file, never a partial one.
fn write_atomic(path: &Path, recipe: &Recipe) -> StoreResult<()> {
    let dir = path
        .parent()
        .ok_or_else(|| StoreError::Format("no parent directory".into()))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, recipe)
        .map_err(|e| StoreError::Format(e.to_string()))?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| StoreError::Io(e.error))?;
    Ok(())
}

pub fn save_recipe(dir: &Path, recipe: &Recipe) -> StoreResult<PathBuf> {
    let path = recipe_path(dir, &recipe.id)?;
    let mut recipe = recipe.clone();
    recipe.format = recipe.required_format();
    write_atomic(&path, &recipe)?;
    Ok(path)
}

pub fn list_recipes(dir: &Path) -> StoreResult<Vec<RecipeSummary>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Some(stem) = path
            .file_name()
            .and_then(|f| f.to_str())
            .and_then(|f| f.strip_suffix(EXTENSION))
            .map(str::to_string)
        else {
            continue;
        };
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339())
            .unwrap_or_default();
        out.push(match load_recipe(&path) {
            Ok(r) => RecipeSummary {
                id: r.id,
                name: r.name,
                path: path.display().to_string(),
                input: r.input.name,
                steps: r.steps.len(),
                modified,
                error: None,
            },
            Err(e) => RecipeSummary {
                id: stem.clone(),
                name: stem,
                path: path.display().to_string(),
                input: String::new(),
                steps: 0,
                modified,
                error: Some(e.to_string()),
            },
        });
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    Ok(out)
}

fn stamp() -> String {
    Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string()
}

/// Move recipe `id` into the history folder instead of deleting it.
pub fn delete_recipe(dir: &Path, id: &str) -> StoreResult<PathBuf> {
    let path = recipe_path(dir, id)?;
    if !path.exists() {
        return Err(StoreError::NotFound(id.into()));
    }
    let hdir = dir.join(HISTORY).join(id);
    fs::create_dir_all(&hdir)?;
    let dest = hdir.join(format!("deleted-{}{EXTENSION}", stamp()));
    fs::rename(&path, &dest)?;
    Ok(dest)
}

/// Copy a recipe file into the project. A recipe whose id is already taken
/// gets a new id (`<id>-2`, …).
pub fn import_recipe(dir: &Path, source: &Path) -> StoreResult<Recipe> {
    let mut recipe = load_recipe(source)?;
    let base = recipe.id.clone();
    let mut n = 2;
    while recipe_path(dir, &recipe.id)?.exists() {
        recipe.id = format!("{}-{n}", &base[..base.len().min(56)]);
        n += 1;
    }
    save_recipe(dir, &recipe)?;
    Ok(recipe)
}

/// Write the recipe to `dest` (an export). Refuses to overwrite.
pub fn export_recipe(recipe: &Recipe, dest: &Path) -> StoreResult<()> {
    if dest.exists() {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "the file already exists",
        )));
    }
    write_atomic(dest, recipe)
}
