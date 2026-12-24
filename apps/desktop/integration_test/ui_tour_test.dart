// Opens every workspace of the real app (real Rust engine) with sample data,
// in light and dark, and checks that each one renders without layout errors.
// Run:
//   xvfb-run -a flutter test integration_test/ui_tour_test.dart -d linux
// Add --dart-define=HDS_SHOTS=<folder> to save a screenshot of each screen,
// for reviewing the visual design.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/catalog/catalog_controller.dart';
import 'package:handu_forge/src/app/shutdown.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/rust/frb_generated.dart';
import 'package:handu_forge/src/scheduler/schedule_draft.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:handu_forge/src/source_control/source_control_controller.dart';
import 'package:handu_forge/src/sql_studio/sql_studio_controller.dart';
import 'package:handu_forge/src/warehouse/warehouse_controller.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';

const String _shots = String.fromEnvironment('HDS_SHOTS');

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  late Directory tmp;
  setUpAll(() async {
    await RustLib.init();
    tmp = await Directory.systemTemp.createTemp('hds-tour-');
  });
  tearDownAll(() async {
    await tmp.delete(recursive: true);
  });

  testWidgets('UI tour: every workspace with data, light and dark', (WidgetTester tester) async {
    tester.view
      ..physicalSize = const Size(1600, 1000)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);

    // Sample data: orders (CSV), and a SQLite shop database.
    final orders = File('${tmp.path}/orders.csv');
    final lines = <String>['order_id,customer_id,order_date,amount,status,channel'];
    const statuses = <String>['shipped', 'pending', 'shipped', 'cancelled', 'delivered'];
    const channels = <String>['web', 'store', 'partner'];
    for (var i = 1; i <= 5000; i++) {
      final day = (i % 28) + 1;
      final amount = i % 97 == 0 ? '' : '${(i * 37) % 900}.${i % 100}';
      lines.add(
        '$i,${i % 40 + 1},2026-${(i % 12 + 1).toString().padLeft(2, '0')}-${day.toString().padLeft(2, '0')},$amount,${statuses[i % 5]},${channels[i % 3]}',
      );
    }
    orders.writeAsStringSync('${lines.join('\n')}\n');
    final dbFile = File('${tmp.path}/shop.sqlite');
    dbFile.writeAsBytesSync(<int>[]);

    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));

    Future<void> settle() async {
      for (var i = 0; i < 3; i++) {
        await tester.pump(const Duration(milliseconds: 400));
        await tester.pumpAndSettle();
      }
    }

    Future<void> shot(String name) async {
      await settle();
      expect(tester.takeException(), isNull, reason: 'layout error on $name');
      if (_shots.isEmpty) {
        return;
      }
      final view = tester.view;
      final layer = tester.binding.renderViews.first.debugLayer! as OffsetLayer;
      final img = await layer.toImage(Offset.zero & (view.physicalSize / view.devicePixelRatio), pixelRatio: 1);
      final bytes = await img.toByteData(format: ui.ImageByteFormat.png);
      Directory(_shots).createSync(recursive: true);
      File('$_shots/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    }

    await scope.app.setThemeMode(ThemeMode.light);
    await shot('01-home-no-project');

    expect(await scope.app.createProject(tmp.path, 'Sales Analytics'), isTrue);
    await shot('02-home-project');

    // Data Explorer: a CSV dataset and a SQL console.
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile(orders.path);
    await shot('03-explorer-dataset');

    // Connections: a SQLite database with three related tables.
    final engine = scope.engine;
    final settings = ConnectionSettingsDto(
      driver: 'sqlite',
      host: '',
      port: 0,
      database: '',
      username: '',
      filePath: dbFile.path,
      tlsMode: TlsModeDto.disable,
      caCertPath: '',
      clientCertPath: '',
      clientKeyPath: '',
      readOnly: false,
      connectTimeoutSecs: 15,
      queryTimeoutSecs: 0,
    );
    final folder = await engine.createConnectionFolder('Local', null);
    final saved = await engine.saveConnection(
      SaveConnectionRequest(
        name: 'Shop',
        folderId: folder.id,
        settings: settings,
        favorite: true,
        tags: const <String>['demo'],
        description: 'Sample shop database',
        passwordAction: PasswordAction.keep,
        passwordStore: 'os',
      ),
    );
    scope.app.setWorkspace(Workspace.connections);
    await scope.connections.load();
    await scope.connections.connect(saved.id);
    await engine.executeOnConnection(
      saved.id,
      null,
      'CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, region TEXT); '
      'CREATE TABLE products (id INTEGER PRIMARY KEY, title TEXT NOT NULL, price REAL); '
      'CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), '
      'product_id INTEGER REFERENCES products(id), quantity INTEGER, placed TEXT); '
      "INSERT INTO customers (name, region) VALUES ('Ada', 'North'), ('Grace', 'South'), ('Linus', 'East'); "
      "INSERT INTO products (title, price) VALUES ('Pen', 1.5), ('Ink', 4.0); "
      "INSERT INTO orders (customer_id, product_id, quantity, placed) VALUES (1, 1, 3, '2026-12-01'), (2, 2, 1, '2026-12-02')",
      100,
    );
    await scope.connections.load();
    await shot('04-connections');

    // SQL Studio: a local query with results.
    scope.app.setWorkspace(Workspace.sqlStudio);
    final tab = scope.sqlStudio.newTab(
      target: const LocalTarget(),
      sql:
          "SELECT status, channel, count(*) AS orders, round(sum(amount), 2) AS revenue\nFROM read_csv_auto('${orders.path}')\nGROUP BY ALL\nORDER BY revenue DESC",
    );
    await settle();
    await tab.run(RunScope.script);
    await shot('05-sql-studio');

    // Data Modeler: the shop schema reverse engineered.
    scope.app.setWorkspace(Workspace.modeler);
    await scope.modeler.refresh();
    await scope.modeler.reverseEngineer(saved.id, 'main', null, 'Shop model');
    await scope.modeler.autoLayout();
    await shot('06-modeler');

    // Data Preparation: a recipe with a few steps.
    scope.app.setWorkspace(Workspace.prep);
    await scope.prep.refresh();
    expect(await scope.prep.create('Prepare orders', await scope.engine.newRecipeSource(orders.path)), isTrue);
    await settle();
    scope.prep.addStep('filter');
    final filter = scope.prep.recipe!.steps.length - 1;
    scope.prep.setParam(filter, 'column', 'amount', list: 'conditions', item: 0);
    scope.prep.setParam(filter, 'op', 'gt', list: 'conditions', item: 0);
    scope.prep.setParam(filter, 'value', '100', list: 'conditions', item: 0);
    scope.prep.addStep('group_by');
    await shot('07-prep');

    // Pipelines: summarise on the connection, copy to a file, with a failure handler; one run.
    scope.app.setWorkspace(Workspace.pipelines);
    final pipes = scope.pipelines;
    expect(await pipes.create('Nightly summary'), isTrue);
    pipes
      ..addActivity('sql')
      ..setField('sql_1', 'name', 'Summarise orders')
      ..setField('sql_1', 'connection_id', saved.id)
      ..setField(
        'sql_1',
        'sql',
        'DROP TABLE IF EXISTS order_totals; CREATE TABLE order_totals AS SELECT customer_id, SUM(quantity) AS items FROM orders GROUP BY customer_id',
      )
      ..addActivity('copy')
      ..setField('copy_1', 'name', 'Export totals')
      ..setField('copy_1', 'connection_id', saved.id)
      ..setField('copy_1', 'sql', 'SELECT * FROM order_totals')
      ..setField('copy_1', 'dest', '${tmp.path}/order_totals.csv')
      ..addDependency('copy_1', 'sql_1')
      ..addActivity('wait')
      ..setField('wait_1', 'name', 'Settle')
      ..setField('wait_1', 'seconds', 1)
      ..addDependency('wait_1', 'copy_1')
      ..addActivity('fail')
      ..setField('fail_1', 'name', 'Alert on failure')
      ..setField('fail_1', 'message', 'the export failed')
      ..addDependency('fail_1', 'copy_1', condition: 'failed')
      ..moveTo('sql_1', const Offset(40, 60))
      ..moveTo('copy_1', const Offset(300, 60))
      ..moveTo('wait_1', const Offset(560, 20))
      ..moveTo('fail_1', const Offset(560, 130));
    // The tour approves the data changes and the export it sets up (the
    // page is built by now, so this replaces its dialog).
    await tester.pump(const Duration(milliseconds: 500));
    pipes.confirmReview = (String title, String message) async => true;
    await pipes.startRun();
    for (var i = 0; i < 100 && (pipes.running || pipes.shown == null); i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      await pipes.refreshRuns();
    }
    expect(
      pipes.shown!.status,
      'succeeded',
      reason: [for (final a in pipes.attempts) '${a.activityId}: ${a.status} ${a.message}'].join('; '),
    );
    pipes.select('copy_1');
    await shot('07b-pipelines');
    pipes.select(null);

    // Schedules: the pipeline on a daily trigger, run once now; a second trigger turned off.
    // The debug run wrote the file already; scheduled runs replace it.
    pipes.setField('copy_1', 'overwrite', true);
    await pipes.flush();
    final sched = scope.scheduler;
    // The tour approves what the scheduled runs carry out, as it did for the
    // debug run (the Schedules page is not shown yet, so nothing else asks).
    sched.confirmReview = (String title, String message) async => true;
    final zone = (await scope.engine.schedulerStatus()).localTimezone;
    expect(
      await sched.save(
        name: 'Nightly summary',
        definitionJson: ScheduleDraft(kind: ScheduleKind.daily, hour: 6, minute: 30, timezone: zone).toJson(),
        enabled: true,
        pipelineId: pipes.pipeline!.id,
        maxConcurrent: 1,
      ),
      isNull,
    );
    final nightly = sched.selected!;
    expect(
      await sched.save(
        name: 'Hourly refresh',
        definitionJson: ScheduleDraft(kind: ScheduleKind.hours, every: 1, missed: MissedPolicy.skip).toJson(),
        enabled: false,
        pipelineId: pipes.pipeline!.id,
        maxConcurrent: 1,
      ),
      isNull,
    );
    // An event trigger: files arriving in a drop folder.
    final incoming = Directory('${tmp.path}/incoming')..createSync();
    File('${incoming.path}/orders_2026-12-19.csv').writeAsStringSync('id,amount\n1,10\n');
    expect(
      await sched.save(
        name: 'Incoming orders',
        definitionJson: ScheduleDraft(
          kind: ScheduleKind.fileArrival,
          folder: incoming.path,
          pattern: 'orders_*.csv',
          stableSecs: 30,
        ).toJson(),
        enabled: true,
        pipelineId: pipes.pipeline!.id,
        maxConcurrent: 1,
      ),
      isNull,
    );
    final watcher = sched.selected!;
    await scope.engine.schedulerRunNow(nightly);
    for (var i = 0; i < 100; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      final h = await scope.engine.schedulerHistory(nightly);
      if (h.isNotEmpty && h.first.requestState != 'queued' && h.first.requestState != 'dispatched') {
        expect(h.first.runStatus, 'succeeded', reason: h.first.runMessage);
        break;
      }
    }
    scope.app.setWorkspace(Workspace.scheduler);
    await sched.refresh();
    await sched.select(nightly);
    await shot('07m-schedules');
    // The file trigger notes the file already there; its editor explains what starts it.
    for (var i = 0; i < 100 && (await scope.engine.schedulerHistory(watcher)).isEmpty; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    await sched.select(watcher);
    await shot('07n-schedules-file-trigger');
    await tester.tap(find.byKey(const ValueKey<String>('sch-edit')));
    await shot('07o-schedules-event-editor');
    await tester.tap(find.text('Cancel'));
    await settle();
    await sched.select(nightly);

    // Source Control: version the project, commit, then change a notebook cell.
    final scm = scope.sourceControl;
    scope.app.setWorkspace(Workspace.sourceControl);
    await shot('07c-source-control-start');
    expect(await scm.init('main'), isTrue);
    expect(await scm.setIdentity('Ada Lovelace', 'ada@example.com'), isTrue);
    final proj = scope.app.project!.path;
    String nb(String second) =>
        '{"cells": [{"id": "c1", "cell_type": "code", "metadata": {}, "source": "df = load_orders()\\n", "outputs": []}, '
        '{"id": "c2", "cell_type": "code", "metadata": {}, "source": "$second", "outputs": []}], '
        '"metadata": {}, "nbformat": 4, "nbformat_minor": 5}';
    Directory('$proj/notebooks').createSync(recursive: true);
    File('$proj/notebooks/explore.ipynb').writeAsStringSync(nb(r'df.head()\n'));
    await scm.stageAll();
    scm.setMessage('Start the sales project');
    await scm.commit();
    File('$proj/notebooks/explore.ipynb').writeAsStringSync(nb(r'df.groupby(\"region\").sum()\nplot(df)\n'));
    File('$proj/queries.sql').writeAsStringSync('select region, sum(amount)\nfrom orders\ngroup by region;\n');
    await scm.refresh();
    await scm.stage(<String>['queries.sql']);
    await scm.select('notebooks/explore.ipynb', staged: false);
    scm.setMessage('Summarise orders by region');
    await shot('07d-source-control-changes');
    await scm.select('queries.sql', staged: true);
    await shot('07e-source-control-text-diff');
    scm.setView(ScmView.history);
    await settle();
    if (scm.log.isNotEmpty) {
      await scm.selectCommit(scm.log.first.id);
    }
    await shot('07f-source-control-history');
    scm.setView(ScmView.changes);

    // Warehouse: orders loaded from the CSV, merged, with a dimension and an external table.
    final wh = scope.warehouse;
    scope.app.setWorkspace(Workspace.warehouse);
    await shot('07g-warehouse-empty');
    expect(await wh.create('sales'), isTrue);
    await wh.load(
      WarehouseLoadRequestDto(
        schema: 'main',
        table: 'orders',
        sourceKind: 'file',
        sourcePath: orders.path,
        sourceFormat: 'auto',
        sourceSql: '',
        mode: 'incremental',
        watermark: 'order_id',
        keys: const <String>[],
        deleteMissing: false,
        createIfMissing: true,
      ),
    );
    await wh.scd2(
      const WarehouseScd2RequestDto(
        schema: 'main',
        table: 'dim_customer',
        sourceKind: 'query',
        sourcePath: '',
        sourceFormat: '',
        sourceSql: "SELECT DISTINCT customer_id, CASE WHEN customer_id % 3 = 0 THEN 'North' ELSE 'South' END AS region FROM orders",
        keys: <String>['customer_id'],
        tracked: <String>[],
        closeMissing: false,
        asOf: '2026-01-01',
      ),
    );
    final pq = '${tmp.path}/web_orders.parquet';
    await scope.engine.warehouseQuery('sales', "COPY (SELECT * FROM orders WHERE channel = 'web') TO '$pq' (FORMAT parquet)", 1);
    await wh.registerExternal('main', 'web_orders', location: pq, format: 'parquet', hivePartitioning: false);
    await wh.select('main', 'orders');
    await shot('07h-warehouse-table');
    wh.setSql('SELECT status, count(*) AS orders, sum(amount) AS revenue FROM orders GROUP BY status ORDER BY revenue DESC');
    wh.setTab(WarehouseTab.sql);
    await wh.runSql();
    await shot('07i-warehouse-sql');
    await wh.backup();
    wh.setTab(WarehouseTab.loads);
    await shot('07j-warehouse-loads');
    wh.setTab(WarehouseTab.storage);
    await shot('07k-warehouse-storage');
    wh.setTab(WarehouseTab.data);

    // Notebooks: one reading the warehouse; it runs when a test Python is given.
    final notebooks = scope.notebooks;
    scope.app.setWorkspace(Workspace.notebooks);
    final python = Platform.environment['HDS_TEST_PYTHON'];
    if (python != null && python.isNotEmpty) {
      await notebooks.setInterpreter(python);
    }
    await notebooks.refresh();
    await notebooks.create('Revenue by status');
    notebooks.setWarehouse('sales');
    final intro = notebooks.cells.first.id;
    notebooks.setCellType(intro, 'markdown');
    notebooks.setSource(intro, '# Revenue by status\nReads **orders** from the *sales* warehouse.');
    final pyCell = notebooks.addCell('code', after: intro);
    notebooks.setSource(
      pyCell,
      'import hds\norders = hds.table("orders")\nprint(len(orders), "orders")\norders.groupby("status")["amount"].sum()',
    );
    final sqlCell = notebooks.addCell('sql', after: pyCell);
    notebooks.setSource(
      sqlCell,
      'SELECT status, count(*) AS orders, sum(amount) AS revenue\nFROM orders GROUP BY status ORDER BY revenue DESC',
    );
    notebooks.select(pyCell);
    if (notebooks.pythonReady) {
      await notebooks.runAll();
      expect(notebooks.cell(sqlCell)!.status, 'ok');
    }
    await shot('07l-notebook');

    // Catalogue: what the project and the warehouse hold, described and searchable.
    final cat = scope.catalog;
    scope.app.setWorkspace(Workspace.catalog);
    for (var i = 0; i < 300 && (cat.lastScan == null || cat.busy != null || cat.searching); i++) {
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      await tester.pump();
    }
    expect(cat.lastScan, isNotNull);
    expect(
      await cat.saveTerm(
        const CatalogTermDto(
          id: '',
          name: 'Order',
          definition: 'A purchase by one customer, with one or more items.',
          synonyms: <String>['purchase', 'sale'],
          owner: 'Sales Operations',
          updatedAt: '',
          usedBy: 0,
        ),
      ),
      isNotNull,
    );
    await cat.select('warehouse:sales/main/orders');
    cat.editAndRebuild(
      copyAnnotation(
        cat.draft!,
        description: 'One row per order, loaded from the shop export and merged by order id.',
        owner: 'Sales Operations',
        classification: 'internal',
        tags: <String>['gold', 'sales'],
        terms: <String>['order'],
        retentionDays: 2555,
        retentionNote: 'Seven years, for bookkeeping',
        columns: const <CatalogColumnNoteDto>[
          CatalogColumnNoteDto(
            column: 'customer_id',
            description: 'The buyer',
            sensitivity: <String>['personal'],
            tags: <String>[],
            terms: <String>[],
          ),
        ],
      ),
    );
    expect(await cat.save(), isTrue);
    await shot('07p-catalogue');
    cat.setView(CatalogView.glossary);
    await shot('07q-catalogue-glossary');
    // Lineage of the orders table: the CSV load, the SCD2 dimension, the
    // notebook (when Python ran), and a view whose columns are followed.
    await scope.engine.warehouseCreateView(
      'sales',
      'main',
      'large_orders',
      'SELECT order_id, customer_id, amount FROM orders WHERE amount > 100',
    );
    await cat.showLineage('warehouse:sales/main/orders');
    await shot('07r-catalogue-lineage');
    cat.lineage.selectColumn((node: 'warehouse:sales/main/orders', column: 'amount'));
    await shot('07s-catalogue-lineage-column');
    cat.lineage.selectColumn(null);

    // Data quality: rules about the orders table, checked twice (a warning
    // rule is added before the second run). Every 97th order has no amount.
    const ordersKey = 'warehouse:sales/main/orders';
    QualityRuleDto qr(
      String name,
      String kind, {
      String column = '',
      List<String> columns = const <String>[],
      List<String> values = const <String>[],
      String? min,
      String? max,
      String sql = '',
      String severity = 'failure',
    }) => QualityRuleDto(
      id: '',
      asset: ordersKey,
      name: name,
      description: '',
      kind: kind,
      column: column,
      columns: columns,
      valueType: 'integer',
      min: min,
      max: max,
      values: values,
      pattern: '',
      refAsset: '',
      refColumns: const <String>[],
      maxAgeHours: 24,
      expectedColumns: const <QualityExpectedColumnDto>[],
      allowExtra: false,
      tolerancePercent: 0,
      sql: sql,
      code: '',
      severity: severity,
      enabled: true,
      updatedAt: '',
      approved: false,
    );
    for (final r in <QualityRuleDto>[
      qr('Every order has an amount', 'not_null', column: 'amount'),
      qr('Order ids are unique', 'unique', columns: <String>['order_id']),
      qr('Known statuses', 'allowed_values', column: 'status', values: <String>['shipped', 'pending', 'cancelled', 'delivered']),
      qr('Amounts between 0 and 1000', 'range', column: 'amount', min: '0', max: '1000'),
      qr('At least 1,000 orders', 'row_count', min: '1000'),
      qr('No negative amounts', 'custom_sql', sql: 'SELECT order_id, amount FROM main.orders WHERE amount < 0'),
    ]) {
      await scope.engine.qualitySaveRule(r);
    }
    await cat.showQuality(ordersKey);
    await cat.quality.run(asset: ordersKey);
    await scope.engine.qualitySaveRule(
      qr('Known channels', 'allowed_values', column: 'channel', values: <String>['web', 'store'], severity: 'warning'),
    );
    await cat.quality.run(asset: ordersKey);
    expect(cat.quality.lastRun!.results.length, 7);
    await shot('07t-catalogue-quality');
    await tester.tap(find.byKey(const ValueKey<String>('q-rule-menu-every-order-has-an-amount')));
    await settle();
    await tester.tap(find.byKey(const ValueKey<String>('q-rule-edit-every-order-has-an-amount')));
    await settle();
    await shot('07u-catalogue-quality-rule');
    await tester.tap(find.text('Cancel'));
    await settle();
    cat.setView(CatalogView.assets);

    scope.app.setWorkspace(Workspace.settings);
    await shot('08-settings');
    // The background runtime card, as the real engine reports it here.
    await settle();
    // Leave room above the card so its title is in the picture.
    await Scrollable.ensureVisible(tester.element(find.byKey(const ValueKey<String>('bg-state'))), alignment: 0.15);
    await settle();
    await shot('08b-settings-background-runtime');

    // Dark theme.
    await scope.app.setThemeMode(ThemeMode.dark);
    for (final (name, w) in <(String, Workspace)>[
      ('11-dark-home', Workspace.home),
      ('12-dark-explorer', Workspace.explorer),
      ('13-dark-connections', Workspace.connections),
      ('14-dark-sql-studio', Workspace.sqlStudio),
      ('15-dark-modeler', Workspace.modeler),
      ('16-dark-prep', Workspace.prep),
      ('17-dark-pipelines', Workspace.pipelines),
      ('18-dark-source-control', Workspace.sourceControl),
      ('19-dark-warehouse', Workspace.warehouse),
      ('20-dark-notebook', Workspace.notebooks),
      ('20b-dark-schedules', Workspace.scheduler),
      ('20c-dark-catalogue', Workspace.catalog),
    ]) {
      scope.app.setWorkspace(w);
      await shot(name);
    }
    scope.catalog.setView(CatalogView.lineage);
    await shot('20d-dark-catalogue-lineage');
    scope.catalog.setView(CatalogView.quality);
    await shot('20e-dark-catalogue-quality');
    scope.catalog.setView(CatalogView.assets);

    // Small window.
    tester.view.physicalSize = const Size(1280, 720);
    await scope.app.setThemeMode(ThemeMode.light);
    for (final (name, w) in <(String, Workspace)>[
      ('21-small-explorer', Workspace.explorer),
      ('22-small-sql-studio', Workspace.sqlStudio),
      ('23-small-prep', Workspace.prep),
      ('24-small-pipelines', Workspace.pipelines),
      ('25-small-source-control', Workspace.sourceControl),
      ('26-small-warehouse', Workspace.warehouse),
      ('27-small-notebook', Workspace.notebooks),
      ('27b-small-schedules', Workspace.scheduler),
    ]) {
      scope.app.setWorkspace(w);
      await shot(name);
    }

    await prepareForExit(scope, timeout: const Duration(seconds: 30));
    await settle();
  });
}
