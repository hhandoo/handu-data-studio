import 'dart:async';

import 'scope.dart';

/// Release native resources before the process exits (for example when an
/// installer replaces the app): close Explorer and SQL Studio tabs and their
/// engine handles, save and close the open recipe, stop running schedules
/// (cancelling scheduled runs in progress), disconnect database sessions
/// and close the project.
/// Failures are reported by the controllers and never block the exit; the
/// whole sequence is bounded by [timeout].
Future<void> prepareForExit(AppScope scope, {Duration timeout = const Duration(seconds: 5)}) async {
  Future<void> run() async {
    // Remember the open tabs before they are closed.
    await scope.openTabs.stop();
    await scope.explorer.closeAll();
    await scope.sqlStudio.closeAll();
    await scope.prep.closeAll();
    await scope.pipelines.closeAll();
    await scope.scheduler.stop();
    for (final id in scope.connections.sessions.keys.toList()) {
      await scope.connections.disconnect(id);
    }
    if (scope.app.project != null) {
      await scope.app.closeProject();
    }
  }

  await run().timeout(timeout, onTimeout: () {});
}
