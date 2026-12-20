import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

FakeEngine seeded() {
  final engine = FakeEngine();
  engine
    ..addAudit('connections', 'changed', 'Sales DB', detail: 'postgres; read-only off')
    ..addAudit('sql', 'ran data-changing statements', 'Sales DB', detail: 'DELETE', outcome: 'failed')
    ..addAudit('git', 'pushed', 'origin/main');
  for (var i = 0; i < 250; i++) {
    engine.addAudit('settings', 'changed network settings', '', detail: 'offline on #$i');
  }
  return engine;
}

Future<QueueDialogs> openAuditLog(WidgetTester tester, FakeEngine engine) async {
  tester.view.physicalSize = const Size(1600, 2600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final dialogs = QueueDialogs();
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs));
  await tester.pumpAndSettle();
  AppScope.of(tester.element(find.byType(Shell))).app.setWorkspace(Workspace.settings);
  await settle(tester);
  await tester.ensureVisible(find.byKey(const Key('settings.auditLog')));
  await tester.tap(find.byKey(const Key('settings.auditLog')));
  await settle(tester);
  return dialogs;
}

void main() {
  testWidgets('the audit log lists newest first, pages, filters and checks integrity', (WidgetTester tester) async {
    final engine = seeded();
    await openAuditLog(tester, engine);

    // Newest first: the last entry is at the top.
    expect(find.byKey(const ValueKey<String>('audit.entry.253')), findsOneWidget);
    expect(engine.calls.where((String c) => c.startsWith('auditList')).length, 1);

    // Scrolling to the end loads the next page (200 per page).
    await tester.drag(find.byType(ListView).last, const Offset(0, -20000));
    await settle(tester);
    expect(engine.calls, contains('auditList:::54'));

    // Filter by category.
    await tester.tap(find.byKey(const Key('audit.category')));
    await settle(tester);
    await tester.tap(find.text('Data-changing SQL').last);
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('audit.entry.2')), findsOneWidget);
    expect(find.text('DELETE'), findsOneWidget);
    expect(find.text('failed'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('audit.entry.1')), findsNothing);

    // Integrity check, intact and broken.
    await tester.tap(find.byKey(const Key('audit.verify')));
    await settle(tester);
    expect(find.text('All 253 entries are intact'), findsOneWidget);
    engine.auditBrokenAt = 7;
    await tester.tap(find.byKey(const Key('audit.verify')));
    await settle(tester);
    expect(find.textContaining('Entry 7 was changed'), findsOneWidget);
  });

  testWidgets('search narrows the list and the log is exported', (WidgetTester tester) async {
    final engine = seeded();
    final dialogs = await openAuditLog(tester, engine);
    await tester.enterText(find.byKey(const Key('audit.search')), 'pushed');
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('audit.entry.3')), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('audit.entry.253')), findsNothing);

    dialogs.saves.add('/tmp/does-not-exist-hds/audit.jsonl');
    await tester.tap(find.byKey(const Key('audit.export')));
    await settle(tester);
    expect(engine.calls, contains('auditExport:/tmp/does-not-exist-hds/audit.jsonl:false'));
    expect(find.textContaining('Exported 253 audit entries'), findsOneWidget);
  });
}
