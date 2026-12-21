import 'tokenizer.dart';

/// One way to call a SQL function, for signature help.
///
/// A parameter ending in `...` may repeat: every argument from its position
/// on maps to it.
class SqlFunctionSignature {
  const SqlFunctionSignature(this.name, this.parameters, {this.returns = '', this.summary = ''});

  /// A signature from a connector's routine listing, whose detail is the
  /// argument list as the database prints it (`a integer, b text`).
  factory SqlFunctionSignature.fromDetail(String name, String detail) =>
      SqlFunctionSignature(name, splitTopLevel(detail).where((String p) => p.isNotEmpty).toList());

  final String name;
  final List<String> parameters;
  final String returns;
  final String summary;

  /// The parameter an argument at [index] fills, or -1 when there are more
  /// arguments than parameters.
  int parameterFor(int index) {
    if (index < parameters.length) {
      return index;
    }
    return parameters.isNotEmpty && parameters.last.endsWith('...') ? parameters.length - 1 : -1;
  }

  String get label => '$name(${parameters.join(', ')})${returns.isEmpty ? '' : ' → $returns'}';

  @override
  String toString() => label;
}

/// Signature help at a position: the call the cursor is in, its matching
/// signatures and which argument the cursor is on.
class SqlSignatureHelp {
  const SqlSignatureHelp({required this.name, required this.callStart, required this.argumentIndex, required this.signatures});

  /// The function name as written.
  final String name;

  /// Offset of the function name.
  final int callStart;

  /// Zero-based index of the argument the cursor is in.
  final int argumentIndex;

  /// Every known overload, the best fit first.
  final List<SqlFunctionSignature> signatures;

  SqlFunctionSignature get best => signatures.first;

  /// The parameter of [best] to highlight, or -1.
  int get activeParameter => best.parameterFor(argumentIndex);
}

/// Split [text] at commas outside parentheses, brackets and quotes.
List<String> splitTopLevel(String text) {
  final out = <String>[];
  var depth = 0;
  var start = 0;
  String? quote;
  for (var i = 0; i < text.length; i++) {
    final ch = text[i];
    if (quote != null) {
      if (ch == quote) {
        quote = null;
      }
      continue;
    }
    if (ch == "'" || ch == '"' || ch == '`') {
      quote = ch;
    } else if (ch == '(' || ch == '[') {
      depth++;
    } else if (ch == ')' || ch == ']') {
      depth--;
    } else if (ch == ',' && depth == 0) {
      out.add(text.substring(start, i).trim());
      start = i + 1;
    }
  }
  final last = text.substring(start).trim();
  if (last.isNotEmpty || out.isNotEmpty) {
    out.add(last);
  }
  return out;
}

/// The signature help for the innermost call around [offset] in [text],
/// or null when the cursor is not inside the parentheses of a known
/// function. Strings and comments are skipped, so commas and parentheses
/// in them do not count.
SqlSignatureHelp? signatureHelpAt(String text, int offset, Iterable<SqlFunctionSignature> functions) {
  if (offset < 0 || offset > text.length) {
    return null;
  }
  final tokens = tokenizeSql(text.substring(0, offset));
  // Each open parenthesis: the index of the token before it, and the
  // number of top-level commas seen inside it so far.
  final stack = <(int, int)>[];
  int? previous;
  for (var i = 0; i < tokens.length; i++) {
    final t = tokens[i];
    if (t.kind == SqlTokenKind.whitespace || t.kind == SqlTokenKind.comment) {
      continue;
    }
    if (t.kind == SqlTokenKind.operator) {
      final ch = text.substring(t.start, t.end);
      if (ch == '(') {
        stack.add((previous ?? -1, 0));
      } else if (ch == ')') {
        if (stack.isNotEmpty) {
          stack.removeLast();
        }
      } else if (ch == ',' && stack.isNotEmpty) {
        final (callee, commas) = stack.removeLast();
        stack.add((callee, commas + 1));
      } else if (ch == ';') {
        stack.clear(); // a new statement
      }
    }
    previous = i;
  }
  if (stack.isEmpty) {
    return null;
  }
  // A string still open at the cursor is an argument being typed: fine.
  final (callee, commas) = stack.last;
  if (callee < 0) {
    return null;
  }
  final nameToken = tokens[callee];
  if (nameToken.kind != SqlTokenKind.function && nameToken.kind != SqlTokenKind.identifier && nameToken.kind != SqlTokenKind.keyword) {
    return null;
  }
  final name = text.substring(nameToken.start, nameToken.end);
  final lower = name.toLowerCase();
  final matches = functions.where((SqlFunctionSignature f) => f.name.toLowerCase() == lower).toList();
  if (matches.isEmpty) {
    return null;
  }
  // Prefer the overloads that take this many arguments, fewest parameters first.
  matches.sort((SqlFunctionSignature a, SqlFunctionSignature b) {
    final fa = a.parameterFor(commas) >= 0 ? 0 : 1;
    final fb = b.parameterFor(commas) >= 0 ? 0 : 1;
    return fa != fb ? fa - fb : a.parameters.length - b.parameters.length;
  });
  return SqlSignatureHelp(name: name, callStart: nameToken.start, argumentIndex: commas, signatures: matches);
}

