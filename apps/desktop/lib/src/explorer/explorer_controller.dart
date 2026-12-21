import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'explorer_tabs.dart';

/// Data Explorer state: open tabs and the files opened this session.
class ExplorerController extends ChangeNotifier {
  ExplorerController(this.engine, this.app);

  final Engine engine;
  final AppController app;
  final List<ExplorerTab> tabs = <ExplorerTab>[];
  final List<String> sessionFiles = <String>[];
  int active = -1;
  int _seq = 0;
  int _consoles = 0;

  /// Keys of files and database objects being opened, so a second request
  /// for the same target while the first is in flight is ignored.
  final Set<String> _pending = <String>{};

  bool get opening => _pending.isNotEmpty;

  ExplorerTab? get activeTab => active >= 0 && active < tabs.length ? tabs[active] : null;

  String _nextId() => 'tab-${_seq++}';

  void activate(int index) {
    if (index >= 0 && index < tabs.length) {
      active = index;
      notifyListeners();
    }
  }

  void _add(ExplorerTab tab) {
    tabs.add(tab);
    active = tabs.length - 1;
    notifyListeners();
  }

  /// Open a file in the viewer appropriate for its type. If it is already
  /// open, that tab is focused instead. Returns whether a tab shows it;
  /// failures are reported as notices unless [report] is false.
  Future<bool> openFile(String path, {bool report = true}) async {
    final existing = tabs.indexWhere((ExplorerTab t) => t.path == path && t is! SqlTab);
    if (existing >= 0) {
      activate(existing);
      return true;
    }
    final key = 'file:$path';
    if (!_pending.add(key)) {
      return false;
    }
    notifyListeners();
    try {
      final d = await engine.detectFile(path);
      final ExplorerTab tab;
      switch (d.viewer) {
        case ViewerType.table:
          tab = DatasetTab(id: _nextId(), engine: engine, opened: await engine.openDataset(path));
        case ViewerType.spreadsheet:
          final wb = await engine.openWorkbook(path);
          final sheet = SheetTab(id: _nextId(), title: d.fileName, engine: engine, filePath: path, workbook: wb);
          if (wb.sheets.isNotEmpty) {
            await sheet.selectSheet(wb.sheets.first);
          }
          tab = sheet;
        case ViewerType.text:
          final text = TextTab(id: _nextId(), title: d.fileName, engine: engine, filePath: path);
          await text.loadMore();
          tab = text;
        case ViewerType.database:
          final db = DatabaseTab(id: _nextId(), title: d.fileName, engine: engine, filePath: path, kindLabel: d.kindLabel);
          await db.load();
          tab = db;
        case ViewerType.image:
          tab = ImageTab(id: _nextId(), title: d.fileName, filePath: path);
        case ViewerType.unsupported:
          tab = UnsupportedTab(id: _nextId(), title: d.fileName, detection: d);
      }
      sessionFiles.remove(path);
      sessionFiles.insert(0, path);
      _add(tab);
      return true;
    } catch (e) {
      if (report) {
        app.notify('Could not open $path: ${describeError(e)}', isError: true);
      }
      return false;
    } finally {
      _pending.remove(key);
      notifyListeners();
    }
  }

  /// Open a table or view of a database file as a read-only dataset tab.
  Future<void> openDatabaseObject(DatabaseTab db, DbObjectDto object) => openDatabaseTable(db.filePath, object.schema, object.name);

  /// Open [schema].[table] of the database file at [path] as a read-only
  /// dataset tab. Returns whether a tab shows it.
  Future<bool> openDatabaseTable(String path, String schema, String table, {bool report = true}) async {
    final name = '$schema.$table';
    final existing = tabs.indexWhere((ExplorerTab t) => t is DatasetTab && t.databasePath == path && t.databaseObject == name);
    if (existing >= 0) {
      activate(existing);
      return true;
    }
    final key = 'object:$path:$name';
    if (!_pending.add(key)) {
      return false;
    }
    notifyListeners();
    try {
      final opened = await engine.openDatabaseTable(path, schema, table);
      _add(DatasetTab(id: _nextId(), engine: engine, opened: opened, databasePath: path, databaseObject: name, title: table));
      return true;
    } catch (e) {
      if (report) {
        app.notify('Could not open $table: ${describeError(e)}', isError: true);
      }
      return false;
    } finally {
      _pending.remove(key);
      notifyListeners();
    }
  }

  SqlTab openSqlConsole({String initialSql = ''}) {
    _consoles++;
    final tab = SqlTab(id: _nextId(), title: 'SQL Console $_consoles', engine: engine, session: _consoles, initialSql: initialSql);
    _add(tab);
    return tab;
  }

  /// Open a SQL console pre-filled with a query over [path].
  Future<void> queryFile(String path) async {
    try {
      final reader = await engine.readerSqlFor(path);
      openSqlConsole(initialSql: 'SELECT *\nFROM $reader\nLIMIT 100;');
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
  }

  Future<void> closeTab(int index) async {
    if (index < 0 || index >= tabs.length) {
      return;
    }
    final tab = tabs.removeAt(index);
    if (active >= tabs.length) {
      active = tabs.length - 1;
    } else if (index < active) {
      active--;
    }
    notifyListeners();
    try {
      await tab.close();
    } catch (e) {
      app.notify('Error while closing ${tab.title}: ${describeError(e)}', isError: true);
    }
    tab.dispose();
  }

  Future<void> closeActive() => closeTab(active);

  /// Move the tab at [from] to index [to] (counted after it was taken
  /// out); the same tab stays active.
  void moveTab(int from, int to) {
    if (from < 0 || from >= tabs.length || from == to) {
      return;
    }
    final current = activeTab;
    final t = tabs.removeAt(from);
    tabs.insert(to.clamp(0, tabs.length), t);
    active = current == null ? -1 : tabs.indexOf(current);
    notifyListeners();
  }

  /// Activate the next (+1) or previous (-1) tab, wrapping around.
  void activateRelative(int delta) {
    if (tabs.length > 1) {
      activate((active + delta) % tabs.length);
    }
  }

  /// Close every tab but the one at [keep].
  Future<void> closeOthers(int keep) async {
    if (keep < 0 || keep >= tabs.length) {
      return;
    }
    final kept = tabs[keep];
    for (final t in tabs.where((ExplorerTab t) => !identical(t, kept)).toList()) {
      await closeTab(tabs.indexOf(t));
    }
    active = tabs.indexOf(kept);
    notifyListeners();
  }

  /// Close the tabs after [index].
  Future<void> closeToRight(int index) async {
    while (tabs.length > index + 1 && index >= 0) {
      await closeTab(tabs.length - 1);
    }
  }

  /// Close every tab, releasing its engine resources.
  Future<void> closeAll() async {
    while (tabs.isNotEmpty) {
      await closeTab(tabs.length - 1);
    }
  }

  @override
  void dispose() {
    for (final t in tabs) {
      // The app is shutting down; there is nowhere left to report a failure.
      unawaited(t.close().catchError((Object _) {}).whenComplete(t.dispose));
    }
    tabs.clear();
    super.dispose();
  }
}
