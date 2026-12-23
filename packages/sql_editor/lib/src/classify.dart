import 'statements.dart';
import 'tokenizer.dart';

/// What kinds of change a statement may make to a database, for the
/// confirmation asked before data-changing SQL runs.
///
/// The check is built to fail safe: a statement counts as read-only only
/// when it is of a kind known to only read (`SELECT`, `WITH … SELECT`,
/// `SHOW`, `DESCRIBE`, plain `EXPLAIN`, `VALUES`, transaction control, …)
/// and nothing in it changes data. Plain `INSERT` and `CREATE TABLE` /
/// `VIEW` / `INDEX` / `SCHEMA` only add, and are not asked about (as
/// before); `INSERT` that overwrites (`OR REPLACE`, `ON CONFLICT … DO
/// UPDATE`, `ON DUPLICATE KEY UPDATE`) and `CREATE OR REPLACE` are.
/// Anything else — an unknown statement kind, an unterminated quote or
/// comment — is asked about.
///
/// The statement is read with [dialect]'s rules (the target database), and
/// then twice more:
///
/// - As a server setting or version may read it: on PostgreSQL, MySQL and
///   generic text with the other backslash rule for plain strings (MySQL
///   `NO_BACKSLASH_ESCAPES`, PostgreSQL `standard_conforming_strings =
///   off`), and on MySQL also with versioned executable comments
///   (`/*!NNNNN …*/`, `/*M!…*/`) read as ordinary comments, as a server
///   older than the version (or MySQL for `/*M!`) skips them. As a server
///   may run some versioned comments and skip others, on MySQL a versioned
///   comment whose body could change how the text after it is read asks,
///   and every run-or-skip combination of the others is checked (see
///   [_mixedVersionKinds]). Every check
///   applies to these readings. A statement there that the target reading
///   does not have also counts when its kind is unknown; a statement with
///   an unterminated quote or comment there does not count (an ordinary
///   string with a backslash then reads as such).
/// - With every other dialect's rules. There, only a statement that starts
///   with a data-changing keyword (or is `EXPLAIN ANALYZE` or `CREATE OR
///   REPLACE`) counts, so that comment text another dialect would read as
///   code does not raise a question. A change past the first word of a
///   statement that only another dialect splits off is not seen.
///
/// Returns the kinds found (upper case, such as `DELETE` or
/// `EXPLAIN ANALYZE`); empty when the statement only reads.
///
/// Functions called from a query (`SELECT purge()`) can change data too;
/// they cannot be told apart from reading functions here.
Set<String> sqlChangeKinds(String statement, {SqlDialect dialect = SqlDialect.generic}) {
  final kinds = <String>{};
  void add(String? kind) {
    if (kind != null) {
      kinds.add(kind);
    }
  }

  final strictTexts = <String>{};
  for (final piece in splitSqlStatements(statement, dialect: dialect)) {
    strictTexts.add(piece.text);
    add(_classify(piece.text, dialect, _Reading.strict));
  }
  // Servers whose string escapes depend on a setting, and MySQL servers
  // that skip versioned executable comments.
  final mysql = dialect == SqlDialect.mysql;
  final escapes = <bool>[mysql, if (dialect == SqlDialect.postgres || mysql || dialect == SqlDialect.generic) !mysql];
  for (final backslash in escapes) {
    for (final versionedCode in <bool>[true, if (mysql) false]) {
      if (backslash == mysql && versionedCode) {
        continue; // the strict reading
      }
      for (final piece in splitSqlStatements(
        statement,
        dialect: dialect,
        backslashEscapes: backslash,
        versionedCommentsAsCode: versionedCode,
      )) {
        add(
          _classify(
            piece.text,
            dialect,
            _Reading.serverSetting,
            backslashEscapes: backslash,
            versionedCommentsAsCode: versionedCode,
            newStatement: !strictTexts.contains(piece.text),
          ),
        );
      }
    }
  }
  if (mysql) {
    for (final kind in _mixedVersionKinds(statement, escapes)) {
      add(kind);
    }
  }
  for (final other in SqlDialect.values) {
    if (other == dialect) {
      continue;
    }
    for (final piece in splitSqlStatements(statement, dialect: other)) {
      add(_classify(piece.text, other, _Reading.otherDialect));
    }
  }
  return kinds;
}

