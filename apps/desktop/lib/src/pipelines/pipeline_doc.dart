import 'dart:convert';

import 'package:flutter/foundation.dart' show TargetPlatform, defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

/// A pipeline document as the app edits it: the JSON map the engine reads
/// (`hds_runtime::Pipeline`), so fields the app does not know survive.
class PipelineDoc {
  PipelineDoc.fromJson(String json) : _json = jsonDecode(json) as Map<String, Object?> {
    _json['activities'] ??= <Object?>[];
    _json['variables'] ??= <String, Object?>{};
  }

  final Map<String, Object?> _json;

  String get id => _json['id']! as String;
  String get name => _json['name'] as String? ?? '';
  set name(String v) => _json['name'] = v;
  int get maxParallel => (_json['max_parallel'] as num?)?.toInt() ?? 4;
  set maxParallel(int v) => _json['max_parallel'] = v;

  List<Map<String, Object?>> get activities => (_json['activities']! as List<Object?>).cast<Map<String, Object?>>();
  Map<String, Object?> get variables => _json['variables']! as Map<String, Object?>;

  Map<String, Object?>? activity(String id) => activities.where((Map<String, Object?> a) => a['id'] == id).firstOrNull;

  /// Activities [id] depends on, with their conditions.
  static List<Map<String, Object?>> dependencies(Map<String, Object?> a) =>
      (a['depends_on'] as List<Object?>? ?? const <Object?>[]).cast<Map<String, Object?>>();

  /// An id no activity uses yet, based on the activity type.
  String freshActivityId(String type) {
    final used = <Object?>{for (final a in activities) a['id']};
    var n = 1;
    while (used.contains('${type}_$n')) {
      n++;
    }
    return '${type}_$n';
  }

  /// Where the canvas draws [id]: its saved position, or a place in a grid
  /// by dependency depth.
  Offset positionOf(String id) {
    final p = (_json['layout'] as Map<String, Object?>?)?[id];
    if (p is Map<String, Object?>) {
      return Offset((p['x'] as num?)?.toDouble() ?? 0, (p['y'] as num?)?.toDouble() ?? 0);
    }
    final depth = _depth(id, <String>{});
    final sameDepth = activities.where((Map<String, Object?> a) => _depth(a['id']! as String, <String>{}) == depth).toList();
    final row = sameDepth.indexWhere((Map<String, Object?> a) => a['id'] == id);
    return Offset(40 + depth * 240.0, 40 + row.clamp(0, 1 << 20) * 110.0);
  }

  int _depth(String id, Set<String> seen) {
    final a = activity(id);
    if (a == null || !seen.add(id)) {
      return 0;
    }
    var d = 0;
    for (final dep in dependencies(a)) {
      final n = _depth(dep['activity']! as String, seen) + 1;
      if (n > d) {
        d = n;
      }
    }
    seen.remove(id);
    return d;
  }

  void setPosition(String id, Offset at) {
    final layout = (_json['layout'] as Map<String, Object?>?) ?? <String, Object?>{};
    _json['layout'] = layout;
    layout[id] = <String, Object?>{'x': at.dx.roundToDouble(), 'y': at.dy.roundToDouble()};
  }

  /// Drop the activity, the dependencies on it and its position.
  void removeActivity(String id) {
    activities.removeWhere((Map<String, Object?> a) => a['id'] == id);
    for (final a in activities) {
      final deps = a['depends_on'] as List<Object?>?;
      deps?.removeWhere((Object? d) => (d as Map<String, Object?>?)?['activity'] == id);
      if (deps != null && deps.isEmpty) {
        a.remove('depends_on');
      }
    }
    (_json['layout'] as Map<String, Object?>?)?.remove(id);
  }

  /// Canonical JSON, so comparisons detect real changes only.
  String toJson() => jsonEncode(_json);

  PipelineDoc copy() => PipelineDoc.fromJson(toJson());
}

/// One kind of activity: its label, icon and starting parameters.
class ActivityType {
  const ActivityType(this.type, this.label, this.icon, this.summary, this.defaults);

  final String type;
  final String label;
  final IconData icon;
  final String summary;
  final Map<String, Object?> Function() defaults;
}

