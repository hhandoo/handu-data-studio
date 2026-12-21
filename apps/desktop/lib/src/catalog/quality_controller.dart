import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// The kinds of check, in the order offered, with their labels.
const List<(String, String)> qualityKinds = <(String, String)>[
  ('not_null', 'No missing values'),
  ('unique', 'Unique'),
  ('duplicates', 'No duplicate rows'),
  ('type', 'Value type'),
  ('range', 'Value range'),
  ('allowed_values', 'Allowed values'),
  ('pattern', 'Pattern'),
  ('references', 'References another table'),
  ('freshness', 'Freshness'),
  ('schema', 'Schema'),
  ('row_count', 'Row count'),
  ('reconcile', 'Reconcile row counts'),
  ('custom_sql', 'Custom SQL'),
  ('custom_python', 'Custom Python'),
];

String qualityKindLabel(String kind) =>
    qualityKinds.where(((String, String) k) => k.$1 == kind).firstOrNull?.$2 ?? (kind == 'unknown' ? 'Needs a newer version' : kind);

/// Checks that count rows (or values) and so take a threshold.
bool qualityCountsRows(String kind) => !<String>{'freshness', 'schema', 'row_count', 'reconcile', 'unknown'}.contains(kind);

/// Checks that are about one column.
bool qualityNeedsColumn(String kind) => <String>{'not_null', 'type', 'range', 'allowed_values', 'pattern', 'freshness'}.contains(kind);

const List<(String, String)> qualityValueTypes = <(String, String)>[
  ('integer', 'Whole numbers'),
  ('number', 'Numbers'),
  ('boolean', 'True or false'),
  ('date', 'Dates'),
  ('timestamp', 'Dates and times'),
];

String qualityStatusLabel(String? status) => switch (status) {
  'passed' => 'Passed',
  'warning' => 'Warning',
  'failed' => 'Failed',
  'error' => 'Error',
  'skipped' => 'Skipped',
  _ => 'Not run',
};

/// Tables a rule can be about.
const List<String> qualityTableKinds = <String>['warehouse_table', 'warehouse_view', 'db_table', 'db_view'];

/// A rule with no settings yet, about [asset].
/// What a new Python rule starts with.
const String customPythonTemplate = '''def check(df):
    # df is the whole table as a pandas DataFrame.
    # Return the rows that break the rule, a True/False Series, or a count.
    return df[df["amount"] < 0]
''';

QualityRuleDto blankQualityRule(String asset, {String kind = 'not_null'}) => QualityRuleDto(
  id: '',
  asset: asset,
  name: '',
  description: '',
  kind: kind,
  column: '',
  columns: const <String>[],
  valueType: 'integer',
  values: const <String>[],
  pattern: '',
  refAsset: '',
  refColumns: const <String>[],
  maxAgeHours: 24,
  expectedColumns: const <QualityExpectedColumnDto>[],
  allowExtra: false,
  tolerancePercent: 0,
  sql: '',
  code: kind == 'custom_python' ? customPythonTemplate : '',
  severity: 'failure',
  enabled: true,
  updatedAt: '',
  approved: false,
);

/// [r] with [enabled] changed.
QualityRuleDto qualityRuleEnabled(QualityRuleDto r, bool enabled) => QualityRuleDto(
  id: r.id,
  asset: r.asset,
  name: r.name,
  description: r.description,
  kind: r.kind,
  unreadable: r.unreadable,
  column: r.column,
  columns: r.columns,
  valueType: r.valueType,
  min: r.min,
  max: r.max,
  values: r.values,
  pattern: r.pattern,
  refAsset: r.refAsset,
  refColumns: r.refColumns,
  maxAgeHours: r.maxAgeHours,
  expectedColumns: r.expectedColumns,
  allowExtra: r.allowExtra,
  tolerancePercent: r.tolerancePercent,
  sql: r.sql,
  code: r.code,
  severity: r.severity,
  maxFailed: r.maxFailed,
  maxFailedPercent: r.maxFailedPercent,
  enabled: enabled,
  updatedAt: r.updatedAt,
  approved: r.approved,
  last: r.last,
);

