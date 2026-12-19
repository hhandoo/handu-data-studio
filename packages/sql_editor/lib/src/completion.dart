import 'signature.dart';
import 'statements.dart';
import 'tokenizer.dart';

/// A table, view or other relation known to the completion catalog.
class SqlCatalogRelation {
  const SqlCatalogRelation({required this.name, this.schema, this.kind = 'table'});

  final String name;
  final String? schema;

  /// `table`, `view`, … as the connector reports it.
  final String kind;
}

class SqlCatalogColumn {
  const SqlCatalogColumn(this.name, [this.dataType = '']);

  final String name;
  final String dataType;
}

/// What completion knows about the target database. Columns are optional
/// per relation: a caller can load them lazily (see [referencedRelations])
/// and add them with [withColumns].
class SqlCatalog {
  SqlCatalog({
    this.schemas = const <String>[],
    this.relations = const <SqlCatalogRelation>[],
    Map<String, List<SqlCatalogColumn>>? columns,
    this.functions = const <SqlFunctionSignature>[],
  }) : columns = columns ?? <String, List<SqlCatalogColumn>>{};

  static final SqlCatalog empty = SqlCatalog();

  final List<String> schemas;
  final List<SqlCatalogRelation> relations;

  /// Columns keyed by [columnsKey] of the relation.
  final Map<String, List<SqlCatalogColumn>> columns;

  /// Functions defined in the database (for signature help), beside the
  /// built-in ones of [builtinSqlFunctions].
  final List<SqlFunctionSignature> functions;

  static String columnsKey(String? schema, String name) => '${schema?.toLowerCase() ?? ''}.${name.toLowerCase()}';

  SqlCatalog withColumns(String? schema, String name, List<SqlCatalogColumn> cols) => SqlCatalog(
    schemas: schemas,
    relations: relations,
    columns: <String, List<SqlCatalogColumn>>{...columns, columnsKey(schema, name): cols},
    functions: functions,
  );

  /// The relation a (possibly schema-qualified) reference names, if known.
  SqlCatalogRelation? resolve(String? schema, String name) {
    final n = name.toLowerCase();
    final s = schema?.toLowerCase();
    SqlCatalogRelation? loose;
    for (final r in relations) {
      if (r.name.toLowerCase() != n) {
        continue;
      }
      if (s == null || r.schema?.toLowerCase() == s) {
        if (s != null) {
          return r;
        }
        loose ??= r;
      }
    }
    return loose;
  }

  List<SqlCatalogColumn>? columnsOf(SqlCatalogRelation r) => columns[columnsKey(r.schema, r.name)];
}

enum SqlCompletionKind { column, table, view, schema, keyword }

class SqlCompletionItem {
  const SqlCompletionItem({required this.label, required this.insertText, required this.kind, this.detail = ''});

  final String label;
  final String insertText;
  final SqlCompletionKind kind;
  final String detail;

  @override
  String toString() => '$kind:$label';
}

/// Completion candidates and the text range they replace.
class SqlCompletionResult {
  const SqlCompletionResult({required this.replaceStart, required this.replaceEnd, required this.items});

  static const SqlCompletionResult none = SqlCompletionResult(replaceStart: 0, replaceEnd: 0, items: <SqlCompletionItem>[]);

  final int replaceStart;
  final int replaceEnd;
  final List<SqlCompletionItem> items;

  bool get isEmpty => items.isEmpty;
}

/// A relation referenced in a statement, with its alias if any.
class SqlRelationRef {
  const SqlRelationRef({required this.name, this.schema, this.alias});

  final String name;
  final String? schema;
  final String? alias;

  @override
  String toString() => '${schema == null ? '' : '$schema.'}$name${alias == null ? '' : ' $alias'}';
}

/// Quote style for inserted identifiers: double quotes (standard SQL,
/// PostgreSQL, DuckDB, SQLite) or backticks (MySQL, MariaDB).
enum SqlIdentifierQuote { doubleQuote, backtick }

final RegExp _plainIdent = RegExp(r'^[a-z_][a-z0-9_]*$');

/// [name] as it must be written: unchanged when it is a lower-case plain
/// identifier that is not a keyword, quoted otherwise (so `Orders` stays
/// `Orders` in PostgreSQL, which folds unquoted names to lower case).
String quoteIdentifierIfNeeded(String name, [SqlIdentifierQuote quote = SqlIdentifierQuote.doubleQuote]) {
  if (_plainIdent.hasMatch(name) && !sqlKeywords.contains(name)) {
    return name;
  }
  return switch (quote) {
    SqlIdentifierQuote.doubleQuote => '"${name.replaceAll('"', '""')}"',
    SqlIdentifierQuote.backtick => '`${name.replaceAll('`', '``')}`',
  };
}

String _unquote(String s) {
  if (s.length >= 2) {
    final q = s[0];
    if ((q == '"' || q == '`') && s.endsWith(q)) {
      return s.substring(1, s.length - 1).replaceAll('$q$q', q);
    }
  }
  return s;
}

