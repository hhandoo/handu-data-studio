// Drives Data Preparation through its screens (taps, typing, menus, dialogs)
// with the real Rust engine, as a person would, and checks what it shows and
// writes against DuckDB queries written by hand. Run:
//   xvfb-run -a flutter test integration_test/prep_ui_test.dart -d linux
// Add --dart-define=HDS_SHOTS=<folder> to also save a screenshot of each step.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/platform/file_dialogs.dart';
import 'package:handu_data_studio/src/rust/frb_generated.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';

const String _shots = String.fromEnvironment('HDS_SHOTS');

/// File dialogs that answer from queues instead of asking.
class _Dialogs extends FileDialogs {
  final List<String> opens = <String>[];
  final List<String> saves = <String>[];

  @override
  Future<String?> openLocation({required String label, List<String> extensions = const <String>[]}) async =>
      opens.isEmpty ? null : opens.removeAt(0);

  @override
  Future<String?> saveLocation({required String suggestedName, required String label, required List<String> extensions}) async =>
      saves.isEmpty ? null : saves.removeAt(0);
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  late Directory tmp;
  setUpAll(() async {
    await RustLib.init();
    tmp = await Directory.systemTemp.createTemp('hds-prep-ui-');
  });
  tearDownAll(() async {
    await tmp.delete(recursive: true);
  });

