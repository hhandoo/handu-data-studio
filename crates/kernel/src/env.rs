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
    normalise_requirements(text).map(|_| ())
}

/// The checked requirements of a requirements file, one per line, as the
/// file pip is given: the user's file itself never reaches pip (F17), so
/// pip can only read what was checked here.
///
/// Lines are read the way pip reads them (`pip/_internal/req/req_file.py`),
/// and wherever pip and a simpler reader could disagree the file is
/// refused instead: any line break but `\n` (pip splits with Python's
/// `str.splitlines`, which also breaks at `\r`, `\x0b`, `\x0c`, `\x1c`–`\x1e`,
/// `\x85`, U+2028 and U+2029), any other control character, non-ASCII
/// white space, and a comment that ends in a line continuation. The only
/// option kept is `--hash`; every other one, wherever it is on the line, is
/// refused.
pub fn normalise_requirements(text: &str) -> KernelResult<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let bad = |n: usize, why: &str| {
        KernelError::Invalid(format!(
            "requirements line {n}: {why}; only package names with versions can be installed offline"
        ))
    };
    let mut physical = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let refused = line
            .chars()
            .any(|c| (c.is_control() && c != '\t') || (c.is_whitespace() && !c.is_ascii()));
        if refused {
            return Err(bad(
                i + 1,
                "control characters and line breaks other than a newline are not allowed",
            ));
        }
        physical.push((i + 1, line));
    }
    // pip's join_lines: a line ending in `\` continues on the next one.
    let mut logical: Vec<(usize, String)> = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for (n, line) in physical {
        if line.ends_with('\\') {
            if comment_start(line).is_some() {
                return Err(bad(n, "a comment cannot be continued on the next line"));
            }
            let part = line.trim_matches('\\');
            open.get_or_insert_with(|| (n, String::new()))
                .1
                .push_str(part);
        } else if let Some((first, mut joined)) = open.take() {
            joined.push_str(line);
            logical.push((first, joined));
        } else {
            logical.push((n, line.to_string()));
        }
    }
    logical.extend(open);

    let mut out = String::new();
    for (n, raw) in logical {
        // pip's ignore_comments: `#` at the start or after white space.
        let line = match comment_start(&raw) {
            Some(i) => &raw[..i],
            None => raw.as_str(),
        }
        .trim();
        if line.is_empty() {
            continue;
        }
        // pip's break_args_options: options start at the first word that
        // starts with `-`. Tabs separate words here too, so this finds every
        // option pip would see, and more.
        let option_at = word_starts(line)
            .find(|&i| line[i..].starts_with('-'))
            .unwrap_or(line.len());
        let requirement = line[..option_at].trim();
        let mut hashes = Vec::new();
        let mut words = line[option_at..].split_whitespace();
        while let Some(word) = words.next() {
            let value = match word.strip_prefix("--hash") {
                Some("") => words.next(),
                Some(v) => v.strip_prefix('='),
                None => None,
            };
            let ok = value
                .and_then(|h| h.split_once(':'))
                .is_some_and(|(algo, hex)| {
                    !algo.is_empty()
                        && algo.chars().all(|c| c.is_ascii_alphanumeric())
                        && !hex.is_empty()
                        && hex.chars().all(|c| c.is_ascii_hexdigit())
                });
            match value {
                Some(h) if ok => hashes.push(h),
                _ => return Err(bad(n, "pip options are not allowed")),
            }
        }
        if requirement.is_empty() {
            return Err(bad(n, "pip options are not allowed"));
        }
        if requirement.contains("://") || requirement.contains('@') {
            return Err(bad(n, "addresses and direct references are not allowed"));
        }
        if !requirement.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            return Err(bad(n, "options and paths are not allowed"));
        }
        if !requirement
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-[],<>=!~;'\"*+()".contains(c))
        {
            return Err(bad(n, "unexpected characters"));
        }
        let lower = requirement.to_ascii_lowercase();
        if [
            ".whl", ".zip", ".tar.gz", ".tgz", ".tar.", ".tbz", ".txz", ".tlz",
        ]
        .iter()
        .any(|e| lower.contains(e))
            || names_an_archive(&lower)
        {
            return Err(bad(
                n,
                "file names are not allowed; choose wheel files instead",
            ));
        }
        out.push_str(requirement);
        for h in hashes {
            out.push_str(" --hash=");
            out.push_str(h);
        }
        out.push('\n');
    }
    Ok(out)
}

/// pip's archive suffixes (`pip._internal.utils.filetypes.ARCHIVE_EXTENSIONS`).
const ARCHIVE_SUFFIXES: [&str; 12] = [
    ".zip",
    ".whl",
    ".tar.bz2",
    ".tbz",
    ".tar.xz",
    ".txz",
    ".tlz",
    ".tar.lz",
    ".tar.lzma",
    ".tar.gz",
    ".tgz",
    ".tar",
];

