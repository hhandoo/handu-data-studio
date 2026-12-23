//! Notebook and script files of a shared project that are symbolic links,
//! or sit in a linked folder, are refused: nothing is written, moved or run
//! outside the project, and a link does not inherit the trust of what it
//! points to (F29, F47, C79). No Python is needed.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use hds_bridge::api::notebooks as nb;
use hds_bridge::api::{app, projects};

fn count(dir: &Path) -> usize {
    fs::read_dir(dir).expect("ls").count()
}

#[test]
fn notebook_and_script_links_are_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let status =
        app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).expect("mkdir");
    // Every part is checked, and all failures reported together.
    let mut failed: Vec<&str> = Vec::new();
    let mut check = |ok: bool, what: &'static str| {
        if !ok {
            failed.push(what);
        }
    };

    let project =
        projects::create_project(dir.path().display().to_string(), "Lab".into()).expect("project");
    let root = Path::new(&project.path).to_path_buf();
    let doc = nb::notebook_create("Forecast".into()).expect("create");
    assert!(doc.trusted);

    // F47: a linked notebooks/.history does not receive a deleted notebook.
    let notebooks = root.join("notebooks");
    fs::create_dir_all(&notebooks).expect("mkdir");
    let _ = fs::remove_dir_all(notebooks.join(".history"));
    symlink(&outside, notebooks.join(".history")).expect("link");
    check(
        nb::notebook_delete("notebooks/Forecast.ipynb".into()).is_err(),
        "F47: delete through a linked .history is refused",
    );
    check(
        count(&outside) == 0,
        "F47: nothing was moved out of the project",
    );
    for e in fs::read_dir(&outside).expect("ls").flatten() {
        fs::remove_file(e.path()).expect("clean");
    }
    fs::remove_file(notebooks.join(".history")).expect("unlink");
    if notebooks.join("Forecast.ipynb").is_file() {
        nb::notebook_delete("notebooks/Forecast.ipynb".into()).expect("delete");
    }

    // F29: a notebook that links to a trusted notebook elsewhere is not
    // trusted, opened or run through the link.
    let elsewhere = dir.path().join("Sales.hdw").join("notebooks");
    fs::create_dir_all(&elsewhere).expect("mkdir");
    let mine = elsewhere.join("Forecast.ipynb");
    let trusted = nb::notebook_create("Mine".into()).expect("create");
    fs::copy(root.join(&trusted.path), &mine).expect("copy");
    // Trusted where it is, as an app-made notebook of that project would be.
    hds_kernel::TrustStore::new(Path::new(&status.data_dir).join("trusted-notebooks.json"))
        .trust(&mine, &hds_kernel::Notebook::read(&mine).expect("read"))
        .expect("trust");
    symlink(&mine, notebooks.join("Linked.ipynb")).expect("link");
    check(
        nb::notebook_open("notebooks/Linked.ipynb".into()).is_err(),
        "F29: a linked notebook is not opened",
    );
    check(
        nb::kernel_start("notebooks/Linked.ipynb".into(), None).is_err(),
        "F29: no kernel starts for a linked notebook",
    );
    check(
        nb::notebooks_list()
            .expect("list")
            .iter()
            .all(|n| n.path != "notebooks/Linked.ipynb" || n.error.is_some()),
        "F29: a linked notebook is not listed as a notebook of the project",
    );
    fs::remove_file(notebooks.join("Linked.ipynb")).expect("unlink");

    // A linked script is not opened or trusted either.
    let scripts = root.join("scripts");
    fs::create_dir_all(&scripts).expect("mkdir");
    let real = dir.path().join("real.py");
    fs::write(&real, "print(1)\n").expect("write");
    symlink(&real, scripts.join("job.py")).expect("link");
    check(
        nb::script_open("scripts/job.py".into()).is_err(),
        "F29: a linked script is not opened",
    );
    check(
        nb::script_trust("scripts/job.py".into(), "print(1)\n".into()).is_err(),
        "F29: a linked script cannot be trusted",
    );

    // C79: a linked notebooks/ folder receives no created, imported or
    // saved notebook.
    let kept = dir.path().join("kept-notebooks");
    fs::rename(&notebooks, &kept).expect("move");
    symlink(&outside, &notebooks).expect("link");
    check(
        nb::notebook_create("Planted".into()).is_err(),
        "C79: create in a linked notebooks/ is refused",
    );
    let source = dir.path().join("shared.ipynb");
    hds_kernel::Notebook::new().write(&source).expect("write");
    check(
        nb::notebook_import(source.display().to_string()).is_err(),
        "C79: import into a linked notebooks/ is refused",
    );
    check(
        nb::notebook_save(trusted).is_err(),
        "C79: save into a linked notebooks/ is refused",
    );
    check(
        count(&outside) == 0,
        "C79: nothing was written out of the project",
    );
    assert!(failed.is_empty(), "failed: {failed:#?}");
}
