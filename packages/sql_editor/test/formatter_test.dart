import 'package:flutter_test/flutter_test.dart';
import 'package:sql_editor/sql_editor.dart';

/// Significant tokens with keyword case folded: formatting must keep these.
List<String> _meaning(String sql) =>
    tokenizeSql(sql)
        .where((SqlToken t) => t.kind != SqlTokenKind.whitespace)
        .map((SqlToken t) => t.kind == SqlTokenKind.keyword ? sql.substring(t.start, t.end).toLowerCase() : sql.substring(t.start, t.end))
        .toList();

const List<String> _corpus = <String>[
  "select a, b, count(*) as n from sales.orders o left outer join customers c on c.id = o.customer_id and c.active "
      "where o.total between 10 and 20 or o.note like '%select; from%' group by a, b having count(*) > 1 order by n desc limit 10",
  'select * from (select id, name from t where x in (select y from u)) s natural left join v',
  "with recent as (select * from orders where created_at > now() - interval '7 days') select distinct region, sum(total) from recent group by 1",
  'insert into t (a, b) values (1, \'x\'), (2, \'y\') returning a',
  'update t set a = 1, b = b + 1 where id = 7; delete from t where a is null',
  "select x::int, -1 as neg, \"Mixed Case\".\"Col\" from \"Mixed Case\" -- trailing comment\n where y <> 2 /* block */",
  r"create function f() returns int as $$ select 1; $$ language sql",
  'select sum(x) over (partition by g order by t rows between unbounded preceding and current row) from w',
  'select key, first, range from tbl',
];

void main() {
  test('lays out clauses, select lists and conditions', () {
    expect(
      formatSql('select a, b from t where x = 1 and y = 2 order by a'),
      'SELECT\n'
      '  a,\n'
      '  b\n'
      'FROM t\n'
      'WHERE x = 1\n'
      '  AND y = 2\n'
      'ORDER BY a',
    );
    expect(formatSql('select 1'), 'SELECT 1');
    expect(formatSql('select distinct a, b from t'), 'SELECT DISTINCT\n  a,\n  b\nFROM t');
  });

  test('indents subqueries and keeps calls and BETWEEN on one line', () {
    expect(
      formatSql('select * from (select id from t where d between 1 and 2) s join u on u.id = s.id and u.ok'),
      'SELECT *\n'
      'FROM (\n'
      '  SELECT id\n'
      '  FROM t\n'
      '  WHERE d BETWEEN 1 AND 2\n'
      ') s\n'
      'JOIN u ON u.id = s.id\n'
      '  AND u.ok',
    );
    expect(formatSql('select coalesce(a, b), extract(year from d) from t'), 'SELECT\n  coalesce(a, b),\n  extract(year FROM d)\nFROM t');
  });

  test('separates statements and keeps line comments on their own line', () {
    expect(formatSql('select 1; -- note\nselect 2;'), 'SELECT 1;\n\n-- note\nSELECT 2;');
  });

  test('changes only whitespace and keyword case', () {
    for (final sql in _corpus) {
      final f = formatSql(sql);
      expect(_meaning(f), _meaning(sql), reason: f);
      expect(splitSqlStatements(f).length, splitSqlStatements(sql).length, reason: f);
    }
  });

  test('is idempotent', () {
    for (final sql in _corpus) {
      final once = formatSql(sql);
      expect(formatSql(once), once);
    }
  });

  test('leaves identifier-like keywords as written', () {
    expect(formatSql('select key, first, range from tbl'), 'SELECT\n  key,\n  first,\n  range\nFROM tbl');
    expect(formatSql('select t.select from t', uppercaseKeywords: false), 'select t.select\nfrom t');
    expect(formatSql('  '), '');
  });

  _neverMovesCodeIntoAComment();
}

void _neverMovesCodeIntoAComment() {
  test('C73: never moves code into a comment, in any dialect', () {
    // MySQL reads `# note` as a comment to the end of the line: joining the
    // next line onto it would turn `FROM t` into comment text.
    final mysql = formatSql('select a # note\n+ 1 from t');
    expect(mysql.split('\n').firstWhere((String l) => l.contains('#')), endsWith('# note'), reason: mysql);
    expect(mysql, contains('+ 1'), reason: mysql);
    // PostgreSQL ends `--` comments at a carriage return; MySQL and SQLite
    // do not. Whatever the formatter does, both readings must keep their
    // meaning, so this text is left alone rather than re-laid out.
    const cr = 'select a -- c\rfrom t';
    final f = formatSql(cr);
    expect(f.contains('\n'), isFalse, reason: 'a line break here would turn MySQL comment text into code: $f');
    // Told the database is MySQL, the formatter lays the text out and keeps
    // the comment's line break.
    expect(formatSql('select a # note\n+ 1 from t', dialect: SqlDialect.mysql), 'SELECT a # note\n+ 1\nFROM t');
    expect(formatSql('select 1 --1, 2', dialect: SqlDialect.mysql), 'SELECT\n  1 --1,\n  2');
    // Executable comments keep their code.
    expect(formatSql('/*!40101 set names utf8 */', dialect: SqlDialect.mysql), '/*!40101\nSET names utf8 */');
    // Nested comments stay whole on PostgreSQL.
    expect(formatSql('select /* a /* b */ c */ 1', dialect: SqlDialect.postgres), 'SELECT /* a /* b */ c */ 1');
  });
}
