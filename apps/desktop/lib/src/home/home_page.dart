import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connections_page.dart';
import '../engine/engine.dart';
import '../modeler/modeler_dialogs.dart';
import '../prep/prep_page.dart';
import '../shell/actions.dart';

/// Start page. Without a project: a welcome with the main actions and recent
/// projects. With a project: an overview of what it holds (datasets, saved
/// queries, models, recipes, connections), quick actions and recent work.
/// Every figure comes from the engine; nothing is a placeholder.
class HomePage extends StatelessWidget {
  const HomePage({super.key});

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.modeler, scope.prep, scope.connections]),
      builder: (BuildContext context, _) => _build(context),
    );
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final c = context.hds;
    if (!scope.connections.loaded && !scope.connections.loading) {
      // Loading notifies listeners, which must not happen during a build.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        final conns = scope.connections;
        if (!conns.loaded && !conns.loading) {
          unawaited(conns.load());
        }
      });
    }
    final project = app.project;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (project != null) _ProjectHeader(project: project) else const _WelcomeHeader(),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                final wide = box.maxWidth >= 1100;
                return ListView(
                  padding: const EdgeInsets.all(HdsSpace.xxl),
                  children: <Widget>[
                    Center(
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 1320),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            if (project != null) ...<Widget>[const _ProjectStats(), const SizedBox(height: HdsSpace.xxl)],
                            const _SectionTitle(title: 'Start', subtitle: 'Common tasks. Everything stays on this computer.'),
                            const SizedBox(height: HdsSpace.md),
                            _QuickActions(hasProject: project != null),
                            const SizedBox(height: HdsSpace.xxl),
                            if (wide)
                              Row(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Expanded(flex: 3, child: _mainColumn(project)),
                                  const SizedBox(width: HdsSpace.xl),
                                  const Expanded(flex: 2, child: _EnvironmentCard()),
                                ],
                              )
                            else ...<Widget>[_mainColumn(project), const SizedBox(height: HdsSpace.xl), const _EnvironmentCard()],
                          ],
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  Widget _mainColumn(ProjectSummary? project) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: <Widget>[
      if (project != null) ...<Widget>[_ProjectContents(project: project), const SizedBox(height: HdsSpace.xl)],
      const _RecentProjects(),
    ],
  );
}

class _SectionTitle extends StatelessWidget {
  const _SectionTitle({required this.title, this.subtitle});

  final String title;
  final String? subtitle;

  @override
  Widget build(BuildContext context) => Row(
    crossAxisAlignment: CrossAxisAlignment.end,
    children: <Widget>[
      Text(title, style: context.text.titleMedium),
      if (subtitle != null) ...<Widget>[
        const SizedBox(width: HdsSpace.md),
        Flexible(
          child: Text(
            subtitle!,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
          ),
        ),
      ],
    ],
  );
}

/// Header when no project is open.
class _WelcomeHeader extends StatelessWidget {
  const _WelcomeHeader();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final info = scope.engine.appInfo();
    final a = AppActions(context);
    final c = context.hds;
    return Container(
      padding: const EdgeInsets.fromLTRB(HdsSpace.xxl, HdsSpace.xxl, HdsSpace.xxl, HdsSpace.xl),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      // Narrow workspaces put the buttons under the text; beside it the text
      // would be squeezed into a tall column.
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints box) {
          final text = Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Text('Welcome to ${info.name}', style: context.text.headlineSmall),
              const SizedBox(height: HdsSpace.xs),
              Text(
                info.tagline,
                style: context.text.bodyLarge?.copyWith(color: c.accent, fontWeight: FontWeight.w600),
              ),
              const SizedBox(height: HdsSpace.sm),
              Text(
                'A local-first workbench for files and databases: explore data, write SQL, prepare datasets and design models. '
                'Projects keep your datasets, queries, models and recipes together in one folder.',
                style: context.text.bodyMedium?.copyWith(color: c.textMuted, height: 1.5),
              ),
            ],
          );
          final buttons = Wrap(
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
            ],
          );
          if (box.maxWidth < 760) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                text,
                const SizedBox(height: HdsSpace.lg),
                buttons,
              ],
            );
          }
          return Row(
            children: <Widget>[
              Expanded(child: text),
              const SizedBox(width: HdsSpace.xxl),
              buttons,
            ],
          );
        },
      ),
    );
  }
}

