import 'package:flutter_test/flutter_test.dart';
import 'package:sql_editor/sql_editor.dart';

List<String> _split(String sql, SqlDialect d) => splitSqlStatements(sql, dialect: d).map((SqlStatement s) => s.text).toList();

List<(SqlTokenKind, String)> _significant(String sql, SqlDialect d) => tokenizeSql(
  sql,
  dialect: d,
).where((SqlToken t) => t.kind != SqlTokenKind.whitespace).map((SqlToken t) => (t.kind, sql.substring(t.start, t.end))).toList();

void main() {
  test('driver tokens map to dialects', () {
    expect(SqlDialect.forDriver('postgres'), SqlDialect.postgres);
    expect(SqlDialect.forDriver('mysql'), SqlDialect.mysql);
    expect(SqlDialect.forDriver('mariadb'), SqlDialect.mysql);
    expect(SqlDialect.forDriver('sqlite'), SqlDialect.sqlite);
    expect(SqlDialect.forDriver('duckdb'), SqlDialect.duckdb);
    expect(SqlDialect.forDriver(null), SqlDialect.generic);
    expect(SqlDialect.forDriver('other'), SqlDialect.generic);
  });

  test('F57: MySQL -- is a comment only before whitespace, and # is a comment', () {
    expect(_split('SELECT 1 --1; DELETE FROM t', SqlDialect.mysql), <String>['SELECT 1 --1', 'DELETE FROM t']);
    expect(_split('SELECT 1 --1; DELETE FROM t', SqlDialect.postgres), <String>['SELECT 1 --1; DELETE FROM t']);
    expect(_split('SELECT 1 -- c; x\nSELECT 2', SqlDialect.mysql), <String>['SELECT 1 -- c; x\nSELECT 2']);
    expect(_split('SELECT 1 --\tc; x', SqlDialect.mysql), hasLength(1), reason: 'a tab is whitespace');
    expect(_split('SELECT 1 --', SqlDialect.mysql), <String>['SELECT 1 --']);
    expect(_split("SELECT 1 # ';\n; DELETE FROM t; -- '", SqlDialect.mysql), <String>["SELECT 1 # ';", 'DELETE FROM t']);
    expect(_split("SELECT 1 # ';\n; DELETE FROM t; -- '", SqlDialect.postgres), hasLength(1), reason: '# is an operator there');
  });

  test('F22: -- ends at a carriage return on PostgreSQL and DuckDB, not on MySQL or SQLite', () {
    const sql = 'SELECT 1 -- note\r; DROP TABLE t';
    expect(_split(sql, SqlDialect.postgres), <String>['SELECT 1 -- note', 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.duckdb), <String>['SELECT 1 -- note', 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.generic), <String>['SELECT 1 -- note', 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.mysql), <String>[sql]);
    expect(_split(sql, SqlDialect.sqlite), <String>[sql]);
  });

  test('F25/F56: backslash escapes follow the dialect', () {
    const e = r"SELECT E'\''; DROP TABLE t; -- '";
    expect(_split(e, SqlDialect.postgres), <String>[r"SELECT E'\''", 'DROP TABLE t']);
    expect(_split(e, SqlDialect.duckdb), <String>[r"SELECT E'\''", 'DROP TABLE t']);
    expect(_split(e, SqlDialect.sqlite), <String>[e], reason: "no E-strings in SQLite: '\\' is a string, then '; DROP …'");
    const m = r"SELECT 'x\''; DELETE FROM t; -- '";
    expect(_split(m, SqlDialect.mysql), <String>[r"SELECT 'x\''", 'DELETE FROM t']);
    expect(_split(m, SqlDialect.postgres), hasLength(1), reason: "standard strings: \\ is a plain character");
    const dq = r'SELECT "a\""; DELETE FROM t; -- "';
    expect(_split(dq, SqlDialect.mysql), <String>[r'SELECT "a\""', 'DELETE FROM t']);
    expect(_significant(dq, SqlDialect.mysql).first, (SqlTokenKind.keyword, 'SELECT'));
    expect(_significant(dq, SqlDialect.mysql)[1], (SqlTokenKind.string, r'"a\""'));
    expect(_significant(dq, SqlDialect.postgres)[1].$1, SqlTokenKind.quotedIdentifier);
    // `1E'x'` is the number 1 then an escape string; `1e5` is a number.
    expect(_significant("SELECT 1E'\\''", SqlDialect.postgres).map((t) => t.$2).toList(), <String>['SELECT', '1', "E'\\''"]);
    expect(_significant('SELECT 1e5', SqlDialect.postgres)[1], (SqlTokenKind.number, '1e5'));
  });

  test('F56: SQLite [names] and backticks', () {
    const sql = "SELECT [a'] ; DROP TABLE t; --']";
    expect(_split(sql, SqlDialect.sqlite), <String>["SELECT [a']", 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.generic), hasLength(1));
    expect(_significant('SELECT `a;b`', SqlDialect.sqlite)[1], (SqlTokenKind.quotedIdentifier, '`a;b`'));
    expect(_significant('SELECT `a;b`', SqlDialect.mysql)[1], (SqlTokenKind.quotedIdentifier, '`a;b`'));
    expect(_split('SELECT `a;b`', SqlDialect.postgres), hasLength(2), reason: 'a backtick is no quote on PostgreSQL');
  });

  test('C76: block comments nest on PostgreSQL and DuckDB only', () {
    const sql = "SELECT /* /* */ 'x */; DROP TABLE t; --'";
    expect(_split(sql, SqlDialect.postgres), <String>["SELECT /* /* */ 'x */", 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.duckdb), <String>["SELECT /* /* */ 'x */", 'DROP TABLE t']);
    expect(_split(sql, SqlDialect.mysql), <String>[sql]);
    expect(_split(sql, SqlDialect.sqlite), <String>[sql]);
    expect(tokenizeSql('/* /* */', dialect: SqlDialect.postgres).single.closed, isFalse);
    expect(tokenizeSql('/* /* */', dialect: SqlDialect.sqlite).single.closed, isTrue);
  });

  test('F8: MySQL and MariaDB executable comments are code', () {
    const sql = '/*!DROP TABLE customers*/ x';
    final toks = tokenizeSql(sql, dialect: SqlDialect.mysql).where((SqlToken t) => t.kind != SqlTokenKind.whitespace).toList();
    expect(toks.first.isExecutableCommentMarker(sql), isTrue);
    expect(sql.substring(toks[1].start, toks[1].end), 'DROP');
    expect(toks[1].kind, SqlTokenKind.keyword);
    expect(_significant('/*!50000 DELETE FROM t*/', SqlDialect.mysql).map((t) => t.$2).toList(), <String>[
      '/*!50000',
      'DELETE',
      'FROM',
      't',
      '*/',
    ]);
    expect(_significant('/*M!100100 DELETE FROM t */', SqlDialect.mysql)[1], (SqlTokenKind.keyword, 'DELETE'));
    // A `;` inside one ends a statement, as the server reads it.
    expect(_split('SELECT 1 /*!; DROP TABLE t */', SqlDialect.mysql), <String>['SELECT 1 /*!', 'DROP TABLE t */']);
    // Elsewhere they are plain comments.
    expect(_significant('/*!DROP TABLE t*/', SqlDialect.postgres).single.$1, SqlTokenKind.comment);
  });

  test('tokens cover the input exactly in every dialect', () {
    for (final d in SqlDialect.values) {
      for (final sql in <String>[
        "SELECT 'open",
        '/* never closed',
        '/*! open',
        r"E'\",
        '[open',
        'é ünïcode',
        '',
        '"a""b"',
        '--',
        '#',
        '1E',
        "x'1'",
        '\r\n',
      ]) {
        var pos = 0;
        for (final t in tokenizeSql(sql, dialect: d)) {
          expect(t.start, pos, reason: '$d $sql');
          pos = t.end;
        }
        expect(pos, sql.length, reason: '$d $sql');
      }
    }
  });

  test('unterminated quotes and comments are marked', () {
    expect(tokenizeSql("SELECT 'open").last.closed, isFalse);
    expect(tokenizeSql("SELECT 'shut'").last.closed, isTrue);
    expect(tokenizeSql(r'SELECT $$x').last.closed, isFalse);
    expect(tokenizeSql('SELECT [x', dialect: SqlDialect.sqlite).last.closed, isFalse);
  });

  group('sqlChangeKinds', () {
    Set<String> kinds(String sql, [SqlDialect d = SqlDialect.postgres]) => sqlChangeKinds(sql, dialect: d);

    test('reads pass', () {
      for (final sql in <String>[
        'SELECT * FROM users',
        '(SELECT 1) UNION (SELECT 2)',
        'WITH x AS (SELECT 1) SELECT * FROM x',
        'SELECT * FROM t FOR UPDATE',
        'SELECT * FROM deleted_rows',
        'select t.delete from t',
        'SHOW TABLES',
        'DESCRIBE t',
        'EXPLAIN SELECT 1',
        'EXPLAIN DELETE FROM t',
        'VALUES (1)',
        'TABLE t',
        'BEGIN',
        'START TRANSACTION READ ONLY',
        'COMMIT',
        'ROLLBACK TO SAVEPOINT sp1',
        'SAVEPOINT sp1',
        'RELEASE SAVEPOINT sp1',
        'SET search_path TO a, b',
        'SET TIME ZONE UTC',
        'INSERT INTO t VALUES (1)',
        'INSERT INTO t SELECT * FROM s ON CONFLICT DO NOTHING',
        'WITH s AS (SELECT 1) INSERT INTO t SELECT * FROM s',
        'CREATE TABLE t (id int REFERENCES u ON DELETE CASCADE ON UPDATE CASCADE)',
        'CREATE TEMP TABLE t AS SELECT 1',
        'CREATE UNIQUE INDEX i ON t (a)',
        'CREATE VIEW v AS SELECT 1',
        '-- only a comment',
        "SELECT replace(a, 'x', 'y') FROM t",
      ]) {
        expect(kinds(sql), isEmpty, reason: sql);
      }
      expect(kinds('PRAGMA table_info(t)', SqlDialect.sqlite), isEmpty);
      expect(kinds('PRAGMA main.index_list(t)', SqlDialect.sqlite), isEmpty);
      expect(kinds("SELECT 'it\\'s; fine' FROM t # note", SqlDialect.mysql), isEmpty);
      expect(kinds("SELECT data #>> '{a}' FROM t"), isEmpty);
      expect(kinds('FROM t', SqlDialect.duckdb), isEmpty);
    });

    test('F13: changes are named', () {
      final expected = <String, String>{
        'DROP TABLE t': 'DROP',
        'delete from t': 'DELETE',
        'WITH x AS (SELECT 1) UPDATE t SET a = 1': 'UPDATE',
        'WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d': 'DELETE',
        'PREPARE p AS DELETE FROM t': 'PREPARE',
        'EXECUTE p': 'EXECUTE',
        'EXPLAIN ANALYZE DELETE FROM t': 'EXPLAIN ANALYZE',
        'EXPLAIN (ANALYSE) DELETE FROM t': 'EXPLAIN ANALYZE',
        'ANALYZE DELETE FROM t': 'ANALYZE',
        "COPY t TO '/tmp/x'": 'COPY',
        "LOAD DATA INFILE 'x' INTO TABLE t": 'LOAD',
        'CREATE OR REPLACE TABLE t (a int)': 'CREATE OR REPLACE',
        'CREATE TRIGGER tr AFTER INSERT ON t FOR EACH ROW DELETE FROM u': 'CREATE TRIGGER',
        'CREATE FUNCTION f() RETURNS int AS 1': 'CREATE FUNCTION',
        'CALL purge()': 'CALL',
        r'DO $$BEGIN DELETE FROM t; END$$': 'DO',
        'MERGE INTO t USING s ON true WHEN MATCHED THEN DELETE': 'MERGE',
        "ATTACH 'x.db' AS x": 'ATTACH',
        'INSTALL httpfs': 'INSTALL',
        'GRANT ALL ON t TO u': 'GRANT',
        'REPLACE INTO t VALUES (1)': 'REPLACE',
        'INSERT OR REPLACE INTO t VALUES (1)': 'REPLACE',
        'INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE SET a = 1': 'UPDATE',
        'INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 1': 'UPDATE',
        "SELECT * INTO OUTFILE '/tmp/x' FROM t": 'SELECT INTO',
        'SELECT * INTO new_t FROM t': 'SELECT INTO',
        'SET ROLE admin': 'SET',
        'SET session_replication_role = replica': 'SET',
        'BEGIN NOT ATOMIC DELETE FROM t; END': 'BEGIN',
        'COMMIT PREPARED \'x\'': 'COMMIT',
        'VACUUM': 'VACUUM',
        'LISTEN x': 'LISTEN',
        "SELECT 'open": 'an unterminated quote or comment',
        'SELECT 1 /* open': 'an unterminated quote or comment',
        '@x := 1': 'a statement of an unknown kind',
      };
      expected.forEach((String sql, String kind) {
        expect(kinds(sql), contains(kind), reason: sql);
      });
      expect(kinds('PRAGMA journal_mode = WAL', SqlDialect.sqlite), <String>{'PRAGMA'});
      expect(kinds('PRAGMA writable_schema', SqlDialect.sqlite), <String>{'PRAGMA'});
    });

    test('F7/F8/F22/F25/F56/F57/C76: hidden statements are found in the target dialect', () {
      expect(kinds('SELECT 1--1; DROP TABLE c', SqlDialect.mysql), contains('DROP'));
      expect(kinds(r"SELECT E'\''; DROP TABLE c; -- '"), contains('DROP'));
      expect(kinds('/*!DROP TABLE c*/ x', SqlDialect.mysql), contains('DROP'));
      expect(kinds('/*!DELETE FROM c WHERE */ 1', SqlDialect.mysql), contains('DELETE'));
      expect(kinds('/*M!100100 DELETE FROM c */', SqlDialect.mysql), contains('DELETE'));
      expect(kinds('SELECT 1 -- n\r; DROP TABLE c'), contains('DROP'));
      expect(kinds(r"SELECT 'x\''; DELETE FROM t; -- '", SqlDialect.mysql), contains('DELETE'));
      expect(kinds("SELECT [a'] ; DROP TABLE t; --']", SqlDialect.sqlite), contains('DROP'));
      expect(kinds('SELECT 1 --1; DELETE FROM a', SqlDialect.mysql), contains('DELETE'));
      expect(kinds("SELECT /* /* */ 'x */; DROP TABLE t; --'"), contains('DROP'));
    });

    test('a change another dialect would read is reported too', () {
      // Read as PostgreSQL this is one SELECT of a string; a server with
      // backslash escapes in plain strings (MySQL, or PostgreSQL with
      // standard_conforming_strings off) runs a DELETE.
      expect(kinds(r"SELECT 'x\''; DELETE FROM t; -- '"), contains('DELETE'));
      // MySQL reads this as a comment; elsewhere it is a DROP.
      expect(kinds('SELECT 1 -- x\r; DROP TABLE t', SqlDialect.mysql), contains('DROP'));
      // Comment text another dialect would read as code raises nothing
      // unless a statement starts with a data-changing keyword.
      expect(kinds('SELECT 1 # delete old rows later', SqlDialect.mysql), isEmpty);
    });

    test('EXPLAIN with a quoted or unknown option asks (PostgreSQL reads "analyze" as ANALYZE)', () {
      for (final sql in <String>[
        'EXPLAIN ("analyze") DELETE FROM orders',
        'EXPLAIN ("ANALYZE" true) DELETE FROM orders',
        'EXPLAIN (VERBOSE, "analyse") DELETE FROM orders',
        r'EXPLAIN (U&"\0061nalyze") DELETE FROM orders',
        'EXPLAIN (some_new_option) DELETE FROM orders',
      ]) {
        expect(kinds(sql), isNotEmpty, reason: sql);
      }
      expect(kinds('EXPLAIN ("analyze") DELETE FROM orders'), contains('EXPLAIN ANALYZE'));
      // Read as MySQL "analyze" is a string; the PostgreSQL reading still asks.
      expect(kinds('EXPLAIN ("analyze") DELETE FROM orders', SqlDialect.mysql), contains('EXPLAIN ANALYZE'));
      for (final sql in <String>[
        'EXPLAIN (VERBOSE, COSTS OFF, FORMAT JSON) SELECT 1',
        'EXPLAIN (FORMAT YAML, BUFFERS false, SETTINGS on) DELETE FROM t',
        'EXPLAIN SELECT "analyze" FROM t',
      ]) {
        expect(kinds(sql), isEmpty, reason: sql);
      }
    });

    test('SQLite pragmas set with a parenthesised value ask', () {
      for (final sql in <String>[
        'PRAGMA user_version(5)',
        'PRAGMA main.journal_mode(OFF)',
        'PRAGMA journal_mode(OFF)',
        'PRAGMA foreign_keys(0)',
        'PRAGMA schema_version(7)',
        'PRAGMA page_size(4096)',
        "PRAGMA encoding('UTF-16')",
        'PRAGMA main.user_version = 5',
        'PRAGMA user_version = 5',
      ]) {
        expect(kinds(sql, SqlDialect.sqlite), <String>{'PRAGMA'}, reason: sql);
      }
      for (final sql in <String>[
        'PRAGMA user_version',
        'PRAGMA main.journal_mode',
        'PRAGMA foreign_keys',
        'PRAGMA table_info(t)',
        'PRAGMA main.table_info(t)',
        'PRAGMA integrity_check(10)',
        'PRAGMA foreign_key_check(t)',
      ]) {
        expect(kinds(sql, SqlDialect.sqlite), isEmpty, reason: sql);
      }
      expect(kinds("PRAGMA storage_info('t')", SqlDialect.duckdb), isEmpty);
    });

    test('a change hidden by a server string-escape setting is found past the first word', () {
      // PostgreSQL with standard_conforming_strings = off reads '\'' as a quote.
      expect(kinds(r"SELECT '\''; WITH d AS (DELETE FROM t RETURNING 1) SELECT 1; -- '"), contains('DELETE'));
      expect(kinds(r"WITH x AS (SELECT '\''), d AS (DELETE FROM t RETURNING 1) SELECT 1 -- '"), contains('DELETE'));
      // MySQL with NO_BACKSLASH_ESCAPES reads 'a\' as a whole string.
      expect(kinds(r"SELECT 'a\'; SELECT * FROM t INTO OUTFILE '/tmp/x'; -- '", SqlDialect.mysql), contains('SELECT INTO'));
      expect(kinds(r"SELECT 'a\'; INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a=1; -- '", SqlDialect.mysql), contains('UPDATE'));
      // Ordinary strings with backslashes still pass.
      expect(kinds(r"SELECT 'C:\path\' FROM t"), isEmpty);
      expect(kinds(r"INSERT INTO notes VALUES ('don\'t; worry')", SqlDialect.mysql), isEmpty);
      expect(kinds(r"SELECT 'it\'s; fine' FROM t # note", SqlDialect.mysql), isEmpty);
    });

    test('CREATE SCHEMA with schema elements asks', () {
      expect(kinds('CREATE SCHEMA s GRANT SELECT ON t TO PUBLIC'), isNotEmpty);
      expect(kinds('CREATE SCHEMA s CREATE TABLE t (a int) CREATE TRIGGER tr AFTER INSERT ON t EXECUTE FUNCTION f()'), isNotEmpty);
      expect(kinds('CREATE SCHEMA s'), isEmpty);
      expect(kinds('CREATE SCHEMA IF NOT EXISTS s AUTHORIZATION u'), isEmpty);
    });

    test('a change verb before a parenthesised table reference asks (MySQL 8)', () {
      for (final d in SqlDialect.values) {
        for (final sql in <String>[
          'WITH c AS (SELECT 1) UPDATE (customers) SET name = 1',
          'DESCRIBE ANALYZE UPDATE (customers) SET name = 1',
          'WITH c AS (SELECT 1) DELETE(t) FROM t',
          'SELECT 1 FROM t WHERE 1 = 1 UNION SELECT 1; WITH c AS (SELECT 1) MERGE(t) USING s ON true',
        ]) {
          expect(kinds(sql, d), isNotEmpty, reason: '$d: $sql');
        }
        expect(kinds('WITH c AS (SELECT 1) UPDATE (customers) SET name = 1', d), contains('UPDATE'));
      }
      // MySQL's TRUNCATE(x, d) is a number function.
      expect(kinds('SELECT TRUNCATE(price, 2) FROM t', SqlDialect.mysql), isEmpty);
      expect(kinds('SELECT truncate (price, 2) FROM t', SqlDialect.mysql), isEmpty);
    });

    test('a change hidden by a MySQL versioned comment the server skips is found', () {
      // A server older than 9.99.99 reads /*!99999 … */ as an ordinary comment that ends at the first */.
      expect(kinds("SELECT 1 /*!99999 '*/; WITH c AS (SELECT 1) DELETE FROM t; -- ' */", SqlDialect.mysql), contains('DELETE'));
      expect(kinds("SELECT 1 /*!50000 '*/; DELETE FROM t; -- ' */", SqlDialect.mysql), contains('DELETE'));
      // MySQL reads every /*M! … */ as an ordinary comment.
      expect(kinds("SELECT 1 /*M! '*/; WITH c AS (SELECT 1) UPDATE t SET a = 1; -- ' */", SqlDialect.mysql), contains('UPDATE'));
      expect(kinds("SELECT 1 /*M!100100 '*/; BINLOG 'eHg='; -- ' */", SqlDialect.mysql), isNotEmpty);
      // Ordinary versioned comments still pass.
      expect(kinds('SELECT /*!40001 SQL_NO_CACHE */ * FROM t', SqlDialect.mysql), isEmpty);
      expect(kinds('/*!40101 SET NAMES utf8mb4 */', SqlDialect.mysql), isEmpty);
    });

    test('a change hidden by versioned comments the server reads differently asks (mixed versions)', () {
      // MySQL 8 runs /*!50000 … */ and skips /*!99999 … */ and every /*M! … */ in the same text.
      for (final sql in <String>[
        "SELECT 1 /*!99999 ' */ /*!50000 ; DELETE FROM t; */ -- '",
        "SELECT 1 /*M! ' */ /*!50000 ; DELETE FROM t; */ -- '",
        "SELECT 1 /*!99999 ' */ /*!50000 ; WITH x AS (SELECT 1) DELETE FROM t; */ -- '",
        "SELECT 1 /*M! ' */ /*!50000 ; WITH x AS (SELECT 1) DELETE FROM t; */ -- '",
        // A skipped versioned comment may hold one nested /* */.
        "SELECT 1 /*!99999 /* */ 'x */ ; WITH x AS (SELECT 1) DELETE FROM t; -- '",
        'SELECT 1 /*!99999 /* */ "x */ ; WITH x AS (SELECT 1) DELETE FROM t; -- "',
        'SELECT 1 /*!99999 /* */ `x */ ; WITH x AS (SELECT 1) DELETE FROM t; -- `',
        "SELECT 1 /*!99999 /* */ 'x */ ; WITH x AS (SELECT 1) UPDATE t SET a = 1; -- '",
        // No quote or ';' in the comments: run one, skip the other.
        '/*!99999 SELECT 1 FROM */ /*!50000 KILL */ 5',
        'SELECT 1 FROM /*!99999 t; */ x',
        "SELECT 1 /*!99999 # */ ; DELETE FROM t",
        "SELECT 1 /*!99999 -- */ ; DELETE FROM t",
      ]) {
        expect(kinds(sql, SqlDialect.mysql), isNotEmpty, reason: sql);
      }
      // Too many versioned comments in one statement to check each combination.
      expect(kinds('SELECT a ${List<String>.filled(9, '/*!40001 , b */').join(' ')} FROM t', SqlDialect.mysql), isNotEmpty);
      expect(kinds('SELECT a ${List<String>.filled(8, '/*!40001 , b */').join(' ')} FROM t', SqlDialect.mysql), isEmpty);
      // Plain dump headers and hints still pass.
      for (final sql in <String>[
        '/*!40101 SET NAMES utf8mb4 */',
        'SELECT /*!40001 SQL_NO_CACHE */ * FROM t',
        'SELECT /*!40001 SQL_NO_CACHE */ /*M!100100 STRAIGHT_JOIN */ a FROM t',
        "SELECT 'a;b' /*!50000 , 'c' */ FROM t",
      ]) {
        expect(kinds(sql, SqlDialect.mysql), isEmpty, reason: sql);
      }
    });

    test('a server-state statement hidden by a string-escape setting asks', () {
      for (final sql in <String>[
        r"SELECT 'a\'; BINLOG 'xx'; -- '",
        r"SELECT 'a\'; UNINSTALL PLUGIN audit_log; -- '",
        r"SELECT 'a\'; CLONE LOCAL DATA DIRECTORY = '/x'; -- '",
        r"SELECT 'a\'; RESTART; -- '",
        r"SELECT 'a\'; STOP REPLICA; -- '",
        r"SELECT 'a\'; CHANGE REPLICATION SOURCE TO SOURCE_HOST = 'h'; -- '",
        r"SELECT 'a\'; SIGNAL SQLSTATE '45000'; -- '",
        r"SELECT 'a\'; SOME_FUTURE_VERB x; -- '",
      ]) {
        expect(kinds(sql, SqlDialect.mysql), isNotEmpty, reason: sql);
      }
      expect(kinds(r"SELECT '\''; UNINSTALL PLUGIN audit_log; -- '"), isNotEmpty);
      for (final sql in <String>['BINLOG \'xx\'', 'UNINSTALL PLUGIN p', 'CLONE LOCAL DATA DIRECTORY = \'/x\'', 'RESTART', 'STOP REPLICA']) {
        for (final d in SqlDialect.values) {
          expect(kinds(sql, d), isNotEmpty, reason: '$d: $sql');
        }
      }
    });
  });
}
