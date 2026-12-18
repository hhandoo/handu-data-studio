//! Reverse-engineer a SQLite schema, edit the model, generate DDL, apply it
//! to an empty database, reverse-engineer that, and compare.

use hds_connectors::{ConnectionConfig, Connector, Driver, Password, connect};
use hds_core::NetworkPolicy;
use hds_modeler::*;

fn open(path: &std::path::Path) -> Box<dyn Connector> {
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = path.display().to_string();
    connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open")
}

/// Column name, type, nullable, primary key.
type ColumnShape = (String, String, bool, bool);

/// Column shapes per table, sorted by table name.
fn shape(m: &DataModel) -> Vec<(String, Vec<ColumnShape>)> {
    let mut v: Vec<_> = m
        .entities
        .iter()
        .map(|e| {
            (
                e.name.clone(),
                e.columns
                    .iter()
                    .map(|c| {
                        (
                            c.name.clone(),
                            c.data_type.to_uppercase(),
                            c.nullable,
                            c.primary_key,
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    v.sort();
    v
}

/// (parent, child, child columns, cardinality), sorted.
fn links(m: &DataModel) -> Vec<(String, String, Vec<String>, Cardinality)> {
    let name = |id: &str| m.entity(id).expect("entity").name.clone();
    let mut v: Vec<_> = m
        .relationships
        .iter()
        .map(|r| {
            let child = m.entity(&r.child).expect("child");
            let cols = r
                .columns
                .iter()
                .map(|p| child.column(&p.child).expect("col").name.clone())
                .collect();
            (name(&r.parent), name(&r.child), cols, r.cardinality)
        })
        .collect();
    v.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    v
}

#[test]
fn sqlite_round_trip() {
    let dir = tempfile::tempdir().expect("tmp");
    let source = dir.path().join("source.db");
    rusqlite::Connection::open(&source)
        .expect("create")
        .execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, name TEXT);
             CREATE TABLE profiles (customer_id INTEGER PRIMARY KEY REFERENCES customers(id) ON DELETE CASCADE, bio TEXT);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL REFERENCES customers, total NUMERIC(10,2));
             CREATE TABLE products (sku TEXT PRIMARY KEY, title TEXT NOT NULL);
             CREATE TABLE order_lines (order_id INTEGER REFERENCES orders(id), sku TEXT REFERENCES products(sku), qty INTEGER NOT NULL DEFAULT 1,
                                       PRIMARY KEY (order_id, sku));",
        )
        .expect("schema");

    let mut conn = open(&source);
    let first =
        reverse_engineer(conn.as_mut(), "main", None, None, "shop", "Shop").expect("reverse");
    assert_eq!(first.truncated, 0);
    assert!(
        first.unresolved_foreign_keys.is_empty(),
        "{:?}",
        first.unresolved_foreign_keys
    );
    let mut model = first.model;
    assert_eq!(model.entities.len(), 5);
    let l = links(&model);
    assert_eq!(l.len(), 4, "{l:?}");
    assert!(l.contains(&(
        "customers".into(),
        "profiles".into(),
        vec!["customer_id".into()],
        Cardinality::OneToOne
    )));
    assert!(l.contains(&(
        "customers".into(),
        "orders".into(),
        vec!["customer_id".into()],
        Cardinality::OneToMany
    )));
    let profile_rel = model
        .relationships
        .iter()
        .find(|r| model.entity(&r.child).expect("c").name == "profiles")
        .expect("rel");
    assert_eq!(
        profile_rel.on_delete,
        RefAction::Cascade,
        "ON DELETE is read from the table SQL"
    );

    // Edit: add a table and a relationship, as a user would on the canvas.
    let review_id = model.fresh_id("e");
    model.entities.push(Entity {
        id: review_id.clone(),
        name: "reviews".into(),
        schema: None,
        role: EntityRole::Fact,
        description: String::new(),
        columns: vec![
            Column {
                primary_key: true,
                nullable: false,
                ..Column::new("rv1", "id", "integer")
            },
            Column::new("rv2", "sku", "text"),
            Column::new("rv3", "stars", "integer"),
        ],
        position: Point::default(),
    });
    let suggestions = suggest_relationships(&model);
    let s = suggestions
        .iter()
        .find(|s| s.child == review_id)
        .expect("reviews.sku is suggested");
    let rid = model.fresh_id("r");
    model.relationships.push(Relationship {
        id: rid,
        name: String::new(),
        parent: s.parent.clone(),
        child: s.child.clone(),
        cardinality: s.cardinality,
        columns: vec![ColumnPair {
            parent: s.parent_column.clone(),
            child: s.child_column.clone(),
        }],
        on_delete: RefAction::NoAction,
    });
    assert!(
        validate(&model)
            .iter()
            .all(|i| i.severity == Severity::Warning),
        "{:?}",
        validate(&model)
    );

    let ddl = generate_ddl(&model).expect("ddl");
    let target = dir.path().join("target.db");
    rusqlite::Connection::open(&target).expect("create");
    let mut out = open(&target);
    out.execute_script(None, &ddl, 0).expect("apply DDL");

    let second =
        reverse_engineer(out.as_mut(), "main", None, None, "shop", "Shop").expect("reverse again");
    assert_eq!(shape(&second.model), shape(&model));
    assert_eq!(links(&second.model), links(&model));
}