/// The Quality view of the Catalogue: scorecards per table, the rules of the
/// selected table with their latest results, the trend of its runs, and the
/// last run's details with examples of failing rows.
///
/// Rules are kept in the project; results on this computer. Examples come
/// only from the last run and are kept in memory. Errors go to the Messages
/// panel.
class QualityController extends ChangeNotifier {
  QualityController(this.engine, this.app);

  final Engine engine;
  final AppController app;

  List<QualityScorecardDto> scorecards = <QualityScorecardDto>[];
  List<QualityRuleDto> rules = <QualityRuleDto>[];
  List<QualityTrendPointDto> trend = <QualityTrendPointDto>[];

  /// The table whose rules are shown; null shows every table.
  String? selected;

  /// The last run started here, with its examples.
  QualityRunDto? lastRun;
  bool loading = false;
  bool loaded = false;
  bool running = false;
  bool stopping = false;

  /// A rule being saved, removed or approved.
  bool saving = false;

  /// What the running check is about, for the status line.
  String? runningWhat;

  int _seq = 0;
  bool _disposed = false;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  List<QualityRuleDto> get shownRules => selected == null ? rules : rules.where((QualityRuleDto r) => r.asset == selected).toList();

  QualityScorecardDto? get selectedCard => scorecards.where((QualityScorecardDto c) => c.asset == selected).firstOrNull;

  /// The last run's result for rule [id], with its examples.
  QualityRunResultDto? lastResult(String id) => lastRun?.results.where((QualityRunResultDto r) => r.result.ruleId == id).firstOrNull;

  /// Tables with rules, by key (also those whose rules are all turned off).
  List<String> get assets {
    final out = <String>{for (final r in rules) r.asset}.toList()..sort();
    return out;
  }

  /// Forgets everything (another project was opened).
  void clear() {
    _seq++;
    scorecards = <QualityScorecardDto>[];
    rules = <QualityRuleDto>[];
    trend = <QualityTrendPointDto>[];
    selected = null;
    lastRun = null;
    loading = false;
    loaded = false;
    _notify();
  }

  /// Reads the rules, scorecards and trend again.
  Future<void> load() async {
    final seq = ++_seq;
    loading = true;
    _notify();
    try {
      final results = await Future.wait(<Future<Object>>[
        engine.qualityRules(),
        engine.qualityScorecards(),
        engine.qualityTrend(asset: selected, limit: 30),
      ]);
      if (seq == _seq && !_disposed) {
        rules = results[0] as List<QualityRuleDto>;
        scorecards = results[1] as List<QualityScorecardDto>;
        trend = results[2] as List<QualityTrendPointDto>;
        loaded = true;
      }
    } catch (e) {
      if (seq == _seq) {
        app.notify('Could not read the data-quality rules: ${describeError(e)}', isError: true);
      }
    } finally {
      if (seq == _seq) {
        loading = false;
        _notify();
      }
    }
  }

  /// Shows the rules of [asset] (null: every table).
  Future<void> select(String? asset) async {
    selected = asset;
    _notify();
    await _loadTrend();
  }

  Future<void> _loadTrend() async {
    final seq = _seq;
    final asset = selected;
    try {
      final t = await engine.qualityTrend(asset: asset, limit: 30);
      if (seq == _seq && asset == selected && !_disposed) {
        trend = t;
        _notify();
      }
    } catch (e) {
      app.notify('Could not read the data-quality trend: ${describeError(e)}', isError: true);
    }
  }

  /// Checks the enabled rules of [asset] (null: every table), or only [ruleIds].
  Future<void> run({String? asset, List<String> ruleIds = const <String>[]}) async {
    if (running) {
      return;
    }
    running = true;
    stopping = false;
    runningWhat = ruleIds.length == 1
        ? rules.where((QualityRuleDto r) => r.id == ruleIds.first).firstOrNull?.name
        : asset == null
        ? 'every table'
        : _name(asset);
    _notify();
    try {
      final r = await engine.qualityRun(asset: asset, ruleIds: ruleIds);
      if (_disposed) {
        return;
      }
      lastRun = r;
      int count(String s) => r.results.where((QualityRunResultDto x) => x.result.status == s).length;
      final parts = <String>[
        '${count('passed')} passed',
        if (count('warning') > 0) '${count('warning')} warning(s)',
        if (count('failed') > 0) '${count('failed')} failed',
        if (count('error') > 0) '${count('error')} could not be checked',
        if (count('skipped') > 0) '${count('skipped')} skipped',
      ];
      app.notify(
        '${r.cancelled ? 'Stopped' : 'Checked'} ${r.results.length} rule(s): ${parts.join(', ')}',
        isError: count('failed') > 0 || count('error') > 0,
      );
    } catch (e) {
      app.notify('Could not run the checks: ${describeError(e)}', isError: true);
    } finally {
      running = false;
      stopping = false;
      runningWhat = null;
      _notify();
    }
    if (!_disposed) {
      await load();
    }
  }

