import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import '../pipelines/pipelines_controller.dart' show reviewMessage;

/// Schedules: the scheduler running in the app (started after the engine is
/// ready, stopped before exit), the triggers, and the history of the
/// selected one. While the page is shown ([watch]), state is refreshed on a
/// timer so runs started by schedules appear as they happen.
class SchedulerController extends ChangeNotifier {
  SchedulerController(this.engine, this.app, {this.pollInterval = const Duration(seconds: 2)}) {
    app.addListener(_onApp);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;
  final Duration pollInterval;

  SchedulerStatusDto? status;
  List<TriggerDto> triggers = <TriggerDto>[];
  String? selected;
  List<OccurrenceDto> history = <OccurrenceDto>[];
  List<SchedulerEventDto> events = <SchedulerEventDto>[];

  /// The open project's pipelines, for the trigger editor.
  List<PipelineSummaryDto> pipelines = <PipelineSummaryDto>[];

  /// The name of a pipeline of the open project, or its id when it is not
  /// one (a trigger saved in another project).
  String pipelineName(String id) => pipelines.where((PipelineSummaryDto p) => p.id == id).firstOrNull?.name ?? id;
  List<String> timezones = <String>[];

  bool loaded = false;
  bool loading = false;

  /// What is being done, for disabling controls ("save", "delete", …).
  String? busy;
  String? error;

  /// Why the scheduler could not start; kept until it starts.
  String? startError;

  Timer? _poll;
  int _watchers = 0;
  String? _projectPath;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  bool get running => status?.running ?? false;
  TriggerDto? get current => triggers.where((TriggerDto t) => t.id == selected).firstOrNull;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      unawaited(_loadPipelines());
    }
  }

  /// Start running schedules in the app. Failures are shown on the page,
  /// never block startup.
  Future<void> start() async {
    try {
      status = await engine.schedulerStart();
      startError = null;
    } on Object catch (e) {
      startError = 'The scheduler could not start: ${describeError(e)}';
    }
    _notify();
  }

  /// Stop running schedules (runs in progress are cancelled).
  Future<void> stop() async {
    try {
      await engine.schedulerStop();
      status = await engine.schedulerStatus();
    } on Object catch (e) {
      error = describeError(e);
    }
    _notify();
  }

  /// The page is shown: load once and refresh on a timer until [unwatch].
  void watch() {
    _watchers++;
    if (!loaded && !loading) {
      unawaited(refresh());
    }
    _poll ??= Timer.periodic(pollInterval, (_) => unawaited(refresh(quiet: true)));
  }

  void unwatch() {
    _watchers = (_watchers - 1).clamp(0, 1 << 20);
    if (_watchers == 0) {
      _poll?.cancel();
      _poll = null;
    }
  }

  Future<void> refresh({bool quiet = false}) async {
    if (_disposed || (quiet && loading)) {
      return;
    }
    loading = true;
    if (!quiet) {
      _notify();
    }
    try {
      final s = await engine.schedulerStatus();
      final t = await engine.schedulerTriggers();
      if (_disposed) {
        return;
      }
      status = s;
      triggers = t;
      if (selected != null && !t.any((TriggerDto x) => x.id == selected)) {
        selected = null;
      }
      selected ??= t.firstOrNull?.id;
      await _loadSelected();
      if (!loaded) {
        await _loadPipelines();
        timezones = await engine.schedulerTimezones();
      }
      loaded = true;
      if (!quiet) {
        error = null;
      }
    } on Object catch (e) {
      error = describeError(e);
    } finally {
      loading = false;
      _notify();
    }
  }

  Future<void> _loadSelected() async {
    final id = selected;
    if (id == null) {
      history = <OccurrenceDto>[];
      events = await engine.schedulerEvents(limit: 50);
      return;
    }
    final h = await engine.schedulerHistory(id, limit: 200);
    final e = await engine.schedulerEvents(triggerId: id, limit: 50);
    if (selected == id) {
      history = h;
      events = e;
    }
  }

  Future<void> _loadPipelines() async {
    if (!hasProject) {
      pipelines = <PipelineSummaryDto>[];
      _notify();
      return;
    }
    try {
      final list = await engine.listPipelines();
      if (_disposed) {
        return;
      }
      pipelines = list.where((PipelineSummaryDto p) => p.error == null).toList();
    } on Object catch (e) {
      pipelines = <PipelineSummaryDto>[];
      error = describeError(e);
    }
    _notify();
  }

  Future<void> select(String id) async {
    if (selected == id) {
      return;
    }
    selected = id;
    history = <OccurrenceDto>[];
    events = <SchedulerEventDto>[];
    _notify();
    try {
      await _loadSelected();
    } on Object catch (e) {
      error = describeError(e);
    }
    _notify();
  }

  /// The runs due over the next week, for the calendar (null until read).
  List<CalendarEntryDto>? calendar;
  String? calendarError;

  /// Read the runs due over the next [days] days for the calendar.
  Future<void> loadCalendar({int days = 7}) async {
    try {
      final list = await engine.schedulerCalendar(days: days);
      if (_disposed) {
        return;
      }
      calendar = list;
      calendarError = null;
    } on Object catch (e) {
      if (_disposed) {
        return;
      }
      calendar = const <CalendarEntryDto>[];
      calendarError = describeError(e);
    }
    _notify();
  }

  /// The next occurrences of a definition, or the reason it is not valid.
  Future<(List<PreviewDto>, String?)> preview(String definitionJson) async {
    try {
      return (await engine.schedulerPreview(definitionJson, count: 5), null);
    } on Object catch (e) {
      return (<PreviewDto>[], describeError(e));
    }
  }

  Future<bool> _act(String what, Future<void> Function() work, {String? done}) async {
    busy = what;
    error = null;
    _notify();
    try {
      await work();
      if (done != null) {
        app.notify(done);
      }
      busy = null;
      await refresh(quiet: true);
      return true;
    } on Object catch (e) {
      error = describeError(e);
      return false;
    } finally {
      busy = null;
      _notify();
    }
  }

  /// Asks the person to approve what a scheduled run would carry out
  /// without asking (see [Engine.schedulerReviewPipeline]); set by the
  /// Schedules page while it is shown. Without it such a schedule is not
  /// saved.
  Future<bool> Function(String title, String message)? confirmReview;

  /// Ask for and record approval of what a schedule of [pipelineId] needs
  /// approved; null when the schedule may be saved, else why not.
  Future<String?> _approve(String pipelineId, String sourceCommit) async {
    final List<RunReviewItemDto> items;
    try {
      items = await engine.schedulerReviewPipeline(pipelineId, sourceCommit: sourceCommit);
    } on Object catch (e) {
      return describeError(e);
    }
    if (items.isEmpty || _disposed) {
      return _disposed ? 'closed' : null;
    }
    final confirm = confirmReview;
    if (confirm == null) {
      return 'This pipeline changes data or files and needs your approval; open Schedules to save it.';
    }
    final ok = await confirm('Schedule these activities?', reviewMessage(items));
    if (_disposed) {
      return 'closed';
    }
    if (!ok) {
      return 'The schedule was not saved: what the pipeline does was not approved.';
    }
    try {
      await engine.approvePipelineActivities(<String>[for (final i in items) i.fingerprint]);
    } on Object catch (e) {
      return describeError(e);
    }
    return null;
  }

  /// Save a trigger; returns null when saved, else why not. What a run of it
  /// would do that needs approval is asked about first.
  Future<String?> save({
    String? id,
    required String name,
    required String definitionJson,
    required bool enabled,
    required String pipelineId,
    required int maxConcurrent,
    String sourceCommit = '',
  }) async {
    final refused = await _approve(pipelineId, sourceCommit);
    if (refused != null) {
      return refused;
    }
    String? saved;
    final ok = await _act('save', () async {
      saved = await engine.schedulerSaveTrigger(
        id: id,
        name: name,
        definitionJson: definitionJson,
        enabled: enabled,
        pipelineId: pipelineId,
        maxConcurrent: maxConcurrent,
        sourceCommit: sourceCommit,
      );
    }, done: id == null ? 'Trigger "$name" created' : 'Trigger "$name" saved');
    if (ok && saved != null) {
      selected = saved;
      await refresh(quiet: true);
      return null;
    }
    return error;
  }

  Future<void> setEnabled(TriggerDto t, bool enabled) =>
      _act('enable', () => engine.schedulerSetEnabled(t.id, enabled), done: enabled ? '"${t.name}" turned on' : '"${t.name}" turned off');

  Future<void> delete(TriggerDto t) => _act('delete', () => engine.schedulerDeleteTrigger(t.id), done: 'Trigger "${t.name}" removed');

  Future<void> runNow(TriggerDto t) => _act('run', () => engine.schedulerRunNow(t.id), done: 'A run of "${t.name}" is queued');

  /// Raise the custom event [name], which starts every trigger waiting for it.
  Future<void> raiseEvent(String name) => _act('raise', () => engine.schedulerRaiseEvent(name), done: 'Event "$name" raised');

  Future<void> cancelRuns(TriggerDto t) =>
      _act('cancel', () => engine.schedulerCancelRuns(t.id), done: 'Cancelling the runs of "${t.name}"');

  @override
  void dispose() {
    _disposed = true;
    _poll?.cancel();
    app.removeListener(_onApp);
    super.dispose();
  }
}
