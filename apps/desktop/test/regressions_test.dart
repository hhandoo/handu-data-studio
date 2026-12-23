// Tests for fixes recorded as "Fixed (unverified)" in ISSUE_REGISTER.md: each
// test names its issue and fails when the fix is taken out.

import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/connections/connections_controller.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/explorer/explorer_controller.dart';
import 'package:handu_forge/src/explorer/explorer_tabs.dart';
import 'package:handu_forge/src/platform/file_dialogs.dart';
import 'package:handu_forge/src/shell/commands.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';

/// A [FakeEngine] whose slow calls wait for the test to answer them.
class GatedEngine extends FakeEngine {
  GatedEngine({super.rowCount});

  // ---- connections ----
  Completer<void>? connectGate;
  Completer<void>? healthGate;
  int connects = 0;
  int healthChecks = 0;
  bool fileVaultUnlocked = false;
  final List<String> passphraseChanges = <String>[];

  @override
  Future<ConnectResultDto> connect(String id, {String? password, bool savePassword = false, String passwordStore = 'os'}) async {
    connects++;
    await connectGate?.future;
    return super.connect(id, password: password, savePassword: savePassword, passwordStore: passwordStore);
  }

  @override
  Future<SessionStatusDto> checkConnection(String id) async {
    healthChecks++;
    await healthGate?.future;
    return super.checkConnection(id);
  }

  CredentialStatusDto get _fileVault => CredentialStatusDto(
    osVaultAvailable: false,
    osVaultName: 'Test Vault',
    fileVaultPath: '/data/credentials.vault.json',
    fileVaultExists: true,
    fileVaultUnlocked: fileVaultUnlocked,
    recommendedStore: 'file',
  );

  @override
  Future<CredentialStatusDto> credentialStatus() async => _fileVault;

  @override
  Future<CredentialStatusDto> changeCredentialFilePassphrase(String newPassphrase) async {
    passphraseChanges.add(newPassphrase);
    return _fileVault;
  }

  // ---- explorer ----
  /// Pending dataset pages, answered by [answerPage].
  final List<(Completer<PageDto>, int offset)> pages = <(Completer<PageDto>, int)>[];
  bool gatePages = false;
  final Map<String, Completer<SheetPageDto>> sheetPages = <String, Completer<SheetPageDto>>{};
  Completer<void>? datasetExportGate;
  int datasetCancels = 0;
  Object? closeError;

  @override
  Future<PageDto> datasetPage(int handle, int offset, int limit, List<SortDto> sort, List<FilterDto> filters, String? search) {
    if (!gatePages) {
      return super.datasetPage(handle, offset, limit, sort, filters, search);
    }
    final c = Completer<PageDto>();
    pages.add((c, offset));
    return c.future;
  }

  void answerPage(int index, int matchingRows) {
    final (c, offset) = pages[index];
    c.complete(
      PageDto(
        offset: offset,
        matchingRows: matchingRows,
        rows: const RowSetDto(columns: <ColumnDto>[], rows: <List<String?>>[]),
      ),
    );
  }

  @override
  Future<SheetPageDto> workbookPage(int handle, String sheet, int offset, int limit, bool firstRowIsHeader) {
    final c = Completer<SheetPageDto>();
    sheetPages[sheet] = c;
    return c.future;
  }

