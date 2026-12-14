import 'package:data_grid/data_grid.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/explorer/explorer_tabs.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';

Future<AppScope> pumpApp(WidgetTester tester, FakeEngine engine, {bool checkUpdates = false}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: checkUpdates));
  await tester.pumpAndSettle();
  return AppScope.of(tester.element(find.byType(Shell)));
}

void main() {
  testWidgets('starts on the home workspace with primary actions', (WidgetTester tester) async {
    final engine = FakeEngine();
    await pumpApp(tester, engine);
    expect(engine.calls, contains('init'));
    expect(find.text('New Project'), findsOneWidget);
    expect(find.text('Open Data File'), findsWidgets);
    expect(find.text('Model. Connect. Explore.'), findsOneWidget);
    // No update traffic when the launch check is disabled.
    expect(engine.calls.where((String c) => c.startsWith('checkUpdates')), isEmpty);
  });

  testWidgets('opens a CSV in a paged grid and sorts by header click', (WidgetTester tester) async {
    final engine = FakeEngine(rowCount: 100000);
    final scope = await pumpApp(tester, engine);
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile('/data/people.csv');
    await tester.pumpAndSettle();

    expect(find.byType(DataGrid), findsOneWidget);
    expect(find.text('people.csv'), findsWidgets);
    expect(find.textContaining('100,000 rows'), findsOneWidget);
    // Only a page is requested, never the whole dataset.
    final pages = engine.calls.where((String c) => c.startsWith('page:')).toList();
    expect(pages, isNotEmpty);
    for (final p in pages) {
      expect(int.parse(p.split(':')[2]), lessThanOrEqualTo(1000));
    }

    final tab = scope.explorer.activeTab! as DatasetTab;
    tab.toggleSort('name');
    await tester.pumpAndSettle();
    expect(engine.calls.last, contains('name+'));
    tab.toggleSort('name');
    await tester.pumpAndSettle();
    expect(engine.calls.last, contains('name-'));

    await scope.explorer.closeActive();
    await tester.pumpAndSettle();
    expect(engine.calls, contains('closeDataset:1'));
    expect(find.byType(DataGrid), findsNothing);
  });

  testWidgets('unsupported files explain why instead of failing', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpApp(tester, engine);
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile('/data/archive.bin');
    await tester.pumpAndSettle();
    expect(find.text('Planned for a later phase.'), findsOneWidget);
  });

  testWidgets('SQL console runs queries and shows errors', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpApp(tester, engine);
    scope.app.setWorkspace(Workspace.explorer);
    final tab = scope.explorer.openSqlConsole(initialSql: 'SELECT 42 AS answer');
    await tester.pumpAndSettle();
    await tab.run();
    await tester.pumpAndSettle();
    expect(engine.calls, contains('sql:SELECT 42 AS answer'));
    expect(find.text('42'), findsOneWidget);
    expect(find.textContaining('1 rows'), findsOneWidget);

    tab.editor.text = 'SELECT boom';
    await tab.run();
    await tester.pumpAndSettle();
    expect(find.textContaining('syntax error'), findsOneWidget);
  });

  testWidgets('offline mode is a user-visible switch persisted through the engine', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpApp(tester, engine);
    scope.app.setWorkspace(Workspace.settings);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Offline mode'));
    await tester.pumpAndSettle();
    expect(engine.network.offlineMode, isTrue);
    expect(scope.app.network.offlineMode, isTrue);
    final tile = tester.widget<SwitchListTile>(find.widgetWithText(SwitchListTile, 'Offline mode'));
    expect(tile.value, isTrue);
    // The status bar shows the offline indicator.
    expect(find.textContaining('Offline'), findsWidgets);
  });

  testWidgets('available update prompts with all four choices and never auto-installs', (WidgetTester tester) async {
    final engine = FakeEngine(
      update: const UpdateStatus(
        state: UpdateState.available,
        currentVersion: '0.1.0',
        latestVersion: '0.2.0',
        releaseNotes: 'Faster grids.',
        artifactName: 'handu-data-studio-0.2.0-linux-x64.AppImage',
        artifactSize: 1024,
        prerelease: false,
        message: 'Version 0.2.0 is available.',
        shouldNotify: true,
      ),
    );
    await pumpApp(tester, engine, checkUpdates: true);
    await tester.pumpAndSettle();
    expect(engine.calls, contains('checkUpdates:false'));
    expect(find.text('Download Update'), findsOneWidget);
    expect(find.text('View Release Notes'), findsOneWidget);
    expect(find.text('Remind Me Later'), findsOneWidget);
    expect(find.text('Skip This Version'), findsOneWidget);

    await tester.tap(find.text('Skip This Version'));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('skip:0.2.0'));
    expect(engine.calls.where((String c) => c.startsWith('install')), isEmpty);
  });

  test('describeError strips bridge wrappers', () {
    expect(describeError(Exception('nope')), 'nope');
  });
}
