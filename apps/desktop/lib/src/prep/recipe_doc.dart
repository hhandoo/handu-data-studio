import 'dart:convert';

import 'package:material_ui/material_ui.dart';

/// A data preparation recipe as the app edits it: the JSON document of the
/// engine's `hds_prep::Recipe`, kept as maps so fields the app does not know
/// survive a round trip. Steps are `{"id", "enabled", "op", ...}` objects;
/// [stepSpecs] describes the parameters of each `op`.
class RecipeDoc {
  RecipeDoc._(this._json);

  factory RecipeDoc.fromJson(String json) {
    final decoded = jsonDecode(json);
    if (decoded is! Map<String, Object?>) {
      throw const FormatException('A recipe is a JSON object');
    }
    decoded['steps'] ??= <Object?>[];
    decoded['sources'] ??= <Object?>[];
    return RecipeDoc._(decoded);
  }

  final Map<String, Object?> _json;

  String get id => _json['id']! as String;
  String get name => _json['name'] as String? ?? '';
  set name(String v) => _json['name'] = v;
  String get description => _json['description'] as String? ?? '';
  set description(String v) => _json['description'] = v;

  /// The data the first step reads.
  Map<String, Object?> get input => _json['input']! as Map<String, Object?>;

  /// Further sources for join and union steps.
  List<Map<String, Object?>> get sources => (_json['sources']! as List<Object?>).cast<Map<String, Object?>>();

  List<Map<String, Object?>> get steps => (_json['steps']! as List<Object?>).cast<Map<String, Object?>>();

  /// The input or a further source with [id].
  Map<String, Object?>? source(String id) {
    if (input['id'] == id) {
      return input;
    }
    return sources.where((Map<String, Object?> s) => s['id'] == id).firstOrNull;
  }

  /// An id no step uses yet.
  String freshStepId() {
    final used = <Object?>{for (final s in steps) s['id']};
    var n = steps.length + 1;
    while (used.contains('s$n')) {
      n++;
    }
    return 's$n';
  }

  /// Sources that no step refers to any more, other than the input.
  List<String> unusedSources() {
    final used = <String>{
      for (final s in steps)
        if (s['op'] == 'join') s['source']! as String,
      for (final s in steps)
        if (s['op'] == 'union') ...(s['sources']! as List<Object?>).cast<String>(),
    };
    return <String>[
      for (final s in sources)
        if (!used.contains(s['id'])) s['id']! as String,
    ];
  }

  /// Canonical JSON: the same recipe always encodes to the same text, so
  /// comparisons detect real changes only.
  String toJson() => jsonEncode(_json);

  RecipeDoc copy() => RecipeDoc.fromJson(toJson());
}

/// What a source reads, so two entries for the same data can be told apart
/// from two different ones.
String sourceKey(Map<String, Object?> source) {
  if (source['table'] case final Map<String, Object?> t) {
    return 'table\u001f${t['connection_id']}\u001f${t['database']}\u001f${t['schema'] ?? ''}\u001f${t['name']}';
  }
  return 'file\u001f${source['path']}\u001f${source['sheet'] ?? ''}\u001f${source['format'] ?? ''}';
}

/// Whether [source] reads a table of a database connection.
bool isTableSource(Map<String, Object?> source) => source['table'] is Map<String, Object?>;

/// Where a source's rows come from: a file (and its sheet), or a table of a
/// connection, which [connectionName] names (the id when it returns null).
String sourceOrigin(Map<String, Object?> source, {String? Function(String id)? connectionName}) {
  if (source['table'] case final Map<String, Object?> t) {
    final id = t['connection_id'] as String? ?? '';
    final place = <Object?>[t['database'], t['schema'], t['name']].whereType<String>().where((String p) => p.isNotEmpty).join('.');
    return '${connectionName?.call(id) ?? id}  ·  $place';
  }
  final sheet = source['sheet'] as String? ?? '';
  return sheet.isEmpty ? '${source['path']}' : '${source['path']}  ·  $sheet';
}

// ---- step catalogue ---------------------------------------------------------------------

