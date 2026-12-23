import 'dart:async';
import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/notifications.dart';
import '../app/scope.dart';
import '../catalog/catalog_page.dart';
import '../connections/connections_page.dart';
import '../engine/engine.dart';
import '../explorer/explorer_page.dart';
import '../home/home_page.dart';
import '../modeler/modeler_page.dart';
import '../pipelines/pipelines_page.dart';
import '../source_control/source_control_page.dart';
import '../notebooks/notebook_page.dart';
import '../scheduler/scheduler_page.dart';
import '../warehouse/warehouse_page.dart';
import '../prep/prep_page.dart';
import '../sql_studio/sql_studio_page.dart';
import '../settings/settings_page.dart';
import '../updates/update_controller.dart';
import '../updates/update_dialog.dart';
import 'actions.dart';
import 'brand.dart';
import 'commands.dart';
import 'window_frame.dart';

/// Main window: menu bar, navigation sidebar, active workspace, Messages
/// panel and status bar. On narrow (mobile) layouts the sidebar becomes a
/// bottom navigation bar.
class Shell extends StatefulWidget {
  const Shell({super.key});

  @override
  State<Shell> createState() => _ShellState();
}

class _WorkspaceInfo {
  const _WorkspaceInfo(this.workspace, this.label, this.icon);

  final Workspace workspace;
  final String label;
  final IconData icon;
}

/// Navigation groups. Only implemented workspaces are listed; planned ones
/// are left out until they work.
const List<(String, List<_WorkspaceInfo>)> _navGroups = <(String, List<_WorkspaceInfo>)>[
  (
    'Work',
    <_WorkspaceInfo>[
      _WorkspaceInfo(Workspace.home, 'Project', Icons.home_outlined),
      _WorkspaceInfo(Workspace.explorer, 'Data Explorer', Icons.travel_explore),
      _WorkspaceInfo(Workspace.sqlStudio, 'SQL Studio', Icons.code),
      _WorkspaceInfo(Workspace.notebooks, 'Notebooks', Icons.menu_book_outlined),
      _WorkspaceInfo(Workspace.prep, 'Data Preparation', Icons.auto_fix_high_outlined),
      _WorkspaceInfo(Workspace.pipelines, 'Pipelines', Icons.account_tree_outlined),
      _WorkspaceInfo(Workspace.scheduler, 'Schedules', Icons.schedule),
      _WorkspaceInfo(Workspace.modeler, 'Data Modeler', Icons.schema_outlined),
    ],
  ),
  ('Project', <_WorkspaceInfo>[_WorkspaceInfo(Workspace.sourceControl, 'Source Control', Icons.commit)]),
  (
    'Sources',
    <_WorkspaceInfo>[
      _WorkspaceInfo(Workspace.connections, 'Connections', Icons.storage_outlined),
      _WorkspaceInfo(Workspace.warehouse, 'Warehouse', Icons.warehouse_outlined),
    ],
  ),
  ('Governance', <_WorkspaceInfo>[_WorkspaceInfo(Workspace.catalog, 'Catalogue', Icons.manage_search)]),
];

class _ShellState extends State<Shell> {
  StreamSubscription<Notice>? _notices;
  UpdateController? _updates;
  bool _updatePrompted = false;

  /// Keeps the workspace's state when the Messages panel opens or closes
  /// and the surrounding layout changes.
  final GlobalKey _workspaceKey = GlobalKey(debugLabel: 'workspace');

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
            Icon(
              n.isError ? Icons.error_outline : Icons.info_outline,
              size: 16,
              color: n.isError ? c.danger : Theme.of(context).colorScheme.onInverseSurface.withValues(alpha: 0.75),
            ),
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

  bool _hasTabs(Workspace w) => w == Workspace.explorer || w == Workspace.sqlStudio;

