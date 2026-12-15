import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import '../shell/actions.dart';

/// Start page: project actions, recent projects, and the open project's
/// datasets and saved queries.
class HomePage extends StatelessWidget {
  const HomePage({super.key});

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: scope.app, builder: (BuildContext context, _) => _build(context));
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final a = AppActions(context);
    final c = context.hds;
    final info = scope.engine.appInfo();
    return Material(
      color: c.canvas,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(HdsSpace.xxl, HdsSpace.xxl, HdsSpace.xxl, HdsSpace.xxl),
        children: <Widget>[
          Text(info.name, style: context.text.titleLarge),
          const SizedBox(height: HdsSpace.xxs),
          Text(info.tagline, style: context.text.bodyMedium?.copyWith(color: c.textMuted)),
          const SizedBox(height: HdsSpace.xl),
          Wrap(
            spacing: HdsSpace.md,
            runSpacing: HdsSpace.md,
            children: <Widget>[
              FilledButton.icon(
                onPressed: a.newProject,
                icon: const Icon(Icons.create_new_folder_outlined, size: 16),
                label: const Text('New Project'),
              ),
              OutlinedButton.icon(
                onPressed: a.openProject,
                icon: const Icon(Icons.folder_open_outlined, size: 16),
                label: const Text('Open Project'),
              ),
              OutlinedButton.icon(
                onPressed: a.openDataFile,
                icon: const Icon(Icons.file_open_outlined, size: 16),
                label: const Text('Open Data File'),
              ),
              OutlinedButton.icon(
                onPressed: a.newSqlConsole,
                icon: const Icon(Icons.terminal, size: 16),
                label: const Text('New SQL Console'),
              ),
            ],
          ),
          const SizedBox(height: HdsSpace.xxl),
          if (app.project != null) ...<Widget>[_CurrentProject(project: app.project!), const SizedBox(height: HdsSpace.xxl)],
          _RecentProjects(recent: app.recentProjects),
        ],
      ),
    );
  }
}

class _Section extends StatelessWidget {
  const _Section({required this.title, required this.child, this.actions = const <Widget>[]});

  final String title;
  final Widget child;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    // A Material (not a coloured box) so list tiles inside can paint ink.
    return Material(
      color: c.panel,
      shape: RoundedRectangleBorder(
        side: BorderSide(color: c.border),
        borderRadius: BorderRadius.circular(HdsSize.radius),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(title: title, actions: actions),
          child,
        ],
      ),
    );
  }
}

class _CurrentProject extends StatefulWidget {
  const _CurrentProject({required this.project});

  final ProjectSummary project;

  @override
  State<_CurrentProject> createState() => _CurrentProjectState();
}

