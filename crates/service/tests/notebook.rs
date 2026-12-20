//! The notebook activity (ADR-0035) run as a pipeline host runs it: a
//! trusted project notebook, cell by cell, in a fresh kernel.
//!
//! Needs `HDS_TEST_PYTHON`, an interpreter with ipykernel, pyarrow and
//! pandas (see `crates/kernel/tests/kernel.rs`); skipped otherwise.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hds_kernel::{Cell, CellType, Notebook, TrustStore};
use hds_runtime::{Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken, Pipeline};
use hds_service::quality::{WarehouseHandle, WarehouseWork, Warehouses};
use hds_service::{Connections, NotebookSetup, RunHost, RunWarehouses, pin_inputs};
use hds_warehouse::{Warehouse, WarehouseStore};
use parking_lot::Mutex;
use serde_json::{Value, json};

fn python() -> Option<PathBuf> {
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

fn ctx(cancel: CancelToken) -> ActivityContext {
    ActivityContext {
        pipeline_id: "nightly".into(),
        run_id: 7,
        attempt: 1,
        variables: Default::default(),
        cancel,
    }
}

struct NoConnections;

impl Connections for NoConnections {
    fn with_conn(&self, id: &str, _work: &mut hds_service::ConnWork<'_>) -> Result<Value, String> {
        Err(format!("no connection {id} in this test"))
    }
    fn cancel(&self, _id: &str) {}
    fn id_named(&self, name: &str) -> Result<String, String> {
        Err(format!("no connection {name} in this test"))
    }
}

/// Warehouses opened read-write, as the app lends its open ones.
struct Writable(PathBuf);

struct Open(Mutex<Warehouse>);

impl WarehouseHandle for Open {
    fn with(&self, work: &mut WarehouseWork<'_>) -> Result<(), String> {
        work(&self.0.lock())
    }
    fn interrupt(&self) {}
}

impl Warehouses for Writable {
    fn open(&self, name: &str) -> Result<Arc<dyn WarehouseHandle>, String> {
        let w = WarehouseStore::new(&self.0)
            .open(name)
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(Open(Mutex::new(w))))
    }
}

fn notebook(cells: &[&str], params: Value) -> Notebook {
    let mut nb = Notebook::new();
    nb.cells = cells.iter().map(|c| Cell::new(CellType::Code, c)).collect();
    nb.cells
        .insert(1, Cell::new(CellType::Markdown, "# not run"));
    nb.metadata.insert(
        "hds".into(),
        json!({"warehouse": "w", "parameters": params}),
    );
    nb
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    project: PathBuf,
    setup: NotebookSetup,
}

impl Fixture {
    fn new(python: PathBuf) -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        let data = dir.path().join("data");
        let project = dir.path().join("p");
        std::fs::create_dir_all(project.join("notebooks")).expect("dirs");
        let wh = WarehouseStore::new(data.join("warehouses"))
            .create("w")
            .expect("warehouse");
        wh.query(
            "CREATE TABLE orders (id INTEGER, amount DOUBLE);
             INSERT INTO orders VALUES (1, 10.5), (2, 20), (3, 30)",
            1,
        )
        .expect("fixture");
        drop(wh);
        let setup = NotebookSetup {
            data_dir: data.clone(),
            base_python: Ok(python),
            limits: Default::default(),
        };
        Self {
            _dir: dir,
            data,
            project,
            setup,
        }
    }

    fn save(&self, rel: &str, nb: &Notebook, trusted: bool) -> PathBuf {
        let path = self.project.join(rel);
        nb.write(&path).expect("write");
        if trusted {
            self.setup.trust_store().trust(&path, nb).expect("trust");
        }
        path
    }

    fn host(&self, warehouses: Arc<dyn Warehouses>) -> RunHost {
        RunHost::new(
            Arc::new(NoConnections),
            warehouses,
            Ok(self.project.clone()),
        )
        .with_notebooks(self.setup.clone())
    }

    fn writable(&self) -> RunHost {
        self.host(Arc::new(Writable(self.data.join("warehouses"))))
    }
}

fn activity(rel: &str, parameters: Value, fingerprint: &str) -> Activity {
    let Value::Object(parameters) = parameters else {
        panic!("parameters are an object")
    };
    Activity::new(
        "nb",
        ActivityKind::Notebook {
            notebook: rel.into(),
            parameters,
            notebook_fingerprint: fingerprint.into(),
        },
    )
}

