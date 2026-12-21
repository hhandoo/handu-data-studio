//! Folder scans for file-arrival triggers.
//!
//! A scan lists the regular files of a folder (and, when asked, of its
//! subfolders) whose name matches a pattern, with their size and
//! modification time. Nothing is opened or read: the job service decides
//! when a file has settled (see [`crate::jobs`]).
//!
//! Patterns are globs (`*`, `?`, `[abc]`, `{a,b}`, `**`), several separated
//! by `;`. A pattern without `/` matches the file name at any depth; one
//! with `/` matches the path relative to the folder, with `/` separators.
//! Matching ignores case on Windows and macOS, whose file systems usually
//! do, and respects it elsewhere.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// Most matching files one scan returns; a larger folder is reported as
/// truncated.
pub const MAX_SCAN_FILES: usize = 10_000;

/// Deepest subfolder a recursive scan enters.
pub const MAX_DEPTH: usize = 32;

/// A compiled file pattern.
#[derive(Debug, Clone)]
pub struct FilePattern {
    by_name: Option<GlobSet>,
    by_path: Option<GlobSet>,
}

impl FilePattern {
    pub fn new(pattern: &str) -> Result<Self, String> {
        let mut by_name = GlobSetBuilder::new();
        let mut by_path = GlobSetBuilder::new();
        let (mut names, mut paths) = (0, 0);
        for part in pattern.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let glob = GlobBuilder::new(part)
                .case_insensitive(cfg!(any(windows, target_os = "macos")))
                .literal_separator(true)
                .backslash_escape(!cfg!(windows))
                .build()
                .map_err(|e| format!("the pattern \"{part}\" is not valid: {}", e.kind()))?;
            if part.contains('/') {
                by_path.add(glob);
                paths += 1;
            } else {
                by_name.add(glob);
                names += 1;
            }
        }
        if names + paths == 0 {
            return Err("give a file name pattern, such as *.csv".into());
        }
        let build = |b: GlobSetBuilder, n: usize| -> Result<Option<GlobSet>, String> {
            if n == 0 {
                return Ok(None);
            }
            b.build()
                .map(Some)
                .map_err(|e| format!("the pattern is not valid: {}", e.kind()))
        };
        Ok(Self {
            by_name: build(by_name, names)?,
            by_path: build(by_path, paths)?,
        })
    }

    /// Whether a file at `rel` (relative, `/` separators) matches.
    pub fn matches(&self, rel: &str) -> bool {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        self.by_name.as_ref().is_some_and(|g| g.is_match(name))
            || self.by_path.as_ref().is_some_and(|g| g.is_match(rel))
    }
}

/// A matching file as a scan saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenFile {
    /// Path relative to the watched folder, with `/` separators.
    pub rel: String,
    pub path: PathBuf,
    pub size: u64,
    /// Modification time, milliseconds since the Unix epoch.
    pub modified_ms: i64,
}

impl SeenFile {
    /// The occurrence key of this version of the file: a file replaced with
    /// different content (size or time) is a new arrival.
    pub fn key(&self) -> String {
        format!("file:{}:{}:{}", self.rel, self.size, self.modified_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// The folder does not exist (yet).
    Missing,
    /// It exists but cannot be listed, or is not a folder.
    Unreadable(String),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Missing => f.write_str("the folder does not exist"),
            ScanError::Unreadable(why) => f.write_str(why),
        }
    }
}

/// The files of a scan, in path order, and whether there were more than
/// [`MAX_SCAN_FILES`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub files: Vec<SeenFile>,
    pub truncated: bool,
    /// Entries that could not be read (permissions, removed mid-scan).
    pub unreadable: usize,
}

/// List the files of `folder` matching `pattern`. Symbolic links are not
/// followed, and hidden entries (names starting with `.`) are left out.
pub fn scan(folder: &Path, pattern: &FilePattern, recursive: bool) -> Result<Scan, ScanError> {
    match std::fs::metadata(folder) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(ScanError::Unreadable("the path is not a folder".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ScanError::Missing),
        Err(e) => {
            return Err(ScanError::Unreadable(format!(
                "the folder cannot be read: {e}"
            )));
        }
    }
    let walker = walkdir::WalkDir::new(folder)
        .min_depth(1)
        .max_depth(if recursive { MAX_DEPTH } else { 1 })
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'));
    let mut out = Scan::default();
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) if e.depth() == 0 => {
                return Err(ScanError::Unreadable(format!(
                    "the folder cannot be read: {e}"
                )));
            }
            Err(_) => {
                out.unreadable += 1;
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(folder) else {
            continue;
        };
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if !pattern.matches(&rel) {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                out.unreadable += 1;
                continue;
            }
        };
        if out.files.len() >= MAX_SCAN_FILES {
            out.truncated = true;
            break;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        out.files.push(SeenFile {
            rel,
            path: entry.path().to_path_buf(),
            size: meta.len(),
            modified_ms,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_names_and_paths() {
        let p = FilePattern::new("*.csv; in/*.json").expect("valid");
        assert!(p.matches("a.csv"));
        assert!(p.matches("sub/deep/a.csv"));
        assert!(p.matches("in/x.json"));
        assert!(!p.matches("out/x.json"));
        assert!(!p.matches("a.csv.part"));
        let q = FilePattern::new("sales_??.{csv,txt}").expect("valid");
        assert!(q.matches("sales_01.txt"));
        assert!(!q.matches("sales_1.txt"));
        assert!(FilePattern::new(" ; ").is_err());
        assert!(FilePattern::new("[a").is_err());
    }

    #[test]
    fn scans_respect_depth_hidden_files_and_the_pattern() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("sub")).expect("mkdir");
        std::fs::create_dir_all(root.join(".hidden")).expect("mkdir");
        for f in ["a.csv", "b.txt", "sub/c.csv", ".hidden/d.csv", ".e.csv"] {
            std::fs::write(root.join(f), b"x,y\n").expect("write");
        }
        let p = FilePattern::new("*.csv").expect("valid");
        let flat = scan(root, &p, false).expect("scan");
        let names: Vec<_> = flat.files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(names, ["a.csv"]);
        assert_eq!(flat.files[0].size, 4);
        assert!(flat.files[0].key().starts_with("file:a.csv:4:"));
        let deep = scan(root, &p, true).expect("scan");
        let names: Vec<_> = deep.files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(names, ["a.csv", "sub/c.csv"]);
        assert_eq!(scan(&root.join("nope"), &p, false), Err(ScanError::Missing));
        assert!(matches!(
            scan(&root.join("a.csv"), &p, false),
            Err(ScanError::Unreadable(_))
        ));
    }
}