/// The kind given when MySQL versioned comments cannot be checked.
const String _versionedCommentKind = 'a MySQL versioned comment that may hide code';

/// The most versioned comments in one statement whose run-or-skip
/// combinations are each checked.
const int _maxVersionedComments = 8;

/// A MySQL server runs some versioned comments and skips others in the same
/// text: MySQL 8 runs `/*!50000 …*/` and skips `/*!99999 …*/` and every
/// `/*M!…*/`; MariaDB runs `/*M!…*/`. A skipped one ends at its first `*/`
/// (MySQL allows one nested `/* */` there). The readings with every such
/// comment run, or every one skipped, do not cover the mixed cases.
///
/// So a versioned comment whose body (up to its first `*/`) holds anything
/// that changes how the text after it is read — a quote, backtick or
/// identifier quote that does not close inside the body, a comment (`/*`,
/// `#`, `--`) or a `;` — asks, under either backslash rule ([escapes]).
/// Otherwise the text after each such comment reads the same whether it is
/// run or skipped, so the statements split the same way, and every
/// combination of run and skipped comments in each statement is checked
/// with every check (up to [_maxVersionedComments] comments per statement;
/// more asks). Plain dump headers such as `/*!40101 SET NAMES utf8mb4 */`
/// still pass.
Set<String> _mixedVersionKinds(String statement, List<bool> escapes) {
  const dialect = SqlDialect.mysql;
  final kinds = <String>{};
  if (escapes.any((bool backslash) => _versionedComments(statement, backslash) == null)) {
    return const <String>{_versionedCommentKind};
  }
  for (final backslash in escapes) {
    for (final piece in splitSqlStatements(statement, dialect: dialect, backslashEscapes: backslash)) {
      final spans = _versionedComments(piece.text, backslash);
      if (spans == null || spans.length > _maxVersionedComments) {
        return const <String>{_versionedCommentKind};
      }
      for (var mask = 1; mask < 1 << spans.length; mask++) {
        final variant = StringBuffer();
        var at = 0;
        for (var i = 0; i < spans.length; i++) {
          if (mask & (1 << i) != 0) {
            final (start, end) = spans[i];
            variant
              ..write(piece.text.substring(at, start))
              ..write(' ' * (end - start));
            at = end;
          }
        }
        variant.write(piece.text.substring(at));
        final kind = backslash
            ? _classify(variant.toString(), dialect, _Reading.strict)
            : _classify(variant.toString(), dialect, _Reading.serverSetting, backslashEscapes: false, newStatement: true);
        if (kind != null) {
          kinds.add(kind);
        }
      }
    }
  }
  return kinds;
}

/// The spans of MySQL versioned comments (`/*!NNNNN …*/`, `/*M!…*/`) in
/// [sql], each read as a server that skips it reads it (to the first `*/`),
/// with [backslash] escapes; or null when one of them is unclosed or its
/// body may change how the text after it is read (see
/// [_mixedVersionKinds]).
List<(int, int)>? _versionedComments(String sql, bool backslash) {
  const dialect = SqlDialect.mysql;
  final spans = <(int, int)>[];
  for (final t in tokenizeSql(sql, dialect: dialect, backslashEscapes: backslash, versionedCommentsAsCode: false)) {
    if (t.kind != SqlTokenKind.comment) {
      continue;
    }
    final text = sql.substring(t.start, t.end);
    final mariadb = text.startsWith('/*M!');
    final versioned = mariadb || (text.length > 3 && text.startsWith('/*!') && _isDigitUnit(text.codeUnitAt(3)));
    if (!versioned) {
      continue; // an ordinary comment, or an unversioned `/*!` (always code)
    }
    if (!t.closed || !text.endsWith('*/') || text.length < 4) {
      return null;
    }
    var bodyStart = mariadb ? 4 : 3;
    while (bodyStart < text.length - 2 && _isDigitUnit(text.codeUnitAt(bodyStart))) {
      bodyStart++;
    }
    final body = text.substring(bodyStart, text.length - 2);
    for (final rule in const <bool>[true, false]) {
      for (final b in tokenizeSql(body, dialect: dialect, backslashEscapes: rule)) {
        final semicolon = b.kind == SqlTokenKind.operator && body.codeUnitAt(b.start) == 0x3B;
        if (!b.closed || b.kind == SqlTokenKind.comment || semicolon) {
          return null;
        }
      }
    }
    spans.add((t.start, t.end));
  }
  return spans;
}

