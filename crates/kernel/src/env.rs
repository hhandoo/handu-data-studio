//! Python environments for notebooks: virtual environments under the
//! app's data folder, created from a base interpreter with `venv` and
//! changed with `pip`, always offline. Packages are installed only from
//! wheel files or folders the user picks (`--no-index`, binary wheels
//! only), and pip's own configuration files are ignored so that no index
//! is ever contacted.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

use crate::error::{KernelError, KernelResult};
use crate::process;
use crate::python::{self, PythonInfo};

const DELETED: &str = ".deleted";

#[derive(Debug, Clone)]
pub struct EnvInfo {
    pub name: String,
    pub path: PathBuf,
    /// Set when the environment's interpreter answered.
    pub python: Option<PythonInfo>,
    /// Why it could not be used, when it could not.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// Installed in the environment itself (false: seen from the base Python).
    pub local: bool,
}

pub struct EnvStore {
    root: PathBuf,
}

/// Names become folder names.
pub fn validate_name(name: &str) -> KernelResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '_', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if ok && name != "." && name != ".." {
        Ok(())
    } else {
        Err(KernelError::Invalid(format!(
            "{name:?} is not a valid environment name: use 1–64 letters, digits, '-', '_' or '.'"
        )))
    }
}

/// pip with no index, no configuration files and no version check.
fn pip(python: &Path) -> Command {
    let mut c = Command::new(python);
    // `--isolated`: pip ignores PIP_* variables and user configuration
    // (an inherited PIP_INDEX_URL or PIP_FIND_LINKS). Any connection it
    // tries anyway goes to a proxy address where nothing listens.
    c.args(["-I", "-m", "pip", "--isolated"])
        .env("PIP_NO_INDEX", "1")
        .env("HTTP_PROXY", DEAD_PROXY)
        .env("HTTPS_PROXY", DEAD_PROXY)
        .env("ALL_PROXY", DEAD_PROXY)
        .env("http_proxy", DEAD_PROXY)
        .env("https_proxy", DEAD_PROXY)
        .env("all_proxy", DEAD_PROXY)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .env(
            "PIP_CONFIG_FILE",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .env("PIP_NO_INPUT", "1");
    c
}

/// Port 9 (discard) on loopback: nothing answers.
const DEAD_PROXY: &str = "http://127.0.0.1:9";

/// Check a requirements file for an offline install: each line is a
/// package name with optional extras, version specifiers, environment
/// markers and `--hash` options. Anything pip could fetch or build from
/// elsewhere is refused: options (`-r`, `-c`, `-e`, `--find-links`,
/// `--index-url`, `--no-binary`…), URLs, `name @ url` references and paths.
pub fn check_requirements(text: &str) -> KernelResult<()> {
    let joined = text.replace("\\\r\n", " ").replace("\\\n", " ");
    for (n, raw) in joined.lines().enumerate() {
        // A comment starts at `#` at the start or after white space.
        let line = match raw.find(" #").or_else(|| raw.starts_with('#').then_some(0)) {
            Some(i) => &raw[..i],
            None => raw,
        }
        .trim();
        if line.is_empty() {
            continue;
        }
        let bad = |why: &str| {
            Err(KernelError::Invalid(format!(
                "requirements line {}: {why}; only package names with versions can be installed offline",
                n + 1
            )))
        };
        let (requirement, options) = match line.find(" --") {
            Some(i) => (line[..i].trim(), line[i..].trim()),
            None => (line, ""),
        };
        for option in options.split_whitespace() {
            let ok = option
                .strip_prefix("--hash=")
                .and_then(|h| h.split_once(':'))
                .is_some_and(|(algo, hex)| {
                    algo.chars().all(|c| c.is_ascii_alphanumeric())
                        && !hex.is_empty()
                        && hex.chars().all(|c| c.is_ascii_hexdigit())
                });
            if !ok {
                return bad("pip options are not allowed");
            }
        }
        if requirement.contains("://") || requirement.contains('@') {
            return bad("addresses and direct references are not allowed");
        }
        if !requirement.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            return bad("options and paths are not allowed");
        }
        if !requirement
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-[],<>=!~;'\"*+()".contains(c))
        {
            return bad("unexpected characters");
        }
        let lower = requirement.to_ascii_lowercase();
        if [".whl", ".zip", ".tar.gz", ".tgz"]
            .iter()
            .any(|e| lower.contains(e))
        {
            return bad("file names are not allowed; choose wheel files instead");
        }
    }
    Ok(())
}

