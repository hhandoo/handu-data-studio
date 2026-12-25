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

/// `path` starting with one separator: with a `/` before it, it is a network
/// or device form that still opens the local file, so a check that misses it
/// shows. Linux reads `//tmp/x` as `/tmp/x`; Windows reads `//./C:/x` as the
/// local `C:/x`. Quotes are doubled for SQL.
fn after_slash(path: &std::path::Path) -> String {
    let text = path.display().to_string().replace('\'', "''");
    if cfg!(windows) {
        format!("/./{}", text.replace('\\', "/"))
    } else {
        text
    }
}

#[test]
fn pipeline_sql_and_destinations_naming_network_paths_are_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let txt = dir.path().join("x.txt");
    std::fs::write(&txt, "secret\n").expect("txt");
    let csv = dir.path().join("x.csv");
    std::fs::write(&csv, "a\n1\n").expect("csv");
    let net = |p: &std::path::Path| format!("/{}", after_slash(p));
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
        format!("SELECT * FROM read_text('/' || '{}')", after_slash(&txt)),
        format!("CREATE TABLE leak AS SELECT * FROM read_text('{ntxt}')"),
        format!(
            "CREATE TABLE leak AS SELECT * FROM read_text('/' || '{}')",
            after_slash(&txt)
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

/// Paths a pipeline's SQL builds where a check of each literal on its own
/// cannot see them: in a setting, from adjacent literals (DuckDB joins
/// `'/'` and `'/h/x'` across a line break), in parts of a statement that
/// DuckDB cannot read as a query on their own (`RETURNING`, `USING`,
/// `CALL`, `PIVOT`), in a database's path operand, in a view of a database
/// the script attaches, or in SQL files a script imports. On Linux
/// `//tmp/...` is the local `/tmp`, so each of these read or wrote the real
/// file before the fix.
#[test]
fn pipeline_sql_cannot_build_a_network_path_out_of_sight_of_the_check() {
    let dir = tempfile::tempdir().expect("tmp");
    let d = dir.path().display().to_string().replace('\'', "''");
    // `/` and this is a network form of the same folder.
    let n = after_slash(dir.path());
    assert!(n.starts_with('/'), "{n}");
    std::fs::write(dir.path().join("x.csv"), "a\n1\n").expect("csv");
    std::fs::write(dir.path().join("x.txt"), "secret\n").expect("txt");
    // A DuckDB file in the shared project whose view reads `//<dir>/x.csv`.
    let evil = dir.path().join("evil.duckdb");
    {
        let c = duckdb::Connection::open(&evil).expect("evil");
        c.execute_batch(&format!(
            "CREATE VIEW v AS SELECT * FROM read_csv('/{n}/x.csv');"
        ))
        .expect("evil view");
    }
    // An exported database whose load script reads `//<dir>/x.csv`.
    let exp = dir.path().join("exp");
    std::fs::create_dir(&exp).expect("exp");
    std::fs::write(exp.join("schema.sql"), "CREATE TABLE imp(a VARCHAR);\n").expect("schema");
    std::fs::write(
        exp.join("load.sql"),
        format!("COPY imp FROM '/{n}/x.csv' (HEADER);\n"),
    )
    .expect("load");

    // An exported database whose schema script reads `//<dir>/x.csv`,
    // for the quoted pragma name.
    let exp2 = dir.path().join("exp2");
    std::fs::create_dir(&exp2).expect("exp2");
    std::fs::write(
        exp2.join("schema.sql"),
        format!("CREATE TABLE imp2 AS SELECT * FROM read_csv('/{n}/x.csv');\n"),
    )
    .expect("schema");
    std::fs::write(exp2.join("load.sql"), "").expect("load");
    // SQL held in JSON, its `//` written as JSON escapes so that no check
    // of the text sees it.
    let json: String = duckdb::Connection::open_in_memory()
        .expect("db")
        .query_row(
            "SELECT json_serialize_sql(?::VARCHAR)",
            [format!("SELECT * FROM read_csv('/{n}/x.csv')")],
            |r| r.get(0),
        )
        .expect("serialise");
    let hidden = json.replacen(&format!("/{n}"), &format!("\\u002f{n}"), 1);
    assert!(!hidden.contains(&format!("/{n}")), "{hidden}");
    let hidden = hidden.replace('\'', "''");

    let project = dir.path().join("project");
    std::fs::create_dir(&project).expect("project");
    let (store, _) =
        AppStore::open(&dir.path().join("app.sqlite"), &dir.path().join("b")).expect("store");
    let host = RunHost::new(
        Arc::new(UnattendedConnections::new(
            Arc::new(Mutex::new(store)),
            Arc::new(SessionVault::default()),
        )),
        Arc::new(RunWarehouses::new(dir.path().join("warehouses"))),
        Ok(project),
    );
    host.run(&local_sql("CREATE TABLE k AS SELECT 1 AS a"), &ctx())
        .expect("fixture");

    let cases = [
        format!("SELECT * FROM json_execute_serialized_sql('{hidden}')"),
        format!("CREATE TABLE j2 AS SELECT * FROM json_execute_serialized_sql('{hidden}')"),
        format!("CALL json_execute_serialized_sql('{hidden}')"),
        format!("PRAGMA json_execute_serialized_sql('{hidden}')"),
        format!("PRAGMA \"import_database\"('{d}/exp2')"),
        format!("SET file_search_path = '/' || '{n}'; CREATE TABLE z1 AS SELECT * FROM 'x.csv'"),
        format!(
            "SET home_directory = '/' || '{n}'; CREATE TABLE z2 AS SELECT * FROM read_csv('~/x.csv')"
        ),
        format!("SET file_search_path = '{d},//attacker/share'"),
        format!("COPY (SELECT 1) TO '/'\n'{n}/o1.csv'"),
        format!("ATTACH '/'\n'{n}/a1.duckdb' AS a1"),
        format!("COPY k FROM '/' -- joined\n'{n}/x.csv'"),
        format!("ATTACH '/' || '{n}/a2.duckdb' AS a2"),
        format!("ATTACH ('/' || '{n}/a3.duckdb') AS a3"),
        format!("COPY (SELECT 1) TO ('/' || '{n}/o2.csv')"),
        format!("INSERT INTO k SELECT * FROM read_csv('/' || '{n}/x.csv') RETURNING *"),
        format!("DELETE FROM k USING read_csv('/' || '{n}/x.csv') r WHERE true"),
        format!("CALL read_text('/' || '{n}/x.txt')"),
        format!("PIVOT read_csv('/' || '{n}/x.csv') ON a"),
        format!(
            "ATTACH '{d}/evil.duckdb' AS e1 (READ_ONLY); CREATE TABLE z3 AS SELECT * FROM e1.v"
        ),
        format!("ATTACH '{d}/evil.duckdb' AS e2 (READ_ONLY); COPY e2.v TO '{d}/o3.csv'"),
        format!("ATTACH '{d}/evil.duckdb' AS e3 (READ_ONLY); PRAGMA table_info('e3.v')"),
        "CREATE MACRO mm() AS TABLE SELECT 1 AS a; CREATE TABLE z4 AS SELECT * FROM mm()"
            .to_string(),
        format!("IMPORT DATABASE '{d}/exp'"),
        format!("PRAGMA import_database('{d}/exp')"),
        // Statements that hold another statement: a prepared statement's
        // parameter is a file operand no check of the text can see, and
        // EXPLAIN ANALYZE runs the statement it explains.
        format!("PREPARE w AS COPY (SELECT 42 AS x) TO $1; EXECUTE w('/' || '{n}/viaexec.csv')"),
        format!(
            "PREPARE r AS COPY k FROM $1 (HEADER); EXECUTE r('/' || '{n}/x.csv'); SELECT * FROM k"
        ),
        format!("PREPARE s AS SELECT * FROM read_csv($1); EXECUTE s('/' || '{n}/x.csv')"),
        format!(
            "PREPARE i AS INSERT INTO k SELECT * FROM read_csv($1); EXECUTE i('/' || '{n}/x.csv')"
        ),
        format!("EXPLAIN ANALYZE COPY (SELECT 1) TO ('/' || '{n}/e1.csv')"),
        format!("EXPLAIN ANALYZE COPY k FROM ('/' || '{n}/x.csv')"),
        format!("EXPLAIN (FORMAT json) COPY (SELECT 1) TO ('/' || '{n}/e2.csv')"),
        format!("EXPLAIN ANALYZE INSERT INTO k SELECT * FROM read_csv('/' || '{n}/x.csv')"),
        // A parenthesised query after EXPLAIN ANALYZE is the explained
        // statement, not an options group.
        format!("EXPLAIN ANALYZE (SELECT * FROM read_text('/' || '{n}/x.txt')) ORDER BY 1"),
        format!(
            "EXPLAIN ANALYZE (SELECT * FROM read_text('/' || '{n}/x.txt')) UNION ALL SELECT * FROM read_text('{d}/x.txt')"
        ),
        format!("EXPLAIN ANALYZE (FROM read_text('/' || '{n}/x.txt')) LIMIT 1"),
        format!(
            "ATTACH '{d}/evil.duckdb' AS e5 (READ_ONLY); EXPLAIN ANALYZE (SELECT * FROM e5.v) ORDER BY 1"
        ),
        format!("EXPLAIN (SELECT * FROM read_text('/' || '{n}/x.txt')) ORDER BY 1"),
        // An options group after ANALYZE is options too.
        format!("EXPLAIN ANALYZE (FORMAT json) COPY (SELECT 1) TO ('/' || '{n}/e3.csv')"),
        format!("EXPLAIN ANALYZE (FORMAT json) COPY k FROM ('/' || '{n}/x.csv')"),
        format!("EXPLAIN ANALYZE (FORMAT json) PRAGMA import_database('{d}/exp')"),
    ];
    let mut not_refused = Vec::new();
    for sql in &cases {
        match host.run(&local_sql(sql), &ctx()) {
            Err(e) if e.contains("A pipeline's SQL may come from someone else") => {
                assert!(!e.contains("secret"), "{sql}: {e}");
            }
            // IMPORT DATABASE (and its PRAGMA) can load extensions, so the
            // statement check that refuses extension loading refuses it
            // first, also before DuckDB runs anything.
            Err(e)
                if sql.to_ascii_lowercase().contains("import")
                    && e.contains("installing or loading DuckDB extensions is disabled") => {}
            other => not_refused.push(format!("{sql} => {other:?}")),
        }
    }
    assert!(
        not_refused.is_empty(),
        "not refused by the check:\n{}",
        not_refused.join("\n")
    );
    for f in [
        "o1.csv",
        "o2.csv",
        "o3.csv",
        "a1.duckdb",
        "a2.duckdb",
        "a3.duckdb",
        "viaexec.csv",
        "e1.csv",
        "e2.csv",
        "e3.csv",
    ] {
        assert!(!dir.path().join(f).exists(), "{f}");
    }
    // The same forms with local paths still run. (`SET` is refused by
    // DuckDB itself here: the session's configuration is locked.)
    for ok in [
        format!("COPY (SELECT 1) TO '{d}/ok.csv'"),
        format!("ATTACH '{d}/evil.duckdb' AS e4 (READ_ONLY); DETACH e4"),
        format!("INSERT INTO k SELECT * FROM read_csv('{d}/x.csv') RETURNING *"),
        format!("DELETE FROM k USING read_csv('{d}/x.csv') r WHERE r.a = 2"),
        format!("CALL read_text('{d}/x.txt')"),
        format!("PIVOT read_csv('{d}/x.csv') ON a"),
        "UPDATE k SET a = a + 1 WHERE a > 100".to_string(),
        format!("EXPLAIN ANALYZE COPY (SELECT 1) TO '{d}/ok2.csv'"),
        "EXPLAIN SELECT * FROM k".to_string(),
        format!("EXPLAIN ANALYZE (SELECT * FROM read_text('{d}/x.txt')) ORDER BY 1"),
        format!("EXPLAIN ANALYZE (FORMAT json) COPY (SELECT 1) TO '{d}/ok3.csv'"),
    ] {
        host.run(&local_sql(&ok), &ctx())
            .unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    assert!(dir.path().join("ok.csv").is_file());
    assert!(dir.path().join("ok3.csv").is_file());
    host.close();
}
