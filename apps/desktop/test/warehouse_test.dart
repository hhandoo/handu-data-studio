import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:handu_data_studio/src/warehouse/warehouse_controller.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

Future<AppScope> pumpWarehouse(WidgetTester tester, FakeEngine engine) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  scope.app.setWorkspace(Workspace.warehouse);
  await settle(tester);
  return scope;
}

ValueKey<String> key(String k) => ValueKey<String>(k);

bool noticed(AppScope scope, String part) => scope.app.notifications.records.any((r) => r.notice.message.contains(part));

/// An engine with warehouse "sales" holding one table.
FakeEngine withSales() {
  final e = FakeEngine();
  e.warehouses['sales'] = FakeWarehouse()
    ..objects['main.orders'] = FakeWarehouseObject(
      'main',
      'orders',
      'table',
      <String>['id', 'amount'],
      <List<String?>>[
        <String?>['1', '10'],
        <String?>['2', '20'],
      ],
    );
  return e;
}

void main() {
  testWidgets('the first warehouse is created from the empty state, with names checked', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpWarehouse(tester, engine);
    expect(find.text('No warehouses yet'), findsOneWidget);

    await tester.tap(find.byKey(key('wh-new')));
    await settle(tester);
    await tester.enterText(find.byKey(key('field-Name')), '../escape');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(noticed(scope, 'not a valid warehouse name'), isTrue);
    expect(engine.warehouses, isEmpty);

    await tester.tap(find.byKey(key('wh-new')));
    await settle(tester);
    await tester.enterText(find.byKey(key('field-Name')), 'sales');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(engine.warehouses.keys, <String>['sales']);
    expect(scope.warehouse.current, 'sales');
    expect(find.byKey(key('wh-select')), findsOneWidget);
    expect(find.text('This warehouse is empty'), findsOneWidget);
  });

  testWidgets('objects preview, and a merge load reports what it changed', (WidgetTester tester) async {
    final engine = withSales();
    final scope = await pumpWarehouse(tester, engine);
    expect(find.byKey(key('wh-object-main.orders')), findsOneWidget);
    await tester.tap(find.byKey(key('wh-object-main.orders')));
    await settle(tester);
    expect(find.text('main.orders'), findsOneWidget);
    expect(find.byKey(key('wh-preview-count')), findsOneWidget);
    expect(find.text('2 row(s)'), findsOneWidget);

    // Load with merge: the dialog starts on the selected table.
    await tester.tap(find.byKey(key('wh-load')));
    await settle(tester);
    expect(tester.widget<TextField>(find.byKey(key('wh-load-table'))).controller!.text, 'orders');
    await tester.tap(find.byKey(key('wh-load-source-query')));
    await settle(tester);
    await tester.enterText(find.byKey(key('wh-load-sql')), 'SELECT * FROM staging');
    await tester.tap(find.byKey(key('wh-load-mode-merge')));
    await settle(tester);
    // Merge needs keys before it can run.
    expect(tester.widget<FilledButton>(find.byKey(key('wh-load-confirm'))).onPressed, isNull);
    await tester.enterText(find.byKey(key('wh-load-keys')), 'id, ');
    await settle(tester);
    await tester.tap(find.byKey(key('wh-load-confirm')));
    await settle(tester);
    expect(engine.calls, contains('warehouseLoad:sales:main.orders:query:merge:id:'));
    expect(noticed(scope, 'Loaded main.orders: 1 inserted, 1 updated'), isTrue);
    expect(find.text('3 row(s)'), findsOneWidget);

    // The history tab lists the run.
    await tester.tap(find.byKey(key('wh-tab-loads')));
    await settle(tester);
    expect(find.byKey(key('wh-history-1')), findsOneWidget);
    expect(find.text('merge'), findsOneWidget);
  });

  testWidgets('an incremental file load creates a table; SCD2 and external tables go through their dialogs', (WidgetTester tester) async {
    final engine = withSales();
    final scope = await pumpWarehouse(tester, engine);

    await tester.tap(find.byKey(key('wh-load')));
    await settle(tester);
    await tester.enterText(find.byKey(key('wh-load-table')), 'events');
    await tester.enterText(find.byKey(key('wh-load-path')), '/data/events.csv');
    await tester.tap(find.byKey(key('wh-load-mode-incremental')));
    await settle(tester);
    expect(tester.widget<FilledButton>(find.byKey(key('wh-load-confirm'))).onPressed, isNull, reason: 'needs a watermark');
    await tester.enterText(find.byKey(key('wh-load-watermark')), 'day');
    await settle(tester);
    await tester.tap(find.byKey(key('wh-load-confirm')));
    await settle(tester);
    expect(engine.calls, contains('warehouseLoad:sales:main.events:file:incremental::day'));
    expect(noticed(scope, 'Created main.events: 3 inserted, watermark now 2026-12-03'), isTrue);
    expect(find.byKey(key('wh-object-main.events')), findsOneWidget);

    await tester.tap(find.byKey(key('wh-scd2')));
    await settle(tester);
    await tester.enterText(find.byKey(key('wh-scd-table')), 'dim_customer');
    await tester.enterText(find.byKey(key('wh-scd-sql')), 'SELECT id, city FROM customers');
    await tester.enterText(find.byKey(key('wh-scd-keys')), 'id');
    await tester.enterText(find.byKey(key('wh-scd-tracked')), 'city');
    await tester.enterText(find.byKey(key('wh-scd-as-of')), '2026-01-01');
    await tester.tap(find.byKey(key('wh-scd-close-missing')));
    await settle(tester);
    await tester.tap(find.byKey(key('wh-scd-confirm')));
    await settle(tester);
    expect(engine.calls, contains('warehouseScd2:sales:main.dim_customer:id:city:true:2026-01-01'));
    expect(noticed(scope, 'main.dim_customer as of 2026-01-01 00:00:00: 1 new'), isTrue);

    await tester.tap(find.byKey(key('wh-external')));
    await settle(tester);
    await tester.enterText(find.byKey(key('wh-ext-name')), 'clicks');
    await tester.enterText(find.byKey(key('wh-ext-location')), '/lake/clicks/*/*.parquet');
    await tester.tap(find.byKey(key('wh-ext-hive')));
    await settle(tester);
    await tester.tap(find.byKey(key('wh-ext-confirm')));
    await settle(tester);
    expect(engine.calls, contains('warehouseRegisterExternal:main.clicks:/lake/clicks/*/*.parquet:parquet:true'));
    expect(scope.warehouse.selected, ('main', 'clicks'));
    expect(find.text('External parquet'), findsOneWidget);
    expect(find.text('Reads /lake/clicks/*/*.parquet'), findsOneWidget);
  });

  testWidgets('dropping asks first and says external files are kept', (WidgetTester tester) async {
    final engine = withSales();
    engine.warehouses['sales']!.objects['main.clicks'] = FakeWarehouseObject(
      'main',
      'clicks',
      'external',
      <String>['id'],
      <List<String?>>[],
      location: '/lake/clicks.parquet',
      format: 'parquet',
    );
    final scope = await pumpWarehouse(tester, engine);
    await tester.tap(find.byKey(key('wh-drop-main.clicks')));
    await settle(tester);
    expect(find.textContaining('files at /lake/clicks.parquet are not touched'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('warehouseDropObject')), isEmpty);

    await tester.tap(find.byKey(key('wh-drop-main.clicks')));
    await settle(tester);
    await tester.tap(find.text('Drop'));
    await settle(tester);
    expect(engine.calls, contains('warehouseDropObject:sales:main.clicks'));
    expect(noticed(scope, 'its files were not touched'), isTrue);
    expect(find.byKey(key('wh-object-main.clicks')), findsNothing);
  });

  testWidgets('the SQL tab runs queries, shows errors and refuses extensions', (WidgetTester tester) async {
    final engine = withSales();
    await pumpWarehouse(tester, engine);
    await tester.tap(find.byKey(key('wh-object-main.orders')));
    await settle(tester);
    await tester.tap(find.byKey(key('wh-query-object')));
    await settle(tester);
    expect(tester.widget<TextField>(find.byKey(key('wh-sql'))).controller!.text, 'SELECT * FROM "main"."orders" LIMIT 100');
    await tester.tap(find.byKey(key('wh-run')));
    await settle(tester);
    expect(find.text('1 row(s) · 3 ms'), findsOneWidget);

    await tester.enterText(find.byKey(key('wh-sql')), 'SELEC boom');
    await tester.tap(find.byKey(key('wh-run')));
    await settle(tester);
    expect(find.byKey(key('wh-sql-error')), findsOneWidget);
    expect(find.textContaining('syntax error'), findsOneWidget);

    await tester.enterText(find.byKey(key('wh-sql')), 'INSTALL httpfs');
    await tester.tap(find.byKey(key('wh-run')));
    await settle(tester);
    expect(find.textContaining('extensions is disabled'), findsOneWidget);
  });

  testWidgets('backups are taken, restored with a safety copy, and deleted after confirmation', (WidgetTester tester) async {
    final engine = withSales();
    final scope = await pumpWarehouse(tester, engine);
    await tester.tap(find.byKey(key('wh-tab-backups')));
    await settle(tester);
    expect(find.text('No backups'), findsOneWidget);
    await tester.tap(find.byKey(key('wh-backup-now')));
    await settle(tester);
    const first = 'sales-20261219-120001.duckdb';
    expect(find.byKey(key('wh-restore-$first')), findsOneWidget);

    // Change the data, then restore.
    engine.warehouses['sales']!.objects.remove('main.orders');
    await scope.warehouse.refresh();
    await settle(tester);
    expect(find.byKey(key('wh-object-main.orders')), findsNothing);
    await tester.tap(find.byKey(key('wh-restore-$first')));
    await settle(tester);
    expect(find.textContaining('current state is backed up first'), findsOneWidget);
    await tester.tap(find.text('Restore').last);
    await settle(tester);
    expect(engine.calls, contains('warehouseRestore:sales:$first'));
    expect(find.byKey(key('wh-object-main.orders')), findsOneWidget);
    expect(noticed(scope, 'The state before was saved as sales-20261219-120002-before-restore.duckdb'), isTrue);
    expect(find.text('2026-12-19 12:00:02'), findsOneWidget);

    await tester.tap(find.byKey(key('wh-delete-backup-$first')));
    await settle(tester);
    await tester.tap(find.text('Delete'));
    await settle(tester);
    expect(engine.calls, contains('warehouseDeleteBackup:sales:$first'));
    expect(find.byKey(key('wh-restore-$first')), findsNothing);

    // Storage shows file and backup sizes.
    await tester.tap(find.byKey(key('wh-tab-storage')));
    await settle(tester);
    expect(find.byKey(key('wh-usage-db')), findsOneWidget);
    expect(find.text('Backups (1)'), findsOneWidget);
    expect(find.text('main.orders'), findsOneWidget);
  });

  testWidgets('removing a warehouse asks first and moves it aside', (WidgetTester tester) async {
    final engine = withSales();
    engine.warehouses['archive'] = FakeWarehouse();
    final scope = await pumpWarehouse(tester, engine);
    expect(scope.warehouse.current, 'archive', reason: 'the first by name opens');
    await scope.warehouse.open('sales');
    await settle(tester);
    await tester.tap(find.byKey(key('wh-retire')));
    await settle(tester);
    expect(find.textContaining('Nothing is erased'), findsOneWidget);
    await tester.tap(find.text('Remove'));
    await settle(tester);
    expect(engine.calls, contains('warehouseRetire:sales'));
    expect(noticed(scope, 'moved to /data/warehouses/.deleted/sales-'), isTrue);
    expect(scope.warehouse.current, 'archive');
    expect(scope.warehouse.warehouses.map((w) => w.name), <String>['archive']);
  });

  testWidgets('Ctrl+8 opens the Warehouse workspace', (WidgetTester tester) async {
    final engine = withSales();
    final scope = await pumpWarehouse(tester, engine);
    scope.app.setWorkspace(Workspace.home);
    await settle(tester);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit8);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await settle(tester);
    expect(scope.app.workspace, Workspace.warehouse);
    expect(find.byKey(key('wh-object-main.orders')), findsOneWidget);
    expect(WarehouseController.previewLimit, 500);
  });
}
