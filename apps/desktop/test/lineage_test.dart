import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/catalog/catalog_controller.dart';
import 'package:handu_data_studio/src/catalog/lineage_controller.dart';
import 'package:handu_data_studio/src/catalog/lineage_view.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:material_ui/material_ui.dart';

import 'catalog_test.dart' show customersKey, key, noticed, ordersKey, pumpCatalog, select, withCatalog;
import 'fake_engine.dart';
import 'prep_test.dart' show settle;

const String csvKey = 'file:data/orders.csv';
const String rawKey = 'file:raw/orders_raw.csv';
const String pipeKey = 'pipeline:nightly';
const String dailyKey = 'warehouse:sales/main/daily';
const String bigKey = 'warehouse:sales/main/big';
const String exportKey = 'file:exports/daily.csv';

/// raw.csv → orders.csv → orders → nightly → daily → exports/daily.csv, and
/// orders → big (a view), with column flows into big and daily.
FakeEngine withLineage() {
  final e = withCatalog();
  e.catalog[csvKey] = fakeCatalogAsset(key: csvKey, kind: 'file', name: 'orders.csv', location: 'data');
  e.lineageNodes.addAll(<LineageNodeDto>[
    fakeLineageNode(rawKey, 'file', 'orders_raw.csv', location: 'raw', catalogued: false),
    fakeLineageNode(csvKey, 'file', 'orders.csv', location: 'data', columns: <String>['id', 'email', 'amount']),
    fakeLineageNode(ordersKey, 'warehouse_table', 'orders', location: 'sales.main', columns: <String>['id', 'email', 'amount']),
    fakeLineageNode(pipeKey, 'pipeline', 'Nightly', process: true),
    fakeLineageNode(
      dailyKey,
      'warehouse_table',
      'daily',
      location: 'sales.main',
      columns: <String>['day', 'total'],
      notes: <String>['SQL activity “Odd”: statement 2: the SQL could not be read. Tables it uses may be missing from the graph.'],
    ),
    fakeLineageNode(exportKey, 'file', 'daily.csv', location: 'exports', catalogued: false),
    fakeLineageNode(bigKey, 'warehouse_view', 'big', location: 'sales.main', columns: <String>['id', 'amount']),
  ]);
  e.lineageEdges.addAll(<LineageEdgeDto>[
    fakeLineageEdge(rawKey, csvKey, 'declared', 'declared in the catalogue'),
    fakeLineageEdge(csvKey, ordersKey, 'observed', 'replace load', observedAt: '2026-12-20T08:00:00.000Z'),
    fakeLineageEdge(ordersKey, pipeKey, 'inferred', 'SQL activity “Daily” reads it (from its SQL)'),
    fakeLineageEdge(pipeKey, dailyKey, 'inferred', 'SQL activity “Daily” writes it (from its SQL)'),
    fakeLineageEdge(dailyKey, exportKey, 'observed', 'Copy activity “Export” wrote it', observedAt: '2026-12-20T09:00:00.000Z'),
    fakeLineageEdge(ordersKey, bigKey, 'inferred', 'the view\'s definition'),
  ]);
  e.lineageColumns.addAll(const <LineageColumnDto>[
    LineageColumnDto(
      from: ordersKey,
      fromColumn: 'amount',
      to: bigKey,
      toColumn: 'amount',
      direct: true,
      evidence: 'inferred',
      via: 'the view\'s definition',
    ),
    LineageColumnDto(
      from: ordersKey,
      fromColumn: 'id',
      to: bigKey,
      toColumn: 'id',
      direct: true,
      evidence: 'inferred',
      via: 'the view\'s definition',
    ),
    LineageColumnDto(
      from: ordersKey,
      fromColumn: 'amount',
      to: dailyKey,
      toColumn: 'total',
      direct: false,
      evidence: 'inferred',
      via: 'SQL activity “Daily” (from its SQL)',
    ),
  ]);
  return e;
}

Future<AppScope> pumpLineage(WidgetTester tester, FakeEngine engine, String focus) async {
  final scope = await pumpCatalog(tester, engine);
  await select(tester, focus);
  await tester.tap(find.byKey(key('cat-show-lineage')));
  await settle(tester);
  return scope;
}

Finder node(String k) => find.byKey(ValueKey<String>('lin-node-$k'));

Finder inDetail(Finder f) => find.descendant(of: find.byKey(key('lin-detail')), matching: f);

