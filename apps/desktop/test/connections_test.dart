import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/connections/connections_controller.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/platform/file_dialogs.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';

/// Open dialog stand-in that always picks [path].
class PickDialogs extends FileDialogs {
  const PickDialogs(this.path);

  final String path;

  @override
  Future<String?> openLocation({required String label, List<String> extensions = const <String>[]}) async => path;
}

Future<AppScope> pumpConnections(WidgetTester tester, FakeEngine engine, {FileDialogs dialogs = const FileDialogs()}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs));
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

/// [text] inside the connection tree (the overview pane lists names too).
Finder inTree(String text) => find.descendant(of: find.byKey(const Key('conn.tree')), matching: find.text(text));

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

  testWidgets('servers are verified by default and a changed host needs the password typed', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);

    // New connections check the certificate; weaker modes are flagged.
    await tester.tap(find.text('New Connection'));
    await tester.pumpAndSettle();
    expect(find.text('Verify full (certificate and host name)'), findsOneWidget);
    expect(find.byKey(const Key('editor.tlsWarning')), findsNothing);
    await tester.enterText(find.byKey(const Key('editor.host')), 'db.example.com');
    await tester.ensureVisible(find.text('Verify full (certificate and host name)'));
    await tester.tap(find.text('Verify full (certificate and host name)'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Require (encrypt, no verification)').last);
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('editor.tlsWarning')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('editor.host')), 'localhost');
    await tester.pump();
    expect(find.byKey(const Key('editor.tlsWarning')), findsNothing, reason: 'this computer');
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    // A saved password is tested only against the server it was saved for.
    await engine.saveConnection(request('Prod', password: 'secret'));
    await scope.connections.load();
    await tester.pumpAndSettle();
    await tapAndWait(tester, inTree('Prod'));
    await tester.tap(find.byTooltip('Edit'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('editor.test')));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('testConnection:db.local:saved'));
    await tester.enterText(find.byKey(const Key('editor.host')), 'attacker.example');
    await tester.tap(find.byKey(const Key('editor.test')));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('testConnection:attacker.example'));
    expect(engine.calls, isNot(contains('testConnection:attacker.example:saved')));
    expect(find.textContaining('Connection failed (auth)'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    // Saving changed settings closes the open session.
    await tester.tap(find.byKey(const Key('conn.connect')));
    await tester.pumpAndSettle();
    expect(engine.open, contains('conn-0'));
    final p = scope.connections.profile('conn-0')!.settings!;
    final ro = ConnectionSettingsDto(
      driver: p.driver,
      host: p.host,
      port: p.port,
      database: p.database,
      username: p.username,
      filePath: p.filePath,
      tlsMode: p.tlsMode,
      caCertPath: p.caCertPath,
      clientCertPath: p.clientCertPath,
      clientKeyPath: p.clientKeyPath,
      readOnly: true,
      connectTimeoutSecs: p.connectTimeoutSecs,
      queryTimeoutSecs: p.queryTimeoutSecs,
    );
    await scope.connections.save(
      SaveConnectionRequest(
        id: 'conn-0',
        name: 'Prod',
        settings: ro,
        favorite: false,
        tags: const <String>[],
        description: '',
        passwordAction: PasswordAction.keep,
        passwordStore: 'os',
      ),
    );
    await tester.pumpAndSettle();
    expect(engine.open, isNot(contains('conn-0')));
    expect(scope.connections.isConnected('conn-0'), isFalse);
  });

  testWidgets('connect prompts for a password and the navigator adapts to capabilities', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    await engine.saveConnection(request('Prod'));
    await scope.connections.load();
    await tester.pumpAndSettle();

    await tapAndWait(tester, inTree('Prod'));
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
    await tapAndWait(tester, inTree('Keep me'));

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
    expect(inTree('In folder'), findsOneWidget, reason: 'folders start expanded');
    await tapAndWait(tester, find.byIcon(Icons.expand_more).first);
    expect(inTree('In folder'), findsNothing, reason: 'folder collapsed');
    await ctl.load();
    await tester.pumpAndSettle();
    expect(inTree('In folder'), findsNothing, reason: 'a collapsed folder stays collapsed on reload');
    await tapAndWait(tester, find.byIcon(Icons.chevron_right).first);
    expect(inTree('In folder'), findsOneWidget);

    ctl.setFilter('loose');
    await tester.pumpAndSettle();
    expect(inTree('Loose'), findsOneWidget);
    expect(ctl.rows().map((TreeRow r) => r.label), <String>['Loose']);

    ctl.setFilter('');
    final inFolder = ctl.connections.firstWhere((ConnectionProfileDto c) => c.name == 'In folder');
    await ctl.toggleFavorite(inFolder);
    ctl.setFavoritesOnly(true);
    await tester.pumpAndSettle();
    expect(inTree('In folder'), findsOneWidget);
    expect(inTree('Loose'), findsNothing);

    // Deleting the folder keeps its connection.
    await ctl.deleteFolder(folderId);
    expect(engine.profiles[inFolder.id]!.folderId, isNull);
  });

  testWidgets('the overview lists every connection and a row opens it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpConnections(tester, engine);
    await engine.saveConnection(request('Warehouse', password: 'secret'));
    await engine.saveConnection(request('Staging'));
    await scope.connections.load();
    await tester.pumpAndSettle();
    expect(find.text('All connections'), findsOneWidget);
    expect(find.text('Saved'), findsOneWidget);
    expect(find.text('db.local:5432/app'), findsNWidgets(2));
    expect(find.text('Not connected'), findsNWidgets(2));
    await scope.connections.connect('conn-0');
    await tester.pumpAndSettle();
    expect(find.text('Connected'), findsOneWidget);
    // Clicking a row in the overview selects that connection.
    await tester.tap(find.descendant(of: find.byType(InkWell), matching: find.text('Staging')).last);
    await tester.pumpAndSettle();
    expect(scope.connections.selectedKey, 'c:conn-1');
    expect(find.text('Properties'), findsOneWidget);
    expect(find.text('All connections'), findsNothing);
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

  ConnectionsFileEntryDto entry(String name, String host, TlsModeDto tls) =>
      ConnectionsFileEntryDto(name: name, driver: 'postgres', host: host, port: 5432, filePath: '', tlsMode: tls, readOnly: false);

  Future<void> enterPassphrase(WidgetTester tester) async {
    expect(find.text('Encrypted passwords'), findsOneWidget);
    await tester.enterText(find.byType(TextField).last, 'export-pass');
    await tester.tap(find.widgetWithText(FilledButton, 'Import'));
    await tester.pumpAndSettle();
  }

  testWidgets('an import shows where each connection goes before asking for the passphrase', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..connectionsFileSummary = ConnectionsFileSummaryDto(
        connections: 2,
        folders: 0,
        hasPasswords: true,
        passwordsBound: true,
        entries: <ConnectionsFileEntryDto>[entry('Prod', 'db.prod', TlsModeDto.verifyFull), entry('Old', 'db.old', TlsModeDto.disable)],
      );
    await pumpConnections(tester, engine, dialogs: const PickDialogs('/in/connections.json'));
    await tester.tap(find.byTooltip('Import connections'));
    await tester.pumpAndSettle();

    expect(find.text('Import connections?'), findsOneWidget);
    final prod = tester.widget<Text>(find.byKey(const ValueKey<String>('import.entry.Prod')));
    expect(prod.textSpan!.toPlainText(), contains('db.prod:5432'));
    expect(prod.textSpan!.toPlainText(), isNot(contains('TLS')));
    final old = tester.widget<Text>(find.byKey(const ValueKey<String>('import.entry.Old')));
    expect(old.textSpan!.toPlainText(), contains('db.old:5432'));
    expect(old.textSpan!.toPlainText(), contains('not encrypted'));
    expect(find.byKey(const Key('import.unboundWarning')), findsNothing, reason: 'the passwords are bound');

    await tester.tap(find.byKey(const Key('import.confirm')));
    await tester.pumpAndSettle();
    await enterPassphrase(tester);
    expect(engine.connectionImports, <(String?, bool)>[('export-pass', false)]);
  });

  testWidgets('passwords of an older export are imported only when the user confirms them', (WidgetTester tester) async {
    final engine = FakeEngine()
      ..connectionsFileSummary = ConnectionsFileSummaryDto(
        connections: 1,
        folders: 0,
        hasPasswords: true,
        passwordsBound: false,
        entries: <ConnectionsFileEntryDto>[entry('Prod', 'db.prod', TlsModeDto.verifyFull)],
      );
    final scope = await pumpConnections(tester, engine, dialogs: const PickDialogs('/in/old.json'));

    // By default the connections import without their passwords, and no
    // passphrase is asked for.
    await tester.tap(find.byTooltip('Import connections'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('import.unboundWarning')), findsOneWidget);
    expect(find.text('Import without passwords'), findsOneWidget);
    await tester.tap(find.byKey(const Key('import.confirm')));
    await tester.pumpAndSettle();
    expect(find.text('Encrypted passwords'), findsNothing);
    expect(engine.connectionImports, <(String?, bool)>[(null, false)]);
    expect(scope.app.notifications.records.first.notice.message, contains('0 password(s)'));

    // Confirmed: the passphrase is asked for and the engine told.
    await tester.tap(find.byTooltip('Import connections'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('import.acceptUnbound')));
    await tester.pumpAndSettle();
    expect(find.text('Continue'), findsOneWidget);
    await tester.tap(find.byKey(const Key('import.confirm')));
    await tester.pumpAndSettle();
    await enterPassphrase(tester);
    expect(engine.connectionImports.last, ('export-pass', true));
    expect(scope.app.notifications.records.first.notice.message, contains('1 password(s)'));

    // Cancelling the review imports nothing.
    await tester.tap(find.byTooltip('Import connections'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.connectionImports, hasLength(2));
  });
}