/// Whether pip would read the (lower-case) requirement as a local archive
/// file: pip's `parse_req_from_line` drops the markers (from the first
/// `;`), strips white space and trailing `[extras]`, and `is_archive_file`
/// then looks at the suffix. Trailing dots and spaces are dropped too,
/// because Windows drops them from file names (`os.path.abspath`).
fn names_an_archive(requirement: &str) -> bool {
    let mut s = requirement.split(';').next().unwrap_or("");
    loop {
        s = s.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
        match (s.strip_suffix(']'), s.rfind('[')) {
            (Some(_), Some(i)) => s = &s[..i],
            _ => break,
        }
    }
    ARCHIVE_SUFFIXES.iter().any(|e| s.ends_with(e))
}

/// Where a pip comment starts: `#` at the start of the line or after
/// white space.
fn comment_start(line: &str) -> Option<usize> {
    let mut prev_space = true;
    for (i, c) in line.char_indices() {
        if c == '#' && prev_space {
            return Some(i);
        }
        prev_space = c.is_whitespace();
    }
    None
}

/// Byte offsets where the words of `line` start.
fn word_starts(line: &str) -> impl Iterator<Item = usize> + '_ {
    let mut prev_space = true;
    line.char_indices().filter_map(move |(i, c)| {
        let start = prev_space && !c.is_whitespace();
        prev_space = c.is_whitespace();
        start.then_some(i)
    })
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
        // A base too old for kernels makes no environment at all.
        python::probe(base)?;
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
        // pip reads local paths relative to its working folder, so it runs
        // in an empty private one, never in the app's own (a project folder
        // or the home folder); the paths given to it are made absolute.
        let mut builder = tempfile::Builder::new();
        builder.prefix("hds-pip-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let workdir = builder
            .tempdir()
            .map_err(|e| KernelError::io(&self.root, e))?;
        let absolute = |p: &Path| std::path::absolute(p).map_err(|e| KernelError::io(p, e));
        let mut cmd = pip(&py);
        cmd.current_dir(workdir.path());
        cmd.args(["install", "--no-index", "--only-binary", ":all:"]);
        for d in find_links {
            if !d.is_dir() {
                return Err(KernelError::Invalid(format!(
                    "{} is not a folder",
                    d.display()
                )));
            }
            cmd.arg("--find-links").arg(absolute(d)?);
        }
        let wheels = wheels
            .iter()
            .map(|w| absolute(w))
            .collect::<KernelResult<Vec<_>>>()?;
        for w in &wheels {
            if let Some(parent) = w.parent() {
                cmd.arg("--find-links").arg(parent);
            }
        }
        // Kept until pip has run, then removed.
        let mut checked_file: Option<tempfile::NamedTempFile> = None;
        if let Some(r) = requirements {
            if !fs::metadata(r).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024) {
                return Err(KernelError::Invalid(format!(
                    "{} is not a requirements file",
                    r.display()
                )));
            }
            let text = fs::read_to_string(r).map_err(|e| KernelError::io(r, e))?;
            // pip reads the checked lines, not the user's file (F17).
            let checked = normalise_requirements(&text)?;
            let file = checked_file
                .insert(tempfile::NamedTempFile::new().map_err(|e| KernelError::io(r, e))?);
            {
                use std::io::Write;
                file.write_all(checked.as_bytes())
                    .and_then(|()| file.flush())
                    .map_err(|e| KernelError::io(file.path(), e))?;
            }
            cmd.arg("-r").arg(file.path());
        }
        cmd.args(&wheels);
        let out = process::run(cmd, Duration::from_secs(600), "pip install")?;
        drop(workdir);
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

    /// Security review (F17, archive names): pip resolves local paths
    /// against its working folder, so it never runs in the app's own
    /// (a project folder, or the home folder), but in an empty private one.
    #[cfg(unix)]
    #[test]
    fn pip_runs_in_an_empty_private_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = EnvStore::new(dir.path().join("envs"));
        let bin = dir.path().join("envs").join("work").join("bin");
        fs::create_dir_all(&bin).expect("bin");
        // A stand-in interpreter that records where it was started (GNU
        // stat, or the one of macOS).
        let record = dir.path().join("record");
        let fake = bin.join("python3");
        fs::write(
            &fake,
            format!(
                "#!/bin/sh\n{{ pwd -P; ls -A; stat -c %a . 2>/dev/null || stat -f %Lp .; }} > '{}'\necho done\n",
                record.display()
            ),
        )
        .expect("fake");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
        let req = dir.path().join("requirements.txt");
        fs::write(&req, "pandas==2.2.3\n").expect("req");
        store
            .install_offline("work", &[], Some(&req), &[])
            .expect("install");
        let seen = fs::read_to_string(&record).expect("record");
        let mut lines = seen.lines();
        let cwd = PathBuf::from(lines.next().expect("pwd"));
        let app_cwd = std::env::current_dir()
            .and_then(|d| d.canonicalize())
            .expect("cwd");
        assert_ne!(cwd, app_cwd, "pip ran in the app's working folder");
        assert_eq!(
            lines.next(),
            Some("700"),
            "not an empty private folder: {seen}"
        );
        assert_eq!(lines.next(), None, "not empty: {seen}");
        assert!(!cwd.exists(), "the folder is removed after pip");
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

    /// Security scan 2026-12-22 (F17): pip splits, joins and strips lines
    /// differently from a naive reader, so options were smuggled past the
    /// check into the file pip was given.
    #[test]
    fn requirements_are_read_the_way_pip_reads_them() {
        for bad in [
            // pip does not join a comment line that ends in a backslash.
            "# deps \\\n--find-links vendor\npandas==2.2.3",
            "  # deps \\\n-r more.txt",
            // A comment continued on the next line is refused: pip and a
            // reader could disagree on where it ends.
            "pandas==2.2.3  # pinned \\\nnumpy",
            // pip splits lines with str.splitlines().
            "pandas==2.2.3  # pinned\x0c--find-links vendor",
            "pandas==2.2.3  # pinned\r--find-links vendor",
            "pandas==2.2.3  # pinned\x0b--find-links vendor",
            "pandas==2.2.3  # pinned\x1c--find-links vendor",
            "pandas==2.2.3  # pinned\x1d-r more.txt",
            "pandas==2.2.3  # pinned\x1e-e .",
            "pandas==2.2.3  # pinned\u{85}--find-links vendor",
            "pandas==2.2.3  # pinned\u{2028}--find-links vendor",
            "pandas==2.2.3  # pinned\u{2029}--find-links vendor",
            // Short options after a requirement are options to pip.
            "pandas -r more.txt",
            "pandas -c constraints.txt",
            "pandas -e .",
            "pandas\t--find-links vendor",
            "pandas==2.2 --hash=sha256:00 -r more.txt",
            // Any other option, even ones that look harmless.
            "pandas --config-settings=x=y",
            "pandas --global-option=x",
            "--pre\npandas",
            "--only-binary :all:\npandas",
            "--prefer-binary\npandas",
            "--require-hashes\npandas",
            // Environment variables are expanded by pip.
            "pandas==${VERSION}",
            "${PIP_REQ}",
            // NUL and other control characters.
            "pandas\0",
            "pandas==2.2 # x\x07",
        ] {
            assert!(check_requirements(bad).is_err(), "accepted {bad:?}");
        }
    }

    /// Security review (F17, archive names): pip reads a requirement whose
    /// name ends in any of its archive suffixes as a local file and builds
    /// it, so every one of them is refused, whatever the letter case and
    /// with extras, markers or trailing dots (Windows drops those).
    #[test]
    fn requirements_named_like_archives_are_refused() {
        for bad in [
            "evil.tar",
            "evil.tar.bz2",
            "evil.tbz",
            "evil.tar.xz",
            "evil.txz",
            "evil.tlz",
            "evil.tar.lz",
            "evil.tar.lzma",
            "evil.tar.gz",
            "evil.tgz",
            "evil.zip",
            "evil.whl",
            "EVIL.TAR.BZ2",
            "evil.Tar",
            "evil.tar[extra]",
            "evil.tar.bz2 [a,b]",
            "evil.tar ; python_version >= \"3\"",
            "evil.tar;python_version>=\"3\"",
            "evil.tar.",
            "evil.tar. .",
            "evil.tar[x].",
            "evil.tar.bz2 --hash=sha256:00",
        ] {
            assert!(check_requirements(bad).is_err(), "accepted {bad:?}");
        }
        // Real package names that only look a little like archives.
        for ok in [
            "backports.tarfile==1.2.0",
            "tarsafe",
            "tar==1.0",
            "py-tar",
            "zipp>=3.20",
            "vendor",
            "tlz",
        ] {
            check_requirements(ok).unwrap_or_else(|e| panic!("refused {ok:?}: {e}"));
        }
    }

    /// What pip is given is a fresh file of the checked requirements only:
    /// comments, continuations and spacing are gone, `--hash` is kept.
    #[test]
    fn pip_is_given_only_the_checked_requirements() {
        let text = "\u{feff}# data stack\r\n\
                    pandas==2.2.3   # pinned\n\
                    numpy \\\n  ==2.1.0 \\\n  --hash=sha256:0123abcd \\\n  --hash sha256:ef01\n\
                    \n\
                    requests[socks]~=2.32 ; python_version >= \"3.9\"\n";
        assert_eq!(
            super::normalise_requirements(text).expect("normalise"),
            "pandas==2.2.3\n\
             numpy   ==2.1.0 --hash=sha256:0123abcd --hash=sha256:ef01\n\
             requests[socks]~=2.32 ; python_version >= \"3.9\"\n"
        );
    }
}
