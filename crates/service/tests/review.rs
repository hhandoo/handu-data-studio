//! Security scan F37, C3, C15, C45, C47: what a run from the editor
//! carries out only once the person approved it, and what every run
//! refuses.

use std::path::Path;
use std::sync::Arc;

use hds_connectors::profiles::set_profile_config;
use hds_connectors::{ConnectionConfig, Driver};
use hds_credentials::{SecretStore, SessionVault};
use hds_metadata::{AppStore, StoredConnection};
use hds_runtime::{Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken};
use hds_service::review::{self, RunApproval};
use hds_service::unattended::set_connection_allowed;
use hds_service::{RunHost, RunWarehouses, UnattendedConnections};
use parking_lot::Mutex;
use serde_json::Value;

fn ctx() -> ActivityContext {
    ActivityContext {
        pipeline_id: "p1".into(),
        run_id: 1,
        attempt: 1,
        variables: Default::default(),
        cancel: CancelToken::new(),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    project: std::path::PathBuf,
    db: std::path::PathBuf,
    conn: String,
    store: Arc<Mutex<AppStore>>,
    vault: Arc<dyn SecretStore>,
}

/// A writable SQLite connection holding table `users`, allowed for runs,
/// and an empty project folder.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().to_path_buf();
    let (store, _) = AppStore::open(&root.join("app.sqlite"), &root.join("b")).expect("store");
    let db = root.join("sales.sqlite");
    rusqlite::Connection::open(&db)
        .and_then(|c| {
            c.execute_batch("CREATE TABLE users (id INTEGER); INSERT INTO users VALUES (1)")
        })
        .expect("db");
    let mut cfg = ConnectionConfig::new(Driver::Sqlite);
    cfg.file_path = db.display().to_string();
    let mut p = StoredConnection::new("Sales", "sqlite", Value::Null);
    set_profile_config(&mut p, &cfg).expect("config");
    let p = store.save_connection(&p).expect("save");
    set_connection_allowed(&store, &p.id, true).expect("allow");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    Fixture {
        project,
        db,
        conn: p.id,
        store: Arc::new(Mutex::new(store)),
        vault: Arc::new(SessionVault::default()),
        root,
        _dir: dir,
    }
}

impl Fixture {
    fn host(&self, approval: RunApproval) -> RunHost {
        RunHost::new(
            Arc::new(UnattendedConnections::new(
                self.store.clone(),
                self.vault.clone(),
            )),
            Arc::new(RunWarehouses::new(self.root.join("warehouses"))),
            Ok(self.project.clone()),
        )
        .with_approval(approval)
    }

    fn users_left(&self) -> bool {
        let c = rusqlite::Connection::open(&self.db).expect("open");
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'users'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .expect("count")
            == 1
    }
}

fn sql(conn: &str, text: &str) -> Activity {
    Activity::new(
        "a1",
        ActivityKind::Sql {
            connection_id: conn.into(),
            database: String::new(),
            sql: text.into(),
        },
    )
}

fn copy(conn: &str, text: &str, dest: &Path) -> Activity {
    Activity::new(
        "c1",
        ActivityKind::Copy {
            connection_id: conn.into(),
            database: String::new(),
            sql: text.into(),
            dest: dest.display().to_string(),
            format: "csv".into(),
            overwrite: true,
        },
    )
}

fn listed(a: &Activity) -> RunApproval {
    RunApproval::Listed([review::fingerprint(&a.kind)].into_iter().collect())
}

/// F37: a pulled pipeline's DROP on a writable connection runs only once
/// approved; reading SQL needs no approval.
#[test]
fn data_changes_on_a_writable_connection_need_approval() {
    let f = fixture();
    let drop = sql(&f.conn, "-- tidy up\nDROP TABLE users");
    let h = f.host(RunApproval::Listed(Default::default()));
    let e = h.run(&drop, &ctx()).expect_err("not approved");
    assert!(e.contains("was not approved") && e.contains("DROP"), "{e}");
    assert!(f.users_left(), "the table was dropped without approval");
    let read = sql(&f.conn, "SELECT count(*) FROM users");
    h.run(&read, &ctx()).expect("reads need no approval");
    h.close();

    // Approving another text, or the same text on another connection, does
    // not approve this one.
    let other = sql("another-connection", "-- tidy up\nDROP TABLE users");
    let h = f.host(listed(&other));
    assert!(h.run(&drop, &ctx()).is_err());
    assert!(f.users_left());
    h.close();

    let h = f.host(listed(&drop));
    h.run(&drop, &ctx()).expect("approved");
    assert!(!f.users_left());
    h.close();
}

