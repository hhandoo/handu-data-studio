import 'dart:async';
import 'dart:io' show Platform;

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart' show Clipboard, ClipboardData, FlutterVersion;
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../engine/engine.dart';

/// Where the full list of every library is, with licences.
const String fullListNote =
    'Every library the app contains, with its licence, is listed in THIRD_PARTY_NOTICES.txt in the installation '
    'folder and in the CycloneDX SBOM (handu-forge-<version>-sbom.cdx.json) published with each release.';

/// The Flutter and Dart rows, which only the UI knows. Flutter's version is
/// the one the flutter tool recorded when it built the app ([FlutterVersion]);
/// Dart's is the running VM's own ([Platform.version]).
List<ComponentVersion> uiComponents({String? flutterVersion, String? flutterChannel, String? dartVersion}) {
  final flutter = flutterVersion ?? FlutterVersion.version;
  final channel = flutterChannel ?? FlutterVersion.channel;
  final dart = (dartVersion ?? Platform.version).split(' ').first;
  return <ComponentVersion>[
    ComponentVersion(
      group: 'Toolchain',
      name: 'Flutter',
      version: flutter == null || flutter.isEmpty ? null : flutter,
      note: flutter == null || flutter.isEmpty
          ? 'not recorded by this build'
          : 'recorded by the flutter tool when the app was built${channel == null || channel.isEmpty ? '' : ', channel $channel'}',
    ),
    ComponentVersion(group: 'Toolchain', name: 'Dart', version: dart.isEmpty ? null : dart, note: 'the running Dart VM'),
  ];
}

/// The engine's rows with the UI's and the operating system's, in display order.
List<ComponentVersion> allComponents(AppInfo info, List<ComponentVersion> engine, List<ComponentVersion> ui) {
  final rows = <ComponentVersion>[...engine];
  final firstLib = rows.indexWhere((r) => r.group != 'Application' && r.group != 'Toolchain');
  rows.insertAll(firstLib < 0 ? rows.length : firstLib, ui);
  rows.add(
    ComponentVersion(group: 'System', name: 'Operating system', version: '${info.os}/${info.arch}', note: 'as the engine reports it'),
  );
  return rows;
}

String _shown(ComponentVersion r) => r.version ?? '—';

/// The list as plain text, for bug reports.
String componentsText(AppInfo info, List<ComponentVersion> rows) {
  final b = StringBuffer('${info.name} ${info.version} components\n');
  String? group;
  for (final r in rows) {
    if (r.group != group) {
      group = r.group;
      b.write('\n$group\n');
    }
    b.write('  ${r.name}: ${_shown(r)}${r.note.isEmpty ? '' : ' (${r.note})'}\n');
  }
  b.write('\n$fullListNote\n');
  return b.toString();
}

/// The command-line flag that makes the app print [componentsReport] to
/// standard output and exit, before any window or data folder is opened. The
/// release smoke test (scripts/ci/smoke-bundle.sh) checks the printed versions
/// against the bundle's own files.
const String printComponentsFlag = '--print-components';

/// The components list as plain text, read from [engine] as About shows it.
Future<String> componentsReport(Engine engine) async {
  final info = engine.appInfo();
  final rows = allComponents(info, await engine.componentVersions(), uiComponents());
  return componentsText(info, rows);
}

/// Settings > About > Components: the versions of the technologies the app
/// is built on and the runtimes it carries. The engine reads them on a
/// worker thread (the bundled Python is probed), so they arrive later.
class ComponentsSection extends StatefulWidget {
  const ComponentsSection({super.key});

  @override
  State<ComponentsSection> createState() => _ComponentsSectionState();
}

class _ComponentsSectionState extends State<ComponentsSection> {
  List<ComponentVersion>? _rows;
  String? _error;
  bool _started = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!_started) {
      _started = true;
      unawaited(_load());
    }
  }

  Future<void> _load() async {
    final scope = AppScope.of(context);
    final info = scope.engine.appInfo();
    final ui = uiComponents();
    try {
      final engine = await scope.engine.componentVersions();
      if (!mounted) {
        return;
      }
      setState(() => _rows = allComponents(info, engine, ui));
    } catch (e) {
      if (!mounted) {
        return;
      }
      setState(() => _error = 'Could not read the component versions: $e');
    }
  }

  Future<void> _copy() async {
    final rows = _rows;
    if (rows == null) {
      return;
    }
    final scope = AppScope.of(context);
    await Clipboard.setData(ClipboardData(text: componentsText(scope.engine.appInfo(), rows)));
    if (!mounted) {
      return;
    }
    scope.app.notify('Component versions copied');
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final rows = _rows;
    return Column(
      key: const Key('settings.components'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Row(
          children: <Widget>[
            Expanded(child: Text('Components', style: context.text.titleSmall)),
            TextButton.icon(
              key: const Key('settings.components.copy'),
              onPressed: rows == null ? null : _copy,
              icon: const Icon(Icons.copy, size: 16),
              label: const Text('Copy'),
            ),
          ],
        ),
        Text(
          'The technologies this build of the app is made with, and the runtimes it carries, with their versions.',
          style: context.text.bodySmall?.copyWith(color: c.textMuted),
        ),
        const SizedBox(height: HdsSpace.sm),
        if (_error != null)
          Text(_error!, style: TextStyle(color: c.danger))
        else if (rows == null)
          const Row(
            children: <Widget>[
              HdsSpinner(size: 14, strokeWidth: 2, semanticsLabel: null),
              SizedBox(width: HdsSpace.sm),
              Text('Reading versions…'),
            ],
          )
        else
          for (final group in <String>{for (final r in rows) r.group}) ...<Widget>[
            Padding(
              padding: const EdgeInsets.only(top: HdsSpace.sm, bottom: HdsSpace.xs),
              child: Text(group, style: context.text.labelMedium?.copyWith(color: c.textMuted)),
            ),
            KeyValueTable(
              selectable: true,
              labelWidth: 240,
              rows: <(String, String)>[
                for (final r in rows.where((r) => r.group == group)) (r.name, r.note.isEmpty ? _shown(r) : '${_shown(r)}  ·  ${r.note}'),
              ],
            ),
          ],
        const SizedBox(height: HdsSpace.sm),
        Text(fullListNote, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
      ],
    );
  }
}