#[test]
fn a_trusted_notebook_runs_with_parameters_and_the_warehouse() {
    let Some(py) = python() else { return };
    let f = Fixture::new(py);
    let nb = notebook(
        &[
            "import hds\np = hds.params()\ndf = hds.table('orders')",
            "big = df[df.amount >= p['min']]\nhds.write(big, 'big_orders')",
            "hds.output(rows=len(big), label=p['label'])",
            "",
        ],
        json!({"min": 100, "label": "default"}),
    );
    f.save("notebooks/daily.ipynb", &nb, true);

    // The activity's values replace the notebook's own.
    let out = f
        .writable()
        .run(
            &activity("notebooks/daily.ipynb", json!({"min": 20}), ""),
            &ctx(CancelToken::new()),
        )
        .expect("the notebook runs");
    assert_eq!(out["cells"], 3, "{out}");
    assert_eq!(out["outputs"], json!({"rows": 2, "label": "default"}));
    let w = WarehouseStore::new(f.data.join("warehouses"))
        .open("w")
        .expect("open");
    let r = w
        .query("SELECT count(*) AS n FROM big_orders", 10)
        .expect("written");
    assert_eq!(r.result.rows[0][0].as_deref(), Some("2"));
    drop(w);

    // The file is left as it was: outputs are not written back.
    let again = Notebook::read(&f.project.join("notebooks/daily.ipynb")).expect("read");
    assert!(again.cells.iter().all(|c| c.outputs.is_empty()));

    // In the background runtime the warehouse is read-only: reading works,
    // writing is refused, and the cell says so.
    let ro = f.host(Arc::new(RunWarehouses::new(f.data.join("warehouses"))));
    let err = ro
        .run(
            &activity("notebooks/daily.ipynb", json!({}), ""),
            &ctx(CancelToken::new()),
        )
        .expect_err("writing to a read-only warehouse");
    assert!(
        err.starts_with("cell 3 of notebooks/daily.ipynb failed:"),
        "{err}"
    );
}

#[test]
fn only_trusted_unchanged_notebooks_of_the_project_run() {
    let Some(py) = python() else { return };
    let f = Fixture::new(py);
    let host = f.writable();
    let run = |a: Activity| host.run(&a, &ctx(CancelToken::new()));

    let nb = notebook(&["x = 1"], json!({}));
    f.save("notebooks/untrusted.ipynb", &nb, false);
    let err = run(activity("notebooks/untrusted.ipynb", json!({}), "")).expect_err("untrusted");
    assert!(err.contains("is not trusted"), "{err}");

    for bad in [
        "../outside.ipynb",
        "notebooks/../x.ipynb",
        "/etc/x.ipynb",
        "notebooks/x.py",
    ] {
        let err = run(activity(bad, json!({}), "")).expect_err(bad);
        assert!(
            err.contains("is not a notebook of this project"),
            "{bad}: {err}"
        );
    }

    // A schedule pins the fingerprint; a later change (here a pulled
    // edit, trusted again) is refused until the schedule is saved again.
    let path = f.save("notebooks/pinned.ipynb", &nb, true);
    let mut p = Pipeline::new("nightly", "Nightly");
    p.activities
        .push(activity("notebooks/pinned.ipynb", json!({}), ""));
    let pinned = pin_inputs(&p, &f.project).expect("pin");
    let a = pinned.activities[0].clone();
    run(a.clone()).expect("unchanged");
    let changed = notebook(&["x = 2"], json!({}));
    changed.write(&path).expect("write");
    TrustStore::new(f.data.join("trusted-notebooks.json"))
        .trust(&path, &changed)
        .expect("trust");
    let err = run(a).expect_err("changed since pinned");
    assert!(
        err.contains("changed since this schedule was saved"),
        "{err}"
    );
}