class _ProjectHeader extends StatelessWidget {
  const _ProjectHeader({required this.project});

  final ProjectSummary project;

  Future<void> _rename(BuildContext context) async {
    final controller = TextEditingController(text: project.name);
    final name = await showDialog<String>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: const Text('Rename project'),
        content: SizedBox(
          width: 380,
          child: TextField(
            controller: controller,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Name'),
            onSubmitted: (String v) => Navigator.pop(ctx, v),
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, controller.text), child: const Text('Rename')),
        ],
      ),
    );
    controller.dispose();
    if (name != null && name.trim().isNotEmpty && context.mounted) {
      await AppScope.of(context).app.renameProject(name);
    }
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final a = AppActions(context);
    return WorkspaceHeader(
      icon: Icons.folder_open_outlined,
      title: project.name,
      subtitle: project.path,
      actions: <Widget>[
        ToolbarButton(icon: Icons.drive_file_rename_outline, label: 'Rename', onPressed: () => _rename(context)),
        ToolbarButton(icon: Icons.fact_check_outlined, label: 'Check integrity', onPressed: a.checkIntegrity),
        ToolbarButton(icon: Icons.backup_outlined, label: 'Back up', onPressed: scope.app.backupProject),
        ToolbarButton(icon: Icons.save_as_outlined, label: 'Save as…', onPressed: a.saveProjectAs),
        ToolbarButton(icon: Icons.close, label: 'Close project', tooltip: 'Close project', onPressed: scope.app.closeProject),
      ],
    );
  }
}

/// Counts of what the project holds; each opens its workspace.
class _ProjectStats extends StatelessWidget {
  const _ProjectStats();

  // A const widget is not rebuilt with its parent, so it listens itself.
  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.modeler, scope.prep, scope.connections, scope.sqlStudio]),
      builder: (BuildContext context, _) => _build(context),
    );
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    String count(int n, bool loaded) => loaded ? '$n' : '…';
    final conns = scope.connections;
    final tiles = <Widget>[
      StatTile(
        label: 'Data models',
        value: count(scope.modeler.models.length, scope.modeler.listLoaded),
        icon: Icons.schema_outlined,
        caption: 'Data Modeler',
        onTap: () => app.setWorkspace(Workspace.modeler),
      ),
      StatTile(
        label: 'Preparation recipes',
        value: count(scope.prep.recipes.length, scope.prep.listLoaded),
        icon: Icons.auto_fix_high_outlined,
        caption: 'Data Preparation',
        onTap: () => app.setWorkspace(Workspace.prep),
      ),
      StatTile(
        label: 'Saved connections',
        value: count(conns.connections.length, conns.loaded),
        icon: Icons.storage_outlined,
        caption: conns.sessions.isEmpty ? 'None open' : '${conns.sessions.length} open now',
        onTap: () => app.setWorkspace(Workspace.connections),
      ),
      StatTile(
        label: 'SQL Studio tabs',
        value: '${scope.sqlStudio.tabs.length}',
        icon: Icons.code,
        caption: 'Open in this session',
        onTap: () => app.setWorkspace(Workspace.sqlStudio),
      ),
    ];
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints box) {
        final perRow = box.maxWidth >= 1000 ? 4 : 2;
        final width = (box.maxWidth - HdsSpace.lg * (perRow - 1)) / perRow;
        return Wrap(
          spacing: HdsSpace.lg,
          runSpacing: HdsSpace.lg,
          children: <Widget>[for (final t in tiles) SizedBox(width: width, child: t)],
        );
      },
    );
  }
}

