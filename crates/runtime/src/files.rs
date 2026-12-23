//! Pipeline files in a project: `pipelines/<id>.hdp.json`, written
//! atomically. Deleting a pipeline moves its file to
//! `pipelines/.history/<id>/` instead of removing it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use hds_core::fs_guard;

use crate::pipeline::{PIPELINE_FORMAT_VERSION, Pipeline};

pub const EXTENSION: &str = ".hdp.json";
/// Larger files are refused rather than parsed into memory.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const HISTORY: &str = ".history";

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a valid pipeline file: {0}")]
    Format(String),
    #[error(
        "this pipeline was saved by a newer version of handuFORGE (format {0}); update the app to open it"
    )]
    TooNew(u32),
    #[error("pipeline file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("invalid pipeline id {0:?}")]
    BadId(String),
    #[error("no pipeline with id {0:?}")]
    NotFound(String),
    #[error("the file already exists")]
    Exists,
}

pub type FileResult<T> = Result<T, FileError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub activities: usize,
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

pub fn pipeline_path(dir: &Path, id: &str) -> FileResult<PathBuf> {
    if !is_safe_id(id) {
        return Err(FileError::BadId(id.into()));
    }
    Ok(dir.join(format!("{id}{EXTENSION}")))
}

/// The folder a pipelines folder is checked against: its parent, the
/// project root. `pipelines/`, `.history` and everything below must be real
/// folders, never links out of the project (F49).
fn base_of(dir: &Path) -> &Path {
    dir.parent().unwrap_or(dir)
}

pub fn load_pipeline(path: &Path) -> FileResult<Pipeline> {
    let bytes = fs_guard::read_regular_bounded(path, MAX_FILE_BYTES)?.ok_or(FileError::TooLarge)?;
    let mut p: Pipeline =
        serde_json::from_slice(&bytes).map_err(|e| FileError::Format(e.to_string()))?;
    // Only a schedule pins inputs, when it is saved; a file (from a Git
    // pull, a shared folder or an import) never brings them (F4).
    p.clear_pins();
    if p.format > PIPELINE_FORMAT_VERSION {
        return Err(FileError::TooNew(p.format));
    }
    if !is_safe_id(&p.id) {
        return Err(FileError::BadId(p.id));
    }
    Ok(p)
}

/// With a `base`, the folders from it down to `path` are created and
/// checked without following links.
fn write_atomic(base: Option<&Path>, path: &Path, p: &Pipeline) -> FileResult<()> {
    let dir = path
        .parent()
        .ok_or_else(|| FileError::Format("no parent directory".into()))?;
    match base {
        Some(base) => {
            fs_guard::create_dir_all_within(base, dir)?;
            fs_guard::check_within(base, path)?;
        }
        None => fs::create_dir_all(dir)?,
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, p).map_err(|e| FileError::Format(e.to_string()))?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| FileError::Io(e.error))?;
    Ok(())
}

pub fn save_pipeline(dir: &Path, p: &Pipeline) -> FileResult<PathBuf> {
    let path = pipeline_path(dir, &p.id)?;
    write_atomic(Some(base_of(dir)), &path, p)?;
    Ok(path)
}

