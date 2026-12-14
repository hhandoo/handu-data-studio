import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';

enum Workspace { home, explorer, modeler, connections, sqlStudio, settings }

/// A transient message for the user (rendered as a snackbar by the shell).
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

  EngineStatus? status;
  Object? startupError;
  ThemeMode themeMode = ThemeMode.system;
  Workspace workspace = Workspace.home;
  ProjectSummary? project;
  List<RecentProjectDto> recentProjects = <RecentProjectDto>[];
  NetworkSettingsDto network = const NetworkSettingsDto(offlineMode: false, blockDatabaseConnections: false, updateChecksEnabled: true);
  bool busy = false;

  Stream<Notice> get notices => _notices.stream;
  bool get ready => status != null;

  void notify(String message, {bool isError = false}) => _notices.add(Notice(message, isError: isError));

  /// Initialise the native engine and load persisted settings.
  Future<void> start({String? dataDirOverride}) async {
    try {
      status = await engine.init(dataDirOverride: dataDirOverride);
      themeMode = _parseTheme(await engine.themeMode());
      network = await engine.networkSettings();
      recentProjects = await engine.recentProjects();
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
    }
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

  Future<bool> createProject(String parentDir, String name) async {
    return _guard(() async {
      project = await engine.createProject(parentDir, name);
      notify('Created project "${project!.name}"');
      await _refreshRecent();
    });
  }

  Future<bool> openProject(String path) async {
    return _guard(() async {
      project = await engine.openProject(path);
      if (project!.migrationNote.isNotEmpty) {
        notify(project!.migrationNote);
      }
      await _refreshRecent();
    });
  }

  Future<void> closeProject() async {
    await _guard(() async {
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
    super.dispose();
  }
}

/// Turn bridge exceptions into readable text.
String describeError(Object e) {
  final s = e.toString();
  const prefixes = <String>['AnyhowException(', 'Exception: '];
  for (final p in prefixes) {
    if (s.startsWith(p)) {
      final inner = s.substring(p.length);
      return inner.endsWith(')') && p.endsWith('(') ? inner.substring(0, inner.length - 1) : inner;
    }
  }
  return s;
}
