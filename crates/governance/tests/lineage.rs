//! Lineage from a real project: a dataset file, a DuckDB warehouse with
//! loads, a view and an external table, a SQLite connection, a pipeline
//! with SQL, copy and run-recipe activities and a recorded run, a recipe,
//! notebooks, a data model and lineage a person declared.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use hds_connectors::{ConnectionConfig, Driver, Password};
use hds_core::network::{NetworkPolicy, NetworkSettings};
use hds_governance::catalog::{CatalogFiles, Inventory, harvest, keys};
use hds_governance::lineage::{
    ConnInfo, Direction, Engine, Evidence, LineageGraph, LineageInputs, around, build, observed,
    warehouse_facts,
};
use hds_project::Project;
use hds_runtime::{
    Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken, NoObserver, RunStore,
    ThreadSleeper,
};
use hds_warehouse::{
    ExternalRequest, FileFormat, LoadMode, LoadRequest, LoadSource, WarehouseStore,
};
use serde_json::json;

fn at(minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 9, minute, 0)
        .single()
        .expect("time")
}

struct Ok1;
impl ActivityHost for Ok1 {
    fn run(&self, _: &Activity, _: &ActivityContext) -> Result<serde_json::Value, String> {
        Ok(json!({}))
    }
}

fn edge<'a>(g: &'a LineageGraph, from: &str, to: &str) -> &'a hds_governance::lineage::Edge {
    g.edges
        .iter()
        .find(|e| e.from == from && e.to == to)
        .unwrap_or_else(|| {
            panic!(
                "no edge {from} -> {to}; edges: {:#?}",
                g.edges
                    .iter()
                    .map(|e| format!("{} -> {}", e.from, e.to))
                    .collect::<Vec<_>>()
            )
        })
}

fn has_edge(g: &LineageGraph, from: &str, to: &str) -> bool {
    g.edges.iter().any(|e| e.from == from && e.to == to)
}

/// Fields drop in order: the databases close before the folder is removed
/// (Windows cannot remove a file that is still open).
struct Fixture {
    project: Project,
    whs: WarehouseStore,
    runs: Arc<RunStore>,
    connections: HashMap<String, ConnInfo>,
    staging: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn graph(&self) -> LineageGraph {
        let inv = Inventory::new(self.project.database());
        let entries = inv.entries().expect("entries");
        let anns: BTreeMap<_, _> = CatalogFiles::new(self.project.root())
            .annotations()
            .expect("annotations");
        let facts: Vec<_> = self
            .whs
            .list()
            .expect("list")
            .into_iter()
            .map(|i| {
                let wh = self.whs.open(&i.name).expect("open");
                warehouse_facts(&i.name, &wh, 100)
            })
            .collect();
        let seen = observed::list(self.project.database()).expect("observed");
        build(&LineageInputs {
            project_root: self.project.root(),
            entries: &entries,
            annotations: &anns,
            connections: &self.connections,
            warehouses: &facts,
            runs: Some(&self.runs),
            observed: &seen,
            staging_dir: Some(&self.staging),
        })
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("Sales"), "Sales").expect("project");
    let root = project.root().to_path_buf();
    let assets = root.join("assets");
    let orders_csv = assets.join("orders.csv");
    std::fs::write(&orders_csv, "id,amount\n1,10\n2,20\n").expect("csv");
    project
        .add_dataset("orders", &orders_csv.display().to_string(), "csv")
        .expect("dataset");
    let parquet = assets.join("history.parquet");

