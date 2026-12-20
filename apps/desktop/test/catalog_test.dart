import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/catalog/catalog_controller.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'connections_test.dart' show request;
import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

ValueKey<String> key(String k) => ValueKey<String>(k);

bool noticed(AppScope scope, String part) => scope.app.notifications.records.any((r) => r.notice.message.contains(part));

const String ordersKey = 'warehouse:sales/main/orders';
const String customersKey = 'warehouse:sales/main/customers';

CatalogAssetColumnDto col(String name, String type, {List<CatalogSuggestionDto> suggest = const <CatalogSuggestionDto>[]}) =>
    CatalogAssetColumnDto(name: name, dataType: type, nullable: true, sourceDescription: '', suggestions: suggest);

/// An engine whose catalogue knows warehouse tables "orders" and "customers".
FakeEngine withCatalog() {
  final e = FakeEngine();
  e.catalog[ordersKey] = fakeCatalogAsset(
    key: ordersKey,
    name: 'orders',
    source: 'warehouse:sales',
    location: 'warehouse sales · main',
    columns: <CatalogAssetColumnDto>[
      col('id', 'BIGINT'),
      col(
        'email',
        'VARCHAR',
        suggest: const <CatalogSuggestionDto>[CatalogSuggestionDto(sensitivity: 'contact', matched: 'email')],
      ),
      col('amount', 'DOUBLE'),
    ],
  );
  e.catalog[customersKey] = fakeCatalogAsset(
    key: customersKey,
    name: 'customers',
    source: 'warehouse:sales',
    location: 'warehouse sales · main',
    columns: <CatalogAssetColumnDto>[col('id', 'BIGINT'), col('name', 'VARCHAR')],
  );
  return e;
}

Future<AppScope> pumpCatalog(WidgetTester tester, FakeEngine engine, {bool project = true}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.catalog);
  await settle(tester);
  return scope;
}

Future<void> select(WidgetTester tester, String assetKey) async {
  await tester.tap(find.byKey(key('cat-hit-$assetKey')));
  await settle(tester);
}