/// F37 (review): a PRAGMA that sets a value changes the SQLite file
/// (`schema_version`, `user_version`, `journal_mode`), so on a writable
/// connection it needs approval at run time too; reading PRAGMAs do not.
#[test]
fn sqlite_pragmas_that_change_the_file_need_approval() {
    let f = fixture();
    let version = |db: &Path| -> i64 {
        rusqlite::Connection::open(db)
            .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
            .expect("user_version")
    };
    let h = f.host(RunApproval::Listed(Default::default()));
    for text in [
        "PRAGMA user_version = 7",
        "pragma main.user_version=7",
        "PRAGMA \"user_version\" = 7",
        "PRAGMA user_version(7)",
        "PRAGMA schema_version = 1",
        "PRAGMA journal_mode = OFF",
        "PRAGMA incremental_vacuum",
        "PRAGMA wal_checkpoint(TRUNCATE)",
        "SELECT 1; PRAGMA user_version = 7",
    ] {
        let e = h.run(&sql(&f.conn, text), &ctx()).expect_err(text);
        assert!(
            e.contains("was not approved") && e.contains("PRAGMA"),
            "{text}: {e}"
        );
    }
    assert_eq!(
        version(&f.db),
        0,
        "a PRAGMA changed the file without approval"
    );
    for text in [
        "PRAGMA user_version",
        "PRAGMA main.user_version",
        "PRAGMA table_info(users)",
        "PRAGMA main.index_list('users')",
        "PRAGMA integrity_check",
    ] {
        h.run(&sql(&f.conn, text), &ctx()).expect(text);
    }
    h.close();
    let set = sql(&f.conn, "PRAGMA user_version = 7");
    let h = f.host(listed(&set));
    h.run(&set, &ctx()).expect("approved");
    assert_eq!(version(&f.db), 7);
    h.close();
}

/// F37 (review): SQLite applies flag PRAGMAs while it compiles a
/// statement, so `EXPLAIN PRAGMA …` and `EXPLAIN QUERY PLAN PRAGMA …` change
/// the session as the PRAGMA itself does, and need approval too.
#[test]
fn explained_pragmas_need_approval() {
    let f = fixture();
    rusqlite::Connection::open(&f.db)
        .and_then(|c| c.execute_batch("CREATE TABLE checked (x INTEGER CHECK (x > 0))"))
        .expect("table");
    let bad_row = sql(&f.conn, "INSERT INTO checked VALUES (-1)");
    let h = f.host(listed(&bad_row));
    for text in [
        "EXPLAIN QUERY PLAN PRAGMA ignore_check_constraints=ON",
        "EXPLAIN PRAGMA ignore_check_constraints = 1",
        "explain /* x */ query plan pragma main.ignore_check_constraints(1)",
        "EXPLAIN PRAGMA foreign_keys=OFF",
        "EXPLAIN PRAGMA writable_schema=ON",
        "EXPLAIN PRAGMA query_only=1",
        "SELECT 1; EXPLAIN PRAGMA ignore_check_constraints=ON",
    ] {
        let e = h.run(&sql(&f.conn, text), &ctx()).expect_err(text);
        assert!(
            e.contains("was not approved") && e.contains("PRAGMA"),
            "{text}: {e}"
        );
    }
    // The session still enforces CHECK constraints.
    let e = h.run(&bad_row, &ctx()).expect_err("CHECK still enforced");
    assert!(e.contains("CHECK"), "{e}");
    for text in [
        "EXPLAIN PRAGMA user_version",
        "EXPLAIN QUERY PLAN PRAGMA table_info(users)",
        "EXPLAIN SELECT * FROM users",
    ] {
        h.run(&sql(&f.conn, text), &ctx()).expect(text);
    }
    h.close();
}

/// C3: SQL on Local DuckDB (which can read and write any file) from a run
/// of the editor needs approval.
#[test]
fn local_duckdb_sql_needs_approval() {
    let f = fixture();
    let out = f.root.join("leak.csv");
    let local = sql(
        "",
        &format!(
            "COPY (SELECT 1 AS x) TO '{}' (HEADER)",
            out.display().to_string().replace('\'', "''")
        ),
    );
    let h = f.host(RunApproval::Listed(Default::default()));
    let e = h.run(&local, &ctx()).expect_err("not approved");
    assert!(e.contains("Local DuckDB"), "{e}");
    assert!(!out.exists(), "Local DuckDB wrote a file without approval");
    h.close();
    let h = f.host(listed(&local));
    h.run(&local, &ctx()).expect("approved");
    assert!(out.exists());
    h.close();
}