    // A warehouse: a table loaded from the CSV, a summary loaded by a
    // query, a view and an external table over Parquet.
    let whs = WarehouseStore::new(dir.path().join("warehouses"));
    let wh = whs.create("sales").expect("warehouse");
    let load = |table: &str, source: LoadSource| {
        wh.load(&LoadRequest {
            schema: "main".into(),
            table: table.into(),
            source,
            mode: LoadMode::Replace,
            create_if_missing: true,
        })
        .expect("load");
    };
    load(
        "orders",
        LoadSource::File {
            path: orders_csv.display().to_string(),
            format: FileFormat::Csv,
        },
    );
    load(
        "totals",
        LoadSource::Query {
            sql: "SELECT count(*) AS n, sum(amount) AS total FROM main.orders".into(),
        },
    );
    wh.create_view(
        "main",
        "big_orders",
        "SELECT o.id, o.amount * 2 AS doubled FROM main.orders o WHERE o.amount > 15",
    )
    .expect("view");
    wh.query(
        &format!(
            "COPY (SELECT 1 AS id) TO '{}' (FORMAT parquet); SELECT 1",
            parquet.display()
        ),
        1,
    )
    .expect("parquet");
    wh.register_external(&ExternalRequest {
        schema: "main".into(),
        name: "history".into(),
        location: parquet.display().to_string(),
        format: FileFormat::Parquet,
        hive_partitioning: false,
    })
    .expect("external");
    // A notebook's staged file loaded into a table: covered by what the
    // notebook was seen to write, so not a file of its own.
    let staging = dir.path().join("stage");
    std::fs::create_dir_all(&staging).expect("stage");
    let staged = staging.join("abc.parquet");
    wh.query(
        &format!(
            "COPY (SELECT 1 AS id) TO '{}' (FORMAT parquet); SELECT 1",
            staged.display()
        ),
        1,
    )
    .expect("staged");
    load(
        "scored",
        LoadSource::File {
            path: staged.display().to_string(),
            format: FileFormat::Parquet,
        },
    );
    drop(wh);

