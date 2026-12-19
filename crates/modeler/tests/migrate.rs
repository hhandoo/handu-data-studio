//! Diff-to-ALTER against real databases: create a schema, reverse-engineer
//! it, edit the model, apply the migration plan step by step, reverse-engineer
//! again and check that a second diff finds nothing left to do.
//!
//! SQLite and DuckDB always run. PostgreSQL and MySQL/MariaDB run when
//! `HDS_TEST_PG` / `HDS_TEST_MYSQL` are set (format in
//! docs/development/testing.md), as for the connector tests.

use hds_connectors::{ConnectionConfig, Connector, Driver, Password, TlsMode, connect};
use hds_core::NetworkPolicy;
use hds_modeler::*;

fn server_config(var: &str, driver: Driver) -> Option<(ConnectionConfig, Password)> {
    let raw = std::env::var(var).ok()?;
    let mut c = ConnectionConfig::new(driver);
    let mut pw = String::new();
    for kv in raw.split_whitespace() {
        let (k, v) = kv.split_once('=')?;
        match k {
            "host" => c.host = v.into(),
            "port" => c.port = v.parse().ok()?,
            "user" => c.username = v.into(),
            "password" => pw = v.into(),
            "dbname" => c.database = v.into(),
            _ => {}
        }
    }
    c.tls.mode = TlsMode::Disable;
    Some((c, Password::new(pw)))
}

struct Target {
    conn: Box<dyn Connector>,
    database: String,
    schema: Option<String>,
}

fn run(t: &mut Target, sql: &str) {
    t.conn
        .execute_script(Some(&t.database), sql, 0)
        .unwrap_or_else(|e| panic!("{sql}\n{e}"));
}

fn reverse(t: &mut Target, tables: &[String]) -> DataModel {
    let r = reverse_engineer(
        t.conn.as_mut(),
        &t.database,
        t.schema.as_deref(),
        Some(tables),
        "m",
        "Migration",
    )
    .expect("reverse");
    assert!(
        r.unresolved_foreign_keys.is_empty(),
        "{:?}",
        r.unresolved_foreign_keys
    );
    r.model
}

fn entity_mut<'a>(m: &'a mut DataModel, name: &str) -> &'a mut Entity {
    m.entities.iter_mut().find(|e| e.name == name).expect(name)
}

