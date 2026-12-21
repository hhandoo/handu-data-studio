import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';
import 'layout_prefs.dart';
import 'notifications.dart';

enum Workspace {
  home,
  explorer,
  modeler,
  prep,
  pipelines,
  scheduler,
  connections,
  sqlStudio,
  notebooks,
  sourceControl,
  warehouse,
  catalog,
  settings,
}

/// A message for the user: shown briefly as a snackbar and kept in the
/// Messages panel for the rest of the session.
class Notice {
  const Notice(this.message, {this.isError = false});

  final String message;
  final bool isError;
}

/// Application-wide state: engine status, theme, workspace, project.
class AppController extends ChangeNotifier {
  AppController(this.engine);

  final Engine engine;
  final StreamController<Notice> _notices = StreamController<Notice>.broadcast();
  final NotificationCentre notifications = NotificationCentre();

  EngineStatus? status;
  Object? startupError;
  ThemeMode themeMode = ThemeMode.system;
  Workspace workspace = Workspace.home;
  ProjectSummary? project;
  List<RecentProjectDto> recentProjects = <RecentProjectDto>[];
  NetworkSettingsDto network = const NetworkSettingsDto(offlineMode: false, blockDatabaseConnections: false, updateChecksEnabled: true);
  bool busy = false;
  LayoutPrefs layout = const LayoutPrefs();

  Stream<Notice> get notices => _notices.stream;
  bool get ready => status != null;

  void notify(String message, {bool isError = false}) {
    if (_notices.isClosed) {
      return;
    }
    final notice = Notice(message, isError: isError);
    notifications.add(notice, read: layout.messagesOpen);
    _notices.add(notice);
  }

  /// Initialise the native engine and load persisted settings.
  Future<void> start({String? dataDirOverride}) async {
    try {
      status = await engine.init(dataDirOverride: dataDirOverride);
      themeMode = _parseTheme(await engine.themeMode());
      network = await engine.networkSettings();
      recentProjects = await engine.recentProjects();
      layout = await _loadLayout();
      workspace = layout.workspace;
      final s = status!;
      if (s.migrationSummary.isNotEmpty) {
        notify('${s.migrationSummary}. A backup was kept at ${s.migrationBackup ?? 'the backups folder'}.');
      }
    } catch (e) {
      startupError = e;
    }
    notifyListeners();
  }

  static ThemeMode _parseTheme(String s) => switch (s) {
    'light' => ThemeMode.light,
    'dark' => ThemeMode.dark,
    _ => ThemeMode.system,
  };

  void setWorkspace(Workspace w) {
    if (workspace != w) {
      workspace = w;
      notifyListeners();
      if (LayoutPrefs.restorable.contains(w)) {
        unawaited(updateLayout(layout.copyWith(workspace: w)));
      }
    }
  }

  /// A layout that cannot be read is replaced by the defaults; it is never
  /// worth blocking startup for.
  Future<LayoutPrefs> _loadLayout() async {
    try {
      return LayoutPrefs.fromJson(await engine.uiLayout());
    } catch (_) {
      return const LayoutPrefs();
    }
  }

  /// Applies [next] immediately and persists it in the background.
  Future<void> updateLayout(LayoutPrefs next) async {
    if (next == layout) {
      return;
    }
    layout = next;
    notifyListeners();
    if (!ready) {
      return;
    }
    try {
      await engine.setUiLayout(next.toJson());
    } catch (e) {
      notify('Could not save the window layout: ${describeError(e)}', isError: true);
    }
  }

  void toggleNavCollapsed() => unawaited(updateLayout(layout.copyWith(navCollapsed: !layout.navCollapsed)));

  void toggleMessages() {
    final open = !layout.messagesOpen;
    if (open) {
      notifications.markAllRead();
    }
    unawaited(updateLayout(layout.copyWith(messagesOpen: open)));
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    themeMode = mode;
    notifyListeners();
    await _guard(() => engine.setThemeMode(mode.name));
  }

  Future<void> setNetwork(NetworkSettingsDto settings) async {
    final ok = await _guard(() => engine.setNetworkSettings(settings));
    if (ok) {
      network = settings;
      notifyListeners();
    }
  }

