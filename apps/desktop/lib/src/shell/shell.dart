import 'dart:async';
import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connections_page.dart';
import '../engine/engine.dart';
import '../explorer/explorer_page.dart';
import '../home/home_page.dart';
import '../settings/settings_page.dart';
import '../updates/update_controller.dart';
import '../updates/update_dialog.dart';
import 'actions.dart';
import 'commands.dart';

/// Main window: menu bar, activity rail, active workspace, status bar.
/// On narrow (mobile) layouts the rail becomes a bottom navigation bar.
class Shell extends StatefulWidget {
  const Shell({super.key});

  @override
  State<Shell> createState() => _ShellState();
}

class _WorkspaceInfo {
  const _WorkspaceInfo(this.workspace, this.label, this.icon, {this.plannedPhase});

  final Workspace workspace;
  final String label;
  final IconData icon;

  /// Set for workspaces not implemented yet; they are shown disabled.
  final String? plannedPhase;
}

const List<_WorkspaceInfo> _workspaces = <_WorkspaceInfo>[
  _WorkspaceInfo(Workspace.home, 'Project', Icons.home_outlined),
  _WorkspaceInfo(Workspace.explorer, 'Data Explorer', Icons.travel_explore),
  _WorkspaceInfo(Workspace.modeler, 'Data Modeler', Icons.account_tree_outlined, plannedPhase: 'Phase 5'),
  _WorkspaceInfo(Workspace.connections, 'Connection Manager', Icons.storage_outlined),
  _WorkspaceInfo(Workspace.sqlStudio, 'SQL Studio', Icons.code, plannedPhase: 'Phase 4'),
];

