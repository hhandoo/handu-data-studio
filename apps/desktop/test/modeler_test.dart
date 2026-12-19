import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/layout_prefs.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/modeler/alignment.dart';
import 'package:handu_data_studio/src/modeler/model_canvas.dart';
import 'package:handu_data_studio/src/modeler/model_doc.dart';
import 'package:handu_data_studio/src/modeler/modeler_controller.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'connections_test.dart' show request;
import 'fake_engine.dart';

Future<AppScope> pumpModeler(WidgetTester tester, FakeEngine engine, {bool project = true, Size size = const Size(1600, 1000)}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.modeler);
  await tester.pumpAndSettle();
  return scope;
}

/// A model with customers (id) and orders (id, customer_id) and no
/// relationship yet.
String shopJson({String id = 'm1'}) => jsonEncode(<String, Object?>{
  'format_version': 1,
  'id': id,
  'name': 'Shop',
  'description': '',
  'kind': 'physical',
  'dialect': 'sqlite',
  'entities': <Object?>[
    <String, Object?>{
      'id': 'e1',
      'name': 'customers',
      'columns': <Object?>[
        <String, Object?>{'id': 'e1c1', 'name': 'id', 'data_type': 'integer', 'nullable': false, 'primary_key': true},
        <String, Object?>{'id': 'e1c2', 'name': 'name', 'data_type': 'text'},
      ],
      'position': <String, Object?>{'x': 32.0, 'y': 32.0},
    },
    <String, Object?>{
      'id': 'e2',
      'name': 'orders',
      'columns': <Object?>[
        <String, Object?>{'id': 'e2c1', 'name': 'id', 'data_type': 'integer', 'nullable': false, 'primary_key': true},
        <String, Object?>{'id': 'e2c2', 'name': 'total', 'data_type': 'decimal(18,2)'},
      ],
      'position': <String, Object?>{'x': 400.0, 'y': 32.0},
    },
  ],
  'relationships': <Object?>[],
});

/// Let pending saves and checks run.

/// A model of cards at the given positions, each with [columns] columns
/// named `<id>c1`, `<id>c2`…
ModelDoc layoutDoc(Map<String, Offset> cards, {int columns = 3}) {
  final doc = ModelDoc.fromJson(shopJson())
    ..entities.clear()
    ..relationships.clear();
  cards.forEach((String id, Offset at) {
    doc.entities.add(
      EntityDoc(
        id: id,
        name: id,
        x: at.dx,
        y: at.dy,
        columns: <ColumnDoc>[for (var i = 1; i <= columns; i++) ColumnDoc(id: '${id}c$i', name: 'c$i', dataType: 'integer')],
      ),
    );
  });
  return doc;
}

RelationshipDoc relate(ModelDoc doc, String id, String parent, String child, {int parentRow = 1, int childRow = 2}) {
  final r = RelationshipDoc(
    id: id,
    parent: parent,
    child: child,
    columns: <ColumnPairDoc>[ColumnPairDoc(parent: '${parent}c$parentRow', child: '${child}c$childRow')],
  );
  doc.relationships.add(r);
  return r;
}

/// Cards (other than the line's own) that a route passes through.
List<String> crossedBy(ModelDoc doc, RelationshipDoc r, List<Offset> route) => <String>[
  for (final e in doc.entities)
    for (var i = 0; i + 1 < route.length; i++)
      if (Rect.fromPoints(
        route[i],
        route[i + 1],
      ).overlaps(e.id == r.parent || e.id == r.child ? CardMetrics.rect(e).deflate(1) : CardMetrics.rect(e)))
        e.id,
];

Future<void> settleTimers(WidgetTester tester) async {
  await tester.pump(const Duration(seconds: 1));
  await tester.pumpAndSettle();
}

