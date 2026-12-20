import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

ValueKey<String> key(String k) => ValueKey<String>(k);

SaveConnectionRequest profile(String name, {PasswordAction action = PasswordAction.keep, String store = 'os'}) => SaveConnectionRequest(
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
  passwordAction: action,
  password: action == PasswordAction.save ? 'pw' : null,
  passwordStore: store,
);

Future<AppScope> pumpSettings(WidgetTester tester, FakeEngine engine) async {
  tester.view.physicalSize = const Size(1600, 2600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  scope.app.setWorkspace(Workspace.settings);
  await settle(tester);
  await tester.ensureVisible(find.byKey(key('bg-state')));
  await settle(tester);
  return scope;
}

String badge(WidgetTester tester) => tester.widget<StatusBadge>(find.byKey(key('bg-state'))).label;

bool pressable(WidgetTester tester, String k) {
  final w = tester.widget<ButtonStyleButton>(find.byKey(key(k)));
  return w.onPressed != null;
}

Future<void> tapAndConfirm(WidgetTester tester, String k, String confirm) async {
  await tester.ensureVisible(find.byKey(key(k)));
  await tester.tap(find.byKey(key(k)));
  await settle(tester);
  await tester.tap(find.widgetWithText(FilledButton, confirm).last);
  await settle(tester);
}

void main() {
  testWidgets('setting up the background runtime shows what the system reports, and the app defers to it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpSettings(tester, engine);
    expect(badge(tester), 'Not running');
    expect(find.text('Not set to start with the system'), findsOneWidget);
    expect(find.text('/opt/handu/hds-runtime'), findsOneWidget);
    expect(find.byKey(key('bg-remove')), findsNothing);
    expect(pressable(tester, 'bg-install'), isTrue);

    // Cancelling the confirmation changes nothing.
    await tester.tap(find.byKey(key('bg-install')));
    await settle(tester);
    expect(find.text('Start the background runtime with the system?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.runtimeRunning, isFalse);

    await tapAndConfirm(tester, 'bg-install', 'Start with the system');
    expect(engine.runtimeMode, 'at_login');
    expect(badge(tester), 'Running the schedules');
    expect(find.text('Starts when you log in'), findsOneWidget);
    expect(find.textContaining('pid 4242'), findsOneWidget);
    expect(find.byKey(key('bg-install')), findsNothing);
    expect(find.byKey(key('bg-remove')), findsOneWidget);

    // The Schedules page says who runs the schedules.
    await scope.scheduler.start();
    scope.app.setWorkspace(Workspace.scheduler);
    await settle(tester);
    expect(
      tester.widget<StatusBadge>(find.descendant(of: find.byKey(key('sch-banner')), matching: find.byType(StatusBadge))).label,
      'Background runtime runs the schedules',
    );
    expect(find.textContaining('The background runtime runs these schedules'), findsOneWidget);
    scope.app.setWorkspace(Workspace.settings);
    await settle(tester);
    await tester.ensureVisible(find.byKey(key('bg-state')));
    await settle(tester);

    // Stopping it: the start-up entry stays.
    await tester.ensureVisible(find.byKey(key('bg-stop')));
    await tester.tap(find.byKey(key('bg-stop')));
    await settle(tester);
    expect(badge(tester), 'Not running');
    expect(find.text('Starts when you log in'), findsOneWidget);

    await tapAndConfirm(tester, 'bg-remove', 'Remove');
    expect(engine.runtimeMode, 'not_installed');
    expect(find.text('Not set to start with the system'), findsOneWidget);
    expect(find.byKey(key('bg-install')), findsOneWidget);
    await scope.scheduler.stop();
  });

  testWidgets('connections are allowed one by one, and a file-vault password is called out', (WidgetTester tester) async {
    final engine = FakeEngine();
    final a = await engine.saveConnection(profile('Orders DB', action: PasswordAction.save));
    final b = await engine.saveConnection(profile('Finance DB', action: PasswordAction.save, store: 'file'));
    await pumpSettings(tester, engine);
    expect(find.text('Orders DB'), findsOneWidget);
    expect(find.textContaining('Password in the system vault'), findsOneWidget);
    expect(find.textContaining('runs without the app cannot use it'), findsOneWidget);

    await tester.ensureVisible(find.byKey(key('bg-allow-${a.id}')));
    await tester.tap(find.byKey(key('bg-allow-${a.id}')));
    await settle(tester);
    expect(engine.unattended, <String>{a.id});
    expect(tester.widget<HdsSwitch>(find.byKey(key('bg-allow-${a.id}'))).value, isTrue);
    expect(tester.widget<HdsSwitch>(find.byKey(key('bg-allow-${b.id}'))).value, isFalse);

    // The whole row toggles too.
    await tester.tap(find.text('Orders DB'));
    await settle(tester);
    expect(engine.unattended, isEmpty);
  });

  testWidgets('a build without the runtime program cannot install it', (WidgetTester tester) async {
    final engine = FakeEngine()..runtimeBinary = null;
    await pumpSettings(tester, engine);
    expect(find.text('Not included in this build'), findsOneWidget);
    expect(pressable(tester, 'bg-install'), isFalse);
  });

  testWidgets('a platform without the runtime says so', (WidgetTester tester) async {
    final engine = FakeEngine()..runtimeSupported = false;
    await pumpSettings(tester, engine);
    expect(find.byKey(key('bg-unsupported')), findsOneWidget);
    expect(find.text('Starting with the system is not available on this platform yet'), findsOneWidget);
    expect(pressable(tester, 'bg-install'), isFalse);
  });

  testWidgets('a failed install shows why and claims nothing', (WidgetTester tester) async {
    final engine = FakeEngine()..runtimeInstallError = 'systemctl --user enable --now hds-runtime.service failed: no bus';
    await pumpSettings(tester, engine);
    await tapAndConfirm(tester, 'bg-install', 'Start with the system');
    expect(find.byKey(key('bg-error')), findsOneWidget);
    expect(find.textContaining('no bus'), findsOneWidget);
    expect(badge(tester), 'Not running');
  });
}
