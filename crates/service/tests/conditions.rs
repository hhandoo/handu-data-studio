//! SQL-condition triggers checked on a real SQLite connection (ADR-0043).

use std::path::Path;
use std::sync::Arc;

use hds_connectors::{ConnectionConfig, Driver, Password};
use hds_core::network::{NetworkPolicy, NetworkSettings};
use hds_runtime::{ConditionProbe, condition_holds};
use hds_service::{ConnWork, Connections, SqlConditions};
use serde_json::Value;

/// One SQLite connection, opened for each use.
struct OneSqlite {
    cfg: ConnectionConfig,
}

impl Connections for OneSqlite {
    fn with_conn(&self, id: &str, work: &mut ConnWork<'_>) -> Result<Value, String> {
        if id != "shop" {
            return Err(format!("connection {id} is not open"));
        }
        let policy = NetworkPolicy::new(NetworkSettings::default());
        let mut conn = hds_connectors::connect(&self.cfg, &Password::none(), &policy)
            .map_err(|e| e.to_string())?;
        work(conn.as_mut(), &self.cfg).map_err(|e| e.to_string())
    }
    fn cancel(&self, _id: &str) {}
    fn id_named(&self, name: &str) -> Result<String, String> {
        Err(format!("no connection {name} in this test"))
    }
}

#[test]
fn conditions_read_one_value_and_refuse_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("shop.sqlite");
    let raw = rusqlite::Connection::open(&db).expect("sqlite");
    raw.execute_batch(
        "CREATE TABLE orders(id INTEGER, state TEXT);
         INSERT INTO orders VALUES (1, 'new'), (2, 'new'), (3, 'paid');",
    )
    .expect("fixture");
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let probe = SqlConditions::new(Arc::new(OneSqlite { cfg }));
    let here = Path::new("/");

    // The first column of the first row; a trailing semicolon is allowed.
    let v = probe
        .first_value(
            here,
            "shop",
            "",
            "SELECT count(*) FROM orders WHERE state = 'new';",
        )
        .expect("checked");
    assert_eq!(v.as_deref(), Some("2"));
    assert!(condition_holds(v.as_deref()));

    // No row reads as not holding; NULL likewise.
    let none = probe
        .first_value(
            here,
            "shop",
            "",
            "SELECT id FROM orders WHERE state = 'gone'",
        )
        .expect("checked");
    assert_eq!(none, None);
    assert!(!condition_holds(none.as_deref()));
    let zero = probe
        .first_value(
            here,
            "shop",
            "",
            "SELECT count(*) FROM orders WHERE state = 'gone'",
        )
        .expect("checked");
    assert!(!condition_holds(zero.as_deref()));

    // A trailing comment cannot swallow the row limit.
    let v = probe
        .first_value(
            here,
            "shop",
            "",
            "SELECT state FROM orders ORDER BY id -- newest first",
        )
        .expect("checked");
    assert_eq!(v.as_deref(), Some("new"));

    // Anything that is not one query that reads is refused before it runs.
    for bad in [
        "DELETE FROM orders",
        "SELECT 1; DELETE FROM orders",
        "UPDATE orders SET state = 'x'",
    ] {
        let e = probe.first_value(here, "shop", "", bad).expect_err(bad);
        assert!(e.contains("refused"), "{bad}: {e}");
        assert!(probe.check_query("shop", bad).is_err(), "{bad}");
    }
    let left: i64 = raw
        .query_row("SELECT count(*) FROM orders", [], |r| r.get(0))
        .expect("count");
    assert_eq!(left, 3, "nothing was changed");

    // Saving checks the query when the connection can be reached, and
    // leaves it to the first check otherwise.
    assert_eq!(probe.check_query("shop", "SELECT 1"), Ok(true));
    assert_eq!(
        probe.check_query("elsewhere", "DELETE FROM orders"),
        Ok(false)
    );
    let e = probe
        .first_value(here, "elsewhere", "", "SELECT 1")
        .expect_err("not open");
    assert!(e.contains("could not be checked"), "{e}");
}
