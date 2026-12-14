// End-to-end tests through the real Rust engine (flutter_rust_bridge).
// Run: flutter test integration_test -d linux   (under xvfb-run on CI)
import 'dart:io';

import 'package:data_grid/data_grid.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/explorer/explorer_tabs.dart';
import 'package:handu_data_studio/src/rust/frb_generated.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:integration_test/integration_test.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  late Directory tmp;
  setUpAll(() async {
    await RustLib.init();
    tmp = await Directory.systemTemp.createTemp('hds-e2e-');
  });
  tearDownAll(() async {
    await tmp.delete(recursive: true);
  });

  testWidgets('real engine: open CSV, page, sort, search, SQL, project', (WidgetTester tester) async {
    const rows = 50000;
    final csv = File('${tmp.path}/people.csv');
    final sb = StringBuffer('id,name,score\n');
    for (var i = 0; i < rows; i++) {
      sb.writeln('$i,person_$i,${(i * 37) % 1000}');
    }
    await csv.writeAsString(sb.toString());

    await tester.pumpWidget(
      HanduDataStudio(engine: const BridgeEngine(), dataDirOverride: '${tmp.path}/data', checkUpdatesOnLaunch: false),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    expect(scope.app.status!.info.duckdbVersion, isNotEmpty);

    // Project round trip.
    expect(await scope.app.createProject(tmp.path, 'E2E'), isTrue);
    expect(scope.app.project!.path, endsWith('E2E.hdw'));
    expect(await scope.app.checkIntegrity(), isEmpty);

    // Dataset.
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile(csv.path);
    await tester.pumpAndSettle();
    final tab = scope.explorer.activeTab! as DatasetTab;
    expect(tab.opened.rowCount, rows);
    expect(tab.opened.columns.map((ColumnDto c) => c.name), <String>['id', 'name', 'score']);
    expect(find.byType(DataGrid), findsOneWidget);
    expect(find.text('person_0'), findsOneWidget);

    final desc = await scope.engine.datasetPage(
      tab.opened.handle,
      0,
      3,
      const <SortDto>[SortDto(column: 'id', descending: true)],
      const <FilterDto>[],
      null,
    );
    expect(desc.rows.rows.first.first, '${rows - 1}');
    final searched = await scope.engine.datasetPage(
      tab.opened.handle,
      0,
      10,
      const <SortDto>[],
      const <FilterDto>[],
      'person_49999',
    ); // unique: no longer ids exist
    expect(searched.matchingRows, 1);

    // Column filter + export of exactly the filtered, sorted, visible rows.
    final filtered = await scope.engine.datasetPage(tab.opened.handle, 0, 5, const <SortDto>[], const <FilterDto>[
      FilterDto(column: 'score', op: FilterOperator.lessThan, value: '5'),
    ], null);
    expect(filtered.matchingRows, 250); // score = i*37 % 1000 hits 0..4 fifty times each
    tab.addFilter(const FilterDto(column: 'score', op: FilterOperator.lessThan, value: '5'));
    tab.toggleSort('id');
    tab.toggleSort('id'); // descending
    tab.toggleColumn('name');
    final out = '${tmp.path}/low-scores.csv';
    final first = await tab.export(out, ExportFormatDto.csv, overwrite: false);
    expect(first.written, isTrue);
    expect(first.rows, 250);
    final lines = File(out).readAsLinesSync();
    expect(lines.first, 'id,score');
    expect(lines.length, 251);
    expect(int.parse(lines[1].split(',').first), greaterThan(int.parse(lines[2].split(',').first)));
    // Never replaced without consent.
    final again = await tab.export(out, ExportFormatDto.csv, overwrite: false);
    expect(again.alreadyExists, isTrue);
    expect(again.written, isFalse);
    expect(File(out).readAsLinesSync().length, 251);
    expect(Directory(tmp.path).listSync().where((FileSystemEntity e) => e.path.endsWith('.hds-partial')), isEmpty);

    // SQL console through DuckDB, recorded in project history.
    final sql = scope.explorer.openSqlConsole(initialSql: "SELECT count(*) AS n, max(score) AS m FROM read_csv_auto('${csv.path}')");
    await sql.run();
    await tester.pumpAndSettle();
    expect(sql.error, isNull);
    expect(sql.result!.result.rows.single, <String?>['$rows', '999']);
    final history = await scope.engine.queryHistory(10);
    expect(history, isNotEmpty);

    // Export the full result of a query, ignoring the display row limit.
    sql.editor.text = "SELECT * FROM read_csv_auto('${csv.path}')";
    sql.setMaxRows(100);
    await sql.run();
    expect(sql.result!.truncated, isTrue);
    final pq = await sql.export('${tmp.path}/all.parquet', ExportFormatDto.parquet, overwrite: false);
    expect(pq.rows, rows);
    sql.editor.text = "SELECT count(*) FROM read_parquet('${tmp.path}/all.parquet')";
    await sql.run();
    expect(sql.result!.result.rows.single.single, '$rows');

    // A DuckDB database file, browsed read-only.
    final dbPath = '${tmp.path}/shop.duckdb';
    sql.editor.text =
        "ATTACH '$dbPath' AS shop; "
        "CREATE TABLE shop.customers AS SELECT * FROM read_csv_auto('${csv.path}') WHERE id < 1000; "
        'CREATE VIEW shop.top_customers AS SELECT * FROM shop.customers WHERE score > 990; '
        'DETACH shop;';
    await sql.run();
    expect(sql.error, isNull);
    final dbBytes = File(dbPath).readAsBytesSync();
    await scope.explorer.openFile(dbPath);
    await tester.pumpAndSettle();
    final db = scope.explorer.activeTab! as DatabaseTab;
    expect(db.error, isNull);
    expect(db.objects.map((DbObjectDto o) => '${o.name}:${o.isView}'), containsAll(<String>['customers:false', 'top_customers:true']));
    await scope.explorer.openDatabaseObject(db, db.objects.firstWhere((DbObjectDto o) => o.name == 'customers'));
    await tester.pumpAndSettle();
    final table = scope.explorer.activeTab! as DatasetTab;
    expect(table.opened.rowCount, 1000);
    expect(table.opened.canProfile, isTrue);
    expect(find.text('person_0'), findsOneWidget);
    await scope.explorer.closeActive();
    await scope.explorer.closeActive();
    expect(File(dbPath).readAsBytesSync(), dbBytes);

    sql.editor.text = 'SELECT boom FROM nowhere';
    await sql.run();
    expect(sql.error, contains('nowhere'));
    // Network: no runtime extension download is possible.
    sql.editor.text = "SELECT * FROM read_csv('https://example.com/x.csv')";
    await sql.run();
    expect(sql.error, isNotNull);
    sql.editor.text = 'INSTALL httpfs';
    await sql.run();
    expect(sql.error, contains('disabled'));

    await scope.explorer.closeActive();
    await scope.explorer.closeActive();
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });
}
