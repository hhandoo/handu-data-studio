//! Finding and describing a Python interpreter. The app never searches the
//! system for Python on its own: it uses the interpreter bundled with the
//! app, or one the user chose. A probe runs the interpreter in isolated
//! mode (`-I`) and reports its version and the packages notebooks need.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

use crate::error::{KernelError, KernelResult};
use crate::process;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonInfo {
    pub executable: PathBuf,
    pub version: String,
    /// `sys.prefix` differs from `sys.base_prefix`: a virtual environment.
    pub is_venv: bool,
    pub prefix: String,
    pub ipykernel: Option<String>,
    pub pyarrow: Option<String>,
    pub pandas: Option<String>,
}

impl PythonInfo {
    /// Notebooks need `ipykernel`; the rest is optional.
    pub fn can_run_kernels(&self) -> bool {
        self.ipykernel.is_some()
    }
}

const PROBE: &str = r#"
import json, sys
from importlib import metadata
def v(name):
    try:
        return metadata.version(name)
    except Exception:
        return None
print(json.dumps({
    "version": "%d.%d.%d" % sys.version_info[:3],
    "prefix": sys.prefix,
    "base_prefix": sys.base_prefix,
    "ipykernel": v("ipykernel"),
    "pyarrow": v("pyarrow"),
    "pandas": v("pandas"),
}))
"#;

#[derive(Deserialize)]
struct Probe {
    version: String,
    prefix: String,
    base_prefix: String,
    ipykernel: Option<String>,
    pyarrow: Option<String>,
    pandas: Option<String>,
}

/// Run `executable` and describe it. Fails if it is not a working Python
/// 3.11 or newer: older ones cannot keep a notebook's folder off the import
/// path of the Pythons a kernel starts (HDS-116), and are past their end of
/// life.
pub fn probe(executable: &Path) -> KernelResult<PythonInfo> {
    if !executable.is_file() {
        return Err(KernelError::NoPython(format!(
            "{} is not a file",
            executable.display()
        )));
    }
    let mut cmd = Command::new(executable);
    cmd.args(["-I", "-c", PROBE]);
    let out = process::run(cmd, Duration::from_secs(30), "the Python probe")?;
    if !out.success() {
        return Err(KernelError::NoPython(format!(
            "{} did not run as Python: {}",
            executable.display(),
            out.tail()
        )));
    }
    let p: Probe = serde_json::from_str(out.stdout.trim()).map_err(|_| {
        KernelError::NoPython(format!(
            "{} did not answer like Python 3",
            executable.display()
        ))
    })?;
    let minor_ok = p
        .version
        .split('.')
        .take(2)
        .map(|s| s.parse::<u32>().unwrap_or(0))
        .collect::<Vec<_>>();
    if minor_ok.first() != Some(&3) || minor_ok.get(1).copied().unwrap_or(0) < 11 {
        return Err(KernelError::NoPython(format!(
            "Python {} is too old; notebooks need Python 3.11 or newer",
            p.version
        )));
    }
    Ok(PythonInfo {
        executable: executable.to_path_buf(),
        version: p.version,
        is_venv: p.prefix != p.base_prefix,
        prefix: p.prefix,
        ipykernel: p.ipykernel,
        pyarrow: p.pyarrow,
        pandas: p.pandas,
    })
}

/// The interpreter inside a Python installation or virtual environment folder.
pub fn interpreter_in(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        let scripts = dir.join("Scripts").join("python.exe");
        if scripts.is_file() {
            return scripts;
        }
        dir.join("python.exe")
    } else {
        dir.join("bin").join("python3")
    }
}

/// Where the app's own Python is: a `python` folder next to the executable.
/// Linux release packages carry one (ADR-0051, `scripts/package/bundle_python.sh`);
/// other builds have none, and the person chooses a Python.
pub fn bundled_candidate(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?.join("python");
    let p = interpreter_in(&dir);
    p.is_file().then_some(p)
}
