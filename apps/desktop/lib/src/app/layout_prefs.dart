import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'app_controller.dart';

/// Window layout and export choices remembered between launches (stored in
/// app preferences via the engine). Unknown or malformed values fall back to
/// the defaults.
@immutable
class LayoutPrefs {
  const LayoutPrefs({
    this.navCollapsed = false,
    this.messagesOpen = false,
    this.messagesHeight = defaultMessagesHeight,
    this.explorerFilesWidth = defaultExplorerFilesWidth,
    this.sqlLibraryWidth = defaultSqlLibraryWidth,
    this.modelerInspectorWidth = defaultModelerInspectorWidth,
    this.prepStepsWidth = defaultPrepStepsWidth,
    this.workspace = Workspace.home,
    this.neutraliseCsvFormulas = true,
  });

  static const double defaultMessagesHeight = 180;
  static const double defaultExplorerFilesWidth = 240;
  static const double defaultSqlLibraryWidth = 260;
  static const double defaultModelerInspectorWidth = 340;
  static const double defaultPrepStepsWidth = 320;

  /// Workspaces that can be restored on launch.
  static const Set<Workspace> restorable = <Workspace>{
    Workspace.home,
    Workspace.explorer,
    Workspace.sqlStudio,
    Workspace.modeler,
    Workspace.prep,
    Workspace.pipelines,
    Workspace.scheduler,
    Workspace.notebooks,
    Workspace.sourceControl,
    Workspace.warehouse,
    Workspace.catalog,
    Workspace.connections,
  };

  final bool navCollapsed;
  final bool messagesOpen;
  final double messagesHeight;
  final double explorerFilesWidth;

  /// Width of the SQL Studio library panel.
  final double sqlLibraryWidth;

  /// Width of the Data Modeler inspector (the right-hand pane).
  final double modelerInspectorWidth;

  /// Width of the Data Preparation step list.
  final double prepStepsWidth;
  final Workspace workspace;

  /// CSV exports put a `'` before text cells that start like a spreadsheet
  /// formula (`=`, `+`, `-`, `@`, tab, carriage return), so Excel or
  /// LibreOffice show them as text instead of running them. On unless the
  /// user turned it off in an export menu.
  final bool neutraliseCsvFormulas;

  factory LayoutPrefs.fromJson(String json) {
    final decoded = _decode(json);
    if (decoded is! Map<String, Object?>) {
      return const LayoutPrefs();
    }
    double size(Object? v, double fallback, double min, double max) => v is num && v.isFinite ? v.toDouble().clamp(min, max) : fallback;
    final ws = Workspace.values.where((Workspace w) => w.name == decoded['workspace'] && restorable.contains(w));
    return LayoutPrefs(
      navCollapsed: decoded['navCollapsed'] == true,
      messagesOpen: decoded['messagesOpen'] == true,
      messagesHeight: size(decoded['messagesHeight'], defaultMessagesHeight, 80, 2000),
      explorerFilesWidth: size(decoded['explorerFilesWidth'], defaultExplorerFilesWidth, 120, 2000),
      sqlLibraryWidth: size(decoded['sqlLibraryWidth'], defaultSqlLibraryWidth, 120, 2000),
      modelerInspectorWidth: size(decoded['modelerInspectorWidth'], defaultModelerInspectorWidth, 160, 2000),
      prepStepsWidth: size(decoded['prepStepsWidth'], defaultPrepStepsWidth, 160, 2000),
      workspace: ws.isEmpty ? Workspace.home : ws.first,
      neutraliseCsvFormulas: decoded['neutraliseCsvFormulas'] != false,
    );
  }

  static Object? _decode(String json) {
    try {
      return jsonDecode(json);
    } on FormatException {
      return null;
    }
  }

  String toJson() => jsonEncode(<String, Object?>{
    'navCollapsed': navCollapsed,
    'messagesOpen': messagesOpen,
    'messagesHeight': messagesHeight,
    'explorerFilesWidth': explorerFilesWidth,
    'sqlLibraryWidth': sqlLibraryWidth,
    'modelerInspectorWidth': modelerInspectorWidth,
    'prepStepsWidth': prepStepsWidth,
    'workspace': workspace.name,
    'neutraliseCsvFormulas': neutraliseCsvFormulas,
  });

  LayoutPrefs copyWith({
    bool? navCollapsed,
    bool? messagesOpen,
    double? messagesHeight,
    double? explorerFilesWidth,
    double? sqlLibraryWidth,
    double? modelerInspectorWidth,
    double? prepStepsWidth,
    Workspace? workspace,
    bool? neutraliseCsvFormulas,
  }) {
    return LayoutPrefs(
      navCollapsed: navCollapsed ?? this.navCollapsed,
      messagesOpen: messagesOpen ?? this.messagesOpen,
      messagesHeight: messagesHeight ?? this.messagesHeight,
      explorerFilesWidth: explorerFilesWidth ?? this.explorerFilesWidth,
      sqlLibraryWidth: sqlLibraryWidth ?? this.sqlLibraryWidth,
      modelerInspectorWidth: modelerInspectorWidth ?? this.modelerInspectorWidth,
      prepStepsWidth: prepStepsWidth ?? this.prepStepsWidth,
      workspace: workspace ?? this.workspace,
      neutraliseCsvFormulas: neutraliseCsvFormulas ?? this.neutraliseCsvFormulas,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is LayoutPrefs &&
      navCollapsed == other.navCollapsed &&
      messagesOpen == other.messagesOpen &&
      messagesHeight == other.messagesHeight &&
      explorerFilesWidth == other.explorerFilesWidth &&
      sqlLibraryWidth == other.sqlLibraryWidth &&
      modelerInspectorWidth == other.modelerInspectorWidth &&
      prepStepsWidth == other.prepStepsWidth &&
      workspace == other.workspace &&
      neutraliseCsvFormulas == other.neutraliseCsvFormulas;

  @override
  int get hashCode => Object.hash(
    navCollapsed,
    messagesOpen,
    messagesHeight,
    explorerFilesWidth,
    sqlLibraryWidth,
    modelerInspectorWidth,
    prepStepsWidth,
    workspace,
    neutraliseCsvFormulas,
  );
}