  @override
  Future<ExportResultDto> exportDataset(
    int handle, {
    required List<SortDto> sort,
    required List<FilterDto> filters,
    required String? search,
    required List<String> columns,
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) async {
    final gate = datasetExportGate;
    if (gate != null) {
      await gate.future;
      throw Exception('INTERRUPT Error: Interrupted!');
    }
    return super.exportDataset(
      handle,
      sort: sort,
      filters: filters,
      search: search,
      columns: columns,
      dest: dest,
      format: format,
      overwrite: overwrite,
      neutraliseFormulas: neutraliseFormulas,
    );
  }

  Completer<void>? sqlExportGate;

  @override
  Future<ExportResultDto> exportSql(
    int session,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) async {
    final gate = sqlExportGate;
    if (gate != null) {
      await gate.future;
      throw Exception('INTERRUPT Error: Interrupted!');
    }
    return super.exportSql(session, sql, dest: dest, format: format, overwrite: overwrite, neutraliseFormulas: neutraliseFormulas);
  }

  @override
  Future<void> cancelSql(int session) async {
    await super.cancelSql(session);
    sqlExportGate?.complete();
  }

  @override
  Future<void> cancelDatasetWork(int handle) async {
    datasetCancels++;
    datasetExportGate?.complete();
  }

  @override
  Future<void> closeDataset(int handle) async {
    await super.closeDataset(handle);
    if (closeError != null) {
      throw closeError!;
    }
  }
}

SheetPageDto sheetPage(String sheet, String header) => SheetPageDto(
  sheet: sheet,
  totalRows: 1,
  totalColumns: 1,
  headers: <String>[header],
  inferredTypes: const <String>['VARCHAR'],
  offset: 0,
  rows: const <List<String?>>[
    <String?>['x'],
  ],
  formulaRows: Uint32List(0),
  formulaCols: Uint32List(0),
  formulaTexts: const <String>[],
  errorCells: 0,
);

/// Answers the save dialog with [save] and holds the open dialog until
/// [openAnswer] completes.
class GatedDialogs extends FileDialogs {
  GatedDialogs({this.save});

  String? save;
  Completer<String?>? openAnswer;

  @override
  Future<String?> saveLocation({required String suggestedName, required String label, required List<String> extensions}) async => save;

  @override
  Future<String?> openLocation({required String label, List<String> extensions = const <String>[]}) {
    final c = openAnswer = Completer<String?>();
    return c.future;
  }
}

Future<AppScope> pumpApp(WidgetTester tester, FakeEngine engine, {FileDialogs dialogs = const FileDialogs()}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs));
  await tester.pumpAndSettle();
  return AppScope.of(tester.element(find.byType(Shell)));
}

Future<void> pressPrimary(WidgetTester tester, LogicalKeyboardKey key) async {
  await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
  await tester.sendKeyEvent(key);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
  await tester.pumpAndSettle();
}

SaveConnectionRequest pgRequest(String name, {String? password}) => SaveConnectionRequest(
  name: name,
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
  tags: const <String>[],
  description: '',
  passwordAction: password == null ? PasswordAction.keep : PasswordAction.save,
  password: password,
  passwordStore: 'os',
);

