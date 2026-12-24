//! The versions of the runtimes a release bundle carries next to the app's
//! executable (ADR-0051, ADR-0053), for Settings > About > Components.
//!
//! Each version is read from the bundled files themselves: the JRE's
//! `release` file, Spark's `RELEASE` file and, for Python, a probe of the
//! bundled interpreter. Nothing is searched for on the system, and a
//! runtime this build does not carry is reported as not bundled, never
//! given a version.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::process;
use crate::python::{self, PythonInfo};

/// What was found for one bundled runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bundled<T> {
    /// The bundle does not carry it.
    NotBundled,
    /// It is there, but its version could not be read; the reason.
    Unavailable(String),
    Found(T),
}

impl<T> Bundled<T> {
    fn from_result(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => Self::Found(v),
            Err(e) => Self::Unavailable(e),
        }
    }
}

/// The JRE in `<dir>/jre`: its `IMPLEMENTOR` and runtime version from the
/// `release` file every OpenJDK image carries, for example
/// `Eclipse Adoptium` and `17.0.21.1+2`.
pub fn java(dir: &Path) -> Bundled<(String, String)> {
    let home = dir.join("jre");
    if !home.is_dir() {
        return Bundled::NotBundled;
    }
    Bundled::from_result(java_release(&home.join("release")))
}

fn java_release(file: &Path) -> Result<(String, String), String> {
    let text = read_small(file)?;
    let field = |key: &str| {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let version = field("JAVA_RUNTIME_VERSION")
        .or_else(|| field("JAVA_VERSION"))
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{} names no Java version", file.display()))?;
    Ok((field("IMPLEMENTOR").unwrap_or_default(), version))
}

/// The Spark distribution in `<dir>/spark`: its version from the first line
/// of its `RELEASE` file (`Spark 4.2.1 (git revision …) built for Hadoop …`).
pub fn spark(dir: &Path) -> Bundled<String> {
    let home = dir.join("spark");
    if !home.is_dir() {
        return Bundled::NotBundled;
    }
    Bundled::from_result(spark_release(&home.join("RELEASE")))
}

fn spark_release(file: &Path) -> Result<String, String> {
    let text = read_small(file)?;
    let first = text.lines().next().unwrap_or_default();
    let mut words = first.split_whitespace();
    match (words.next(), words.next()) {
        (Some("Spark"), Some(v)) if v.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
            Ok(v.to_string())
        }
        _ => Err(format!("{} names no Spark version", file.display())),
    }
}

/// The Python in `<dir>/python`, probed (off the caller's thread is the
/// caller's job; the probe has its own time limit): its version and the
/// versions of ipykernel, pandas and pyarrow it can import.
pub fn python(dir: &Path) -> Bundled<PythonInfo> {
    if !dir.join("python").is_dir() {
        return Bundled::NotBundled;
    }
    // `bundled_candidate` takes an executable path; any name in `dir` works.
    match python::bundled_candidate(&dir.join("app")) {
        None => Bundled::Unavailable("the python folder has no interpreter".into()),
        Some(p) => Bundled::from_result(python::probe(&p).map_err(|e| e.to_string())),
    }
}

/// The first line `program arg` prints, for `--version` style queries,
/// killed after `timeout`.
pub fn first_output_line(program: &Path, arg: &str, timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.arg(arg);
    let what = format!("{} {arg}", program.display());
    let out = process::run(cmd, timeout, &what).map_err(|e| e.to_string())?;
    if !out.success() {
        return Err(format!("{what} failed: {}", out.tail()));
    }
    let text = if out.stdout.trim().is_empty() {
        &out.stderr
    } else {
        &out.stdout
    };
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{what} printed nothing"))
}

