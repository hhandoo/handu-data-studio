//! The catalogue through the bridge, with a real app state: a project with
//! a dataset and a pipeline, a warehouse, and a SQLite connection. (A
//! separate test binary, so the app state is this test's alone.)

use std::path::Path;

use hds_bridge::api::catalog::{
    self as cat, CatalogAnnotationDto, CatalogColumnNoteDto, CatalogFilterDto, CatalogTermDto,
};
use hds_bridge::api::connections::{
    self as conns, ConnectionSettingsDto, PasswordAction, SaveConnectionRequest, TlsModeDto,
};
use hds_bridge::api::{app, explorer, pipelines, projects, warehouse as wh};

fn failure<T>(r: anyhow::Result<T>) -> anyhow::Error {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn no_filter() -> CatalogFilterDto {
    CatalogFilterDto {
        kinds: vec![],
        tags: vec![],
        classifications: vec![],
        sensitivities: vec![],
        sensitive_only: false,
        drift_only: false,
        hide_missing: false,
        owner: None,
        term: None,
    }
}

fn keys_of(query: &str, f: CatalogFilterDto) -> Vec<String> {
    cat::catalog_search(query.into(), f, 100)
        .expect("search")
        .hits
        .into_iter()
        .map(|h| h.key)
        .collect()
}

fn empty_note() -> CatalogAnnotationDto {
    CatalogAnnotationDto {
        description: String::new(),
        owner: String::new(),
        classification: None,
        tags: vec![],
        sensitivity: vec![],
        terms: vec![],
        retention_days: None,
        retention_note: String::new(),
        updated_at: String::new(),
        columns: vec![],
    }
}

fn save_sqlite(name: &str, file: &Path) -> String {
    conns::save_connection(SaveConnectionRequest {
        id: None,
        name: name.into(),
        folder_id: None,
        settings: ConnectionSettingsDto {
            driver: "sqlite".into(),
            host: String::new(),
            port: 0,
            database: String::new(),
            username: String::new(),
            file_path: file.display().to_string(),
            tls_mode: TlsModeDto::Disable,
            ca_cert_path: String::new(),
            client_cert_path: String::new(),
            client_key_path: String::new(),
            read_only: true,
            connect_timeout_secs: 15,
            query_timeout_secs: 0,
        },
        color: None,
        favorite: false,
        tags: vec![],
        description: String::new(),
        password_action: PasswordAction::Keep,
        password: None,
        password_store: "os".into(),
    })
    .expect("save connection")
    .id
}

#[test]
fn the_catalogue_lists_annotates_and_follows_a_project() {
    let dir = tempfile::tempdir().expect("tmp");
    app::init_engine(Some(dir.path().join("data").display().to_string())).expect("engine");

    // Without a project there is no catalogue.
    let e = failure(cat::catalog_refresh());
    assert!(e.to_string().contains("open or create a project"), "{e}");

    projects::create_project(dir.path().display().to_string(), "Gov".into()).expect("project");
    let csv = dir.path().join("customers.csv");
    std::fs::write(&csv, "id,email,phone\n1,a@example.com,123\n").expect("csv");
    let opened = explorer::open_dataset(csv.display().to_string()).expect("open dataset");
    explorer::close_dataset(opened.handle).expect("close");
    let pid = {
        let p: serde_json::Value =
            serde_json::from_str(&pipelines::create_pipeline("Nightly".into()).expect("create"))
                .expect("json");
        pipelines::save_pipeline(p.to_string()).expect("save");
        p["id"].as_str().expect("id").to_string()
    };
    wh::warehouse_create("sales".into()).expect("warehouse");
    wh::warehouse_create_table(
        "sales".into(),
        "main".into(),
        "customers".into(),
        "SELECT 1 AS id, 'a@example.com' AS email, '123' AS phone".into(),
    )
    .expect("table");

    let r = cat::catalog_refresh().expect("refresh");
    assert_eq!(r.added, 3, "dataset, pipeline, warehouse table");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let table = "warehouse:sales/main/customers".to_string();
    let all = keys_of("", no_filter());
    assert!(all.contains(&table));
    assert!(all.contains(&format!("pipeline:{pid}")));
    assert!(all
        .iter()
        .any(|k| k.starts_with("file:") && k.ends_with("customers.csv")));

    // The table: columns, and suggestions from their names.
    let a = cat::catalog_asset(table.clone()).expect("asset");
    assert_eq!(a.kind.as_deref(), Some("warehouse_table"));
    assert!(a.seen_here);
    let names: Vec<&str> = a.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "email", "phone"]);
    assert_eq!(a.columns[1].suggestions[0].sensitivity, "contact");
    assert!(a.columns[0].suggestions.is_empty());

    // A glossary term, then what the project says about the table.
    let term = cat::catalog_save_term(CatalogTermDto {
        id: String::new(),
        name: "Customer".into(),
        definition: "Someone who bought at least once.".into(),
        synonyms: vec!["client".into()],
        owner: "Sales Ops".into(),
        updated_at: String::new(),
        used_by: 0,
    })
    .expect("term");
    assert_eq!(term.id, "customer");
    let mut note = empty_note();
    note.description = "One row per customer.".into();
    note.owner = "CRM team".into();
    note.classification = Some("confidential".into());
    note.tags = vec!["gold".into(), "crm".into()];
    note.terms = vec!["customer".into()];
    note.retention_days = Some(3650);
    note.columns = vec![CatalogColumnNoteDto {
        column: "email".into(),
        description: "login address".into(),
        sensitivity: vec!["contact".into()],
        tags: vec![],
        terms: vec![],
    }];
    let a = cat::catalog_save_annotation(table.clone(), note).expect("annotate");
    assert_eq!(
        a.annotation.tags,
        vec!["crm".to_string(), "gold".to_string()]
    );
    assert_eq!(a.annotation.classification.as_deref(), Some("confidential"));
    assert!(!a.annotation.updated_at.is_empty());
    // The email column is flagged now, so it is no longer suggested; the
    // phone column still is.
    assert!(a.columns[1].suggestions.is_empty());
    assert_eq!(a.columns[2].suggestions[0].sensitivity, "contact");
    // In the project, as a file that goes into version control.
    let assets_json = dir
        .path()
        .join("Gov.hdw")
        .join("catalog")
        .join("assets.json");
    assert!(std::fs::read_to_string(&assets_json)
        .expect("file")
        .contains("One row per customer."));

    // Search by synonym, by tag, sensitive only.
    assert_eq!(keys_of("client", no_filter()), vec![table.clone()]);
    let mut f = no_filter();
    f.tags = vec!["GOLD".into()];
    assert_eq!(keys_of("", f), vec![table.clone()]);
    let mut f = no_filter();
    f.sensitive_only = true;
    assert_eq!(keys_of("", f), vec![table.clone()]);
    let s = cat::catalog_search(String::new(), no_filter(), 100).expect("search");
    let hit = s.hits.iter().find(|h| h.key == table).expect("hit");
    assert!(hit.sensitive && hit.described && hit.seen_here);
    assert_eq!(s.tags.len(), 2);
    let mut bad = no_filter();
    bad.kinds = vec!["spreadsheet".into()];
    assert!(cat::catalog_search(String::new(), bad, 10).is_err());

    // Terms in use cannot be removed.
    assert_eq!(cat::catalog_glossary().expect("glossary")[0].used_by, 1);
    let e = cat::catalog_delete_term("customer".into()).expect_err("in use");
    assert!(e.to_string().contains("still used"), "{e}");

    // A connection is read only when open, and on request.
    let db = dir.path().join("shop.sqlite");
    {
        let c = rusqlite::Connection::open(&db).expect("sqlite");
        c.execute_batch(
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER, total REAL);
             CREATE VIEW big_orders AS SELECT * FROM orders WHERE total > 100;",
        )
        .expect("schema");
    }
    let shop = save_sqlite("Shop", &db);
    let e = failure(cat::catalog_scan_connection(shop.clone(), None, 100));
    assert!(e.to_string().contains("connect to Shop first"), "{e}");
    conns::connect(shop.clone(), None, false, "os".into()).expect("connect");
    let r = cat::catalog_scan_connection(shop.clone(), None, 100).expect("scan");
    assert_eq!(r.added, 2);
    let orders = "connection:Shop/main//orders".to_string();
    let a = cat::catalog_asset(orders.clone()).expect("asset");
    assert_eq!(a.kind.as_deref(), Some("db_table"));
    assert_eq!(a.location, "Shop · main");
    let mut f = no_filter();
    f.kinds = vec!["db_view".into()];
    assert_eq!(
        keys_of("", f),
        vec!["connection:Shop/main//big_orders".to_string()]
    );

    // The warehouse table changes: drift until reviewed.
    wh::warehouse_query(
        "sales".into(),
        "CREATE OR REPLACE TABLE main.customers AS SELECT 1 AS id, 'a@example.com' AS email; SELECT 1"
            .into(),
        1,
    )
    .expect("change");
    let r = cat::catalog_refresh().expect("refresh");
    assert_eq!(r.drifted, vec![table.clone()]);
    let a = cat::catalog_asset(table.clone()).expect("asset");
    assert_eq!(a.open_drift, 1);
    assert_eq!(
        a.drift[0].changes,
        vec!["phone removed (was VARCHAR)".to_string()]
    );
    let mut f = no_filter();
    f.drift_only = true;
    assert_eq!(keys_of("", f), vec![table.clone()]);
    let a = cat::catalog_review_drift(table.clone()).expect("review");
    assert_eq!(a.open_drift, 0);
    assert!(a.drift[0].reviewed_at.is_some());

    // A removed pipeline is missing, can be forgotten, and what was said
    // about it stays in the project.
    let pkey = format!("pipeline:{pid}");
    let mut note = empty_note();
    note.description = "Loads the nightly extract.".into();
    cat::catalog_save_annotation(pkey.clone(), note).expect("annotate");
    pipelines::delete_pipeline(pid.clone()).expect("delete pipeline");
    let r = cat::catalog_refresh().expect("refresh");
    assert_eq!(r.missing, vec![pkey.clone()]);
    cat::catalog_forget(pkey.clone()).expect("forget");
    let a = cat::catalog_asset(pkey.clone()).expect("still annotated");
    assert!(!a.seen_here);
    assert_eq!(a.annotation.description, "Loads the nightly extract.");
    let mut f = no_filter();
    f.hide_missing = true;
    assert!(!keys_of("", f).contains(&pkey));

    // Sources and when they were read.
    let sources: Vec<String> = cat::catalog_sources()
        .expect("sources")
        .into_iter()
        .map(|s| s.source)
        .collect();
    assert_eq!(
        sources,
        vec![
            "connection:Shop/main".to_string(),
            "project".to_string(),
            "warehouse:sales".to_string()
        ]
    );

    conns::disconnect(shop).expect("disconnect");
    projects::close_project().expect("close");
    assert!(cat::catalog_search(String::new(), no_filter(), 10).is_err());
}