  void _cycleTab(AppScope scope, Workspace w, int delta) {
    if (w == Workspace.explorer) {
      scope.explorer.activateRelative(delta);
    } else if (w == Workspace.sqlStudio) {
      scope.sqlStudio.activateRelative(delta);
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
        id: 'sqlStudio.new',
        category: 'File',
        label: 'New SQL Studio Query',
        shortcut: primary(LogicalKeyboardKey.keyT, shift: true),
        run: () {
          app.setWorkspace(Workspace.sqlStudio);
          scope.sqlStudio.newTab();
        },
      ),
      AppCommand(
        id: 'prep.new',
        category: 'File',
        label: 'New Data Preparation Recipe…',
        enabled: hasProject,
        run: () {
          app.setWorkspace(Workspace.prep);
          return newRecipeFlow(context, scope.prep);
        },
      ),
      AppCommand(
        id: 'pipelines.new',
        category: 'File',
        label: 'New Pipeline…',
        enabled: hasProject,
        run: () {
          app.setWorkspace(Workspace.pipelines);
          return newPipelineFlow(context, scope.pipelines);
        },
      ),
      AppCommand(
        id: 'tab.close',
        category: 'View',
        label: 'Close Tab',
        shortcut: primary(LogicalKeyboardKey.keyW),
        enabled:
            (app.workspace == Workspace.explorer && scope.explorer.activeTab != null) ||
            (app.workspace == Workspace.sqlStudio && scope.sqlStudio.active != null),
        run: () async {
          final sqlTab = scope.sqlStudio.active;
          if (app.workspace == Workspace.sqlStudio && sqlTab != null) {
            await closeSqlTab(context, scope.sqlStudio, sqlTab);
          } else {
            await scope.explorer.closeActive();
          }
        },
      ),
      AppCommand(
        id: 'tab.next',
        category: 'View',
        label: 'Next Tab',
        // Ctrl+Tab on every platform (Cmd+Tab belongs to macOS).
        shortcut: const SingleActivator(LogicalKeyboardKey.tab, control: true),
        // Not tied to the tab count: the shell does not rebuild on every SQL Studio change.
        enabled: _hasTabs(app.workspace),
        run: () => _cycleTab(scope, app.workspace, 1),
      ),
      AppCommand(
        id: 'tab.previous',
        category: 'View',
        label: 'Previous Tab',
        shortcut: const SingleActivator(LogicalKeyboardKey.tab, control: true, shift: true),
        // Not tied to the tab count: the shell does not rebuild on every SQL Studio change.
        enabled: _hasTabs(app.workspace),
        run: () => _cycleTab(scope, app.workspace, -1),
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
        id: 'view.sqlStudio',
        category: 'View',
        label: 'Go to SQL Studio',
        shortcut: primary(LogicalKeyboardKey.digit4),
        run: () => app.setWorkspace(Workspace.sqlStudio),
      ),
      AppCommand(
        id: 'view.prep',
        category: 'View',
        label: 'Go to Data Preparation',
        shortcut: primary(LogicalKeyboardKey.digit5),
        run: () => app.setWorkspace(Workspace.prep),
      ),
      AppCommand(
        id: 'view.pipelines',
        category: 'View',
        label: 'Go to Pipelines',
        shortcut: primary(LogicalKeyboardKey.digit6),
        run: () => app.setWorkspace(Workspace.pipelines),
      ),
      AppCommand(
        id: 'view.sourceControl',
        category: 'View',
        label: 'Go to Source Control',
        shortcut: primary(LogicalKeyboardKey.digit7),
        run: () => app.setWorkspace(Workspace.sourceControl),
      ),
      AppCommand(
        id: 'view.warehouse',
        category: 'View',
        label: 'Go to Warehouse',
        shortcut: primary(LogicalKeyboardKey.digit8),
        run: () => app.setWorkspace(Workspace.warehouse),
      ),
      AppCommand(
        id: 'view.notebooks',
        category: 'View',
        label: 'Go to Notebooks',
        shortcut: primary(LogicalKeyboardKey.digit9),
        run: () => app.setWorkspace(Workspace.notebooks),
      ),
      AppCommand(
        id: 'view.scheduler',
        category: 'View',
        label: 'Go to Schedules',
        shortcut: primary(LogicalKeyboardKey.digit0),
        run: () => app.setWorkspace(Workspace.scheduler),
      ),
      AppCommand(id: 'view.catalog', category: 'View', label: 'Go to Catalogue', run: () => app.setWorkspace(Workspace.catalog)),
      AppCommand(
        id: 'view.connections',
        category: 'View',
        label: 'Go to Connection Manager',
        shortcut: primary(LogicalKeyboardKey.digit3),
        run: () => app.setWorkspace(Workspace.connections),
      ),
      AppCommand(
        id: 'view.messages',
        category: 'View',
        label: app.layout.messagesOpen ? 'Hide Messages' : 'Show Messages',
        shortcut: primary(LogicalKeyboardKey.keyJ),
        run: app.toggleMessages,
      ),
      AppCommand(
        id: 'view.sidebar',
        category: 'View',
        label: app.layout.navCollapsed ? 'Expand Sidebar' : 'Collapse Sidebar',
        shortcut: primary(LogicalKeyboardKey.keyB),
        run: app.toggleNavCollapsed,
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
      AppCommand(id: 'help.about', category: 'Help', label: 'About handuFORGE', run: a.showAbout),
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
      listenable: Listenable.merge(<Listenable>[scope.app, scope.app.notifications, scope.updates, scope.explorer, scope.connections]),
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
                      if (!narrow)
                        _TitleBar(commands: commands, showMenus: !Platform.isMacOS)
                      else
                        PlainTitleBar(window: scope.window, title: 'handuFORGE'),
                      Expanded(
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            if (!narrow) const _NavSidebar(),
                            Expanded(child: _workArea(scope.app)),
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
              return PlatformMenuBar(menus: platformMenus(commands), child: body);
            }
            return body;
          },
        );
      },
    );
  }

  Widget _workArea(AppController app) {
    final body = KeyedSubtree(key: _workspaceKey, child: _workspaceBody(app.workspace));
    if (!app.layout.messagesOpen) {
      return body;
    }
    return ResizableSplit(
      axis: Axis.vertical,
      sizedPane: SplitPane.second,
      initialExtent: app.layout.messagesHeight,
      minFirst: 160,
      minSecond: 80,
      onExtentChanged: (double h) => app.updateLayout(app.layout.copyWith(messagesHeight: h)),
      first: body,
      second: const _MessagesPanel(),
    );
  }

  Widget _workspaceBody(Workspace w) => switch (w) {
    Workspace.home => const HomePage(),
    Workspace.explorer => const ExplorerPage(),
    Workspace.connections => const ConnectionsPage(),
    Workspace.settings => const SettingsPage(),
    Workspace.modeler => const ModelerPage(),
    Workspace.sqlStudio => const SqlStudioPage(),
    Workspace.prep => const PrepPage(),
    Workspace.pipelines => const PipelinesPage(),
    Workspace.sourceControl => const SourceControlPage(),
    Workspace.warehouse => const WarehousePage(),
    Workspace.notebooks => const NotebookPage(),
    Workspace.scheduler => const SchedulerPage(),
    Workspace.catalog => const CatalogPage(),
  };
}

