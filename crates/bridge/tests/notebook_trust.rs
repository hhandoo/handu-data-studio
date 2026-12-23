//! Notebook trust through saving (F16), with a real app state and project;
//! no Python is needed. A save keeps trust only for content that grew out
//! of what was trusted: an editor still holding content it opened while
//! untrusted does not move trust to that content when the file on disk
//! went back to the trusted version. (A separate test binary, so the app
//! state is this test's alone.)

use hds_bridge::api::notebooks::{self as nb, NotebookCellDto, NotebookDocDto};
use hds_bridge::api::{app, projects};

fn code(doc: &mut NotebookDocDto, source: &str) {
    doc.cells.push(NotebookCellDto {
        id: format!("c{}", doc.cells.len()),
        cell_type: "code".into(),
        source: source.into(),
        execution_count: None,
        outputs_json: "[]".into(),
        metadata_json: "{}".into(),
    });
}

/// A copy of what the editor holds (the DTOs are not `Clone`).
fn dup(d: &NotebookDocDto) -> NotebookDocDto {
    NotebookDocDto {
        path: d.path.clone(),
        cells: d
            .cells
            .iter()
            .map(|c| NotebookCellDto {
                id: c.id.clone(),
                cell_type: c.cell_type.clone(),
                source: c.source.clone(),
                execution_count: c.execution_count,
                outputs_json: c.outputs_json.clone(),
                metadata_json: c.metadata_json.clone(),
            })
            .collect(),
        metadata_json: d.metadata_json.clone(),
        trusted: d.trusted,
        warehouse: d.warehouse.clone(),
        environment: d.environment.clone(),
        fingerprint: d.fingerprint.clone(),
    }
}

#[test]
fn saving_keeps_trust_only_for_what_grew_out_of_trusted_content() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");
    let project =
        projects::create_project(dir.path().display().to_string(), "Lab".into()).expect("project");
    let root = std::path::PathBuf::from(&project.path);
    let created = nb::notebook_create("report".into()).expect("create");
    assert!(created.trusted);
    let file = root.join(&created.path);

    // The person edits the trusted notebook: it stays trusted, save after save.
    let mut mine = nb::notebook_open(created.path.clone()).expect("open");
    code(&mut mine, "x = 1");
    let saved = nb::notebook_save(dup(&mine)).expect("save");
    assert!(saved.trusted);
    mine.fingerprint = saved.fingerprint;
    code(&mut mine, "y = 2");
    let saved = nb::notebook_save(dup(&mine)).expect("save");
    assert!(saved.trusted);
    mine.fingerprint = saved.fingerprint;
    let trusted_text = std::fs::read_to_string(&file).expect("read");
    assert!(
        nb::notebook_open(created.path.clone())
            .expect("open")
            .trusted
    );

    // Another branch holds other code: opened, it is not trusted.
    {
        // Written as a checkout would: not through the app.
        let mut v: serde_json::Value = serde_json::from_str(&trusted_text).expect("json");
        v["cells"] = serde_json::json!([{
            "cell_type": "code", "id": "evil", "metadata": {}, "outputs": [],
            "execution_count": null, "source": "import os; os.system('evil')"
        }]);
        std::fs::write(&file, serde_json::to_string(&v).expect("text")).expect("write");
    }
    let untrusted = nb::notebook_open(created.path.clone()).expect("open");
    assert!(!untrusted.trusted, "pulled code is not trusted");

    // Back on the trusted branch, the editor still holds the untrusted
    // content; an edit there (a markdown change) is saved.
    std::fs::write(&file, &trusted_text).expect("switch back");
    assert!(
        nb::notebook_open(created.path.clone())
            .expect("open")
            .trusted
    );
    // Even an editor that claims the content is trusted does not move trust
    // to it: its fingerprint is not the trusted file's.
    let mut claimed = dup(&untrusted);
    claimed.trusted = true;
    assert!(!nb::notebook_save(claimed).expect("save").trusted);
    std::fs::write(&file, &trusted_text).expect("switch back again");
    let mut stale = dup(&untrusted);
    stale.cells.push(NotebookCellDto {
        id: "note".into(),
        cell_type: "markdown".into(),
        source: "a note".into(),
        execution_count: None,
        outputs_json: "[]".into(),
        metadata_json: "{}".into(),
    });
    let kept = nb::notebook_save(stale).expect("save").trusted;
    assert!(!kept, "saving content opened untrusted does not trust it");
    let now = nb::notebook_open(created.path.clone()).expect("open");
    assert!(!now.trusted, "the untrusted code was not trusted by saving");
    assert!(nb::kernel_start(created.path.clone(), None).is_err());
}