class _ShellState extends State<Shell> {
  StreamSubscription<Notice>? _notices;
  UpdateController? _updates;
  bool _updatePrompted = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final scope = AppScope.of(context);
    _notices ??= scope.app.notices.listen(_showNotice);
    if (!identical(_updates, scope.updates)) {
      _updates?.removeListener(_maybePromptUpdate);
      _updates = scope.updates..addListener(_maybePromptUpdate);
    }
    // The launch check may have finished before the shell was mounted.
    _maybePromptUpdate();
  }

  @override
  void dispose() {
    _notices?.cancel();
    _updates?.removeListener(_maybePromptUpdate);
    super.dispose();
  }

  void _showNotice(Notice n) {
    if (!mounted) {
      return;
    }
    final c = context.hds;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Row(
          children: <Widget>[
            Icon(n.isError ? Icons.error_outline : Icons.info_outline, size: 16, color: n.isError ? c.danger : Colors.white70),
            const SizedBox(width: HdsSpace.md),
            Expanded(child: Text(n.message)),
          ],
        ),
        duration: Duration(seconds: n.isError ? 8 : 4),
      ),
    );
  }

  /// Show the update notification once per launch when the automatic check
  /// finds an update (and the user has not asked to be reminded later).
  void _maybePromptUpdate() {
    final updates = _updates;
    if (!mounted || updates == null) {
      return;
    }
    final s = updates.status;
    if (!_updatePrompted && s != null && updates.updateAvailable && s.shouldNotify) {
      _updatePrompted = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) {
          showUpdateDialog(context);
        }
      });
    }
  }

  List<AppCommand> _commands(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final a = AppActions(context);
    final hasProject = app.project != null;
    final commands = <AppCommand>[
      AppCommand(
        id: 'file.open',
        category: 'File',
        label: 'Open Data File…',
        shortcut: primary(LogicalKeyboardKey.keyO),
        run: a.openDataFile,
      ),
      AppCommand(
        id: 'sql.new',
        category: 'File',
        label: 'New SQL Console',
        shortcut: primary(LogicalKeyboardKey.keyT),
        run: a.newSqlConsole,
      ),
      AppCommand(
        id: 'project.new',
        category: 'Project',
        label: 'New Project…',
        shortcut: primary(LogicalKeyboardKey.keyN, shift: true),
        run: a.newProject,
      ),
      AppCommand(
        id: 'project.open',
        category: 'Project',
        label: 'Open Project…',
        shortcut: primary(LogicalKeyboardKey.keyO, shift: true),
        run: a.openProject,
      ),
      AppCommand(id: 'project.saveAs', category: 'Project', label: 'Save Project As…', enabled: hasProject, run: a.saveProjectAs),
      AppCommand(id: 'project.backup', category: 'Project', label: 'Back Up Project', enabled: hasProject, run: app.backupProject),
      AppCommand(id: 'project.check', category: 'Project', label: 'Check Project Integrity', enabled: hasProject, run: a.checkIntegrity),
      AppCommand(id: 'project.close', category: 'Project', label: 'Close Project', enabled: hasProject, run: app.closeProject),
      AppCommand(
        id: 'tab.close',
        category: 'View',
        label: 'Close Tab',
        shortcut: primary(LogicalKeyboardKey.keyW),
        enabled: app.workspace == Workspace.explorer && scope.explorer.activeTab != null,
        run: scope.explorer.closeActive,
      ),
      AppCommand(
        id: 'view.home',
        category: 'View',
        label: 'Go to Project',
        shortcut: primary(LogicalKeyboardKey.digit1),
        run: () => app.setWorkspace(Workspace.home),
      ),
      AppCommand(
        id: 'view.explorer',
        category: 'View',
        label: 'Go to Data Explorer',
        shortcut: primary(LogicalKeyboardKey.digit2),
        run: () => app.setWorkspace(Workspace.explorer),
      ),
      AppCommand(
        id: 'view.connections',
        category: 'View',
        label: 'Go to Connection Manager',
        shortcut: primary(LogicalKeyboardKey.digit3),
        run: () => app.setWorkspace(Workspace.connections),
      ),
      AppCommand(
        id: 'conn.new',
        category: 'File',
        label: 'New Connection…',
        run: () {
          app.setWorkspace(Workspace.connections);
          newConnection(context, scope.connections);
        },
      ),
      AppCommand(
        id: 'view.settings',
        category: 'View',
        label: 'Settings',
        shortcut: primary(LogicalKeyboardKey.comma),
        run: () => app.setWorkspace(Workspace.settings),
      ),
      AppCommand(id: 'view.theme.dark', category: 'View', label: 'Theme: Dark', run: () => app.setThemeMode(ThemeMode.dark)),
      AppCommand(id: 'view.theme.light', category: 'View', label: 'Theme: Light', run: () => app.setThemeMode(ThemeMode.light)),
      AppCommand(id: 'view.theme.system', category: 'View', label: 'Theme: Follow System', run: () => app.setThemeMode(ThemeMode.system)),
      AppCommand(
        id: 'net.offline',
        category: 'Network',
        label: app.network.offlineMode ? 'Disable Offline Mode' : 'Enable Offline Mode',
        run: () => app.setOfflineMode(!app.network.offlineMode),
      ),
      AppCommand(
        id: 'help.updates',
        category: 'Help',
        label: 'Check for Updates…',
        enabled: !app.network.offlineMode,
        run: a.checkForUpdates,
      ),
      AppCommand(id: 'help.about', category: 'Help', label: 'About handu Data Studio', run: a.showAbout),
    ];
    return <AppCommand>[for (final c in commands) c.guarded((Object e) => app.notify(describeError(e), isError: true))];
  }

  Map<ShortcutActivator, VoidCallback> _bindings(List<AppCommand> commands) => <ShortcutActivator, VoidCallback>{
    for (final c in commands)
      if (c.shortcut != null && c.enabled) c.shortcut!: c.run,
    primary(LogicalKeyboardKey.keyP, shift: true): () => showCommandPalette(context, commands),
    primary(LogicalKeyboardKey.keyK): () => showCommandPalette(context, commands),
  };

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.updates, scope.explorer, scope.connections]),
      builder: (BuildContext context, _) {
        final commands = _commands(context);
        return LayoutBuilder(
          builder: (BuildContext context, BoxConstraints box) {
            final narrow = box.maxWidth < 720;
            final body = Scaffold(
              body: CallbackShortcuts(
                bindings: _bindings(commands),
                child: FocusScope(
                  autofocus: true,
                  child: Column(
                    children: <Widget>[
                      if (!narrow && !Platform.isMacOS) _MenuBar(commands: commands),
                      Expanded(
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            if (!narrow) const _ActivityRail(),
                            Expanded(child: _workspaceBody(scope.app.workspace)),
                          ],
                        ),
                      ),
                      if (!narrow) const _StatusBar(),
                    ],
                  ),
                ),
              ),
              bottomNavigationBar: narrow ? const _BottomNav() : null,
            );
            if (Platform.isMacOS) {
              return PlatformMenuBar(menus: _platformMenus(commands), child: body);
            }
            return body;
          },
        );
      },
    );
  }

  Widget _workspaceBody(Workspace w) => switch (w) {
    Workspace.home => const HomePage(),
    Workspace.explorer => const ExplorerPage(),
    Workspace.connections => const ConnectionsPage(),
    Workspace.settings => const SettingsPage(),
    // Disabled in navigation; never selected.
    Workspace.modeler || Workspace.sqlStudio => const HomePage(),
  };

  List<PlatformMenuItem> _platformMenus(List<AppCommand> commands) {
    PlatformMenu menu(String label, String category) => PlatformMenu(
      label: label,
      menus: <PlatformMenuItem>[
        for (final c in commands.where((AppCommand c) => c.category == category))
          PlatformMenuItem(label: c.label, shortcut: c.shortcut, onSelected: c.enabled ? c.run : null),
      ],
    );
    return <PlatformMenuItem>[
      const PlatformMenu(
        label: 'handu Data Studio',
        menus: <PlatformMenuItem>[PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.quit)],
      ),
      menu('File', 'File'),
      menu('Project', 'Project'),
      menu('View', 'View'),
      menu('Network', 'Network'),
      menu('Help', 'Help'),
    ];
  }
}