final List<ActivityType> activityTypes = <ActivityType>[
  ActivityType(
    'sql',
    'SQL script',
    Icons.code,
    'Run statements on a connection or on Local DuckDB',
    () => <String, Object?>{'connection_id': '', 'database': '', 'sql': ''},
  ),
  ActivityType(
    'copy',
    'Copy to file',
    Icons.file_download_outlined,
    'Write the result of a query to CSV, JSON Lines or Parquet',
    () => <String, Object?>{'connection_id': '', 'database': '', 'sql': '', 'dest': '', 'format': 'csv', 'overwrite': false},
  ),
  ActivityType(
    'run_recipe',
    'Run recipe',
    Icons.auto_fix_high_outlined,
    'Run a Data Preparation recipe of the project to a file',
    () => <String, Object?>{'recipe_id': '', 'dest': '', 'format': 'csv', 'overwrite': false},
  ),
  ActivityType(
    'warehouse_load',
    'Load to warehouse',
    Icons.warehouse_outlined,
    'Load a CSV, JSON Lines or Parquet file into a warehouse table',
    () => <String, Object?>{'warehouse': '', 'schema': 'main', 'table': '', 'source': '', 'format': 'csv', 'mode': 'replace'},
  ),
  ActivityType(
    'data_quality',
    'Data quality',
    Icons.fact_check_outlined,
    'Check the project\'s data-quality rules; fail when they do not hold',
    () => <String, Object?>{},
  ),
  ActivityType(
    'notebook',
    'Notebook',
    Icons.menu_book_outlined,
    'Run every code cell of a trusted notebook in a fresh kernel',
    () => <String, Object?>{'notebook': ''},
  ),
  ActivityType(
    'python',
    'Python script',
    Icons.terminal,
    'Run a trusted Python script of the project in a fresh kernel',
    () => <String, Object?>{'script': ''},
  ),
  ActivityType(
    'spark',
    'Spark script',
    Icons.bolt_outlined,
    'Run a trusted Python script of the project with a local Spark session',
    () => <String, Object?>{'script': ''},
  ),
  ActivityType(
    'execute_pipeline',
    'Run pipeline',
    Icons.account_tree_outlined,
    'Run another pipeline of the project to the end, as part of this run',
    () => <String, Object?>{'pipeline_id': ''},
  ),
  ActivityType(
    'for_each',
    'For each',
    Icons.repeat,
    'Run another pipeline once for each item of a list',
    () => <String, Object?>{'items': '', 'pipeline_id': '', 'item_variable': ''},
  ),
  ActivityType(
    'until',
    'Until',
    Icons.loop,
    'Run another pipeline again until a test of how it ended holds',
    () => <String, Object?>{'pipeline_id': '', 'reference': '', 'op': 'eq', 'max_iterations': 10},
  ),
  ActivityType(
    'if',
    'If',
    Icons.call_split,
    'Test a variable or an earlier output; later activities run when it is true or false',
    () => <String, Object?>{'reference': '', 'op': 'eq'},
  ),
  ActivityType('wait', 'Wait', Icons.hourglass_empty, 'Wait a number of seconds', () => <String, Object?>{'seconds': 60}),
  ActivityType(
    'set_variable',
    'Set variable',
    Icons.data_object,
    'Set a run variable for later activities',
    () => <String, Object?>{'variable': '', 'value': ''},
  ),
  ActivityType('fail', 'Fail', Icons.report_outlined, 'Fail the activity with a message', () => <String, Object?>{'message': ''}),
];

/// Whether [type] cannot run on this system yet: Spark and its Java are
/// bundled in the Linux packages only (ADR-0060).
bool isPlannedHere(String type) =>
    type == 'spark' && (defaultTargetPlatform == TargetPlatform.windows || defaultTargetPlatform == TargetPlatform.macOS);

ActivityType? activityType(String? type) => activityTypes.where((ActivityType t) => t.type == type).firstOrNull;

/// Dependency conditions, with how the UI names them.
const List<(String, String)> dependencyConditions = <(String, String)>[
  ('succeeded', 'on success'),
  ('failed', 'on failure'),
  ('completed', 'on completion'),
  ('skipped', 'when skipped'),
];

/// Extra conditions on a dependency to an If activity.
const List<(String, String)> ifConditions = <(String, String)>[('true', 'when true'), ('false', 'when false')];

