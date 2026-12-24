// End-to-end tests through the real Rust engine (flutter_rust_bridge).
// Run: flutter test integration_test -d linux   (under xvfb-run on CI)
import 'dart:convert';
import 'dart:io';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/catalog/catalog_controller.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/explorer/explorer_tabs.dart';
import 'package:handu_forge/src/modeler/model_doc.dart';
import 'package:handu_forge/src/notebooks/notebook_controller.dart';
import 'package:handu_forge/src/rust/frb_generated.dart';
import 'package:handu_forge/src/scheduler/schedule_draft.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:handu_forge/src/source_control/source_control_controller.dart';
import 'package:handu_forge/src/sql_studio/sql_studio_controller.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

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

    await tester.pumpWidget(HanduForgeApp(engine: const BridgeEngine(), dataDirOverride: '${tmp.path}/data', checkUpdatesOnLaunch: false));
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

  testWidgets('real engine: SQLite connection profile, navigator, read-only, export/import', (WidgetTester tester) async {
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
    final engine = scope.engine;
    final ctl = scope.connections;

    final dbFile = File('${tmp.path}/shop.sqlite');
    await dbFile.writeAsBytes(<int>[]);
    ConnectionSettingsDto settings({required bool readOnly}) => ConnectionSettingsDto(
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
      readOnly: readOnly,
      connectTimeoutSecs: 15,
      queryTimeoutSecs: 0,
    );

    final test = await engine.testConnection(settings(readOnly: false));
    expect(test.ok, isTrue, reason: test.message);
    expect(test.serverVersion, contains('SQLite'));

    final folder = await engine.createConnectionFolder('Local', null);
    final saved = await engine.saveConnection(
      SaveConnectionRequest(
        name: 'Shop',
        folderId: folder.id,
        settings: settings(readOnly: false),
        favorite: true,
        tags: const <String>['e2e'],
        description: '',
        passwordAction: PasswordAction.keep,
        passwordStore: 'os',
      ),
    );
    scope.app.setWorkspace(Workspace.connections);
    await ctl.load();
    await tester.pumpAndSettle();
    expect(ctl.connections.single.name, 'Shop');

    expect((await ctl.connect(saved.id)).status, ConnectStatus.connected);
    final created = await engine.executeOnConnection(
      saved.id,
      null,
      'CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL); '
      "INSERT INTO items (name) VALUES ('pen'), ('ink'); SELECT count(*) AS n FROM items",
      100,
    );
    expect(created.statementsExecuted, 3);
    expect(created.result.rows.single.single, '2');
    expect(await engine.listDatabases(saved.id), contains('main'));
    final objects = await engine.listDbObjects(saved.id, 'main', null);
    expect(objects.map((DbObjectInfoDto o) => o.name), contains('items'));
    final details = await engine.describeDbObject(saved.id, 'main', null, 'items');
    expect(details.columns.map((ColumnInfoDto c) => c.name), <String>['id', 'name']);
    expect(details.ddl, contains('CREATE TABLE items'));
    final preview = await engine.previewDbObject(saved.id, 'main', null, 'items', 10);
    expect(preview.rows, hasLength(2));
    final health = await engine.checkConnection(saved.id);
    expect(health.healthy, isTrue);

    // The full result of a query streams to a file, and nothing else is run.
    final itemsCsv = '${tmp.path}/items.csv';
    final itemsExport = await engine.exportFromConnection(
      saved.id,
      null,
      'SELECT id, name FROM items ORDER BY id',
      dest: itemsCsv,
      format: ExportFormatDto.csv,
      overwrite: false,
      neutraliseFormulas: true,
    );
    expect(itemsExport.rows, 2);
    expect(File(itemsCsv).readAsStringSync(), 'id,name\n1,pen\n2,ink\n');
    await expectLater(
      engine.exportFromConnection(
        saved.id,
        null,
        'DELETE FROM items',
        dest: '${tmp.path}/x.csv',
        format: ExportFormatDto.csv,
        overwrite: false,
        neutraliseFormulas: true,
      ),
      throwsA(anything),
    );
    expect((await engine.executeOnConnection(saved.id, null, 'SELECT count(*) FROM items', 10)).result.rows.single.single, '2');
    await ctl.disconnect(saved.id);

    // Read-only profiles refuse writes.
    await engine.saveConnection(
      SaveConnectionRequest(
        id: saved.id,
        name: 'Shop',
        folderId: folder.id,
        settings: settings(readOnly: true),
        favorite: true,
        tags: const <String>['e2e'],
        description: '',
        passwordAction: PasswordAction.keep,
        passwordStore: 'os',
      ),
    );
    expect((await ctl.connect(saved.id)).status, ConnectStatus.connected);
    await expectLater(engine.executeOnConnection(saved.id, null, "INSERT INTO items (name) VALUES ('x')", 10), throwsA(anything));
    expect((await engine.executeOnConnection(saved.id, null, 'SELECT count(*) FROM items', 10)).result.rows.single.single, '2');
    await ctl.disconnect(saved.id);

    // Export (no secrets) and re-import as new entries.
    final exportPath = '${tmp.path}/connections.json';
    final exported = await engine.exportConnectionsFile(exportPath, const <String>[], overwrite: false);
    expect(exported.written, isTrue);
    expect(File(exportPath).readAsStringSync(), isNot(contains('credential_ref')));
    final again = await engine.exportConnectionsFile(exportPath, const <String>[], overwrite: false);
    expect(again.alreadyExists, isTrue, reason: 'never overwrites without confirmation');
    final summary = await engine.inspectConnectionsFile(exportPath);
    expect(summary.connections, 1);
    expect(summary.hasPasswords, isFalse);
    final report = await engine.importConnectionsFile(exportPath, passwordStore: 'os');
    expect(report.connections, 1);
    expect((await engine.connectionTree()).connections, hasLength(2));

    // Encrypted credential file fallback.
    final status = await engine.createCredentialFile('correct horse battery');
    expect(status.fileVaultExists, isTrue);
    expect(status.fileVaultUnlocked, isTrue);
    expect((await engine.lockCredentialFile()).fileVaultUnlocked, isFalse);
    await expectLater(engine.unlockCredentialFile('wrong passphrase'), throwsA(anything));
    expect((await engine.unlockCredentialFile('correct horse battery')).fileVaultUnlocked, isTrue);

    await engine.deleteConnection(saved.id);
    expect((await engine.connectionTree()).connections, hasLength(1));
  });

  testWidgets('real engine: Data Modeler reverse engineers, edits, generates and applies DDL', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-modeler',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final conns = scope.connections;
    final modeler = scope.modeler;

    // Without a project, models cannot be kept.
    await expectLater(engine.listModels(), throwsA(anything));
    expect(await scope.app.createProject(tmp.path, 'Models'), isTrue);
    scope.app.setWorkspace(Workspace.modeler);
    await tester.pumpAndSettle();
    expect(modeler.models, isEmpty);

    Future<String> sqliteProfile(String name, String path) async {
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

    final source = await sqliteProfile('Source', '${tmp.path}/source.sqlite');
    await engine.executeOnConnection(
      source,
      null,
      'CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL); '
      'CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL '
      'REFERENCES customers(id) ON DELETE CASCADE, total NUMERIC)',
      10,
    );

    // Reverse engineer into a saved model.
    final imported = await modeler.reverseEngineer(source, 'main', null, 'Shop');
    await tester.pumpAndSettle();
    expect(imported, isNotNull);
    expect(imported!.truncated, 0);
    final m = modeler.model!;
    expect(m.dialect, 'sqlite');
    expect(m.entities.map((EntityDoc e) => e.name).toSet(), <String>{'customers', 'orders'});
    final rel = m.relationships.single;
    expect((m.entity(rel.parent)!.name, m.entity(rel.child)!.name, rel.onDelete), ('customers', 'orders', 'cascade'));
    expect(modeler.models.map((ModelSummaryDto s) => s.name), contains('Shop'));
    final file = File('${tmp.path}/Models.hdw/models/${m.id}.hdm.json');
    expect(file.existsSync(), isTrue);

    // Edit: a reviews table that references customers; the engine checks it.
    final customers = m.entities.singleWhere((EntityDoc e) => e.name == 'customers').id;
    final reviews = modeler.addEntity(const Offset(600, 300))!;
    modeler.edit((ModelDoc d) {
      d.entity(reviews)!
        ..name = 'reviews'
        ..columns.add(ColumnDoc(id: d.freshId('${reviews}c'), name: 'stars', dataType: 'smallint', nullable: false));
    });
    modeler.addRelationship(customers, reviews, 'one_to_many');
    await modeler.flush();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    expect(modeler.errorCount, 0, reason: modeler.issues.map((ModelIssueDto i) => i.message).join('; '));
    final onDisk = ModelDoc.fromJson(file.readAsStringSync());
    expect(onDisk.entities.map((EntityDoc e) => e.name), contains('reviews'));

    // Invalid types are reported by the engine and block DDL.
    modeler.edit((ModelDoc d) => d.entity(reviews)!.columns.last.dataType = 'int; DROP TABLE x');
    final blocked = await modeler.generateDdl();
    expect(blocked!.ddl, isNull);
    expect(blocked.issues.map((ModelIssueDto i) => i.code), contains('invalid_type'));
    modeler.undo();

    // Generate and apply to an empty database, then read it back.
    final ddl = (await modeler.generateDdl())!;
    expect(ddl.ddl, contains('CREATE TABLE "reviews"'));
    final target = await sqliteProfile('Target', '${tmp.path}/target.sqlite');
    final applied = await engine.executeOnConnection(target, null, ddl.ddl!, 1);
    expect(applied.statementsExecuted, 3);
    final roundTrip = await engine.reverseEngineerModel(target, 'main', null, 'Target');
    final back = ModelDoc.fromJson(roundTrip.modelJson);
    expect(back.entities.map((EntityDoc e) => e.name).toSet(), <String>{'customers', 'orders', 'reviews'});
    expect(back.relationships, hasLength(2));
    await modeler.open(m.id);

    // Many-to-many resolves into a bridge table with two relationships.
    final orders = modeler.model!.entities.singleWhere((EntityDoc e) => e.name == 'orders').id;
    final m2m = modeler.addRelationship(orders, reviews, 'many_to_many')!;
    expect(modeler.model!.relationships.length, 3);
    expect(await modeler.resolveManyToMany(m2m), isTrue);
    expect(modeler.model!.entities.where((EntityDoc e) => e.role == 'bridge'), hasLength(1));
    expect(modeler.model!.relationships.length, 4);

    // Auto layout, versions, export (never overwrites), delete.
    expect(await modeler.autoLayout(), isTrue);
    expect(await modeler.saveVersion('checkpoint'), isTrue);
    final versions = await modeler.versions();
    expect(versions.map((ModelVersionDto v) => v.label), contains('checkpoint'));
    final exportPath = '${tmp.path}/shop.hdm.json';
    expect(await modeler.exportFile(exportPath), isTrue);
    expect(await modeler.exportFile(exportPath), isFalse, reason: 'an existing file is not replaced');
    final modelId = modeler.model!.id;
    expect(await modeler.delete(modelId), isTrue);
    expect(modeler.models.where((ModelSummaryDto s) => s.id == modelId), isEmpty);
    expect(File(exportPath).existsSync(), isTrue);

    await conns.disconnect(source);
    await conns.disconnect(target);
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: Data Preparation reads a database table and reads it again', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-prep-tables',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final conns = scope.connections;
    final prep = scope.prep;
    expect(await scope.app.createProject(tmp.path, 'Tables'), isTrue);

    final dbPath = '${tmp.path}/sales.sqlite';
    await File(dbPath).writeAsBytes(<int>[]);
    final saved = await engine.saveConnection(
      SaveConnectionRequest(
        name: 'Sales',
        settings: ConnectionSettingsDto(
          driver: 'sqlite',
          host: '',
          port: 0,
          database: '',
          username: '',
          filePath: dbPath,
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
    await engine.executeOnConnection(
      saved.id,
      null,
      'CREATE TABLE sales (id INTEGER, region TEXT, amount REAL); '
      "INSERT INTO sales VALUES (1, 'north', 10.5), (2, 'south', 20), (3, 'north', 4.25)",
      10,
    );

    // A recipe whose input is the table: its rows are copied when it first runs.
    final source = await engine.newRecipeTableSource(saved.id, 'main', null, 'sales');
    expect(await prep.create('Sales by region', source), isTrue);
    await tester.pumpAndSettle();
    final session = prep.session!;
    final json = prep.recipe!.toJson();
    final states = await engine.prepAnalyze(session, json);
    expect(states.first.error, isNull);
    expect(<String>[for (final c in states.first.columns) c.name], <String>['id', 'region', 'amount']);
    expect(states.first.columns.first.dataType, 'BIGINT');
    expect((await engine.prepPreview(session, json, -1, 100)).result.rows, hasLength(3));
    expect(await engine.prepSql(json, -1), contains('copy of sales'));

    // The copy stays as it was until the tables are read again.
    await engine.executeOnConnection(saved.id, null, "INSERT INTO sales VALUES (4, 'east', 1)", 10);
    expect((await engine.prepPreview(session, json, -1, 100)).result.rows, hasLength(3));
    final staged = await engine.prepReloadSources(session, json);
    expect(staged.single.name, 'sales');
    expect(staged.single.rows, 4);
    expect((await engine.prepPreview(session, json, -1, 100)).result.rows, hasLength(4));

    // A run writes every row of the copy.
    final out = await engine.prepRunToFile(
      session,
      json,
      dest: '${tmp.path}/sales.csv',
      format: ExportFormatDto.csv,
      overwrite: false,
      neutraliseFormulas: true,
    );
    expect(out.written, isTrue);
    expect(out.rows, 4);
    expect(File('${tmp.path}/sales.csv').readAsLinesSync(), hasLength(5));

    // The recipe file keeps where the table is, not its rows or credentials.
    await prep.flush();
    final stored = await engine.loadRecipe(prep.recipe!.id);
    expect(stored, contains('"connection_id":"${saved.id}"'));
    expect(stored, contains('"format":2'));

    await prep.close();
    await conns.disconnect(saved.id);
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: a pipeline runs SQL and a copy on a connection, fails, and resumes after an edit', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-pipelines',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final conns = scope.connections;
    final pipes = scope.pipelines;
    expect(await scope.app.createProject(tmp.path, 'Pipes'), isTrue);

    final dbPath = '${tmp.path}/shop.sqlite';
    await File(dbPath).writeAsBytes(<int>[]);
    final saved = await engine.saveConnection(
      SaveConnectionRequest(
        name: 'Shop',
        settings: ConnectionSettingsDto(
          driver: 'sqlite',
          host: '',
          port: 0,
          database: '',
          username: '',
          filePath: dbPath,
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
    await engine.executeOnConnection(
      saved.id,
      null,
      'CREATE TABLE orders (id INTEGER, region TEXT, amount REAL); '
      "INSERT INTO orders VALUES (1, 'north', 10), (2, 'south', 20), (3, 'north', 5)",
      10,
    );

    Future<PipelineRunDto> waitForRun() async {
      for (var i = 0; i < 200; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await pipes.refreshRuns();
        if (!pipes.running) {
          break;
        }
      }
      await tester.pumpAndSettle();
      return pipes.shown!;
    }

    // Summarise on the server, copy the summary to a file, then fail on purpose.
    expect(await pipes.create('Nightly'), isTrue);
    scope.app.setWorkspace(Workspace.pipelines);
    await tester.pumpAndSettle();
    // The DROP on a writable connection and the file outside the project
    // need the person's approval, asked once (security scan F37, C15).
    final asked = <String>[];
    pipes.confirmReview = (String title, String message) async {
      asked.add(message);
      return true;
    };
    final out = '${tmp.path}/summary.csv';
    pipes
      ..addActivity('sql')
      ..setField('sql_1', 'connection_id', saved.id)
      ..setField(
        'sql_1',
        'sql',
        'DROP TABLE IF EXISTS summary; CREATE TABLE summary AS SELECT region, SUM(amount) AS total FROM orders GROUP BY region',
      )
      ..addActivity('copy')
      ..setField('copy_1', 'connection_id', saved.id)
      ..setField('copy_1', 'sql', 'SELECT * FROM summary ORDER BY region')
      ..setField('copy_1', 'dest', out)
      ..addDependency('copy_1', 'sql_1')
      ..addActivity('fail')
      ..setField('fail_1', 'message', 'stop here')
      ..addDependency('fail_1', 'copy_1');
    await pipes.startRun();
    expect(pipes.issues, isEmpty);
    final first = await waitForRun();
    expect(asked, hasLength(1));
    expect(asked.single, allOf(contains('changes the database (CREATE, DROP)'), contains('outside the project folder')));
    expect(first.status, 'failed');
    expect(first.message, contains('stop here'));
    expect(File(out).readAsLinesSync(), <String>['region,total', 'north,15.0', 'south,20.0']);
    expect(
      <String, String>{for (final a in pipes.attempts) a.activityId: a.status},
      <String, String>{'sql_1': 'succeeded', 'copy_1': 'succeeded', 'fail_1': 'failed'},
    );
    expect(find.byKey(const ValueKey<String>('node-status-fail_1')), findsOneWidget);

    // Replace the failure with a wait and resume: the SQL and the copy are
    // reused, so the existing file is not written again.
    pipes
      ..removeActivity('fail_1')
      ..addActivity('wait')
      ..setField('wait_1', 'seconds', 0)
      ..addDependency('wait_1', 'copy_1');
    await pipes.startRun(resumeFrom: first.id);
    final second = await waitForRun();
    expect(second.status, 'succeeded', reason: second.message);
    expect(second.resumedFrom, first.id);
    expect(
      <String, String>{for (final a in pipes.attempts) a.activityId: a.status},
      <String, String>{'sql_1': 'reused', 'copy_1': 'reused', 'wait_1': 'succeeded'},
    );

    // A fresh run stops at the copy: the file exists and Replace is off.
    await pipes.startRun();
    final third = await waitForRun();
    expect(asked, hasLength(1), reason: 'approved activities are not asked about again');
    expect(third.status, 'failed');
    expect(third.message, contains('already exists'));
    expect(pipes.runs.map((PipelineRunDto r) => r.id), <int>[third.id, second.id, first.id]);

    // The saved pipeline names the connection, never its settings or password.
    await pipes.flush();
    final stored = await engine.loadPipeline(pipes.pipeline!.id);
    expect(stored, contains('"connection_id":"${saved.id}"'));
    expect(stored, isNot(contains(dbPath)));

    await pipes.close();
    await conns.disconnect(saved.id);
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: a trigger runs its pinned pipeline from the scheduler, with history', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-schedules',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final sched = scope.scheduler;
    expect(await scope.app.createProject(tmp.path, 'Schedules'), isTrue);
    // The app started the scheduler on launch.
    expect((await engine.schedulerStatus()).running, isTrue);

    final out = '${tmp.path}/scheduled.csv';
    final created = jsonDecode(await engine.createPipeline('Hourly export')) as Map<String, Object?>;
    created['activities'] = <Object?>[
      <String, Object?>{
        'id': 'copy',
        'name': 'Copy',
        'type': 'copy',
        'sql': 'SELECT range AS n FROM range(25)',
        'dest': out,
        'format': 'csv',
        'overwrite': true,
      },
    ];
    await engine.savePipeline(jsonEncode(created));

    scope.app.setWorkspace(Workspace.scheduler);
    await tester.pumpAndSettle();
    await sched.refresh();
    await tester.pumpAndSettle();
    expect(find.text('No schedules yet'), findsOneWidget);

    // Create a weekday trigger through the editor; the preview comes from the engine.
    await tester.tap(find.byKey(const ValueKey<String>('sch-new')).first);
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const ValueKey<String>('sch-name')), 'Morning export');
    await tester.tap(find.byKey(const ValueKey<String>('sch-kind')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Weekdays').last);
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const ValueKey<String>('sch-time')), '07:30');
    for (var i = 0; i < 20 && find.byKey(const ValueKey<String>('sch-preview-4')).evaluate().isEmpty; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
    expect(find.byKey(const ValueKey<String>('sch-preview-4')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('sch-save')));
    await tester.pumpAndSettle();
    // A scheduled run carries out only what was approved: the copy to a file
    // outside the project is asked about before the trigger is saved. The
    // review is an engine call that pumpAndSettle does not wait for.
    final approve = find.widgetWithText(FilledButton, 'Approve and save');
    for (var i = 0; i < 50 && approve.evaluate().isEmpty; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
    expect(approve, findsOneWidget);
    await tester.tap(approve);
    await tester.pumpAndSettle();
    // Saving is an engine call that pumpAndSettle does not wait for.
    for (var i = 0; i < 50 && find.byKey(const ValueKey<String>('sch-item-Morning export')).evaluate().isEmpty; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey<String>('sch-item-Morning export')), findsOneWidget);
    expect(find.text('Hourly export · version 1'), findsOneWidget);
    final trigger = sched.current!;
    expect(trigger.nextRun, isNotNull);
    final local = DateTime.parse(trigger.nextRun!).toLocal();
    expect(local.weekday, lessThanOrEqualTo(DateTime.friday));

    // Run now: the scheduler loop dispatches it, and the history links the run.
    await tester.tap(find.byKey(const ValueKey<String>('sch-run-now')));
    await tester.pumpAndSettle();
    OccurrenceDto? done;
    for (var i = 0; i < 300 && done == null; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      final h = await engine.schedulerHistory(trigger.id);
      if (h.isNotEmpty && h.first.runStatus != null && h.first.runStatus != 'running') {
        done = h.first;
      }
    }
    expect(done, isNotNull, reason: 'the run did not finish');
    expect(done!.runStatus, 'succeeded', reason: done.runMessage);
    expect(done.requestState, 'succeeded');
    expect(File(out).readAsLinesSync().length, 26);
    final runs = await engine.pipelineRuns(created['id']! as String);
    expect(runs.first.startedBy, 'run now: Morning export');
    await sched.refresh();
    await tester.pumpAndSettle();
    expect(find.descendant(of: find.byKey(const ValueKey<String>('sch-history-0')), matching: find.text('succeeded')), findsOneWidget);

    // An event trigger: a file arriving in a watched folder runs the pipeline.
    final drop = Directory('${tmp.path}/drop')..createSync();
    File('${drop.path}/old.csv').writeAsStringSync('a\n1\n');
    File(out).deleteSync();
    await tester.tap(find.byKey(const ValueKey<String>('sch-new')).first);
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const ValueKey<String>('sch-name')), 'Drop folder');
    await tester.tap(find.byKey(const ValueKey<String>('sch-kind')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('When a file arrives').last);
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const ValueKey<String>('sch-folder')), drop.path);
    await tester.enterText(find.byKey(const ValueKey<String>('sch-settle')), '1');
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey<String>('sch-event-note')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('sch-save')));
    await tester.pumpAndSettle();
    // The review and the save are engine calls that pumpAndSettle does not
    // wait for. What the first trigger approved is not asked about again;
    // anything the review still lists is approved here.
    final dropItem = find.byKey(const ValueKey<String>('sch-item-Drop folder'));
    for (var i = 0; i < 100 && dropItem.evaluate().isEmpty; i++) {
      if (approve.evaluate().isNotEmpty) {
        await tester.tap(approve);
        await tester.pumpAndSettle();
      }
      await tester.pump(const Duration(milliseconds: 100));
    }
    await tester.pumpAndSettle();
    expect(dropItem, findsOneWidget, reason: sched.error ?? '');
    final watcher = sched.current!;
    // pumpAndSettle does not wait for engine calls: wait until the page is idle.
    Future<void> idleDelete() async {
      for (var i = 0; i < 100; i++) {
        final b = tester.widget<ToolbarIconButton>(find.byKey(const ValueKey<String>('sch-delete')));
        if (b.onPressed != null) {
          return;
        }
        await tester.pump(const Duration(milliseconds: 100));
      }
      fail('the page stayed busy');
    }

    Future<List<OccurrenceDto>> waitFor(bool Function(List<OccurrenceDto>) done, String what) async {
      for (var i = 0; i < 300; i++) {
        final h = await engine.schedulerHistory(watcher.id);
        if (done(h)) {
          return h;
        }
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
      fail(what);
    }

    // The file already there is noted, not run; a new one runs once it settles.
    var h = await waitFor((h) => h.isNotEmpty, 'the folder was not looked at');
    expect(h.single.decision, 'skipped');
    expect(h.single.reason, 'old.csv was already in the folder when the trigger started watching');
    File('${drop.path}/new.csv').writeAsStringSync('a\n1\n2\n');
    h = await waitFor((h) => h.isNotEmpty && h.first.runStatus != null && h.first.runStatus != 'running', 'the file did not run');
    expect(h.first.reason, 'new.csv arrived (6 bytes)');
    expect(h.first.runStatus, 'succeeded', reason: h.first.runMessage);
    expect(File(out).readAsLinesSync().length, 26);
    expect((await engine.pipelineRuns(created['id']! as String)).first.startedBy, 'file arrival: Drop folder');
    await sched.refresh();
    await tester.pumpAndSettle();
    expect(find.text('When *.csv arrives in ${drop.path}'), findsWidgets);
    await idleDelete();
    await tester.tap(find.byKey(const ValueKey<String>('sch-delete')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('sch-item-Morning export')));
    await tester.pumpAndSettle();

    // Turn it off and remove it; the history stays readable through the engine.
    await tester.tap(find.byKey(const ValueKey<String>('sch-toggle')));
    await tester.pumpAndSettle();
    expect((await engine.schedulerTriggers()).single.enabled, isFalse);
    await idleDelete();
    await tester.tap(find.byKey(const ValueKey<String>('sch-delete')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(await engine.schedulerTriggers(), isEmpty);
    expect(await engine.schedulerHistory(trigger.id), hasLength(1));

    scope.app.setWorkspace(Workspace.home);
    await tester.pumpAndSettle();
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: source control commits, reviews a push, pulls, and refuses sync offline', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-git',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final scm = scope.sourceControl;
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    final root = '${tmp.path}/git';
    await Directory(root).create();
    expect(await scope.app.createProject(root, 'Versioned'), isTrue);
    final project = scope.app.project!.path;
    scope.app.setWorkspace(Workspace.sourceControl);
    await settle();
    expect(find.text('This project is not under version control'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('scm-init')));
    await settle();
    expect(scm.isRepository, isTrue);
    expect(scm.status!.branch, 'main');
    // Local-only state stays out of version control.
    expect(scm.files.map((GitFileDto f) => f.path), isNot(contains('metadata.sqlite')));
    expect(File('$project/.gitignore').readAsStringSync(), contains('history/'));

    expect(await scm.setIdentity('Ada', 'ada@example.com'), isTrue);
    await File('$project/queries.sql').writeAsString('select 1;\n');
    await settle();
    await tester.tap(find.byKey(const ValueKey<String>('scm-stage-all')));
    await settle();
    await tester.enterText(find.byKey(const ValueKey<String>('scm-commit-message')), 'Start the project');
    await tester.pump();
    await tester.tap(find.byKey(const ValueKey<String>('scm-commit')));
    await settle();
    expect(scm.files, isEmpty);
    expect((await scope.engine.gitLog()).single.summary, 'Start the project');

    // A shared repository in a folder, pushed to after the review.
    final bare = '${tmp.path}/shared.git';
    expect((await Process.run('git', <String>['init', '--bare', '-q', '-b', 'main', bare])).exitCode, 0);
    expect(await scm.addRemote('origin', bare), isTrue);
    await settle();
    await tester.tap(find.byKey(const ValueKey<String>('scm-push')));
    await settle();
    expect(find.text('Review push'), findsOneWidget);
    expect(find.textContaining('Start the project'), findsWidgets);
    await tester.tap(find.byKey(const ValueKey<String>('push-confirm')));
    await settle();
    expect(scm.status!.upstream, 'origin/main');
    expect(
      (await Process.run('git', <String>['--git-dir', bare, 'log', '--format=%s', 'main'])).stdout.toString().trim(),
      'Start the project',
    );

    // Someone else commits through the git command line; pull fast-forwards.
    final other = '${tmp.path}/other';
    expect((await Process.run('git', <String>['clone', '-q', bare, other])).exitCode, 0);
    await File('$other/report.sql').writeAsString('select 2;\n');
    for (final args in <List<String>>[
      <String>['add', 'report.sql'],
      <String>['-c', 'user.name=Grace', '-c', 'user.email=grace@example.com', 'commit', '-q', '-m', 'Add the report'],
      <String>['push', '-q', 'origin', 'main'],
    ]) {
      final r = await Process.run('git', args, workingDirectory: other);
      expect(r.exitCode, 0, reason: '${r.stderr}');
    }
    await tester.tap(find.byKey(const ValueKey<String>('scm-pull')));
    await settle();
    expect(File('$project/report.sql').existsSync(), isTrue);
    scm.setView(ScmView.history);
    await settle();
    expect(scm.log.map((GitCommitDto c) => c.summary), <String>['Add the report', 'Start the project']);

    // Offline: an https remote is refused before any connection.
    expect(await scm.addRemote('hub', 'https://git.invalid/team/versioned.git'), isTrue);
    final net = await scope.engine.networkSettings();
    await scope.app.setNetwork(
      NetworkSettingsDto(
        offlineMode: true,
        blockDatabaseConnections: net.blockDatabaseConnections,
        updateChecksEnabled: net.updateChecksEnabled,
      ),
    );
    await scm.fetch('hub');
    await settle();
    expect(scope.app.notifications.records.any((r) => r.notice.message.contains('offline mode')), isTrue);
    await scope.app.setNetwork(net);

    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: a warehouse is loaded, versioned with SCD2, queried, backed up and restored', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-wh',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final wh = scope.warehouse;
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    ValueKey<String> k(String s) => ValueKey<String>(s);
    scope.app.setWorkspace(Workspace.warehouse);
    await settle();
    expect(find.text('No warehouses yet'), findsOneWidget);
    await tester.tap(find.byKey(k('wh-new')));
    await settle();
    await tester.enterText(find.byKey(k('field-Name')), 'sales');
    await tester.tap(find.byKey(k('fields-confirm')));
    await settle();
    expect(wh.current, 'sales');
    final whDir = wh.warehouses.single.path;
    expect(File('$whDir/warehouse.duckdb').existsSync(), isTrue);

    // Incremental load from a CSV file creates the table.
    final csv = File('${tmp.path}/orders.csv')..writeAsStringSync('id,amount,day\n1,10,2026-12-01\n2,20,2026-12-02\n');
    await tester.tap(find.byKey(k('wh-load')));
    await settle();
    await tester.enterText(find.byKey(k('wh-load-table')), 'orders');
    await tester.enterText(find.byKey(k('wh-load-path')), csv.path);
    await tester.tap(find.byKey(k('wh-load-mode-incremental')));
    await settle();
    await tester.enterText(find.byKey(k('wh-load-watermark')), 'day');
    await settle();
    await tester.tap(find.byKey(k('wh-load-confirm')));
    await settle();
    expect(wh.objects.map((WarehouseObjectDto o) => o.name), <String>['orders']);
    expect(wh.preview!.result.rows.length, 2);

    // A second file: only the newer row is added.
    csv.writeAsStringSync('id,amount,day\n2,20,2026-12-02\n3,30,2026-12-03\n');
    await tester.tap(find.byKey(k('wh-load')));
    await settle();
    await tester.enterText(find.byKey(k('wh-load-path')), csv.path);
    await tester.tap(find.byKey(k('wh-load-mode-incremental')));
    await settle();
    await tester.enterText(find.byKey(k('wh-load-watermark')), 'day');
    await settle();
    await tester.tap(find.byKey(k('wh-load-confirm')));
    await settle();
    expect(wh.preview!.result.rows.length, 3);
    expect(
      scope.app.notifications.records.any((r) => r.notice.message.contains('Loaded main.orders: 1 inserted, watermark now 2026-12-03')),
      isTrue,
    );

    // Merge from a query updates one row and inserts one.
    await tester.tap(find.byKey(k('wh-load')));
    await settle();
    await tester.tap(find.byKey(k('wh-load-source-query')));
    await settle();
    await tester.enterText(
      find.byKey(k('wh-load-sql')),
      "SELECT * FROM (VALUES (1, 15, DATE '2026-12-04'), (9, 90, DATE '2026-12-04')) v(id, amount, day)",
    );
    await tester.tap(find.byKey(k('wh-load-mode-merge')));
    await settle();
    await tester.enterText(find.byKey(k('wh-load-keys')), 'id');
    await settle();
    await tester.tap(find.byKey(k('wh-load-confirm')));
    await settle();
    expect(wh.preview!.result.rows.length, 4);
    expect(scope.app.notifications.records.any((r) => r.notice.message.contains('1 inserted, 1 updated')), isTrue);

    // SCD2 keeps the old version.
    Future<void> scd(String sql, String asOf) async {
      await tester.tap(find.byKey(k('wh-scd2')));
      await settle();
      await tester.enterText(find.byKey(k('wh-scd-table')), 'dim_customer');
      await tester.enterText(find.byKey(k('wh-scd-sql')), sql);
      await tester.enterText(find.byKey(k('wh-scd-keys')), 'id');
      await tester.enterText(find.byKey(k('wh-scd-as-of')), asOf);
      await settle();
      await tester.tap(find.byKey(k('wh-scd-confirm')));
      await settle();
    }

    await scd("SELECT 1 AS id, 'Oslo' AS city", '2026-01-01');
    await scd("SELECT 1 AS id, 'Bergen' AS city", '2026-02-01');
    final versions = await scope.engine.warehouseQuery('sales', 'SELECT city, is_current FROM dim_customer ORDER BY valid_from', 10);
    expect(versions.result.rows, <List<String?>>[
      <String?>['Oslo', 'false'],
      <String?>['Bergen', 'true'],
    ]);

    // External Parquet written by the SQL tab, registered through the dialog.
    final pq = '${tmp.path}/events.parquet';
    await tester.tap(find.byKey(k('wh-tab-sql')));
    await settle();
    await tester.enterText(find.byKey(k('wh-sql')), "COPY (SELECT range AS id FROM range(5)) TO '$pq' (FORMAT parquet)");
    await tester.tap(find.byKey(k('wh-run')));
    await settle();
    expect(File(pq).existsSync(), isTrue);
    await tester.tap(find.byKey(k('wh-external')));
    await settle();
    await tester.enterText(find.byKey(k('wh-ext-name')), 'events');
    await tester.enterText(find.byKey(k('wh-ext-location')), pq);
    await settle();
    await tester.tap(find.byKey(k('wh-ext-confirm')));
    await settle();
    expect(wh.selectedObject!.kind, 'external');
    expect(wh.preview!.result.rows.length, 5);

    // Back up, delete rows, restore.
    await tester.tap(find.byKey(k('wh-tab-backups')));
    await settle();
    await tester.tap(find.byKey(k('wh-backup-now')));
    await settle();
    expect(wh.backups, hasLength(1));
    final backupId = wh.backups.single.id;
    await scope.engine.warehouseQuery('sales', 'DELETE FROM orders; SELECT 1', 1);
    expect(await scope.engine.warehouseCount('sales', 'main', 'orders'), 0);
    await tester.tap(find.byKey(k('wh-restore-$backupId')));
    await settle();
    await tester.tap(find.text('Restore').last);
    await settle();
    expect(await scope.engine.warehouseCount('sales', 'main', 'orders'), 4);
    expect(wh.backups, hasLength(2));
    expect(wh.backups.where((WarehouseBackupDto b) => b.beforeRestore), hasLength(1));

    await tester.tap(find.byKey(k('wh-tab-storage')));
    await settle();
    expect(wh.usage!.databaseBytes, greaterThan(0));
    expect(wh.usage!.backupCount, 2);

    await tester.tap(find.byKey(k('wh-tab-loads')));
    await settle();
    expect(wh.history.map((WarehouseLoadDto h) => h.operation), <String>['scd2', 'scd2', 'merge', 'incremental', 'incremental']);

    // Removing moves the folder aside.
    await tester.tap(find.byKey(k('wh-retire')));
    await settle();
    await tester.tap(find.text('Remove'));
    await settle();
    expect(wh.warehouses, isEmpty);
    final retired = Directory('${Directory(whDir).parent.path}/.deleted').listSync();
    expect(retired, hasLength(1));
    expect(File('${retired.single.path}/warehouse.duckdb').existsSync(), isTrue);
    expect(File(pq).existsSync(), isTrue, reason: 'external files are never touched');
  });

  testWidgets('real engine: a notebook runs Python with the hds SDK, SQL cells, input and interrupt', (WidgetTester tester) async {
    final python = Platform.environment['HDS_TEST_PYTHON'];
    if (python == null || python.isEmpty) {
      markTestSkipped('HDS_TEST_PYTHON is not set: no Python with ipykernel to run a kernel');
      return;
    }
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-nb',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final nb = scope.notebooks;
    ValueKey<String> k(String s) => ValueKey<String>(s);
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    Future<void> waitFor(String what, bool Function() ok, {int seconds = 90}) async {
      final end = DateTime.now().add(Duration(seconds: seconds));
      while (!ok()) {
        if (DateTime.now().isAfter(end)) {
          fail('timed out waiting for $what');
        }
        await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
        await tester.pump();
      }
      await settle();
    }

    final projects = Directory('${tmp.path}/nb-projects')..createSync();
    await scope.app.createProject(projects.path, 'Analysis');
    await scope.engine.warehouseCreate('sales');
    await scope.engine.warehouseQuery(
      'sales',
      'CREATE TABLE orders AS SELECT range AS id, range * 10 AS amount FROM range(5); SELECT 1',
      1,
    );
    scope.app.setWorkspace(Workspace.notebooks);
    await settle();
    await nb.setInterpreter(python);
    await settle();
    expect(nb.pythonReady, isTrue, reason: nb.python?.problem ?? '');
    expect(find.text('Python ${nb.python!.version}'), findsOneWidget);

    await tester.tap(find.byKey(k('nb-new-empty')));
    await settle();
    await tester.enterText(find.byKey(k('field-Name')), 'report');
    await tester.tap(find.byKey(k('fields-confirm')));
    await settle();
    final file = projects.listSync(recursive: true).whereType<File>().where((File f) => f.path.endsWith('report.ipynb')).single;
    expect(nb.trusted, isTrue);
    nb.setWarehouse('sales');

    // Python: read a table, write one back, record an output, and ask for input.
    final first = nb.cells.single.id;
    await tester.enterText(
      find.byKey(k('nb-editor-$first')),
      'import hds\n'
      'df = hds.table("orders")\n'
      'print("rows", len(df))\n'
      'df["amount"] = df["amount"] * 2\n'
      'hds.write(df, "orders_doubled")\n'
      'hds.output(total=int(df["amount"].sum()))\n'
      'name = input("Name: ")\n'
      'print("hello", name)',
    );
    await tester.tap(find.byKey(k('nb-run-$first')));
    await waitFor('the input prompt', () => nb.pendingInput != null);
    expect(find.text('Name: '), findsOneWidget);
    expect(nb.kernelState, KernelState.busy);
    await tester.enterText(find.byKey(k('nb-input-field')), 'Ada');
    await tester.tap(find.byKey(k('nb-input-send')));
    await waitFor('the first cell', () => !nb.running);
    expect(nb.cell(first)!.status, 'ok');
    expect(find.textContaining('rows 5'), findsOneWidget);
    expect(find.textContaining('hello Ada'), findsOneWidget);
    expect(nb.runOutputs['total'], 200);
    expect(await scope.engine.warehouseCount('sales', 'main', 'orders_doubled'), 5);

    // SQL cell in the same warehouse.
    final sqlCell = nb.addCell('sql');
    await settle();
    await tester.enterText(find.byKey(k('nb-editor-$sqlCell')), 'SELECT sum(amount) AS total FROM orders_doubled');
    await tester.tap(find.byKey(k('nb-run-$sqlCell')));
    await waitFor('the SQL cell', () => !nb.running);
    expect(nb.cell(sqlCell)!.status, 'ok');
    expect(find.descendant(of: find.byKey(k('nb-output-$sqlCell')), matching: find.text('200')), findsOneWidget);

    // An error keeps the kernel and its variables.
    final bad = nb.addCell('code');
    await settle();
    await tester.enterText(find.byKey(k('nb-editor-$bad')), 'print("still", len(df))\n1/0');
    await tester.tap(find.byKey(k('nb-run-$bad')));
    await waitFor('the failing cell', () => !nb.running);
    expect(nb.cell(bad)!.status, 'error');
    expect(find.textContaining('still 5'), findsOneWidget);
    expect(find.textContaining('ZeroDivisionError'), findsWidgets);
    expect(nb.kernelState, KernelState.idle);

    if (!Platform.isWindows) {
      final slow = nb.addCell('code');
      await settle();
      await tester.scrollUntilVisible(
        find.byKey(k('nb-editor-$slow')),
        200,
        scrollable: find.descendant(of: find.byKey(k('nb-cells')), matching: find.byType(Scrollable)).first,
      );
      await tester.enterText(find.byKey(k('nb-editor-$slow')), 'import time\ntime.sleep(60)');
      await tester.tap(find.byKey(k('nb-run-$slow')));
      await waitFor('the slow cell to start', () => nb.kernelState == KernelState.busy);
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 500)));
      await tester.tap(find.byKey(k('nb-interrupt')));
      await waitFor('the interrupt', () => !nb.running, seconds: 30);
      expect(nb.cell(slow)!.status, 'error');
      expect(find.textContaining('KeyboardInterrupt'), findsWidgets);
    }

    // The file is standard nbformat with the outputs and the warehouse.
    await nb.save();
    final saved = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
    expect(saved['nbformat'], 4);
    final cells = (saved['cells']! as List<Object?>).cast<Map<String, Object?>>();
    expect(cells.first['execution_count'], 1);
    expect(((saved['metadata']! as Map<String, Object?>)['hds']! as Map<String, Object?>)['warehouse'], 'sales');

    // A copy from outside the project is imported untrusted and cannot run.
    final outside = file.copySync('${tmp.path}/shared.ipynb');
    await nb.importFile(outside.path);
    await settle();
    expect(nb.path, 'notebooks/shared.ipynb');
    expect(nb.trusted, isFalse);
    expect(find.byKey(k('nb-trust-banner')), findsOneWidget);
    expect(nb.kernel, isNull, reason: 'opening another notebook stops the kernel');

    await scope.app.closeProject();
    await settle();
    expect(nb.kernel, isNull);
  });

  testWidgets('real engine: SQL Studio runs scripts, plans, completes, history and saved queries', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-sql',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final studio = scope.sqlStudio;
    expect(await scope.app.createProject(tmp.path, 'Queries'), isTrue);
    scope.app.setWorkspace(Workspace.sqlStudio);
    await tester.pumpAndSettle();

    // Local DuckDB: a script runs statement by statement in one session.
    final local = studio.newTab(
      sql: 'CREATE TABLE trips (id INTEGER, fare DOUBLE);\nINSERT INTO trips VALUES (1, 9.5), (2, 20);\nSELECT count(*) AS n, sum(fare) AS total FROM trips;',
    );
    await tester.pumpAndSettle();
    await local.run(RunScope.script);
    await tester.pumpAndSettle();
    expect(local.runs.map((StatementRun r) => r.status), everyElement(StatementStatus.ok));
    expect(local.runs.last.rows!.rows.single, <String?>['2', '29.5']);
    // The catalog is reloaded after DDL (queued behind the tab's first
    // load), so completion knows the new table.
    await local.loadCatalog();
    expect(local.catalog.resolve(null, 'trips'), isNotNull);
    expect(local.catalog.columnsOf(local.catalog.resolve(null, 'trips')!)!.map((c) => c.name), <String>['id', 'fare']);

    // An error stops the script; nothing after it runs.
    local.editor.text = 'INSERT INTO trips VALUES (3, 1);\nSELECT * FROM missing_table;\nINSERT INTO trips VALUES (4, 1);';
    await local.run(RunScope.script);
    await tester.pumpAndSettle();
    expect(local.runs.map((StatementRun r) => r.status), <StatementStatus>[
      StatementStatus.ok,
      StatementStatus.error,
      StatementStatus.skipped,
    ]);
    local.editor.text = 'SELECT count(*) FROM trips';
    await local.run();
    expect(local.runs.single.rows!.rows.single.single, '3');

    // EXPLAIN shows a plan without running the statement.
    local.editor.text = 'DELETE FROM trips';
    await local.explain();
    await tester.pumpAndSettle();
    expect(local.runs.single.isPlan, isTrue);
    expect(local.runs.single.status, StatementStatus.ok);
    local.editor.text = 'SELECT count(*) FROM trips';
    await local.run();
    expect(local.runs.single.rows!.rows.single.single, '3', reason: 'the planned DELETE did not run');

    // SQLite connection: write, read, plan, lazy column completion.
    final dbPath = '${tmp.path}/studio.sqlite';
    await File(dbPath).writeAsBytes(<int>[]);
    final saved = await engine.saveConnection(
      SaveConnectionRequest(
        name: 'Studio DB',
        settings: ConnectionSettingsDto(
          driver: 'sqlite',
          host: '',
          port: 0,
          database: '',
          username: '',
          filePath: dbPath,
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
    await scope.connections.load();
    expect((await scope.connections.connect(saved.id)).status, ConnectStatus.connected);
    await tester.pumpAndSettle();
    final remote = studio.newTab(
      target: ConnectionTarget(saved.id),
      sql: "CREATE TABLE people (id INTEGER PRIMARY KEY, \"Full Name\" TEXT);\nINSERT INTO people VALUES (1, 'Ada'), (2, 'Grace');\nUPDATE people SET \"Full Name\" = 'Ada L.' WHERE id = 1;\nSELECT * FROM people ORDER BY id;",
    );
    await tester.pumpAndSettle();
    // Statements that change a writable connection's database run only after
    // the user confirms them (HDS-081).
    final running = remote.run(RunScope.script);
    await tester.pumpAndSettle();
    expect(find.text('Change the database?'), findsOneWidget);
    await tester.tap(find.descendant(of: find.byType(Dialog), matching: find.text('Run')));
    await running;
    await tester.pumpAndSettle();
    expect(remote.runs.map((StatementRun r) => r.status), everyElement(StatementStatus.ok));
    expect(remote.runs[2].rowsAffected, 1);
    expect(remote.runs.last.rows!.rows, <List<String?>>[
      <String?>['1', 'Ada L.'],
      <String?>['2', 'Grace'],
    ]);

    remote.editor.text = 'SELECT * FROM people WHERE id = 1';
    await remote.explain();
    expect(remote.runs.single.sql, startsWith('EXPLAIN QUERY PLAN'));
    expect(remote.runs.single.status, StatementStatus.ok);

    await remote.loadCatalog();
    remote.editor.value = const TextEditingValue(text: 'SELECT p. FROM people p', selection: TextSelection.collapsed(offset: 9));
    expect(await remote.ensureColumnsFor(9), isTrue);
    final cols = completeSql(remote.editor.text, 9, remote.catalog, quote: remote.quoteStyle);
    expect(cols.items.map((SqlCompletionItem i) => i.insertText), <String>['"Full Name"', 'id']);

    // History records both targets; saved queries keep theirs.
    await studio.loadLibrary();
    final targets = studio.history.map((HistoryEntryDto h) => h.target).toSet();
    expect(targets, containsAll(<String>[localDuckDbTarget, saved.id]));
    expect(studio.history.where((HistoryEntryDto h) => h.status == 'error'), isNotEmpty);
    expect(await studio.saveAs(remote, 'People'), isTrue);
    expect(studio.saved.single.target, saved.id);
    remote.editor.text = 'SELECT 1';
    expect(await studio.saveChanges(remote), isTrue);
    expect((await engine.savedQueries()).single.sql, 'SELECT 1');
    expect(await studio.clearHistory(), isTrue);
    expect(await engine.queryHistory(10), isEmpty);
    expect((await engine.savedQueries()), hasLength(1), reason: 'clearing history keeps saved queries');

    await studio.closeAll();
    await scope.connections.disconnect(saved.id);
    await scope.app.closeProject();
    await tester.pumpAndSettle();
  });

  testWidgets('real engine: the catalogue finds, describes and follows project and warehouse assets', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-catalog',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final cat = scope.catalog;
    ValueKey<String> k(String s) => ValueKey<String>(s);
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    Future<void> waitFor(String what, bool Function() ok, {int seconds = 60}) async {
      final end = DateTime.now().add(Duration(seconds: seconds));
      while (!ok()) {
        if (DateTime.now().isAfter(end)) {
          fail('timed out waiting for $what');
        }
        await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
        await tester.pump();
      }
      await settle();
    }

    final projects = Directory('${tmp.path}/cat-projects')..createSync();
    expect(await scope.app.createProject(projects.path, 'Governed'), isTrue);
    final root = '${projects.path}/Governed.hdw';
    await engine.warehouseCreate('cat_wh');
    await engine.warehouseCreateTable('cat_wh', 'main', 'customers', "SELECT 1 AS id, 'ada@example.com' AS email, 42.5 AS spend");
    final pipeline = jsonDecode(await engine.createPipeline('Nightly')) as Map<String, Object?>;
    final pipelineKey = 'pipeline:${pipeline['id']}';
    const tableKey = 'warehouse:cat_wh/main/customers';

    // Opening the workspace reads the project and the local warehouses.
    scope.app.setWorkspace(Workspace.catalog);
    await waitFor('the first read', () => cat.lastScan != null && cat.busy == null && !cat.searching);
    expect(cat.hits.map((CatalogHitDto h) => h.key), containsAll(<String>[tableKey, pipelineKey]));
    expect(cat.sources.map((CatalogSourceDto s) => s.source), containsAll(<String>['project', 'warehouse:cat_wh']));

    // Describe the table: a suggestion from a column name is accepted, then saved.
    await tester.tap(find.byKey(k('cat-hit-$tableKey')));
    await waitFor('the asset', () => cat.asset?.key == tableKey);
    expect(cat.asset!.columns.map((CatalogAssetColumnDto c) => c.name), <String>['id', 'email', 'spend']);
    expect(find.byKey(k('cat-suggest-email-contact')), findsOneWidget);
    await tester.ensureVisible(find.byKey(k('cat-suggest-email-contact')));
    await settle();
    await tester.tap(find.byKey(k('cat-suggest-email-contact')));
    await settle();
    await tester.enterText(find.byKey(k('cat-description')), 'Everyone who has bought something.\r\nOne row each.');
    await tester.enterText(find.byKey(k('cat-owner')), 'Sales');
    await tester.enterText(find.byKey(k('cat-tag-input')), 'gold');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await settle();
    await tester.tap(find.byKey(k('cat-save')));
    await waitFor('the save', () => cat.busy == null && !cat.dirty && cat.asset!.annotation.updatedAt.isNotEmpty);
    expect(find.byKey(k('cat-suggest-email-contact')), findsNothing);

    // It is kept in the project folder, as reviewable JSON.
    final assets = jsonDecode(File('$root/catalog/assets.json').readAsStringSync()) as Map<String, Object?>;
    expect(assets['format'], 'handuforge-catalog');
    final ann = (assets['assets']! as Map<String, Object?>)[tableKey]! as Map<String, Object?>;
    expect(ann['description'], 'Everyone who has bought something.\nOne row each.');
    expect(ann['owner'], 'Sales');
    expect(ann['tags'], <Object?>['gold']);
    expect(((ann['columns']! as Map<String, Object?>)['email']! as Map<String, Object?>)['sensitivity'], <Object?>['contact']);

    // A glossary term, attached to the table, found by its synonym.
    final term = await cat.saveTerm(
      const CatalogTermDto(
        id: '',
        name: 'Customer',
        definition: 'Someone who bought.',
        synonyms: <String>['client'],
        owner: '',
        updatedAt: '',
        usedBy: 0,
      ),
    );
    expect(term, isNotNull);
    expect(File('$root/catalog/glossary.json').existsSync(), isTrue);
    cat.editAndRebuild(copyAnnotation(cat.draft!, terms: <String>[term!.id]));
    expect(await cat.save(), isTrue);
    await tester.enterText(find.byKey(k('cat-search')), 'client');
    await waitFor('the search', () => cat.query == 'client' && !cat.searching && cat.hits.length == 1);
    expect(cat.hits.single.key, tableKey);
    await tester.enterText(find.byKey(k('cat-search')), '');
    await waitFor('the full list', () => cat.query.isEmpty && !cat.searching && cat.hits.length >= 2);

    // The table changes shape: the next refresh records it; it is reviewed.
    await engine.warehouseDropObject('cat_wh', 'main', 'customers');
    await engine.warehouseCreateTable('cat_wh', 'main', 'customers', "SELECT 1 AS id, 'ada@example.com' AS email, 'NL' AS country");
    await tester.tap(find.byKey(k('cat-refresh')));
    await waitFor('the refresh', () => cat.busy == null && (cat.asset?.openDrift ?? 0) == 1);
    expect(cat.asset!.drift.single.changes, <String>['spend removed (was DECIMAL(3,1))', 'country added (VARCHAR)']);
    expect(find.byKey(k('cat-drift-banner')), findsOneWidget);
    await tester.tap(find.byKey(k('cat-review')));
    await waitFor('the review', () => cat.busy == null && cat.asset!.openDrift == 0);
    expect(cat.asset!.drift.single.reviewedAt, isNotNull);

    // A removed pipeline is missing, not deleted, until it is forgotten.
    await engine.deletePipeline(pipeline['id']! as String);
    await cat.refresh();
    await settle();
    final missing = cat.hits.firstWhere((CatalogHitDto h) => h.key == pipelineKey);
    expect(missing.missing, isTrue);
    await tester.tap(find.byKey(k('cat-hit-$pipelineKey')));
    await waitFor('the pipeline', () => cat.asset?.key == pipelineKey);
    await tester.tap(find.byKey(k('cat-forget')));
    await settle();
    await tester.tap(find.widgetWithText(FilledButton, 'Forget'));
    await waitFor('the forget', () => cat.busy == null && cat.selectedKey == null && !cat.searching);
    expect(cat.hits.map((CatalogHitDto h) => h.key), isNot(contains(pipelineKey)));
    // What the project says about the table is still there.
    expect(File('$root/catalog/assets.json').readAsStringSync(), contains(tableKey));

    await scope.app.closeProject();
    await tester.pumpAndSettle();
    await engine.warehouseRetire('cat_wh');
  });

  testWidgets('real engine: lineage follows a load, a view and its columns, and a declared link', (WidgetTester tester) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-lineage',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final cat = scope.catalog;
    final lin = cat.lineage;
    ValueKey<String> k(String s) => ValueKey<String>(s);
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    Future<void> waitFor(String what, bool Function() ok, {int seconds = 60}) async {
      final end = DateTime.now().add(Duration(seconds: seconds));
      while (!ok()) {
        if (DateTime.now().isAfter(end)) {
          fail('timed out waiting for $what');
        }
        await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
        await tester.pump();
      }
      await settle();
    }

    final projects = Directory('${tmp.path}/lin-projects')..createSync();
    expect(await scope.app.createProject(projects.path, 'Traced'), isTrue);
    final root = '${projects.path}/Traced.hdw';
    final csv = File('${tmp.path}/lin-orders.csv')..writeAsStringSync('id,amount\n1,10\n2,20\n3,30\n');
    await engine.warehouseCreate('lin_wh');
    await engine.warehouseLoad(
      'lin_wh',
      WarehouseLoadRequestDto(
        schema: 'main',
        table: 'orders',
        sourceKind: 'file',
        sourcePath: csv.path,
        sourceFormat: 'auto',
        sourceSql: '',
        mode: 'replace',
        watermark: '',
        keys: const <String>[],
        deleteMissing: false,
        createIfMissing: true,
      ),
    );
    await engine.warehouseCreateView('lin_wh', 'main', 'big', 'SELECT id, amount * 2 AS doubled FROM main.orders WHERE amount > 15');
    const ordersKey = 'warehouse:lin_wh/main/orders';
    const bigKey = 'warehouse:lin_wh/main/big';
    const reportKey = 'file:reports/weekly.xlsx';

    scope.app.setWorkspace(Workspace.catalog);
    await waitFor('the first read', () => cat.lastScan != null && cat.busy == null && !cat.searching);
    // The app reopens the workspace it last showed, so after an earlier test
    // in this process the catalogue may have read the new project before the
    // warehouse existed: read it again. Earlier tests also leave other
    // warehouses, so the row may be below the fold: select it directly.
    await cat.refresh();
    await waitFor('the warehouse in the catalogue', () => cat.hits.any((CatalogHitDto h) => h.key == ordersKey));
    await cat.select(ordersKey);
    await waitFor('the asset', () => cat.asset?.key == ordersKey);
    await tester.tap(find.byKey(k('cat-show-lineage')));
    await waitFor('the lineage', () => lin.graph?.focus == ordersKey && !lin.loading);

    // The load is observed, from the CSV; the view is inferred from its SQL.
    final g = lin.graph!;
    final file = g.nodes.singleWhere((LineageNodeDto n) => n.kind == 'file');
    expect(file.name, 'lin-orders.csv');
    expect(file.depth, -1);
    final load = g.edges.singleWhere((LineageEdgeDto e) => e.to == ordersKey);
    expect(load.evidence, 'observed');
    expect(load.via.single.text, contains('replace load'));
    final view = g.edges.singleWhere((LineageEdgeDto e) => e.to == bigKey);
    expect(view.evidence, 'inferred');
    expect(find.byKey(k('lin-node-$bigKey')), findsOneWidget);
    expect(find.byKey(k('lin-node-${file.key}')), findsOneWidget);
    expect(find.byKey(k('lin-link-${file.key}>$ordersKey')), findsOneWidget);

    // A column: amount is computed into the view's "doubled".
    await tester.tap(find.byKey(k('lin-col-amount')));
    await settle();
    expect(find.text('orders.amount → big.doubled'), findsOneWidget);
    expect(find.textContaining('Computed from it'), findsOneWidget);

    // Declare that the view feeds a report the app cannot see.
    await tester.tap(find.byKey(k('lin-node-$bigKey')));
    await settle();
    await tester.tap(find.byKey(k('lin-declare')));
    await settle();
    await tester.enterText(find.byKey(k('lin-pick-filter')), reportKey);
    await settle();
    await tester.tap(find.byKey(k('lin-pick-typed')));
    await settle();
    await tester.tap(find.byKey(k('lin-decl-add-down')));
    await settle();
    await tester.tap(find.byKey(k('lin-decl-save')));
    await waitFor('the declaration', () => !lin.saving && !lin.loading && lin.node(reportKey) != null, seconds: 30);
    final declared = lin.graph!.edges.singleWhere((LineageEdgeDto e) => e.to == reportKey);
    expect(declared.evidence, 'declared');
    expect(lin.node(reportKey)!.catalogued, isFalse);
    // It is kept with the project's other notes on the view.
    final assets = jsonDecode(File('$root/catalog/assets.json').readAsStringSync()) as Map<String, Object?>;
    final ann = (assets['assets']! as Map<String, Object?>)[bigKey]! as Map<String, Object?>;
    expect(ann['downstream'], <Object?>[reportKey]);

    // Rebuilding from scratch keeps all three kinds of link.
    await tester.tap(find.byKey(k('lin-rebuild')));
    await waitFor('the rebuild', () => !lin.loading);
    expect(lin.graph!.edges.map((LineageEdgeDto e) => e.evidence).toSet(), <String>{'observed', 'inferred', 'declared'});

    await scope.app.closeProject();
    await tester.pumpAndSettle();
    await engine.warehouseRetire('lin_wh');
  });

  testWidgets('real engine: data-quality rules check a warehouse table, hide sensitive examples and keep results', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(
      HanduForgeApp(
        engine: const BridgeEngine(),
        dataDirOverride: '${tmp.path}/data-quality',
        checkUpdatesOnLaunch: false,
        healthCheckInterval: null,
      ),
    );
    await tester.pumpAndSettle();
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    final engine = scope.engine;
    final cat = scope.catalog;
    final q = cat.quality;
    ValueKey<String> k(String s) => ValueKey<String>(s);
    Future<void> settle() async {
      for (var i = 0; i < 4; i++) {
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pumpAndSettle();
      }
    }

    Future<void> waitFor(String what, bool Function() ok, {int seconds = 60}) async {
      final end = DateTime.now().add(Duration(seconds: seconds));
      while (!ok()) {
        if (DateTime.now().isAfter(end)) {
          fail('timed out waiting for $what');
        }
        await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
        await tester.pump();
      }
      await settle();
    }

    final projects = Directory('${tmp.path}/q-projects')..createSync();
    expect(await scope.app.createProject(projects.path, 'Checked'), isTrue);
    final root = '${projects.path}/Checked.hdw';
    final csv = File('${tmp.path}/q-customers.csv')
      ..writeAsStringSync('id,email,country\n1,ada@example.com,NL\n2,,DE\n3,cy@example.com,ZZ\n');
    await engine.warehouseCreate('q_wh');
    await engine.warehouseLoad(
      'q_wh',
      WarehouseLoadRequestDto(
        schema: 'main',
        table: 'customers',
        sourceKind: 'file',
        sourcePath: csv.path,
        sourceFormat: 'auto',
        sourceSql: '',
        mode: 'replace',
        watermark: '',
        keys: const <String>[],
        deleteMissing: false,
        createIfMissing: true,
      ),
    );
    const customersKey = 'warehouse:q_wh/main/customers';
    // The email column is flagged as sensitive in the catalogue.
    await engine.catalogSaveAnnotation(
      customersKey,
      const CatalogAnnotationDto(
        description: '',
        owner: '',
        tags: <String>[],
        sensitivity: <String>[],
        terms: <String>[],
        retentionNote: '',
        updatedAt: '',
        columns: <CatalogColumnNoteDto>[
          CatalogColumnNoteDto(column: 'email', description: '', sensitivity: <String>['contact'], tags: <String>[], terms: <String>[]),
        ],
      ),
    );

    scope.app.setWorkspace(Workspace.catalog);
    await waitFor('the first read', () => cat.lastScan != null && cat.busy == null && !cat.searching);
    await cat.refresh();
    await waitFor('the warehouse in the catalogue', () => cat.hits.any((CatalogHitDto h) => h.key == customersKey));
    await cat.select(customersKey);
    await waitFor('the asset', () => cat.asset?.key == customersKey);
    await tester.tap(find.byKey(k('cat-show-quality')));
    await waitFor('the quality view', () => q.loaded && !q.loading);
    expect(q.selected, customersKey);
    expect(find.byKey(k('q-empty')), findsOneWidget);

    // A rule through the dialog, with a column the catalogue knows.
    await tester.tap(find.byKey(k('q-add-empty')));
    await settle();
    await tester.enterText(find.byKey(k('q-rule-name')), 'Emails present');
    await tester.enterText(find.byKey(k('q-rule-column')), 'email');
    await tester.tap(find.byKey(k('q-rule-save')));
    await waitFor('the rule', () => q.rules.any((QualityRuleDto r) => r.id == 'emails-present') && !q.loading);
    // Two more through the engine: a warning, and custom SQL (approved by saving it here).
    final countries = await engine.qualitySaveRule(
      const QualityRuleDto(
        id: '',
        asset: customersKey,
        name: 'Known countries',
        description: '',
        kind: 'allowed_values',
        column: 'country',
        columns: <String>[],
        valueType: '',
        values: <String>['NL', 'DE', 'FR'],
        pattern: '',
        refAsset: '',
        refColumns: <String>[],
        maxAgeHours: 0,
        expectedColumns: <QualityExpectedColumnDto>[],
        allowExtra: false,
        tolerancePercent: 0,
        sql: '',
        code: '',
        severity: 'warning',
        enabled: true,
        updatedAt: '',
        approved: false,
      ),
    );
    final custom = await engine.qualitySaveRule(
      const QualityRuleDto(
        id: '',
        asset: customersKey,
        name: 'Ids are positive',
        description: '',
        kind: 'custom_sql',
        column: '',
        columns: <String>[],
        valueType: '',
        values: <String>[],
        pattern: '',
        refAsset: '',
        refColumns: <String>[],
        maxAgeHours: 0,
        expectedColumns: <QualityExpectedColumnDto>[],
        allowExtra: false,
        tolerancePercent: 0,
        sql: 'SELECT * FROM main.customers WHERE id <= 0',
        code: '',
        severity: 'failure',
        enabled: true,
        updatedAt: '',
        approved: false,
      ),
    );
    expect(custom.approved, isTrue);
    await q.load();
    await settle();

    // Run: the missing email fails, the unknown country warns, the query passes.
    await tester.tap(find.byKey(k('q-run')));
    await waitFor('the run', () => !q.running && q.lastRun != null && !q.loading, seconds: 120);
    final run = q.lastRun!;
    expect(run.cancelled, isFalse);
    QualityRunResultDto result(String id) => run.results.singleWhere((QualityRunResultDto r) => r.result.ruleId == id);
    final emails = result('emails-present');
    expect(emails.result.status, 'failed');
    expect((emails.result.checked, emails.result.failed), (3, 1));
    expect(emails.result.observed, '1 of 3 rows have no email');
    expect(emails.sample!.columns, <String>['id', 'email', 'country']);
    expect(emails.sample!.masked, <String>['email']);
    expect(emails.sample!.rows, <List<String?>>[
      <String?>['2', null, 'DE'],
    ]);
    final country = result(countries.id);
    expect(country.result.status, 'warning');
    expect(country.result.failed, 1);
    expect(country.sample!.masked, isEmpty);
    expect(result(custom.id).result.status, 'passed');
    expect(find.byKey(k('q-sample-emails-present')), findsOneWidget);
    expect(find.byKey(k('q-trend')), findsOneWidget);
    final card = q.scorecards.singleWhere((QualityScorecardDto c) => c.asset == customersKey);
    expect((card.passed, card.warnings, card.failed, card.notRun), (1, 1, 1, 0));
    expect(find.text('Score 33%'), findsOneWidget);

    // The rules are in the project; results, approvals and examples are not.
    final rulesFile = File('$root/catalog/quality.json').readAsStringSync();
    final stored = jsonDecode(rulesFile) as Map<String, Object?>;
    expect(stored['format'], 'handuforge-quality');
    expect((stored['rules']! as Map<String, Object?>).keys.toSet(), <String>{'emails-present', countries.id, custom.id});
    expect(rulesFile, isNot(contains('approved')));
    expect(rulesFile, isNot(contains('ada@example.com')));

    // History, newest first.
    final history = await engine.qualityHistory('emails-present');
    expect(history.single.observed, '1 of 3 rows have no email');

    // A pipeline's Data quality activity fails on the missing email. A data-quality
    // trigger then runs a fix pipeline, whose own re-check fails again without
    // starting the fix once more.
    final fixOut = File('${tmp.path}/q-fixed.csv');
    final fix = jsonDecode(await engine.createPipeline('Fix emails')) as Map<String, Object?>;
    fix['activities'] = <Object?>[
      <String, Object?>{
        'id': 'note',
        'name': 'Note',
        'type': 'copy',
        'sql': 'SELECT 1 AS fixed',
        'dest': fixOut.path,
        'format': 'csv',
        'overwrite': true,
      },
      <String, Object?>{
        'id': 'recheck',
        'name': 'Check again',
        'type': 'data_quality',
        'asset': customersKey,
        'rule_ids': <Object?>['emails-present'],
        'depends_on': <Object?>[
          <String, Object?>{'activity': 'note', 'condition': 'succeeded'},
        ],
      },
    ];
    await engine.savePipeline(jsonEncode(fix));
    final check = jsonDecode(await engine.createPipeline('Check customers')) as Map<String, Object?>;
    check['activities'] = <Object?>[
      <String, Object?>{'id': 'dq', 'name': 'Check', 'type': 'data_quality', 'asset': customersKey},
    ];
    await engine.savePipeline(jsonEncode(check));
    expect(await engine.validatePipeline(jsonEncode(check)), isEmpty);
    // The fix's Local DuckDB copy to a file outside the project is approved
    // before it is scheduled (security scan C3, C15).
    final toApprove = await engine.schedulerReviewPipeline(fix['id']! as String);
    expect(toApprove.map((RunReviewItemDto i) => i.activityId), <String>['note']);
    await engine.approvePipelineActivities(<String>[for (final i in toApprove) i.fingerprint]);
    final triggerId = await engine.schedulerSaveTrigger(
      name: 'Fix bad emails',
      definitionJson: ScheduleDraft(kind: ScheduleKind.qualityResult, qualityAsset: customersKey).toJson(),
      enabled: true,
      pipelineId: fix['id']! as String,
    );

    Future<PipelineRunDto> finished(String pipelineId) async {
      for (var i = 0; i < 600; i++) {
        final runs = await engine.pipelineRuns(pipelineId);
        if (runs.isNotEmpty && runs.first.status != 'running' && runs.first.status != 'queued') {
          return runs.first;
        }
        await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      }
      fail('the run of $pipelineId did not finish');
    }

    // Every rule of the table: the failure fails the activity, the warning does not.
    await engine.startPipelineRun(jsonEncode(check));
    final checked = await finished(check['id']! as String);
    expect(checked.status, 'failed', reason: checked.message);
    final attempt = (await engine.pipelineRunAttempts(checked.id)).single;
    expect(attempt.status, 'failed');
    expect(attempt.message, startsWith('1 of 3 data-quality rules did not pass: "Emails present" failed (quality run '));
    // The pipeline's check is recorded with the others, under the quality
    // run its message names. The trigger may already have run the fix (and
    // its re-check) by now, so the count is checked once the fix is done.
    final runId = int.parse(RegExp(r'quality run (\d+)').firstMatch(attempt.message)!.group(1)!);
    final latest = await engine.qualityHistory('emails-present');
    expect(
      latest.where((QualityResultDto r) => r.runId.toInt() == runId && r.status == 'failed'),
      hasLength(1),
      reason: 'the pipeline recorded its checks with the others',
    );

    // The trigger runs the fix; the fix's re-check is noted, not run.
    List<OccurrenceDto> events = <OccurrenceDto>[];
    for (var i = 0; i < 600; i++) {
      events = await engine.schedulerHistory(triggerId);
      if (events.length >= 2 && events.every((OccurrenceDto e) => e.decision == 'skipped' || (e.runStatus ?? 'running') != 'running')) {
        break;
      }
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
    }
    expect(events, hasLength(2), reason: events.map((OccurrenceDto e) => '${e.decision}: ${e.reason}').join('; '));
    final ran = events.singleWhere((OccurrenceDto e) => e.decision != 'skipped');
    final looped = events.singleWhere((OccurrenceDto e) => e.decision == 'skipped');
    expect(ran.reason, matches(RegExp(r'^quality run \d+ found rules that do not hold on customers$')));
    expect(ran.runStatus, 'failed', reason: ran.runMessage);
    expect(looped.reason, endsWith('it was checked by a run a data-quality trigger started, which does not start remediation again'));
    final fixed = await finished(fix['id']! as String);
    expect(fixed.startedBy, 'data quality: Fix bad emails');
    expect(fixOut.existsSync(), isTrue);
    expect((await engine.pipelineRuns(fix['id']! as String)).length, 1, reason: 'the fix did not start itself again');
    // The rule's history: the first check, the pipeline's, the fix's re-check.
    final all = await engine.qualityHistory('emails-present');
    expect(all, hasLength(3));
    expect(all.where((QualityResultDto r) => r.runId.toInt() == runId), hasLength(1));
    await engine.schedulerDeleteTrigger(triggerId);

    await scope.app.closeProject();
    await tester.pumpAndSettle();
    await engine.warehouseRetire('q_wh');
  });
}