/// The macOS menu bar: the app menu, then one menu per command category,
/// Network (Offline Mode) included.
List<PlatformMenuItem> platformMenus(List<AppCommand> commands) {
  PlatformMenu menu(String label, String category) => PlatformMenu(
    label: label,
    menus: <PlatformMenuItem>[
      for (final c in commands.where((AppCommand c) => c.category == category))
        PlatformMenuItem(label: c.label, shortcut: c.shortcut, onSelected: c.enabled ? c.run : null),
    ],
  );
  return <PlatformMenuItem>[
    const PlatformMenu(
      label: 'handuFORGE',
      menus: <PlatformMenuItem>[PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.quit)],
    ),
    menu('File', 'File'),
    menu('Project', 'Project'),
    menu('View', 'View'),
    menu('Network', 'Network'),
    menu('Help', 'Help'),
  ];
}

/// The window's title bar: product mark, menus (except on macOS, which uses
/// the system menu bar), a command search box that opens the palette, and
/// the open project and network state.
class _TitleBar extends StatelessWidget {
  const _TitleBar({required this.commands, required this.showMenus});

  final List<AppCommand> commands;
  final bool showMenus;

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final app = scope.app;
    final c = context.hds;
    final mod = Theme.of(context).platform == TargetPlatform.macOS ? '⌘' : 'Ctrl+';
    Widget menu(String label, String category) => SubmenuButton(
      style: ButtonStyle(
        foregroundColor: WidgetStatePropertyAll(c.chromeText),
        overlayColor: WidgetStatePropertyAll(c.chromeHover),
        padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 10)),
        // Standard density keeps the 28 px height (compact would make it 20).
        visualDensity: VisualDensity.standard,
        minimumSize: const WidgetStatePropertyAll(Size(0, 28)),
        textStyle: const WidgetStatePropertyAll(TextStyle(fontSize: HdsType.body, fontFamily: HdsFonts.sans, package: HdsFonts.package)),
        shape: WidgetStatePropertyAll(RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsRadius.sm))),
      ),
      menuChildren: <Widget>[
        for (final cmd in commands.where((AppCommand x) => x.category == category))
          MenuItemButton(onPressed: cmd.enabled ? cmd.run : null, shortcut: cmd.shortcut, child: Text(cmd.label)),
      ],
      child: Text(label),
    );
    final window = scope.window;
    // The empty parts of the bar move the window; the drag area is under the
    // controls, so they keep their own clicks (ADR-0033).
    return Container(
      key: const ValueKey<String>('title-bar'),
      height: HdsSize.titleBarHeight,
      decoration: BoxDecoration(
        color: c.chrome,
        border: Border(bottom: BorderSide(color: c.chromeBorder)),
      ),
      child: LayoutBuilder(
        // Narrow windows (the minimum is 800 px): the chips show their icon
        // only and the search box becomes a button, so nothing overflows.
        builder: (BuildContext context, BoxConstraints box) {
          final compact = box.maxWidth < 1100;
          final narrow = box.maxWidth < 940;
          return Stack(
            children: <Widget>[
              Positioned.fill(
                child: WindowDragArea(window: window, child: const SizedBox.expand()),
              ),
              Row(
                children: <Widget>[
                  if (window.buttons == WindowButtons.leading)
                    WindowControls(window: window, height: HdsSize.titleBarHeight - 1)
                  else
                    const SizedBox(width: HdsSpace.md),
                  const IgnorePointer(child: _ProductMark()),
                  const SizedBox(width: HdsSpace.lg),
                  if (showMenus)
                    MenuBar(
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
                  Expanded(
                    // With the app's own window frame, room on both sides of the
                    // search box is kept free to move the window by.
                    child: Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: window.buttons == WindowButtons.none || compact ? HdsSpace.md : HdsSpace.xxxl,
                      ),
                      child: Center(
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 460),
                          child: _CommandSearch(onTap: () => showCommandPalette(context, commands), shortcut: '${mod}K', compact: narrow),
                        ),
                      ),
                    ),
                  ),
                  ListenableBuilder(
                    listenable: app,
                    builder: (BuildContext context, _) => Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        _ChromeChip(
                          key: const ValueKey<String>('title-project'),
                          icon: app.project == null ? Icons.folder_off_outlined : Icons.folder_open_outlined,
                          label: app.project?.name ?? 'No project',
                          tooltip: app.project?.path ?? 'Open or create a project to keep your work together',
                          onTap: () => app.setWorkspace(Workspace.home),
                          compact: compact,
                        ),
                        const SizedBox(width: HdsSpace.xs),
                        _ChromeChip(
                          icon: app.network.offlineMode ? Icons.cloud_off_outlined : Icons.shield_outlined,
                          label: app.network.offlineMode ? 'Offline' : 'Local-first',
                          color: app.network.offlineMode ? c.warning : null,
                          tooltip: app.network.offlineMode
                              ? 'Offline mode: no application-initiated network traffic.'
                              : 'No accounts, no telemetry. Network is used only for your database connections and update checks.',
                          onTap: () => app.setWorkspace(Workspace.settings),
                          compact: compact,
                        ),
                      ],
                    ),
                  ),
                  if (window.buttons == WindowButtons.trailing) ...<Widget>[
                    const SizedBox(width: HdsSpace.sm),
                    WindowControls(window: window, height: HdsSize.titleBarHeight - 1),
                  ] else
                    const SizedBox(width: HdsSpace.md),
                ],
              ),
            ],
          );
        },
      ),
    );
  }
}

