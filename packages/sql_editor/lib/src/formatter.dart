import 'tokenizer.dart';

/// Keywords the formatter upper-cases. Words that are often column or table
/// names (`key`, `first`, `range`, `schema`, …) are left as written, because
/// MySQL table names can be case-sensitive.
const Set<String> _uppercased = <String>{
  'all',
  'and',
  'as',
  'asc',
  'between',
  'by',
  'case',
  'cast',
  'create',
  'cross',
  'delete',
  'desc',
  'distinct',
  'drop',
  'else',
  'end',
  'except',
  'exists',
  'false',
  'from',
  'full',
  'group',
  'having',
  'ilike',
  'in',
  'inner',
  'insert',
  'intersect',
  'into',
  'is',
  'join',
  'lateral',
  'left',
  'like',
  'limit',
  'natural',
  'not',
  'null',
  'offset',
  'on',
  'or',
  'order',
  'outer',
  'over',
  'partition',
  'qualify',
  'recursive',
  'returning',
  'right',
  'select',
  'set',
  'table',
  'then',
  'true',
  'union',
  'update',
  'using',
  'values',
  'view',
  'when',
  'where',
  'window',
  'with',
  'alter',
  'index',
};

/// Keywords that start a clause on a new line inside a query.
const Set<String> _clauses = <String>{
  'select',
  'from',
  'where',
  'having',
  'limit',
  'offset',
  'union',
  'intersect',
  'except',
  'values',
  'set',
  'returning',
  'qualify',
  'window',
};

const Set<String> _joinModifiers = <String>{'left', 'right', 'full', 'inner', 'cross', 'natural'};

class _Frame {
  _Frame({required this.query, required this.base});

  /// A query (top level or a subquery) lays out clauses; any other
  /// parenthesis (a call, a list) keeps its contents on one line.
  final bool query;

  /// Indent of the clause keywords of this query.
  final int base;

  /// The clause being laid out: `select`, `where`, `on`, …
  String clause = '';

  /// A `BETWEEN` waits for its `AND`, which must not start a new line.
  bool betweenPending = false;
}

/// Reformat [sql]: one clause per line, select-list items and `AND`/`OR`
/// conditions on their own lines, subqueries indented, and common keywords
/// upper-cased. Only whitespace and keyword case change: strings, quoted
/// identifiers, comments, numbers and operators are kept exactly, so the
/// statement means the same thing.
///
/// The text is read with [dialect]'s rules. The result is checked against
/// the input: read with [dialect] (with every dialect when it is
/// [SqlDialect.generic], as the database is then not known), both must hold
/// the same tokens. When they do not (a line break that would end or start
/// a comment differently, for example), [sql] is returned unchanged, so
/// formatting never moves code into a comment or out of one.
String formatSql(String sql, {bool uppercaseKeywords = true, String indent = '  ', SqlDialect dialect = SqlDialect.generic}) {
  final formatted = _layout(sql, uppercaseKeywords: uppercaseKeywords, indent: indent, dialect: dialect);
  final checks = dialect == SqlDialect.generic ? SqlDialect.values : <SqlDialect>[dialect];
  for (final d in checks) {
    if (!_sameTokens(sql, formatted, d)) {
      return sql;
    }
  }
  return formatted;
}

/// Whether [a] and [b] hold the same tokens when read with [dialect]:
/// whitespace aside, and words compared without case.
bool _sameTokens(String a, String b, SqlDialect dialect) {
  List<(bool, String)> significant(String s) => <(bool, String)>[
    for (final t in tokenizeSql(s, dialect: dialect))
      if (t.kind != SqlTokenKind.whitespace)
        switch (t.kind) {
          SqlTokenKind.keyword || SqlTokenKind.identifier || SqlTokenKind.function => (true, s.substring(t.start, t.end).toLowerCase()),
          _ => (false, s.substring(t.start, t.end)),
        },
  ];
  final x = significant(a);
  final y = significant(b);
  if (x.length != y.length) {
    return false;
  }
  for (var i = 0; i < x.length; i++) {
    if (x[i] != y[i]) {
      return false;
    }
  }
  return true;
}

