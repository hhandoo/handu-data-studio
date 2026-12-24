import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/sql_studio/sql_studio_controller.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

import 'connections_test.dart' show request;
import 'fake_engine.dart';
import 'sql_studio_test.dart' show pumpStudio, typeSql;

/// A SQL Studio tab on an open, writable connection whose session reports
/// [driver].
Future<(AppScope, SqlStudioTab)> connectedTab(WidgetTester tester, FakeEngine engine, String driver) async {
  engine.sessionDriver = driver;
  final scope = await pumpStudio(tester, engine);
  final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
  await scope.connections.connect(profile!.id);
  final tab = scope.sqlStudio.newTab(target: ConnectionTarget(profile.id));
  await tester.pumpAndSettle();
  expect(tab.driver, driver);
  return (scope, tab);
}

/// Runs [sql] with [scope] and checks that the confirmation appears and,
/// when cancelled, nothing reaches the engine.
Future<void> expectConfirmation(WidgetTester tester, FakeEngine engine, SqlStudioTab tab, AppScope scope, String sql, String kind) async {
  final sent = engine.executed.length;
  await typeSql(tester, scope, sql);
  unawaited(tab.run(RunScope.script));
  await tester.pumpAndSettle();
  expect(find.text('Change the database?'), findsOneWidget, reason: 'no confirmation for: $sql');
  expect(
    find.descendant(of: find.byType(Dialog), matching: find.textContaining(kind)),
    findsOneWidget,
    reason: 'the confirmation names $kind for: $sql',
  );
  await tester.tap(find.text('Cancel'));
  await tester.pumpAndSettle();
  expect(engine.executed, hasLength(sent), reason: 'cancelled: nothing is sent for: $sql');
}

Future<void> expectNoConfirmation(WidgetTester tester, FakeEngine engine, SqlStudioTab tab, AppScope scope, String sql) async {
  final sent = engine.executed.length;
  await typeSql(tester, scope, sql);
  unawaited(tab.run(RunScope.script));
  await tester.pumpAndSettle();
  expect(find.text('Change the database?'), findsNothing, reason: 'unexpected confirmation for: $sql');
  expect(engine.executed.length, greaterThan(sent), reason: 'runs without asking: $sql');
}