    // A SQLite connection with a customers table.
    let db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&db).expect("sqlite");
        c.execute_batch("CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT, spend REAL);")
            .expect("schema");
    }
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let policy = NetworkPolicy::new(NetworkSettings::default());
    let mut conn = hds_connectors::connect(&cfg, &Password::none(), &policy).expect("connect");
    let connections = HashMap::from([(
        "c1".to_string(),
        ConnInfo {
            name: "Shop".into(),
            engine: Engine::Sqlite,
            default_database: "main".into(),
        },
    )]);

    // A recipe over the CSV.
    let source: hds_prep::Source = serde_json::from_value(json!({
        "id": "s1", "name": "orders", "path": orders_csv.display().to_string(), "format": "csv"
    }))
    .expect("source");
    hds_prep::save_recipe(
        &root.join("recipes"),
        &hds_prep::Recipe::new("r1", "Clean orders", source),
    )
    .expect("recipe");

    // A pipeline: a Local DuckDB script, a copy from the connection, a
    // recipe run, a disabled copy and SQL the parser cannot read.
    let out = root.join("out");
    let mut pipe = hds_runtime::Pipeline::new("p1", "Nightly");
    pipe.activities = vec![
        Activity::new(
            "stage",
            ActivityKind::Sql {
                connection_id: String::new(),
                database: String::new(),
                sql: format!(
                    "CREATE TABLE stage AS SELECT id, amount FROM read_csv('{}');\n\
                     COPY (SELECT id, amount FROM stage) TO '{}' (FORMAT parquet)",
                    orders_csv.display(),
                    out.join("stage.parquet").display()
                ),
            },
        ),
        Activity::new(
            "export",
            ActivityKind::Copy {
                connection_id: "c1".into(),
                database: String::new(),
                sql: "SELECT c.id, c.spend * 100 AS cents FROM customers c".into(),
                dest: out.join("customers.csv").display().to_string(),
                format: "csv".into(),
                overwrite: true,
            },
        ),
        Activity::new(
            "clean",
            ActivityKind::RunRecipe {
                recipe_id: "r1".into(),
                dest: out.join("clean.csv").display().to_string(),
                format: "csv".into(),
                overwrite: true,
                recipe_sha256: String::new(),
            },
        ),
        {
            let mut a = Activity::new(
                "off",
                ActivityKind::Copy {
                    connection_id: "c1".into(),
                    database: String::new(),
                    sql: "SELECT * FROM never".into(),
                    dest: out.join("never.csv").display().to_string(),
                    format: "csv".into(),
                    overwrite: true,
                },
            );
            a.enabled = false;
            a
        },
        Activity::new(
            "odd",
            ActivityKind::Sql {
                connection_id: String::new(),
                database: String::new(),
                sql: "SELECT * FROM fine; SELEC broken".into(),
            },
        ),
    ];
    for a in pipe.activities.iter_mut().skip(1) {
        a.depends_on.clear();
    }
    hds_runtime::files::save_pipeline(&root.join("pipelines"), &pipe).expect("pipeline");

    // One run of the pipeline, in which every activity succeeded.
    let runs = Arc::new(
        RunStore::open(
            &dir.path().join("runtime.sqlite"),
            &dir.path().join("backups"),
            Arc::new(hds_scheduler::SystemClock),
        )
        .expect("runs"),
    );
    let snap = runs.publish(&pipe).expect("publish");
    let prepared = runs.prepare_run(snap.id, "test", None).expect("prepare");
    runs.execute_prepared(
        prepared,
        Arc::new(Ok1),
        Arc::new(ThreadSleeper),
        Arc::new(NoObserver),
        &CancelToken::new(),
    )
    .expect("run");

    // Notebooks: one seen reading and writing the warehouse, one never run.
    let nbs = root.join("notebooks");
    std::fs::create_dir_all(&nbs).expect("dir");
    for name in ["Score.ipynb", "Idle.ipynb"] {
        std::fs::write(
            nbs.join(name),
            r#"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
        )
        .expect("notebook");
    }
    let score = keys::notebook("notebooks/Score.ipynb");
    for (minute, dir_, asset, detail) in [
        (
            1,
            Direction::Read,
            keys::warehouse("sales", "main", "orders"),
            "hds.table",
        ),
        (
            2,
            Direction::Read,
            keys::warehouse("sales", "main", "orders"),
            "hds.table",
        ),
        (
            3,
            Direction::Write,
            keys::warehouse("sales", "main", "scored"),
            "hds.write (replace)",
        ),
        (
            4,
            Direction::Read,
            keys::warehouse("sales", "main", "big_orders"),
            "hds.sql",
        ),
    ] {
        observed::record(project.database(), &score, dir_, &asset, detail, at(minute))
            .expect("record");
    }

    // A model designed for DuckDB with an `orders` table.
    let mut model = hds_modeler::DataModel::new("m1", "Sales model", hds_modeler::Dialect::Duckdb);
    let orders_entity: hds_modeler::Entity = serde_json::from_value(json!({
        "id": "e1", "name": "orders", "schema": "main"
    }))
    .expect("entity");
    model.entities.push(orders_entity);
    hds_modeler::save_model(&root.join("models"), &model).expect("model");

    // The catalogue: the project, the warehouse and the connection.
    let mut h = harvest::project(project.root(), &project.datasets().expect("datasets"));
    let wh = whs.open("sales").expect("open");
    h.extend(harvest::warehouse("sales", &wh));
    drop(wh);
    h.extend(harvest::connection("Shop", conn.as_mut(), "main", 100));
    Inventory::new(project.database())
        .apply_scan(&h.sources, &h.assets, at(4))
        .expect("scan");

    // A person declares that an outside tool fills the customers table
    // from a file in the project.
    let crm = keys::file("assets/crm_export.csv");
    CatalogFiles::new(project.root())
        .save_lineage(
            &keys::connection("Shop", "main", "", "customers"),
            &[crm],
            &[],
            at(5),
        )
        .expect("declare");

    Fixture {
        project,
        whs,
        runs,
        connections,
        staging,
        _dir: dir,
    }
}