bool _isDigitUnit(int c) => c >= 0x30 && c <= 0x39;

/// How a statement is read by [_classify].
enum _Reading {
  /// The target dialect: every check applies.
  strict,

  /// The target dialect as a server setting or version may read it (the
  /// other string-escape rule, versioned comments skipped): every check
  /// applies, but an unterminated quote or comment does not count (an
  /// ordinary string with a backslash reads as such), and an unknown
  /// statement kind counts only in a statement the strict reading does not
  /// have.
  serverSetting,

  /// Another dialect: only the leading keyword counts.
  otherDialect,
}

/// Kinds that read only, and that also need the checks below to pass.
const Set<String> _readKinds = <String>{
  'SELECT',
  'WITH',
  'VALUES',
  'TABLE',
  'FROM', // DuckDB: FROM t [SELECT …]
  'SHOW',
  'DESCRIBE',
  'DESC',
  'SUMMARIZE',
  'USE',
  'HELP',
  'PIVOT', // DuckDB
  'UNPIVOT', // DuckDB
};

/// Leading words of statements that change data, structure, rights, files
/// or server state, or run code that may. In a reading of another dialect
/// only the leading word of each statement counts, so that comment text
/// that another dialect would read as code does not raise a question.
const Set<String> _changeKinds = <String>{
  'ALTER',
  'ANALYZE',
  'ANALYSE',
  'ATTACH',
  'BINLOG',
  'CALL',
  'CHANGE',
  'CHECKPOINT',
  'CLONE',
  'CLUSTER',
  'COMMENT',
  'COPY',
  'DEALLOCATE',
  'DELETE',
  'DETACH',
  'DISCARD',
  'DO',
  'DROP',
  'EXEC',
  'EXECUTE',
  'EXPORT',
  'FLUSH',
  'FORCE',
  'GRANT',
  'HANDLER',
  'IMPORT',
  'INSTALL',
  'KILL',
  'LOAD',
  'LOCK',
  'MERGE',
  'OPTIMIZE',
  'PREPARE',
  'PURGE',
  'REASSIGN',
  'REFRESH',
  'REINDEX',
  'RENAME',
  'REPAIR',
  'REPLACE',
  'RESET',
  'RESIGNAL',
  'RESTART',
  'REVOKE',
  'SECURITY',
  'SHUTDOWN',
  'SIGNAL',
  'STOP',
  'TRUNCATE',
  'UNINSTALL',
  'UNLOCK',
  'UPDATE',
  'UPSERT',
  'VACUUM',
  'XA',
};

/// Words that change data wherever they appear as a statement verb (inside
/// `WITH`, `DO` bodies, …). `ON DELETE`, `ON UPDATE` and `FOR UPDATE` are
/// clauses, not verbs.
const Set<String> _changeVerbs = <String>{'DELETE', 'UPDATE', 'MERGE', 'TRUNCATE', 'DROP', 'ALTER'};

/// Objects whose plain `CREATE` only adds.
const Set<String> _additiveCreate = <String>{'TABLE', 'VIEW', 'INDEX', 'SCHEMA', 'DATABASE', 'SEQUENCE', 'TYPE', 'DOMAIN'};

/// Modifiers between `CREATE` and the object.
const Set<String> _createModifiers = <String>{'TEMP', 'TEMPORARY', 'UNIQUE', 'GLOBAL', 'LOCAL', 'UNLOGGED', 'MATERIALIZED'};

