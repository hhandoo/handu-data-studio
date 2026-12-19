import 'package:design_system/design_system.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

class _Host extends StatefulWidget {
  const _Host({required this.log});

  final List<String> log;

  @override
  State<_Host> createState() => _HostState();
}

class _HostState extends State<_Host> {
  final List<String> tabs = <String>['a', 'b', 'c', 'd'];
  int active = 0;

  @override
  Widget build(BuildContext context) => DocumentTabStrip(
    tabs: <DocumentTab>[for (final t in tabs) DocumentTab(id: t, title: 'File $t', icon: Icons.description, dirty: t == 'c')],
    activeIndex: active,
    onActivate: (int i) => setState(() => active = i),
    onClose: (int i) => setState(() {
      widget.log.add('close ${tabs[i]}');
      tabs.removeAt(i);
      active = active.clamp(0, tabs.length - 1);
    }),
    onCloseOthers: (int i) => setState(() {
      widget.log.add('others ${tabs[i]}');
      tabs.retainWhere((String t) => t == tabs[i]);
      active = 0;
    }),
    onCloseToRight: (int i) => setState(() {
      widget.log.add('right ${tabs[i]}');
      tabs.removeRange(i + 1, tabs.length);
    }),
    onCloseAll: () => setState(() {
      widget.log.add('all');
      tabs.clear();
    }),
    onReorder: (int from, int to) => setState(() => tabs.insert(to, tabs.removeAt(from))),
  );
}

Future<List<String>> _pump(WidgetTester tester) async {
  final log = <String>[];
  await tester.pumpWidget(
    MaterialApp(
      theme: buildHdsTheme(Brightness.light),
      home: Scaffold(body: _Host(log: log)),
    ),
  );
  return log;
}

void main() {
  testWidgets('tabs activate on click and close from their button or middle click', (WidgetTester tester) async {
    final log = await _pump(tester);
    await tester.tap(find.text('File b'));
    await tester.pump();
    expect(find.bySemanticsLabel('Tab File b'), findsOneWidget);
    // Close buttons are in tab order: a, b, d (c is unsaved and in the background).
    await tester.tap(find.byTooltip('Close tab').at(1));
    await tester.pump();
    expect(log, <String>['close b']);
    final gesture = await tester.startGesture(
      tester.getCenter(find.text('File d')),
      kind: PointerDeviceKind.mouse,
      buttons: kMiddleMouseButton,
    );
    await gesture.up();
    await tester.pump();
    expect(log, <String>['close b', 'close d']);
    expect(find.text('File d'), findsNothing);
  });

  testWidgets('an unsaved background tab shows a dot instead of a close button', (WidgetTester tester) async {
    await _pump(tester);
    expect(find.byTooltip('Unsaved changes'), findsOneWidget);
    expect(find.byTooltip('Close tab'), findsNWidgets(3), reason: 'every tab but c shows one');
    await tester.tap(find.text('File c'));
    await tester.pump();
    expect(find.byTooltip('Close tab'), findsNWidgets(4), reason: 'the active unsaved tab can be closed too');
    expect(find.bySemanticsLabel('Tab File c, unsaved'), findsOneWidget);
  });

  testWidgets('the context menu closes others, to the right, or all', (WidgetTester tester) async {
    final log = await _pump(tester);
    await tester.tap(find.text('File b'), buttons: kSecondaryButton);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Close to the Right'));
    await tester.pumpAndSettle();
    expect(log, <String>['right b']);
    expect(find.text('File c'), findsNothing);

    await tester.tap(find.text('File a'), buttons: kSecondaryButton);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Close Others'));
    await tester.pumpAndSettle();
    expect(log.last, 'others a');
    expect(find.text('File b'), findsNothing);

    await tester.tap(find.text('File a'), buttons: kSecondaryButton);
    await tester.pumpAndSettle();
    final others = tester.widget<PopupMenuItem<String>>(find.widgetWithText(PopupMenuItem<String>, 'Close Others'));
    expect(others.enabled, isFalse, reason: 'there is only one tab');
    await tester.tap(find.text('Close All'));
    await tester.pumpAndSettle();
    expect(log.last, 'all');
  });

  testWidgets('dragging a tab reorders it', (WidgetTester tester) async {
    await _pump(tester);
    final from = tester.getCenter(find.text('File a'));
    final to = tester.getCenter(find.text('File c'));
    final gesture = await tester.startGesture(from, kind: PointerDeviceKind.mouse);
    await tester.pump(const Duration(milliseconds: 50));
    for (var i = 1; i <= 10; i++) {
      await gesture.moveTo(Offset.lerp(from, to + const Offset(40, 0), i / 10)!);
      await tester.pump(const Duration(milliseconds: 16));
    }
    await gesture.up();
    await tester.pumpAndSettle();
    final xs = <String, double>{
      for (final t in <String>['a', 'b', 'c', 'd']) t: tester.getCenter(find.text('File $t')).dx,
    };
    expect(xs['a']! > xs['c']!, isTrue, reason: 'a moved after c: $xs');
    expect(xs['b']! < xs['c']!, isTrue);
  });
}
