import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import '../explorer/explorer_controller.dart';
import '../explorer/explorer_tabs.dart';
import '../sql_studio/sql_studio_controller.dart';
import 'app_controller.dart';

/// Remembers the documents open in the Data Explorer and SQL Studio and
/// reopens them on the next launch (IMPLEMENTATION_PLAN Phase 2,
/// "persisted layout: open tabs").
///
/// What is kept, in the app preferences on this computer only:
/// - Explorer: files by path, database-file tables by path, schema and
///   name, and SQL consoles with their text;
/// - SQL Studio: each tab's title, text, target and row limit.
///
/// Not kept: results, filters, sort order, scroll positions, and the link
/// from a SQL tab to a saved query (no project is open at launch, so the
/// text comes back as an unsaved tab). Restoring never opens a database
/// connection: a tab whose connection is closed says so, as it would
/// during the session.
class OpenTabsKeeper {
  OpenTabsKeeper({
    required this.engine,
    required this.app,
    required this.explorer,
    required this.sqlStudio,
    required this.connections,
    this.debounce = const Duration(milliseconds: 800),
  });

  static const int format = 1;

  final Engine engine;
  final AppController app;
  final ExplorerController explorer;
  final SqlStudioController sqlStudio;
  final ConnectionsController connections;
  final Duration debounce;

  Timer? _timer;
  bool _listening = false;
  bool _restoring = false;
  bool _disposed = false;
  bool _reportedSaveError = false;
  String? _lastSaved;
  final Set<Listenable> _consoles = <Listenable>{};

  /// Reopen what was saved, then start saving changes.
  Future<void> restore() async {
    _restoring = true;
    try {
      final saved = _decode(await engine.openTabs());
      if (saved != null) {
        await _restore(saved);
      }
    } catch (e) {
      app.notify('Could not reopen the previous tabs: ${describeError(e)}', isError: true);
    } finally {
      _restoring = false;
    }
    if (_disposed) {
      return;
    }
    _lastSaved = _snapshot();
    _listen();
  }

  static Map<String, Object?>? _decode(String json) {
    try {
      final v = jsonDecode(json);
      return v is Map<String, Object?> && v['format'] == format ? v : null;
    } on FormatException {
      return null;
    }
  }

  Future<void> _restore(Map<String, Object?> saved) async {
    var failed = 0;
    final ex = saved['explorer'];
    if (ex is Map<String, Object?>) {
      final entries = ex['tabs'];
      final restored = <int>[]; // saved index -> restored index
      if (entries is List<Object?>) {
        for (final e in entries) {
          if (_disposed) {
            return;
          }
          final ok = e is Map<String, Object?> && await _restoreExplorerTab(e);
          if (!ok) {
            failed++;
          }
          restored.add(ok ? explorer.tabs.length - 1 : -1);
        }
      }
      final active = ex['active'];
      if (active is int && active >= 0 && active < restored.length && restored[active] >= 0) {
        explorer.activate(restored[active]);
      }
    }
    final sql = saved['sqlStudio'];
    if (sql is Map<String, Object?>) {
      final entries = sql['tabs'];
      if (entries is List<Object?> && entries.isNotEmpty) {
        // Names of connections come from the local profile store; this
        // reads metadata on this computer and connects to nothing.
        if (!connections.loaded && !connections.loading) {
          await connections.load();
        }
        final restored = <SqlStudioTab>[];
        for (final e in entries) {
          if (_disposed) {
            return;
          }
          final t = e is Map<String, Object?> ? _restoreSqlTab(e) : null;
          if (t == null) {
            failed++;
          } else {
            restored.add(t);
          }
        }
        final active = sql['active'];
        if (active is int && active >= 0 && active < restored.length) {
          sqlStudio.activate(restored[active]);
        }
      }
    }
    if (failed > 0) {
      app.notify(
        failed == 1
            ? 'One tab from the last session could not be reopened (its file may have moved or been deleted).'
            : '$failed tabs from the last session could not be reopened (their files may have moved or been deleted).',
        isError: true,
      );
    }
  }

  Future<bool> _restoreExplorerTab(Map<String, Object?> e) async {
    switch (e['kind']) {
      case 'file':
        final path = e['path'];
        return path is String && path.isNotEmpty && await explorer.openFile(path, report: false);
      case 'table':
        final path = e['path'];
        final schema = e['schema'];
        final name = e['name'];
        return path is String && schema is String && name is String && await explorer.openDatabaseTable(path, schema, name, report: false);
      case 'console':
        final text = e['sql'];
        explorer.openSqlConsole(initialSql: text is String ? text : '');
        return true;
    }
    return false;
  }