/// The comparisons of an If activity, with how the UI names them.
const List<(String, String)> ifOperators = <(String, String)>[
  ('eq', 'equals'),
  ('ne', 'does not equal'),
  ('gt', 'is greater than'),
  ('ge', 'is at least'),
  ('lt', 'is less than'),
  ('le', 'is at most'),
  ('contains', 'contains'),
  ('empty', 'is empty'),
  ('not_empty', 'is not empty'),
];

/// How an Execute pipeline activity is described, given pipeline names.
String describeRunPipeline(Map<String, Object?> a, String? Function(String id)? pipelineName) {
  final id = a['pipeline_id'] as String? ?? '';
  if (id.isEmpty) {
    return 'Run a pipeline';
  }
  final params = (a['parameters'] as Map<Object?, Object?>? ?? const <Object?, Object?>{}).length;
  return 'Run ${pipelineName?.call(id) ?? id}${params == 0 ? '' : ' with $params parameter${params == 1 ? '' : 's'}'}';
}

/// How a ForEach activity is described, given pipeline names.
String describeForEach(Map<String, Object?> a, String? Function(String id)? pipelineName) {
  final id = a['pipeline_id'] as String? ?? '';
  final items = a['items'] as String? ?? '';
  if (id.isEmpty || items.isEmpty) {
    return 'For each item, run a pipeline';
  }
  final parallel = a['parallel'] as int? ?? 1;
  return 'For each of $items, run ${pipelineName?.call(id) ?? id}${parallel > 1 ? ', $parallel at once' : ''}';
}

/// How an Until activity is described, given pipeline names.
String describeUntil(Map<String, Object?> a, String? Function(String id)? pipelineName) {
  final id = a['pipeline_id'] as String? ?? '';
  final ref = a['reference'] as String? ?? '';
  if (id.isEmpty || ref.isEmpty) {
    return 'Run a pipeline until …';
  }
  return 'Run ${pipelineName?.call(id) ?? id} until ${_describeTest(a)} (at most ${a['max_iterations'] ?? 10})';
}

String conditionLabel(Object? c) =>
    <(String, String)>[
      ...dependencyConditions,
      ...ifConditions,
    ].where(((String, String) e) => e.$1 == (c ?? 'succeeded')).firstOrNull?.$2 ??
    '$c';

/// Output formats of Copy and Run recipe.
/// How a Load to warehouse activity writes the table, with how the UI names it.
const List<(String, String)> warehouseLoadModes = <(String, String)>[
  ('replace', 'Replace the table'),
  ('append', 'Append every row'),
  ('incremental', 'Append rows newer than the watermark'),
  ('merge', 'Merge on key columns'),
];

const List<(String, String)> pipelineFormats = <(String, String)>[('csv', 'CSV'), ('jsonl', 'JSON Lines'), ('parquet', 'Parquet')];

/// What makes a data-quality activity fail, with how the UI names it.
const List<(String, String)> qualityFailOn = <(String, String)>[
  ('failure', 'A rule of severity failure does not hold'),
  ('warning', 'Any rule does not hold, warnings included'),
];

/// A table's name and where it is, from its catalogue key
/// (`warehouse:<warehouse>/<schema>/<table>` or
/// `connection:<connection>/<database>/<schema>/<table>`).
String qualityTableLabel(String key) {
  final colon = key.indexOf(':');
  if (colon < 0) {
    return key;
  }
  final scheme = key.substring(0, colon);
  final parts = key.substring(colon + 1).split('/').map((String s) => s.replaceAll('%2F', '/').replaceAll('%25', '%')).toList();
  return switch (scheme) {
    'warehouse' when parts.length == 3 => '${parts[2]} · warehouse ${parts[0]}',
    'connection' when parts.length == 4 => '${parts[3]} · ${parts[0]}',
    _ => key,
  };
}

