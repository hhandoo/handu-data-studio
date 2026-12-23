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
/// then also with every other dialect's: when another reading splits off a
/// statement that starts with a data-changing keyword (through a different
/// quoting or comment rule, an executable comment, …), that counts too, so
/// a lexical difference between this app and the server (or a server
/// setting such as MySQL's `NO_BACKSLASH_ESCAPES`) cannot hide a change.
///
/// Returns the kinds found (upper case, such as `DELETE` or
/// `EXPLAIN ANALYZE`); empty when the statement only reads.
///
/// Functions called from a query (`SELECT purge()`) can change data too;
/// they cannot be told apart from reading functions here.
Set<String> sqlChangeKinds(String statement, {SqlDialect dialect = SqlDialect.generic}) {
  final kinds = <String>{};
  for (final piece in splitSqlStatements(statement, dialect: dialect)) {
    final k = _classify(piece.text, dialect, strict: true);
    if (k != null) {
      kinds.add(k);
    }
  }
  for (final other in SqlDialect.values) {
    if (other == dialect) {
      continue;
    }
    for (final piece in splitSqlStatements(statement, dialect: other)) {
      final k = _classify(piece.text, other, strict: false);
      if (k != null) {
        kinds.add(k);
      }
    }
  }
  return kinds;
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
  'CALL',
  'CHECKPOINT',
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
  'REVOKE',
  'SECURITY',
  'SHUTDOWN',
  'TRUNCATE',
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

/// SQLite pragmas that only read (when used without `=`).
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
  'PAGE_SIZE',
  'ENCODING',
  'USER_VERSION',
  'SCHEMA_VERSION',
  'FOREIGN_KEYS',
  'JOURNAL_MODE',
  'VERSION', // DuckDB
  'SHOW_TABLES', // DuckDB
  'SHOW_TABLES_EXPANDED', // DuckDB
  'DATABASE_SIZE', // DuckDB
  'STORAGE_INFO', // DuckDB
};

class _Code {
  _Code(this.kind, this.text);

  final SqlTokenKind kind;

  /// Upper case for words.
  final String text;

  bool get isWord => kind == SqlTokenKind.keyword || kind == SqlTokenKind.identifier || kind == SqlTokenKind.function;
}

/// The change kind of one statement read with [dialect], or null when it
/// only reads. With [strict] false (another dialect's reading) only a
/// leading data-changing keyword counts: unknown kinds, unterminated quotes
/// and words further in are not reported.
String? _classify(String sql, SqlDialect dialect, {required bool strict}) {
  final tokens = tokenizeSql(sql, dialect: dialect);
  if (strict && tokens.any((SqlToken t) => !t.closed)) {
    return 'an unterminated quote or comment';
  }
  final code = <_Code>[
    for (final t in tokens)
      if (t.kind != SqlTokenKind.whitespace && t.kind != SqlTokenKind.comment)
        _Code(
          t.kind,
          t.kind == SqlTokenKind.string || t.kind == SqlTokenKind.quotedIdentifier ? '' : sql.substring(t.start, t.end).toUpperCase(),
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
    return strict ? 'a statement of an unknown kind' : null;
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
      if (prev == '.' || next == '.' || next == '(' || prev == 'ON' || prev == 'FOR') {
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

  if (!strict) {
    if (_changeKinds.contains(w)) {
      return w;
    }
    if (w == 'EXPLAIN' && (hasWord('ANALYZE') || hasWord('ANALYSE'))) {
      return 'EXPLAIN ANALYZE';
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
    return hasWord('ANALYZE') || hasWord('ANALYSE') ? 'EXPLAIN ANALYZE' : null;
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
    final name = word(first + 1);
    final tail = code.skip(first + 2).toList();
    // PRAGMA name, PRAGMA name(arg), PRAGMA schema.name: no `=`.
    final assigns = tail.any((_Code c) => c.text == '=');
    final dotted = tail.isNotEmpty && tail.first.text == '.';
    final pragma = dotted && tail.length > 1 ? tail[1].text : name;
    if (!assigns && pragma != null && _readPragmas.contains(pragma)) {
      return null;
    }
    return 'PRAGMA';
  }
  return w;
}
