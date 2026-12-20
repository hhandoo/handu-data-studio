import 'package:flutter/foundation.dart';

import '../app/app_controller.dart' show describeError;
import '../engine/engine.dart';

/// The background runtime as Settings shows it: whether it runs, how the
/// system starts it (as the system reports it), and which connections runs
/// may open without the app.
class BackgroundRuntimeController extends ChangeNotifier {
  BackgroundRuntimeController(this._engine);

  final Engine _engine;

  BackgroundRuntimeDto? status;
  List<ConnectionProfileDto> connections = const <ConnectionProfileDto>[];
  Set<String> allowed = <String>{};
  bool busy = false;
  String? error;
  bool _disposed = false;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  Future<void> refresh() async {
    try {
      final s = await _engine.backgroundRuntimeStatus();
      final tree = await _engine.connectionTree();
      final ids = await _engine.unattendedConnections();
      if (_disposed) {
        return;
      }
      status = s;
      connections = List<ConnectionProfileDto>.of(tree.connections)
        ..sort((ConnectionProfileDto a, ConnectionProfileDto b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
      allowed = ids.toSet();
      error = null;
    } on Object catch (e) {
      error = describeError(e);
    }
    _notify();
  }

  Future<void> _act(Future<BackgroundRuntimeDto> Function() action) async {
    if (busy) {
      return;
    }
    busy = true;
    error = null;
    _notify();
    try {
      final s = await action();
      if (_disposed) {
        return;
      }
      status = s;
    } on Object catch (e) {
      error = describeError(e);
    }
    busy = false;
    _notify();
  }

  /// Have the system start the runtime (and start it now).
  Future<void> install() => _act(_engine.installBackgroundRuntime);

  /// Stop the runtime and remove its start-up entry.
  Future<void> remove() => _act(_engine.removeBackgroundRuntime);

  /// Stop the runtime now.
  Future<void> stop() => _act(_engine.stopBackgroundRuntime);

  Future<void> setAllowed(String id, bool value) async {
    error = null;
    try {
      await _engine.setUnattendedConnection(id, value);
      if (_disposed) {
        return;
      }
      if (value) {
        allowed = <String>{...allowed, id};
      } else {
        allowed = <String>{...allowed}..remove(id);
      }
    } on Object catch (e) {
      error = describeError(e);
    }
    _notify();
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// How the system starts the runtime, in words.
String describeStartMode(String mode) => switch (mode) {
  'not_installed' => 'Not set to start with the system',
  'manual' => 'Installed, but not set to start by itself',
  'at_login' => 'Starts when you log in',
  'at_boot' => 'Starts when the computer starts, before you log in',
  _ => 'Starting with the system is not available on this platform yet',
};