/// A one-line description of what an activity does.
String describeActivity(Map<String, Object?> a, {String? Function(String id)? connectionName, String? Function(String id)? pipelineName}) {
  String target() {
    final id = a['connection_id'] as String? ?? '';
    return id.isEmpty ? 'Local DuckDB' : (connectionName?.call(id) ?? id);
  }

  String firstLine(Object? sql) => (sql as String? ?? '').trim().split('\n').first;
  return switch (a['type']) {
    'sql' => firstLine(a['sql']).isEmpty ? 'SQL on ${target()}' : '${target()}: ${firstLine(a['sql'])}',
    'copy' => '${target()} → ${(a['dest'] as String? ?? '').isEmpty ? 'a file' : a['dest']}',
    'run_recipe' => 'Recipe → ${(a['dest'] as String? ?? '').isEmpty ? 'a file' : a['dest']}',
    'warehouse_load' => describeWarehouseLoad(a),
    'data_quality' => _describeQuality(a),
    'notebook' => _describeNotebook(a),
    'python' => _describeScript(a),
    'spark' => _describeScript(a, spark: true),
    'if' => _describeIf(a),
    'execute_pipeline' => describeRunPipeline(a, pipelineName),
    'for_each' => describeForEach(a, pipelineName),
    'until' => describeUntil(a, pipelineName),
    'wait' => 'Wait ${a['seconds']} s',
    'set_variable' => 'Set ${a['variable']}',
    'fail' => 'Fail: ${a['message']}',
    final Object? t => '$t',
  };
}

String _describeIf(Map<String, Object?> a) {
  final ref = a['reference'] as String? ?? '';
  if (ref.isEmpty) {
    return 'If …';
  }
  return 'If ${_describeTest(a)}';
}

String _describeTest(Map<String, Object?> a) {
  final op = ifOperators.where(((String, String) o) => o.$1 == (a['op'] ?? 'eq')).firstOrNull?.$2 ?? '${a['op']}';
  final takesValue = a['op'] != 'empty' && a['op'] != 'not_empty';
  return '${a['reference']} $op${takesValue ? ' ${jsonEncode(a['value'])}' : ''}';
}

String _describeScript(Map<String, Object?> a, {bool spark = false}) {
  final path = a['script'] as String? ?? '';
  if (path.isEmpty) {
    return spark ? 'Run a script with Spark' : 'Run a Python script';
  }
  final params = (a['parameters'] as Map<Object?, Object?>? ?? const <Object?, Object?>{}).length;
  final cores = (a['cores'] as num?)?.toInt() ?? 0;
  final on = spark ? ' on Spark (${cores == 0 ? 'all processors' : '$cores thread${cores == 1 ? '' : 's'}'})' : '';
  return 'Run ${path.split('/').last}$on${params == 0 ? '' : ' with $params parameter${params == 1 ? '' : 's'}'}';
}

String _describeNotebook(Map<String, Object?> a) {
  final path = a['notebook'] as String? ?? '';
  if (path.isEmpty) {
    return 'Run a notebook';
  }
  final name = path.split('/').last.replaceAll(RegExp(r'\.ipynb$'), '');
  final params = (a['parameters'] as Map<Object?, Object?>? ?? const <Object?, Object?>{}).length;
  return 'Run $name${params == 0 ? '' : ' with $params parameter${params == 1 ? '' : 's'}'}';
}

/// A one-line description of a Load to warehouse activity.
String describeWarehouseLoad(Map<String, Object?> a) {
  final warehouse = a['warehouse'] as String? ?? '';
  final table = a['table'] as String? ?? '';
  final source = a['source'] as String? ?? '';
  if (warehouse.isEmpty || table.isEmpty) {
    return 'Load a file into a warehouse';
  }
  final schema = a['schema'] as String? ?? 'main';
  final file = source.isEmpty ? 'a file' : source.split(RegExp(r'[/\\]')).last;
  final how = switch (a['mode'] ?? 'replace') {
    'append' => 'append to',
    'incremental' => 'append new rows to',
    'merge' => 'merge into',
    _ => 'replace',
  };
  return '$file → $how $warehouse.${schema == 'main' ? '' : '$schema.'}$table';
}

String _describeQuality(Map<String, Object?> a) {
  final asset = a['asset'] as String? ?? '';
  final rules = (a['rule_ids'] as List<Object?>? ?? const <Object?>[]).length;
  final what = rules == 0 ? 'Check rules' : 'Check $rules rule${rules == 1 ? '' : 's'}';
  final where = asset.isEmpty ? 'of every table' : 'of ${qualityTableLabel(asset).split(' · ').first}';
  return '$what $where${a['fail_on'] == 'warning' ? '; warnings fail' : ''}';
}
