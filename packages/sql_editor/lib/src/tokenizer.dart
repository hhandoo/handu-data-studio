/// Token categories used for highlighting.
enum SqlTokenKind { keyword, identifier, quotedIdentifier, string, number, comment, function, operator, whitespace, other }

/// The SQL dialect whose lexical rules apply. The rules follow the
/// engine's tokenizer (`hds_file_engine::sql_text`) and the servers:
///
/// | | DuckDB, PostgreSQL | MySQL, MariaDB | SQLite | generic |
/// | --- | --- | --- | --- | --- |
/// | `'…'` | doubled `''` | doubled `''` and `\'` | doubled `''` | doubled `''` |
/// | `"…"` | name | string, like `'…'` | name | name |
/// | `` `…` `` | operator | name | name | name |
/// | `[…]` | operators | operators | name | operators |
/// | `E'…'` | backslash escapes | – | – | – |
/// | `$tag$…$tag$` | text | – | – | text |
/// | `/* */` | nested | not nested; `/*!…*/`, `/*M!…*/` are code | not nested | not nested |
/// | `--` | comment to `\n` or `\r` | comment only before a space or control character, to `\n` | comment to `\n` | comment to `\n` or `\r` |
/// | `#` | operator | comment to `\n` | operator | operator |
///
/// [generic] is for text whose database is not known (it is how the editor
/// read every script before dialects were told apart).
enum SqlDialect {
  generic,
  duckdb,
  postgres,
  mysql,
  sqlite;

  /// The dialect of a driver token (`postgres`, `mysql`, `mariadb`,
  /// `sqlite`, `duckdb`); [generic] for anything else, or null.
  static SqlDialect forDriver(String? driver) => switch (driver) {
    'duckdb' => SqlDialect.duckdb,
    'postgres' => SqlDialect.postgres,
    'mysql' || 'mariadb' => SqlDialect.mysql,
    'sqlite' => SqlDialect.sqlite,
    _ => SqlDialect.generic,
  };

  bool get _pgLike => this == SqlDialect.duckdb || this == SqlDialect.postgres;
}

class SqlToken {
  const SqlToken(this.kind, this.start, this.end, {this.closed = true});

  final SqlTokenKind kind;
  final int start;
  final int end;

  /// False for a quote or comment that runs to the end of the text
  /// without being closed.
  final bool closed;