#[test]
fn a_failing_cell_input_and_cancelling_end_the_run() {
    let Some(py) = python() else { return };
    let f = Fixture::new(py);
    let host = f.writable();

    let nb = notebook(
        &["x = 1", "raise ValueError('bad\\nrow')", "y = 2"],
        json!({}),
    );
    f.save("notebooks/fails.ipynb", &nb, true);
    let err = host
        .run(
            &activity("notebooks/fails.ipynb", json!({}), ""),
            &ctx(CancelToken::new()),
        )
        .expect_err("fails");
    assert_eq!(
        err,
        "cell 3 of notebooks/fails.ipynb failed: ValueError: bad row"
    );

    let nb = notebook(&["name = input('who?')"], json!({}));
    f.save("notebooks/asks.ipynb", &nb, true);
    let err = host
        .run(
            &activity("notebooks/asks.ipynb", json!({}), ""),
            &ctx(CancelToken::new()),
        )
        .expect_err("asks");
    assert!(err.contains("asked for input"), "{err}");

    let nb = notebook(&["import time\ntime.sleep(120)"], json!({}));
    f.save("notebooks/slow.ipynb", &nb, true);
    let cancel = CancelToken::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        c.cancel();
    });
    let started = Instant::now();
    let err = host
        .run(
            &activity("notebooks/slow.ipynb", json!({}), ""),
            &ctx(cancel),
        )
        .expect_err("cancelled");
    assert_eq!(err, "cancelled");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );

    // Staged files and kernels are gone.
    let kernels = f.data.join("kernels");
    let left: Vec<_> = std::fs::read_dir(&kernels)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(
        left.iter()
            .all(|n| !n.to_string_lossy().starts_with("run-")),
        "{left:?}"
    );
}

fn script(rel: &str, parameters: Value, fingerprint: &str) -> Activity {
    let Value::Object(parameters) = parameters else {
        panic!("an object")
    };
    Activity::new(
        "py",
        ActivityKind::Python {
            script: rel.into(),
            parameters,
            warehouse: "w".into(),
            environment: String::new(),
            script_fingerprint: fingerprint.into(),
        },
    )
}

#[test]
fn a_trusted_script_runs_once_reviewed_and_pinned() {
    let Some(py) = python() else { return };
    let f = Fixture::new(py);
    std::fs::create_dir_all(f.project.join("scripts")).expect("dirs");
    let path = f.project.join("scripts/total.py");
    let text = "import hds\n\
                p = hds.params()\n\
                df = hds.sql('SELECT sum(amount) AS s FROM orders')\n\
                hds.output(total=float(df['s'][0]), factor=p['factor'])\n";
    std::fs::write(&path, text).expect("write");
    let host = f.writable();

    // A new script is not trusted until reviewed.
    let e = host
        .run(
            &script("scripts/total.py", json!({"factor": 2}), ""),
            &ctx(CancelToken::new()),
        )
        .expect_err("untrusted");
    assert!(
        e.starts_with("script scripts/total.py is not trusted"),
        "{e}"
    );
    let trust = f.setup.trust_store();
    trust
        .trust(&path, &hds_service::notebook::script_notebook(text))
        .expect("trust");
    let out = host
        .run(
            &script("scripts/total.py", json!({"factor": 2}), ""),
            &ctx(CancelToken::new()),
        )
        .expect("runs");
    assert_eq!(out, json!({"outputs": {"total": 60.5, "factor": 2}}));

    // A schedule pins it; a later change is refused, as is untrusted code.
    let mut p = Pipeline::new("nightly", "Nightly");
    p.activities
        .push(script("scripts/total.py", json!({"factor": 2}), ""));
    let pinned = pin_inputs(&p, &f.project).expect("pin");
    host.run(&pinned.activities[0], &ctx(CancelToken::new()))
        .expect("the pinned script runs");
    let changed = format!("{text}raise ValueError('changed')\n");
    std::fs::write(&path, &changed).expect("write");
    let e = host
        .run(&pinned.activities[0], &ctx(CancelToken::new()))
        .expect_err("changed");
    assert!(e.contains("is not trusted"), "{e}");
    trust
        .trust(&path, &hds_service::notebook::script_notebook(&changed))
        .expect("trust");
    let e = host
        .run(&pinned.activities[0], &ctx(CancelToken::new()))
        .expect_err("changed since pinned");
    assert!(e.contains("changed since this schedule was saved"), "{e}");

    // A failure is reported in one line; paths outside scripts/ are refused.
    let e = host
        .run(
            &script("scripts/total.py", json!({"factor": 2}), ""),
            &ctx(CancelToken::new()),
        )
        .expect_err("raises");
    assert_eq!(e, "scripts/total.py failed: ValueError: changed");
    for bad in ["notebooks/x.py", "scripts/../x.py", "scripts/x.txt"] {
        let e = host
            .run(&script(bad, json!({}), ""), &ctx(CancelToken::new()))
            .expect_err("outside");
        assert!(e.contains("is not a Python script of this project"), "{e}");
    }
    host.close();
}
