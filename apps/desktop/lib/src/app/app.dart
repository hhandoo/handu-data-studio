import 'dart:async';
import 'dart:ui' show AppExitResponse;

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../catalog/catalog_controller.dart';
import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import '../explorer/explorer_controller.dart';
import '../modeler/modeler_controller.dart';
import '../sql_studio/sql_studio_controller.dart';
import '../platform/file_dialogs.dart';
import '../pipelines/pipelines_controller.dart';
import '../source_control/source_control_controller.dart';
import '../prep/prep_controller.dart';
import '../shell/shell.dart';
import '../shell/window_frame.dart';
import '../updates/update_controller.dart';
import '../notebooks/notebook_controller.dart';
import '../scheduler/scheduler_controller.dart';
import '../warehouse/warehouse_controller.dart';
import 'app_controller.dart';
import 'open_tabs.dart';
import 'scope.dart';

class HanduDataStudio extends StatefulWidget {
  const HanduDataStudio({
    super.key,
    required this.engine,
    this.dataDirOverride,
    this.checkUpdatesOnLaunch = true,
    this.dialogs = const FileDialogs(),
    this.healthCheckInterval = const Duration(seconds: 30),
    this.window,
  });

  final Engine engine;
  final String? dataDirOverride;
  final bool checkUpdatesOnLaunch;
  final FileDialogs dialogs;

  /// Background health check period for open connections; null disables it.
  final Duration? healthCheckInterval;

  /// The app-drawn window frame (ADR-0033); without one the system's frame
  /// stays (tests, mobile).
  final WindowFrame? window;

  @override
  State<HanduDataStudio> createState() => _HanduDataStudioState();
}

class _HanduDataStudioState extends State<HanduDataStudio> {
  late final AppController _app = AppController(widget.engine);
  late final UpdateController _updates = UpdateController(widget.engine);
  late final ExplorerController _explorer = ExplorerController(widget.engine, _app);
  late final ConnectionsController _connections = ConnectionsController(widget.engine, _app, healthInterval: widget.healthCheckInterval);
  late final ModelerController _modeler = ModelerController(widget.engine, _app);
  late final SqlStudioController _sqlStudio = SqlStudioController(widget.engine, _app, _connections);
  late final PrepController _prep = PrepController(widget.engine, _app);
  late final PipelinesController _pipelines = PipelinesController(widget.engine, _app);
  late final SourceControlController _sourceControl = SourceControlController(widget.engine, _app);
  late final WarehouseController _warehouse = WarehouseController(widget.engine, _app);
  late final NotebookController _notebooks = NotebookController(widget.engine, _app);
  late final SchedulerController _scheduler = SchedulerController(widget.engine, _app);
  late final CatalogController _catalog = CatalogController(widget.engine, _app);
  late final OpenTabsKeeper _openTabs = OpenTabsKeeper(
    engine: widget.engine,
    app: _app,
    explorer: _explorer,
    sqlStudio: _sqlStudio,
    connections: _connections,
  );

  AppLifecycleListener? _lifecycle;

  /// Set once the app may exit: animations stop so no frame is drawn while
  /// the window is taken down.
  bool _closing = false;
  late final WindowFrame _ownWindow = NoWindowFrame();
  WindowFrame get _window => widget.window ?? _ownWindow;

  @override
  void initState() {
    super.initState();
    _lifecycle = AppLifecycleListener(onExitRequested: _onExitRequested);
    unawaited(_start());
  }

  /// The window is closing: stop running schedules (cancelling scheduled runs
  /// in progress) so the scheduler lease is free for the next launch at once.
  Future<AppExitResponse> _onExitRequested() async {
    await _scheduler.stop().timeout(const Duration(seconds: 8), onTimeout: () {});
    // Stop every animation and let the last frame finish before the engine
    // takes the window down: on Linux a frame still being drawn as the
    // window goes away could crash the process on its way out (ISSUE_REGISTER).
    // A minimized or hidden window may draw no frames, so the wait is capped.
    if (mounted) {
      setState(() => _closing = true);
      await WidgetsBinding.instance.endOfFrame.timeout(const Duration(milliseconds: 250), onTimeout: () {});
      await Future<void>.delayed(const Duration(milliseconds: 60));
    }
    return AppExitResponse.exit;
  }

  Future<void> _start() async {
    await _app.start(dataDirOverride: widget.dataDirOverride);
    if (!mounted || !_app.ready) {
      return;
    }
    unawaited(_openTabs.restore());
    // Schedules run while the app is open; a failure to start is shown on
    // the Schedules page and never blocks startup.
    unawaited(_scheduler.start());
    if (widget.checkUpdatesOnLaunch) {
      // Fire-and-forget: never blocks startup or the UI.
      unawaited(_updates.checkOnLaunch());
    }
  }

  @override
  void dispose() {
    _lifecycle?.dispose();
    _openTabs.dispose();
    _prep.dispose();
    _pipelines.dispose();
    _sourceControl.dispose();
    _warehouse.dispose();
    _notebooks.dispose();
    _scheduler.dispose();
    _catalog.dispose();
    _sqlStudio.dispose();
    _connections.dispose();
    _modeler.dispose();
    _explorer.dispose();
    _updates.dispose();
    _app.dispose();
    if (widget.window == null) {
      _ownWindow.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AppScope(
      engine: widget.engine,
      app: _app,
      updates: _updates,
      explorer: _explorer,
      connections: _connections,
      modeler: _modeler,
      sqlStudio: _sqlStudio,
      prep: _prep,
      pipelines: _pipelines,
      sourceControl: _sourceControl,
      warehouse: _warehouse,
      notebooks: _notebooks,
      scheduler: _scheduler,
      catalog: _catalog,
      openTabs: _openTabs,
      dialogs: widget.dialogs,
      window: _window,
      child: ListenableBuilder(
        listenable: _app,
        builder: (BuildContext context, _) => MaterialApp(
          title: 'handu Data Studio',
          debugShowCheckedModeBanner: false,
          theme: buildHdsTheme(Brightness.light),
          darkTheme: buildHdsTheme(Brightness.dark),
          themeMode: _app.themeMode,
          builder: (BuildContext context, Widget? child) =>
              TickerMode(enabled: !_closing, child: _window.frame(child ?? const SizedBox.shrink())),
          home: _app.startupError != null
              ? _StartupFailure(error: _app.startupError!)
              : _app.ready
              ? const Shell()
              : const _Splash(),
        ),
      ),
    );
  }
}

class _Splash extends StatelessWidget {
  const _Splash();

  @override
  Widget build(BuildContext context) => Scaffold(
    body: Column(
      children: <Widget>[
        PlainTitleBar(window: AppScope.of(context).window, title: 'handu Data Studio'),
        Expanded(
          child: Center(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text('handu Data Studio', style: context.text.titleLarge),
                const SizedBox(height: HdsSpace.lg),
                const SizedBox(width: 160, child: LinearProgressIndicator(minHeight: 2)),
              ],
            ),
          ),
        ),
      ],
    ),
  );
}

class _StartupFailure extends StatelessWidget {
  const _StartupFailure({required this.error});

  final Object error;

  @override
  Widget build(BuildContext context) => Scaffold(
    body: Column(
      children: <Widget>[
        PlainTitleBar(window: AppScope.of(context).window, title: 'handu Data Studio'),
        Expanded(
          child: EmptyState(
            icon: Icons.error_outline,
            title: 'handu Data Studio could not start',
            message: '${describeError(error)}\n\nNo user data was changed. Details are in the local log folder.',
          ),
        ),
      ],
    ),
  );
}