  SqlStudioTab? _restoreSqlTab(Map<String, Object?> e) {
    final text = e['sql'];
    final title = e['title'];
    final target = e['target'];
    final SqlTarget t = target is String && target.isNotEmpty ? ConnectionTarget(target) : const LocalTarget();
    final tab = sqlStudio.newTab(target: t, sql: text is String ? text : '', title: title is String && title.isNotEmpty ? title : null);
    final rows = e['maxRows'];
    if (rows is int && sqlRowLimits.contains(rows)) {
      tab.setMaxRows(rows);
    }
    return tab;
  }

  /// The current open tabs as the saved JSON.
  String _snapshot() {
    final explorerTabs = <Map<String, Object?>>[];
    var explorerActive = -1;
    for (var i = 0; i < explorer.tabs.length; i++) {
      final entry = _explorerEntry(explorer.tabs[i]);
      if (entry == null) {
        continue;
      }
      if (i == explorer.active) {
        explorerActive = explorerTabs.length;
      }
      explorerTabs.add(entry);
    }
    final active = sqlStudio.active;
    return jsonEncode(<String, Object?>{
      'format': format,
      'explorer': <String, Object?>{'active': explorerActive, 'tabs': explorerTabs},
      'sqlStudio': <String, Object?>{
        'active': active == null ? -1 : sqlStudio.tabs.indexOf(active),
        'tabs': <Map<String, Object?>>[
          for (final t in sqlStudio.tabs)
            <String, Object?>{
              'title': t.title,
              'sql': t.editor.text,
              'target': switch (t.target) {
                ConnectionTarget(:final profileId) => profileId,
                LocalTarget() => '',
              },
              'maxRows': t.maxRows,
            },
        ],
      },
    });
  }

  static Map<String, Object?>? _explorerEntry(ExplorerTab t) => switch (t) {
    DatasetTab(:final databasePath?, :final databaseObject?) => <String, Object?>{
      'kind': 'table',
      'path': databasePath,
      // databaseObject is "schema.name" and the title is the name.
      'schema': databaseObject.length > t.title.length ? databaseObject.substring(0, databaseObject.length - t.title.length - 1) : 'main',
      'name': t.title,
    },
    SqlTab(:final editor) => <String, Object?>{'kind': 'console', 'sql': editor.text},
    // Tabs for things that are not files (none today) are not kept.
    _ => t.path == null ? null : <String, Object?>{'kind': 'file', 'path': t.path},
  };

  void _listen() {
    if (_listening) {
      return;
    }
    _listening = true;
    explorer.addListener(_onExplorer);
    sqlStudio.addListener(_schedule);
    _onExplorer();
  }

  /// Explorer consoles do not notify the controller when their text
  /// changes, so their editors are watched directly.
  void _onExplorer() {
    final now = <Listenable>{for (final t in explorer.tabs.whereType<SqlTab>()) t.editor};
    for (final gone in _consoles.difference(now)) {
      gone.removeListener(_schedule);
    }
    for (final added in now.difference(_consoles)) {
      added.addListener(_schedule);
    }
    _consoles
      ..clear()
      ..addAll(now);
    _schedule();
  }

  void _schedule() {
    if (_restoring || _disposed) {
      return;
    }
    _timer?.cancel();
    _timer = Timer(debounce, () => unawaited(save()));
  }

  /// Save now if anything changed since the last save.
  Future<void> save() async {
    _timer?.cancel();
    if (_disposed || _restoring || !_listening) {
      return;
    }
    final json = _snapshot();
    if (json == _lastSaved) {
      return;
    }
    try {
      await engine.setOpenTabs(json);
      _lastSaved = json;
      _reportedSaveError = false;
    } catch (e) {
      // Say it once, not on every keystroke.
      if (!_reportedSaveError) {
        _reportedSaveError = true;
        app.notify('Open tabs will not be reopened next time: ${describeError(e)}', isError: true);
      }
    }
  }

  /// Save what is open now and stop watching, before the app closes its
  /// tabs on exit (closing them must not be saved as "nothing open").
  Future<void> stop() async {
    await save();
    _detach();
  }

  void _detach() {
    _timer?.cancel();
    if (_listening) {
      _listening = false;
      explorer.removeListener(_onExplorer);
      sqlStudio.removeListener(_schedule);
    }
    for (final c in _consoles) {
      c.removeListener(_schedule);
    }
    _consoles.clear();
  }

  void dispose() {
    _detach();
    _disposed = true;
  }
}
