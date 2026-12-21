import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../platform/links.dart';
import '../updates/update_dialog.dart';
import 'brand.dart';

bool get _isDesktop => Platform.isLinux || Platform.isWindows || Platform.isMacOS;

/// Extensions the engine opens in a viewer. Must match `VIEWABLE_EXTENSIONS`
/// in `crates/file_engine/src/format.rs`; a bridge test compares the two.
const List<String> dataFileExtensions = <String>[
  'csv',
  'tsv',
  'tab',
  'parquet',
  'pq',
  'json',
  'jsonl',
  'ndjson',
  'xlsx',
  'xlsm',
  'xlsb',
  'xls',
  'ods',
  'xml',
  'yaml',
  'yml',
  'txt',
  'md',
  'ini',
  'cfg',
  'toml',
  'sql',
  'log',
  'sqlite',
  'sqlite3',
  'db',
  'duckdb',
  'ddb',
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'bmp',
];

const List<XTypeGroup> _dataFileTypes = <XTypeGroup>[
  XTypeGroup(label: 'Data files', extensions: dataFileExtensions),
  XTypeGroup(label: 'All files'),
];

/// User-initiated actions shared by menus, toolbar buttons, the command
/// palette and keyboard shortcuts.
class AppActions {
  AppActions(this.context);

  final BuildContext context;
  AppScope get _scope => AppScope.of(context);

  Future<void> openDataFile() async {
    final scope = _scope;
    final file = await openFile(acceptedTypeGroups: _dataFileTypes);
    if (file == null) {
      return;
    }
    scope.app.setWorkspace(Workspace.explorer);
    await scope.explorer.openFile(file.path);
  }

  void newSqlConsole() {
    _scope.app.setWorkspace(Workspace.explorer);
    _scope.explorer.openSqlConsole(
      initialSql: "-- Query local files with DuckDB, e.g.\n-- SELECT * FROM read_parquet('/path/to/file.parquet') LIMIT 100;\n",
    );
  }

  Future<void> newProject() async {
    final app = _scope.app;
    final result = await showDialog<(String, String)>(
      context: context,
      builder: (BuildContext ctx) => _NewProjectDialog(defaultDir: app.status?.defaultProjectsDir ?? ''),
    );
    if (result != null) {
      await app.createProject(result.$1, result.$2);
    }
  }

  Future<void> openProject() async {
    final app = _scope.app;
    final dir = await getDirectoryPath(confirmButtonText: 'Open project');
    if (dir != null) {
      await app.openProject(dir);
    }
  }

  Future<void> saveProjectAs() async {
    final app = _scope.app;
    if (app.project == null) {
      return;
    }
    final loc = await getSaveLocation(suggestedName: '${app.project!.name} copy.hdw', confirmButtonText: 'Save project');
    if (loc != null) {
      await app.saveProjectAs(loc.path);
    }
  }

  Future<void> checkIntegrity() async {
    final issues = await _scope.app.checkIntegrity();
    if (issues == null || !context.mounted) {
      return;
    }
    await showDialog<void>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: const Text('Project integrity'),
        content: SizedBox(
          width: 480,
          child: issues.isEmpty
              ? const Text('No problems found. Folders, metadata database and dataset sources are all in order.')
              : Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    const Text('The following problems were found. Nothing was changed automatically.'),
                    const SizedBox(height: HdsSpace.md),
                    for (final i in issues)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 2),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Icon(Icons.warning_amber, size: 16, color: ctx.hds.warning),
                            const SizedBox(width: HdsSpace.sm),
                            Expanded(child: Text(i)),
                          ],
                        ),
                      ),
                  ],
                ),
        ),
        actions: <Widget>[TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Close'))],
      ),
    );
  }

  Future<void> checkForUpdates() async {
    final updates = _scope.updates;
    final status = await updates.checkNow();
    if (!context.mounted) {
      return;
    }
    if (status != null && updates.updateAvailable) {
      await showUpdateDialog(context);
    } else {
      _scope.app.notify(status?.message ?? updates.error ?? 'Update check failed.', isError: status == null);
    }
  }

  /// Opens a GitHub page in the browser (see [openGithubPage]).
  Future<void> openUrl(String url) async {
    if (!isOpenableGithubPage(url)) {
      _scope.app.notify('Not opened: only GitHub pages are opened from the app.', isError: true);
      return;
    }
    final ok = await openGithubPage(url);
    if (!ok) {
      _scope.app.notify('Could not open $url', isError: true);
    }
  }

  void showAbout() {
    final info = _scope.engine.appInfo();
    showAboutDialog(
      context: context,
      applicationName: info.name,
      applicationIcon: const BrandLogo(size: 56),
      applicationVersion: '${info.version}  ·  ${info.os}/${info.arch}  ·  DuckDB ${info.duckdbVersion}',
      applicationLegalese:
          '${info.tagline}\n© ${info.company}. Licensed under the Apache License 2.0.\n'
          'Local-first: no accounts, no telemetry.',
    );
  }
}

class _NewProjectDialog extends StatefulWidget {
  const _NewProjectDialog({required this.defaultDir});

  final String defaultDir;

  @override
  State<_NewProjectDialog> createState() => _NewProjectDialogState();
}

class _NewProjectDialogState extends State<_NewProjectDialog> {
  final TextEditingController _name = TextEditingController();
  late final TextEditingController _dir = TextEditingController(text: widget.defaultDir);

  @override
  void dispose() {
    _name.dispose();
    _dir.dispose();
    super.dispose();
  }

  bool get _valid => _name.text.trim().isNotEmpty && _dir.text.trim().isNotEmpty;

  void _submit() {
    if (_valid) {
      Navigator.pop(context, (_dir.text.trim(), _name.text.trim()));
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('New project'),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            TextField(
              controller: _name,
              autofocus: true,
              decoration: const InputDecoration(labelText: 'Project name'),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => _submit(),
            ),
            const SizedBox(height: HdsSpace.lg),
            Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    controller: _dir,
                    decoration: const InputDecoration(labelText: 'Location'),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                if (_isDesktop) ...<Widget>[
                  const SizedBox(width: HdsSpace.sm),
                  OutlinedButton(
                    onPressed: () async {
                      final d = await getDirectoryPath(initialDirectory: _dir.text);
                      if (d != null && mounted) {
                        setState(() => _dir.text = d);
                      }
                    },
                    child: const Text('Browse…'),
                  ),
                ],
              ],
            ),
            const SizedBox(height: HdsSpace.sm),
            Text(
              'A folder named after the project with the .hdw extension will be created here.',
              style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(onPressed: _valid ? _submit : null, child: const Text('Create')),
      ],
    );
  }
}