bool _isName(SqlToken t) => t.kind == SqlTokenKind.identifier || t.kind == SqlTokenKind.quotedIdentifier || t.kind == SqlTokenKind.function;

const Set<String> _relationIntroducers = <String>{'from', 'join', 'into', 'update', 'table'};

/// Relations a statement refers to after `FROM`, `JOIN`, `INTO`, `UPDATE`
/// and `TABLE`, with aliases (`FROM sales.orders o`, `JOIN x AS y`) and
/// comma-separated lists (`FROM a, b`).
List<SqlRelationRef> referencedRelations(String statement) {
  final toks = tokenizeSql(statement).where((SqlToken t) => t.kind != SqlTokenKind.whitespace && t.kind != SqlTokenKind.comment).toList();
  String txt(SqlToken t) => statement.substring(t.start, t.end);
  bool kw(int i, String w) => i < toks.length && toks[i].kind == SqlTokenKind.keyword && txt(toks[i]).toLowerCase() == w;
  bool op(int i, String o) => i < toks.length && toks[i].kind == SqlTokenKind.operator && txt(toks[i]) == o;

  final out = <SqlRelationRef>[];
  var i = 0;
  while (i < toks.length) {
    final t = toks[i];
    final w = t.kind == SqlTokenKind.keyword ? txt(t).toLowerCase() : '';
    if (!_relationIntroducers.contains(w)) {
      i++;
      continue;
    }
    i++;
    // One or more comma-separated relations (comma lists only after FROM).
    while (i < toks.length && _isName(toks[i])) {
      var name = _unquote(txt(toks[i]));
      String? schema;
      i++;
      while (op(i, '.') && i + 1 < toks.length && _isName(toks[i + 1])) {
        schema = name;
        name = _unquote(txt(toks[i + 1]));
        i += 2;
      }
      if (op(i, '(')) {
        if (w == 'into') {
          out.add(SqlRelationRef(name: name, schema: schema)); // INSERT INTO t (columns)
        }
        break; // otherwise a table function, not a relation
      }
      String? alias;
      if (kw(i, 'as') && i + 1 < toks.length && _isName(toks[i + 1])) {
        alias = _unquote(txt(toks[i + 1]));
        i += 2;
      } else if (i < toks.length && _isName(toks[i])) {
        alias = _unquote(txt(toks[i]));
        i++;
      }
      out.add(SqlRelationRef(name: name, schema: schema, alias: alias));
      if (w == 'from' && op(i, ',')) {
        i++;
        continue;
      }
      break;
    }
  }
  return out;
}

const Set<String> _relationContext = <String>{'from', 'join', 'into', 'update', 'table'};