void main() {
  testWidgets('the catalogue needs a project, then lists what reading the project finds', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..catalogPending.addAll(<CatalogAssetDto>[
        fakeCatalogAsset(key: 'file:data/trips.csv', kind: 'file', name: 'trips.csv', location: 'data'),
        fakeCatalogAsset(key: 'pipeline:nightly', kind: 'pipeline', name: 'Nightly load'),
      ]);
    final scope = await pumpCatalog(tester, engine, project: false);
    expect(find.text('The catalogue belongs to a project'), findsOneWidget);
    expect(engine.calls.where((String c) => c.startsWith('catalog')), isEmpty);

    // Opening a project while the workspace is shown loads its catalogue:
    // what is known first, then a read of the project and warehouses.
    await scope.app.createProject('/home/projects', 'Demo');
    await settle(tester);
    expect(engine.calls, containsAllInOrder(<String>['catalogSearch:', 'catalogRefresh', 'catalogSearch:']));
    expect(find.byKey(key('cat-hit-file:data/trips.csv')), findsOneWidget);
    expect(find.byKey(key('cat-hit-pipeline:nightly')), findsOneWidget);
    expect(find.text('2 assets'), findsOneWidget);
    expect(noticed(scope, 'Catalogue: 2 found, 2 new'), isTrue);
    expect(find.byKey(key('cat-overview')), findsOneWidget);

    // Another project starts from nothing.
    await scope.app.closeProject();
    await settle(tester);
    expect(scope.catalog.result, isNull);
    expect(find.text('The catalogue belongs to a project'), findsOneWidget);
  });

  testWidgets('an asset is described, classified, tagged and saved only when Save is pressed', (WidgetTester tester) async {
    final engine = withCatalog();
    final scope = await pumpCatalog(tester, engine);
    await select(tester, ordersKey);
    expect(find.byKey(key('cat-detail-header')), findsOneWidget);
    expect(find.byKey(key('cat-save')), findsNothing);

    await tester.enterText(find.byKey(key('cat-description')), 'One row per order.');
    await tester.enterText(find.byKey(key('cat-owner')), 'Finance');
    await tester.pump();
    expect(find.byKey(key('cat-save')), findsOneWidget);
    await tester.tap(find.byKey(key('cat-classification')));
    await settle(tester);
    await tester.tap(find.text('Confidential').last);
    await settle(tester);
    await tester.tap(find.byKey(key('cat-sens-financial')));
    await tester.pump();
    await tester.enterText(find.byKey(key('cat-tag-input')), 'gold');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pump();
    await tester.enterText(find.byKey(key('cat-retention-days')), '365');
    await tester.pump();
    expect(engine.calls.where((String c) => c.startsWith('catalogSave')), isEmpty);

    await tester.tap(find.byKey(key('cat-save')));
    await settle(tester);
    final saved = engine.catalog[ordersKey]!.annotation;
    expect(saved.description, 'One row per order.');
    expect(saved.owner, 'Finance');
    expect(saved.classification, 'confidential');
    expect(saved.sensitivity, <String>['financial']);
    expect(saved.tags, <String>['gold']);
    expect(saved.retentionDays, 365);
    expect(find.byKey(key('cat-save')), findsNothing);
    expect(noticed(scope, 'Saved what the project says about orders'), isTrue);
    // The list shows what was saved.
    expect(find.descendant(of: find.byKey(key('cat-hit-$ordersKey')), matching: find.text('Confidential')), findsOneWidget);

    // Unsaved edits are not dropped silently.
    await tester.enterText(find.byKey(key('cat-description')), 'Changed');
    await tester.pump();
    await select(tester, customersKey);
    expect(find.text('Discard your changes to orders?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(scope.catalog.selectedKey, ordersKey);
    expect(scope.catalog.dirty, isTrue);
    await select(tester, customersKey);
    await tester.tap(find.widgetWithText(FilledButton, 'Discard'));
    await settle(tester);
    expect(scope.catalog.selectedKey, customersKey);
    expect(engine.catalog[ordersKey]!.annotation.description, 'One row per order.');

    // Discard puts the saved text back.
    await tester.enterText(find.byKey(key('cat-description')), 'Draft');
    await tester.pump();
    await tester.tap(find.byKey(key('cat-discard')));
    await settle(tester);
    expect(scope.catalog.dirty, isFalse);
    expect(tester.widget<TextField>(find.byKey(key('cat-description'))).controller!.text, '');
  });

  testWidgets('column-name suggestions apply only when accepted; column notes are edited', (WidgetTester tester) async {
    final engine = withCatalog();
    final scope = await pumpCatalog(tester, engine);
    await select(tester, ordersKey);
    expect(find.byKey(key('cat-suggest-email-contact')), findsOneWidget);
    expect(scope.catalog.dirty, isFalse);

    await tester.tap(find.byKey(key('cat-suggest-email-contact')));
    await settle(tester);
    expect(find.byKey(key('cat-suggest-email-contact')), findsNothing);
    expect(scope.catalog.dirty, isTrue);
    expect(engine.catalog[ordersKey]!.annotation.columns, isEmpty);

    await tester.tap(find.byKey(key('cat-col-edit-amount')));
    await settle(tester);
    await tester.enterText(find.byKey(key('cat-colnote-description')), 'Gross, in euros');
    await tester.tap(find.byKey(key('cat-colnote-sens-financial')));
    await tester.enterText(find.byKey(key('cat-colnote-tags')), 'money, kpi');
    await tester.tap(find.byKey(key('cat-colnote-apply')));
    await settle(tester);
    expect(find.text('Gross, in euros'), findsOneWidget);

    await tester.tap(find.byKey(key('cat-save')));
    await settle(tester);
    final cols = <String, CatalogColumnNoteDto>{for (final c in engine.catalog[ordersKey]!.annotation.columns) c.column: c};
    expect(cols['email']!.sensitivity, <String>['contact']);
    expect(cols['amount']!.description, 'Gross, in euros');
    expect(cols['amount']!.sensitivity, <String>['financial']);
    expect(cols['amount']!.tags, <String>['money', 'kpi']);
    // A sensitivity that is declared is no longer suggested.
    expect(find.byKey(key('cat-suggest-email-contact')), findsNothing);
  });

  testWidgets('search words and filters narrow the list', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.catalog['connection:Shop/main//v_sales'] = fakeCatalogAsset(
      key: 'connection:Shop/main//v_sales',
      kind: 'db_view',
      name: 'v_sales',
      source: 'connection:Shop/main',
      location: 'Shop · main',
    );
    final scope = await pumpCatalog(tester, engine);
    expect(find.text('3 assets'), findsOneWidget);

    await tester.enterText(find.byKey(key('cat-search')), 'cust');
    await settle(tester);
    expect(find.byKey(key('cat-hit-$customersKey')), findsOneWidget);
    expect(find.byKey(key('cat-hit-$ordersKey')), findsNothing);
    await tester.enterText(find.byKey(key('cat-search')), '');
    await settle(tester);

    await tester.tap(find.byKey(key('cat-filter-kind')));
    await settle(tester);
    await tester.tap(find.text('Database view'));
    await settle(tester);
    expect(scope.catalog.filter.kinds, <String>['db_view']);
    expect(find.text('1 asset'), findsOneWidget);
    expect(find.byKey(key('cat-hit-connection:Shop/main//v_sales')), findsOneWidget);
    expect(find.text('Kind · 1'), findsOneWidget);

    await tester.tap(find.byKey(key('cat-filter-clear')));
    await settle(tester);
    await tester.tap(find.byKey(key('cat-filter-sensitive')));
    await settle(tester);
    expect(find.text('Nothing matches'), findsOneWidget);
    await tester.tap(find.byKey(key('cat-filter-clear')));
    await settle(tester);
    expect(find.text('3 assets'), findsOneWidget);
  });

  testWidgets('schema changes are reviewed; a missing asset is forgotten or its notes moved', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.catalog[ordersKey] = fakeCatalogAsset(
      key: ordersKey,
      name: 'orders',
      source: 'warehouse:sales',
      columns: <CatalogAssetColumnDto>[col('id', 'BIGINT'), col('total', 'DOUBLE')],
      drift: const <CatalogDriftDto>[
        CatalogDriftDto(
          id: 1,
          detectedAt: '2026-12-20T09:00:00.000Z',
          changes: <String>['amount removed (was DOUBLE)', 'total added (DOUBLE)'],
        ),
      ],
    );
    const oldKey = 'warehouse:sales/main/order_lines';
    engine.catalog[oldKey] = fakeCatalogAsset(
      key: oldKey,
      name: 'order_lines',
      source: 'warehouse:sales',
      missingSince: '2026-12-20T09:00:00.000Z',
      annotation: copyAnnotation(emptyAnnotation, description: 'Lines of each order', owner: 'Sales'),
    );
    const goneKey = 'warehouse:sales/main/tmp';
    engine.catalog[goneKey] = fakeCatalogAsset(
      key: goneKey,
      name: 'tmp',
      source: 'warehouse:sales',
      missingSince: '2026-12-20T09:00:00.000Z',
    );
    final scope = await pumpCatalog(tester, engine);

    await select(tester, ordersKey);
    expect(find.byKey(key('cat-drift-banner')), findsOneWidget);
    expect(find.text('amount removed (was DOUBLE)'), findsOneWidget);
    await tester.tap(find.byKey(key('cat-review')));
    await settle(tester);
    expect(engine.calls, contains('catalogReview:$ordersKey'));
    expect(find.byKey(key('cat-drift-banner')), findsNothing);
    expect(find.textContaining('Reviewed '), findsOneWidget);

    // A renamed table: its notes move to what it is now.
    await select(tester, oldKey);
    expect(find.byKey(key('cat-missing-banner')), findsOneWidget);
    await tester.tap(find.byKey(key('cat-move')));
    await settle(tester);
    expect(find.byKey(key('cat-move-$goneKey')), findsNothing, reason: 'missing assets are not offered');
    await tester.tap(find.byKey(key('cat-move-$customersKey')));
    await tester.pump();
    await tester.tap(find.byKey(key('cat-move-confirm')));
    await settle(tester);
    expect(engine.calls, contains('catalogMove:$oldKey>$customersKey'));
    expect(engine.catalog[customersKey]!.annotation.description, 'Lines of each order');
    expect(scope.catalog.selectedKey, customersKey);

    // Forgetting asks first and removes only this computer's record.
    await select(tester, goneKey);
    expect(find.byKey(key('cat-move')), findsNothing, reason: 'nothing to move');
    await tester.tap(find.byKey(key('cat-forget')));
    await settle(tester);
    expect(find.text('Forget tmp on this computer?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Forget'));
    await settle(tester);
    expect(engine.catalog.containsKey(goneKey), isFalse);
    expect(scope.catalog.selectedKey, isNull);
    expect(find.byKey(key('cat-hit-$goneKey')), findsNothing);
  });

  testWidgets('the glossary adds and edits terms; a term in use is not removed', (WidgetTester tester) async {
    final engine = withCatalog();
    final scope = await pumpCatalog(tester, engine);
    await tester.tap(find.text('Glossary'));
    await settle(tester);
    expect(find.text('No glossary terms yet'), findsOneWidget);

    await tester.tap(find.byKey(key('cat-first-term')));
    await settle(tester);
    await tester.enterText(find.byKey(key('cat-term-name')), 'Customer');
    await tester.enterText(find.byKey(key('cat-term-definition')), 'Someone who has placed an order.');
    await tester.enterText(find.byKey(key('cat-term-synonyms')), 'client, buyer');
    await tester.tap(find.byKey(key('cat-term-save')));
    await settle(tester);
    expect(engine.terms.single.synonyms, <String>['client', 'buyer']);
    expect(find.text('Also called client, buyer'), findsOneWidget);
    expect(find.text('Not used'), findsOneWidget);

    await tester.tap(find.byKey(key('cat-term-edit-customer')));
    await settle(tester);
    await tester.enterText(find.byKey(key('cat-term-owner')), 'Sales');
    await tester.tap(find.byKey(key('cat-term-save')));
    await settle(tester);
    expect(engine.terms.single.owner, 'Sales');
    expect(engine.calls, contains('catalogSaveTerm:customer:Customer'));

    // Attach it to an asset from the asset's page.
    await tester.tap(find.text('Assets'));
    await settle(tester);
    await select(tester, customersKey);
    await tester.tap(find.byKey(key('cat-add-term')));
    await settle(tester);
    await tester.tap(find.text('Customer').last);
    await settle(tester);
    await tester.tap(find.byKey(key('cat-save')));
    await settle(tester);
    expect(engine.catalog[customersKey]!.annotation.terms, <String>['customer']);

    await tester.tap(find.text('Glossary'));
    await settle(tester);
    expect(find.text('Used by 1'), findsOneWidget);
    expect(tester.widget<ToolbarIconButton>(find.byKey(key('cat-term-delete-customer'))).onPressed, isNull);

    // "Used by" shows the assets that use it.
    await tester.tap(find.byKey(key('cat-term-used-customer')));
    await settle(tester);
    expect(scope.catalog.view, CatalogView.assets);
    expect(find.text('Term: Customer'), findsOneWidget);
    expect(find.byKey(key('cat-hit-$customersKey')), findsOneWidget);
    expect(find.byKey(key('cat-hit-$ordersKey')), findsNothing);

    // Once nothing uses it, it can be removed, after a confirmation.
    await select(tester, customersKey);
    await tester.tap(find.descendant(of: find.byKey(key('cat-term-customer')), matching: find.byTooltip('Delete')));
    await settle(tester);
    await tester.tap(find.byKey(key('cat-save')));
    await settle(tester);
    await tester.tap(find.text('Glossary'));
    await settle(tester);
    await tester.tap(find.byKey(key('cat-term-delete-customer')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(engine.terms, isEmpty);
    expect(find.text('No glossary terms yet'), findsOneWidget);
  });

  testWidgets('a connection is read only through a session the person opened', (WidgetTester tester) async {
    final engine = withCatalog();
    final scope = await pumpCatalog(tester, engine);
    await tester.tap(find.byKey(key('cat-scan')));
    await settle(tester);
    expect(find.textContaining('No connection is open'), findsOneWidget);
    await tester.tap(find.byKey(key('cat-scan-go-connections')));
    await settle(tester);
    expect(scope.app.workspace, Workspace.connections);
    expect(engine.calls.where((String c) => c.startsWith('catalogScan')), isEmpty);

    final p = await engine.saveConnection(request('Shop', password: 'secret'));
    engine.catalogConnections[p.id] = <CatalogAssetDto>[
      fakeCatalogAsset(
        key: 'connection:Shop/app/public/invoices',
        kind: 'db_table',
        name: 'invoices',
        source: 'connection:Shop/app',
        location: 'Shop · app · public',
      ),
    ];
    await scope.connections.load();
    await scope.connections.connect(p.id);
    scope.app.setWorkspace(Workspace.catalog);
    await settle(tester);

    await tester.tap(find.byKey(key('cat-scan')));
    await settle(tester);
    // The database the session is using is filled in.
    expect(tester.widget<TextField>(find.byKey(key('cat-scan-database'))).controller!.text, 'app');
    await tester.enterText(find.byKey(key('cat-scan-max')), '0');
    await tester.pump();
    expect(tester.widget<FilledButton>(find.byKey(key('cat-scan-run'))).onPressed, isNull);
    await tester.enterText(find.byKey(key('cat-scan-max')), '200');
    await tester.pump();
    await tester.tap(find.byKey(key('cat-scan-run')));
    await settle(tester);
    expect(engine.calls, contains('catalogScan:${p.id}:app:200'));
    expect(find.byKey(key('cat-hit-connection:Shop/app/public/invoices')), findsOneWidget);
    expect(noticed(scope, 'Catalogue: 1 found, 1 new'), isTrue);
  });
}