void main() {
  group('Connections', () {
    testWidgets('HDS-006: a new master passphrase must be typed twice; a mismatch changes nothing', (WidgetTester tester) async {
      final engine = GatedEngine()..fileVaultUnlocked = true;
      final scope = await pumpApp(tester, engine);
      scope.app.setWorkspace(Workspace.connections);
      await tester.pumpAndSettle();

      Future<void> changeTo(String first, String second) async {
        await tester.tap(find.byTooltip('Credential storage'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Change passphrase…'));
        await tester.pumpAndSettle();
        expect(find.text('New master passphrase'), findsOneWidget);
        await tester.enterText(find.byType(TextField).last, first);
        await tester.tap(find.widgetWithText(FilledButton, 'Change'));
        await tester.pumpAndSettle();
        expect(find.text('Repeat the passphrase'), findsOneWidget, reason: 'a second entry is asked for');
        await tester.enterText(find.byType(TextField).last, second);
        await tester.tap(find.widgetWithText(FilledButton, 'Change'));
        await tester.pumpAndSettle();
      }

      await changeTo('correct horse', 'correct hrose');
      expect(engine.passphraseChanges, isEmpty, reason: 'a typo must not re-encrypt the file');
      expect(scope.app.notifications.records.first.notice.message, 'The passphrases do not match.');

      await changeTo('correct horse', 'correct horse');
      expect(engine.passphraseChanges, <String>['correct horse']);
    });

    testWidgets('HDS-011: the connection editor disposes its text controllers', (WidgetTester tester) async {
      final created = <TextEditingController>{};
      final disposed = <TextEditingController>{};
      void track(ObjectEvent e) {
        final o = e.object;
        if (o is TextEditingController) {
          (e is ObjectCreated ? created : disposed).add(o);
        }
      }

      final scope = await pumpApp(tester, FakeEngine());
      scope.app.setWorkspace(Workspace.connections);
      await tester.pumpAndSettle();
      FlutterMemoryAllocations.instance.addListener(track);
      addTearDown(() => FlutterMemoryAllocations.instance.removeListener(track));

      await tester.tap(find.text('New Connection'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('editor.password')), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();

      expect(created.length, greaterThanOrEqualTo(5), reason: 'the editor shows its fields');
      expect(created.difference(disposed), isEmpty, reason: 'every controller the editor made is disposed');
    });

    testWidgets('HDS-013: a file chosen after the editor closed is ignored without an error', (WidgetTester tester) async {
      final dialogs = GatedDialogs();
      final scope = await pumpApp(tester, FakeEngine(), dialogs: dialogs);
      scope.app.setWorkspace(Workspace.connections);
      await tester.pumpAndSettle();
      await tester.tap(find.text('New Connection'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.byIcon(Icons.folder_open).first);
      await tester.tap(find.byIcon(Icons.folder_open).first);
      await tester.pump();
      expect(dialogs.openAnswer, isNotNull, reason: 'the file picker is open');

      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      dialogs.openAnswer!.complete('/certs/ca.pem');
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });

    testWidgets('HDS-018: selecting a row notifies listeners, so the details panel follows', (WidgetTester tester) async {
      final engine = FakeEngine();
      final app = AppController(engine);
      final ctl = ConnectionsController(engine, app, healthInterval: null);
      addTearDown(ctl.dispose);
      var notified = 0;
      ctl.addListener(() => notified++);

      ctl.selectKey('c:1');
      expect((ctl.selectedKey, notified), ('c:1', 1));
      ctl.selectKey('c:1');
      expect(notified, 1, reason: 'the same row again changes nothing');

      // Through the page: a saved connection is selected and shown at once.
      final scope = await pumpApp(tester, engine);
      scope.app.setWorkspace(Workspace.connections);
      await tester.pumpAndSettle();
      await tester.tap(find.text('New Connection'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('editor.name')), 'Orders DB');
      await tester.enterText(find.byKey(const Key('editor.host')), 'db.local');
      await tester.tap(find.byKey(const Key('editor.save')));
      await tester.pumpAndSettle();
      final saved = engine.profiles.values.single;
      expect(scope.connections.selectedKey, 'c:${saved.id}');
    });

    testWidgets('HDS-024: a double Connect opens one session; a slow health check is not overlapped', (WidgetTester tester) async {
      final engine = GatedEngine();
      final app = AppController(engine);
      final ctl = ConnectionsController(engine, app, healthInterval: const Duration(seconds: 1));
      addTearDown(ctl.dispose);
      final profile = await ctl.save(pgRequest('Prod', password: 'secret'));
      final id = profile!.id;

      engine.connectGate = Completer<void>();
      final first = ctl.connect(id);
      final second = ctl.connect(id);
      engine.connectGate!.complete();
      final results = await Future.wait(<Future<ConnectResultDto>>[first, second]);
      expect(results.map((ConnectResultDto r) => r.status), everyElement(ConnectStatus.connected));
      expect(engine.connects, 1, reason: 'the second click shares the first attempt');

      engine.healthGate = Completer<void>();
      await tester.pump(const Duration(seconds: 1));
      expect(engine.healthChecks, 1);
      await tester.pump(const Duration(seconds: 3));
      expect(engine.healthChecks, 1, reason: 'ticks while a check runs are skipped');
      engine.healthGate!.complete();
      await tester.pump();
      engine.healthGate = null;
      await tester.pump(const Duration(seconds: 1));
      expect(engine.healthChecks, 2);
      await ctl.disconnect(id);
    });
  });

  group('Data Explorer', () {
    testWidgets('HDS-008: a slow answer for an earlier sheet does not replace the sheet chosen later', (WidgetTester tester) async {
      final engine = GatedEngine();
      final tab = SheetTab(
        id: 't',
        title: 'book.xlsx',
        engine: engine,
        filePath: '/data/book.xlsx',
        workbook: const WorkbookOpened(handle: 3, sheets: <String>['Jan', 'Feb']),
      );
      addTearDown(tab.dispose);
      final jan = tab.selectSheet('Jan');
      final feb = tab.selectSheet('Feb');
      engine.sheetPages['Feb']!.complete(sheetPage('Feb', 'february'));
      await feb;
      engine.sheetPages['Jan']!.complete(sheetPage('Jan', 'january'));
      await jan;
      expect(tab.activeSheet, 'Feb');
      expect(tab.firstPage!.sheet, 'Feb');
      expect(tab.source!.columns.single.name, 'february');
      expect(tab.loading, isFalse);
    });

    testWidgets('HDS-015: a page answered for an earlier filter does not overwrite the row count', (WidgetTester tester) async {
      final engine = GatedEngine()..gatePages = true;
      final app = AppController(engine);
      final explorer = ExplorerController(engine, app);
      addTearDown(explorer.dispose);
      await explorer.openFile('/data/people.csv');
      final tab = explorer.activeTab! as DatasetTab;
      tab.source.rowAt(0); // asks for the first page (unfiltered)
      expect(engine.pages, hasLength(1));

      tab.addFilter(const FilterDto(column: 'id', op: FilterOperator.equals, value: '7'));
      expect(tab.matchingRows, -1, reason: 'unknown until the new query answers');
      tab.source.rowAt(0);
      expect(engine.pages, hasLength(2));

      engine.answerPage(1, 1); // the filtered query
      await tester.pump();
      expect(tab.matchingRows, 1);
      engine.answerPage(0, 1000); // the stale unfiltered page, late
      await tester.pump();
      expect(tab.matchingRows, 1);
    });

    testWidgets('HDS-016: disposing the explorer closes and disposes every tab, even when a close fails', (WidgetTester tester) async {
      final engine = GatedEngine()..closeError = Exception('already gone');
      final app = AppController(engine);
      final explorer = ExplorerController(engine, app);
      await explorer.openFile('/data/people.csv');
      final tab = explorer.activeTab! as DatasetTab;
      final console = explorer.openSqlConsole();

      explorer.dispose();
      await tester.pump();
      expect(engine.calls, contains('closeDataset:1'));
      expect(engine.calls, contains('closeSqlSession:${console.session}'));
      expect(tab.isClosed && console.isClosed, isTrue);
      // A disposed ChangeNotifier refuses listeners (debug builds).
      expect(() => tab.addListener(() {}), throwsFlutterError);
      expect(() => console.addListener(() {}), throwsFlutterError);
      expect(tester.takeException(), isNull);
    });

    testWidgets('HDS-017: the database filter box keeps its text across tab switches', (WidgetTester tester) async {
      final engine = FakeEngine();
      final scope = await pumpApp(tester, engine);
      scope.app.setWorkspace(Workspace.explorer);
      await scope.explorer.openFile('/data/shop.db');
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const ValueKey<String>('database-filter')), 'big');
      await tester.pumpAndSettle();
      expect(find.text('customers'), findsNothing);
      expect(find.text('big_customers'), findsOneWidget);

      await scope.explorer.openFile('/data/people.csv');
      await tester.pumpAndSettle();
      scope.explorer.activate(0);
      await tester.pumpAndSettle();
      final box = tester.widget<TextField>(find.byKey(const ValueKey<String>('database-filter')));
      expect(box.controller!.text, 'big', reason: 'the box shows the filter that hides objects');
      expect(find.text('customers'), findsNothing);
    });

    testWidgets('HDS-020: a running export can be cancelled and the user is told nothing was written', (WidgetTester tester) async {
      final engine = GatedEngine();
      final dialogs = GatedDialogs(save: '/out/people.csv');
      final scope = await pumpApp(tester, engine, dialogs: dialogs);
      scope.app.setWorkspace(Workspace.explorer);
      await scope.explorer.openFile('/data/people.csv');
      await tester.pumpAndSettle();

      engine.datasetExportGate = Completer<void>();
      await tester.tap(find.byTooltip('Export rows'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Export as CSV…'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 100));
      expect(find.byTooltip('Cancel export'), findsOneWidget);
      await tester.tap(find.byTooltip('Cancel export'));
      await tester.pumpAndSettle();
      expect(engine.datasetCancels, 1, reason: "the dataset's work is interrupted");
      expect(scope.app.notifications.records.first.notice.message, 'Export cancelled. Nothing was written to /out/people.csv.');
      expect(find.byTooltip('Cancel export'), findsNothing);
      expect(engine.written, isEmpty);

      // The console's export interrupts its session.
      final console = scope.explorer.openSqlConsole(initialSql: 'SELECT 1');
      await tester.pumpAndSettle();
      await console.run();
      await tester.pumpAndSettle();
      engine.sqlExportGate = Completer<void>();
      final pending = console.export('/out/q.csv', ExportFormatDto.csv, overwrite: false);
      await tester.pump();
      expect(console.exporting, isTrue);
      await console.cancelExport();
      expect(engine.calls.last, 'cancelSql:${console.session}');
      await expectLater(pending, throwsA(isA<ExportCancelled>()));
      expect(console.exporting, isFalse);
    });
  });

  group('Shell', () {
    testWidgets('HDS-010: Ctrl+W closes an Explorer tab only while the Explorer is shown', (WidgetTester tester) async {
      final engine = FakeEngine();
      final scope = await pumpApp(tester, engine);
      scope.app.setWorkspace(Workspace.explorer);
      await scope.explorer.openFile('/data/people.csv');
      await tester.pumpAndSettle();
      expect(scope.explorer.tabs, hasLength(1));

      for (final w in <Workspace>[Workspace.connections, Workspace.settings, Workspace.home]) {
        scope.app.setWorkspace(w);
        await tester.pumpAndSettle();
        await pressPrimary(tester, LogicalKeyboardKey.keyW);
        expect(scope.explorer.tabs, hasLength(1), reason: 'not closed from $w');
      }
      scope.app.setWorkspace(Workspace.explorer);
      await tester.pumpAndSettle();
      await pressPrimary(tester, LogicalKeyboardKey.keyW);
      expect(scope.explorer.tabs, isEmpty);
    });

    testWidgets('HDS-025: the macOS menu bar has a Network menu with Offline Mode', (WidgetTester tester) async {
      var toggled = 0;
      final menus = platformMenus(<AppCommand>[
        AppCommand(id: 'net.offline', category: 'Network', label: 'Enable Offline Mode', run: () => toggled++),
        AppCommand(id: 'help.about', category: 'Help', label: 'About handuFORGE', run: () {}),
      ]);
      final network = menus.whereType<PlatformMenu>().singleWhere((PlatformMenu m) => m.label == 'Network');
      final item = network.menus.cast<PlatformMenuItem>().single;
      expect(item.label, 'Enable Offline Mode');
      item.onSelected!();
      expect(toggled, 1);

      // The shell's own commands put Offline Mode in that category.
      final scope = await pumpApp(tester, FakeEngine());
      await pressPrimary(tester, LogicalKeyboardKey.keyK);
      await tester.enterText(find.byType(TextField).last, 'Offline');
      await tester.pumpAndSettle();
      expect(find.textContaining('Enable Offline Mode'), findsOneWidget);
      expect(find.textContaining('Network'), findsWidgets);
      expect(scope.app.network.offlineMode, isFalse);
    });
  });
}
