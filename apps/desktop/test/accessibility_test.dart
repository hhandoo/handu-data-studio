// Accessibility audit (Phase 11): every workspace, in the light and dark
// themes, is checked against Flutter's guidelines for text contrast (WCAG AA:
// 4.5:1, or 3:1 for large text), tap targets that carry a label, and pointer
// targets of at least 24 by 24 pixels (WCAG 2.2, 2.5.8), and is
// laid out at the smallest supported window size without overflow.
//
// Rendered against the fake engine with a project open, so the pages that need
// a project show their real content rather than a "no project" message.

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/shell/shell.dart';

import 'fake_engine.dart';

Future<AppScope> _pump(WidgetTester tester, String theme, Size size) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final engine = FakeEngine(rowCount: 50)..theme = theme;
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  await scope.app.createProject('/home/projects', 'Demo');
  await tester.pumpAndSettle();
  // Let the "Created project" toast time out.
  await tester.pump(const Duration(seconds: 10));
  await tester.pumpAndSettle();
  return scope;
}

/// One line per failing node: where, what, and the measured value.
List<String> _summarise(String where, String reason) {
  final out = <String>[];
  for (final part in reason.split('SemanticsNode#').skip(1)) {
    final lines = part.split('\n').where((l) => l.trim().isNotEmpty).toList();
    final head = lines.first;
    final label = RegExp(r'label: "([^"]*)"').firstMatch(head)?.group(1) ?? '';
    final rect = RegExp(r'Rect\.fromLTRB\(([^)]*)\)').firstMatch(head)?.group(1) ?? '';
    final detail = lines.length > 1 ? lines[1] : '';
    final colours = lines.length > 3 ? lines[3] : '';
    out.add('$where | "$label" @ $rect | $detail | $colours');
  }
  return out.isEmpty ? <String>['$where | $reason'] : out;
}

/// WCAG 2.2 success criterion 2.5.8 (AA): pointer targets of at least 24 by
/// 24 pixels. The 48-pixel touch guideline does not apply to a desktop app.
///
/// Read-only selectable text is skipped: it is text, not a control, and its
/// height is set by its line height (the criterion's "inline" exception).
const AccessibilityGuideline _pointerTargets = _PointerTargets();

class _PointerTargets extends MinimumTapTargetGuideline {
  const _PointerTargets() : super(size: const Size(24, 24), link: 'https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html');

  @override
  bool shouldSkipNode(SemanticsNode node) {
    final flags = node.getSemanticsData().flagsCollection;
    return super.shouldSkipNode(node) || (flags.isTextField && flags.isReadOnly);
  }
}

void main() {
  for (final theme in <String>['light', 'dark']) {
    testWidgets('every workspace meets the contrast and tap-target guidelines ($theme)', (WidgetTester tester) async {
      final semantics = tester.ensureSemantics();
      final scope = await _pump(tester, theme, const Size(1440, 900));
      await scope.explorer.openFile('/data/people.csv');
      scope.sqlStudio.newTab(sql: 'SELECT 42 AS answer');
      await scope.sqlStudio.active!.run();
      await tester.pumpAndSettle();
      final failures = <String>[];
      for (final w in Workspace.values) {
        scope.app.setWorkspace(w);
        await tester.pumpAndSettle();
        for (final g in <AccessibilityGuideline>[textContrastGuideline, labeledTapTargetGuideline, _pointerTargets]) {
          final result = await g.evaluate(tester);
          if (!result.passed) {
            failures.addAll(_summarise('${w.name} ($theme)', result.reason ?? ''));
          }
        }
      }
      expect(failures, isEmpty, reason: failures.join('\n\n'));
      semantics.dispose();
    });
  }

  testWidgets('every workspace lays out without overflow at 1280x720 with a project open', (WidgetTester tester) async {
    final scope = await _pump(tester, 'light', const Size(1280, 720));
    for (final w in Workspace.values) {
      scope.app.setWorkspace(w);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: '$w');
    }
  });
}