#[test]
fn every_source_of_lineage_says_how_it_is_known() {
    let f = fixture();
    let g = f.graph();
    assert!(g.notes.is_empty(), "{:?}", g.notes);
    let orders_file = keys::file("assets/orders.csv");
    let wh = |t: &str| keys::warehouse("sales", "main", t);
    let pipeline = keys::pipeline("p1");

    // A file load is observed; a query load's tables are read from its SQL.
    let e = edge(&g, &orders_file, &wh("orders"));
    assert_eq!(e.evidence, Evidence::Observed);
    assert!(e.via[0].1.contains("replace load"), "{:?}", e.via);
    assert!(e.observed_at.is_some());
    let q = edge(&g, &wh("orders"), &wh("totals"));
    assert_eq!(q.evidence, Evidence::Inferred);
    assert!(
        q.via[0].1.contains("tables read from its SQL"),
        "{:?}",
        q.via
    );
    assert!(q.observed_at.is_some(), "when it ran");
    // The view is read from its definition, with its columns.
    let v = edge(&g, &wh("orders"), &wh("big_orders"));
    assert_eq!(v.evidence, Evidence::Inferred);
    let cols: Vec<(&str, &str, bool)> = g
        .columns
        .iter()
        .filter(|c| c.to == wh("big_orders"))
        .map(|c| (c.from_column.as_str(), c.to_column.as_str(), c.direct))
        .collect();
    assert_eq!(cols, vec![("amount", "doubled", false), ("id", "id", true)]);
    // The external table is declared over its file.
    assert_eq!(
        edge(&g, &keys::file("assets/history.parquet"), &wh("history")).evidence,
        Evidence::Declared
    );
    // A notebook's staged file is not shown as a file.
    assert!(
        !g.nodes.iter().any(|n| n.key.contains("abc.parquet")),
        "staging files are hidden"
    );

    // The pipeline: the Local DuckDB script reads the CSV into a table of
    // its own run and writes Parquet, all read from its SQL.
    let stage = keys::run_table("p1", "stage");
    assert_eq!(
        edge(&g, &orders_file, &pipeline).evidence,
        Evidence::Inferred
    );
    assert_eq!(edge(&g, &pipeline, &stage).evidence, Evidence::Inferred);
    assert_eq!(g.node(&stage).expect("run table").kind, "run_table");
    let parquet_out = keys::file("out/stage.parquet");
    let w = edge(&g, &pipeline, &parquet_out);
    assert_eq!(w.evidence, Evidence::Inferred);
    assert!(w.observed_at.is_some(), "the activity ran");
    // The copy reads the connection's table (resolved to its catalogue
    // key) and wrote its file: observed, because the run did it.
    let customers = keys::connection("Shop", "main", "", "customers");
    assert!(g.node(&customers).expect("customers").catalogued);
    assert_eq!(edge(&g, &customers, &pipeline).evidence, Evidence::Inferred);
    let out_csv = keys::file("out/customers.csv");
    let w = edge(&g, &pipeline, &out_csv);
    assert_eq!(w.evidence, Evidence::Observed);
    assert!(
        w.via
            .iter()
            .any(|(_, v)| v.contains("Copy activity “export” wrote it"))
    );
    let cents: Vec<_> = g
        .columns
        .iter()
        .filter(|c| c.to == out_csv)
        .map(|c| {
            (
                c.from.as_str(),
                c.from_column.as_str(),
                c.to_column.as_str(),
            )
        })
        .collect();
    assert_eq!(
        cents,
        vec![
            (customers.as_str(), "id", "id"),
            (customers.as_str(), "spend", "cents")
        ]
    );
    // The recipe: its input is declared, and the run-recipe activity
    // runs it and wrote its output.
    let recipe = keys::recipe("r1");
    let input = edge(&g, &orders_file, &recipe);
    assert_eq!(input.evidence, Evidence::Declared);
    assert_eq!(input.via[0].1, "the recipe's input");
    assert_eq!(edge(&g, &recipe, &pipeline).evidence, Evidence::Declared);
    assert_eq!(
        edge(&g, &pipeline, &keys::file("out/clean.csv")).evidence,
        Evidence::Observed
    );
    // A disabled activity adds nothing; SQL the parser cannot read is
    // said on the pipeline, and what it could read is kept.
    assert!(!g.nodes.iter().any(|n| n.key.ends_with("never.csv")));
    let p = g.node(&pipeline).expect("pipeline");
    assert_eq!(p.notes.len(), 1, "{:?}", p.notes);
    assert!(
        p.notes[0].starts_with("SQL activity “odd”: statement 2"),
        "{}",
        p.notes[0]
    );
    assert!(has_edge(&g, &keys::run_table("p1", "fine"), &pipeline));

    // Notebooks: what the run saw is observed; one never run says why.
    let score = keys::notebook("notebooks/Score.ipynb");
    let r = edge(&g, &wh("orders"), &score);
    assert_eq!(r.evidence, Evidence::Observed);
    assert!(r.via[0].1.contains("2 times"), "{:?}", r.via);
    assert_eq!(edge(&g, &score, &wh("scored")).evidence, Evidence::Observed);
    // A read through SQL names its tables only in the SQL text.
    let s = edge(&g, &wh("big_orders"), &score);
    assert_eq!(s.evidence, Evidence::Inferred);
    assert!(
        s.via[0].1.contains("tables read from its SQL"),
        "{:?}",
        s.via
    );
    assert!(g.node(&score).expect("score").notes.is_empty());
    let idle = g
        .node(&keys::notebook("notebooks/Idle.ipynb"))
        .expect("idle");
    assert!(
        idle.notes[0].starts_with("Python code is not read"),
        "{:?}",
        idle.notes
    );

    // The model's table matches the warehouse table by name.
    let m = edge(&g, &keys::model_table("m1", "main.orders"), &wh("orders"));
    assert_eq!(m.evidence, Evidence::Inferred);
    assert!(m.via[0].1.contains("same name"));

    // A person's declaration: the file is not catalogued here.
    let crm = keys::file("assets/crm_export.csv");
    assert_eq!(edge(&g, &crm, &customers).evidence, Evidence::Declared);
    assert!(!g.node(&crm).expect("crm").catalogued);
}

