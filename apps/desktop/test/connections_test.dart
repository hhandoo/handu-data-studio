import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/connections/connections_controller.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';

Future<AppScope> pumpConnections(WidgetTester tester, FakeEngine engine) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  scope.app.setWorkspace(Workspace.connections);
  await tester.pumpAndSettle();
  return scope;
}

SaveConnectionRequest request(String name, {String? password, String? folderId}) => SaveConnectionRequest(
  name: name,
  folderId: folderId,
  settings: const ConnectionSettingsDto(
    driver: 'postgres',
    host: 'db.local',
    port: 5432,
    database: 'app',
    username: 'u',
    filePath: '',
    tlsMode: TlsModeDto.prefer,
    caCertPath: '',
    clientCertPath: '',
    clientKeyPath: '',
    readOnly: false,
    connectTimeoutSecs: 15,
    queryTimeoutSecs: 0,
  ),
  favorite: false,
  tags: const <String>['prod'],
  description: '',
  passwordAction: password == null ? PasswordAction.keep : PasswordAction.save,
  password: password,
  passwordStore: 'os',
);

/// Tree rows also react to double taps, so a single tap is only decided
/// after the double-tap timeout.
Future<void> tapAndWait(WidgetTester tester, Finder f) async {
  await tester.tap(f);
  await tester.pump(const Duration(milliseconds: 500));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('empty workspace offers to create a connection', (WidgetTester tester) async {
    await pumpConnections(tester, FakeEngine());
    expect(find.text('No connections yet'), findsOneWidget);
    expect(find.text('New Connection'), findsOneWidget);
  });

  testWidgets('editor tests and saves a connection with a vault password', (WidgetTester tester) async {
    final engine = FakeEngine();
    await pumpConnections(tester, engine);
    await tester.tap(find.text('New Connection'));
    await tester.pumpAndSettle();
    expect(find.text('New Connection'), findsWidgets);
    await tester.enterText(find.byKey(const Key('editor.name')), 'Orders DB');
    await tester.enterText(find.byKey(const Key('editor.host')), 'db.local');
    await tester.enterText(find.byKey(const Key('editor.password')), 'wrong');
    await tester.tap(find.byKey(const Key('editor.test')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Connection failed (auth)'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('editor.password')), 'secret');
    await tester.tap(find.byKey(const Key('editor.test')));
    await tester.pumpAndSettle();
    expect(find.textContaining('PostgreSQL 16 (fake)'), findsOneWidget);

    await tester.tap(find.text('Save password'));
    await tester.pump();
    await tester.tap(find.byKey(const Key('editor.save')));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('saveConnection:Orders DB:save'));
    expect(engine.savedPasswords.values.single, 'secret');
    expect(find.text('Orders DB'), findsWidgets);
  });

  testWidgets('connect prompts for a password and the navigator adapts to capabilities', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    await engine.saveConnection(request('Prod'));
    await scope.connections.load();
    await tester.pumpAndSettle();

    await tapAndWait(tester, find.text('Prod'));
    await tester.tap(find.byKey(const Key('conn.connect')));
    await tester.pumpAndSettle();
    expect(find.text('Password for Prod'), findsOneWidget);
    await tester.enterText(find.byType(TextField).last, 'secret');
    await tester.tap(find.text('Connect').last);
    await tester.pumpAndSettle();
    expect(engine.open, contains('conn-0'));
    expect(find.textContaining('Connected · PostgreSQL 16'), findsOneWidget);

    // Databases → schema → groups → objects.
    expect(find.text('postgres'), findsOneWidget);
    await tapAndWait(tester, find.byIcon(Icons.chevron_right).first);
    expect(find.text('public'), findsOneWidget);
    await tapAndWait(tester, find.byIcon(Icons.chevron_right).first);
    expect(find.text('Tables'), findsOneWidget);
    expect(find.text('Views'), findsOneWidget);
    expect(find.text('Functions'), findsOneWidget);
    await tapAndWait(tester, find.byIcon(Icons.chevron_right).first);

    await tapAndWait(tester, find.text('users'));
    expect(engine.calls, contains('describe:app.public.users'));
    expect(engine.calls, contains('preview:users:${ConnectionsController.previewLimit}'));
    expect(find.text('ada@example.com'), findsOneWidget);
    await tester.tap(find.text('Columns (2)'));
    await tester.pumpAndSettle();
    expect(find.text('email'), findsOneWidget);
    expect(find.text('PK'), findsOneWidget);
  });

  testWidgets('deleting a connection asks for confirmation', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    await engine.saveConnection(request('Keep me', password: 'secret'));
    await scope.connections.load();
    await tester.pumpAndSettle();
    await tapAndWait(tester, find.text('Keep me'));

    await tester.tap(find.byTooltip('Delete'));
    await tester.pumpAndSettle();
    expect(find.text('Delete connection?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.profiles, hasLength(1));

    await tester.tap(find.byTooltip('Delete'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(engine.profiles, isEmpty);
    expect(engine.savedPasswords, isEmpty);
  });

  testWidgets('folders nest, filter by tag and favorites', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    final ctl = scope.connections;
    await ctl.createFolder('Production', null);
    final folderId = engine.connFolders.single.id;
    await engine.saveConnection(request('In folder', folderId: folderId));
    await engine.saveConnection(request('Loose'));
    await ctl.load();
    await tester.pumpAndSettle();
    expect(find.text('Production'), findsWidgets);
    expect(find.text('In folder'), findsNothing, reason: 'folder collapsed');
    await tapAndWait(tester, find.byIcon(Icons.chevron_right).first);
    expect(find.text('In folder'), findsOneWidget);

    ctl.setFilter('loose');
    await tester.pumpAndSettle();
    expect(find.text('Loose'), findsOneWidget);
    expect(ctl.rows().map((TreeRow r) => r.label), <String>['Loose']);

    ctl.setFilter('');
    final inFolder = ctl.connections.firstWhere((ConnectionProfileDto c) => c.name == 'In folder');
    await ctl.toggleFavorite(inFolder);
    ctl.setFavoritesOnly(true);
    await tester.pumpAndSettle();
    expect(find.text('In folder'), findsOneWidget);
    expect(find.text('Loose'), findsNothing);

    // Deleting the folder keeps its connection.
    await ctl.deleteFolder(folderId);
    expect(engine.profiles[inFolder.id]!.folderId, isNull);
  });

  testWidgets('duplicate and disconnect go through the engine', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    final ctl = scope.connections;
    await engine.saveConnection(request('Main', password: 'secret'));
    await ctl.load();
    final r = await ctl.connect('conn-0');
    expect(r.status, ConnectStatus.connected);
    await tester.pumpAndSettle();
    expect(find.text('1 connection(s) open'), findsOneWidget);
    await ctl.duplicate('conn-0');
    expect(engine.profiles.values.map((ConnectionProfileDto p) => p.name), contains('Main (copy)'));
    await ctl.disconnect('conn-0');
    await tester.pumpAndSettle();
    expect(engine.calls, contains('disconnect:conn-0'));
    expect(find.text('1 connection(s) open'), findsNothing);
  });
}
