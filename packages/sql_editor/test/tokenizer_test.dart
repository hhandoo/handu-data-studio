import 'package:flutter_test/flutter_test.dart';
import 'package:flutter/services.dart';
import 'package:sql_editor/sql_editor.dart';

List<(SqlTokenKind, String)> _significant(String sql) =>
    tokenizeSql(sql)
        .where((SqlToken t) => t.kind != SqlTokenKind.whitespace)
        .map((SqlToken t) => (t.kind, sql.substring(t.start, t.end)))
        .toList();

void main() {
  test('classifies keywords, functions, strings, numbers and comments', () {
    final toks = _significant("SELECT count(*), 'it''s' AS \"Name\", 1.5e3 -- tail\nFROM read_parquet('x') /* c */");
    expect(
      toks,
      containsAllInOrder(<(SqlTokenKind, String)>[
        (SqlTokenKind.keyword, 'SELECT'),
        (SqlTokenKind.function, 'count'),
        (SqlTokenKind.string, "'it''s'"),
        (SqlTokenKind.keyword, 'AS'),
        (SqlTokenKind.quotedIdentifier, '"Name"'),
        (SqlTokenKind.number, '1.5e3'),
        (SqlTokenKind.comment, '-- tail'),
        (SqlTokenKind.keyword, 'FROM'),
        (SqlTokenKind.function, 'read_parquet'),
        (SqlTokenKind.comment, '/* c */'),
      ]),
    );
  });

  test('tokens cover the input exactly, even when unterminated', () {
    for (final sql in <String>["SELECT 'open", '/* never closed', 'é ünïcode', '', '"a""b"']) {
      final toks = tokenizeSql(sql);
      var pos = 0;
      for (final t in toks) {
        expect(t.start, pos);
        pos = t.end;
      }
      expect(pos, sql.length);
    }
  });

  test('selectionOrAll', () {
    final c = SqlEditingController(text: 'SELECT 1; SELECT 2');
    expect(c.selectionOrAll, 'SELECT 1; SELECT 2');
    c.selection = const TextSelection(baseOffset: 10, extentOffset: 18);
    expect(c.selectionOrAll, 'SELECT 2');
  });
}