#[test]
fn the_graph_around_an_asset_goes_as_far_as_asked() {
    let f = fixture();
    let g = f.graph();
    let wh = |t: &str| keys::warehouse("sales", "main", t);
    let focus = around(&g, &wh("orders"), 1, 1, 100).expect("focus");
    let depth = |k: &str| {
        focus
            .nodes
            .iter()
            .find(|n| n.node.key == k)
            .map(|n| n.depth)
    };
    assert_eq!(depth(&wh("orders")), Some(0));
    assert_eq!(depth(&keys::file("assets/orders.csv")), Some(-1));
    assert_eq!(depth(&wh("totals")), Some(1));
    assert_eq!(depth(&wh("big_orders")), Some(1));
    // The CSV is a source: nothing upstream of it. Downstream it also
    // feeds the pipeline and the recipe, which are past the shown step.
    let file = focus
        .nodes
        .iter()
        .find(|n| n.node.key == keys::file("assets/orders.csv"))
        .expect("file");
    assert!(!file.more_upstream);
    assert!(file.more_downstream);
    // Columns between shown nodes only.
    assert!(focus.columns.iter().all(|c| c.to == wh("big_orders")));
    assert!(!focus.truncated);

    // Upstream only, and a limit on nodes.
    let up = around(&g, &keys::file("out/customers.csv"), 5, 0, 100).expect("up");
    let keys_up: Vec<&str> = up.nodes.iter().map(|n| n.node.key.as_str()).collect();
    assert!(keys_up.contains(&keys::pipeline("p1").as_str()));
    assert!(keys_up.contains(&keys::file("assets/crm_export.csv").as_str()));
    assert!(up.nodes.iter().all(|n| n.depth <= 0));
    let small = around(&g, &keys::pipeline("p1"), 3, 3, 3).expect("small");
    assert_eq!(small.nodes.len(), 3);
    assert!(small.truncated);
    assert!(around(&g, "file:nowhere.csv", 1, 1, 10).is_none());
}

