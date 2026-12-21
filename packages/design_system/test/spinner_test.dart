import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  Widget host(Widget child, {Brightness brightness = Brightness.light}) => MaterialApp(
    theme: buildHdsTheme(brightness),
    home: Scaffold(body: child),
  );

  testWidgets('the spinner turns while shown and is read as loading', (WidgetTester tester) async {
    final handle = tester.ensureSemantics();
    await tester.pumpWidget(host(const Center(child: HdsSpinner(size: 24))));
    expect(tester.getSize(find.byType(HdsSpinner)), const Size(24, 24));
    expect(find.bySemanticsLabel('Loading'), findsOneWidget);
    // It keeps animating: frames are still scheduled after a long while.
    await tester.pump(const Duration(seconds: 3));
    expect(tester.binding.hasScheduledFrame, isTrue);
    // Removing it disposes its ticker; the test framework fails on a leaked one.
    await tester.pumpWidget(host(const SizedBox()));
    handle.dispose();
  });

  testWidgets('a spinner next to its own label is hidden from screen readers', (WidgetTester tester) async {
    final handle = tester.ensureSemantics();
    await tester.pumpWidget(host(const HdsLoadingView(label: 'Reading tables…')));
    expect(find.text('Reading tables…'), findsOneWidget);
    expect(find.bySemanticsLabel('Reading tables…'), findsOneWidget);
    expect(find.bySemanticsLabel('Loading'), findsNothing);
    handle.dispose();
  });

  testWidgets('the activity bar fills its width at its height, in both themes', (WidgetTester tester) async {
    for (final b in Brightness.values) {
      await tester.pumpWidget(host(const Column(children: <Widget>[HdsActivityBar()]), brightness: b));
      await tester.pump(const Duration(milliseconds: 700));
      expect(tester.getSize(find.byType(HdsActivityBar)), const Size(800, 2));
    }
  });

  testWidgets('an indeterminate HdsProgress uses the activity bar', (WidgetTester tester) async {
    await tester.pumpWidget(host(const HdsProgress(label: 'Reading')));
    expect(find.byType(HdsActivityBar), findsOneWidget);
    await tester.pumpWidget(host(const HdsProgress(value: 0.5)));
    expect(find.byType(HdsActivityBar), findsNothing);
    expect(find.text('50%'), findsOneWidget);
  });
}
