// The Settings section index (ADR-0058).
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

ValueKey<String> key(String k) => ValueKey<String>(k);

Future<void> openSettings(WidgetTester tester, Size size) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    HanduForgeApp(engine: FakeEngine(), checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()),
  );
  await tester.pumpAndSettle();
  AppScope.of(tester.element(find.byType(Shell))).app.setWorkspace(Workspace.settings);
  await settle(tester);
}

bool selected(WidgetTester tester, String id) {
  final semantics = tester.widget<Semantics>(
    find.ancestor(of: find.byKey(key('settings-index-$id')), matching: find.byType(Semantics)).first,
  );
  return semantics.properties.selected ?? false;
}

void main() {
  testWidgets('a wide window shows the section index; choosing a section scrolls to it and marks it', (WidgetTester tester) async {
    await openSettings(tester, const Size(1440, 900));
    expect(find.byKey(key('settings-index')), findsOneWidget);
    for (final label in <String>[
      'Appearance',
      'Privacy & network',
      'Background runtime',
      'Updates',
      'Audit log',
      'About & data locations',
    ]) {
      expect(find.descendant(of: find.byKey(key('settings-index')), matching: find.text(label)), findsOneWidget);
    }
    expect(selected(tester, 'appearance'), isTrue);

    await tester.tap(find.byKey(key('settings-index-about')));
    await settle(tester);
    expect(selected(tester, 'about'), isTrue);
    expect(selected(tester, 'appearance'), isFalse);
    final list = tester.getRect(find.byKey(key('settings-sections')));
    final about = tester.getRect(find.text('About & data locations').last);
    expect(list.contains(about.center), isTrue, reason: 'the About section is scrolled into view');

    // Scrolling back to the top marks the first section again.
    await tester.drag(find.byKey(key('settings-sections')), const Offset(0, 20000));
    await settle(tester);
    expect(selected(tester, 'appearance'), isTrue);
  });

  testWidgets('a narrow window shows the sections without the index', (WidgetTester tester) async {
    await openSettings(tester, const Size(800, 600));
    expect(find.byKey(key('settings-index')), findsNothing);
    expect(find.byKey(key('settings-sections')), findsOneWidget);
    expect(find.text('Appearance'), findsWidgets);
  });
}