enum FieldKind {
  /// One column of the step's input.
  column,

  /// Several columns of the step's input, in order.
  columns,
  text,

  /// A non-negative whole number.
  integer,
  toggle,
  choice,

  /// A DuckDB type name, typed or picked.
  type,

  /// Text where empty means "no value" (stored as null).
  optionalText,

  /// SQL: an expression or a query.
  code,

  /// One further source (joins).
  source,

  /// Several further sources (unions).
  sources,

  /// A list of objects described by [FieldSpec.item].
  list,
}

typedef StepPredicate = bool Function(Map<String, Object?> step);

class FieldSpec {
  const FieldSpec(
    this.key,
    this.label,
    this.kind, {
    this.options = const <(String, String)>[],
    this.item = const <FieldSpec>[],
    this.hint,
    this.visible,
    this.ofJoined = false,
    this.newItem,
    this.addLabel,
  });

  final String key;
  final String label;
  final FieldKind kind;

  /// `(value, label)` for [FieldKind.choice].
  final List<(String, String)> options;

  /// The fields of one entry of a [FieldKind.list].
  final List<FieldSpec> item;
  final String? hint;

  /// Shown only when this holds for the step (or the list entry).
  final StepPredicate? visible;

  /// A column of the joined source rather than of the step's input.
  final bool ofJoined;

  /// A fresh entry for a [FieldKind.list].
  final Map<String, Object?> Function()? newItem;
  final String? addLabel;

  bool shows(Map<String, Object?> obj) => visible?.call(obj) ?? true;
}

class StepSpec {
  const StepSpec({
    required this.op,
    required this.label,
    required this.group,
    required this.icon,
    required this.help,
    required this.fields,
    required this.defaults,
    this.onChange,
  });

  final String op;
  final String label;
  final String group;
  final IconData icon;
  final String help;
  final List<FieldSpec> fields;

  /// The parameters of a new step (without `id`, `enabled` and `op`).
  final Map<String, Object?> Function() defaults;

  /// Tidies the step after [key] changed, e.g. dropping parameters of the
  /// text operation that is no longer chosen.
  final void Function(Map<String, Object?> step, String key)? onChange;
}

const List<(String, String)> compareOps = <(String, String)>[
  ('eq', '='),
  ('ne', '≠'),
  ('lt', '<'),
  ('le', '≤'),
  ('gt', '>'),
  ('ge', '≥'),
  ('contains', 'contains'),
  ('not_contains', 'does not contain'),
  ('starts_with', 'starts with'),
  ('ends_with', 'ends with'),
  ('matches', 'matches regex'),
  ('is_null', 'is missing'),
  ('not_null', 'is not missing'),
];

bool _hasValue(Map<String, Object?> o) => o['op'] != 'is_null' && o['op'] != 'not_null';

const List<(String, String)> aggFunctions = <(String, String)>[
  ('count', 'Count rows'),
  ('count_distinct', 'Count distinct'),
  ('sum', 'Sum'),
  ('avg', 'Average'),
  ('min', 'Minimum'),
  ('max', 'Maximum'),
  ('median', 'Median'),
  ('first', 'First'),
];

/// Common DuckDB types offered by type fields; others can be typed.
const List<String> commonTypes = <String>[
  'VARCHAR',
  'INTEGER',
  'BIGINT',
  'DOUBLE',
  'DECIMAL(18,2)',
  'BOOLEAN',
  'DATE',
  'TIMESTAMP',
  'TIME',
];

const Map<String, List<String>> _textOpParams = <String, List<String>>{
  'replace': <String>['find', 'with'],
  'regex_replace': <String>['pattern', 'with'],
  'substring': <String>['start', 'length'],
  'split_part': <String>['delimiter', 'index'],
  'pad_left': <String>['length', 'fill'],
};

const Map<String, Object?> _textOpDefaults = <String, Object?>{
  'find': '',
  'with': '',
  'pattern': '',
  'start': 1,
  'length': 0,
  'delimiter': ',',
  'index': 1,
  'fill': '0',
};