/// Completion at [offset] of [text].
///
/// After `qualifier.` it offers the columns of the relation or alias, or the
/// relations of the schema, the qualifier names. Otherwise it offers what
/// fits the word being typed: relations and schemas after `FROM`/`JOIN`/…,
/// else columns of the statement's relations, relations and keywords. With
/// nothing typed it offers nothing unless [explicit] (the user asked for
/// completion), so typing a space never opens a list.
SqlCompletionResult completeSql(
  String text,
  int offset,
  SqlCatalog catalog, {
  bool explicit = false,
  int limit = 60,
  SqlIdentifierQuote quote = SqlIdentifierQuote.doubleQuote,
}) {
  if (offset < 0 || offset > text.length) {
    return SqlCompletionResult.none;
  }
  // Never complete inside strings, comments or quoted identifiers.
  for (final t in tokenizeSql(text)) {
    if (t.start < offset &&
        offset < t.end &&
        t.kind != SqlTokenKind.whitespace &&
        t.kind != SqlTokenKind.identifier &&
        t.kind != SqlTokenKind.keyword &&
        t.kind != SqlTokenKind.function) {
      return SqlCompletionResult.none;
    }
    if (t.kind == SqlTokenKind.comment && t.start < offset && offset <= t.end && text.startsWith('--', t.start)) {
      return SqlCompletionResult.none;
    }
    if (t.start >= offset) {
      break;
    }
  }

  var start = offset;
  while (start > 0 && _identChar(text.codeUnitAt(start - 1))) {
    start--;
  }
  final prefix = text.substring(start, offset).toLowerCase();

  // Qualifier before a dot: `alias.`, `schema.`, `"Quoted".`.
  String? qualifier;
  if (start > 0 && text.codeUnitAt(start - 1) == 0x2E) {
    final q = _wordBefore(text, start - 1);
    qualifier = q == null ? null : _unquote(q);
  }
  if (prefix.isEmpty && qualifier == null && !explicit) {
    return SqlCompletionResult.none;
  }

  final stmts = splitSqlStatements(text);
  final stmt = statementAt(stmts, offset);
  final stmtText = stmt == null ? '' : text.substring(stmt.start, stmt.extent.clamp(stmt.start, text.length));
  final refs = referencedRelations(stmtText);

  final before = qualifier == null ? _keywordBefore(text, start) : null;
  final items = <SqlCompletionItem>[];
  final seen = <String>{};
  void add(String label, SqlCompletionKind kind, {String detail = '', String? insert}) {
    if (!label.toLowerCase().startsWith(prefix)) {
      return;
    }
    if (!seen.add('${kind.name}:$label')) {
      return;
    }
    items.add(SqlCompletionItem(label: label, insertText: insert ?? quoteIdentifierIfNeeded(label, quote), kind: kind, detail: detail));
  }

  void addColumnsOf(SqlCatalogRelation r) {
    for (final c in catalog.columnsOf(r) ?? const <SqlCatalogColumn>[]) {
      add(c.name, SqlCompletionKind.column, detail: c.dataType.isEmpty ? r.name : '${c.dataType} · ${r.name}');
    }
  }

  void addRelation(SqlCatalogRelation r) => add(
    r.name,
    r.kind == 'view' || r.kind == 'materialized_view' ? SqlCompletionKind.view : SqlCompletionKind.table,
    detail: r.schema ?? '',
  );

  if (qualifier != null) {
    final ql = qualifier.toLowerCase();
    // An alias, or a relation named directly.
    for (final ref in refs) {
      if (ref.alias?.toLowerCase() == ql || (ref.alias == null && ref.name.toLowerCase() == ql)) {
        final r = catalog.resolve(ref.schema, ref.name);
        if (r != null) {
          addColumnsOf(r);
        }
      }
    }
    final direct = catalog.resolve(null, qualifier);
    if (direct != null) {
      addColumnsOf(direct);
    }
    // A schema.
    for (final r in catalog.relations) {
      if (r.schema?.toLowerCase() == ql) {
        addRelation(r);
      }
    }
  } else {
    final wantsRelation = before != null && _relationContext.contains(before);
    if (!wantsRelation) {
      for (final ref in refs) {
        final r = catalog.resolve(ref.schema, ref.name);
        if (r != null) {
          addColumnsOf(r);
        }
      }
    }
    for (final r in catalog.relations) {
      addRelation(r);
    }
    for (final s in catalog.schemas) {
      add(s, SqlCompletionKind.schema);
    }
    if (!wantsRelation) {
      for (final k in sqlKeywords) {
        add(k.toUpperCase(), SqlCompletionKind.keyword, insert: k.toUpperCase());
      }
    }
  }

  // Exact-case prefix matches and shorter names first, within each kind.
  final order = qualifier != null
      ? <SqlCompletionKind>[SqlCompletionKind.column, SqlCompletionKind.table, SqlCompletionKind.view, SqlCompletionKind.schema]
      : (_relationContext.contains(before)
            ? <SqlCompletionKind>[SqlCompletionKind.table, SqlCompletionKind.view, SqlCompletionKind.schema]
            : <SqlCompletionKind>[
                SqlCompletionKind.column,
                SqlCompletionKind.table,
                SqlCompletionKind.view,
                SqlCompletionKind.keyword,
                SqlCompletionKind.schema,
              ]);
  items.sort((SqlCompletionItem a, SqlCompletionItem b) {
    final ka = order.indexOf(a.kind);
    final kb = order.indexOf(b.kind);
    if (ka != kb) {
      return ka.compareTo(kb);
    }
    return a.label.toLowerCase().compareTo(b.label.toLowerCase());
  });
  // Nothing to offer when the only candidate is exactly what was typed.
  if (items.length == 1 && items.single.label.toLowerCase() == prefix && !explicit) {
    return SqlCompletionResult.none;
  }
  return SqlCompletionResult(replaceStart: start, replaceEnd: offset, items: items.take(limit).toList());
}

bool _identChar(int c) =>
    (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || (c >= 0x30 && c <= 0x39) || c == 0x5F || c == 0x24 || c > 0x7F;

/// The identifier (or quoted identifier) that ends just before [end].
String? _wordBefore(String text, int end) {
  if (end <= 0) {
    return null;
  }
  final last = text.codeUnitAt(end - 1);
  if (last == 0x22 || last == 0x60) {
    final open = text.lastIndexOf(String.fromCharCode(last), end - 2);
    return open < 0 ? null : text.substring(open, end);
  }
  var s = end;
  while (s > 0 && _identChar(text.codeUnitAt(s - 1))) {
    s--;
  }
  return s == end ? null : text.substring(s, end);
}

/// The keyword just before [pos] (skipping whitespace and comments),
/// lower-cased, or null if the previous token is not a keyword.
String? _keywordBefore(String text, int pos) {
  final toks = tokenizeSql(text.substring(0, pos))
      .where((SqlToken t) => t.kind != SqlTokenKind.whitespace && t.kind != SqlTokenKind.comment)
      .toList();
  if (toks.isEmpty || toks.last.kind != SqlTokenKind.keyword) {
    return null;
  }
  return text.substring(toks.last.start, toks.last.end).toLowerCase();
}
