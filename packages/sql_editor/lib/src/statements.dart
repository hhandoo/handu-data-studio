import 'tokenizer.dart';

/// One statement of a script, located in the source text.
///
/// [start]..[end] covers the statement from its first non-whitespace
/// character (leading comments included) to its last one, without the `;`.
/// [terminator] is the offset of the `;` that ends it, or -1 for a final
/// statement without one.
class SqlStatement {
  const SqlStatement({required this.start, required this.end, required this.terminator, required this.text});

  final int start;
  final int end;
  final int terminator;

  /// The statement's source text (`source.substring(start, end)`).
  final String text;

  /// Offset just past the statement, including its `;` when it has one.
  int get extent => terminator >= 0 ? terminator + 1 : end;

  @override
  String toString() => 'SqlStatement[$start,$end) ${text.length > 30 ? '${text.substring(0, 30)}…' : text}';
}

/// Split a script into statements, with their positions.
///
/// Follows [dialect]'s lexical rules, as the engine's splitter
/// (`hds_file_engine::sql_text::split_statements_in`) does: `;` inside
/// quotes, comments and dollar-quoted bodies does not end a statement, and
/// statements holding only comments are dropped. In MySQL's executable
/// comments (`/*!…*/`, `/*M!…*/`) the text is code, so a `;` there ends a
/// statement. [backslashEscapes] and [versionedCommentsAsCode] are passed to
/// [tokenizeSql].
List<SqlStatement> splitSqlStatements(
  String sql, {
  SqlDialect dialect = SqlDialect.generic,
  bool? backslashEscapes,
  bool versionedCommentsAsCode = true,
}) {
  final out = <SqlStatement>[];
  var start = -1;
  var end = -1;
  var hasCode = false;

  void finish(int terminator) {
    if (hasCode && start >= 0) {
      out.add(SqlStatement(start: start, end: end, terminator: terminator, text: sql.substring(start, end)));
    }
    start = -1;
    end = -1;
    hasCode = false;
  }

  for (final t in tokenizeSql(
    sql,
    dialect: dialect,
    backslashEscapes: backslashEscapes,
    versionedCommentsAsCode: versionedCommentsAsCode,
  )) {
    if (t.kind == SqlTokenKind.whitespace) {
      continue;
    }
    if (t.kind == SqlTokenKind.operator && sql.codeUnitAt(t.start) == 0x3B) {
      finish(t.start);
      continue;
    }
    if (start < 0) {
      start = t.start;
    }
    end = t.end;
    if (t.kind != SqlTokenKind.comment) {
      hasCode = true;
    }
  }
  finish(-1);
  return out;
}

/// The statement the cursor at [offset] belongs to: the last statement that
/// starts at or before it (so a cursor after `;` or on a following blank
/// line still means the statement just written), else the first one. Null
/// when the script has no statements.
SqlStatement? statementAt(List<SqlStatement> statements, int offset) {
  if (statements.isEmpty) {
    return null;
  }
  SqlStatement? found;
  for (final s in statements) {
    if (s.start <= offset) {
      found = s;
    } else {
      break;
    }
  }
  return found ?? statements.first;
}

/// The statements that overlap the selection [selStart]..[selEnd]. A
/// statement counts when any of its own text (not only its `;`) is selected.
List<SqlStatement> statementsInRange(List<SqlStatement> statements, int selStart, int selEnd) {
  final lo = selStart < selEnd ? selStart : selEnd;
  final hi = selStart < selEnd ? selEnd : selStart;
  return statements.where((SqlStatement s) => s.start < hi && s.end > lo).toList();
}
