import 'package:material_ui/material_ui.dart';

import '../catalog/catalog_controller.dart';
import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import '../explorer/explorer_controller.dart';
import '../modeler/modeler_controller.dart';
import '../pipelines/pipelines_controller.dart';
import '../source_control/source_control_controller.dart';
import '../platform/file_dialogs.dart';
import '../prep/prep_controller.dart';
import '../sql_studio/sql_studio_controller.dart';
import '../updates/update_controller.dart';
import '../notebooks/notebook_controller.dart';
import '../scheduler/scheduler_controller.dart';
import '../shell/window_frame.dart';
import '../warehouse/warehouse_controller.dart';
import 'app_controller.dart';
import 'open_tabs.dart';

/// Provides the application controllers to the widget tree.
class AppScope extends InheritedWidget {
  const AppScope({
    super.key,
    required this.engine,
    required this.app,
    required this.updates,
    required this.explorer,
    required this.connections,
    required this.modeler,
    required this.sqlStudio,
    required this.prep,
    required this.pipelines,
    required this.sourceControl,
    required this.warehouse,
    required this.notebooks,
    required this.scheduler,
    required this.catalog,
    required this.openTabs,
    this.dialogs = const FileDialogs(),
    required this.window,
    required super.child,
  });

  final Engine engine;
  final AppController app;
  final UpdateController updates;
  final ExplorerController explorer;
  final ConnectionsController connections;
  final ModelerController modeler;
  final SqlStudioController sqlStudio;
  final PrepController prep;
  final PipelinesController pipelines;
  final SourceControlController sourceControl;
  final WarehouseController warehouse;
  final NotebookController notebooks;
  final SchedulerController scheduler;
  final CatalogController catalog;
  final OpenTabsKeeper openTabs;
  final FileDialogs dialogs;

  /// The app-drawn window frame (ADR-0033).
  final WindowFrame window;

  static AppScope of(BuildContext context) {
    final scope = context.dependOnInheritedWidgetOfExactType<AppScope>();
    assert(scope != null, 'AppScope missing from the widget tree');
    return scope!;
  }

  @override
  bool updateShouldNotify(AppScope oldWidget) =>
      engine != oldWidget.engine ||
      app != oldWidget.app ||
      updates != oldWidget.updates ||
      explorer != oldWidget.explorer ||
      connections != oldWidget.connections ||
      modeler != oldWidget.modeler ||
      sqlStudio != oldWidget.sqlStudio ||
      prep != oldWidget.prep ||
      pipelines != oldWidget.pipelines ||
      sourceControl != oldWidget.sourceControl ||
      warehouse != oldWidget.warehouse ||
      notebooks != oldWidget.notebooks ||
      scheduler != oldWidget.scheduler ||
      catalog != oldWidget.catalog ||
      openTabs != oldWidget.openTabs ||
      dialogs != oldWidget.dialogs ||
      window != oldWidget.window;
}
