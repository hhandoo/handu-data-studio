// Golden images of whole workspaces in the light and dark themes, rendered
// against the fake engine so they need no files, databases or network.
//
// Text rendering differs between operating systems, so the reference images
// are generated and compared on Linux only. Regenerate them after an
// intended visual change with:
//   flutter test --update-goldens test/golden_test.dart

import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'golden_fonts.dart';

Future<AppScope> _pump(WidgetTester tester, String theme) async {
  tester.view.physicalSize = const Size(1440, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final engine = FakeEngine()..theme = theme;
  await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  await scope.app.createProject('/home/projects', 'Demo');
  await tester.pumpAndSettle();
  // Let the "Created project" toast time out.
  await tester.pump(const Duration(seconds: 10));
  await tester.pumpAndSettle();
  // Decode the title bar's logo for real, so it is in the picture.
  await tester.runAsync(() async {
    for (final e in find.byType(Image).evaluate()) {
      await precacheImage((e.widget as Image).image, e);
    }
  });
  await tester.pumpAndSettle();
  return scope;
}

void main() {
  final linux = Platform.isLinux;

  setUpAll(() async {
    if (linux) {
      await loadGoldenFonts('../../packages/design_system/fonts');
    }
  });

  testWidgets('splash screen while the engine starts', (WidgetTester tester) async {
    tester.view.physicalSize = const Size(1100, 700);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final engine = _StartingEngine();
    await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
    await tester.pump(const Duration(seconds: 1));
    await tester.runAsync(() async {
      for (final e in find.byType(Image).evaluate()) {
        await precacheImage((e.widget as Image).image, e);
      }
    });
    // Pause the spinner on one frame for a stable picture.
    await tester.pump(const Duration(milliseconds: 1));
    await expectLater(find.byType(MaterialApp), matchesGoldenFile('goldens/splash.png'));
    engine.started.complete();
    await tester.pumpAndSettle();
  }, skip: !linux);

  for (final theme in <String>['light', 'dark']) {
    testWidgets('home overview ($theme)', (WidgetTester tester) async {
      await _pump(tester, theme);
      await expectLater(find.byType(Shell), matchesGoldenFile('goldens/home_$theme.png'));
    }, skip: !linux);

    testWidgets('SQL Studio with a result ($theme)', (WidgetTester tester) async {
      final scope = await _pump(tester, theme);
      scope.app.setWorkspace(Workspace.sqlStudio);
      await tester.pumpAndSettle();
      scope.sqlStudio.newTab();
      await tester.pumpAndSettle();
      const sql = 'SELECT 42 AS answer;';
      scope.sqlStudio.active!.editor.value = const TextEditingValue(text: sql, selection: TextSelection.collapsed(offset: 0));
      await scope.sqlStudio.active!.run();
      await tester.pumpAndSettle();
      await expectLater(find.byType(Shell), matchesGoldenFile('goldens/sql_studio_$theme.png'));
    }, skip: !linux);
  }
}

/// An engine whose start waits for the test, to show the splash screen.
class _StartingEngine extends FakeEngine {
  final Completer<void> started = Completer<void>();

  @override
  Future<EngineStatus> init({String? dataDirOverride}) async {
    await started.future;
    return super.init(dataDirOverride: dataDirOverride);
  }
}
