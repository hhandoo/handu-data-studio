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
}
