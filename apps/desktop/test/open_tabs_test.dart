import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/app/shutdown.dart';
import 'package:handu_data_studio/src/explorer/explorer_tabs.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:handu_data_studio/src/sql_studio/sql_studio_controller.dart';
import 'package:material_ui/material_ui.dart';

import 'connections_test.dart' show request;
import 'fake_engine.dart';

Future<AppScope> _pump(WidgetTester tester, FakeEngine engine) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
  await tester.pumpAndSettle();
  return AppScope.of(tester.element(find.byType(Shell)));
}

/// A second launch: a fresh widget tree on an engine holding what the first saved.
Future<AppScope> _relaunch(WidgetTester tester, FakeEngine engine) async {
  await tester.pumpWidget(const SizedBox());
  await tester.pumpAndSettle();
  return _pump(tester, engine);
}

void main() {
  testWidgets('open tabs are saved and reopened on the next launch, without connecting', (WidgetTester tester) async {
    final engine = FakeEngine();
    var scope = await _pump(tester, engine);
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.explorer.openFile('/data/people.csv');
    scope.explorer.openSqlConsole(initialSql: 'SELECT 42');
    scope.explorer.activate(0);
    final local = scope.sqlStudio.newTab(sql: 'SELECT * FROM t');
    local.setMaxRows(1000);
    scope.sqlStudio.newTab(target: ConnectionTarget(profile!.id), sql: 'SELECT now()');
    scope.sqlStudio.activate(local);
    await tester.pumpAndSettle();
    await scope.openTabs.save();

    final saved = jsonDecode(engine.openTabsJson) as Map<String, Object?>;
    expect(saved['format'], 1);
    expect(jsonEncode(saved['explorer']), contains('/data/people.csv'));

    engine.calls.clear();
    scope = await _relaunch(tester, engine);
    await tester.pumpAndSettle();

    final ex = scope.explorer;
    expect(ex.tabs.map((ExplorerTab t) => t.runtimeType), <Type>[DatasetTab, SqlTab]);
    expect(ex.tabs.first.path, '/data/people.csv');
    expect((ex.tabs[1] as SqlTab).editor.text, 'SELECT 42');
    expect(ex.active, 0);

    final sql = scope.sqlStudio;
    expect(sql.tabs.map((SqlStudioTab t) => t.editor.text), <String>['SELECT * FROM t', 'SELECT now()']);
    expect(sql.tabs.first.maxRows, 1000);
    expect(sql.tabs[1].target, ConnectionTarget(profile.id));
    expect(sql.active, sql.tabs.first);
    // Restoring reads files and the local profile list; it connects to nothing.
    expect(engine.calls.where((String c) => c.startsWith('connect:')), isEmpty);
    expect(sql.tabs[1].unavailableReason, contains('Warehouse'));
    // New tabs don't repeat restored titles.
    expect(sql.newTab().title, isNot(anyOf(sql.tabs.first.title, sql.tabs[1].title)));
  });

  testWidgets('a moved file is reported once and the other tabs still open', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..openTabsJson = jsonEncode(<String, Object?>{
        'format': 1,
        'explorer': <String, Object?>{
          'active': 1,
          'tabs': <Object?>[
            <String, Object?>{'kind': 'file', 'path': '/gone/a.csv'},
            <String, Object?>{'kind': 'file', 'path': '/data/people.csv'},
            <String, Object?>{'kind': 'nonsense'},
          ],
        },
      })
      ..missingFiles.add('/gone/a.csv');
    final scope = await _pump(tester, engine);
    await tester.pumpAndSettle();
    expect(scope.explorer.tabs.map((ExplorerTab t) => t.path), <String?>['/data/people.csv']);
    expect(scope.explorer.active, 0, reason: 'the saved active tab maps to its restored position');
    final notices = scope.app.notifications.records.where((r) => r.notice.message.contains('could not be reopened')).toList();
    expect(notices, hasLength(1));
    expect(notices.single.notice.message, startsWith('2 tabs'));
  });

  testWidgets('unknown formats and broken JSON are ignored', (WidgetTester tester) async {
    for (final json in <String>['{"format": 99, "explorer": {"tabs": [{"kind": "file", "path": "/data/people.csv"}]}}', 'not json', '[]']) {
      final engine = FakeEngine()..openTabsJson = json;
      final scope = await _relaunch(tester, engine);
      await tester.pumpAndSettle();
      expect(scope.explorer.tabs, isEmpty, reason: json);
      expect(scope.app.notifications.records, isEmpty, reason: json);
    }
  });

  testWidgets('exiting keeps the list of what was open', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await _pump(tester, engine);
    scope.sqlStudio.newTab(sql: 'SELECT 1');
    await tester.pumpAndSettle();
    await prepareForExit(scope);
    await tester.pumpAndSettle();
    expect(scope.sqlStudio.tabs, isEmpty, reason: 'the tabs were closed');
    expect(engine.openTabsJson, contains('SELECT 1'), reason: 'but closing them was not saved as "nothing open"');
  });

  testWidgets('edits are saved after a short pause, not on every keystroke', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await _pump(tester, engine);
    final writes = engine.openTabsWrites;
    final tab = scope.sqlStudio.newTab();
    for (final ch in 'SELECT 1'.split('')) {
      tab.editor.text += ch;
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(engine.openTabsWrites, writes, reason: 'still typing');
    await tester.pump(const Duration(seconds: 1));
    expect(engine.openTabsWrites, writes + 1);
    expect(engine.openTabsJson, contains('SELECT 1'));
  });
}
