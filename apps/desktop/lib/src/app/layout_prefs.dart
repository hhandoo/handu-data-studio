import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'app_controller.dart';

/// Window layout remembered between launches (stored in app preferences via
/// the engine). Unknown or malformed values fall back to the defaults.
@immutable
class LayoutPrefs {
  const LayoutPrefs({
    this.navCollapsed = false,
    this.messagesOpen = false,
    this.messagesHeight = defaultMessagesHeight,
    this.explorerFilesWidth = defaultExplorerFilesWidth,
    this.workspace = Workspace.home,
  });

  static const double defaultMessagesHeight = 180;
  static const double defaultExplorerFilesWidth = 240;

  /// Workspaces that can be restored on launch.
  static const Set<Workspace> restorable = <Workspace>{
    Workspace.home,
    Workspace.explorer,
    Workspace.sqlStudio,
    Workspace.modeler,
    Workspace.prep,
    Workspace.connections,
  };

  final bool navCollapsed;
  final bool messagesOpen;
  final double messagesHeight;
  final double explorerFilesWidth;
  final Workspace workspace;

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
      workspace: ws.isEmpty ? Workspace.home : ws.first,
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
    'workspace': workspace.name,
  });

  LayoutPrefs copyWith({bool? navCollapsed, bool? messagesOpen, double? messagesHeight, double? explorerFilesWidth, Workspace? workspace}) {
    return LayoutPrefs(
      navCollapsed: navCollapsed ?? this.navCollapsed,
      messagesOpen: messagesOpen ?? this.messagesOpen,
      messagesHeight: messagesHeight ?? this.messagesHeight,
      explorerFilesWidth: explorerFilesWidth ?? this.explorerFilesWidth,
      workspace: workspace ?? this.workspace,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is LayoutPrefs &&
      navCollapsed == other.navCollapsed &&
      messagesOpen == other.messagesOpen &&
      messagesHeight == other.messagesHeight &&
      explorerFilesWidth == other.explorerFilesWidth &&
      workspace == other.workspace;

  @override
  int get hashCode => Object.hash(navCollapsed, messagesOpen, messagesHeight, explorerFilesWidth, workspace);
}
