import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// Update discovery and installation state. All network work happens in the
/// Rust updater; this controller only sequences user decisions.
class UpdateController extends ChangeNotifier {
  UpdateController(this.engine);

  final Engine engine;

  UpdateStatus? status;
  UpdatePreferencesDto? preferences;
  bool checking = false;
  DownloadProgress? download;
  bool downloading = false;
  String? error;
  StreamSubscription<DownloadProgress>? _sub;

  /// True when a compatible update is available (drives badges).
  bool get updateAvailable => status?.state == UpdateState.available;

  UpdateSourceInfo get source => engine.updateSourceInfo();

  Future<void> loadPreferences() async {
    try {
      preferences = await engine.updatePreferences();
    } catch (e) {
      error = describeError(e);
    }
    notifyListeners();
  }

  /// Automatic check at launch: asynchronous, never blocks startup, and
  /// silently respects schedule, offline mode and user settings.
  Future<UpdateStatus?> checkOnLaunch() async {
    try {
      final s = await engine.checkUpdates(manual: false);
      if (s.state == UpdateState.available || status == null) {
        status = s;
      }
      await loadPreferences();
      return s;
    } catch (_) {
      return null; // startup checks are best-effort and silent
    }
  }

  Future<UpdateStatus?> checkNow() async {
    checking = true;
    error = null;
    notifyListeners();
    try {
      status = await engine.checkUpdates(manual: true);
      await loadPreferences();
      return status;
    } catch (e) {
      error = describeError(e);
      return null;
    } finally {
      checking = false;
      notifyListeners();
    }
  }

  Future<void> setPreferences({required bool checkOnStartup, required bool prerelease, required int frequencyHours}) async {
    await engine.setUpdatePreferences(checkOnStartup: checkOnStartup, prereleaseChannel: prerelease, frequencyHours: frequencyHours);
    await loadPreferences();
  }

  Future<void> skip(String version) async {
    await engine.skipUpdateVersion(version);
    status = null;
    await loadPreferences();
  }

  Future<void> remindLater() async {
    await engine.remindUpdateLater(24);
    await loadPreferences();
  }

  Future<void> clearSkipped() async {
    await engine.clearSkippedVersions();
    await loadPreferences();
  }

  /// Start downloading the offered update; completes when the download has
  /// finished (successfully or not). Check [download] for the outcome.
  Future<void> startDownload() async {
    if (downloading) {
      return;
    }
    downloading = true;
    download = null;
    error = null;
    notifyListeners();
    final done = Completer<void>();
    _sub = engine.downloadUpdate().listen(
      (DownloadProgress p) {
        download = p;
        if (p.done) {
          downloading = false;
          error = p.error;
        }
        notifyListeners();
      },
      onError: (Object e) {
        downloading = false;
        error = describeError(e);
        notifyListeners();
        if (!done.isCompleted) {
          done.complete();
        }
      },
      onDone: () {
        downloading = false;
        notifyListeners();
        if (!done.isCompleted) {
          done.complete();
        }
      },
    );
    return done.future;
  }

  Future<void> cancelDownload() => engine.cancelUpdateDownload();

  Future<bool> install() async {
    try {
      await engine.installDownloadedUpdate();
      return true;
    } catch (e) {
      error = describeError(e);
      notifyListeners();
      return false;
    }
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }
}