const LIST: &str = r#"
import json, sys, os
from importlib import metadata
out = {}
for d in metadata.distributions():
    name = d.metadata["Name"]
    if not name or name.lower() in out:
        continue
    path = str(getattr(d, "_path", ""))
    out[name.lower()] = {"name": name, "version": d.version,
                         "local": os.path.abspath(path).startswith(os.path.abspath(sys.prefix))}
print(json.dumps(sorted(out.values(), key=lambda p: p["name"].lower())))
"#;

impl EnvStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, name: &str) -> KernelResult<PathBuf> {
        validate_name(name)?;
        Ok(self.root.join(name))
    }

    pub fn interpreter(&self, name: &str) -> KernelResult<PathBuf> {
        let dir = self.path(name)?;
        if !dir.is_dir() {
            return Err(KernelError::NotFound(format!("environment {name:?}")));
        }
        Ok(python::interpreter_in(&dir))
    }

    /// Every environment, with what its interpreter reports.
    pub fn list(&self) -> KernelResult<Vec<EnvInfo>> {
        let mut out = Vec::new();
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(KernelError::io(&self.root, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| KernelError::io(&self.root, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if validate_name(&name).is_err() || !entry.path().is_dir() {
                continue;
            }
            let (python, problem) = match python::probe(&python::interpreter_in(&entry.path())) {
                Ok(p) => (Some(p), None),
                Err(e) => (None, Some(e.to_string())),
            };
            out.push(EnvInfo {
                name,
                path: entry.path(),
                python,
                problem,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// A new virtual environment from `base`. With `inherit`, packages of
    /// the base interpreter (such as ipykernel) are visible in it.
    pub fn create(&self, name: &str, base: &Path, inherit: bool) -> KernelResult<EnvInfo> {
        let dir = self.path(name)?;
        if dir.exists() {
            return Err(KernelError::Exists(format!("environment {name:?}")));
        }
        fs::create_dir_all(&self.root).map_err(|e| KernelError::io(&self.root, e))?;
        let mut cmd = Command::new(base);
        cmd.args(["-I", "-m", "venv"]);
        if inherit {
            cmd.arg("--system-site-packages");
        }
        cmd.arg(&dir);
        let out = process::run(cmd, Duration::from_secs(180), "venv")?;
        if !out.success() {
            // Leave no half-made folder behind; it was made by this call.
            let _ = fs::remove_dir_all(&dir);
            return Err(KernelError::Python(format!(
                "the environment could not be created: {}",
                out.tail()
            )));
        }
        let python = python::probe(&python::interpreter_in(&dir))?;
        Ok(EnvInfo {
            name: name.to_string(),
            path: dir,
            python: Some(python),
            problem: None,
        })
    }

    pub fn packages(&self, name: &str) -> KernelResult<Vec<Package>> {
        let py = self.interpreter(name)?;
        let mut cmd = Command::new(&py);
        cmd.args(["-I", "-c", LIST]);
        let out = process::run(cmd, Duration::from_secs(60), "the package list")?;
        if !out.success() {
            return Err(KernelError::Python(out.tail()));
        }
        serde_json::from_str(out.stdout.trim()).map_err(|e| KernelError::Python(e.to_string()))
    }

    /// Install wheel files, or the packages of a requirements file found in
    /// the given folders. Nothing is downloaded and nothing is built from
    /// source.
    pub fn install_offline(
        &self,
        name: &str,
        wheels: &[PathBuf],
        requirements: Option<&Path>,
        find_links: &[PathBuf],
    ) -> KernelResult<String> {
        if wheels.is_empty() && requirements.is_none() {
            return Err(KernelError::Invalid(
                "choose wheel files or a requirements file to install".into(),
            ));
        }
        for w in wheels {
            let is_wheel = w.extension().is_some_and(|e| e.eq_ignore_ascii_case("whl"));
            if !is_wheel || !w.is_file() {
                return Err(KernelError::Invalid(format!(
                    "{} is not a wheel file",
                    w.display()
                )));
            }
        }
        let py = self.interpreter(name)?;
        let mut cmd = pip(&py);
        cmd.args(["install", "--no-index", "--only-binary", ":all:"]);
        for d in find_links {
            if !d.is_dir() {
                return Err(KernelError::Invalid(format!(
                    "{} is not a folder",
                    d.display()
                )));
            }
            cmd.arg("--find-links").arg(d);
        }
        for w in wheels {
            if let Some(parent) = w.parent() {
                cmd.arg("--find-links").arg(parent);
            }
        }
        if let Some(r) = requirements {
            if !fs::metadata(r).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024) {
                return Err(KernelError::Invalid(format!(
                    "{} is not a requirements file",
                    r.display()
                )));
            }
            let text = fs::read_to_string(r).map_err(|e| KernelError::io(r, e))?;
            check_requirements(&text)?;
            cmd.arg("-r").arg(r);
        }
        cmd.args(wheels);
        let out = process::run(cmd, Duration::from_secs(600), "pip install")?;
        if !out.success() {
            return Err(KernelError::Python(format!(
                "pip could not install them offline: {}",
                out.tail()
            )));
        }
        Ok(out.stdout.lines().last().unwrap_or("").to_string())
    }

    pub fn uninstall(&self, name: &str, package: &str) -> KernelResult<()> {
        let ok = !package.is_empty()
            && package
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if !ok {
            return Err(KernelError::Invalid(format!(
                "{package:?} is not a package name"
            )));
        }
        let py = self.interpreter(name)?;
        let mut cmd = pip(&py);
        cmd.args(["uninstall", "-y", package]);
        let out = process::run(cmd, Duration::from_secs(120), "pip uninstall")?;
        if out.success() {
            Ok(())
        } else {
            Err(KernelError::Python(out.tail()))
        }
    }

    /// `name==version` lines for the packages installed in the environment
    /// itself (`pip list --format=freeze`, which, unlike `pip freeze`, does
    /// not write the local file paths wheels were installed from).
    pub fn export_requirements(&self, name: &str) -> KernelResult<String> {
        let py = self.interpreter(name)?;
        let mut cmd = pip(&py);
        cmd.args(["list", "--local", "--format=freeze"]);
        let out = process::run(cmd, Duration::from_secs(60), "pip list")?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(KernelError::Python(out.tail()))
        }
    }

    /// Move the environment to `.deleted/` instead of erasing it.
    pub fn retire(&self, name: &str) -> KernelResult<PathBuf> {
        let dir = self.path(name)?;
        if !dir.is_dir() {
            return Err(KernelError::NotFound(format!("environment {name:?}")));
        }
        let bin = self.root.join(DELETED);
        fs::create_dir_all(&bin).map_err(|e| KernelError::io(&bin, e))?;
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let mut dest = bin.join(format!("{name}-{stamp}"));
        let mut n = 1;
        while dest.exists() {
            n += 1;
            dest = bin.join(format!("{name}-{stamp}-{n}"));
        }
        fs::rename(&dir, &dest).map_err(|e| KernelError::io(&dir, e))?;
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_folder_names() {
        for ok in ["analysis", "py3.12", "team-env_2"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "-x",
            "a/b",
            "a\\b",
            "a b",
            &"x".repeat(65),
        ] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn listing_a_missing_root_is_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = EnvStore::new(dir.path().join("none"));
        assert!(s.list().expect("list").is_empty());
        assert!(s.interpreter("x").is_err());
        assert!(s.retire("x").is_err());
    }
}

#[cfg(test)]
mod requirement_tests {
    use super::check_requirements;

    /// Security review 2026-12-20 (HDS-072): a requirements file from a
    /// shared project must not make an "offline" install fetch or build.
    #[test]
    fn requirements_name_packages_only() {
        let ok = "# data stack\n\
                  pandas==2.2.3\n\
                  pyarrow >= 15, < 20  # columnar\n\
                  requests[socks]~=2.32 ; python_version >= \"3.9\"\n\
                  numpy==2.1.0 --hash=sha256:0123abcd\n\
                  scipy \\\n  ==1.14\n\n";
        check_requirements(ok).expect("plain requirements");
        for bad in [
            "--find-links https://example.com/wheels\npandas",
            "-r https://example.com/more.txt",
            "-e git+https://example.com/x.git#egg=x",
            "--index-url https://pypi.example/simple",
            "--extra-index-url https://pypi.example/simple",
            "--no-binary :all:\npandas",
            "pkg @ https://example.com/pkg-1.0.whl",
            "pkg@file:///tmp/pkg.whl",
            "https://example.com/pkg-1.0.tar.gz",
            "./local/pkg",
            "/abs/path/pkg-1.0-py3-none-any.whl",
            "pkg-1.0-py3-none-any.whl",
            "pandas --trusted-host example.com",
            "pandas==1.0 --hash=sha256:zz",
        ] {
            assert!(check_requirements(bad).is_err(), "accepted {bad:?}");
        }
    }
}