/// The product's logo, name and running version, at the title bar's left.
class _ProductMark extends StatelessWidget {
  const _ProductMark();

  @override
  Widget build(BuildContext context) {
    final version = AppScope.of(context).engine.appInfo().version;
    return Row(
      key: const ValueKey<String>('product-mark'),
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        const BrandLogo(size: 24),
        const SizedBox(width: HdsSpace.sm),
        const BrandWordmark(fontSize: HdsType.bodyLarge),
        const SizedBox(width: HdsSpace.sm),
        VersionBadge(version: version),
      ],
    );
  }
}

/// Looks like a search field; opens the command palette.
class _CommandSearch extends StatelessWidget {
  const _CommandSearch({required this.onTap, required this.shortcut, this.compact = false});

  final VoidCallback onTap;
  final String shortcut;

  /// Only the search icon, for narrow windows.
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Semantics(
      button: true,
      label: 'Search commands',
      child: Material(
        color: c.chromeHover,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(HdsRadius.md),
          side: BorderSide(color: c.chromeBorder),
        ),
        child: InkWell(
          key: const ValueKey<String>('command-search'),
          onTap: onTap,
          borderRadius: BorderRadius.circular(HdsRadius.md),
          hoverColor: c.chromeSelection,
          child: compact
              ? Tooltip(
                  message: 'Search commands ($shortcut)',
                  child: SizedBox.square(dimension: 28, child: Icon(Icons.search, size: 16, color: c.chromeMuted)),
                )
              : SizedBox(
                  height: 28,
                  child: Row(
                    children: <Widget>[
                      const SizedBox(width: HdsSpace.md),
                      Icon(Icons.search, size: 16, color: c.chromeMuted),
                      const SizedBox(width: HdsSpace.sm),
                      Expanded(
                        child: Text(
                          'Search commands, workspaces and actions',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(fontSize: HdsType.body, color: c.chromeMuted),
                        ),
                      ),
                      Container(
                        margin: const EdgeInsets.only(right: 4),
                        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                        decoration: BoxDecoration(
                          borderRadius: BorderRadius.circular(HdsRadius.sm),
                          border: Border.all(color: c.chromeBorder),
                        ),
                        child: Text(
                          shortcut,
                          style: TextStyle(fontSize: HdsType.caption, color: c.chromeMuted),
                        ),
                      ),
                    ],
                  ),
                ),
        ),
      ),
    );
  }
}

