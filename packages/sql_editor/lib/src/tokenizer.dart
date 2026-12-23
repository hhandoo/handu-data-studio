/// Token categories used for highlighting.
enum SqlTokenKind { keyword, identifier, quotedIdentifier, string, number, comment, function, operator, whitespace, other }

class SqlToken {
  const SqlToken(this.kind, this.start, this.end);

  final SqlTokenKind kind;
  final int start;
  final int end;

  @override
  String toString() => '$kind[$start,$end)';
}

/// Common keywords across DuckDB, PostgreSQL, MySQL and SQLite.
const Set<String> sqlKeywords = <String>{
  'add',
  'all',
  'alter',
  'analyze',
  'and',
  'any',
  'as',
  'asc',
  'attach',
  'begin',
  'between',
  'by',
  'case',
  'cast',
  'check',
  'column',
  'commit',
  'constraint',
  'copy',
  'create',
  'cross',
  'current',
  'database',
  'default',
  'delete',
  'desc',
  'describe',
  'detach',
  'distinct',
  'drop',
  'else',
  'end',
  'except',
  'exists',
  'explain',
  'false',
  'fetch',
  'filter',
  'first',
  'following',
  'for',
  'foreign',
  'from',
  'full',
  'function',
  'group',
  'having',
  'if',
  'ilike',
  'in',
  'index',
  'inner',
  'insert',
  'intersect',
  'interval',
  'into',
  'is',
  'join',
  'key',
  'last',
  'lateral',
  'left',
  'like',
  'limit',
  'natural',
  'not',
  'null',
  'nulls',
  'offset',
  'on',
  'or',
  'order',
  'outer',
  'over',
  'partition',
  'pivot',
  'pragma',
  'preceding',
  'primary',
  'qualify',
  'range',
  'recursive',
  'references',
  'replace',
  'returning',
  'right',
  'rollback',
  'row',
  'rows',
  'schema',
  'select',
  'set',
  'show',
  'summarize',
  'table',
  'temp',
  'temporary',
  'then',
  'to',
  'transaction',
  'true',
  'truncate',
  'unbounded',
  'union',
  'unique',
  'unpivot',
  'update',
  'using',
  'values',
  'view',
  'when',
  'where',
  'window',
  'with',
};

bool _isIdentStart(int c) => (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x5F || c > 0x7F;
bool _isIdentPart(int c) => _isIdentStart(c) || (c >= 0x30 && c <= 0x39) || c == 0x24;
bool _isDigit(int c) => c >= 0x30 && c <= 0x39;
bool _isSpace(int c) => c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D;

/// End (exclusive) of a `$tag$` opener at [i], or -1. Tags follow
/// PostgreSQL: empty, or an identifier that does not start with a digit, so
/// `$1` parameters are not quotes.
int _dollarTagEnd(String s, int i) {
  var j = i + 1;
  if (j < s.length && _isIdentStart(s.codeUnitAt(j))) {
    while (j < s.length && _isIdentPart(s.codeUnitAt(j)) && s.codeUnitAt(j) != 0x24) {
      j++;
    }
  }
  return j < s.length && s.codeUnitAt(j) == 0x24 ? j + 1 : -1;
}

/// Tokenize SQL. Never throws; unterminated strings/comments run to the end.
List<SqlToken> tokenizeSql(String s) {
  final out = <SqlToken>[];
  final n = s.length;
  var i = 0;
  while (i < n) {
    final c = s.codeUnitAt(i);
    final start = i;
    if (_isSpace(c)) {
      while (i < n && _isSpace(s.codeUnitAt(i))) {
        i++;
      }
      out.add(SqlToken(SqlTokenKind.whitespace, start, i));
    } else if (c == 0x2D && i + 1 < n && s.codeUnitAt(i + 1) == 0x2D) {
      // DuckDB and PostgreSQL end the comment at a carriage return as well
      // as a line feed; ending it at the first of either never hides a
      // statement that one of them runs.
      while (i < n && s.codeUnitAt(i) != 0x0A && s.codeUnitAt(i) != 0x0D) {
        i++;
      }
      out.add(SqlToken(SqlTokenKind.comment, start, i));
    } else if (c == 0x2F && i + 1 < n && s.codeUnitAt(i + 1) == 0x2A) {
      final end = s.indexOf('*/', i + 2);
      i = end < 0 ? n : end + 2;
      out.add(SqlToken(SqlTokenKind.comment, start, i));
    } else if (c == 0x27 || c == 0x22 || c == 0x60) {
      i++;
      while (i < n) {
        if (s.codeUnitAt(i) == c) {
          if (i + 1 < n && s.codeUnitAt(i + 1) == c) {
            i += 2;
            continue;
          }
          i++;
          break;
        }
        i++;
      }
      out.add(SqlToken(c == 0x27 ? SqlTokenKind.string : SqlTokenKind.quotedIdentifier, start, i));
    } else if (c == 0x24 && _dollarTagEnd(s, i) > 0) {
      // PostgreSQL dollar quoting: $tag$ ... $tag$ (the tag may be empty).
      final tagEnd = _dollarTagEnd(s, i);
      final tag = s.substring(i, tagEnd);
      final close = s.indexOf(tag, tagEnd);
      i = close < 0 ? n : close + tag.length;
      out.add(SqlToken(SqlTokenKind.string, start, i));
    } else if (_isDigit(c) || (c == 0x2E && i + 1 < n && _isDigit(s.codeUnitAt(i + 1)))) {
      while (i < n && (_isDigit(s.codeUnitAt(i)) || s.codeUnitAt(i) == 0x2E || s.codeUnitAt(i) == 0x5F)) {
        i++;
      }
      if (i < n && (s.codeUnitAt(i) == 0x65 || s.codeUnitAt(i) == 0x45)) {
        i++;
        if (i < n && (s.codeUnitAt(i) == 0x2B || s.codeUnitAt(i) == 0x2D)) {
          i++;
        }
        while (i < n && _isDigit(s.codeUnitAt(i))) {
          i++;
        }
      }
      out.add(SqlToken(SqlTokenKind.number, start, i));
    } else if (_isIdentStart(c)) {
      while (i < n && _isIdentPart(s.codeUnitAt(i))) {
        i++;
      }
      final word = s.substring(start, i).toLowerCase();
      var j = i;
      while (j < n && _isSpace(s.codeUnitAt(j))) {
        j++;
      }
      final SqlTokenKind kind;
      if (sqlKeywords.contains(word)) {
        kind = SqlTokenKind.keyword;
      } else if (j < n && s.codeUnitAt(j) == 0x28) {
        kind = SqlTokenKind.function;
      } else {
        kind = SqlTokenKind.identifier;
      }
      out.add(SqlToken(kind, start, i));
    } else if ('+-*/%<>=!|&^~:,;.()[]{}'.contains(String.fromCharCode(c))) {
      i++;
      out.add(SqlToken(SqlTokenKind.operator, start, i));
    } else {
      i++;
      out.add(SqlToken(SqlTokenKind.other, start, i));
    }
  }
  return out;
}