  /// MySQL's `/*!…`, `/*M!…` and the `*/` that ends them: they are marked
  /// as [SqlTokenKind.comment], but the text between them is code.
  bool isExecutableCommentMarker(String sql) {
    if (kind != SqlTokenKind.comment) {
      return false;
    }
    final t = sql.substring(start, end);
    return t == '*/' || t.startsWith('/*!') || t.startsWith('/*M!');
  }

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
bool _isSpace(int c) => c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D || c == 0x0B || c == 0x0C;
bool _isControl(int c) => c < 0x20 || c == 0x7F;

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

/// Scan a quoted token whose opening quote [q] is at [i]. A doubled quote
/// is an escaped quote; with [backslash], `\` escapes the next character.
/// Returns the end (exclusive) and whether the quote was closed.
(int, bool) _scanQuoted(String s, int i, int q, {required bool backslash}) {
  final n = s.length;
  var j = i + 1;
  while (j < n) {
    final c = s.codeUnitAt(j);
    j++;
    if (backslash && c == 0x5C) {
      j++;
    } else if (c == q) {
      if (j < n && s.codeUnitAt(j) == q) {
        j++;
      } else {
        return (j, true);
      }
    }
  }
  return (n, false);
}

/// Tokenize SQL with [dialect]'s lexical rules. Never throws; unterminated
/// strings and comments run to the end and are marked `closed: false`.
///
/// [backslashEscapes], when given, overrides whether `\` escapes the next
/// character in plain `'…'` strings (and MySQL `"…"` strings): by default
/// only MySQL's do. This models server settings that change it (MySQL
/// `NO_BACKSLASH_ESCAPES`, PostgreSQL `standard_conforming_strings = off`).
/// `E'…'` strings always take backslash escapes.
///
/// With [versionedCommentsAsCode] false, MySQL's versioned executable
/// comments (`/*!NNNNN …*/`) and MariaDB's (`/*M!…*/`) are read as ordinary
/// comments that end at the first `*/`, as a server skips them (MySQL older
/// than the version, or any MySQL for `/*M!`). `/*!…*/` without a version
/// is always code.
List<SqlToken> tokenizeSql(
  String s, {
  SqlDialect dialect = SqlDialect.generic,
  bool? backslashEscapes,
  bool versionedCommentsAsCode = true,
}) {
  final out = <SqlToken>[];
  final n = s.length;
  final mysql = dialect == SqlDialect.mysql;
  final backslash = backslashEscapes ?? mysql;
  final pgLike = dialect._pgLike;
  final nested = pgLike;
  final crEndsLineComment = pgLike || dialect == SqlDialect.generic;
  var inExecutableComment = false;
  var i = 0;
  while (i < n) {
    final c = s.codeUnitAt(i);
    final start = i;
    final next = i + 1 < n ? s.codeUnitAt(i + 1) : -1;
    if (_isSpace(c)) {
      while (i < n && _isSpace(s.codeUnitAt(i))) {
        i++;
      }
      out.add(SqlToken(SqlTokenKind.whitespace, start, i));
    } else if ((c == 0x2D && next == 0x2D && (!mysql || i + 2 >= n || _isSpace(s.codeUnitAt(i + 2)) || _isControl(s.codeUnitAt(i + 2)))) ||
        (c == 0x23 && mysql)) {
      while (i < n) {
        final d = s.codeUnitAt(i);
        if (d == 0x0A || (d == 0x0D && crEndsLineComment)) {
          break;
        }
        i++;
      }
      out.add(SqlToken(SqlTokenKind.comment, start, i));
    } else if (c == 0x2F && next == 0x2A) {
      final bang = mysql && i + 2 < n && s.codeUnitAt(i + 2) == 0x21;
      final mariadb = mysql && s.startsWith('M!', i + 2);
      final versioned = mariadb || (bang && i + 3 < n && _isDigit(s.codeUnitAt(i + 3)));
      if ((bang || mariadb) && (versionedCommentsAsCode || !versioned)) {
        // Executable comment: `/*!` or `/*M!`, an optional version, then code.
        i += bang ? 3 : 4;
        while (i < n && _isDigit(s.codeUnitAt(i))) {
          i++;
        }
        inExecutableComment = true;
        out.add(SqlToken(SqlTokenKind.comment, start, i));
      } else {
        i += 2;
        var depth = 1;
        var closed = false;
        while (i < n) {
          if (s.codeUnitAt(i) == 0x2A && i + 1 < n && s.codeUnitAt(i + 1) == 0x2F) {
            i += 2;
            depth--;
            if (depth == 0) {
              closed = true;
              break;
            }
          } else if (nested && s.codeUnitAt(i) == 0x2F && i + 1 < n && s.codeUnitAt(i + 1) == 0x2A) {
            i += 2;
            depth++;
          } else {
            i++;
          }
        }
        out.add(SqlToken(SqlTokenKind.comment, start, i, closed: closed));
      }
    } else if (c == 0x2A && next == 0x2F && inExecutableComment) {
      inExecutableComment = false;
      i += 2;
      out.add(SqlToken(SqlTokenKind.comment, start, i));
    } else if (c == 0x27 || (c == 0x22 && mysql)) {
      final (end, closed) = _scanQuoted(s, i, c, backslash: backslash);
      i = end;
      out.add(SqlToken(SqlTokenKind.string, start, i, closed: closed));
    } else if (c == 0x22 || (c == 0x60 && !pgLike)) {
      final (end, closed) = _scanQuoted(s, i, c, backslash: false);
      i = end;
      out.add(SqlToken(SqlTokenKind.quotedIdentifier, start, i, closed: closed));
    } else if (c == 0x5B && dialect == SqlDialect.sqlite) {
      final close = s.indexOf(']', i + 1);
      i = close < 0 ? n : close + 1;
      out.add(SqlToken(SqlTokenKind.quotedIdentifier, start, i, closed: close >= 0));
    } else if (c == 0x24 && (pgLike || dialect == SqlDialect.generic) && _dollarTagEnd(s, i) > 0) {
      // PostgreSQL dollar quoting: $tag$ ... $tag$ (the tag may be empty).
      final tagEnd = _dollarTagEnd(s, i);
      final tag = s.substring(i, tagEnd);
      final close = s.indexOf(tag, tagEnd);
      i = close < 0 ? n : close + tag.length;
      out.add(SqlToken(SqlTokenKind.string, start, i, closed: close >= 0));
    } else if (_isDigit(c) || (c == 0x2E && _isDigit(next))) {
      while (i < n && (_isDigit(s.codeUnitAt(i)) || s.codeUnitAt(i) == 0x2E || s.codeUnitAt(i) == 0x5F)) {
        i++;
      }
      // An exponent only when digits follow; otherwise `1E'…'` is the number
      // 1 followed by an escape string, as the engines read it.
      if (i < n && (s.codeUnitAt(i) == 0x65 || s.codeUnitAt(i) == 0x45)) {
        var j = i + 1;
        if (j < n && (s.codeUnitAt(j) == 0x2B || s.codeUnitAt(j) == 0x2D)) {
          j++;
        }
        if (j < n && _isDigit(s.codeUnitAt(j))) {
          i = j;
          while (i < n && _isDigit(s.codeUnitAt(i))) {
            i++;
          }
        }
      }
      out.add(SqlToken(SqlTokenKind.number, start, i));
    } else if (pgLike && (c == 0x45 || c == 0x65) && next == 0x27) {
      // E'…': backslash escapes apply.
      final (end, closed) = _scanQuoted(s, i + 1, 0x27, backslash: true);
      i = end;
      out.add(SqlToken(SqlTokenKind.string, start, i, closed: closed));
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
