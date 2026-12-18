// Drives the Data Modeler through its screens (taps, typing, dialogs) with the
// real Rust engine, as a person would. Run:
//   xvfb-run -a flutter test integration_test/modeler_ui_test.dart -d linux
// Add --dart-define=HDS_SHOTS=<folder> to also save a screenshot of each step.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/modeler/model_canvas.dart';
import 'package:handu_data_studio/src/modeler/model_doc.dart';
import 'package:handu_data_studio/src/rust/frb_generated.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';

const String _shots = String.fromEnvironment('HDS_SHOTS');

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  late Directory tmp;
  setUpAll(() async {
    await RustLib.init();
    tmp = await Directory.systemTemp.createTemp('hds-modeler-ui-');
  });
  tearDownAll(() async {
    await tmp.delete(recursive: true);
  });

  testWidgets('Data Modeler through the UI: import, edit, relate, check, generate, apply, version', (WidgetTester tester) async {
    tester.view
      ..physicalSize = const Size(1600, 1000)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);

    Future<void> settle() async {
      // Covers the modeler's validation (250 ms) and autosave (800 ms) delays.
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
    }

    Future<void> shot(String name) async {
      await settle();
      if (_shots.isEmpty) {
        return;
      }
      final view = tester.binding.renderViews.first;
      final layer = view.debugLayer! as OffsetLayer;
      final img = await layer.toImage(Offset.zero & view.size, pixelRatio: 2);
      final bytes = await img.toByteData(format: ui.ImageByteFormat.png);
      Directory(_shots).createSync(recursive: true);
      File('$_shots/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    }

    Future<void> pick(Finder dropdown, String item) async {
      await tester.tap(dropdown);
      await settle();
      await tester.tap(find.text(item).last);
      await settle();
    }

    Future<void> type(Finder field, String text) async {
      await tester.tap(field);
      await tester.pump();
      await tester.enterText(field, text);
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await settle();
    }

    Finder card(String name) => find.byWidgetPredicate((Widget w) => w is EntityCard && w.entity.name == name);

    await tester.pumpWidget(
      HanduDataStudio(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await settle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final conns = scope.connections;
    final modeler = scope.modeler;
    expect(await scope.app.createProject(tmp.path, 'Shop'), isTrue);

    Future<String> sqlite(String name, String path) async {
      await File(path).writeAsBytes(<int>[]);
      final saved = await engine.saveConnection(
        SaveConnectionRequest(
          name: name,
          settings: ConnectionSettingsDto(
            driver: 'sqlite',
            host: '',
            port: 0,
            database: '',
            username: '',
            filePath: path,
            tlsMode: TlsModeDto.disable,
            caCertPath: '',
            clientCertPath: '',
            clientKeyPath: '',
            readOnly: false,
            connectTimeoutSecs: 15,
            queryTimeoutSecs: 0,
          ),
          favorite: false,
          tags: const <String>[],
          description: '',
          passwordAction: PasswordAction.keep,
          passwordStore: 'os',
        ),
      );
      await conns.load();
      expect((await conns.connect(saved.id)).status, ConnectStatus.connected);
      return saved.id;
    }

    final source = await sqlite('Shop database', '${tmp.path}/shop.sqlite');
    await engine.executeOnConnection(
      source,
      null,
      'CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT UNIQUE); '
      'CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE, '
      'placed_at TEXT NOT NULL, total NUMERIC); '
      'CREATE TABLE products (id INTEGER PRIMARY KEY, title TEXT NOT NULL, price NUMERIC NOT NULL); '
      // No declared foreign key to products: the suggestion step should find it.
      'CREATE TABLE order_items (order_id INTEGER NOT NULL REFERENCES orders(id), product_id INTEGER NOT NULL, '
      'quantity INTEGER NOT NULL, PRIMARY KEY (order_id, product_id))',
      10,
    );
    final target = await sqlite('Empty target', '${tmp.path}/target.sqlite');

    // 1. Open the workspace from the navigation.
    await tester.tap(find.text('Data Modeler').first);
    await shot('01-model-list');
    expect(find.text('Import from Database'), findsOneWidget);

    // 2. Import from the connected database.
    await tester.tap(find.text('Import from Database'));
    await settle();
    await pick(find.byKey(const ValueKey<String>('target-connection')), 'Shop database');
    await shot('02-import-dialog');
    await tester.tap(find.widgetWithText(FilledButton, 'Import'));
    await shot('03-imported');
    final m = modeler.model!;
    expect(m.entities.map((EntityDoc e) => e.name).toSet(), <String>{'customers', 'orders', 'products', 'order_items'});
    expect(m.relationships, hasLength(2));
    expect(card('orders'), findsOneWidget);
    expect(scope.app.notifications.records.first.notice.message, startsWith('Imported'));

    // 3. Select a table on the canvas: the inspector shows it.
    await tester.tap(card('orders'));
    await shot('04-table-selected');
    final orders = m.entities.singleWhere((EntityDoc e) => e.name == 'orders').id;
    expect(modeler.selectedEntities, <String>{orders});
    expect(find.byKey(ValueKey<String>('entity-name-$orders')), findsOneWidget);

    // 4. Suggested relationships: order_items.product_id → products.id.
    await tester.tap(find.byTooltip('Suggest relationships'));
    await settle();
    expect(find.text('Suggested relationships'), findsOneWidget);
    final suggestion = find.byWidgetPredicate(
      (Widget w) => w is CheckboxListTile && w.title is Text && ((w.title! as Text).data ?? '').startsWith('products.id'),
    );
    expect(suggestion, findsOneWidget);
    await tester.tap(suggestion);
    await shot('05-suggestions');
    await tester.tap(find.widgetWithText(FilledButton, 'Add 1'));
    await settle();
    expect(modeler.model!.relationships, hasLength(3));

    // 5. Add a table and type its name and a column in the inspector.
    await tester.tap(find.byTooltip('Add table'));
    await settle();
    final reviews = modeler.selectedEntities.single;
    final placed = CardMetrics.rect(modeler.model!.entity(reviews)!);
    for (final e in modeler.model!.entities.where((EntityDoc e) => e.id != reviews)) {
      expect(CardMetrics.rect(e).overlaps(placed), isFalse, reason: 'a new table does not cover ${e.name}');
    }
    await type(find.byKey(ValueKey<String>('entity-name-$reviews')), 'reviews');
    expect(modeler.model!.entity(reviews)!.name, 'reviews');
    final before = modeler.model!.entity(reviews)!.columns.length;
    await tester.tap(find.byKey(const ValueKey<String>('add-column')));
    await settle();
    final stars = modeler.model!.entity(reviews)!.columns.last.id;
    expect(modeler.model!.entity(reviews)!.columns.length, before + 1);
    await type(find.byKey(ValueKey<String>('col-name-$stars')), 'stars');
    await type(find.byKey(ValueKey<String>('col-type-$stars')), 'smallint');
    await tester.tap(find.byKey(ValueKey<String>('col-NN-$stars')));
    await shot('06-new-table');
    final starsDoc = modeler.model!.entity(reviews)!.column(stars)!;
    expect((starsDoc.name, starsDoc.dataType, starsDoc.nullable), ('stars', 'smallint', false));

    // 6. Relate customers (parent) to reviews (child) with the dialog.
    await tester.tap(find.byTooltip('Add relationship'));
    await settle();
    await pick(find.byKey(const ValueKey<String>('rel-parent')), 'customers');
    await pick(find.byKey(const ValueKey<String>('rel-child')), 'reviews');
    await shot('07-add-relationship');
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await settle();
    expect(modeler.model!.relationships, hasLength(4));
    expect(modeler.model!.entity(reviews)!.columns.map((ColumnDoc c) => c.name), contains('customer_id'));
    expect(modeler.errorCount, 0, reason: modeler.issues.map((ModelIssueDto i) => i.message).join('; '));

    // 7. An unsafe type is reported and blocks DDL; undo restores it.
    await tester.tap(card('reviews'));
    await settle();
    await type(find.byKey(ValueKey<String>('col-type-$stars')), 'int; DROP TABLE x');
    expect(modeler.errorCount, greaterThan(0));
    await tester.tap(find.byKey(const ValueKey<String>('issues-toggle')));
    await shot('08-issues');
    await tester.tap(find.byTooltip('Generate DDL'));
    await settle();
    expect(find.text('DDL cannot be generated yet'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('apply-ddl')), findsNothing);
    await shot('09-ddl-blocked');
    await tester.tap(find.widgetWithText(TextButton, 'Close'));
    await settle();
    await tester.tap(find.byTooltip('Undo'));
    await settle();
    expect(modeler.model!.entity(reviews)!.column(stars)!.dataType, 'smallint');
    expect(modeler.errorCount, 0);

    // 8. Generate DDL and apply it to the empty database, after confirming.
    await tester.tap(find.byTooltip('Generate DDL'));
    await settle();
    final ddl = tester.widget<SelectableText>(find.byKey(const ValueKey<String>('ddl-text'))).data!;
    expect(ddl, contains('CREATE TABLE "reviews"'));
    expect(ddl, contains('ON DELETE CASCADE'));
    await shot('10-ddl');
    await tester.tap(find.byKey(const ValueKey<String>('apply-ddl')));
    await settle();
    await pick(find.byKey(const ValueKey<String>('target-connection')), 'Empty target');
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await settle();
    expect(find.text('Run DDL on Empty target?'), findsOneWidget);
    await shot('11-apply-confirm');
    await tester.tap(find.widgetWithText(FilledButton, 'Run DDL'));
    await shot('12-applied');
    expect(scope.app.notifications.records.first.notice.message, startsWith('DDL applied to Empty target: 5 statements'));
    final back = ModelDoc.fromJson((await engine.reverseEngineerModel(target, 'main', null, 'check')).modelJson);
    expect(back.entities.map((EntityDoc e) => e.name).toSet(), <String>{'customers', 'orders', 'products', 'order_items', 'reviews'});
    expect(back.relationships, hasLength(4));

    // 9. Auto layout, then save and list a version.
    await tester.tap(find.byTooltip('Auto layout'));
    await shot('13-auto-layout');
    final laid = modeler.model!;
    for (final r in laid.relationships) {
      final route = relationshipRoute(laid, r);
      for (final e in laid.entities) {
        final card = e.id == r.parent || e.id == r.child ? CardMetrics.rect(e).deflate(1) : CardMetrics.rect(e);
        for (var i = 0; i + 1 < route.length; i++) {
          expect(Rect.fromPoints(route[i], route[i + 1]).overlaps(card), isFalse, reason: 'the line ${r.id} runs behind ${e.name}');
        }
      }
    }
    await tester.tap(find.byTooltip('Versions'));
    await settle();
    await tester.tap(find.text('Save version…'));
    await settle();
    await tester.enterText(find.descendant(of: find.byType(AlertDialog).last, matching: find.byType(TextField)), 'first draft');
    await tester.tap(find.widgetWithText(FilledButton, 'Save'));
    await settle();
    await tester.tap(find.byTooltip('Versions'));
    await shot('14-versions');
    expect(find.text('first draft'), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Close'));
    await settle();

    // 10. Back to the list: the model is saved in the project.
    await tester.tap(find.byTooltip('All models'));
    await shot('15-model-list');
    expect(modeler.model, isNull);
    expect(find.textContaining('Shop database'), findsWidgets);
    final file = File('${tmp.path}/Shop.hdw/models/${m.id}.hdm.json');
    expect(ModelDoc.fromJson(file.readAsStringSync()).entities.map((EntityDoc e) => e.name), contains('reviews'));

    await conns.disconnect(source);
    await conns.disconnect(target);
    await scope.app.closeProject();
    await settle();
  });
}
