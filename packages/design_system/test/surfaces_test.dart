import 'package:design_system/design_system.dart';

import 'dart:ui' show Tristate;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

Widget _host(Widget child, {Brightness brightness = Brightness.light}) => MaterialApp(
  theme: buildHdsTheme(brightness),
  home: Scaffold(body: child),
);

void main() {
  testWidgets('StatusBadge truncates a long label instead of overflowing', (WidgetTester tester) async {
    await tester.pumpWidget(
      _host(
        const Align(
          alignment: Alignment.topLeft,
          child: SizedBox(width: 60, child: StatusBadge(label: 'A label far too long for its cell', dot: true)),
        ),
      ),
    );
    expect(tester.takeException(), isNull);
    final text = tester.widget<Text>(find.text('A label far too long for its cell'));
    expect(text.overflow, TextOverflow.ellipsis);
  });

  testWidgets('HdsViewTabs reports the chosen tab and shows counts', (WidgetTester tester) async {
    var selected = 0;
    await tester.pumpWidget(
      _host(
        StatefulBuilder(
          builder: (BuildContext context, StateSetter setState) => HdsViewTabs(
            labels: const <String>['Saved', 'History'],
            counts: const <int?>[3, null],
            selected: selected,
            onChanged: (int i) => setState(() => selected = i),
          ),
        ),
      ),
    );
    expect(find.text('3'), findsOneWidget);
    await tester.tap(find.text('History'));
    await tester.pump();
    expect(selected, 1);
  });

  testWidgets('ToolbarButton without its label keeps the label as tooltip', (WidgetTester tester) async {
    var pressed = 0;
    await tester.pumpWidget(
      _host(
        Row(
          children: <Widget>[
            ToolbarButton(icon: Icons.play_arrow, label: 'Run', showLabel: false, onPressed: () => pressed++),
            ToolbarButton(icon: Icons.filter_alt_outlined, label: 'Filter', active: true, onPressed: () => pressed++),
          ],
        ),
      ),
    );
    expect(find.text('Run'), findsNothing);
    expect(find.byTooltip('Run'), findsOneWidget);
    expect(find.text('Filter'), findsOneWidget);
    await tester.tap(find.byTooltip('Run'));
    await tester.tap(find.text('Filter'));
    expect(pressed, 2);
    expect(tester.getSemantics(find.bySemanticsLabel('Filter')).flagsCollection.isToggled, Tristate.isTrue);
  });

  testWidgets('SettingRow toggles from anywhere on the row', (WidgetTester tester) async {
    var value = false;
    await tester.pumpWidget(
      _host(
        StatefulBuilder(
          builder: (BuildContext context, StateSetter setState) => SettingRow(
            title: 'Offline mode',
            description: 'No network',
            onTap: () => setState(() => value = !value),
            control: HdsSwitch(value: value, onChanged: (bool v) => setState(() => value = v)),
          ),
        ),
        brightness: Brightness.dark,
      ),
    );
    await tester.tap(find.text('No network'));
    await tester.pump();
    expect(value, isTrue);
    expect(tester.widget<HdsSwitch>(find.byType(HdsSwitch)).value, isTrue);
  });

  test('bundled fonts are named for the design_system package', () {
    final theme = buildHdsTheme(Brightness.light);
    expect(theme.textTheme.bodyMedium?.fontFamily, contains(HdsFonts.sans));
  });
}