const List<SqlFunctionSignature> _common = <SqlFunctionSignature>[
  SqlFunctionSignature(
    'count',
    <String>['expression'],
    returns: 'integer',
    summary: 'Rows where expression is not NULL; count(*) counts all rows',
  ),
  SqlFunctionSignature('sum', <String>['expression'], summary: 'Sum of the non-NULL values'),
  SqlFunctionSignature('avg', <String>['expression'], summary: 'Average of the non-NULL values'),
  SqlFunctionSignature('min', <String>['expression'], summary: 'Smallest value'),
  SqlFunctionSignature('max', <String>['expression'], summary: 'Largest value'),
  SqlFunctionSignature('coalesce', <String>['value', 'value...'], summary: 'The first argument that is not NULL'),
  SqlFunctionSignature('nullif', <String>['value1', 'value2'], summary: 'NULL when value1 = value2, otherwise value1'),
  SqlFunctionSignature('abs', <String>['number'], summary: 'Absolute value'),
  SqlFunctionSignature('round', <String>['number'], summary: 'Rounded to the nearest integer'),
  SqlFunctionSignature('round', <String>['number', 'digits'], summary: 'Rounded to digits decimal places'),
  SqlFunctionSignature('lower', <String>['text'], returns: 'text', summary: 'Lower case'),
  SqlFunctionSignature('upper', <String>['text'], returns: 'text', summary: 'Upper case'),
  SqlFunctionSignature('length', <String>['text'], returns: 'integer', summary: 'Length of the text (MySQL: in bytes)'),
  SqlFunctionSignature('trim', <String>['text'], returns: 'text', summary: 'Without leading and trailing spaces'),
  SqlFunctionSignature('replace', <String>['text', 'from', 'to'], returns: 'text', summary: 'Every occurrence of from replaced by to'),
  SqlFunctionSignature('substr', <String>['text', 'start'], returns: 'text', summary: 'From position start (1-based) to the end'),
  SqlFunctionSignature(
    'substr',
    <String>['text', 'start', 'length'],
    returns: 'text',
    summary: 'length characters from position start (1-based)',
  ),
];

const List<SqlFunctionSignature> _postgresAndDuckDb = <SqlFunctionSignature>[
  SqlFunctionSignature('concat', <String>['value', 'value...'], returns: 'text', summary: 'The values joined as text; NULLs are skipped'),
  SqlFunctionSignature('date_trunc', <String>['part', 'timestamp'], summary: "Truncated to the unit part ('day', 'month', …)"),
  SqlFunctionSignature('string_agg', <String>['expression', 'delimiter'], returns: 'text', summary: 'Values joined with delimiter'),
  SqlFunctionSignature('now', <String>[], summary: 'The current date and time'),
];

const List<SqlFunctionSignature> _postgres = <SqlFunctionSignature>[
  SqlFunctionSignature('to_char', <String>['value', 'format'], returns: 'text', summary: 'A date, time or number formatted as text'),
  SqlFunctionSignature('generate_series', <String>['start', 'stop'], summary: 'Rows from start to stop'),
  SqlFunctionSignature('generate_series', <String>['start', 'stop', 'step'], summary: 'Rows from start to stop by step'),
];

const List<SqlFunctionSignature> _duckDb = <SqlFunctionSignature>[
  SqlFunctionSignature('strftime', <String>['timestamp', 'format'], returns: 'varchar', summary: 'A timestamp formatted as text'),
  SqlFunctionSignature('ifnull', <String>['expression', 'alternative'], summary: 'alternative when expression is NULL'),
  SqlFunctionSignature(
    'regexp_matches',
    <String>['text', 'pattern'],
    returns: 'boolean',
    summary: 'Whether text matches the regular expression',
  ),
  SqlFunctionSignature('read_csv', <String>['path', 'options...'], summary: 'Rows of a CSV file'),
  SqlFunctionSignature('read_parquet', <String>['path', 'options...'], summary: 'Rows of a Parquet file'),
];

const List<SqlFunctionSignature> _mysql = <SqlFunctionSignature>[
  SqlFunctionSignature('concat', <String>['value', 'value...'], summary: 'The values joined as text; NULL if any is NULL'),
  SqlFunctionSignature('ifnull', <String>['expression', 'alternative'], summary: 'alternative when expression is NULL'),
  SqlFunctionSignature('date_format', <String>['date', 'format'], summary: "A date formatted as text ('%Y-%m-%d', …)"),
  SqlFunctionSignature('datediff', <String>['date1', 'date2'], returns: 'integer', summary: 'Days from date2 to date1'),
  SqlFunctionSignature('group_concat', <String>['expression'], summary: 'Values joined with commas'),
  SqlFunctionSignature('now', <String>[], summary: 'The current date and time'),
];

const List<SqlFunctionSignature> _sqlite = <SqlFunctionSignature>[
  SqlFunctionSignature('ifnull', <String>['x', 'y'], summary: 'y when x is NULL'),
  SqlFunctionSignature('strftime', <String>['format', 'time', 'modifier...'], returns: 'text', summary: 'A time formatted as text'),
  SqlFunctionSignature('date', <String>['time', 'modifier...'], returns: 'text', summary: 'The date as YYYY-MM-DD'),
  SqlFunctionSignature('group_concat', <String>['expression'], returns: 'text', summary: 'Values joined with commas'),
  SqlFunctionSignature('group_concat', <String>['expression', 'separator'], returns: 'text', summary: 'Values joined with separator'),
];

/// Built-in functions for a driver token (`postgres`, `mysql`, `mariadb`,
/// `sqlite`, `duckdb`), or the common ones for an unknown driver. A curated
/// set of frequently used functions, not every function of the engine.
List<SqlFunctionSignature> builtinSqlFunctions(String? driver) => <SqlFunctionSignature>[
  ..._common,
  ...switch (driver) {
    'postgres' => <SqlFunctionSignature>[..._postgresAndDuckDb, ..._postgres],
    'duckdb' => <SqlFunctionSignature>[..._postgresAndDuckDb, ..._duckDb],
    'mysql' || 'mariadb' => _mysql,
    'sqlite' => _sqlite,
    _ => const <SqlFunctionSignature>[],
  },
];