  Future<void> setOfflineMode(bool offline) => setNetwork(
    NetworkSettingsDto(
      offlineMode: offline,
      blockDatabaseConnections: network.blockDatabaseConnections,
      updateChecksEnabled: network.updateChecksEnabled,
    ),
  );

  // ---- projects --------------------------------------------------------

  final List<Future<void> Function()> _beforeProjectChange = <Future<void> Function()>[];

  /// Register work that must finish before the open project is closed,
  /// replaced or copied, such as saving unsaved edits into it.
  void addBeforeProjectChange(Future<void> Function() handler) => _beforeProjectChange.add(handler);

  void removeBeforeProjectChange(Future<void> Function() handler) => _beforeProjectChange.remove(handler);

  /// Failures are reported by the handlers themselves; they never block
  /// the project change.
  Future<void> _flushProject() async {
    for (final h in List<Future<void> Function()>.of(_beforeProjectChange)) {
      try {
        await h();
      } catch (e) {
        notify(describeError(e), isError: true);
      }
    }
  }

  Future<bool> createProject(String parentDir, String name) async {
    return _guard(() async {
      await _flushProject();
      project = await engine.createProject(parentDir, name);
      notify('Created project "${project!.name}"');
      await _refreshRecent();
    });
  }

  Future<bool> openProject(String path) async {
    return _guard(() async {
      await _flushProject();
      project = await engine.openProject(path);
      if (project!.migrationNote.isNotEmpty) {
        notify(project!.migrationNote);
      }
      await _refreshRecent();
    });
  }

  Future<void> closeProject() async {
    await _guard(() async {
      await _flushProject();
      await engine.closeProject();
      project = null;
    });
  }

  Future<void> renameProject(String name) async {
    await _guard(() async {
      project = await engine.renameProject(name);
      await _refreshRecent();
    });
  }

  Future<void> forgetRecent(String path) async {
    await _guard(() async {
      await engine.forgetRecentProject(path);
      await _refreshRecent();
    });
  }

  Future<List<String>?> checkIntegrity() async {
    List<String>? issues;
    await _guard(() async => issues = await engine.checkProjectIntegrity());
    return issues;
  }

  Future<void> backupProject() async {
    await _guard(() async {
      final path = await engine.backupProject();
      notify('Backup saved to $path');
    });
  }

  Future<void> saveProjectAs(String dest) async {
    await _guard(() async {
      await _flushProject();
      project = await engine.saveProjectAs(dest);
      notify('Project saved as ${project!.path}');
      await _refreshRecent();
    });
  }

  Future<void> _refreshRecent() async {
    recentProjects = await engine.recentProjects();
  }

  /// Runs [action], reporting failures as notices. Returns success.
  Future<bool> _guard(Future<void> Function() action) async {
    busy = true;
    notifyListeners();
    try {
      await action();
      return true;
    } catch (e) {
      notify(describeError(e), isError: true);
      return false;
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _notices.close();
    notifications.dispose();
    super.dispose();
  }
}

/// An engine timestamp (RFC 3339, UTC) as local `yyyy-MM-dd HH:mm`; text
/// that is not a timestamp is returned as it is.
String describeTime(String stamp) {
  final t = DateTime.tryParse(stamp)?.toLocal();
  if (t == null) {
    return stamp;
  }
  String two(int v) => v.toString().padLeft(2, '0');
  return '${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}:${two(t.minute)}';
}

/// Turn bridge exceptions into readable text.
String describeError(Object e) {
  var s = e.toString();
  const prefixes = <String>['AnyhowException(', 'Exception: '];
  for (final p in prefixes) {
    if (s.startsWith(p)) {
      final inner = s.substring(p.length);
      s = inner.endsWith(')') && p.endsWith('(') ? inner.substring(0, inner.length - 1) : inner;
      break;
    }
  }
  // anyhow appends a captured stack trace when backtraces are enabled (the
  // bridge turns them on for panics); it is noise for the user.
  final trace = s.indexOf(RegExp(r'\n\s*Stack backtrace:'));
  return trace < 0 ? s : s.substring(0, trace).trimRight();
}
