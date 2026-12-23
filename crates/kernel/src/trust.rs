//! Which notebooks may run (D13). A notebook is trusted when its code
//! fingerprint matches the one recorded for its path: when the app made
//! it, saved it while it was trusted, or the user trusted it after review.
//! A notebook that was imported, cloned, pulled or edited outside the app
//! has another fingerprint and must be reviewed first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{KernelError, KernelResult};
use crate::notebook::Notebook;

pub struct TrustStore {
    file: PathBuf,
}

fn key(path: &Path) -> String {
    // The same file must map to the same key however it was named.
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

impl TrustStore {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into() }
    }

    fn load(&self) -> KernelResult<BTreeMap<String, String>> {
        match fs::read_to_string(&self.file) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| {
                KernelError::Invalid(format!(
                    "{} is damaged ({e}); no notebook is trusted until it is fixed or removed",
                    self.file.display()
                ))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(KernelError::io(&self.file, e)),
        }
    }

    fn save(&self, map: &BTreeMap<String, String>) -> KernelResult<()> {
        let dir = self
            .file
            .parent()
            .ok_or_else(|| KernelError::Invalid("the trust file has no folder".into()))?;
        fs::create_dir_all(dir).map_err(|e| KernelError::io(dir, e))?;
        let text =
            serde_json::to_string_pretty(map).map_err(|e| KernelError::Invalid(e.to_string()))?;
        // Randomly named, created exclusively with owner-only permissions (HDS-087).
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| KernelError::io(dir, e))?;
        std::io::Write::write_all(&mut tmp, text.as_bytes())
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| KernelError::io(tmp.path(), e))?;
        tmp.persist(&self.file)
            .map(|_| ())
            .map_err(|e| KernelError::io(&self.file, e.error))
    }

    /// A notebook or script that is itself a symbolic link (or junction) is
    /// never trusted: trust is keyed by the file the link points to, but a
    /// kernel would start in the link's own folder, so a cloned project
    /// could run a notebook the user trusted elsewhere among its own files
    /// (F29).
    pub fn is_trusted(&self, path: &Path, nb: &Notebook) -> KernelResult<bool> {
        if is_link(path) {
            return Ok(false);
        }
        Ok(self.load()?.get(&key(path)) == Some(&nb.code_fingerprint()))
    }

    pub fn trust(&self, path: &Path, nb: &Notebook) -> KernelResult<()> {
        if is_link(path) {
            return Err(KernelError::Invalid(format!(
                "{} is a symbolic link; only a notebook or script file of the project itself \
                 can be trusted",
                path.display()
            )));
        }
        let mut map = self.load()?;
        map.insert(key(path), nb.code_fingerprint());
        self.save(&map)
    }

    pub fn forget(&self, path: &Path) -> KernelResult<()> {
        let mut map = self.load()?;
        if map.remove(&key(path)).is_some() {
            self.save(&map)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notebook::{Cell, CellType};

    /// F29: a notebook that is a symbolic link (a cloned project linking to
    /// a notebook the user trusted elsewhere) does not inherit that trust,
    /// and cannot be trusted through the link.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_trusted_notebook_is_not_trusted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = TrustStore::new(dir.path().join("trust.json"));
        let mine = dir.path().join("Sales").join("Forecast.ipynb");
        let nb = Notebook::new();
        nb.write(&mine).expect("write");
        store.trust(&mine, &nb).expect("trust");
        assert!(store.is_trusted(&mine, &nb).expect("check"));

        let clone = dir.path().join("clone");
        std::fs::create_dir_all(&clone).expect("dir");
        let link = clone.join("Forecast.ipynb");
        std::os::unix::fs::symlink(&mine, &link).expect("link");
        assert!(!store.is_trusted(&link, &nb).expect("check"));
        assert!(store.trust(&link, &nb).is_err(), "a link cannot be trusted");
        assert!(
            store.is_trusted(&mine, &nb).expect("check"),
            "the real file still is"
        );
    }

    #[test]
    fn trust_follows_the_code() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = TrustStore::new(dir.path().join("trust.json"));
        let p = dir.path().join("a.ipynb");
        let mut nb = Notebook::new();
        nb.write(&p).expect("write");
        assert!(
            !store.is_trusted(&p, &nb).expect("check"),
            "unknown files are untrusted"
        );
        store.trust(&p, &nb).expect("trust");
        assert!(store.is_trusted(&p, &nb).expect("check"));

        // Changing markdown keeps trust; changing code loses it.
        nb.cells.push(Cell::new(CellType::Markdown, "notes"));
        assert!(store.is_trusted(&p, &nb).expect("check"));
        nb.cells.push(Cell::new(CellType::Code, "import os"));
        assert!(!store.is_trusted(&p, &nb).expect("check"));

        // Another path with the same code is not trusted.
        let q = dir.path().join("b.ipynb");
        nb.write(&q).expect("write");
        store.trust(&p, &nb).expect("trust");
        assert!(!store.is_trusted(&q, &nb).expect("check"));

        store.forget(&p).expect("forget");
        assert!(!store.is_trusted(&p, &nb).expect("check"));

        // A damaged file trusts nothing and says so.
        std::fs::write(dir.path().join("trust.json"), "{").expect("damage");
        assert!(store.is_trusted(&p, &nb).is_err());
    }
}