class _QuickAction {
  const _QuickAction(this.icon, this.title, this.description, this.onTap, {this.disabledReason});

  final IconData icon;
  final String title;
  final String description;
  final VoidCallback? onTap;
  final String? disabledReason;
}

class _QuickActions extends StatelessWidget {
  const _QuickActions({required this.hasProject});

  final bool hasProject;

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final a = AppActions(context);
    const needsProject = 'Open or create a project first';
    final actions = <_QuickAction>[
      _QuickAction(Icons.file_open_outlined, 'Open Data File', 'CSV, Parquet, JSON, Excel, SQLite or DuckDB files', a.openDataFile),
      _QuickAction(Icons.code, 'New SQL Query', 'Query local files or a connected database in SQL Studio', () {
        app.setWorkspace(Workspace.sqlStudio);
        scope.sqlStudio.newTab();
      }),
      _QuickAction(Icons.terminal, 'New SQL Console', 'A DuckDB console next to your files in the Data Explorer', a.newSqlConsole),
      _QuickAction(Icons.add_link, 'New Connection', 'PostgreSQL, MySQL, MariaDB, SQLite or DuckDB', () {
        app.setWorkspace(Workspace.connections);
        unawaited(newConnection(context, scope.connections));
      }),
      _QuickAction(
        Icons.auto_fix_high_outlined,
        'New Recipe',
        'Clean, reshape and combine a file step by step',
        hasProject
            ? () {
                app.setWorkspace(Workspace.prep);
                unawaited(newRecipeFlow(context, scope.prep));
              }
            : null,
        disabledReason: needsProject,
      ),
      _QuickAction(
        Icons.schema_outlined,
        'New Data Model',
        'Design tables and relationships, then generate DDL',
        hasProject
            ? () async {
                final r = await askNewModel(context);
                if (r != null) {
                  app.setWorkspace(Workspace.modeler);
                  await scope.modeler.create(r.$1, r.$2);
                }
              }
            : null,
        disabledReason: needsProject,
      ),
    ];
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints box) {
        final perRow = box.maxWidth >= 1200
            ? 6
            : box.maxWidth >= 800
            ? 3
            : 2;
        final width = (box.maxWidth - HdsSpace.lg * (perRow - 1)) / perRow;
        return Wrap(
          spacing: HdsSpace.lg,
          runSpacing: HdsSpace.lg,
          children: <Widget>[
            for (final q in actions)
              SizedBox(
                width: width,
                height: 118,
                child: _ActionCard(action: q),
              ),
          ],
        );
      },
    );
  }
}

class _ActionCard extends StatelessWidget {
  const _ActionCard({required this.action});