class _MenuBar extends StatelessWidget {
  const _MenuBar({required this.commands});

  final List<AppCommand> commands;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget menu(String label, String category) => SubmenuButton(
      menuChildren: <Widget>[
        for (final cmd in commands.where((AppCommand x) => x.category == category))
          MenuItemButton(onPressed: cmd.enabled ? cmd.run : null, shortcut: cmd.shortcut, child: Text(cmd.label)),
      ],
      child: Text(label),
    );
    return Container(
      height: 30,
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Expanded(
            child: MenuBar(
              style: const MenuStyle(
                elevation: WidgetStatePropertyAll(0),
                backgroundColor: WidgetStatePropertyAll(Colors.transparent),
                padding: WidgetStatePropertyAll(EdgeInsets.zero),
              ),
              children: <Widget>[
                menu('File', 'File'),
                menu('Project', 'Project'),
                menu('View', 'View'),
                menu('Network', 'Network'),
                menu('Help', 'Help'),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _ActivityRail extends StatelessWidget {
  const _ActivityRail();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final c = context.hds;
    Widget item(IconData icon, String label, bool selected, VoidCallback? onTap, {bool badge = false}) => Tooltip(
      message: label,
      preferBelow: false,
      child: Semantics(
        button: true,
        selected: selected,
        enabled: onTap != null,
        label: label,
        child: InkWell(
          onTap: onTap,
          child: Container(
            height: 44,
            decoration: BoxDecoration(
              border: Border(left: BorderSide(color: selected ? c.accent : Colors.transparent, width: 2)),
            ),
            child: Badge(
              isLabelVisible: badge,
              smallSize: 7,
              backgroundColor: c.accent,
              alignment: const AlignmentDirectional(0.45, -0.45),
              child: Icon(icon, size: 21, color: onTap == null ? c.textMuted.withValues(alpha: 0.35) : (selected ? c.accent : c.textMuted)),
            ),
          ),
        ),
      ),
    );
    return Container(
      width: HdsSize.activityRailWidth,
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(right: BorderSide(color: c.border)),
      ),
      child: Column(
        children: <Widget>[
          const SizedBox(height: HdsSpace.xs),
          for (final w in _workspaces)
            item(
              w.icon,
              w.plannedPhase == null ? w.label : '${w.label} — planned for ${w.plannedPhase}',
              scope.app.workspace == w.workspace,
              w.plannedPhase == null ? () => scope.app.setWorkspace(w.workspace) : null,
            ),
          const Spacer(),
          item(
            Icons.settings_outlined,
            'Settings',
            scope.app.workspace == Workspace.settings,
            () => scope.app.setWorkspace(Workspace.settings),
            badge: scope.updates.updateAvailable,
          ),
          const SizedBox(height: HdsSpace.xs),
        ],
      ),
    );
  }
}

class _BottomNav extends StatelessWidget {
  const _BottomNav();

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context).app;
    const items = <(Workspace, String, IconData)>[
      (Workspace.home, 'Project', Icons.home_outlined),
      (Workspace.explorer, 'Explorer', Icons.travel_explore),
      (Workspace.connections, 'Connections', Icons.storage_outlined),
      (Workspace.settings, 'Settings', Icons.settings_outlined),
    ];
    final index = items.indexWhere(((Workspace, String, IconData) i) => i.$1 == app.workspace);
    return NavigationBar(
      height: 60,
      selectedIndex: index < 0 ? 0 : index,
      onDestinationSelected: (int i) => app.setWorkspace(items[i].$1),
      destinations: <Widget>[for (final i in items) NavigationDestination(icon: Icon(i.$3), label: i.$2)],
    );
  }
}

class _StatusBar extends StatelessWidget {
  const _StatusBar();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final c = context.hds;
    final info = scope.engine.appInfo();
    return ListenableBuilder(
      listenable: scope.connections,
      builder: (BuildContext context, _) => HdsStatusBar(
        leading: <Widget>[
          StatusItem(
            icon: app.project == null ? Icons.folder_off_outlined : Icons.folder_outlined,
            text: app.project?.name ?? 'No project',
            tooltip: app.project?.path,
          ),
          if (app.busy) const SizedBox(width: 60, child: LinearProgressIndicator(minHeight: 2)),
          if (scope.explorer.opening) const StatusItem(icon: Icons.hourglass_top, text: 'Opening…'),
          if (scope.connections.sessions.isNotEmpty)
            StatusItem(
              icon: Icons.storage_outlined,
              text: '${scope.connections.sessions.length} connection(s) open',
              color: scope.connections.health.values.any((SessionStatusDto h) => !h.healthy) ? c.danger : null,
              onTap: () => app.setWorkspace(Workspace.connections),
            ),
        ],
        trailing: <Widget>[
          if (scope.updates.updateAvailable)
            StatusItem(
              icon: Icons.system_update_alt,
              text: 'Update ${scope.updates.status?.latestVersion ?? ''} available',
              color: c.accent,
              onTap: () => showUpdateDialog(context),
            ),
          StatusItem(
            icon: app.network.offlineMode ? Icons.cloud_off : Icons.lan_outlined,
            text: app.network.offlineMode ? 'Offline mode' : 'Local',
            color: app.network.offlineMode ? c.warning : null,
            tooltip: app.network.offlineMode
                ? 'Offline mode: no application-initiated network traffic.'
                : 'No telemetry. Network is used only for your database connections and update checks.',
            onTap: () => app.setWorkspace(Workspace.settings),
          ),
          StatusItem(text: 'DuckDB ${info.duckdbVersion}'),
          StatusItem(text: 'v${info.version}'),
        ],
      ),
    );
  }
}
