import 'package:flutter_test/flutter_test.dart';
import 'package:sql_editor/sql_editor.dart';

void main() {
  test('splits statements with their source ranges', () {
    const sql = "SELECT 1;\n-- next\nSELECT ';' AS s ;\n\n  SELECT 3";
    final st = splitSqlStatements(sql);
    expect(st.map((SqlStatement s) => s.text).toList(), <String>['SELECT 1', "-- next\nSELECT ';' AS s", 'SELECT 3']);
    for (final s in st) {
      expect(sql.substring(s.start, s.end), s.text);
    }
    expect(st[0].terminator, 8);
    expect(st[2].terminator, -1);
    expect(st[2].extent, sql.length);
  });

  test('semicolons in comments, quoted identifiers and dollar quotes do not split', () {
    const sql = r'''
CREATE FUNCTION f() RETURNS int AS $body$ BEGIN; RETURN 1; END; $body$ LANGUAGE plpgsql;
SELECT "a;b", `c;d` /* ; */ FROM t;
SELECT $$;$$;
SELECT $1;''';
    final st = splitSqlStatements(sql);
    expect(st, hasLength(4));
    expect(st[0].text, startsWith('CREATE FUNCTION'));
    expect(st[0].text, endsWith('LANGUAGE plpgsql'));
    expect(st[2].text, r'SELECT $$;$$');
    expect(st[3].text, r'SELECT $1');
  });

  test('a -- comment ends at a carriage return, as DuckDB and PostgreSQL read it', () {
    const sql = 'SELECT count(*) FROM orders -- totals\r; DROP TABLE orders';
    final st = splitSqlStatements(sql);
    expect(st.map((SqlStatement s) => s.text).toList(), <String>['SELECT count(*) FROM orders -- totals', 'DROP TABLE orders']);
    final comment = tokenizeSql(sql).firstWhere((SqlToken t) => t.kind == SqlTokenKind.comment);
    expect(sql.substring(comment.start, comment.end), '-- totals');
    // Windows line endings keep the comment to its line.
    expect(splitSqlStatements('SELECT 1 -- a; b\r\n; SELECT 2').map((SqlStatement s) => s.text).toList(), <String>[
      'SELECT 1 -- a; b',
      'SELECT 2',
    ]);
  });

  test('comment-only and empty statements are dropped', () {
    expect(splitSqlStatements(';; -- only a comment\n; /* x */ ;'), isEmpty);
    expect(splitSqlStatements(''), isEmpty);
  });

  test('statement at cursor prefers the statement just written', () {
    const sql = 'SELECT 1;\n\nSELECT 2;\nSELECT 3';
    final st = splitSqlStatements(sql);
    expect(statementAt(st, 0)!.text, 'SELECT 1');
    expect(statementAt(st, 9)!.text, 'SELECT 1', reason: 'right after the semicolon');
    expect(statementAt(st, 10)!.text, 'SELECT 1', reason: 'blank line after it');
    expect(statementAt(st, sql.indexOf('2'))!.text, 'SELECT 2');
    expect(statementAt(st, sql.length)!.text, 'SELECT 3');
    expect(statementAt(splitSqlStatements('  \n SELECT 9'), 0)!.text, 'SELECT 9');
    expect(statementAt(const <SqlStatement>[], 0), isNull);
  });

  test('statements in a selection', () {
    const sql = 'SELECT 1; SELECT 2; SELECT 3;';
    final st = splitSqlStatements(sql);
    expect(statementsInRange(st, sql.indexOf('1'), sql.indexOf('2')).map((SqlStatement s) => s.text), <String>['SELECT 1', 'SELECT 2']);
    expect(statementsInRange(st, sql.indexOf('3') + 1, sql.length), isEmpty, reason: 'only the semicolon is selected');
  });
}