  final _QuickAction action;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final enabled = action.onTap != null;
    final card = Material(
      color: c.panel,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.md),
        side: BorderSide(color: c.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: action.onTap,
        hoverColor: c.hover,
        child: Opacity(
          opacity: enabled ? 1 : 0.55,
          child: Padding(
            padding: const EdgeInsets.all(HdsSpace.lg + 2),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                IconTile(icon: action.icon, size: 30),
                const SizedBox(height: HdsSpace.md),
                Text(action.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.xxs),
                Expanded(
                  child: Text(
                    enabled ? action.description : (action.disabledReason ?? action.description),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: context.text.bodySmall?.copyWith(color: c.textMuted, height: 1.35),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    return Semantics(button: true, enabled: enabled, child: card);
  }
}

/// The open project's datasets and saved queries.
class _ProjectContents extends StatefulWidget {
  const _ProjectContents({required this.project});

  final ProjectSummary project;

  @override
  State<_ProjectContents> createState() => _ProjectContentsState();
}

class _ProjectContentsState extends State<_ProjectContents> {
  late Future<(List<DatasetRefDto>, List<SavedQueryDto>)> _contents;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _reload();
  }

  @override
  void didUpdateWidget(_ProjectContents old) {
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

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final c = context.hds;
    return FutureBuilder<(List<DatasetRefDto>, List<SavedQueryDto>)>(
      future: _contents,
      builder: (BuildContext context, AsyncSnapshot<(List<DatasetRefDto>, List<SavedQueryDto>)> snap) {
        if (snap.hasError) {
          return SectionCard(
            title: 'Project contents',
            child: Text(describeError(snap.error!), style: TextStyle(color: c.danger)),
          );
        }
        final data = snap.data;
        final datasets = data?.$1 ?? const <DatasetRefDto>[];
        final queries = data?.$2 ?? const <SavedQueryDto>[];
        final refresh = ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: () => setState(_reload));
        Widget body(List<Widget> rows, String empty) {
          if (data == null) {
            return const Padding(padding: EdgeInsets.all(HdsSpace.lg), child: HdsActivityBar());
          }
          if (rows.isEmpty) {
            return Padding(
              padding: const EdgeInsets.all(HdsSpace.lg),
              child: Text(empty, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
            );
          }
          return Column(children: rows);
        }

        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            SectionCard(
              title: 'Datasets (${datasets.length})',
              description: 'Files opened while this project is open',
              icon: Icons.table_chart_outlined,
              trailing: <Widget>[refresh],
              padding: EdgeInsets.zero,
              child: body(<Widget>[
                for (final d in datasets.take(10))
                  _ListRow(
                    icon: Icons.table_chart_outlined,
                    title: d.name,
                    subtitle: d.sourcePath,
                    trailing: StatusBadge(label: d.format.toUpperCase()),
                    onTap: () {
                      scope.app.setWorkspace(Workspace.explorer);
                      unawaited(scope.explorer.openFile(d.sourcePath));
                    },
                  ),
              ], 'Files you open while this project is open are listed here.'),
            ),
            const SizedBox(height: HdsSpace.xl),
            SectionCard(
              title: 'Saved queries (${queries.length})',
              description: 'Queries kept with the project',
              icon: Icons.bookmark_border,
              padding: EdgeInsets.zero,
              child: body(<Widget>[
                for (final q in queries.take(10))
                  _ListRow(
                    icon: Icons.description_outlined,
                    title: q.name,
                    subtitle: q.sql.replaceAll('\n', ' '),
                    trailing: Text(describeTime(q.updatedAt), style: context.text.bodySmall?.copyWith(color: c.textSubtle)),
                    onTap: () {
                      scope.app.setWorkspace(Workspace.explorer);
                      scope.explorer.openSqlConsole(initialSql: q.sql);
                    },
                  ),
              ], 'Save queries from SQL Studio or a SQL console to keep them with the project.'),
            ),
          ],
        );
      },
    );
  }
}

class _ListRow extends StatelessWidget {
  const _ListRow({required this.icon, required this.title, required this.subtitle, this.trailing, this.onTap, this.enabled = true});

  final IconData icon;
  final String title;
  final String subtitle;
  final Widget? trailing;
  final VoidCallback? onTap;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return InkWell(
      onTap: enabled ? onTap : null,
      hoverColor: c.hover,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl, vertical: HdsSpace.md),
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: c.border.withValues(alpha: 0.6))),
        ),
        child: Opacity(
          opacity: enabled ? 1 : 0.55,
          child: Row(
            children: <Widget>[
              Icon(icon, size: 16, color: c.textMuted),
              const SizedBox(width: HdsSpace.lg),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w500),
                    ),
                    Text(
                      subtitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodySmall?.copyWith(color: c.textMuted),
                    ),
                  ],
                ),
              ),
              if (trailing != null) ...<Widget>[const SizedBox(width: HdsSpace.md), trailing!],
            ],
          ),
        ),
      ),
    );
  }
}

class _RecentProjects extends StatelessWidget {
  const _RecentProjects();