void main() {
  testWidgets('the lineage around an asset shows each link and how it is known', (WidgetTester tester) async {
    final engine = withLineage();
    final scope = await pumpLineage(tester, engine, ordersKey);
    expect(scope.catalog.view, CatalogView.lineage);
    expect(engine.calls, contains('lineageGraph:$ordersKey:2:2:true'));
    for (final k in <String>[rawKey, csvKey, ordersKey, pipeKey, dailyKey, bigKey]) {
      expect(node(k), findsOneWidget, reason: k);
    }
    // Three steps down is past the shown depth.
    expect(node(exportKey), findsNothing);
    expect(find.byKey(key('lin-more-down-$dailyKey')), findsOneWidget);
    expect(find.byKey(key('lin-incomplete-$dailyKey')), findsOneWidget);
    expect(find.byKey(key('lin-legend')), findsOneWidget);
    expect(find.descendant(of: find.byKey(key('lin-legend')), matching: find.text('Observed')), findsOneWidget);

    // The focus's details: where it comes from, observed, with when.
    expect(inDetail(find.text('Comes from (1)')), findsOneWidget);
    expect(inDetail(find.text('Feeds (2)')), findsOneWidget);
    final load = find.byKey(const ValueKey<String>('lin-link-$csvKey>$ordersKey'));
    expect(find.descendant(of: load, matching: find.text('Observed')), findsOneWidget);
    expect(find.descendant(of: load, matching: find.textContaining('replace load')), findsOneWidget);
    expect(find.descendant(of: load, matching: find.textContaining('Last seen')), findsOneWidget);
    expect(inDetail(find.text('Focus')), findsOneWidget);

    // One more step down shows the export, which is not in the catalogue.
    await tester.tap(find.byKey(key('lin-down-more')));
    await settle(tester);
    expect(engine.calls, contains('lineageGraph:$ordersKey:2:3:false'));
    expect(node(exportKey), findsOneWidget);
    expect(find.byKey(key('lin-more-down-$dailyKey')), findsNothing);
    expect(tester.widget<Text>(find.byKey(key('lin-down-value'))).data, '3');

    // A node's details show what is missing from its lineage; the names of
    // linked nodes select them.
    await tester.tap(node(pipeKey));
    await settle(tester);
    expect(scope.catalog.lineage.selected, pipeKey);
    expect(inDetail(find.text('Process')), findsOneWidget);
    await tester.tap(inDetail(find.text('daily')));
    await settle(tester);
    expect(scope.catalog.lineage.selected, dailyKey);
    expect(inDetail(find.textContaining('the SQL could not be read')), findsOneWidget);
    expect(inDetail(find.text('May be incomplete')), findsOneWidget);
    await tester.tap(find.byKey(key('lin-focus-here')));
    await settle(tester);
    expect(scope.catalog.lineage.focus, dailyKey);
    expect(engine.calls, contains('lineageGraph:$dailyKey:2:3:false'));
    expect(node(bigKey), findsNothing, reason: 'the view is a sibling, not upstream of daily');

    // Rebuild reads the project again.
    final builds = engine.lineageBuilds;
    await tester.tap(find.byKey(key('lin-rebuild')));
    await settle(tester);
    expect(engine.lineageBuilds, builds + 1);

    // A "more" marker, on the edge of its node, makes that node the focus.
    await scope.catalog.lineage.show(ordersKey);
    await scope.catalog.lineage.setDepth(down: 1);
    await settle(tester);
    expect(node(dailyKey), findsNothing);
    final marker = find.byKey(const ValueKey<String>('lin-more-down-$pipeKey'));
    expect(marker.hitTestable(), findsOneWidget);
    await tester.tap(marker);
    await settle(tester);
    expect(scope.catalog.lineage.focus, pipeKey);
    expect(node(dailyKey), findsOneWidget);
  });

  testWidgets('a column is followed upstream and downstream', (WidgetTester tester) async {
    final engine = withLineage();
    final scope = await pumpLineage(tester, engine, ordersKey);
    await tester.tap(find.byKey(key('lin-col-amount')));
    await settle(tester);
    final flows = find.byKey(key('lin-column-flows'));
    expect(find.descendant(of: flows, matching: find.text('orders.amount → big.amount')), findsOneWidget);
    expect(find.descendant(of: flows, matching: find.text('orders.amount → daily.total')), findsOneWidget);
    expect(find.descendant(of: flows, matching: find.textContaining('Copied as is')), findsOneWidget);
    expect(find.descendant(of: flows, matching: find.textContaining('Computed from it')), findsOneWidget);
    // The nodes on the flow show the column; the pipeline between is kept lit.
    final lit = scope.catalog.lineage.highlighted;
    expect(lit.keys.toSet(), <String>{ordersKey, bigKey, dailyKey});
    expect(lit[dailyKey], <String>{'total'});
    expect(find.descendant(of: node(dailyKey), matching: find.text('total')), findsOneWidget);
    final csv = tester.widget<Opacity>(find.descendant(of: node(csvKey), matching: find.byType(Opacity)).first);
    expect(csv.opacity, lessThan(1), reason: 'off the flow');
    final pipe = tester.widget<Opacity>(find.descendant(of: node(pipeKey), matching: find.byType(Opacity)).first);
    expect(pipe.opacity, 1, reason: 'the pipeline carries the flow');

    // From the other end, the same column leads back.
    scope.catalog.lineage.select(dailyKey);
    await settle(tester);
    await tester.tap(find.byKey(key('lin-col-total')));
    await settle(tester);
    expect(find.descendant(of: find.byKey(key('lin-column-flows')), matching: find.text('orders.amount → daily.total')), findsOneWidget);

    // A column without known flows says why.
    await tester.tap(find.byKey(key('lin-col-day')));
    await settle(tester);
    expect(find.textContaining('No column-level lineage is known'), findsOneWidget);
    await tester.tap(find.byKey(key('lin-col-day')));
    await settle(tester);
    expect(find.byKey(key('lin-column-flows')), findsNothing);
  });

  testWidgets('lineage is declared from the catalogue or by key, and shown as declared', (WidgetTester tester) async {
    final engine = withLineage();
    final scope = await pumpLineage(tester, engine, ordersKey);
    await tester.tap(find.byKey(key('lin-declare')));
    await settle(tester);
    expect(engine.calls, contains('lineageDeclared:$ordersKey'));

    // An asset from the catalogue feeds it…
    await tester.enterText(find.byKey(key('lin-pick-filter')), 'cust');
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('lin-pick-$ordersKey')), findsNothing, reason: 'not itself');
    await tester.tap(find.byKey(const ValueKey<String>('lin-pick-$customersKey')));
    await settle(tester);
    await tester.tap(find.byKey(key('lin-decl-add-down')));
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('lin-decl-down-$customersKey')), findsOneWidget);
    // …and a file the catalogue does not know, by its key, is where it comes from.
    await tester.enterText(find.byKey(key('lin-pick-filter')), 'file:inbox/manual.xlsx');
    await settle(tester);
    await tester.tap(find.byKey(key('lin-pick-typed')));
    await settle(tester);
    await tester.tap(find.byKey(key('lin-decl-add-up')));
    await settle(tester);
    // Added by mistake, then removed.
    await tester.enterText(find.byKey(key('lin-pick-filter')), 'orders.csv');
    await settle(tester);
    await tester.tap(find.byKey(const ValueKey<String>('lin-pick-$csvKey')));
    await settle(tester);
    await tester.tap(find.byKey(key('lin-decl-add-up')));
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('lin-decl-up-$csvKey')), findsOneWidget);
    await tester.tap(find.descendant(of: find.byKey(const ValueKey<String>('lin-decl-up-$csvKey')), matching: find.byTooltip('Remove')));
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('lin-decl-up-$csvKey')), findsNothing);
    await tester.tap(find.byKey(key('lin-decl-save')));
    await settle(tester);

    expect(engine.calls, contains('lineageDeclare:$ordersKey:file:inbox/manual.xlsx>$customersKey'));
    expect(noticed(scope, 'Saved the declared lineage of orders'), isTrue);
    expect(node(customersKey), findsOneWidget);
    expect(node('file:inbox/manual.xlsx'), findsOneWidget);
    final link = find.byKey(const ValueKey<String>('lin-link-$ordersKey>$customersKey'));
    expect(find.descendant(of: link, matching: find.text('Declared')), findsOneWidget);
    expect(find.descendant(of: link, matching: find.textContaining('declared in the catalogue')), findsOneWidget);

    // Opening the dialog again starts from what was saved.
    await tester.tap(find.byKey(key('lin-declare')));
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('lin-decl-down-$customersKey')), findsOneWidget);
    expect(find.byKey(key('lin-decl-up-file:inbox/manual.xlsx')), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
  });

  testWidgets('no lineage says so; assets open from the graph; another project starts over', (WidgetTester tester) async {
    final engine = withLineage()..lineageNotes.add('Warehouse “old” could not be read: busy');
    final scope = await pumpCatalog(tester, engine);

    // Nothing chosen yet.
    await tester.tap(find.text('Lineage'));
    await settle(tester);
    expect(find.byKey(key('lin-empty')), findsOneWidget);

    // An asset without lineage.
    await tester.tap(find.text('Assets'));
    await settle(tester);
    await select(tester, customersKey);
    await tester.tap(find.text('Lineage').first);
    await settle(tester);
    expect(find.byKey(key('lin-none')), findsOneWidget);
    expect(find.text('No lineage for customers'), findsOneWidget);
    expect(find.byKey(key('lin-declare-none')), findsOneWidget);

    // Another asset, chosen in the view.
    await tester.tap(find.byKey(key('lin-choose')));
    await settle(tester);
    await tester.tap(find.byKey(const ValueKey<String>('lin-pick-$ordersKey')));
    await settle(tester);
    await tester.tap(find.byKey(key('lin-choose-confirm')));
    await settle(tester);
    expect(scope.catalog.lineage.focus, ordersKey);
    expect(node(ordersKey), findsOneWidget);
    expect(find.text('Warehouse “old” could not be read: busy'), findsOneWidget);

    // A node opens in Assets.
    await tester.tap(node(csvKey));
    await settle(tester);
    await tester.tap(find.byKey(key('lin-open-asset')));
    await settle(tester);
    expect(scope.catalog.view, CatalogView.assets);
    expect(scope.catalog.selectedKey, csvKey);
    expect(find.byKey(key('cat-detail-header')), findsOneWidget);

    // Nodes not in the catalogue cannot be opened there.
    scope.catalog.setView(CatalogView.lineage);
    await settle(tester);
    expect(scope.catalog.lineage.focus, ordersKey, reason: 'the last focus is kept');
    scope.catalog.lineage.select(rawKey);
    await settle(tester);
    expect(find.byKey(key('lin-open-asset')), findsNothing);

    // Another project: the lineage starts over.
    await scope.app.createProject('/home/projects', 'Other');
    await settle(tester);
    expect(scope.catalog.lineage.focus, isNull);
    expect(scope.catalog.lineage.graph, isNull);
  });

  test('the layout puts upstream on the left and keeps linked nodes level', () {
    LineageNodeDto n(String k, int depth) => LineageNodeDto(
      key: k,
      kind: 'file',
      name: k,
      location: '',
      process: false,
      catalogued: true,
      missing: false,
      columns: const <String>[],
      notes: const <String>[],
      depth: depth,
      moreUpstream: false,
      moreDownstream: false,
    );
    final g = LineageGraphDto(
      focus: 'f',
      // "b" sorts before "z" by name, but z's source is above b's.
      nodes: <LineageNodeDto>[n('a1', -1), n('a2', -1), n('f', 0), n('b', 1), n('z', 1), n('q', 0)],
      edges: <LineageEdgeDto>[
        fakeLineageEdge('a1', 'f', 'observed', ''),
        fakeLineageEdge('a2', 'q', 'observed', ''),
        fakeLineageEdge('f', 'z', 'inferred', ''),
        fakeLineageEdge('q', 'b', 'inferred', ''),
      ],
      columns: const <LineageColumnDto>[],
      truncated: false,
      notes: const <String>[],
      builtAt: '',
    );
    final l = LineageLayout.of(g);
    expect(l.positions['a1']!.dx, lessThan(l.positions['f']!.dx));
    expect(l.positions['f']!.dx, lessThan(l.positions['z']!.dx));
    expect(l.positions['f']!.dy, lessThan(l.positions['q']!.dy));
    expect(l.positions['z']!.dy, lessThan(l.positions['b']!.dy), reason: 'z follows f, which is above q');
    final rects = <Rect>[for (final k in l.positions.keys) l.rectOf(k)];
    for (var i = 0; i < rects.length; i++) {
      for (var j = i + 1; j < rects.length; j++) {
        expect(rects[i].overlaps(rects[j]), isFalse);
      }
      expect(rects[i].left >= 0 && rects[i].top >= 0 && rects[i].right <= l.size.width && rects[i].bottom <= l.size.height, isTrue);
    }
    expect(lineageEvidence('observed'), LineageEvidence.observed);
    expect(lineageEvidence('anything else'), LineageEvidence.inferred);
    expect(lineageDeclarable('run:p/t'), isFalse);
  });
}