void _tidyText(Map<String, Object?> step, String key) {
  if (key != 'text_op') {
    return;
  }
  final keep = _textOpParams[step['text_op']] ?? const <String>[];
  for (final k in _textOpDefaults.keys) {
    if (keep.contains(k)) {
      step[k] ??= _textOpDefaults[k];
    } else {
      step.remove(k);
    }
  }
  if (step['text_op'] == 'pad_left' && step['length'] == 0) {
    step['length'] = 2;
  }
}

bool _windowNeedsColumn(Map<String, Object?> s) => const <String>{'lag', 'lead', 'running_sum', 'running_avg'}.contains(s['function']);

Map<String, Object?> _sortKey() => <String, Object?>{'column': '', 'descending': false};

/// Every step the engine can run, in the order of the "Add step" menu.
final List<StepSpec> stepSpecs = <StepSpec>[
  // Columns -------------------------------------------------------------------------------
  StepSpec(
    op: 'select',
    label: 'Keep columns',
    group: 'Columns',
    icon: Icons.view_column_outlined,
    help: 'Keep only these columns, in this order.',
    fields: const <FieldSpec>[FieldSpec('columns', 'Columns', FieldKind.columns)],
    defaults: () => <String, Object?>{'columns': <Object?>[]},
  ),
  StepSpec(
    op: 'remove',
    label: 'Remove columns',
    group: 'Columns',
    icon: Icons.remove_circle_outline,
    help: 'Drop these columns.',
    fields: const <FieldSpec>[FieldSpec('columns', 'Columns', FieldKind.columns)],
    defaults: () => <String, Object?>{'columns': <Object?>[]},
  ),
  StepSpec(
    op: 'rename',
    label: 'Rename columns',
    group: 'Columns',
    icon: Icons.drive_file_rename_outline,
    help: 'Give columns new names.',
    fields: <FieldSpec>[
      FieldSpec(
        'renames',
        'Renames',
        FieldKind.list,
        addLabel: 'Add rename',
        newItem: () => <String, Object?>{'from': '', 'to': ''},
        item: const <FieldSpec>[FieldSpec('from', 'Column', FieldKind.column), FieldSpec('to', 'New name', FieldKind.text)],
      ),
    ],
    defaults: () => <String, Object?>{
      'renames': <Object?>[
        <String, Object?>{'from': '', 'to': ''},
      ],
    },
  ),
  StepSpec(
    op: 'cast',
    label: 'Change type',
    group: 'Columns',
    icon: Icons.swap_horiz,
    help: 'Convert a column to another type.',
    fields: const <FieldSpec>[
      FieldSpec('column', 'Column', FieldKind.column),
      FieldSpec('to', 'New type', FieldKind.type),
      FieldSpec(
        'on_error',
        'Values that do not convert',
        FieldKind.choice,
        options: <(String, String)>[('null', 'Become missing (NULL)'), ('fail', 'Stop with an error')],
      ),
    ],
    defaults: () => <String, Object?>{'column': '', 'to': 'VARCHAR', 'on_error': 'null'},
  ),
  StepSpec(
    op: 'calculated',
    label: 'Calculated column',
    group: 'Columns',
    icon: Icons.functions,
    help: 'A new column from a DuckDB SQL expression over the row, e.g. price * quantity.',
    fields: const <FieldSpec>[
      FieldSpec('name', 'New column', FieldKind.text),
      FieldSpec('expression', 'Expression', FieldKind.code, hint: 'price * quantity'),
    ],
    defaults: () => <String, Object?>{'name': 'new_column', 'expression': ''},
  ),
  StepSpec(
    op: 'conditional',
    label: 'Conditional column',
    group: 'Columns',
    icon: Icons.alt_route,
    help: 'A new column whose value comes from the first rule that matches.',
    fields: <FieldSpec>[
      const FieldSpec('name', 'New column', FieldKind.text),
      FieldSpec(
        'rules',
        'Rules',
        FieldKind.list,
        addLabel: 'Add rule',
        newItem: () => <String, Object?>{'column': '', 'op': 'eq', 'value': '', 'result': ''},
        item: const <FieldSpec>[
          FieldSpec('column', 'If column', FieldKind.column),
          FieldSpec('op', 'Is', FieldKind.choice, options: compareOps),
          FieldSpec('value', 'Value', FieldKind.text, visible: _hasValue),
          FieldSpec('result', 'Then', FieldKind.text),
        ],
      ),
      const FieldSpec('otherwise', 'Otherwise', FieldKind.optionalText, hint: 'Empty: missing (NULL)'),
      const FieldSpec('result_type', 'Result type', FieldKind.type, hint: 'Empty: text'),
    ],
    defaults: () => <String, Object?>{
      'name': 'category',
      'rules': <Object?>[
        <String, Object?>{'column': '', 'op': 'eq', 'value': '', 'result': ''},
      ],
      'otherwise': null,
      'result_type': '',
    },
  ),
  // Rows ----------------------------------------------------------------------------------
  StepSpec(
    op: 'filter',
    label: 'Filter rows',
    group: 'Rows',
    icon: Icons.filter_alt_outlined,
    help: 'Keep the rows that meet the conditions.',
    fields: <FieldSpec>[
      const FieldSpec(
        'match',
        'Keep rows that meet',
        FieldKind.choice,
        options: <(String, String)>[('all', 'All conditions'), ('any', 'Any condition')],
      ),
      FieldSpec(
        'conditions',
        'Conditions',
        FieldKind.list,
        addLabel: 'Add condition',
        newItem: () => <String, Object?>{'column': '', 'op': 'eq', 'value': ''},
        item: const <FieldSpec>[
          FieldSpec('column', 'Column', FieldKind.column),
          FieldSpec('op', 'Is', FieldKind.choice, options: compareOps),
          FieldSpec('value', 'Value', FieldKind.text, visible: _hasValue),
        ],
      ),
    ],
    defaults: () => <String, Object?>{
      'match': 'all',
      'conditions': <Object?>[
        <String, Object?>{'column': '', 'op': 'eq', 'value': ''},
      ],
    },
  ),
  StepSpec(
    op: 'sort',
    label: 'Sort rows',
    group: 'Rows',
    icon: Icons.sort,
    help: 'Order the rows. Missing values sort last.',
    fields: <FieldSpec>[
      const FieldSpec(
        'keys',
        'Sort by',
        FieldKind.list,
        addLabel: 'Add sort column',
        newItem: _sortKey,
        item: <FieldSpec>[FieldSpec('column', 'Column', FieldKind.column), FieldSpec('descending', 'Descending', FieldKind.toggle)],
      ),
    ],
    defaults: () => <String, Object?>{
      'keys': <Object?>[_sortKey()],
    },
  ),
  StepSpec(
    op: 'distinct',
    label: 'Remove duplicates',
    group: 'Rows',
    icon: Icons.filter_1_outlined,
    help: 'Remove repeated rows. With columns chosen, rows are duplicates when those columns match, and the first is kept.',
    fields: const <FieldSpec>[FieldSpec('columns', 'Compare columns (empty: all)', FieldKind.columns)],
    defaults: () => <String, Object?>{'columns': <Object?>[]},
  ),
  StepSpec(
    op: 'drop_nulls',
    label: 'Remove rows with missing values',
    group: 'Rows',
    icon: Icons.playlist_remove,
    help: 'Remove rows with a missing (NULL) value in any of these columns.',
    fields: const <FieldSpec>[FieldSpec('columns', 'Columns (empty: all)', FieldKind.columns)],
    defaults: () => <String, Object?>{'columns': <Object?>[]},
  ),
  // Clean ---------------------------------------------------------------------------------
  StepSpec(
    op: 'fill_null',
    label: 'Fill missing values',
    group: 'Clean',
    icon: Icons.format_color_fill,
    help: 'Replace missing (NULL) values.',
    fields: <FieldSpec>[
      const FieldSpec('columns', 'Columns', FieldKind.columns),
      const FieldSpec(
        'with',
        'Fill with',
        FieldKind.choice,
        options: <(String, String)>[
          ('value', 'A value'),
          ('mean', 'The column average'),
          ('median', 'The column median'),
          ('mode', 'The most common value'),
        ],
      ),
      FieldSpec('value', 'Value', FieldKind.text, visible: (Map<String, Object?> s) => s['with'] == 'value'),
    ],
    defaults: () => <String, Object?>{'columns': <Object?>[], 'with': 'value', 'value': ''},
  ),
  StepSpec(
    op: 'text',
    label: 'Text transform',
    group: 'Clean',
    icon: Icons.text_fields,
    help: 'Trim, change case, replace, split or pad text.',
    onChange: _tidyText,
    fields: <FieldSpec>[
      const FieldSpec('column', 'Column', FieldKind.column),
      const FieldSpec(
        'text_op',
        'Operation',
        FieldKind.choice,
        options: <(String, String)>[
          ('trim', 'Trim spaces'),
          ('upper', 'UPPER CASE'),
          ('lower', 'lower case'),
          ('collapse_spaces', 'Collapse spaces'),
          ('replace', 'Replace text'),
          ('regex_replace', 'Replace regex'),
          ('substring', 'Substring'),
          ('split_part', 'Split and take part'),
          ('pad_left', 'Pad on the left'),
          ('length', 'Length'),
        ],
      ),
      FieldSpec('find', 'Find', FieldKind.text, visible: (Map<String, Object?> s) => s['text_op'] == 'replace'),
      FieldSpec('pattern', 'Pattern', FieldKind.text, visible: (Map<String, Object?> s) => s['text_op'] == 'regex_replace'),
      FieldSpec(
        'with',
        'Replace with',
        FieldKind.text,
        visible: (Map<String, Object?> s) => s['text_op'] == 'replace' || s['text_op'] == 'regex_replace',
      ),
      FieldSpec('start', 'Start (from 1)', FieldKind.integer, visible: (Map<String, Object?> s) => s['text_op'] == 'substring'),
      FieldSpec(
        'length',
        'Length',
        FieldKind.integer,
        hint: 'For substrings, 0 takes the rest',
        visible: (Map<String, Object?> s) => s['text_op'] == 'substring' || s['text_op'] == 'pad_left',
      ),
      FieldSpec('delimiter', 'Delimiter', FieldKind.text, visible: (Map<String, Object?> s) => s['text_op'] == 'split_part'),
      FieldSpec('index', 'Part (from 1)', FieldKind.integer, visible: (Map<String, Object?> s) => s['text_op'] == 'split_part'),
      FieldSpec('fill', 'Pad with', FieldKind.text, visible: (Map<String, Object?> s) => s['text_op'] == 'pad_left'),
      const FieldSpec('new_column', 'Write to new column', FieldKind.text, hint: 'Empty: replace the column'),
    ],
    defaults: () => <String, Object?>{'column': '', 'text_op': 'trim', 'new_column': ''},
  ),
  StepSpec(
    op: 'date',
    label: 'Date and time',
    group: 'Clean',
    icon: Icons.event_outlined,
    help: 'Take part of a date, format it as text, or parse text as a timestamp.',
    fields: <FieldSpec>[
      const FieldSpec('column', 'Column', FieldKind.column),
      const FieldSpec(
        'part',
        'Result',
        FieldKind.choice,
        options: <(String, String)>[
          ('year', 'Year'),
          ('quarter', 'Quarter'),
          ('month', 'Month'),
          ('day', 'Day'),
          ('weekday', 'Weekday (0 = Sunday)'),
          ('hour', 'Hour'),
          ('minute', 'Minute'),
          ('date', 'Date without time'),
          ('start_of_month', 'Start of month'),
          ('start_of_year', 'Start of year'),
          ('format', 'Format as text'),
          ('parse', 'Parse text'),
        ],
      ),
      FieldSpec(
        'pattern',
        'Pattern',
        FieldKind.text,
        hint: 'strftime, e.g. %Y-%m-%d',
        visible: (Map<String, Object?> s) => s['part'] == 'format' || s['part'] == 'parse',
      ),
      const FieldSpec('new_column', 'Write to new column', FieldKind.text, hint: 'Empty: replace the column'),
    ],
    defaults: () => <String, Object?>{'column': '', 'part': 'year', 'pattern': '', 'new_column': ''},
  ),
  StepSpec(
    op: 'replace_values',
    label: 'Replace values',
    group: 'Clean',
    icon: Icons.find_replace,
    help: 'Replace exact values in a column, e.g. to standardise spellings.',
    fields: <FieldSpec>[
      const FieldSpec('column', 'Column', FieldKind.column),
      FieldSpec(
        'mappings',
        'Replacements',
        FieldKind.list,
        addLabel: 'Add replacement',
        newItem: () => <String, Object?>{'from': '', 'to': ''},
        item: const <FieldSpec>[FieldSpec('from', 'Value', FieldKind.text), FieldSpec('to', 'Becomes', FieldKind.text)],
      ),
    ],
    defaults: () => <String, Object?>{
      'column': '',
      'mappings': <Object?>[
        <String, Object?>{'from': '', 'to': ''},
      ],
    },
  ),
  // Reshape -------------------------------------------------------------------------------
  StepSpec(
    op: 'group_by',
    label: 'Group and aggregate',
    group: 'Reshape',
    icon: Icons.workspaces_outline,
    help: 'One row per combination of the key columns, with totals.',
    fields: <FieldSpec>[
      const FieldSpec('keys', 'Group by', FieldKind.columns),
      FieldSpec(
        'aggregations',
        'Aggregations',
        FieldKind.list,
        addLabel: 'Add aggregation',
        newItem: () => <String, Object?>{'function': 'count', 'column': '', 'name': 'count'},
        item: <FieldSpec>[
          const FieldSpec('function', 'Function', FieldKind.choice, options: aggFunctions),
          FieldSpec('column', 'Of column', FieldKind.column, visible: (Map<String, Object?> a) => a['function'] != 'count'),
          const FieldSpec('name', 'As', FieldKind.text),
        ],
      ),
    ],
    defaults: () => <String, Object?>{
      'keys': <Object?>[],
      'aggregations': <Object?>[
        <String, Object?>{'function': 'count', 'column': '', 'name': 'count'},
      ],
    },
  ),
  StepSpec(
    op: 'pivot',
    label: 'Pivot',
    group: 'Reshape',
    icon: Icons.pivot_table_chart_outlined,
    help: 'Turn the values of a column into columns.',
    fields: const <FieldSpec>[
      FieldSpec('column', 'Values become columns', FieldKind.column),
      FieldSpec('value', 'Cell value from', FieldKind.column),
      FieldSpec('function', 'Aggregate with', FieldKind.choice, options: aggFunctions),
      FieldSpec('group_by', 'Rows (empty: every other column)', FieldKind.columns),
    ],
    defaults: () => <String, Object?>{'column': '', 'value': '', 'function': 'sum', 'group_by': <Object?>[], 'values': <Object?>[]},
  ),
  StepSpec(
    op: 'unpivot',
    label: 'Unpivot',
    group: 'Reshape',
    icon: Icons.table_rows_outlined,
    help: 'Turn columns into name and value rows.',
    fields: const <FieldSpec>[
      FieldSpec('columns', 'Columns', FieldKind.columns),
      FieldSpec('name_column', 'Name column', FieldKind.text),
      FieldSpec('value_column', 'Value column', FieldKind.text),
    ],
    defaults: () => <String, Object?>{'columns': <Object?>[], 'name_column': 'name', 'value_column': 'value'},
  ),
  StepSpec(
    op: 'window',
    label: 'Window and rank',
    group: 'Reshape',
    icon: Icons.leaderboard_outlined,
    help: 'Row numbers, ranks, previous and next values, and running totals.',
    fields: <FieldSpec>[
      const FieldSpec('name', 'New column', FieldKind.text),
      const FieldSpec(
        'function',
        'Function',
        FieldKind.choice,
        options: <(String, String)>[
          ('row_number', 'Row number'),
          ('rank', 'Rank'),
          ('dense_rank', 'Dense rank'),
          ('percent_rank', 'Percent rank'),
          ('ntile', 'Bucket (ntile)'),
          ('lag', 'Previous value'),
          ('lead', 'Next value'),
          ('running_sum', 'Running sum'),
          ('running_avg', 'Running average'),
          ('running_count', 'Running count'),
        ],
      ),
      const FieldSpec('column', 'Of column', FieldKind.column, visible: _windowNeedsColumn),
      FieldSpec(
        'n',
        'N',
        FieldKind.integer,
        hint: 'Buckets for ntile; rows back or ahead for previous and next',
        visible: (Map<String, Object?> s) => const <String>{'ntile', 'lag', 'lead'}.contains(s['function']),
      ),
      const FieldSpec('partition_by', 'Restart for each', FieldKind.columns),
      const FieldSpec(
        'order_by',
        'Order by',
        FieldKind.list,
        addLabel: 'Add order column',
        newItem: _sortKey,
        item: <FieldSpec>[FieldSpec('column', 'Column', FieldKind.column), FieldSpec('descending', 'Descending', FieldKind.toggle)],
      ),
    ],
    defaults: () => <String, Object?>{
      'name': 'row_number',
      'function': 'row_number',
      'column': '',
      'partition_by': <Object?>[],
      'order_by': <Object?>[_sortKey()],
      'n': 1,
    },
  ),
  // Combine -------------------------------------------------------------------------------
  StepSpec(
    op: 'join',
    label: 'Join',
    group: 'Combine',
    icon: Icons.join_inner,
    help: 'Combine with another data file by matching columns.',
    fields: <FieldSpec>[
      const FieldSpec('source', 'With', FieldKind.source),
      const FieldSpec(
        'kind',
        'Kind',
        FieldKind.choice,
        options: <(String, String)>[
          ('inner', 'Inner: rows with a match'),
          ('left', 'Left: every input row'),
          ('right', 'Right: every joined row'),
          ('full', 'Full outer: every row'),
          ('cross', 'Cross: every combination'),
          ('semi', 'Semi: input rows with a match'),
          ('anti', 'Anti: input rows without a match'),
        ],
      ),
      FieldSpec(
        'on',
        'Match',
        FieldKind.list,
        addLabel: 'Add key',
        newItem: () => <String, Object?>{'left': '', 'right': ''},
        visible: (Map<String, Object?> s) => s['kind'] != 'cross',
        item: const <FieldSpec>[
          FieldSpec('left', 'Input column', FieldKind.column),
          FieldSpec('right', 'Equals joined column', FieldKind.column, ofJoined: true),
        ],
      ),
      FieldSpec(
        'prefix',
        'Prefix joined columns',
        FieldKind.text,
        hint: 'Empty: keep names',
        visible: (Map<String, Object?> s) => s['kind'] != 'semi' && s['kind'] != 'anti',
      ),
    ],
    defaults: () => <String, Object?>{
      'source': '',
      'kind': 'left',
      'on': <Object?>[
        <String, Object?>{'left': '', 'right': ''},
      ],
      'prefix': '',
    },
  ),
  StepSpec(
    op: 'union',
    label: 'Append rows',
    group: 'Combine',
    icon: Icons.playlist_add,
    help: 'Add the rows of other data files, matching columns by name.',
    fields: const <FieldSpec>[
      FieldSpec('sources', 'Files', FieldKind.sources),
      FieldSpec('distinct', 'Remove duplicate rows', FieldKind.toggle),
    ],
    defaults: () => <String, Object?>{'sources': <Object?>[], 'distinct': false},
  ),
  // Advanced ------------------------------------------------------------------------------
  StepSpec(
    op: 'sql',
    label: 'Custom SQL',
    group: 'Advanced',
    icon: Icons.code,
    help: 'A read-only DuckDB query over the previous step, which it reads as "input".',
    fields: const <FieldSpec>[FieldSpec('query', 'Query', FieldKind.code, hint: 'SELECT * FROM input')],
    defaults: () => <String, Object?>{'query': 'SELECT *\nFROM input'},
  ),
];