/// Version files are a few kilobytes; anything far larger is not one.
fn read_small(file: &Path) -> Result<String, String> {
    const MAX: u64 = 256 * 1024;
    let meta =
        std::fs::metadata(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    if meta.len() > MAX {
        return Err(format!(
            "{} is too large to be a version file",
            file.display()
        ));
    }
    std::fs::read_to_string(file).map_err(|e| format!("cannot read {}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMURIN_RELEASE: &str = "IMPLEMENTOR=\"Eclipse Adoptium\"\nIMPLEMENTOR_VERSION=\"Temurin-17.0.21.1+2\"\n\
JAVA_RUNTIME_VERSION=\"17.0.21.1+2\"\nJAVA_VERSION=\"17.0.21.1\"\nIMAGE_TYPE=\"JRE\"\n";

    #[test]
    fn nothing_bundled_is_reported_as_not_bundled() {
        let dir = tempfile::tempdir().expect("tmp");
        assert_eq!(java(dir.path()), Bundled::NotBundled);
        assert_eq!(spark(dir.path()), Bundled::NotBundled);
        assert_eq!(python(dir.path()), Bundled::NotBundled);
    }

    #[test]
    fn versions_are_read_from_the_bundled_release_files() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("jre")).expect("jre");
        std::fs::create_dir_all(dir.path().join("spark")).expect("spark");
        std::fs::write(dir.path().join("jre/release"), TEMURIN_RELEASE).expect("release");
        std::fs::write(
            dir.path().join("spark/RELEASE"),
            "Spark 4.2.1 (git revision 61761839608) built for Hadoop 3.5.0\nBuild flags: -B\n",
        )
        .expect("RELEASE");
        assert_eq!(
            java(dir.path()),
            Bundled::Found(("Eclipse Adoptium".into(), "17.0.21.1+2".into()))
        );
        assert_eq!(spark(dir.path()), Bundled::Found("4.2.1".into()));
    }

    #[test]
    fn unreadable_or_odd_release_files_are_unavailable_not_guessed() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("jre")).expect("jre");
        std::fs::create_dir_all(dir.path().join("spark")).expect("spark");
        std::fs::create_dir_all(dir.path().join("python")).expect("python");
        assert!(matches!(java(dir.path()), Bundled::Unavailable(_)));
        assert!(matches!(spark(dir.path()), Bundled::Unavailable(_)));
        assert!(matches!(python(dir.path()), Bundled::Unavailable(_)));
        std::fs::write(dir.path().join("jre/release"), "IMPLEMENTOR=\"x\"\n").expect("release");
        std::fs::write(dir.path().join("spark/RELEASE"), "something else\n").expect("RELEASE");
        assert!(matches!(java(dir.path()), Bundled::Unavailable(_)));
        assert!(matches!(spark(dir.path()), Bundled::Unavailable(_)));
    }

    /// With `HDS_TEST_PYTHON`, a bundle whose `python/bin/python3` is that
    /// interpreter reports the version the interpreter itself reports.
    #[cfg(unix)]
    #[test]
    fn the_bundled_python_is_probed() {
        let Some(py) = std::env::var_os("HDS_TEST_PYTHON").filter(|p| !p.is_empty()) else {
            eprintln!("HDS_TEST_PYTHON not set; skipped");
            return;
        };
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("python/bin")).expect("bin");
        std::os::unix::fs::symlink(&py, dir.path().join("python/bin/python3")).expect("link");
        let expected = first_output_line(Path::new(&py), "--version", Duration::from_secs(30))
            .expect("version");
        match python(dir.path()) {
            Bundled::Found(info) => assert_eq!(format!("Python {}", info.version), expected),
            other => panic!("expected a version, got {other:?}"),
        }
    }

    /// `HDS_TEST_BUNDLE` names a real packaged bundle (with `jre`, `spark`
    /// and `python` from scripts/package); its versions must be found.
    #[test]
    fn a_real_bundle_reports_its_versions() {
        let Some(dir) = std::env::var_os("HDS_TEST_BUNDLE").filter(|p| !p.is_empty()) else {
            eprintln!("HDS_TEST_BUNDLE not set; skipped");
            return;
        };
        let dir = Path::new(&dir);
        assert!(matches!(java(dir), Bundled::Found(_)), "{:?}", java(dir));
        assert!(matches!(spark(dir), Bundled::Found(_)), "{:?}", spark(dir));
        match python(dir) {
            Bundled::Found(info) => {
                assert!(
                    info.ipykernel.is_some() && info.pandas.is_some() && info.pyarrow.is_some(),
                    "{info:?}"
                );
            }
            other => panic!("expected the bundled Python, got {other:?}"),
        }
    }
}