  // A const widget is not rebuilt with its parent, so it listens itself.
  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: Listenable.merge(<Listenable>[scope.app]), builder: (BuildContext context, _) => _build(context));
  }

  Widget _build(BuildContext context) {
    final app = AppScope.of(context).app;
    final c = context.hds;
    final recent = app.recentProjects;
    return SectionCard(
      title: 'Recent projects',
      description: 'Projects opened on this computer',
      icon: Icons.history,
      padding: EdgeInsets.zero,
      child: recent.isEmpty
          ? Padding(
              padding: const EdgeInsets.all(HdsSpace.lg),
              child: Text(
                'No recent projects. Create one to keep datasets, queries, models and recipes together.',
                style: context.text.bodySmall?.copyWith(color: c.textMuted),
              ),
            )
          : Column(
              children: <Widget>[
                for (final r in recent)
                  _ListRow(
                    icon: r.exists ? Icons.folder_outlined : Icons.folder_off_outlined,
                    title: r.name,
                    subtitle: r.exists ? r.path : '${r.path} (not found)',
                    enabled: r.exists,
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (app.project?.path == r.path) ...<Widget>[
                          const StatusBadge(label: 'Open', tone: HdsTone.success, dot: true),
                          const SizedBox(width: HdsSpace.md),
                        ],
                        Text(describeTime(r.lastOpenedAt), style: context.text.bodySmall?.copyWith(color: c.textSubtle)),
                        const SizedBox(width: HdsSpace.xs),
                        ToolbarIconButton(
                          icon: Icons.close,
                          tooltip: 'Remove from list (the project is not deleted)',
                          onPressed: () => app.forgetRecent(r.path),
                        ),
                      ],
                    ),
                    onTap: () => app.openProject(r.path),
                  ),
              ],
            ),
    );
  }
}

/// Facts about this installation: engine, network policy and credentials.
class _EnvironmentCard extends StatelessWidget {
  const _EnvironmentCard();

  // A const widget is not rebuilt with its parent, so it listens itself.
  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.connections]),
      builder: (BuildContext context, _) => _build(context),
    );
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final info = scope.engine.appInfo();
    final creds = scope.connections.credentials;
    final offline = app.network.offlineMode;
    return SectionCard(
      title: 'Environment',
      description: 'This installation and its network policy',
      icon: Icons.verified_user_outlined,
      trailing: <Widget>[TextButton(onPressed: () => app.setWorkspace(Workspace.settings), child: const Text('Settings'))],
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Wrap(
            spacing: HdsSpace.sm,
            runSpacing: HdsSpace.sm,
            children: <Widget>[
              StatusBadge(
                label: offline ? 'Offline mode' : 'Online for your connections',
                tone: offline ? HdsTone.warning : HdsTone.success,
                dot: true,
              ),
              const StatusBadge(label: 'No telemetry', icon: Icons.visibility_off_outlined),
              const StatusBadge(label: 'No accounts', icon: Icons.person_off_outlined),
            ],
          ),
          const SizedBox(height: HdsSpace.lg),
          KeyValueTable(
            labelWidth: 140,
            rows: <(String, String)>[
              ('Version', '${info.version} (${info.os}/${info.arch})'),
              ('Analytical engine', 'DuckDB ${info.duckdbVersion}'),
              ('Remote databases', app.network.blockDatabaseConnections ? 'Blocked' : 'Allowed'),
              ('Update checks', offline || !app.network.updateChecksEnabled ? 'Off' : 'GitHub Releases only'),
              ('Credential store', creds == null ? 'Checking…' : _credentialText(creds)),
            ],
          ),
        ],
      ),
    );
  }

  static String _credentialText(CredentialStatusDto s) {
    if (s.osVaultAvailable) {
      return s.osVaultName.isEmpty ? 'Operating system vault' : s.osVaultName;
    }
    if (s.fileVaultExists) {
      return s.fileVaultUnlocked ? 'Encrypted file (unlocked)' : 'Encrypted file (locked)';
    }
    return 'No vault found; encrypted file not set up';
  }
}