/// Words that may appear in a transaction-control statement.
const Set<String> _transactionWords = <String>{
  'BEGIN',
  'START',
  'COMMIT',
  'END',
  'ROLLBACK',
  'ABORT',
  'SAVEPOINT',
  'RELEASE',
  'TRANSACTION',
  'WORK',
  'ISOLATION',
  'LEVEL',
  'READ',
  'ONLY',
  'WRITE',
  'COMMITTED',
  'UNCOMMITTED',
  'REPEATABLE',
  'SERIALIZABLE',
  'DEFERRED',
  'IMMEDIATE',
  'EXCLUSIVE',
  'DEFERRABLE',
  'NOT',
  'WITH',
  'CONSISTENT',
  'SNAPSHOT',
  'AND',
  'NO',
  'CHAIN',
  'TO',
};

/// Settings that only affect how this session reads and shows data.
const Set<String> _sessionSettings = <String>{
  'SEARCH_PATH',
  'SCHEMA',
  'TIMEZONE',
  'TIME', // TIME ZONE
  'NAMES',
  'DATESTYLE',
  'INTERVALSTYLE',
  'APPLICATION_NAME',
  'CLIENT_ENCODING',
  'STATEMENT_TIMEOUT',
  'LOCK_TIMEOUT',
  'EXTRA_FLOAT_DIGITS',
  'BYTEA_OUTPUT',
  'TRANSACTION',
};

/// SQLite pragmas that read the value of a setting when used without an
/// argument, and set it with `= value` or `(value)`.
const Set<String> _settablePragmas = <String>{'PAGE_SIZE', 'ENCODING', 'USER_VERSION', 'SCHEMA_VERSION', 'FOREIGN_KEYS', 'JOURNAL_MODE'};

/// SQLite and DuckDB pragmas that only read, with or without a `(name)`
/// argument (when used without `=`).
const Set<String> _readPragmas = <String>{
  'TABLE_INFO',
  'TABLE_XINFO',
  'TABLE_LIST',
  'INDEX_LIST',
  'INDEX_INFO',
  'INDEX_XINFO',
  'FOREIGN_KEY_LIST',
  'FOREIGN_KEY_CHECK',
  'DATABASE_LIST',
  'COLLATION_LIST',
  'FUNCTION_LIST',
  'MODULE_LIST',
  'PRAGMA_LIST',
  'COMPILE_OPTIONS',
  'INTEGRITY_CHECK',
  'QUICK_CHECK',
  'PAGE_COUNT',
  'VERSION', // DuckDB
  'SHOW_TABLES', // DuckDB
  'SHOW_TABLES_EXPANDED', // DuckDB
  'DATABASE_SIZE', // DuckDB
  'STORAGE_INFO', // DuckDB
};

/// Words allowed in a PostgreSQL `EXPLAIN (…)` option list without asking
/// (`ANALYZE` runs the statement and is checked separately).
const Set<String> _explainOptionWords = <String>{
  'VERBOSE',
  'COSTS',
  'SETTINGS',
  'GENERIC_PLAN',
  'BUFFERS',
  'SERIALIZE',
  'WAL',
  'TIMING',
  'SUMMARY',
  'MEMORY',
  'FORMAT',
  'TEXT',
  'XML',
  'JSON',
  'YAML',
  'NONE',
  'BINARY',
  'TRUE',
  'FALSE',
  'ON',
  'OFF',
};

class _Code {
  _Code(this.kind, this.text, {this.name = ''});

  final SqlTokenKind kind;

  /// Upper case for words; empty for strings and quoted identifiers.
  final String text;

  /// For a quoted identifier, its name in upper case (`"an""a"` is
  /// `AN"A`); empty otherwise.
  final String name;

  bool get isWord => kind == SqlTokenKind.keyword || kind == SqlTokenKind.identifier || kind == SqlTokenKind.function;
}

/// The unquoted name of a quoted identifier token, in upper case.
String _quotedName(String raw) {
  if (raw.length < 2) {
    return '';
  }
  final q = raw[0];
  final close = q == '[' ? ']' : q;
  final inner = raw.endsWith(close) ? raw.substring(1, raw.length - 1) : raw.substring(1);
  return (q == '[' ? inner : inner.replaceAll('$q$q', q)).toUpperCase();
}