void main() {
  group('ModelDoc', () {
    test('round-trips the engine format and keeps every field', () {
      final doc = ModelDoc.fromJson(shopJson());
      doc.entities[0].columns[1]
        ..defaultValue = "'anonymous'"
        ..expression = null
        ..unique = true;
      doc.relationships.add(
        RelationshipDoc(
          id: 'r1',
          parent: 'e1',
          child: 'e2',
          onDelete: 'cascade',
          columns: <ColumnPairDoc>[ColumnPairDoc(parent: 'e1c1', child: 'e2c2')],
        ),
      );
      final again = ModelDoc.fromJson(doc.toJson());
      expect(again.toJson(), doc.toJson());
      final map = jsonDecode(doc.toJson()) as Map<String, Object?>;
      final rel = (map['relationships']! as List<Object?>).first! as Map<String, Object?>;
      expect(rel['on_delete'], 'cascade');
      expect(rel['cardinality'], 'one_to_many');
      final col = ((map['entities']! as List<Object?>).first! as Map<String, Object?>)['columns']! as List<Object?>;
      expect((col[1]! as Map<String, Object?>)['default_value'], "'anonymous'");
    });

    test('missing optional fields take the engine defaults', () {
      final doc = ModelDoc.fromJson(
        '{"format_version":1,"id":"m","name":"n","entities":[{"id":"e1","name":"t","columns":[{"id":"c","name":"a","data_type":"int"}]}]}',
      );
      expect(doc.dialect, 'sqlite');
      expect(doc.kind, 'physical');
      expect(doc.entities.single.columns.single.nullable, isTrue);
      expect(doc.entities.single.role, 'table');
      expect(() => ModelDoc.fromJson('[]'), throwsFormatException);
    });

    test('removing an entity removes its relationships; ids stay unique', () {
      final doc = ModelDoc.fromJson(shopJson())..relationships.add(RelationshipDoc(id: 'r9', parent: 'e1', child: 'e2'));
      expect(doc.freshId('e'), isNot(anyOf('e1', 'e2')));
      expect(doc.freshEntityName('customers'), 'customers_2');
      doc.removeEntity('e1');
      expect(doc.relationships, isEmpty);
    });

    test('relationship lines run around cards in the way', () {
      // A card sits on the straight line between parent and child.
      final doc = layoutDoc(<String, Offset>{'p': Offset.zero, 'block': const Offset(400, 0), 'c': const Offset(800, 0)});
      final r = relate(doc, 'r', 'p', 'c');
      final route = relationshipRoute(doc, r);
      expect(crossedBy(doc, r, route), isEmpty);
      expect(route.first, Offset(CardMetrics.width, CardMetrics.rowCentre(doc.entity('p')!, 'pc1')));
      expect(route.last, Offset(800, CardMetrics.rowCentre(doc.entity('c')!, 'cc2')));

      // The layout seen after Auto layout: a parent in the first column, its
      // child in the third, and two cards stacked in the middle column.
      final shop = layoutDoc(<String, Offset>{
        'customers': const Offset(0, 0),
        'products': const Offset(0, 240),
        'orders': const Offset(420, 0),
        'reviews': const Offset(420, 220),
        'items': const Offset(840, 0),
      }, columns: 4);
      final items = relate(shop, 'r', 'products', 'items');
      expect(crossedBy(shop, items, relationshipRoute(shop, items)), isEmpty, reason: 'products → items avoids orders and reviews');
      // Unobstructed lines stay simple: three segments at most.
      final direct = relate(shop, 'd', 'orders', 'items');
      expect(relationshipRoute(shop, direct).length, lessThanOrEqualTo(4));
    });

    test('routes leave and enter cards horizontally on random layouts', () {
      final rnd = math.Random(7);
      for (var round = 0; round < 40; round++) {
        final cards = <String, Offset>{for (var i = 0; i < 8; i++) 'e$i': Offset(rnd.nextInt(12) * 160.0, rnd.nextInt(8) * 180.0)};
        final doc = layoutDoc(cards);
        for (var i = 0; i < 8; i++) {
          final r = relate(doc, 'r$i', 'e${rnd.nextInt(8)}', 'e${rnd.nextInt(8)}');
          final route = relationshipRoute(doc, r);
          expect(route.length, greaterThanOrEqualTo(2));
          for (var k = 0; k + 1 < route.length; k++) {
            final d = route[k + 1] - route[k];
            expect(d.dx == 0 || d.dy == 0, isTrue, reason: 'segments are horizontal or vertical');
          }
          expect(route[1].dy, route[0].dy, reason: 'leaves the parent horizontally');
          expect(route[route.length - 2].dy, route.last.dy, reason: 'enters the child horizontally');
          final pr = CardMetrics.rect(doc.entity(r.parent)!);
          expect(route.first.dx == pr.left || route.first.dx == pr.right, isTrue);
        }
      }
    });

    test('routing 500 tables and 500 relationships stays fast', () {
      final rnd = math.Random(3);
      final doc = layoutDoc(<String, Offset>{for (var i = 0; i < 500; i++) 'e$i': Offset((i % 25) * 320.0, (i ~/ 25) * 200.0)});
      for (var i = 0; i < 500; i++) {
        relate(doc, 'r$i', 'e${rnd.nextInt(500)}', 'e${rnd.nextInt(500)}');
      }
      final watch = Stopwatch()..start();
      for (final r in doc.relationships) {
        relationshipRoute(doc, r);
      }
      watch.stop();
      // ignore: avoid_print
      print('routed 500 relationships among 500 tables in ${watch.elapsedMilliseconds} ms');
      expect(watch.elapsedMilliseconds, lessThan(5000), reason: 'a guard against runaway cost, not a benchmark');
    });

    test('relationship lines are found near their route', () {
      final doc = ModelDoc.fromJson(shopJson())
        ..relationships.add(
          RelationshipDoc(
            id: 'r1',
            parent: 'e1',
            child: 'e2',
            columns: <ColumnPairDoc>[ColumnPairDoc(parent: 'e1c1', child: 'e2c2')],
          ),
        );
      final route = relationshipRoute(doc, doc.relationships.single);
      expect(route.first.dx, 32 + CardMetrics.width, reason: 'leaves the parent on its right edge');
      expect(route.last.dx, 400, reason: 'enters the child on its left edge');
      final mid = Offset((route[1].dx + route[2].dx) / 2, (route[1].dy + route[2].dy) / 2);
      expect(relationshipAt(doc, mid), 'r1');
      expect(relationshipAt(doc, const Offset(5, 5)), isNull);
    });
  });

  group('ModelerController', () {
    test('new tables are placed where they cover no other table', () {
      final doc = ModelDoc.fromJson(shopJson());
      expect(doc.entities, isNotEmpty);
      for (final e in doc.entities) {
        final at = freeSpot(doc, Offset(e.x + 10, e.y + 10));
        final rect = at & Size(CardMetrics.width, CardMetrics.height(1));
        expect(doc.entities.any((EntityDoc o) => CardMetrics.rect(o).overlaps(rect)), isFalse, reason: 'placed over ${e.name}');
        expect((at - Offset(e.x, e.y)).distance, lessThan(800), reason: 'it stays near the requested spot');
      }
      final empty = ModelDoc.fromJson(shopJson())..entities.clear();
      expect(freeSpot(empty, const Offset(40, 40)), const Offset(40, 40));
    });

    test('singular names for foreign keys', () {
      expect(ModelerController.singular('customers'), 'customer');
      expect(ModelerController.singular('categories'), 'category');
      expect(ModelerController.singular('addresses'), 'address');
      expect(ModelerController.singular('status'), 'status');
      expect(ModelerController.singular('person'), 'person');
    });
  });

  testWidgets('without a project the modeler asks for one', (WidgetTester tester) async {
    await pumpModeler(tester, FakeEngine(), project: false);
    expect(find.text('Data models are kept in a project'), findsOneWidget);
    expect(find.text('New Project'), findsWidgets);
  });

  testWidgets('create a model, add tables and a relationship; undo, redo and autosave', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    expect(find.text('No data models yet'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey<String>('new-model')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const ValueKey<String>('new-model-name')), 'Shop');
    await tester.tap(find.text('Create'));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('createModel:Shop:sqlite'));
    final ctl = scope.modeler;
    expect(ctl.model?.name, 'Shop');

    await tester.tap(find.byTooltip('Add table'));
    await tester.pumpAndSettle();
    final first = ctl.model!.entities.single;
    expect(first.primaryKey.single.name, 'id');
    expect(ctl.selectedEntity?.id, first.id, reason: 'a new table is selected for editing');

    // Rename in the inspector: applied on Enter, as one undo step.
    final original = first.name;
    await tester.enterText(find.byKey(ValueKey<String>('entity-name-${first.id}')), 'customers');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(ctl.model!.entities.single.name, 'customers');
    expect(find.text('customers'), findsWidgets);
    // Enter commits and the field then loses focus; that must not record a second step.
    await tester.tap(find.byTooltip('Undo'));
    await tester.pumpAndSettle();
    expect(ctl.model!.entities.single.name, original);
    await tester.tap(find.byTooltip('Redo'));
    await tester.pumpAndSettle();
    expect(ctl.model!.entities.single.name, 'customers');

    final second = ctl.addEntity(const Offset(480, 64))!;
    ctl.edit((ModelDoc m) => m.entity(second)!.name = 'orders');
    final rel = ctl.addRelationship(first.id, second, 'one_to_many', onDelete: 'cascade')!;
    await tester.pumpAndSettle();
    final orders = ctl.model!.entity(second)!;
    final fk = orders.columns.singleWhere((ColumnDoc c) => c.name == 'customer_id');
    expect(fk.dataType, 'integer');
    expect(ctl.model!.relationship(rel)!.columns.single.child, fk.id);
    expect(find.text('RELATIONSHIP'), findsOneWidget, reason: 'the new relationship is shown in the inspector');

    ctl.undo();
    await tester.pumpAndSettle();
    expect(ctl.model!.relationships, isEmpty);
    expect(ctl.model!.entity(second)!.columns.where((ColumnDoc c) => c.name == 'customer_id'), isEmpty);
    ctl.redo();
    await tester.pumpAndSettle();
    expect(ctl.model!.relationships, hasLength(1));

    await settleTimers(tester);
    expect(engine.calls, contains('saveModel'));
    final saved = ModelDoc.fromJson(engine.modelFiles[ctl.model!.id]!);
    expect(saved.entities.map((EntityDoc e) => e.name), <String>['customers', 'orders']);
    expect(saved.relationships.single.onDelete, 'cascade');
    expect(find.textContaining('Saved'), findsOneWidget);
  });

  testWidgets('dragging a table is one undo step and snaps to the grid', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();
    final ctl = scope.modeler;
    final before = ctl.model!.entity('e1')!;
    final (x0, y0) = (before.x, before.y);

    await tester.drag(find.text('customers'), const Offset(70, 45));
    await tester.pumpAndSettle();
    final after = ctl.model!.entity('e1')!;
    expect(after.x, isNot(x0));
    expect(after.x % ModelerController.grid, 0);
    expect(after.y % ModelerController.grid, 0);
    expect(ctl.canUndo, isTrue);

    ctl.undo();
    await tester.pumpAndSettle();
    expect((ctl.model!.entity('e1')!.x, ctl.model!.entity('e1')!.y), (x0, y0));
    expect(ctl.canUndo, isFalse, reason: 'the whole drag was a single step');
  });

  testWidgets('the inspector is resizable and its width is remembered', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();
    final handle = find.byWidgetPredicate((Widget w) => w is MouseRegion && w.cursor == SystemMouseCursors.resizeColumn).last;
    final x0 = tester.getCenter(handle).dx;
    // The inspector is on the right: dragging the divider left widens it.
    await tester.drag(handle, const Offset(-90, 0));
    await tester.pumpAndSettle();
    final saved = LayoutPrefs.fromJson(engine.layout).modelerInspectorWidth;
    expect(saved, greaterThan(LayoutPrefs.defaultModelerInspectorWidth + 40));
    expect(x0 - tester.getCenter(handle).dx, moreOrLessEquals(saved - LayoutPrefs.defaultModelerInspectorWidth));
  });

  testWidgets('dragging near another table lines it up, shows a guide, and keeps the alignment', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();
    final ctl = scope.modeler;
    final customers = ctl.model!.entity('e1')!;
    final orders = ctl.model!.entity('e2')!;
    // Put orders well below customers, 5 px to the right of its left edge.
    orders
      ..x = customers.x + 5
      ..y = customers.y + 400;
    ctl.beginDrag('e2');
    ctl.dragBy(const Offset(0, 3));
    expect(orders.x, customers.x, reason: 'pulled into line with customers');
    expect(ctl.guides.where((AlignmentGuide g) => g.vertical && g.position == customers.x), isNotEmpty);
    ctl.endDrag();
    expect(ctl.guides, isEmpty);
    expect(orders.x, customers.x, reason: 'the aligned axis is not snapped away');
    expect(orders.y % ModelerController.grid, 0, reason: 'the other axis snaps to the grid');
    expect(ctl.canUndo, isTrue);
  });

  testWidgets('shift-click selects several tables and Delete removes them', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();
    final ctl = scope.modeler;

    await tester.tap(find.text('customers'));
    await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.tap(find.text('orders'));
    await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await tester.pumpAndSettle();
    expect(ctl.selectedEntities, <String>{'e1', 'e2'});
    expect(find.text('2 TABLES'), findsOneWidget);

    await tester.sendKeyEvent(LogicalKeyboardKey.delete);
    await tester.pumpAndSettle();
    expect(ctl.model!.entities, isEmpty);
    ctl.undo();
    await tester.pumpAndSettle();
    expect(ctl.model!.entities, hasLength(2));
  });

  testWidgets('issues are listed, block DDL, and DDL is shown when they are fixed', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..modelIssues = const <ModelIssueDto>[
        ModelIssueDto(
          severity: 'error',
          code: 'invalid_type',
          message: 'orders.total has an invalid type',
          entityId: 'e2',
          columnId: 'e2c2',
        ),
        ModelIssueDto(severity: 'warning', code: 'no_primary_key', message: 'customers has no primary key', entityId: 'e1'),
      ];
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();
    expect(find.text('1 error, 1 warning'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey<String>('issues-toggle')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('orders.total has an invalid type'));
    await tester.pumpAndSettle();
    expect(scope.modeler.selectedEntities, <String>{'e2'}, reason: 'an issue selects what it is about');

    await tester.tap(find.byTooltip('Generate DDL'));
    await tester.pumpAndSettle();
    expect(find.text('DDL cannot be generated yet'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('ddl-text')), findsNothing);
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();

    engine.modelIssues = const <ModelIssueDto>[];
    await tester.tap(find.byTooltip('Generate DDL'));
    await tester.pumpAndSettle();
    expect(find.textContaining('CREATE TABLE "customers"'), findsOneWidget);
  });

  testWidgets('applying DDL needs a writable connection and confirmation', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip('Generate DDL'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('apply-ddl')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Warehouse').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Run DDL on Warehouse?'), findsOneWidget);
    expect(engine.executed, isEmpty, reason: 'nothing runs before confirmation');

    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.executed, isEmpty);

    await tester.tap(find.byKey(const ValueKey<String>('apply-ddl')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Warehouse').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Run DDL'));
    await tester.pumpAndSettle();
    expect(engine.executed.single.$1, profile.id);
    expect(engine.executed.single.$2, 'app');
    expect(engine.executed.single.$3, contains('CREATE TABLE "orders"'));
  });

  testWidgets('comparing with a database shows the plan, flags data loss and runs only after confirmation', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..migrationPlan = const MigrationPlanDto(
        steps: <MigrationStepDto>[
          MigrationStepDto(sql: 'ALTER TABLE "orders" ADD COLUMN "note" TEXT;', summary: 'Add column orders.note', destructive: false),
          MigrationStepDto(
            sql: 'ALTER TABLE "customers" DROP COLUMN "legacy";',
            summary: 'Drop column customers.legacy',
            destructive: true,
          ),
        ],
        manual: <String>['table audit is not in the model and is left as it is'],
        script: '-- script',
        issues: <ModelIssueDto>[],
      );
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip('Compare with database'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Warehouse').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Compare'));
    await tester.pumpAndSettle();
    expect(engine.calls.where((String c) => c.startsWith('diffModel:${profile.id}:app')), hasLength(1));
    expect(find.text('Changes to the database'), findsOneWidget);
    expect(find.text('Add column orders.note'), findsOneWidget);
    expect(find.text('May lose data'), findsOneWidget, reason: 'only the drop is flagged');
    expect(find.text('table audit is not in the model and is left as it is'), findsOneWidget);

    // Asking to drop missing tables compares again with that option.
    await tester.tap(find.byKey(const ValueKey<String>('migration-drop-tables')));
    await tester.pumpAndSettle();
    expect(engine.calls.last, endsWith(':drop=true'));

    await tester.tap(find.byKey(const ValueKey<String>('apply-migration')));
    await tester.pumpAndSettle();
    expect(find.text('Run, including 1 that may lose data'), findsOneWidget);
    expect(engine.executed, isEmpty, reason: 'nothing runs before confirmation');
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.executed, isEmpty);

    await tester.tap(find.byKey(const ValueKey<String>('apply-migration')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Run, including 1 that may lose data'));
    await tester.pumpAndSettle();
    expect(engine.executed.single.$1, profile.id);
    expect(engine.executed.single.$3, 'ALTER TABLE "orders" ADD COLUMN "note" TEXT;\nALTER TABLE "customers" DROP COLUMN "legacy";');
    expect(find.text('Changes to the database'), findsNothing, reason: 'the dialog closes after a successful run');
  });

  testWidgets('a matching database and a model with errors are reported, with nothing to apply', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await tester.pumpAndSettle();
    Future<void> compare() async {
      await tester.tap(find.byTooltip('Compare with database'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Warehouse').last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Compare'));
      await tester.pumpAndSettle();
    }

    await compare();
    expect(find.text('The database matches the model'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('apply-migration')), findsNothing);
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();

    engine.migrationPlan = const MigrationPlanDto(
      steps: <MigrationStepDto>[],
      manual: <String>[],
      script: '',
      issues: <ModelIssueDto>[ModelIssueDto(severity: 'error', code: 'invalid_type', message: 'orders.total has an invalid type')],
    );
    await compare();
    expect(find.text('Fix the model first'), findsOneWidget);
    expect(find.text('orders.total has an invalid type'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('apply-migration')), findsNothing);
  });

  testWidgets('suggested relationships are only added when accepted', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..modelSuggestions = const <RelationshipSuggestionDto>[
        RelationshipSuggestionDto(
          parentId: 'e1',
          childId: 'e2',
          parentColumnId: 'e1c1',
          childColumnId: 'e2c2',
          cardinality: 'one_to_many',
          reason: 'test suggestion',
        ),
      ];
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip('Suggest relationships'));
    await tester.pumpAndSettle();
    expect(find.text('test suggestion'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(scope.modeler.model!.relationships, isEmpty);

    await tester.tap(find.byTooltip('Suggest relationships'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('suggestion-0')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Add 1'));
    await tester.pumpAndSettle();
    final rel = scope.modeler.model!.relationships.single;
    expect((rel.parent, rel.child, rel.columns.single.child), ('e1', 'e2', 'e2c2'));
  });

  testWidgets('unsaved edits are saved before the project closes', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    await scope.modeler.open('m1');
    scope.modeler.edit((ModelDoc m) => m.name = 'Renamed');
    engine.calls.clear();
    await scope.app.closeProject();
    await tester.pumpAndSettle();
    expect(engine.calls, <String>['saveModel', 'closeProject']);
    expect(ModelDoc.fromJson(engine.modelFiles['m1']!).name, 'Renamed');
    expect(scope.modeler.model, isNull);
    expect(find.text('Data models are kept in a project'), findsOneWidget);
  });

  testWidgets('versions restore as an undoable edit; delete asks first', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    engine.modelFiles['m1'] = shopJson();
    final ctl = scope.modeler;
    await ctl.open('m1');
    await ctl.saveVersion('before cleanup');
    ctl.edit((ModelDoc m) => m.removeEntity('e2'));
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip('Versions'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Restore'));
    await tester.pumpAndSettle();
    expect(ctl.model!.entities, hasLength(2));
    ctl.undo();
    expect(ctl.model!.entities, hasLength(1));

    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete model…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.calls.where((String c) => c.startsWith('deleteModel')), isEmpty);

    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete model…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('deleteModel:m1'));
    expect(ctl.model, isNull);
    expect(find.text('No data models yet'), findsOneWidget);
  });

  testWidgets('import from a connected database opens the new model', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpModeler(tester, engine);
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await tester.pumpAndSettle();

    await tester.tap(find.text('Import from Database'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Warehouse').last);
    await tester.pumpAndSettle();
    expect(find.text('Schema'), findsOneWidget, reason: 'PostgreSQL has schemas');
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('reverseEngineerModel:${profile.id}:app:public'));
    expect(scope.modeler.model?.entities.single.name, 'customers');
  });

  for (final size in const <Size>[Size(1280, 720), Size(3840, 2160)]) {
    testWidgets('the editor lays out without overflow at ${size.width.toInt()}x${size.height.toInt()}', (WidgetTester tester) async {
      final engine = FakeEngine();
      final scope = await pumpModeler(tester, engine, size: size);
      expect(tester.takeException(), isNull, reason: 'model list');
      engine.modelFiles['m1'] = shopJson();
      await scope.modeler.open('m1');
      await tester.pumpAndSettle();
      for (final select in <void Function()>[
        () => scope.modeler.clearSelection(),
        () => scope.modeler.selectEntity('e1'),
        () => scope.modeler.selectAll(),
        () => scope.modeler.selectRelationship(scope.modeler.addRelationship('e1', 'e2', 'many_to_many')!),
      ]) {
        select();
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: 'selection ${scope.modeler.selectedEntities} at $size');
      }
    });
  }
}