#[test]
fn declared_lineage_is_checked_and_kept_with_other_notes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = Project::create(&dir.path().join("p"), "P").expect("project");
    let files = CatalogFiles::new(project.root());
    let table = keys::warehouse("w", "main", "t");
    let mut ann = hds_governance::catalog::Annotation {
        description: "daily totals".into(),
        ..Default::default()
    };
    files.save_annotation(&table, &ann, at(0)).expect("save");
    files
        .save_lineage(
            &table,
            &[keys::file("a.csv"), keys::file("a.csv"), " ".into()],
            &[keys::pipeline("p")],
            at(1),
        )
        .expect("declare");
    let stored = files.annotation(&table).expect("read").expect("there");
    assert_eq!(stored.description, "daily totals");
    assert_eq!(stored.upstream, vec![keys::file("a.csv")]);
    assert_eq!(stored.downstream, vec![keys::pipeline("p")]);
    // Saving the description from the editor keeps the declaration (the
    // bridge copies it from what is stored).
    ann.description = "totals by day".into();
    ann.upstream = stored.upstream.clone();
    ann.downstream = stored.downstream.clone();
    files.save_annotation(&table, &ann, at(2)).expect("save");
    assert_eq!(
        files
            .annotation(&table)
            .expect("read")
            .expect("there")
            .upstream,
        vec![keys::file("a.csv")]
    );
    // Not a key, itself, too many: refused.
    assert!(
        files
            .save_lineage(&table, &["nonsense".into()], &[], at(3))
            .is_err()
    );
    assert!(
        files
            .save_lineage(&table, std::slice::from_ref(&table), &[], at(3))
            .is_err()
    );
    let many: Vec<String> = (0..51).map(|i| keys::file(&format!("f{i}.csv"))).collect();
    assert!(files.save_lineage(&table, &many, &[], at(3)).is_err());
    // Clearing both lists leaves the description.
    files.save_lineage(&table, &[], &[], at(4)).expect("clear");
    let left = files.annotation(&table).expect("read").expect("there");
    assert!(left.upstream.is_empty() && left.description == "totals by day");

    // Observations: bad keys are refused; repeats are counted.
    let db = project.database();
    assert!(observed::record(db, "nope", Direction::Read, &table, "", at(0)).is_err());
    let nb = keys::notebook("notebooks/a.ipynb");
    observed::record(db, &nb, Direction::Read, &table, "hds.table", at(0)).expect("1");
    observed::record(db, &nb, Direction::Read, &table, "hds.sql", at(9)).expect("2");
    let seen = observed::list(db).expect("list");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].times, 2);
    // A read named exactly is not replaced by one read from SQL…
    assert_eq!(seen[0].detail, "hds.table");
    // …but one from SQL is replaced by an exact one.
    let other = keys::warehouse("sales", "main", "other");
    observed::record(db, &nb, Direction::Read, &other, "hds.sql", at(1)).expect("3");
    observed::record(db, &nb, Direction::Read, &other, "hds.table", at(2)).expect("4");
    let seen = observed::list(db).expect("list");
    assert_eq!(
        seen.iter()
            .find(|o| o.asset == other)
            .expect("other")
            .detail,
        "hds.table"
    );
    assert!(observed::read_from_sql("hds.sql") && observed::read_from_sql("SQL cell"));
    assert!(
        !observed::read_from_sql("hds.table") && !observed::read_from_sql("hds.write (append)")
    );
    assert!(seen[0].first_at < seen[0].last_at);
    assert_eq!(observed::forget(db, &nb).expect("forget"), 2);
    assert!(observed::list(db).expect("list").is_empty());
}
