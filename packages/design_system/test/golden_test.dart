// Golden images of the shared surfaces in the light and dark themes.
//
// Text rendering differs between operating systems, so the reference images
// are generated and compared on Linux only. Regenerate them after an
// intended visual change with:
//   flutter test --update-goldens test/golden_test.dart
import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'golden_fonts.dart';

class _Gallery extends StatelessWidget {
  const _Gallery();

  @override
  Widget build(BuildContext context) {
    void none() {}
    return Scaffold(
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          WorkspaceHeader(
            title: 'Orders',
            subtitle: 'orders.parquet · 12 columns',
            icon: Icons.table_chart_outlined,
            actions: <Widget>[
              ToolbarButton(icon: Icons.play_arrow, label: 'Run', primary: true, onPressed: none),
              ToolbarButton(icon: Icons.filter_alt_outlined, label: 'Filter', active: true, onPressed: none),
              ToolbarButton(icon: Icons.file_download_outlined, label: 'Export', onPressed: none),
              const ToolbarButton(icon: Icons.delete_outline, label: 'Delete', onPressed: null),
            ],
          ),
          DocumentTabStrip(
            tabs: const <DocumentTab>[
              DocumentTab(id: 'a', title: 'orders.parquet', icon: Icons.table_chart_outlined),
              DocumentTab(id: 'b', title: 'Query 1', icon: Icons.code, dirty: true),
              DocumentTab(id: 'c', title: 'customers', icon: Icons.storage, busy: true),
            ],
            activeIndex: 0,
            onActivate: (_) {},
            onClose: (_) {},
            trailing: <Widget>[ToolbarIconButton(icon: Icons.add, tooltip: 'New', onPressed: none)],
          ),
          HdsViewTabs(
            labels: const <String>['Data', 'Profile', 'Schema'],
            selected: 1,
            counts: const <int?>[1200, null, 12],
            onChanged: (_) {},
          ),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.all(HdsSpace.xl),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  const Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: StatTile(label: 'Rows', value: '1,200', icon: Icons.table_rows_outlined, caption: 'in 3 files'),
                            ),
                            SizedBox(width: HdsSpace.lg),
                            Expanded(
                              child: StatTile(label: 'Errors', value: '2', icon: Icons.error_outline, tone: HdsTone.danger),
                            ),
                          ],
                        ),
                        SizedBox(height: HdsSpace.lg),
                        Wrap(
                          spacing: HdsSpace.sm,
                          runSpacing: HdsSpace.sm,
                          children: <Widget>[
                            StatusBadge(label: 'Neutral'),
                            StatusBadge(label: 'Connected', tone: HdsTone.success, dot: true),
                            StatusBadge(label: 'Read-only', tone: HdsTone.warning, icon: Icons.lock_outline),
                            StatusBadge(label: 'Failed', tone: HdsTone.danger),
                            StatusBadge(label: 'Info', tone: HdsTone.info),
                            StatusBadge(label: 'Accent', tone: HdsTone.accent),
                          ],
                        ),
                        SizedBox(height: HdsSpace.lg),
                        SectionCard(
                          title: 'Details',
                          description: 'Key facts about the file.',
                          icon: Icons.info_outline,
                          child: KeyValueTable(
                            rows: <(String, String)>[('Format', 'Parquet'), ('Size', '4.2 MB'), ('Modified', '2026-12-01 09:30')],
                          ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(width: HdsSpace.xl),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        SectionCard(
                          title: 'Settings',
                          child: Column(
                            children: <Widget>[
                              SettingRow(
                                title: 'Offline mode',
                                description: 'Turn off update checks.',
                                control: HdsSwitch(value: true, onChanged: (_) {}),
                              ),
                              SettingRow(
                                title: 'Confirm before closing',
                                control: HdsSwitch(value: false, onChanged: (_) {}),
                                divider: false,
                              ),
                            ],
                          ),
                        ),
                        const SizedBox(height: HdsSpace.lg),
                        const SizedBox(
                          height: 200,
                          child: HdsPanel(
                            child: EmptyState(
                              icon: Icons.folder_open_outlined,
                              title: 'No files open',
                              message: 'Open a CSV, Parquet or JSON file to explore it.',
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          const HdsStatusBar(
            leading: <Widget>[StatusItem(text: 'Ready', icon: Icons.check_circle_outline)],
            trailing: <Widget>[StatusItem(text: 'UTF-8')],
          ),
        ],
      ),
    );
  }
}

void main() {
  final linux = Platform.isLinux;

  setUpAll(() async {
    if (linux) {
      await loadGoldenFonts('fonts');
    }
  });

  for (final brightness in Brightness.values) {
    testWidgets('surfaces gallery (${brightness.name})', (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1100, 760);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(MaterialApp(debugShowCheckedModeBanner: false, theme: buildHdsTheme(brightness), home: const _Gallery()));
      await tester.pump(const Duration(milliseconds: 100));
      await expectLater(find.byType(_Gallery), matchesGoldenFile('goldens/surfaces_${brightness.name}.png'));
    }, skip: !linux);
  }
}
