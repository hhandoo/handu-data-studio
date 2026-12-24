// Settings > About > Components: the versions of the technologies the app is
// built on, with a Copy button for bug reports.
import 'dart:async';

import 'package:flutter/services.dart' show MethodCall, SystemChannels;
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/settings/components.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'settings_page_test.dart' show openSettingsWith;

void main() {
  test('the Flutter and Dart rows come from the build and the running VM, never a placeholder', () {
    final rows = uiComponents(flutterVersion: '9.9.9-fake', flutterChannel: 'test', dartVersion: '8.8.8 (fake) on "linux_x64"');
    expect(rows.map((r) => (r.name, r.version)), <(String, String?)>[('Flutter', '9.9.9-fake'), ('Dart', '8.8.8')]);
    expect(rows.first.note, contains('channel test'));

    // A build the flutter tool did not record says so instead of showing a version.
    final unrecorded = uiComponents(flutterVersion: '', dartVersion: '8.8.8');
    expect(unrecorded.first.version, isNull);
    expect(unrecorded.first.note, 'not recorded by this build');
  });

  test('the plain-text list names every row, its version or its absence, and the full list', () {
    const info = FakeEngine.info;
    final rows = allComponents(info, FakeEngine().components, uiComponents(flutterVersion: '9.9.9-fake', dartVersion: '8.8.8'));
    final text = componentsText(info, rows);
    expect(text, startsWith('handuFORGE 0.1.0 components\n'));
    expect(text, contains('  DuckDB: fake-duckdb (test value)\n'));
    expect(text, contains('  Python: — (not bundled in this build)\n'));
    expect(text, contains('  Flutter: 9.9.9-fake'));
    expect(text, contains('  Operating system: linux/x86_64'));
    expect(text, contains('THIRD_PARTY_NOTICES.txt'));
    expect(text, contains('sbom.cdx.json'));
    // The UI rows come after the engine's toolchain and before its libraries.
    expect(text.indexOf('Rust compiler'), lessThan(text.indexOf('Flutter')));
    expect(text.indexOf('Flutter'), lessThan(text.indexOf('DuckDB')));
  });

  test('--print-components prints the list the engine and the build report, as Copy does', () async {
    final engine = FakeEngine();
    final text = await componentsReport(engine);
    expect(engine.calls, contains('componentVersions'));
    expect(text, componentsText(FakeEngine.info, allComponents(FakeEngine.info, engine.components, uiComponents())));
    expect(text, contains('  handuFORGE engine: 0.1.0 (workspace version)\n'));
    expect(printComponentsFlag, '--print-components');
  });

  testWidgets('About lists the components once the engine answers, and Copy copies them as text', (WidgetTester tester) async {
    final engine = FakeEngine()..componentsGate = Completer<void>();
    String? copied;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (MethodCall call) async {
      if (call.method == 'Clipboard.setData') {
        copied = (call.arguments as Map<Object?, Object?>)['text'] as String?;
      }
      return null;
    });
    addTearDown(() => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));

    await openSettingsWith(tester, engine, const Size(1440, 2400), settle: false);

    final section = find.byKey(const Key('settings.components'));
    expect(section, findsOneWidget);
    expect(find.descendant(of: section, matching: find.text('Reading versions…')), findsOneWidget);
    final copy = find.byKey(const Key('settings.components.copy'));
    expect(tester.widget<TextButton>(copy).onPressed, isNull, reason: 'nothing to copy yet');

    engine.componentsGate!.complete();
    await tester.pump();
    await tester.pump();
    expect(engine.calls.where((c) => c == 'componentVersions'), hasLength(1));
    for (final text in <String>['DuckDB', 'fake-duckdb  ·  test value', 'Python', '—  ·  not bundled in this build', 'Flutter', 'Dart']) {
      expect(
        find.descendant(of: section, matching: find.text(text)),
        findsWidgets,
        reason: text,
      );
    }
    expect(find.descendant(of: section, matching: find.textContaining('THIRD_PARTY_NOTICES.txt')), findsOneWidget);
    expect(find.text('Licenses and about…'), findsOneWidget);

    await tester.tap(copy);
    await tester.pump();
    expect(copied, isNotNull);
    expect(copied, contains('  Java runtime: fake-java (test value)'));
    expect(copied, contains('  Background runtime (hds-runtime): — (not bundled in this build)'));
    final scope = AppScope.of(tester.element(find.byType(Shell)));
    expect(scope.app.notifications.records.any((r) => r.notice.message == 'Component versions copied'), isTrue);
  });

  testWidgets('an engine failure is shown, not a list', (WidgetTester tester) async {
    final engine = _FailingComponents();
    await openSettingsWith(tester, engine, const Size(1440, 2400));
    await tester.tap(find.byKey(const ValueKey<String>('settings-index-about')));
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.textContaining('Could not read the component versions'), findsOneWidget);
    expect(tester.widget<TextButton>(find.byKey(const Key('settings.components.copy'))).onPressed, isNull);
  });
}

class _FailingComponents extends FakeEngine {
  @override
  Future<List<ComponentVersion>> componentVersions() async => throw Exception('fake failure');
}
