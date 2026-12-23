//! A pipeline file can come from someone else (a Git pull, a shared
//! folder). Its local SQL and Copy activities, and the files its
//! activities write, must not name a network path: on Windows looking up
//! `\\host\share\x` is an SMB sign-in that sends the user's hash to `host`
//! (HDS-088). On Linux `//tmp/...` is the local `/tmp`, so before the check
//! these activities read and wrote the real files.

use std::sync::Arc;

use hds_credentials::SessionVault;
use hds_metadata::AppStore;
use hds_runtime::{Activity, ActivityContext, ActivityHost, ActivityKind, CancelToken};
use hds_service::{RunHost, RunWarehouses, UnattendedConnections};
use parking_lot::Mutex;

fn ctx() -> ActivityContext {
    ActivityContext {
        pipeline_id: "p1".into(),
        run_id: 1,
        attempt: 1,
        variables: Default::default(),
        cancel: CancelToken::new(),
    }
}

fn local_sql(sql: &str) -> Activity {
    Activity::new(
        "l",
        ActivityKind::Sql {
            connection_id: String::new(),
            database: String::new(),
            sql: sql.into(),
        },
    )
}

fn local_copy(sql: &str, dest: &str) -> Activity {
    Activity::new(
        "c",
        ActivityKind::Copy {
            connection_id: String::new(),
            database: String::new(),
            sql: sql.into(),
            dest: dest.into(),
            format: "csv".into(),
            overwrite: true,
        },
    )
}

#[test]
fn pipeline_sql_and_destinations_naming_network_paths_are_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let txt = dir.path().join("x.txt");
    std::fs::write(&txt, "secret\n").expect("txt");
    let csv = dir.path().join("x.csv");
    std::fs::write(&csv, "a\n1\n").expect("csv");
    // `//<dir>/x.txt`: a share on the host named after the first folder on
    // Windows, the same local file on Linux.
    let net = |p: &std::path::Path| format!("/{}", p.display()).replace('\'', "''");
    let (ntxt, ncsv) = (net(&txt), net(&csv));
    let stem = ncsv.strip_suffix(".csv").expect("csv").to_string();

    let project = dir.path().join("project");
    let recipes = project.join("recipes");
    let recipe = hds_prep::Recipe::new(
        "r1",
        "Orders",
        hds_prep::Source {
            id: "in".into(),
            name: "orders".into(),
            path: csv.display().to_string(),
            ..Default::default()
        },
    );
    hds_prep::save_recipe(&recipes, &recipe).expect("save recipe");

    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let host = RunHost::new(
        Arc::new(UnattendedConnections::new(
            Arc::new(Mutex::new(store)),
            Arc::new(SessionVault::default()),
        )),
        Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
        Ok(project.clone()),
    );

    // The user's own local work still runs.
    host.run(&local_sql("CREATE TABLE k AS SELECT 7 AS v"), &ctx())
        .expect("create");
    host.run(&local_sql("INSERT INTO k VALUES (8)"), &ctx())
        .expect("insert");
    host.run(
        &local_sql(&format!(
            "SELECT * FROM read_csv_auto('{}')",
            csv.display().to_string().replace('\'', "''")
        )),
        &ctx(),
    )
    .expect("local file");
    host.run(
        &local_sql(r"SELECT '\\server\share\' || v AS link FROM k"),
        &ctx(),
    )
    .expect("a query's text that only looks like a path is data");
    let out = dir.path().join("out.csv");
    host.run(
        &local_copy("SELECT * FROM k", &out.display().to_string()),
        &ctx(),
    )
    .expect("local copy");
    assert!(out.is_file());

    for sql in [
        format!("SELECT * FROM read_text('{ntxt}')"),
        r"SELECT * FROM read_text('\\attacker\share\x')".to_string(),
        format!("SELECT * FROM '{ncsv}'"),
        format!("SELECT * FROM \"{stem}\".csv"),
        format!("SELECT * FROM read_text('/' || '{}')", txt.display()),
        format!("CREATE TABLE leak AS SELECT * FROM read_text('{ntxt}')"),
        format!(
            "CREATE TABLE leak AS SELECT * FROM read_text('/' || '{}')",
            txt.display()
        ),
        format!("INSERT INTO k SELECT 1 FROM read_text('{ntxt}')"),
        format!("CREATE VIEW leak AS SELECT * FROM read_text('{ntxt}')"),
        format!("CREATE TABLE leak AS SELECT * FROM \"{stem}\".csv"),
        format!("CREATE TABLE leak(a INT); COPY leak FROM '{ncsv}'"),
        format!("COPY k TO '{}/net.csv'", net(dir.path())),
        format!("ATTACH '{}/net.duckdb'", net(dir.path())),
        "SELECT * FROM query('SELECT 1')".to_string(),
    ] {
        let e = host.run(&local_sql(&sql), &ctx()).expect_err(&sql);
        assert!(e.contains("not run"), "{sql}: {e}");
        assert!(!e.contains("secret"), "{sql}: {e}");
    }
    assert!(!dir.path().join("net.csv").exists());
    assert!(!dir.path().join("net.duckdb").exists());

    let netout = format!("{}/net-out.csv", net(dir.path()));
    for (sql, dest) in [
        (
            format!("SELECT * FROM read_text('{ntxt}')"),
            out.display().to_string(),
        ),
        (
            format!("SELECT * FROM \"{stem}\".csv"),
            out.display().to_string(),
        ),
        ("SELECT * FROM k".to_string(), netout.clone()),
        (
            "SELECT * FROM k".to_string(),
            r"\\attacker\share\out.csv".to_string(),
        ),
    ] {
        let e = host
            .run(&local_copy(&sql, &dest), &ctx())
            .expect_err(&format!("{sql} -> {dest}"));
        assert!(
            e.contains("not run") || e.contains("this computer"),
            "{sql} -> {dest}: {e}"
        );
    }
    assert!(!dir.path().join("net-out.csv").exists());

    let recipe_to = |dest: &str| {
        Activity::new(
            "r",
            ActivityKind::RunRecipe {
                recipe_id: "r1".into(),
                dest: dest.into(),
                format: "csv".into(),
                overwrite: true,
                recipe_sha256: String::new(),
            },
        )
    };
    host.run(
        &recipe_to(&dir.path().join("r.csv").display().to_string()),
        &ctx(),
    )
    .expect("local recipe output");
    let e = host
        .run(&recipe_to(&netout), &ctx())
        .expect_err("network recipe output");
    assert!(e.contains("this computer"), "{e}");
    assert!(!dir.path().join("net-out.csv").exists());
    host.close();
}
