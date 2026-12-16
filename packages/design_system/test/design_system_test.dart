import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('themes expose HDS colors for both brightnesses', () {
    expect(buildHdsTheme(Brightness.dark).extension<HdsColors>(), HdsColors.dark);
    expect(buildHdsTheme(Brightness.light).extension<HdsColors>(), HdsColors.light);
  });

  testWidgets('ResizableSplit resizes with the keyboard and reports the extent', (WidgetTester tester) async {
    double? reported;
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: Scaffold(
          body: ResizableSplit(
            initialFirstExtent: 200,
            onExtentChanged: (double v) => reported = v,
            first: const SizedBox.expand(key: Key('left')),
            second: const SizedBox.expand(key: Key('right')),
          ),
        ),
      ),
    );
    expect(tester.getSize(find.byKey(const Key('left'))).width, 200);
    await tester.sendKeyEvent(LogicalKeyboardKey.tab); // focus the divider
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pump();
    expect(tester.getSize(find.byKey(const Key('left'))).width, 216);
    expect(reported, 216);
  });

  testWidgets('EmptyState shows title, message and actions', (WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.dark),
        home: Scaffold(
          body: EmptyState(
            icon: Icons.info,
            title: 'Nothing here',
            message: 'Open a file',
            actions: <Widget>[TextButton(onPressed: () {}, child: const Text('Open'))],
          ),
        ),
      ),
    );
    expect(find.text('Nothing here'), findsOneWidget);
    expect(find.text('Open a file'), findsOneWidget);
    expect(find.text('Open'), findsOneWidget);
  });

  test('HdsColors copyWith and lerp interpolate every field', () {
    const dark = HdsColors.dark;
    const light = HdsColors.light;
    expect(dark.copyWith(), dark);
    expect(dark.copyWith(accent: light.accent).accent, light.accent);
    expect(dark.copyWith(accent: light.accent).canvas, dark.canvas);
    expect(dark.lerp(light, 0), dark);
    expect(dark.lerp(light, 1), light);
    final mid = dark.lerp(light, 0.5);
    expect(mid.canvas, Color.lerp(dark.canvas, light.canvas, 0.5));
    expect(mid.textMuted, Color.lerp(dark.textMuted, light.textMuted, 0.5));
    expect(mid.danger, Color.lerp(dark.danger, light.danger, 0.5));
    expect(dark.lerp(null, 0.5), dark);
  });

  testWidgets('HdsMotion drops durations when animations are disabled', (WidgetTester tester) async {
    late Duration normal;
    late Duration reduced;
    await tester.pumpWidget(
      Builder(
        builder: (BuildContext context) {
          normal = HdsMotion.of(context, HdsMotion.medium);
          return const SizedBox();
        },
      ),
    );
    await tester.pumpWidget(
      MediaQuery(
        data: const MediaQueryData(disableAnimations: true),
        child: Builder(
          builder: (BuildContext context) {
            reduced = HdsMotion.of(context, HdsMotion.medium);
            return const SizedBox();
          },
        ),
      ),
    );
    expect(normal, HdsMotion.medium);
    expect(reduced, Duration.zero);
  });

  testWidgets('ResizableSplit can size the second pane', (WidgetTester tester) async {
    double? reported;
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: Scaffold(
          body: SizedBox(
            height: 600,
            child: ResizableSplit(
              axis: Axis.vertical,
              sizedPane: SplitPane.second,
              initialExtent: 180,
              onExtentChanged: (double v) => reported = v,
              first: const SizedBox.expand(key: Key('top')),
              second: const SizedBox.expand(key: Key('bottom')),
            ),
          ),
        ),
      ),
    );
    expect(tester.getSize(find.byKey(const Key('bottom'))).height, 180);
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
    await tester.pump();
    expect(tester.getSize(find.byKey(const Key('bottom'))).height, 196);
    expect(reported, 196);
  });

  testWidgets('BusyButton disables itself and shows progress while busy', (WidgetTester tester) async {
    var presses = 0;
    Widget build(bool busy) => MaterialApp(
      theme: buildHdsTheme(Brightness.light),
      home: Scaffold(
        body: BusyButton(label: 'Run', busy: busy, onPressed: () => presses++),
      ),
    );
    await tester.pumpWidget(build(false));
    await tester.tap(find.text('Run'));
    expect(presses, 1);
    await tester.pumpWidget(build(true));
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
    await tester.tap(find.text('Run'), warnIfMissed: false);
    expect(presses, 1);
  });

  testWidgets('HdsProgress shows a percentage only when determinate', (WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: const Scaffold(body: HdsProgress(value: 0.42, label: 'Profiling')),
      ),
    );
    expect(find.text('42%'), findsOneWidget);
    expect(find.text('Profiling'), findsOneWidget);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: const Scaffold(body: HdsProgress(label: 'Profiling')),
      ),
    );
    expect(find.textContaining('%'), findsNothing);
  });

  testWidgets('LongOperationPanel shows elapsed time and cancels', (WidgetTester tester) async {
    final started = DateTime(2026, 1, 1, 9);
    var now = started.add(const Duration(seconds: 65));
    var cancelled = false;
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.dark),
        home: Scaffold(
          body: LongOperationPanel(
            title: 'Running query',
            stage: 'Executing',
            startedAt: started,
            clock: () => now,
            onCancel: () => cancelled = true,
          ),
        ),
      ),
    );
    expect(find.text('Running query'), findsOneWidget);
    expect(find.text('Executing'), findsOneWidget);
    expect(find.text('1:05'), findsOneWidget);
    now = started.add(const Duration(hours: 1, seconds: 7));
    await tester.pump(const Duration(seconds: 1));
    expect(find.text('1:00:07'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    expect(cancelled, isTrue);
  });
}