/// The change kind of one statement read with [dialect] (and
/// [backslashEscapes], see [tokenizeSql]), or null when it only reads. See
/// [_Reading] for what counts in each reading.
///
/// In [_Reading.serverSetting], [newStatement] tells whether the strict
/// reading lacks this statement; its unknown kind then counts.
String? _classify(
  String sql,
  SqlDialect dialect,
  _Reading reading, {
  bool? backslashEscapes,
  bool versionedCommentsAsCode = true,
  bool newStatement = false,
}) {
  final strict = reading == _Reading.strict;
  final unknownCounts = strict || (reading == _Reading.serverSetting && newStatement);
  final tokens = tokenizeSql(sql, dialect: dialect, backslashEscapes: backslashEscapes, versionedCommentsAsCode: versionedCommentsAsCode);
  if (tokens.any((SqlToken t) => !t.closed)) {
    if (strict) {
      return 'an unterminated quote or comment';
    }
    if (reading == _Reading.serverSetting) {
      // An ordinary string with a backslash, read with the other rule.
      return null;
    }
  }
  final code = <_Code>[
    for (final t in tokens)
      if (t.kind != SqlTokenKind.whitespace && t.kind != SqlTokenKind.comment)
        _Code(
          t.kind,
          t.kind == SqlTokenKind.string || t.kind == SqlTokenKind.quotedIdentifier ? '' : sql.substring(t.start, t.end).toUpperCase(),
          name: t.kind == SqlTokenKind.quotedIdentifier ? _quotedName(sql.substring(t.start, t.end)) : '',
        ),
  ];
  // Skip opening parentheses: `(SELECT 1) UNION …`.
  var first = 0;
  while (first < code.length && code[first].text == '(') {
    first++;
  }
  if (first >= code.length) {
    // Comments and parentheses only: nothing that changes data.
    return null;
  }
  final lead = code[first];
  if (!lead.isWord) {
    return unknownCounts ? 'a statement of an unknown kind' : null;
  }
  final w = lead.text;
  bool hasWord(String x) => code.any((_Code c) => c.isWord && c.text == x);
  String? word(int i) => i < code.length && code[i].isWord ? code[i].text : null;

  /// A data-changing verb anywhere in the statement.
  String? verb() {
    for (var i = first; i < code.length; i++) {
      final c = code[i];
      if (!c.isWord || !_changeVerbs.contains(c.text)) {
        continue;
      }
      final prev = i > 0 ? code[i - 1].text : '';
      final next = i + 1 < code.length ? code[i + 1].text : '';
      // MySQL's TRUNCATE(x, d) is a number function. Other verbs before `(`
      // still count: MySQL 8 takes `UPDATE (t) SET …`.
      final function = next == '(' && c.text == 'TRUNCATE';
      if (prev == '.' || next == '.' || function || prev == 'ON' || prev == 'FOR') {
        continue; // a qualified name, a function, or a clause
      }
      return c.text;
    }
    return null;
  }

  /// `SELECT … INTO` (a new table, or a file on MySQL) is not a read.
  bool selectInto() {
    for (var i = first; i < code.length; i++) {
      if (code[i].isWord && code[i].text == 'INTO') {
        final prev = i > 0 ? code[i - 1].text : '';
        if (prev != 'INSERT' && prev != 'IGNORE') {
          return true;
        }
      }
    }
    return false;
  }

  /// Whether an `EXPLAIN` runs its statement. PostgreSQL also reads a
  /// quoted option name (`EXPLAIN ("analyze")`), so an option list asks
  /// unless it holds only known plain options and their values.
  String? explain() {
    if (hasWord('ANALYZE') || hasWord('ANALYSE')) {
      return 'EXPLAIN ANALYZE';
    }
    if (first + 1 >= code.length || code[first + 1].text != '(') {
      return null;
    }
    final head = word(first + 2);
    if (head != null && const <String>{'SELECT', 'WITH', 'VALUES', 'TABLE'}.contains(head)) {
      return null; // MySQL: EXPLAIN (SELECT …)
    }
    for (var i = first + 2; i < code.length && code[i].text != ')'; i++) {
      final c = code[i];
      if (c.kind == SqlTokenKind.quotedIdentifier) {
        return c.name == 'ANALYZE' || c.name == 'ANALYSE' ? 'EXPLAIN ANALYZE' : 'EXPLAIN with an unknown option';
      }
      final allowed = c.isWord
          ? _explainOptionWords.contains(c.text)
          : c.text == ',' || c.kind == SqlTokenKind.number || c.kind == SqlTokenKind.string;
      if (!allowed) {
        return 'EXPLAIN with an unknown option';
      }
    }
    return null;
  }

  if (reading == _Reading.otherDialect) {
    if (_changeKinds.contains(w)) {
      return w;
    }
    if (w == 'EXPLAIN') {
      return explain();
    }
    if (w == 'CREATE' && word(first + 1) == 'OR' && word(first + 2) == 'REPLACE') {
      return 'CREATE OR REPLACE';
    }
    return null;
  }
  if (_readKinds.contains(w)) {
    if (const <String>{'SELECT', 'WITH', 'VALUES', 'TABLE', 'FROM'}.contains(w) && selectInto()) {
      return 'SELECT INTO';
    }
    return verb();
  }
  if (w == 'EXPLAIN') {
    // EXPLAIN shows a plan; with ANALYZE it runs the statement.
    return explain();
  }
  if (w == 'INSERT') {
    if (word(first + 1) == 'OR' && word(first + 2) == 'REPLACE') {
      return 'REPLACE';
    }
    if (hasWord('OVERWRITE')) {
      return 'INSERT OVERWRITE';
    }
    // ON CONFLICT … DO UPDATE, ON DUPLICATE KEY UPDATE.
    if (hasWord('UPDATE')) {
      return 'UPDATE';
    }
    return verb();
  }
  if (w == 'CREATE') {
    if (word(first + 1) == 'OR' && word(first + 2) == 'REPLACE') {
      return 'CREATE OR REPLACE';
    }
    var i = first + 1;
    while (word(i) != null && _createModifiers.contains(word(i))) {
      i++;
    }
    final object = word(i);
    if (object == null || !_additiveCreate.contains(object)) {
      return object == null ? 'CREATE' : 'CREATE $object';
    }
    // PostgreSQL: CREATE SCHEMA s CREATE TRIGGER … / GRANT … (schema
    // elements may change rights or add triggers).
    if (object == 'SCHEMA') {
      for (var j = i + 1; j < code.length; j++) {
        if (code[j].isWord && (code[j].text == 'CREATE' || code[j].text == 'GRANT')) {
          return 'CREATE SCHEMA';
        }
      }
    }
    return verb();
  }
  if (const <String>{'BEGIN', 'START', 'COMMIT', 'END', 'ROLLBACK', 'ABORT', 'SAVEPOINT', 'RELEASE'}.contains(w)) {
    for (var i = first; i < code.length; i++) {
      final c = code[i];
      final prev = i > first ? code[i - 1].text : '';
      final isName = c.kind == SqlTokenKind.identifier && (prev == 'SAVEPOINT' || prev == 'TO' || prev == 'RELEASE');
      if (!(c.isWord && _transactionWords.contains(c.text)) && !isName) {
        return w;
      }
    }
    return null;
  }
  if (w == 'SET') {
    var i = first + 1;
    if (word(i) == 'SESSION' || word(i) == 'LOCAL') {
      i++;
    }
    final name = word(i);
    if (name != null && _sessionSettings.contains(name) && verb() == null) {
      return null;
    }
    return 'SET';
  }
  if (w == 'PRAGMA') {
    // PRAGMA [schema.]name [= value | (value)]. SQLite reads `name(value)`
    // like `name = value`.
    final tail = code.skip(first + 2).toList();
    final dotted = tail.isNotEmpty && tail.first.text == '.';
    final pragma = dotted ? (tail.length > 1 && tail[1].isWord ? tail[1].text : null) : word(first + 1);
    final args = dotted ? tail.skip(2).toList() : tail;
    if (pragma == null) {
      return 'PRAGMA';
    }
    if (_settablePragmas.contains(pragma)) {
      return args.isEmpty ? null : 'PRAGMA';
    }
    if (_readPragmas.contains(pragma) && !args.any((_Code c) => c.text == '=')) {
      return null;
    }
    return 'PRAGMA';
  }
  if (!unknownCounts && !_changeKinds.contains(w)) {
    return null; // an unknown kind in a statement the strict reading has too
  }
  return w;
}
