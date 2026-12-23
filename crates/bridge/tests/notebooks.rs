//! Notebooks through the bridge with a real app state, project, warehouse
//! and Python kernel: trust, SDK reads and writes, input, SQL cells and
//! environments. Runs when `HDS_TEST_PYTHON` names a Python with ipykernel,
//! pyarrow and pandas (see crates/kernel/tests/kernel.rs); skipped otherwise.

use hds_bridge::api::notebooks::{self as nb, CellEventDto};
use hds_bridge::api::{app, projects, warehouse as wh};
use serde_json::Value;

fn run(id: i64, code: &str, warehouse: Option<&str>, reply: Option<&str>) -> Vec<CellEventDto> {
    let mut events = Vec::new();
    nb::kernel_execute_with(
        id,
        code.into(),
        warehouse.map(str::to_string),
        r#"{"limit": 2}"#.into(),
        &mut |ev| {
            if ev.kind == "input" {
                nb::kernel_input_reply(id, reply.unwrap_or("").into()).expect("reply");
            }
            events.push(ev);
        },
    )
    .expect("execute");
    events
}

fn done(events: &[CellEventDto]) -> &CellEventDto {
    let d = events.last().expect("events");
    assert_eq!(d.kind, "done");
    d
}

fn text(ev: &CellEventDto) -> String {
    let outs: Value =
        serde_json::from_str(ev.outputs_json.as_deref().expect("outputs")).expect("json");
    outs.as_array()
        .expect("array")
        .iter()
        .map(|o| {
            o.get("text")
                .or_else(|| o.pointer("/data/text~1plain"))
                .or_else(|| o.get("evalue"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

#[test]
fn notebooks_run_with_trust_the_sdk_and_sql_cells() {
    let Some(py) = std::env::var("HDS_TEST_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        eprintln!("skipped: set HDS_TEST_PYTHON to a Python with ipykernel, pyarrow and pandas");
        return;
    };
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");

    // No Python is assumed: it is chosen, and checked when chosen.
    assert!(
        nb::python_set_interpreter(Some(dir.path().join("nope").display().to_string())).is_err()
    );
    let status = nb::python_set_interpreter(Some(py.clone())).expect("python");
    assert_eq!(status.source, "configured");
    assert!(status.ipykernel.is_some() && status.problem.is_none());

    // Notebooks live in the project.
    assert!(nb::notebook_create("x".into()).is_err(), "no project yet");
    let project =
        projects::create_project(dir.path().display().to_string(), "Lab".into()).expect("project");
    let doc = nb::notebook_create("Clean orders".into()).expect("create");
    assert!(doc.trusted, "the app made it");
    assert_eq!(doc.path, "notebooks/Clean orders.ipynb");
    assert!(
        nb::notebook_create("Clean orders".into()).is_err(),
        "no duplicate"
    );
    assert!(nb::notebook_create("../x".into()).is_err());
    for bad in [
        "../x.ipynb",
        "notebooks/../../x.ipynb",
        "models/x.ipynb",
        "notebooks/.history/x.ipynb",
    ] {
        assert!(nb::notebook_open(bad.into()).is_err(), "{bad}");
    }
    assert_eq!(nb::notebooks_list().expect("list").len(), 1);

    // A warehouse to read and write.
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "orders".into(),
        "SELECT * FROM (VALUES (1, 5.0), (2, 20.0), (3, 30.0)) t(id, amount)".into(),
    )
    .expect("orders");

    let k = nb::kernel_start(doc.path.clone(), None).expect("kernel");
    assert!(nb::kernel_alive(k.id).expect("alive"));
    assert!(!k.python_version.is_empty());

    // The SDK reads a query, writes a table and records outputs.
    let ev = run(
        k.id,
        "import hds\n\
         df = hds.sql('SELECT * FROM orders ORDER BY id')\n\
         n = hds.write(df[df.amount > 10], 'big')\n\
         hds.output(read=len(df), written=n)\n\
         print(len(df), n, hds.params()['limit'])",
        Some("sales"),
        None,
    );
    let d = done(&ev);
    assert_eq!(d.status.as_deref(), Some("ok"), "{}", text(d));
    assert_eq!(text(d), "3 2 2\n");
    assert_eq!(
        d.run_outputs_json.as_deref(),
        Some(r#"{"read":3,"written":2}"#)
    );
    let q = wh::warehouse_query("sales".into(), "SELECT count(*) FROM big".into(), 10).expect("q");
    assert_eq!(q.result.rows[0][0].as_deref(), Some("2"));

    // hds.emit raises a custom event for the schedules, recorded as from
    // this notebook and audit-logged (ADR-0054).
    let d = run(
        k.id,
        "import hds\nprint(hds.emit('orders_ready') > 0)",
        None,
        None,
    );
    assert_eq!(done(&d).status.as_deref(), Some("ok"), "{}", text(done(&d)));
    assert_eq!(text(done(&d)), "True\n");
    let events = hds_bridge::api::scheduler::scheduler_events(None, 50).expect("events");
    assert!(
        events.iter().any(|e| e.kind == "custom_event"
            && e.detail == format!("orders_ready raised from notebook {}", doc.path)),
        "the event is in the schedules' history"
    );

    // Without a warehouse, the SDK says what to do.
    let d = run(k.id, "import hds\nhds.table('orders')", None, None);
    assert_eq!(done(&d).status.as_deref(), Some("error"));
    assert!(
        text(done(&d)).contains("no warehouse"),
        "{}",
        text(done(&d))
    );

    // input() waits for the UI's answer.
    let ev = run(k.id, "v = input('Value? ')\nprint(v * 2)", None, Some("ab"));
    assert!(ev
        .iter()
        .any(|e| e.kind == "input" && e.prompt.as_deref() == Some("Value? ")));
    assert_eq!(text(done(&ev)), "abab\n");

    // SQL cells run in the warehouse and keep a table.
    let r = nb::notebook_run_sql(
        doc.path.clone(),
        Some("sales".into()),
        "SELECT id, amount FROM orders ORDER BY id".into(),
    )
    .expect("sql");
    assert!(r.ok);
    let outs: Value = serde_json::from_str(&r.outputs_json).expect("json");
    let table = &outs[0]["data"]["application/vnd.dataresource+json"];
    assert_eq!(table["data"].as_array().expect("rows").len(), 3);
    assert_eq!(table["schema"]["fields"][0]["name"], "id");
    let bad = nb::notebook_run_sql(
        doc.path.clone(),
        Some("sales".into()),
        "SELECT * FROM nope".into(),
    )
    .expect("sql");
    assert!(!bad.ok);
    assert!(nb::notebook_run_sql(doc.path.clone(), None, "SELECT 1".into()).is_err());

    // Lineage: what the notebook wrote through the SDK is observed; what
    // its SQL read is inferred from the text; the failed cell is not kept.
    let me = hds_governance::catalog::keys::notebook(&doc.path);
    let g = hds_bridge::api::lineage::lineage_graph(me.clone(), 1, 1, true).expect("lineage");
    let orders = "warehouse:sales/main/orders";
    let read = g
        .edges
        .iter()
        .find(|e| e.from == orders && e.to == me)
        .expect("read");
    assert_eq!(read.evidence, "inferred");
    assert!(
        read.via[0]
            .text
            .contains("2 times; tables read from its SQL"),
        "{:?}",
        read.via[0].text
    );
    let wrote = g
        .edges
        .iter()
        .find(|e| e.from == me && e.to == "warehouse:sales/main/big")
        .expect("write");
    assert_eq!(wrote.evidence, "observed");
    assert_eq!(wrote.via[0].text, "hds.write (replace) in a notebook run");
    assert!(g.nodes.iter().all(|n| !n.key.ends_with("/nope")));

    // Saving keeps it trusted and keeps outputs.
    let mut doc = nb::notebook_open(doc.path.clone()).expect("open");
    doc.cells[0].source = "print('saved')".into();
    doc.cells[0].outputs_json =
        r#"[{"output_type":"stream","name":"stdout","text":"saved\n"}]"#.into();
    doc.warehouse = Some("sales".into());
    assert!(nb::notebook_save(doc).expect("save").trusted);
    let doc = nb::notebook_open("notebooks/Clean orders.ipynb".into()).expect("open");
    assert!(doc.trusted);
    assert_eq!(doc.warehouse.as_deref(), Some("sales"));
    assert!(doc.cells[0].outputs_json.contains("saved"));

    // A change made outside the app takes trust away until reviewed.
    let file = std::path::Path::new(&project.path)
        .join("notebooks")
        .join("Clean orders.ipynb");
    let mut raw = hds_kernel::Notebook::read(&file).expect("read");
    raw.cells.push(hds_kernel::Cell::new(
        hds_kernel::CellType::Code,
        "import os",
    ));
    raw.write(&file).expect("write");
    let doc = nb::notebook_open(doc.path.clone()).expect("open");
    assert!(!doc.trusted);
    let e = nb::kernel_execute_with(k.id, "1".into(), None, "{}".into(), &mut |_| {})
        .expect_err("refused");
    assert!(e.to_string().contains("Trust"), "{e}");
    assert!(
        nb::notebook_run_sql(doc.path.clone(), Some("sales".into()), "SELECT 1".into()).is_err()
    );
    // Saving an untrusted notebook does not trust it.
    assert!(!nb::notebook_save(doc).expect("save").trusted);
    assert!(
        !nb::notebook_open("notebooks/Clean orders.ipynb".into())
            .expect("open")
            .trusted
    );
    let shown = nb::notebook_open("notebooks/Clean orders.ipynb".into()).expect("open");
    let open_again = || nb::notebook_open("notebooks/Clean orders.ipynb".into()).expect("open");
    let (shown_to_save, shown_to_trust) = (open_again(), open_again());
    // Trust applies to what was reviewed: a change on disk since is refused.
    let on_disk = std::path::Path::new(&project.path).join("notebooks/Clean orders.ipynb");
    let mut changed = hds_kernel::Notebook::read(&on_disk).expect("read");
    changed.cells[0].source = "import os  # arrived with a pull".into();
    changed.write(&on_disk).expect("write");
    let e = nb::notebook_trust(shown).expect_err("changed since it was shown");
    assert!(e.to_string().contains("changed on disk"), "{e}");
    nb::notebook_save(shown_to_save).expect("save what was shown");
    nb::notebook_trust(shown_to_trust).expect("trust");
    assert_eq!(text(done(&run(k.id, "'again'", None, None))), "'again'");

    // An imported notebook starts untrusted.
    let outside = dir.path().join("shared.ipynb");
    hds_kernel::Notebook::new().write(&outside).expect("write");
    let imported = nb::notebook_import(outside.display().to_string()).expect("import");
    assert_eq!(imported.path, "notebooks/shared.ipynb");
    assert!(!imported.trusted);
    let again = nb::notebook_import(outside.display().to_string()).expect("import");
    assert_eq!(again.path, "notebooks/shared 2.ipynb");
    // No kernel starts for it before it is trusted (HDS-071): starting one
    // would import from the notebook's folder.
    let e = nb::kernel_start(imported.path.clone(), None)
        .err()
        .expect("untrusted");
    assert!(e.to_string().contains("Trust"), "{e}");

    // Restart forgets variables; shutdown stops the process.
    run(k.id, "kept = 1", None, None);
    nb::kernel_restart(k.id).expect("restart");
    let d = run(k.id, "kept", None, None);
    assert!(text(done(&d)).contains("not defined"));
    nb::kernel_shutdown(k.id).expect("shutdown");
    assert!(nb::kernel_alive(k.id).is_err());

    // Deleting moves the file into the history.
    let moved = nb::notebook_delete("notebooks/shared 2.ipynb".into()).expect("delete");
    assert!(moved.starts_with("notebooks/.history/"));
    assert_eq!(nb::notebooks_list().expect("list").len(), 2);

    // Environments: made from the chosen Python, offline.
    let env = nb::python_env_create("bare".into(), false).expect("env");
    assert!(env.ipykernel.is_none());
    assert_eq!(nb::python_envs().expect("envs").len(), 1);
    assert!(nb::python_env_packages("bare".into())
        .expect("pkgs")
        .iter()
        .any(|p| p.name == "pip"));
    let e = nb::kernel_start("notebooks/Clean orders.ipynb".into(), Some("bare".into()))
        .err()
        .expect("no ipykernel");
    assert!(e.to_string().contains("ipykernel"), "{e}");
    let out = dir.path().join("req.txt");
    nb::python_env_export("bare".into(), out.display().to_string()).expect("export");
    assert!(out.is_file());
    nb::python_env_retire("bare".into()).expect("retire");
    assert!(nb::python_envs().expect("envs").is_empty());

    nb::python_set_interpreter(None).expect("clear");
    assert_ne!(nb::python_status().expect("status").source, "configured");
}