/// The scenario shared by every engine. `alter_types` is false for SQLite,
/// which cannot change a column type without a rebuild.
fn scenario(t: &mut Target, prefix: &str, alter_types: bool) {
    // DuckDB foreign keys support neither CASCADE nor SET NULL.
    let duckdb = t.conn.driver() == Driver::DuckDb;
    let mysql = matches!(t.conn.driver(), Driver::MySql | Driver::MariaDb);
    let q = |n: &str| {
        if mysql {
            format!("`{prefix}{n}`")
        } else {
            format!("\"{prefix}{n}\"")
        }
    };
    let (customers, orders) = (q("customers"), q("orders"));
    for name in ["payments", "orders", "customers"] {
        run(t, &format!("DROP TABLE IF EXISTS {}", q(name)));
    }
    run(
        t,
        &format!(
            "CREATE TABLE {customers} (id INTEGER NOT NULL PRIMARY KEY, name VARCHAR(80), legacy VARCHAR(20))"
        ),
    );
    run(
        t,
        &format!(
            "CREATE TABLE {orders} (id INTEGER NOT NULL PRIMARY KEY, customer_id INTEGER, total DECIMAL(10,2), \
             CONSTRAINT {prefix}fk_orders_customers FOREIGN KEY (customer_id) REFERENCES {customers} (id))"
        ),
    );
    run(
        t,
        &format!("INSERT INTO {customers} (id, name, legacy) VALUES (1, 'Ada', 'x')"),
    );
    run(
        t,
        &format!("INSERT INTO {orders} (id, customer_id, total) VALUES (10, 1, 12.50)"),
    );

    let names: Vec<String> = ["customers", "orders", "payments"]
        .iter()
        .map(|n| format!("{prefix}{n}"))
        .collect();
    let live = reverse(t, &names);
    assert_eq!(live.entities.len(), 2);
    let first = diff(&live, &live, DiffOptions::default()).expect("valid");
    assert!(
        first.steps.is_empty(),
        "a fresh import needs no changes: {first:?}"
    );

    // Edit the model as a user would.
    let mut model = live.clone();
    let c = entity_mut(&mut model, &format!("{prefix}customers"));
    c.columns.retain(|col| col.name != "legacy");
    c.columns.push(Column::new("x1", "email", "varchar(200)"));
    let o = entity_mut(&mut model, &format!("{prefix}orders"));
    o.columns.push(Column {
        default_value: Some("'none'".into()),
        ..Column::new("x2", "note", "varchar(40)")
    });
    if alter_types {
        let total = o
            .columns
            .iter_mut()
            .find(|col| col.name == "total")
            .expect("total");
        total.data_type = "decimal(12,2)".into();
    }
    let order_id = o.id.clone();
    let order_pk = o
        .columns
        .iter()
        .find(|col| col.name == "id")
        .expect("id")
        .id
        .clone();
    let schema = o.schema.clone();
    model.entities.push(Entity {
        id: "pay".into(),
        name: format!("{prefix}payments"),
        schema,
        role: EntityRole::Fact,
        description: String::new(),
        columns: vec![
            Column {
                primary_key: true,
                nullable: false,
                ..Column::new("p1", "id", "integer")
            },
            Column::new("p2", "order_id", "integer"),
            Column {
                nullable: false,
                default_value: Some("0".into()),
                ..Column::new("p3", "amount", "decimal(10,2)")
            },
        ],
        position: Point::default(),
    });
    model.relationships.push(Relationship {
        id: "rp".into(),
        name: format!("{prefix}fk_payments_orders"),
        parent: order_id,
        child: "pay".into(),
        cardinality: Cardinality::OneToMany,
        columns: vec![ColumnPair {
            parent: order_pk,
            child: "p2".into(),
        }],
        on_delete: if duckdb {
            RefAction::NoAction
        } else {
            RefAction::Cascade
        },
    });

    let plan = diff(&model, &live, DiffOptions::default()).expect("valid");
    // Only expected engine limits are left for the user; on DuckDB that is the
    // referenced customers table, which it cannot alter.
    let expected_manual = |m: &[String]| {
        if duckdb {
            m.len() == 2 && m.iter().all(|x| x.contains("DuckDB cannot alter"))
        } else {
            m.is_empty()
        }
    };
    assert!(expected_manual(&plan.manual), "{:?}", plan.manual);
    assert_eq!(
        plan.has_destructive(),
        !duckdb,
        "dropping `legacy` is flagged"
    );
    for step in &plan.steps {
        run(t, &step.sql);
    }

    let after = reverse(t, &names);
    let again = diff(&model, &after, DiffOptions::default()).expect("valid");
    assert!(
        again.steps.is_empty(),
        "{}: still differs after applying:\n{}",
        t.conn.driver().label(),
        again.script()
    );
    assert!(expected_manual(&again.manual), "{:?}", again.manual);

    // The existing rows survived and the new column got its default.
    let out = t
        .conn
        .execute_script(
            Some(&t.database),
            &format!("SELECT note FROM {orders} WHERE id = 10"),
            10,
        )
        .expect("select");
    assert_eq!(out.result.rows.len(), 1);
    assert_eq!(out.result.rows[0][0].as_deref(), Some("none"));

    for name in ["payments", "orders", "customers"] {
        run(t, &format!("DROP TABLE IF EXISTS {}", q(name)));
    }
}

#[test]
fn sqlite_migration() {
    let dir = tempfile::tempdir().expect("tmp");
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    let path = dir.path().join("m.db");
    rusqlite::Connection::open(&path).expect("create");
    cfg.file_path = path.display().to_string();
    let conn = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
    let mut t = Target {
        conn,
        database: "main".into(),
        schema: None,
    };
    scenario(&mut t, "", false);
}

#[test]
fn duckdb_migration() {
    let dir = tempfile::tempdir().expect("tmp");
    let mut cfg = ConnectionConfig::new(Driver::DuckDb);
    let path = dir.path().join("mig.duckdb");
    duckdb::Connection::open(&path).expect("create");
    cfg.file_path = path.display().to_string();
    let conn = connect(&cfg, &Password::none(), &NetworkPolicy::default()).expect("open");
    let mut t = Target {
        conn,
        database: "mig".into(),
        schema: Some("main".into()),
    };
    scenario(&mut t, "", true);
}

#[test]
fn postgres_migration() {
    let Some((cfg, pw)) = server_config("HDS_TEST_PG", Driver::Postgres) else {
        eprintln!("HDS_TEST_PG not set; skipped");
        return;
    };
    let conn = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
    let mut t = Target {
        conn,
        database: cfg.database.clone(),
        schema: Some("public".into()),
    };
    scenario(&mut t, &format!("mig{}_", std::process::id()), true);
}

#[test]
fn mysql_migration() {
    let Some((cfg, pw)) = server_config("HDS_TEST_MYSQL", Driver::MySql) else {
        eprintln!("HDS_TEST_MYSQL not set; skipped");
        return;
    };
    let conn = connect(&cfg, &pw, &NetworkPolicy::default()).expect("connect");
    let mut t = Target {
        conn,
        database: cfg.database.clone(),
        schema: None,
    };
    scenario(&mut t, &format!("mig{}_", std::process::id()), true);
}