/// A compact clickable label on the chrome.
class _ChromeChip extends StatelessWidget {
  const _ChromeChip({
    super.key,
    required this.icon,
    required this.label,
    required this.onTap,
    this.tooltip,
    this.color,
    this.compact = false,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;
  final String? tooltip;
  final Color? color;

  /// Only the icon; the label stays in the tooltip and for screen readers.
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget chip = InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(HdsRadius.sm),
      hoverColor: c.chromeHover,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(icon, size: 15, color: color ?? c.chromeMuted, semanticLabel: compact ? label : null),
            if (!compact) ...<Widget>[
              const SizedBox(width: 6),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 220),
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: HdsType.small, color: color ?? c.chromeText, fontWeight: FontWeight.w500),
                ),
              ),
            ],
          ],
        ),
      ),
    );
    final message = compact ? (tooltip == null ? label : '$label: $tooltip') : tooltip;
    if (message != null) {
      chip = Tooltip(message: message, child: chip);
    }
    return chip;
  }
}

/// Everything the shell chrome renders. Chrome widgets are const children of
/// the shell, so they listen for changes themselves.
Listenable _shellState(AppScope scope) =>
    Listenable.merge(<Listenable>[scope.app, scope.app.notifications, scope.updates, scope.explorer, scope.connections]);

/// Grouped navigation with labels; collapses to an icon strip.
class _NavSidebar extends StatelessWidget {
  const _NavSidebar();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: _shellState(scope), builder: (BuildContext context, _) => _build(context, scope));
  }

  Widget _build(BuildContext context, AppScope scope) {
    final app = scope.app;
    final notes = app.notifications;
    final c = context.hds;
    final collapsed = app.layout.navCollapsed;
    final mod = Theme.of(context).platform == TargetPlatform.macOS ? '⌘' : 'Ctrl+';
    return AnimatedContainer(
      key: const ValueKey<String>('nav-sidebar'),
      duration: HdsMotion.of(context, HdsMotion.medium),
      curve: HdsMotion.standard,
      width: collapsed ? HdsSize.navWidthCollapsed : HdsSize.navWidthExpanded,
      decoration: BoxDecoration(
        border: Border(right: BorderSide(color: c.chromeBorder)),
      ),
      child: Material(
        color: c.chrome,
        child: ClipRect(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                child: ListView(
                  padding: const EdgeInsets.only(top: HdsSpace.sm, bottom: HdsSpace.xs),
                  children: <Widget>[
                    for (final (title, items) in _navGroups) ...<Widget>[
                      _NavGroupHeader(title: title, collapsed: collapsed),
                      for (final w in items)
                        _NavButton(
                          icon: w.icon,
                          label: w.label,
                          collapsed: collapsed,
                          selected: app.workspace == w.workspace,
                          onTap: () => app.setWorkspace(w.workspace),
                        ),
                    ],
                  ],
                ),
              ),
              Divider(height: 1, color: c.chromeBorder),
              const SizedBox(height: HdsSpace.xs),
              _NavButton(
                icon: Icons.notifications_none,
                label: 'Messages',
                tooltip: 'Messages (${mod}J)',
                collapsed: collapsed,
                selected: app.layout.messagesOpen,
                count: notes.unread,
                badgeColor: notes.hasUnreadErrors ? c.danger : c.accent,
                onTap: app.toggleMessages,
              ),
              _NavButton(
                icon: Icons.settings_outlined,
                label: 'Settings',
                collapsed: collapsed,
                selected: app.workspace == Workspace.settings,
                dot: scope.updates.updateAvailable,
                onTap: () => app.setWorkspace(Workspace.settings),
              ),
              _NavButton(
                icon: collapsed ? Icons.keyboard_double_arrow_right : Icons.keyboard_double_arrow_left,
                label: collapsed ? 'Expand sidebar' : 'Collapse sidebar',
                tooltip: collapsed ? 'Expand sidebar (${mod}B)' : 'Collapse sidebar (${mod}B)',
                collapsed: collapsed,
                onTap: app.toggleNavCollapsed,
              ),
              const SizedBox(height: HdsSpace.xs),
            ],
          ),
        ),
      ),
    );
  }
}

