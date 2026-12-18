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
  /// open, that tab is focused instead.
  Future<void> openFile(String path) async {
    final existing = tabs.indexWhere((ExplorerTab t) => t.path == path && t is! SqlTab);
    if (existing >= 0) {
      activate(existing);
      return;
    }
    final key = 'file:$path';
    if (!_pending.add(key)) {
      return;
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
    } catch (e) {
      app.notify('Could not open $path: ${describeError(e)}', isError: true);
    } finally {
      _pending.remove(key);
      notifyListeners();
    }
  }

  /// Open a table or view of a database file as a read-only dataset tab.
  Future<void> openDatabaseObject(DatabaseTab db, DbObjectDto object) async {
    final name = '${object.schema}.${object.name}';
    final existing = tabs.indexWhere((ExplorerTab t) => t is DatasetTab && t.databasePath == db.filePath && t.databaseObject == name);
    if (existing >= 0) {
      activate(existing);
      return;
    }
    final key = 'object:${db.filePath}:$name';
    if (!_pending.add(key)) {
      return;
    }
    notifyListeners();
    try {
      final opened = await engine.openDatabaseTable(db.filePath, object.schema, object.name);
      _add(DatasetTab(id: _nextId(), engine: engine, opened: opened, databasePath: db.filePath, databaseObject: name, title: object.name));
    } catch (e) {
      app.notify('Could not open ${object.name}: ${describeError(e)}', isError: true);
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