class _CurrentProjectState extends State<_CurrentProject> {
  late Future<(List<DatasetRefDto>, List<SavedQueryDto>)> _contents;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _reload();
  }

  @override
  void didUpdateWidget(_CurrentProject old) {
    super.didUpdateWidget(old);
    if (old.project.path != widget.project.path) {
      _reload();
    }
  }

  void _reload() {
    final engine = AppScope.of(context).engine;
    _contents = Future.wait(<Future<Object>>[engine.projectDatasets(), engine.savedQueries()])
        .then((List<Object> r) => (r[0] as List<DatasetRefDto>, r[1] as List<SavedQueryDto>));
  }

  Future<void> _rename() async {
    final controller = TextEditingController(text: widget.project.name);
    final name = await showDialog<String>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: const Text('Rename project'),
        content: SizedBox(
          width: 380,
          child: TextField(controller: controller, autofocus: true, onSubmitted: (String v) => Navigator.pop(ctx, v)),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, controller.text), child: const Text('Rename')),
        ],
      ),
    );
    controller.dispose();
    if (name != null && name.trim().isNotEmpty && mounted) {
      await AppScope.of(context).app.renameProject(name);
    }
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final a = AppActions(context);
    final c = context.hds;
    final p = widget.project;
    return _Section(
      title: 'Open project',
      actions: <Widget>[
        ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: () => setState(_reload)),
        ToolbarIconButton(icon: Icons.drive_file_rename_outline, tooltip: 'Rename', onPressed: _rename),
        ToolbarIconButton(icon: Icons.fact_check_outlined, tooltip: 'Check integrity', onPressed: a.checkIntegrity),
        ToolbarIconButton(icon: Icons.backup_outlined, tooltip: 'Back up', onPressed: scope.app.backupProject),
        ToolbarIconButton(icon: Icons.save_as_outlined, tooltip: 'Save as…', onPressed: a.saveProjectAs),
        ToolbarIconButton(icon: Icons.close, tooltip: 'Close project', onPressed: scope.app.closeProject),
      ],
      child: Padding(
        padding: const EdgeInsets.all(HdsSpace.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(p.name, style: context.text.titleMedium),
            SelectableText(p.path, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
            const SizedBox(height: HdsSpace.md),
            FutureBuilder<(List<DatasetRefDto>, List<SavedQueryDto>)>(
              future: _contents,
              builder: (BuildContext context, AsyncSnapshot<(List<DatasetRefDto>, List<SavedQueryDto>)> snap) {
                if (snap.hasError) {
                  return Text(describeError(snap.error!), style: TextStyle(color: c.danger));
                }
                if (!snap.hasData) {
                  return const LinearProgressIndicator(minHeight: 2);
                }
                final (datasets, queries) = snap.data!;
                return Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Expanded(
                      child: _list<DatasetRefDto>(
                        context,
                        'Datasets (${datasets.length})',
                        datasets,
                        'Files you open while this project is open are listed here.',
                        (DatasetRefDto d) => ListTile(
                          dense: true,
                          leading: const Icon(Icons.table_chart_outlined, size: 16),
                          title: Text(d.name),
                          subtitle: Text(d.sourcePath, maxLines: 1, overflow: TextOverflow.ellipsis),
                          onTap: () {
                            scope.app.setWorkspace(Workspace.explorer);
                            scope.explorer.openFile(d.sourcePath);
                          },
                        ),
                      ),
                    ),
                    const SizedBox(width: HdsSpace.lg),
                    Expanded(
                      child: _list<SavedQueryDto>(
                        context,
                        'Saved queries (${queries.length})',
                        queries,
                        'Save queries from a SQL console to keep them with the project.',
                        (SavedQueryDto q) => ListTile(
                          dense: true,
                          leading: const Icon(Icons.description_outlined, size: 16),
                          title: Text(q.name),
                          subtitle: Text(q.sql.replaceAll('\n', ' '), maxLines: 1, overflow: TextOverflow.ellipsis),
                          onTap: () {
                            scope.app.setWorkspace(Workspace.explorer);
                            scope.explorer.openSqlConsole(initialSql: q.sql);
                          },
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ],
        ),
      ),
    );
  }

  Widget _list<T>(BuildContext context, String title, List<T> items, String empty, Widget Function(T) tile) {
    final c = context.hds;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(title, style: context.text.labelMedium),
        const SizedBox(height: HdsSpace.xs),
        if (items.isEmpty) Text(empty, style: context.text.bodySmall?.copyWith(color: c.textMuted)) else ...items.take(12).map(tile),
      ],
    );
  }
}

class _RecentProjects extends StatelessWidget {
  const _RecentProjects({required this.recent});

  final List<RecentProjectDto> recent;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context).app;
    final c = context.hds;
    return _Section(
      title: 'Recent projects',
      child: recent.isEmpty
          ? Padding(
              padding: const EdgeInsets.all(HdsSpace.lg),
              child: Text(
                'No recent projects. Create one to keep datasets, queries and history together.',
                style: TextStyle(color: c.textMuted),
              ),
            )
          : Column(
              children: <Widget>[
                for (final r in recent)
                  ListTile(
                    dense: true,
                    enabled: r.exists,
                    leading: Icon(r.exists ? Icons.folder_outlined : Icons.folder_off_outlined, size: 18),
                    title: Text(r.name),
                    subtitle: Text(r.exists ? r.path : '${r.path} (not found)', maxLines: 1, overflow: TextOverflow.ellipsis),
                    trailing: IconButton(
                      tooltip: 'Remove from list (the project is not deleted)',
                      icon: const Icon(Icons.close, size: 16),
                      onPressed: () => app.forgetRecent(r.path),
                    ),
                    onTap: r.exists ? () => app.openProject(r.path) : null,
                  ),
              ],
            ),
    );
  }
}
