// End-to-end tests through the real Rust engine (flutter_rust_bridge).
// Run: flutter test integration_test -d linux   (under xvfb-run on CI)
import 'dart:io';

import 'package:data_grid/data_grid.dart';
import 'package:flutter/foundation.dart';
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

    debugPrint('CHECKPOINT 0');
    // Project round trip.
    expect(await scope.app.createProject(tmp.path, 'E2E'), isTrue);
    expect(scope.app.project!.path, endsWith('E2E.hdw'));
    expect(await scope.app.checkIntegrity(), isEmpty);

    debugPrint('CHECKPOINT 1');
    // Dataset.
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile(csv.path);
    await tester.pumpAndSettle();
    final tab = scope.explorer.activeTab! as DatasetTab;
    expect(tab.opened.rowCount, rows);
    expect(tab.opened.columns.map((ColumnDto c) => c.name), <String>['id', 'name', 'score']);
    expect(find.byType(DataGrid), findsOneWidget);
    expect(find.text('person_0'), findsOneWidget);

    debugPrint('CHECKPOINT 2');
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

    debugPrint('CHECKPOINT 3');
    // SQL console through DuckDB, recorded in project history.
    final sql = scope.explorer.openSqlConsole(initialSql: "SELECT count(*) AS n, max(score) AS m FROM read_csv_auto('${csv.path}')");
    await sql.run();
    await tester.pumpAndSettle();
    expect(sql.error, isNull);
    expect(sql.result!.result.rows.single, <String?>['$rows', '999']);
    final history = await scope.engine.queryHistory(10);
    expect(history, isNotEmpty);

    debugPrint('CHECKPOINT 4');
    // Network: no runtime extension download is possible.
    sql.editor.text = "SELECT * FROM read_csv('https://example.com/x.csv')";
    await sql.run();
    expect(sql.error, isNotNull);

    debugPrint('CHECKPOINT 5');
    await scope.explorer.closeActive();
    await scope.explorer.closeActive();
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });
}
