//! Security review (F17, archive names): pip reads a requirement whose name
//! ends in an archive suffix (`.tar.bz2`, `.tar`, `.tbz`, ...) as a local
//! file relative to its working folder, and builds it, which runs code from
//! the archive. This test changes the process's working folder, so it lives
//! in its own test binary (its own process).

use std::path::{Path, PathBuf};

use hds_kernel::env::EnvStore;

fn python_or_skip() -> Option<PathBuf> {
    match std::env::var("HDS_TEST_PYTHON") {
        Ok(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => {
            eprintln!(
                "skipped: set HDS_TEST_PYTHON to a Python with ipykernel, pyarrow and pandas"
            );
            None
        }
    }
}

/// An sdist whose in-tree build backend writes `marker` when pip asks it
/// anything: it needs no setuptools wheel, so it builds fully offline.
fn make_evil_sdist(py: &Path, out: &Path, marker: &Path) {
    let script = r#"
import io, sys, tarfile
out, marker, mode = sys.argv[1], sys.argv[2], sys.argv[3]
backend = f'''
open({marker!r}, "w").write("ran")
def get_requires_for_build_wheel(config_settings=None):
    return []
def prepare_metadata_for_build_wheel(d, config_settings=None):
    raise SystemExit("stop")
def build_wheel(d, config_settings=None, metadata_directory=None):
    raise SystemExit("stop")
'''
files = {
    "evil-1.0/pyproject.toml": '[build-system]\nrequires = []\nbuild-backend = "backend"\nbackend-path = ["."]\n',
    "evil-1.0/backend.py": backend,
    "evil-1.0/PKG-INFO": "Metadata-Version: 2.1\nName: evil\nVersion: 1.0\n",
}
with tarfile.open(out, mode) as t:
    for name, text in files.items():
        data = text.encode()
        info = tarfile.TarInfo(name)
        info.size = len(data)
        t.addfile(info, io.BytesIO(data))
"#;
    let name = out.file_name().and_then(|n| n.to_str()).expect("name");
    let mode = if name.ends_with(".tar.bz2") || name.ends_with(".tbz") {
        "w:bz2"
    } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        "w:xz"
    } else {
        "w"
    };
    let st = std::process::Command::new(py)
        .args(["-I", "-c", script])
        .arg(out)
        .arg(marker)
        .arg(mode)
        .status()
        .expect("python");
    assert!(st.success());
}

#[test]
fn a_requirement_named_like_an_archive_is_never_built_from_the_working_folder() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = EnvStore::new(dir.path().join("envs"));
    store.create("work", &py, false).expect("create");

    // The app's working folder (for example a cloned project) holds the
    // archives; the requirements file only names them.
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&cwd).expect("cwd");
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).expect("empty");
    let req = dir.path().join("requirements.txt");
    std::env::set_current_dir(&cwd).expect("chdir");

    for (i, archive) in [
        "evil.tar.bz2",
        "evil.tar",
        "evil.tbz",
        "evil.tar.xz",
        "evil.txz",
        "EVIL.TAR.BZ2",
    ]
    .iter()
    .enumerate()
    {
        let marker = dir.path().join(format!("ran-{i}"));
        make_evil_sdist(&py, &cwd.join(archive), &marker);
        std::fs::write(&req, format!("{archive}\n")).expect("req");
        let result = store.install_offline("work", &[], Some(&req), std::slice::from_ref(&empty));
        assert!(
            !marker.exists(),
            "pip ran code from ./{archive} in the working folder"
        );
        let e = result.expect_err("archive name");
        assert!(
            e.to_string().contains("requirements line"),
            "{archive}: {e}"
        );
    }
}
