//! Lineage through the bridge, with a real app state: a project with a
//! dataset, a warehouse loaded from it with a view on top, and lineage a
//! person declares. (A separate test binary, so the app state is this
//! test's alone.)

use hds_bridge::api::lineage::{self as lin, LineageGraphDto};
use hds_bridge::api::{app, catalog as cat, explorer, projects, warehouse as wh};

fn failure<T>(r: anyhow::Result<T>) -> anyhow::Error {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn edge<'a>(g: &'a LineageGraphDto, from: &str, to: &str) -> &'a lin::LineageEdgeDto {
    g.edges
        .iter()
        .find(|e| e.from == from && e.to == to)
        .unwrap_or_else(|| panic!("no edge {from} -> {to}"))
}

#[test]
fn lineage_follows_loads_views_and_what_people_declare() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");

    // Without a project there is no lineage.
    let e = failure(lin::lineage_graph("file:a.csv".into(), 1, 1, true));
    assert!(e.to_string().contains("open or create a project"), "{e}");

    projects::create_project(dir.path().display().to_string(), "Lin".into()).expect("project");
    let csv = dir.path().join("orders.csv");
    std::fs::write(&csv, "id,amount\n1,10\n2,20\n").expect("csv");
    let opened = explorer::open_dataset(csv.display().to_string()).expect("open dataset");
    explorer::close_dataset(opened.handle).expect("close");
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_load(
        "sales".into(),
        wh::WarehouseLoadRequestDto {
            schema: "main".into(),
            table: "orders".into(),
            source_kind: "file".into(),
            source_path: csv.display().to_string(),
            source_format: "auto".into(),
            source_sql: String::new(),
            mode: "replace".into(),
            watermark: String::new(),
            keys: vec![],
            delete_missing: false,
            create_if_missing: true,
        },
    )
    .expect("load");
    wh::warehouse_create_view(
        "sales".into(),
        "main".into(),
        "big".into(),
        "SELECT id, amount FROM main.orders WHERE amount > 15".into(),
    )
    .expect("view");
    cat::catalog_refresh().expect("refresh");

    let orders = "warehouse:sales/main/orders".to_string();
    let big = "warehouse:sales/main/big".to_string();
    let g = lin::lineage_graph(orders.clone(), 2, 2, true).expect("graph");
    assert_eq!(g.focus, orders);
    let file = g
        .nodes
        .iter()
        .find(|n| n.kind == "file")
        .expect("the loaded file");
    assert_eq!(file.depth, -1);
    assert!(file.key.ends_with("orders.csv"));
    let load = edge(&g, &file.key, &orders);
    assert_eq!(load.evidence, "observed");
    assert!(load.observed_at.is_some());
    assert!(load.via[0].text.contains("replace load"));
    let view = edge(&g, &orders, &big);
    assert_eq!(view.evidence, "inferred");
    assert_eq!(view.via[0].text, "the view's definition");
    let mut cols: Vec<(&str, &str)> = g
        .columns
        .iter()
        .map(|c| (c.from_column.as_str(), c.to_column.as_str()))
        .collect();
    cols.sort();
    assert_eq!(cols, vec![("amount", "amount"), ("id", "id")]);
    let focus = g.nodes.iter().find(|n| n.depth == 0).expect("focus");
    assert_eq!(focus.columns, vec!["id", "amount"]);
    assert!(focus.catalogued);
    assert!(g.notes.is_empty(), "{:?}", g.notes);

    // One step down only: the view, and nothing upstream.
    let down = lin::lineage_graph(orders.clone(), 0, 1, false).expect("graph");
    assert!(down.nodes.iter().all(|n| n.depth >= 0));
    assert!(down.nodes.iter().any(|n| n.key == big));
    let f = down.nodes.iter().find(|n| n.depth == 0).expect("focus");
    assert!(f.more_upstream, "the file is past the shown depth");

    // A person declares that the view feeds a report file; the next graph
    // shows it, and the description saved later keeps the declaration.
    let report = "file:reports/weekly.xlsx".to_string();
    let d = lin::lineage_declare(big.clone(), vec![], vec![report.clone()]).expect("declare");
    assert_eq!(d.downstream, vec![report.clone()]);
    let g = lin::lineage_graph(big.clone(), 1, 1, false).expect("graph");
    let decl = edge(&g, &big, &report);
    assert_eq!(decl.evidence, "declared");
    assert_eq!(decl.via[0].text, "declared in the catalogue");
    let rep = g.nodes.iter().find(|n| n.key == report).expect("report");
    assert!(!rep.catalogued);
    let mut note = cat::catalog_asset(big.clone()).expect("asset").annotation;
    note.description = "orders over 15".into();
    cat::catalog_save_annotation(big.clone(), note).expect("save");
    assert_eq!(
        lin::lineage_declared(big.clone())
            .expect("declared")
            .downstream,
        vec![report.clone()]
    );

    // Bad declarations are refused; something without lineage says so.
    let e = failure(lin::lineage_declare(
        big.clone(),
        vec!["oops".into()],
        vec![],
    ));
    assert!(e.to_string().contains("not a catalogue key"), "{e}");
    let e = failure(lin::lineage_declare(big.clone(), vec![big.clone()], vec![]));
    assert!(e.to_string().contains("itself"), "{e}");
    let e = failure(lin::lineage_graph("pipeline:none".into(), 1, 1, false));
    assert!(e.to_string().contains("no lineage yet"), "{e}");
}