/// Transform kinds that are planned and shown disabled in the menu.
const List<(String, String)> plannedSteps = <(String, String)>[
  ('Python transform', 'Planned for a later release'),
  ('Spark transform', 'Planned for a later release'),
];

StepSpec? specFor(String? op) => stepSpecs.where((StepSpec s) => s.op == op).firstOrNull;

/// A new step of [op] with id [id].
Map<String, Object?> newStep(String op, String id) {
  final spec = specFor(op);
  if (spec == null) {
    throw ArgumentError('unknown step "$op"');
  }
  return <String, Object?>{'id': id, 'enabled': true, 'op': op, ...spec.defaults()};
}

String _opLabel(List<(String, String)> options, Object? value) =>
    options.where(((String, String) o) => o.$1 == value).map(((String, String) o) => o.$2).firstOrNull ?? '$value';

String _names(Object? list) {
  final l = (list as List<Object?>? ?? const <Object?>[]).map((Object? v) => '$v').where((String v) => v.isNotEmpty).toList();
  if (l.isEmpty) {
    return '';
  }
  return l.length <= 3 ? l.join(', ') : '${l.take(3).join(', ')} +${l.length - 3}';
}

List<Map<String, Object?>> _items(Object? list) => (list as List<Object?>? ?? const <Object?>[]).cast<Map<String, Object?>>();