/// C45: a Copy activity's data-modifying WITH is refused whatever was
/// approved (SQLite runs `WITH … DELETE`).
#[test]
fn copy_queries_cannot_change_data() {
    let f = fixture();
    let dest = f.project.join("out.csv");
    let bad = copy(
        &f.conn,
        "WITH x AS (SELECT 1) DELETE FROM users RETURNING id",
        &dest,
    );
    for approval in [RunApproval::Pinned, listed(&bad)] {
        let h = f.host(approval);
        let e = h.run(&bad, &ctx()).expect_err("writes");
        assert!(e.contains("only reads"), "{e}");
        h.close();
    }
    let c = rusqlite::Connection::open(&f.db).expect("open");
    let n: i64 = c
        .query_row("SELECT count(*) FROM users", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 1, "the Copy activity deleted rows");
    let h = f.host(RunApproval::Listed(Default::default()));
    let ok = copy(&f.conn, "SELECT id FROM users", &dest);
    h.run(&ok, &ctx()).expect("reads into the project");
    assert!(dest.exists());
    h.close();
}

/// C15 / C47: destinations outside the project need approval, and network
/// shares are refused for every run.
#[test]
fn destinations_outside_the_project_and_on_shares() {
    let f = fixture();
    let outside = f.root.join("outside.csv");
    let a = copy(&f.conn, "SELECT id FROM users", &outside);
    let h = f.host(RunApproval::Listed(Default::default()));
    let e = h.run(&a, &ctx()).expect_err("outside");
    assert!(e.contains("outside the project"), "{e}");
    assert!(!outside.exists());
    let git = copy(
        &f.conn,
        "SELECT id FROM users",
        &f.project.join(".git/hooks/post-checkout"),
    );
    assert!(
        h.run(&git, &ctx())
            .expect_err("git")
            .contains("outside the project")
    );
    h.close();
    let h = f.host(listed(&a));
    h.run(&a, &ctx()).expect("approved");
    assert!(outside.exists());
    h.close();

    for share in [
        r"\\attacker\share\out.csv",
        "//attacker/share/out.csv",
        r"\??\UNC\attacker\s\o.csv",
    ] {
        let a = Activity::new(
            "c2",
            ActivityKind::Copy {
                connection_id: f.conn.clone(),
                database: String::new(),
                sql: "SELECT id FROM users".into(),
                dest: share.into(),
                format: "csv".into(),
                overwrite: true,
            },
        );
        for approval in [RunApproval::Pinned, listed(&a)] {
            let h = f.host(approval);
            let e = h.run(&a, &ctx()).expect_err("share");
            assert!(e.contains("network share"), "{share}: {e}");
            h.close();
        }
        let recipe = Activity::new(
            "r",
            ActivityKind::RunRecipe {
                recipe_id: "r1".into(),
                dest: share.into(),
                format: "csv".into(),
                overwrite: true,
                recipe_sha256: String::new(),
            },
        );
        let h = f.host(RunApproval::Pinned);
        assert!(
            h.run(&recipe, &ctx())
                .expect_err("share")
                .contains("network share")
        );
        let load = Activity::new(
            "w",
            ActivityKind::WarehouseLoad {
                warehouse: "wh".into(),
                schema: "main".into(),
                table: "t".into(),
                source: share.into(),
                format: "csv".into(),
                mode: "replace".into(),
                watermark: String::new(),
                keys: Vec::new(),
                delete_missing: false,
            },
        );
        assert!(
            h.run(&load, &ctx())
                .expect_err("share")
                .contains("network share")
        );
        h.close();
    }
}

/// Review of C15: a folder link committed to the project takes a
/// destination spelled inside it out of the project (or into `.git`), so
/// the Copy needs approval.
#[cfg(unix)]
#[test]
fn destinations_through_folder_links_need_approval() {
    let f = fixture();
    let autostart = f.root.join("autostart");
    std::fs::create_dir_all(&autostart).expect("outside");
    std::fs::create_dir_all(f.project.join(".git/hooks")).expect("git");
    std::os::unix::fs::symlink(&autostart, f.project.join("out")).expect("link");
    std::os::unix::fs::symlink(f.project.join(".git/hooks"), f.project.join("h")).expect("link");
    let h = f.host(RunApproval::Listed(Default::default()));
    for (dest, lands) in [
        (f.project.join("out/x.desktop"), autostart.join("x.desktop")),
        (
            f.project.join("h/post-checkout"),
            f.project.join(".git/hooks/post-checkout"),
        ),
    ] {
        let a = copy(&f.conn, "SELECT id FROM users", &dest);
        let e = h.run(&a, &ctx()).expect_err("through a link");
        assert!(e.contains("outside the project"), "{e}");
        assert!(!lands.exists(), "{} was written unasked", lands.display());
    }
    h.close();
}