  /// Asks the running check to stop after the rule it is on.
  Future<void> stop() async {
    if (!running || stopping) {
      return;
    }
    stopping = true;
    _notify();
    try {
      await engine.qualityCancel();
    } catch (e) {
      app.notify('Could not stop the checks: ${describeError(e)}', isError: true);
    }
  }

  Future<T?> _change<T>(String failure, Future<T> Function() f) async {
    if (saving) {
      return null;
    }
    saving = true;
    _notify();
    try {
      return await f();
    } catch (e) {
      app.notify('$failure: ${describeError(e)}', isError: true);
      return null;
    } finally {
      saving = false;
      _notify();
    }
  }

  /// Saves [rule]; returns it as stored, or null (the reason is in Messages).
  Future<QualityRuleDto?> save(QualityRuleDto rule) async {
    final saved = await _change('Could not save the rule', () => engine.qualitySaveRule(rule));
    if (saved != null && !_disposed) {
      app.notify('Saved the rule "${saved.name}"');
      await load();
    }
    return saved;
  }

  /// Saves [rule] and throws with what is wrong, for the rule dialog.
  Future<QualityRuleDto> saveOrThrow(QualityRuleDto rule) async {
    saving = true;
    _notify();
    try {
      final saved = await engine.qualitySaveRule(rule);
      if (!_disposed) {
        app.notify('Saved the rule "${saved.name}"');
        unawaited(load());
      }
      return saved;
    } finally {
      saving = false;
      _notify();
    }
  }

  Future<void> setEnabled(QualityRuleDto rule, bool enabled) async {
    await save(qualityRuleEnabled(rule, enabled));
  }

  Future<bool> delete(QualityRuleDto rule) async {
    final ok = await _change('Could not remove the rule', () async {
      await engine.qualityDeleteRule(rule.id);
      return true;
    });
    if (ok == true && !_disposed) {
      app.notify('Removed the rule "${rule.name}"');
      await load();
    }
    return ok == true;
  }

  Future<bool> approve(QualityRuleDto rule) async {
    final r = await _change('Could not approve the rule', () => engine.qualityApprove(rule.id));
    if (r != null && !_disposed) {
      app.notify('Approved the query of "${rule.name}" on this computer');
      await load();
    }
    return r != null;
  }

  /// The last results of rule [id], newest first.
  Future<List<QualityResultDto>> history(String id) async {
    try {
      return await engine.qualityHistory(id, limit: 50);
    } catch (e) {
      app.notify('Could not read the rule\'s history: ${describeError(e)}', isError: true);
      return const <QualityResultDto>[];
    }
  }

  String _name(String key) => scorecards.where((QualityScorecardDto c) => c.asset == key).firstOrNull?.name ?? qualityTableName(key);

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// The table's own name from its catalogue key.
String qualityTableName(String key) {
  final rest = key.contains(':') ? key.substring(key.indexOf(':') + 1) : key;
  final last = rest.split('/').last;
  try {
    return Uri.decodeComponent(last);
  } on ArgumentError {
    return last;
  }
}

/// Where the table is, from its catalogue key ("warehouse sales · main").
String qualityTableLocation(String key) {
  String dec(String s) {
    try {
      return Uri.decodeComponent(s);
    } on ArgumentError {
      return s;
    }
  }

  if (key.startsWith('warehouse:')) {
    final p = key.substring('warehouse:'.length).split('/').map(dec).toList();
    return p.length == 3 ? 'warehouse ${p[0]} · ${p[1]}' : key;
  }
  if (key.startsWith('connection:')) {
    final p = key.substring('connection:'.length).split('/').map(dec).toList();
    if (p.length == 4) {
      return <String>[p[0], if (p[1].isNotEmpty) p[1], if (p[2].isNotEmpty) p[2]].join(' · ');
    }
  }
  return key;
}