  testWidgets('Data Preparation through the UI: clean, filter, join, aggregate, preview, run', (WidgetTester tester) async {
    tester.view
      ..physicalSize = const Size(1600, 1000)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);

    // 2,500 orders (every 97th amount missing, statuses with stray spaces and
    // mixed case) plus 50 exact duplicates, and 40 customers in 4 regions.
    final orders = File('${tmp.path}/orders.csv');
    final lines = <String>['order_id,customer_id,amount,status'];
    const statuses = <String>['  shipped', 'Pending ', 'shipped', 'CANCELLED'];
    for (var i = 1; i <= 2500; i++) {
      final amount = i % 97 == 0 ? '' : '${(i * 37) % 500}.5';
      lines.add('$i,${i % 40 + 1},$amount,${statuses[i % 4]}');
    }
    lines.addAll(lines.sublist(1, 51));
    orders.writeAsStringSync('${lines.join('\n')}\n');
    final customers = File('${tmp.path}/customers.csv');
    const regions = <String>['North', 'South', 'East', 'West'];
    customers.writeAsStringSync(
      'customer_id,name,region\n${<String>[for (var k = 1; k <= 40; k++) '$k,Customer $k,${regions[k % 4]}'].join('\n')}\n',
    );
    final out = '${tmp.path}/by_region.csv';

    final dialogs = _Dialogs();

    Future<void> settle() async {
      // Covers the recipe's check (300 ms) and autosave (800 ms) delays.
      for (var i = 0; i < 3; i++) {
        await tester.pump(const Duration(milliseconds: 500));
        await tester.pumpAndSettle();
      }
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

    Finder field(String step, String key, {String list = '', int? item}) =>
        find.byKey(ValueKey<String>('field-$step-$list-${item ?? ''}-$key'));

    Future<void> pick(Finder dropdown, String item) async {
      await tester.ensureVisible(dropdown);
      await tester.tap(dropdown);
      await settle();
      await tester.tap(find.text(item).last);
      await settle();
    }

    Future<void> type(Finder commitField, String text) async {
      final input = find.descendant(of: commitField, matching: find.byType(TextField));
      await tester.ensureVisible(input);
      await tester.tap(input);
      await tester.pump();
      await tester.enterText(input, text);
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await settle();
    }

    Future<void> addStep(String op) async {
      await tester.tap(find.byKey(const ValueKey<String>('add-step')).first);
      await settle();
      await tester.tap(find.byKey(ValueKey<String>('add-step-$op')));
      await settle();
    }

    Future<void> addColumn(String name) async {
      await tester.tap(find.byTooltip('Add a column').first);
      await settle();
      await tester.tap(find.text(name).last);
      await settle();
    }

    String summary() => tester.widget<Text>(find.byKey(const ValueKey<String>('preview-summary'))).data!;

    await tester.pumpWidget(
      HanduDataStudio(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
        dialogs: dialogs,
      ),
    );
    await settle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final prep = scope.prep;
    expect(await scope.app.createProject(tmp.path, 'Sales'), isTrue);

    /// A query of our own, on a session of its own, for the expected answer.
    Future<List<List<String?>>> sql(String query) async => (await engine.runSql(9000, query, 100000)).result.rows;
    final reader = "read_csv_auto('${orders.path}')";

    // 1. Open the workspace from the navigation.
    await tester.tap(find.text('Data Preparation').first);
    await shot('01-recipe-list');
    expect(find.text('No recipes yet'), findsOneWidget);

    // 2. A new recipe reading orders.csv; the source is previewed.
    dialogs.opens.add(orders.path);
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe')));
    await settle();
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-choose')));
    await settle();
    await tester.enterText(find.byKey(const ValueKey<String>('new-recipe-name')), 'Sales by region');
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-create')));
    await shot('02-source-preview');
    expect(find.text('Source: orders'), findsOneWidget);
    expect(summary(), 'first 1,000 rows · 4 columns');
    await tester.tap(find.byKey(const ValueKey<String>('count-rows')));
    await settle();
    expect(find.text('2,550 rows in all'), findsOneWidget);

    // 3. Text: trim, then upper-case the status column.
    await addStep('text');
    await pick(field('s1', 'column'), 'status');
    await addStep('text');
    await pick(field('s2', 'column'), 'status');
    await pick(field('s2', 'text_op'), 'UPPER CASE');
    await shot('03-text-steps');
    final statusesSeen = <String?>{for (final r in prep.preview!.result.rows) r[3]};
    expect(statusesSeen, <String>{'SHIPPED', 'PENDING', 'CANCELLED'});

    // 4. Filter: amount > 100 (rows with no amount drop out).
    await addStep('filter');
    await pick(field('s3', 'column', list: 'conditions', item: 0), 'amount');
    await pick(field('s3', 'op', list: 'conditions', item: 0), '>');
    await type(field('s3', 'value', list: 'conditions', item: 0), '100');
    await tester.tap(find.byKey(const ValueKey<String>('count-rows')));
    await shot('04-filter');
    final filtered = (await sql('SELECT count(*) FROM $reader WHERE amount > 100')).single.single;
    expect(
      find.text('${int.parse(filtered!).toString().replaceAllMapped(RegExp(r'\B(?=(\d{3})+$)'), (Match m) => ',')} rows in all'),
      findsOneWidget,
    );

    // 5. Remove duplicate rows.
    await addStep('distinct');
    await tester.tap(find.byKey(const ValueKey<String>('count-rows')));
    await settle();
    final distinct = (await sql('SELECT count(*) FROM (SELECT DISTINCT * FROM $reader WHERE amount > 100)')).single.single;
    expect(prep.rowCount, int.parse(distinct!));

    // 6. Join customers.csv (a file added from the step) on customer_id.
    dialogs.opens.add(customers.path);
    await addStep('join');
    await tester.tap(find.byKey(const ValueKey<String>('add-source-file')));
    await settle();
    await pick(field('s5', 'left', list: 'on', item: 0), 'customer_id');
    await pick(field('s5', 'right', list: 'on', item: 0), 'customer_id');
    await type(field('s5', 'prefix'), 'c_');
    await tester.tap(find.byTooltip('Columns and types'));
    await shot('05-join-columns');
    expect(
      <String>[for (final c in prep.stateOf(4)!.columns) c.name],
      <String>['order_id', 'customer_id', 'amount', 'status', 'c_customer_id', 'c_name', 'c_region'],
    );
    await tester.tap(find.byTooltip('Rows'));
    await settle();

    // 7. Group by region: orders and total amount.
    await addStep('group_by');
    await addColumn('c_region');
    await pick(field('s6', 'function', list: 'aggregations', item: 0), 'Count rows');
    await type(field('s6', 'name', list: 'aggregations', item: 0), 'orders');
    await tester.ensureVisible(find.text('Add aggregation'));
    await tester.tap(find.text('Add aggregation'));
    await settle();
    await pick(field('s6', 'function', list: 'aggregations', item: 1), 'Sum');
    await pick(field('s6', 'column', list: 'aggregations', item: 1), 'amount');
    await type(field('s6', 'name', list: 'aggregations', item: 1), 'total');

    // 8. Sort by total, largest first.
    await addStep('sort');
    await pick(field('s7', 'column', list: 'keys', item: 0), 'total');
    await tester.tap(
      find.descendant(
        of: field('s7', 'descending', list: 'keys', item: 0),
        matching: find.byType(Checkbox),
      ),
    );
    await shot('06-grouped-and-sorted');
    expect(summary(), '4 rows · 3 columns');

    // The preview is what a query written by hand gives.
    final expected = await sql(
      "SELECT c.region, count(*), sum(o.amount) FROM (SELECT DISTINCT * REPLACE (upper(trim(status)) AS status) FROM $reader "
      "WHERE amount > 100) o LEFT JOIN read_csv_auto('${customers.path}') c ON o.customer_id = c.customer_id "
      'GROUP BY ALL ORDER BY 3 DESC',
    );
    expect(prep.preview!.result.rows, expected);

    // 9. A broken step is reported where it is, and blocks the rest.
    prep.select(1);
    await settle();
    await addStep('calculated');
    await type(field('s8', 'expression'), 'nope + 1');
    await shot('07-broken-step');
    expect(prep.firstError, 2);
    expect(find.byKey(const ValueKey<String>('step-problem')), findsOneWidget);
    expect(find.textContaining('nope'), findsWidgets);
    expect(find.byTooltip('Not checked: an earlier step has a problem'), findsNWidgets(5));
    // Undo twice (the expression, then the step) brings the recipe back.
    await tester.tap(find.byTooltip('Undo'));
    await tester.tap(find.byTooltip('Undo'));
    await settle();
    expect(prep.firstError, isNull);
    expect(prep.recipe!.steps, hasLength(7));

    // 10. The last step's query opens in SQL Studio and gives the same rows.
    prep.select(6);
    await settle();
    await tester.tap(find.byTooltip('Show the query'));
    await shot('08-query');
    await tester.tap(find.text('Open in SQL Studio'));
    await settle();
    expect(scope.app.workspace, Workspace.sqlStudio);
    final studioSql = scope.sqlStudio.active!.editor.text;
    expect((await engine.runSql(9001, studioSql, 100)).result.rows, expected);
    await tester.tap(find.text('Data Preparation').first);
    await settle();

    // 11. Run to a CSV file: every row is written; an existing file is only
    // replaced after "Replace".
    dialogs.saves.add(out);
    await tester.tap(find.byKey(const ValueKey<String>('prep-run')));
    await settle();
    await tester.tap(find.text('Run to CSV file…'));
    await settle();
    expect(File(out).existsSync(), isTrue);
    expect(await sql("SELECT * FROM read_csv_auto('$out')"), expected);
    final written = File(out).readAsStringSync();
    dialogs.saves.add(out);
    await tester.tap(find.byKey(const ValueKey<String>('prep-run')));
    await settle();
    await tester.tap(find.text('Run to CSV file…'));
    await shot('09-replace-prompt');
    expect(find.text('Replace existing file?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle();
    expect(File(out).readAsStringSync(), written);

    // 12. Saved in the project: back to the list, reopen, same steps.
    await tester.tap(find.byTooltip('All recipes'));
    await shot('10-recipe-saved');
    expect(find.textContaining('7 steps'), findsOneWidget);
    final saved = Directory('${scope.app.project!.path}/recipes').listSync().whereType<File>().toList();
    expect(saved, hasLength(1));
    expect(saved.single.path, endsWith('.hdr.json'));
    await tester.tap(find.text('Sales by region'));
    await settle();
    expect(prep.recipe!.steps, hasLength(7));
    expect(prep.selected, 6);
    expect(prep.preview!.result.rows, expected);

    // 13. Leaving releases the recipe's DuckDB session.
    await prep.closeAll();
    await engine.closeSqlSession(9000);
    await engine.closeSqlSession(9001);
  });
}
