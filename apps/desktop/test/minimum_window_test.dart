// Every workspace fits the smallest window the app allows (800×560, set by
// the Linux runner and window_manager): a layout that overflows fails here.
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

void main() {
  for (final w in Workspace.values) {
    testWidgets('${w.name} fits an 800×560 window', (WidgetTester tester) async {
      tester.view.physicalSize = const Size(800, 560);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        HanduForgeApp(engine: FakeEngine(), checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()),
      );
      await tester.pumpAndSettle();
      AppScope.of(tester.element(find.byType(Shell))).app.setWorkspace(w);
      await settle(tester);
    });
  }
}