String _layout(String sql, {required bool uppercaseKeywords, required String indent, required SqlDialect dialect}) {
  final tokens = tokenizeSql(sql, dialect: dialect).where((SqlToken t) => t.kind != SqlTokenKind.whitespace).toList();
  if (tokens.isEmpty) {
    return sql.trim();
  }
  final out = StringBuffer();
  var lineIndent = 0;
  var atLineStart = true;
  var statementStart = true;
  final frames = <_Frame>[_Frame(query: true, base: 0)];
  SqlToken? prev;
  var prevForcedBreak = false;

  String text(SqlToken t) => sql.substring(t.start, t.end);
  String word(SqlToken t) => text(t).toLowerCase();
  bool isOp(SqlToken? t, String op) => t != null && t.kind == SqlTokenKind.operator && text(t) == op;
  bool isWord(SqlToken? t, String w) => t != null && t.kind == SqlTokenKind.keyword && word(t) == w;
  SqlToken? nextCode(int i) {
    for (var j = i + 1; j < tokens.length; j++) {
      if (tokens[j].kind != SqlTokenKind.comment) {
        return tokens[j];
      }
    }
    return null;
  }

  void newline(int level) {
    if (!atLineStart) {
      out.write('\n');
    } else {
      // Already at a line start: only the indent changes.
      final s = out.toString();
      final cut = s.lastIndexOf('\n') + 1;
      out
        ..clear()
        ..write(s.substring(0, cut));
    }
    out.write(indent * level);
    lineIndent = level;
    atLineStart = true;
  }

  /// Whether the select list after the `select` at [i] has a top-level comma.
  bool selectHasComma(int i) {
    var depth = 0;
    for (var j = i + 1; j < tokens.length; j++) {
      final t = tokens[j];
      if (t.kind == SqlTokenKind.operator) {
        final o = text(t);
        if (o == '(') {
          depth++;
        } else if (o == ')') {
          if (depth == 0) {
            return false;
          }
          depth--;
        } else if (o == ';') {
          return false;
        } else if (o == ',' && depth == 0) {
          return true;
        }
      } else if (depth == 0 && t.kind == SqlTokenKind.keyword && _clauses.contains(word(t))) {
        return false;
      }
    }
    return false;
  }

  /// Whether the join modifiers starting at [i] lead to `JOIN`.
  bool joinRunFrom(int i) {
    for (var j = i + 1; j < tokens.length; j++) {
      final t = tokens[j];
      if (t.kind == SqlTokenKind.comment) {
        continue;
      }
      final w = t.kind == SqlTokenKind.keyword ? word(t) : '';
      if (w == 'join') {
        return true;
      }
      if (!_joinModifiers.contains(w) && w != 'outer') {
        return false;
      }
    }
    return false;
  }

  for (var i = 0; i < tokens.length; i++) {
    final t = tokens[i];
    final frame = frames.last;
    // A keyword after `.` is a column or table name (`t.select`).
    final w = t.kind == SqlTokenKind.keyword && !isOp(prev, '.') ? word(t) : '';
    final next = nextCode(i);
    var breakBefore = false;
    var level = lineIndent;

    if (prevForcedBreak) {
      breakBefore = true;
      level = lineIndent;
    }
    if (frame.query && w.isNotEmpty) {
      final isClause =
          (_clauses.contains(w) && !(w == 'from' && isWord(prev, 'delete'))) || ((w == 'group' || w == 'order') && isWord(next, 'by'));
      final afterModifier =
          prev != null && prev.kind == SqlTokenKind.keyword && (_joinModifiers.contains(word(prev)) || word(prev) == 'outer');
      final startsJoin = !afterModifier && (w == 'join' || (_joinModifiers.contains(w) && joinRunFrom(i)));
      if (isClause || startsJoin) {
        if (!statementStart) {
          breakBefore = true;
          level = frame.base;
        }
        frame.clause = startsJoin ? 'join' : w;
        frame.betweenPending = false;
      } else if (w == 'on' && frame.clause == 'join') {
        frame.clause = 'on';
      } else if (w == 'between') {
        frame.betweenPending = true;
      } else if (w == 'and' && frame.betweenPending) {
        frame.betweenPending = false;
      } else if ((w == 'and' || w == 'or') && const <String>{'where', 'having', 'on', 'qualify'}.contains(frame.clause)) {
        breakBefore = true;
        level = frame.base + 1;
      }
    }
    if (isOp(t, ')') && frames.length > 1) {
      final closing = frames.removeLast();
      if (closing.query) {
        breakBefore = true;
        level = closing.base - 1;
      }
    }

    // Separator.
    if (breakBefore && prev != null) {
      newline(level < 0 ? 0 : level);
    } else if (!atLineStart && prev != null) {
      final gap = prev.end < t.start;
      final noSpace = isOp(prev, '(') || isOp(prev, '.') || isOp(t, ')') || isOp(t, ',') || isOp(t, '.') || isOp(t, ';');
      if (!noSpace && (gap || isOp(prev, ','))) {
        out.write(' ');
      }
    }

    // Token.
    var s = text(t);
    if (uppercaseKeywords && t.kind == SqlTokenKind.keyword && _uppercased.contains(w) && !isOp(prev, '.') && !isOp(next, '.')) {
      s = s.toUpperCase();
    }
    out.write(s);
    atLineStart = false;
    prevForcedBreak = false;
    statementStart = false;

    // After the token.
    // A line comment (`--`, MySQL's `#`) runs to the end of its line: the
    // next token must start a new one.
    if (t.kind == SqlTokenKind.comment && !s.startsWith('/*') && s != '*/') {
      prevForcedBreak = true;
    } else if (isOp(t, ';')) {
      frames
        ..clear()
        ..add(_Frame(query: true, base: 0));
      if (i < tokens.length - 1) {
        out.write('\n\n');
        lineIndent = 0;
        atLineStart = true;
      }
      statementStart = true;
    } else if (isOp(t, '(')) {
      final isQuery = next != null && (isWord(next, 'select') || isWord(next, 'with') || isWord(next, 'values'));
      frames.add(_Frame(query: isQuery, base: lineIndent + 1));
      if (isQuery) {
        statementStart = true; // the subquery's first clause stays after `(`…
        prevForcedBreak = true; // …on its own indented line
        lineIndent = lineIndent + 1;
      }
    } else if (frame.query && frame.clause == 'select' && (w == 'select' || ((w == 'distinct' || w == 'all') && isWord(prev, 'select')))) {
      // The select list goes one item per line when it has several items;
      // the break comes after `SELECT [DISTINCT|ALL]`.
      final modifierFollows = w == 'select' && (isWord(next, 'distinct') || isWord(next, 'all'));
      if (!modifierFollows && selectHasComma(i)) {
        prevForcedBreak = true;
        lineIndent = frame.base + 1;
      }
    } else if (isOp(t, ',') && frame.query && frame.clause == 'select') {
      prevForcedBreak = true;
      lineIndent = frame.base + 1;
    }
    prev = t;
  }
  return out.toString().trimRight();
}