String _condition(Map<String, Object?> c) =>
    '${c['column']} ${_opLabel(compareOps, c['op'])}${_hasValue(c) ? ' ${(c['value'] ?? '').toString().isEmpty ? "''" : c['value']}' : ''}';

/// One line saying what a step does, for the step list.
String describeStep(Map<String, Object?> s, RecipeDoc recipe) {
  String src(Object? id) => recipe.source('$id')?['name'] as String? ?? '?';
  return switch (s['op']) {
    'select' => _names(s['columns']),
    'remove' => _names(s['columns']),
    'rename' => _items(s['renames']).map((Map<String, Object?> r) => '${r['from']} → ${r['to']}').join(', '),
    'cast' => '${s['column']} to ${s['to']}',
    'calculated' => '${s['name']} = ${s['expression']}'.replaceAll('\n', ' '),
    'conditional' => '${s['name']} from ${_items(s['rules']).length} rule(s)',
    'filter' => _items(s['conditions']).map(_condition).join(s['match'] == 'any' ? ' or ' : ' and '),
    'sort' => _items(s['keys']).map((Map<String, Object?> k) => '${k['column']}${k['descending'] == true ? ' ↓' : ' ↑'}').join(', '),
    'distinct' => _names(s['columns']).isEmpty ? 'whole rows' : 'by ${_names(s['columns'])}',
    'drop_nulls' => _names(s['columns']).isEmpty ? 'any column' : _names(s['columns']),
    'fill_null' => '${_names(s['columns'])} with ${s['with'] == 'value' ? "'${s['value']}'" : s['with']}',
    'text' => '${s['column']}: ${_opLabel(specFor('text')!.fields[1].options, s['text_op'])}',
    'date' => '${s['column']}: ${_opLabel(specFor('date')!.fields[1].options, s['part'])}',
    'replace_values' => '${s['column']}: ${_items(s['mappings']).length} replacement(s)',
    'group_by' =>
      '${_names(s['keys']).isEmpty ? 'all rows' : 'by ${_names(s['keys'])}'}: '
          '${_items(s['aggregations']).map((Map<String, Object?> a) => a['name']).join(', ')}',
    'pivot' => '${s['column']} × ${s['function']}(${s['value']})',
    'unpivot' => '${_names(s['columns'])} → ${s['name_column']}, ${s['value_column']}',
    'window' => '${s['name']} = ${s['function']}',
    'join' => '${_opLabel(specFor('join')!.fields[1].options, s['kind']).split(':').first} with ${src(s['source'])}',
    'union' => (s['sources'] as List<Object?>? ?? const <Object?>[]).map(src).join(', '),
    'sql' => (s['query'] as String? ?? '').replaceAll(RegExp(r'\s+'), ' ').trim(),
    _ => '',
  };
}