void main() {
  // Each case is SQL that the target database reads as holding a statement
  // that changes data, while a dialect-blind reading sees only a query.
  final cases = <(String, String, String, String)>[
    // (item, driver, sql, kind named in the confirmation)
    ('F7 MySQL --1', 'mysql', 'SELECT 1--1; DROP TABLE customers', 'DROP'),
    ('F7 PostgreSQL E-string', 'postgres', r"SELECT E'\''; DROP TABLE customers; -- '", 'DROP'),
    ('F8 MySQL executable comment', 'mysql', '/*!DROP TABLE customers*/ x', 'DROP'),
    ('F8 MySQL versioned executable comment', 'mysql', '/*!50000 DELETE FROM orders*/ WHERE 1=1', 'DELETE'),
    ('F8 MariaDB executable comment', 'mariadb', '/*M!100100 DELETE FROM orders */', 'DELETE'),
    ('F8 PostgreSQL DO block', 'postgres', r'DO $$BEGIN TRUNCATE customers; END$$', 'DO'),
    ('F8 CALL', 'postgres', 'CALL purge()', 'CALL'),
    ('F13 PREPARE', 'postgres', 'PREPARE x AS DELETE FROM orders', 'PREPARE'),
    ('F13 EXECUTE', 'postgres', 'EXECUTE x', 'EXECUTE'),
    ('F13 EXPLAIN ANALYZE', 'postgres', 'EXPLAIN ANALYZE DELETE FROM orders', 'EXPLAIN ANALYZE'),
    ('F13 EXPLAIN (ANALYZE)', 'postgres', 'EXPLAIN (ANALYZE, BUFFERS) DELETE FROM orders', 'EXPLAIN ANALYZE'),
    ('F13 MariaDB ANALYZE DELETE', 'mariadb', 'ANALYZE DELETE FROM orders', 'ANALYZE'),
    ('F13 MariaDB CREATE OR REPLACE', 'mariadb', 'CREATE OR REPLACE TABLE orders (id int)', 'CREATE OR REPLACE'),
    ('F13 COPY', 'postgres', "COPY orders FROM '/tmp/orders.csv'", 'COPY'),
    ('F13 LOAD DATA', 'mysql', "LOAD DATA INFILE '/tmp/o.csv' INTO TABLE orders", 'LOAD'),
    ('F13 MERGE', 'postgres', 'MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE', 'MERGE'),
    ('F13 ATTACH', 'sqlite', "ATTACH '/tmp/other.db' AS o", 'ATTACH'),
    ('F13 upsert', 'mysql', 'INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 2', 'UPDATE'),
    ('F13 INSERT OR REPLACE', 'sqlite', 'INSERT OR REPLACE INTO t VALUES (1)', 'REPLACE'),
    ('F13 SELECT INTO OUTFILE', 'mysql', "SELECT * FROM t INTO OUTFILE '/tmp/x'", 'SELECT INTO'),
    ('F22 PostgreSQL -- ends at CR', 'postgres', 'SELECT 1 -- note\r; DROP TABLE customers', 'DROP'),
    ('F25 MySQL backslash escape', 'mysql', r"SELECT 'x\''; DELETE FROM t; -- '", 'DELETE'),
    ('F25 PostgreSQL E-string', 'postgres', r"SELECT E'\''; DELETE FROM t; -- '", 'DELETE'),
    ('F56 SQLite [name]', 'sqlite', "SELECT [a'] ; DROP TABLE t; --']", 'DROP'),
    ('F56 MySQL double-quoted string', 'mysql', r'SELECT "a\""; DELETE FROM t; -- "', 'DELETE'),
    ('F57 MySQL --1 is not a comment', 'mysql', 'SELECT 1 --1; DELETE FROM accounts', 'DELETE'),
    ('F57 MySQL # comment', 'mysql', "SELECT 1 # ';\n; DELETE FROM t; -- '", 'DELETE'),
    ('C76 PostgreSQL nested comment', 'postgres', "SELECT /* /* */ 'x */; DROP TABLE t; --'", 'DROP'),
    ('C76 DuckDB nested comment', 'duckdb', "SELECT /* /* */ 'x */; DROP TABLE t; --'", 'DROP'),
    ('F13 EXPLAIN with a quoted ANALYZE option', 'postgres', 'EXPLAIN ("analyze") DELETE FROM orders', 'EXPLAIN ANALYZE'),
    ('F13 PRAGMA set with (value)', 'sqlite', 'PRAGMA user_version(5)', 'PRAGMA'),
    ('F13 PRAGMA journal_mode(OFF)', 'sqlite', 'PRAGMA main.journal_mode(OFF)', 'PRAGMA'),
    ('F13 CREATE SCHEMA with a GRANT', 'postgres', 'CREATE SCHEMA s GRANT SELECT ON t TO PUBLIC', 'CREATE SCHEMA'),
    (
      'F25 PostgreSQL standard_conforming_strings off, change past the first word',
      'postgres',
      r"SELECT '\''; WITH d AS (DELETE FROM t RETURNING 1) SELECT 1; -- '",
      'DELETE',
    ),
    ('F25 MySQL NO_BACKSLASH_ESCAPES, INTO OUTFILE', 'mysql', r"SELECT 'a\'; SELECT * FROM t INTO OUTFILE '/tmp/x'; -- '", 'SELECT INTO'),
    ('R1 MySQL UPDATE (table) after WITH', 'mysql', 'WITH c AS (SELECT 1) UPDATE (customers) SET name = 1', 'UPDATE'),
    ('R1 MySQL DESCRIBE ANALYZE UPDATE (table)', 'mysql', 'DESCRIBE ANALYZE UPDATE (customers) SET name = 1', 'UPDATE'),
    (
      'R2 MySQL versioned comment the server skips',
      'mysql',
      "SELECT 1 /*!99999 '*/; WITH c AS (SELECT 1) DELETE FROM t; -- ' */",
      'DELETE',
    ),
    (
      'R2 MySQL versioned comments of mixed versions',
      'mysql',
      "SELECT 1 /*!99999 ' */ /*!50000 ; DELETE FROM t; */ -- '",
      'versioned comment',
    ),
    (
      'R2 MySQL nested comment in a skipped versioned comment',
      'mysql',
      "SELECT 1 /*!99999 /* */ 'x */ ; WITH x AS (SELECT 1) DELETE FROM t; -- '",
      'versioned comment',
    ),
    ('R2 MySQL run one versioned comment, skip another', 'mysql', '/*!99999 SELECT 1 FROM */ /*!50000 KILL */ 5', 'KILL'),
    ('R3 MySQL NO_BACKSLASH_ESCAPES, BINLOG', 'mysql', r"SELECT 'a\'; BINLOG 'xx'; -- '", 'BINLOG'),
    ('R3 MySQL NO_BACKSLASH_ESCAPES, UNINSTALL', 'mysql', r"SELECT 'a\'; UNINSTALL PLUGIN audit_log; -- '", 'UNINSTALL'),
    ('unknown statement kind asks', 'postgres', 'VACUUM FULL orders', 'VACUUM'),
    ('unterminated quote asks', 'postgres', "SELECT 'open", 'unterminated'),
  ];
  for (final (item, driver, sql, kind) in cases) {
    testWidgets('$item: confirmation is asked on $driver', (WidgetTester tester) async {
      final engine = FakeEngine();
      final (scope, tab) = await connectedTab(tester, engine, driver);
      await expectConfirmation(tester, engine, tab, scope, sql, kind);
    });
  }

  testWidgets('another dialect reading a hidden change also asks (fail safe)', (WidgetTester tester) async {
    final engine = FakeEngine();
    // PostgreSQL itself reads one SELECT here; a MySQL reading finds a DELETE,
    // so the app asks rather than trust one reading.
    final (scope, tab) = await connectedTab(tester, engine, 'postgres');
    await expectConfirmation(tester, engine, tab, scope, "SELECT 1 # ';\n; DELETE FROM t; -- '", 'DELETE');
  });

  testWidgets('the statement at the cursor is split like the target database splits it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final (scope, tab) = await connectedTab(tester, engine, 'mysql');
    const sql = 'SELECT 1 --1; DELETE FROM accounts';
    await typeSql(tester, scope, sql);
    expect(tab.statementsFor(RunScope.script).map(((String, int) s) => s.$1), <String>['SELECT 1 --1', 'DELETE FROM accounts']);
    unawaited(tab.run());
    await tester.pumpAndSettle();
    expect(find.text('Change the database?'), findsOneWidget, reason: 'the cursor is in the DELETE');
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
  });

  testWidgets('ordinary queries still run without a confirmation', (WidgetTester tester) async {
    final engine = FakeEngine();
    final (scope, tab) = await connectedTab(tester, engine, 'postgres');
    for (final sql in <String>[
      'SELECT * FROM users',
      "SELECT data #>> '{a,b}' FROM users -- note",
      'WITH x AS (SELECT 1) SELECT * FROM x',
      'SELECT * FROM users FOR UPDATE',
      'EXPLAIN SELECT * FROM users',
      'SHOW search_path',
      'SET search_path TO app, public',
      'BEGIN',
      'COMMIT',
      'INSERT INTO users VALUES (1)',
      'CREATE TABLE notes (id int REFERENCES users ON DELETE CASCADE)',
      'VALUES (1), (2)',
    ]) {
      await expectNoConfirmation(tester, engine, tab, scope, sql);
    }
  });

  testWidgets('MySQL strings with backslash escapes do not ask', (WidgetTester tester) async {
    final engine = FakeEngine();
    final (scope, tab) = await connectedTab(tester, engine, 'mysql');
    await expectNoConfirmation(tester, engine, tab, scope, r"SELECT 'it\'s; fine', `odd;name` FROM t # trailing");
    expect(engine.executed.last.$3, r"SELECT 'it\'s; fine', `odd;name` FROM t # trailing", reason: 'one statement, sent whole');
  });

  group('Local DuckDB', () {
    Future<(AppScope, SqlStudioTab)> localTab(WidgetTester tester, FakeEngine engine) async {
      final scope = await pumpStudio(tester, engine);
      final tab = scope.sqlStudio.newTab(target: const LocalTarget());
      await tester.pumpAndSettle();
      return (scope, tab);
    }

    int localRuns(FakeEngine engine) => engine.calls.where((String c) => c.startsWith('sql:')).length;

    testWidgets('F7: a hidden COPY … TO a file asks first', (WidgetTester tester) async {
      final engine = FakeEngine();
      final (scope, tab) = await localTab(tester, engine);
      for (final sql in <String>[
        r"SELECT E'\''; COPY (SELECT 1) TO '/tmp/x.csv'; -- '",
        "COPY (SELECT 1) TO '/tmp/x.csv'",
        "ATTACH '/tmp/other.duckdb' AS o",
        "EXPORT DATABASE '/tmp/dump'",
        'INSTALL httpfs',
      ]) {
        final sent = localRuns(engine);
        await typeSql(tester, scope, sql);
        unawaited(tab.run(RunScope.script));
        await tester.pumpAndSettle();
        expect(find.text('Use files on this computer?'), findsOneWidget, reason: 'no confirmation for: $sql');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        expect(localRuns(engine), sent, reason: 'cancelled: nothing runs for: $sql');
      }
    });

    testWidgets('ordinary local statements run without asking', (WidgetTester tester) async {
      final engine = FakeEngine();
      final (scope, tab) = await localTab(tester, engine);
      for (final sql in <String>['SELECT 1', 'CREATE TABLE t AS SELECT 1 AS a', 'DROP TABLE t', "SELECT * FROM read_csv('a.csv')"]) {
        final sent = localRuns(engine);
        await typeSql(tester, scope, sql);
        unawaited(tab.run(RunScope.script));
        await tester.pumpAndSettle();
        expect(find.byType(Dialog), findsNothing, reason: 'unexpected confirmation for: $sql');
        expect(localRuns(engine), greaterThan(sent), reason: 'runs without asking: $sql');
      }
    });

    testWidgets('a confirmed local COPY runs', (WidgetTester tester) async {
      final engine = FakeEngine();
      final (scope, tab) = await localTab(tester, engine);
      await typeSql(tester, scope, "COPY (SELECT 1) TO '/tmp/x.csv'");
      unawaited(tab.run(RunScope.script));
      await tester.pumpAndSettle();
      await tester.tap(find.descendant(of: find.byType(Dialog), matching: find.text('Run')));
      await tester.pumpAndSettle();
      expect(engine.calls, contains("sql:COPY (SELECT 1) TO '/tmp/x.csv'"));
    });
  });

  testWidgets('the editor highlights and formats with the target database\'s rules', (WidgetTester tester) async {
    final engine = FakeEngine();
    final (scope, tab) = await connectedTab(tester, engine, 'mysql');
    expect(tab.dialect, SqlDialect.mysql);
    expect(tab.editor.dialect, SqlDialect.mysql, reason: 'executable comments are not painted as comments');
    final local = scope.sqlStudio.newTab(target: const LocalTarget());
    await tester.pumpAndSettle();
    expect(local.editor.dialect, SqlDialect.duckdb);
    local.setTarget(tab.target);
    expect(local.editor.dialect, SqlDialect.mysql);

    // C73: a MySQL `#` comment keeps its line break when formatted.
    final active = await typeSql(tester, scope, 'select a # note\n+ 1 from t');
    expect(active, same(local));
    local.format();
    expect(local.editor.text, 'SELECT a # note\n+ 1\nFROM t');
  });
}