class _NavGroupHeader extends StatelessWidget {
  const _NavGroupHeader({required this.title, required this.collapsed});

  final String title;
  final bool collapsed;

  @override
  Widget build(BuildContext context) {
    if (collapsed) {
      return const SizedBox(height: HdsSpace.md);
    }
    return Padding(
      padding: const EdgeInsets.fromLTRB(HdsSpace.lg + 4, HdsSpace.lg, HdsSpace.lg, HdsSpace.sm),
      child: Text(
        title.toUpperCase(),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.fade,
        style: context.text.labelSmall?.copyWith(color: context.hds.chromeMuted, letterSpacing: 0.8),
      ),
    );
  }
}

class _NavButton extends StatelessWidget {
  const _NavButton({
    required this.icon,
    required this.label,
    required this.collapsed,
    required this.onTap,
    this.selected = false,
    this.tooltip,
    this.count = 0,
    this.badgeColor,
    this.dot = false,
  });

  final IconData icon;
  final String label;
  final bool collapsed;
  final VoidCallback onTap;
  final bool selected;

  /// Shown on hover; when collapsed the label is used if this is null.
  final String? tooltip;

  /// Unread count shown as a badge when positive.
  final int count;
  final Color? badgeColor;

  /// Small attention dot (for example, an available update).
  final bool dot;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget glyph = Icon(icon, size: HdsSize.iconMd, color: selected ? c.chromeText : c.chromeMuted);
    if (count > 0 || dot) {
      glyph = Badge(
        label: count > 0 ? Text(count > 99 ? '99+' : '$count') : null,
        smallSize: 7,
        backgroundColor: badgeColor ?? c.accent,
        child: glyph,
      );
    }
    final style = context.text.bodyMedium?.copyWith(color: selected ? c.chromeText : c.chromeText.withValues(alpha: 0.82));
    Widget tile = Padding(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: 1),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(HdsRadius.sm),
        hoverColor: c.chromeHover,
        child: Container(
          height: 34,
          decoration: BoxDecoration(color: selected ? c.chromeSelection : null, borderRadius: BorderRadius.circular(HdsRadius.sm)),
          foregroundDecoration: selected ? _SelectionBar(c.accent) : null,
          // The sidebar animates its width and its right border takes a pixel,
          // so the label is laid out only when there is room for it.
          child: LayoutBuilder(
            builder: (BuildContext context, BoxConstraints box) {
              const glyphWidth = HdsSize.navWidthCollapsed - 2 * HdsSpace.sm - 3;
              if (collapsed || box.maxWidth < glyphWidth + HdsSpace.lg) {
                return Center(child: glyph);
              }
              return Row(
                children: <Widget>[
                  SizedBox(
                    width: glyphWidth,
                    child: Center(child: glyph),
                  ),
                  Expanded(
                    child: Text(
                      label,
                      maxLines: 1,
                      softWrap: false,
                      overflow: TextOverflow.fade,
                      style: selected ? style?.copyWith(fontWeight: FontWeight.w600) : style,
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    );
    final message = tooltip ?? (collapsed ? label : null);
    if (message != null) {
      tile = Tooltip(message: message, preferBelow: false, child: tile);
    }
    return Semantics(button: true, selected: selected, child: tile);
  }
}

/// The accent bar on the left edge of the selected navigation item.
class _SelectionBar extends Decoration {
  const _SelectionBar(this.color);

  final Color color;

  @override
  BoxPainter createBoxPainter([VoidCallback? onChanged]) => _SelectionBarPainter(color);
}

class _SelectionBarPainter extends BoxPainter {
  _SelectionBarPainter(this.color);

  final Color color;

  @override
  void paint(Canvas canvas, Offset offset, ImageConfiguration configuration) {
    final size = configuration.size;
    if (size == null) {
      return;
    }
    final rect = Rect.fromLTWH(offset.dx, offset.dy + 8, 3, size.height - 16);
    canvas.drawRRect(RRect.fromRectAndRadius(rect, const Radius.circular(2)), Paint()..color = color);
  }
}

/// Session history of notices: results, warnings and errors.
class _MessagesPanel extends StatelessWidget {
  const _MessagesPanel();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: _shellState(scope), builder: (BuildContext context, _) => _build(context, scope.app));
  }

  Widget _build(BuildContext context, AppController app) {
    final notes = app.notifications;
    final c = context.hds;
    final records = notes.records;
    return HdsPanel(
      key: const ValueKey<String>('messages-panel'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(
            title: 'Messages',
            actions: <Widget>[
              ToolbarIconButton(icon: Icons.clear_all, tooltip: 'Clear messages', onPressed: records.isEmpty ? null : notes.clear),
              ToolbarIconButton(icon: Icons.close, tooltip: 'Hide messages', onPressed: app.toggleMessages),
            ],
          ),
          Expanded(
            child: records.isEmpty
                ? Center(
                    child: Text('No messages in this session.', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                  )
                : ListView.builder(
                    itemCount: records.length,
                    itemBuilder: (BuildContext context, int i) => _MessageRow(record: records[i]),
                  ),
          ),
        ],
      ),
    );
  }
}

class _MessageRow extends StatelessWidget {
  const _MessageRow({required this.record});

  final NoticeRecord record;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final n = record.notice;
    final t = record.at;
    String two(int v) => v.toString().padLeft(2, '0');
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Icon(n.isError ? Icons.error_outline : Icons.info_outline, size: HdsSize.iconSm, color: n.isError ? c.danger : c.textMuted),
          const SizedBox(width: HdsSpace.sm),
          Text('${two(t.hour)}:${two(t.minute)}:${two(t.second)}', style: context.mono.copyWith(color: c.textMuted)),
          const SizedBox(width: HdsSpace.md),
          Expanded(
            child: SelectableText(n.message, style: n.isError ? TextStyle(color: c.danger) : null),
          ),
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
    return ListenableBuilder(
      listenable: app,
      builder: (BuildContext context, _) {
        final index = items.indexWhere(((Workspace, String, IconData) i) => i.$1 == app.workspace);
        return NavigationBar(
          height: 60,
          selectedIndex: index < 0 ? 0 : index,
          onDestinationSelected: (int i) => app.setWorkspace(items[i].$1),
          destinations: <Widget>[for (final i in items) NavigationDestination(icon: Icon(i.$3), label: i.$2)],
        );
      },
    );
  }
}

class _StatusBar extends StatelessWidget {
  const _StatusBar();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final info = scope.engine.appInfo();
    return ListenableBuilder(listenable: _shellState(scope), builder: (BuildContext context, _) => _bar(context, scope, info));
  }

  Widget _bar(BuildContext context, AppScope scope, AppInfo info) {
    final app = scope.app;
    final c = context.hds;
    final unread = app.notifications.unread;
    return HdsStatusBar(
      leading: <Widget>[
        StatusItem(
          icon: app.project == null ? Icons.folder_off_outlined : Icons.folder_outlined,
          text: app.project?.name ?? 'No project',
          tooltip: app.project?.path,
        ),
        if (app.busy) const SizedBox(width: 60, child: HdsActivityBar()),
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
        StatusItem(
          key: const ValueKey<String>('status-messages'),
          icon: unread > 0 ? Icons.notifications_active_outlined : Icons.notifications_none,
          text: unread > 0 ? '$unread unread' : 'No new messages',
          color: app.notifications.hasUnreadErrors ? c.danger : null,
          tooltip: 'Show or hide the Messages panel',
          onTap: app.toggleMessages,
        ),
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
    );
  }
}