pub fn list_pipelines(dir: &Path) -> FileResult<Vec<PipelineSummary>> {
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
        out.push(match load_pipeline(&path) {
            Ok(p) => PipelineSummary {
                id: p.id,
                name: p.name,
                path: path.display().to_string(),
                activities: p.activities.len(),
                modified,
                error: None,
            },
            Err(e) => PipelineSummary {
                id: stem.clone(),
                name: stem,
                path: path.display().to_string(),
                activities: 0,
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

/// Move pipeline `id` into the history folder instead of deleting it.
pub fn delete_pipeline(dir: &Path, id: &str) -> FileResult<PathBuf> {
    let path = pipeline_path(dir, id)?;
    if !path.exists() {
        return Err(FileError::NotFound(id.into()));
    }
    let hdir = dir.join(HISTORY).join(id);
    let dest = hdir.join(format!(
        "deleted-{}{EXTENSION}",
        Utc::now().format("%Y%m%dT%H%M%S%.3fZ")
    ));
    fs_guard::rename_within(base_of(dir), &path, &dest)?;
    Ok(dest)
}

/// Copy a pipeline file into the project. A pipeline whose id is already
/// taken gets a new id (`<id>-2`, …).
pub fn import_pipeline(dir: &Path, source: &Path) -> FileResult<Pipeline> {
    let mut p = load_pipeline(source)?;
    let base = p.id.clone();
    let mut n = 2;
    while pipeline_path(dir, &p.id)?.exists() {
        p.id = format!("{}-{n}", &base[..base.len().min(56)]);
        n += 1;
    }
    save_pipeline(dir, &p)?;
    Ok(p)
}

/// Write the pipeline to `dest` (an export). Refuses to overwrite.
pub fn export_pipeline(p: &Pipeline, dest: &Path) -> FileResult<()> {
    if dest.exists() {
        return Err(FileError::Exists);
    }
    // An export goes where the user chose.
    write_atomic(None, dest, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{Activity, ActivityKind};

    fn sample(id: &str, name: &str) -> Pipeline {
        let mut p = Pipeline::new(id, name);
        p.activities
            .push(Activity::new("w", ActivityKind::Wait { seconds: 1 }));
        p
    }

    /// F49: deleting or saving a pipeline never follows a symlinked
    /// `pipelines/`, `pipelines/.history` or `pipelines/.history/<id>` out
    /// of the project.
    #[cfg(unix)]
    #[test]
    fn pipeline_writes_never_follow_links_out_of_the_project() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().expect("tmp");
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).expect("mkdir");
        let empty = |what: &str| {
            assert_eq!(fs::read_dir(&outside).expect("ls").count(), 0, "{what}");
        };

        let dir = tmp.path().join("a.hdw").join("pipelines");
        let path = save_pipeline(&dir, &sample("p1", "Nightly")).expect("save");
        fs::write(&path, "attacker bytes").expect("write");
        fs::create_dir_all(dir.join(HISTORY)).expect("mkdir");
        symlink(&outside, dir.join(HISTORY).join("p1")).expect("link");
        assert!(delete_pipeline(&dir, "p1").is_err());
        empty("delete through .history/<id>");
        assert!(path.is_file(), "the pipeline stays");

        let dir = tmp.path().join("b.hdw").join("pipelines");
        save_pipeline(&dir, &sample("p1", "Nightly")).expect("save");
        symlink(&outside, dir.join(HISTORY)).expect("link");
        assert!(delete_pipeline(&dir, "p1").is_err());
        empty("delete through .history");

        let root = tmp.path().join("c.hdw");
        fs::create_dir(&root).expect("mkdir");
        symlink(&outside, root.join("pipelines")).expect("link");
        assert!(save_pipeline(&root.join("pipelines"), &sample("p1", "x")).is_err());
        empty("save through pipelines/");
    }

    #[test]
    fn files_round_trip_list_delete_import_and_export() {
        let dir = tempfile::tempdir().expect("tmp");
        let pdir = dir.path().join("pipelines");
        assert!(list_pipelines(&pdir).expect("empty").is_empty());
        save_pipeline(&pdir, &sample("p1", "Nightly")).expect("save");
        save_pipeline(&pdir, &sample("p2", "a first")).expect("save");
        std::fs::write(pdir.join("broken.hdp.json"), "{").expect("write");
        let list = list_pipelines(&pdir).expect("list");
        assert_eq!(
            list.iter()
                .map(|s| (s.name.as_str(), s.error.is_some()))
                .collect::<Vec<_>>(),
            vec![("a first", false), ("broken", true), ("Nightly", false)]
        );
        assert_eq!(
            load_pipeline(&pipeline_path(&pdir, "p1").expect("path")).expect("load"),
            sample("p1", "Nightly")
        );

        let moved = delete_pipeline(&pdir, "p1").expect("delete");
        assert!(moved.exists(), "deleted pipelines are kept in history");
        assert!(matches!(
            delete_pipeline(&pdir, "p1"),
            Err(FileError::NotFound(_))
        ));

        let out = dir.path().join("out.hdp.json");
        export_pipeline(&sample("p2", "a first"), &out).expect("export");
        assert!(matches!(
            export_pipeline(&sample("p2", "x"), &out),
            Err(FileError::Exists)
        ));
        assert_eq!(
            import_pipeline(&pdir, &out).expect("import").id,
            "p2-2",
            "a taken id gets a new one"
        );

        assert!(matches!(
            pipeline_path(&pdir, "../x"),
            Err(FileError::BadId(_))
        ));
        let newer = dir.path().join("newer.hdp.json");
        std::fs::write(
            &newer,
            r#"{"format":9,"id":"n","name":"N","activities":[]}"#,
        )
        .expect("write");
        assert!(matches!(load_pipeline(&newer), Err(FileError::TooNew(9))));
    }

    #[test]
    fn a_pipeline_file_never_brings_schedule_pins() {
        // F4: only the scheduler pins inputs, when a schedule is saved. A
        // file from a Git pull or a shared folder that carries an embedded
        // child pipeline or fingerprints loads without them.
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("nightly.hdp.json");
        std::fs::write(
            &path,
            r#"{"format":1,"id":"nightly","name":"N","source_commit":"abc",
                "activities":[
                {"id":"c","name":"c","type":"execute_pipeline","pipeline_id":"cleanup",
                 "pinned":{"format":1,"id":"cleanup","name":"cleanup","activities":[
                   {"id":"x","name":"x","type":"sql","sql":"SELECT 1"}]}},
                {"id":"r","name":"r","type":"run_recipe","recipe_id":"r1","dest":"o.csv",
                 "format":"csv","recipe_sha256":"00"},
                {"id":"n","name":"n","type":"notebook","notebook":"notebooks/a.ipynb",
                 "notebook_fingerprint":"00"}]}"#,
        )
        .expect("write");
        let p = load_pipeline(&path).expect("load");
        assert!(!p.has_pins(), "{p:?}");
        assert!(p.source_commit.is_empty());
        let text = serde_json::to_string(&p).expect("json");
        for key in [
            "pinned",
            "recipe_sha256",
            "notebook_fingerprint",
            "source_commit",
        ] {
            assert!(!text.contains(key), "{key} in {text}");
        }
    }
}
