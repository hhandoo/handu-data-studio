import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'pipeline_doc.dart';

/// The text of the dialog that asks the person to approve [items] (from
/// [Engine.pipelineRunReview] or [Engine.schedulerReviewPipeline]).
String reviewMessage(List<RunReviewItemDto> items) {
  final lines = <String>[
    for (final i in items) '• ${i.activityName.isEmpty ? i.activityId : i.activityName} (${i.pipelineId}, ${i.target}): ${i.message}',
  ];
  return '${items.length == 1 ? 'This activity' : 'These ${items.length} activities'} can change data or files, '
      'and a pipeline may come from someone else. Check them before you approve:\n\n${lines.join('\n')}\n\n'
      'Approval is kept until an activity changes.';
}

/// Pipelines state: the project's pipelines, the open pipeline with undo
/// history and autosave, the engine's validation, and the runs of the open
/// pipeline, followed while one is in progress.
class PipelinesController extends ChangeNotifier {
  PipelinesController(
    this.engine,
    this.app, {
    this.autosaveDelay = const Duration(milliseconds: 800),
    this.validateDelay = const Duration(milliseconds: 300),
    this.pollInterval = const Duration(milliseconds: 500),
  }) {
    app.addBeforeProjectChange(flush);
    app.addListener(_onApp);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;
  final Duration autosaveDelay;
  final Duration validateDelay;
  final Duration pollInterval;

  static const int maxUndo = 200;

  List<PipelineSummaryDto> pipelines = <PipelineSummaryDto>[];
  bool loadingList = false;
  bool listLoaded = false;
  bool busy = false;
  bool saving = false;
  String? saveError;

  PipelineDoc? pipeline;

  /// The selected activity, if any.
  String? selected;

  /// What stops the open pipeline from running.
  List<PipelineIssueDto> issues = <PipelineIssueDto>[];
  bool validating = false;

  List<PipelineRunDto> runs = <PipelineRunDto>[];

  /// The run shown in the monitor and on the canvas.
  int? shownRun;
  List<ActivityAttemptDto> attempts = <ActivityAttemptDto>[];

  final List<String> _undo = <String>[];
  final List<String> _redo = <String>[];
  String? _savedJson;
  String? _moveStart;
  String? _projectPath;
  Timer? _saveTimer;
  Timer? _validateTimer;
  Timer? _pollTimer;
  int _validateSeq = 0;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  bool get canUndo => _undo.isNotEmpty;
  bool get canRedo => _redo.isNotEmpty;
  bool get dirty => pipeline != null && pipeline!.toJson() != _savedJson;
  bool get running => runs.any((PipelineRunDto r) => r.status == 'running');
  PipelineRunDto? get shown => runs.where((PipelineRunDto r) => r.id == shownRun).firstOrNull;

  /// Issues about one activity.
  List<String> issuesOf(String activity) => <String>[
    for (final i in issues)
      if (i.activity == activity) i.message,
  ];

  /// The latest attempt of each activity in the shown run.
  Map<String, ActivityAttemptDto> get latestAttempts => <String, ActivityAttemptDto>{for (final a in attempts) a.activityId: a};

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      _reset();
      listLoaded = false;
      pipelines = <PipelineSummaryDto>[];
      _notify();
      if (path != null) {
        unawaited(refresh());
      }
    }
  }

  void _reset() {
    _saveTimer?.cancel();
    _validateTimer?.cancel();
    _pollTimer?.cancel();
    _validateSeq++;
    pipeline = null;
    selected = null;
    issues = <PipelineIssueDto>[];
    runs = <PipelineRunDto>[];
    shownRun = null;
    attempts = <ActivityAttemptDto>[];
    _undo.clear();
    _redo.clear();
    _savedJson = null;
    saveError = null;
  }

  // ---- list ------------------------------------------------------------------------------

  Future<void> refresh() async {
    if (!hasProject) {
      pipelines = <PipelineSummaryDto>[];
      listLoaded = true;
      _notify();
      return;
    }
    loadingList = true;
    _notify();
    try {
      pipelines = await engine.listPipelines();
    } catch (e) {
      app.notify('Could not list pipelines: ${describeError(e)}', isError: true);
    } finally {
      loadingList = false;
      listLoaded = true;
      _notify();
    }
  }

  Future<bool> create(String name) => _run(() async {
    await flush();
    _open(PipelineDoc.fromJson(await engine.createPipeline(name)));
    await refresh();
  });

  Future<bool> open(String id) => _run(() async {
    await flush();
    _open(PipelineDoc.fromJson(await engine.loadPipeline(id)));
  });

  void _open(PipelineDoc doc) {
    _reset();
    pipeline = doc;
    _savedJson = doc.toJson();
    _notify();
    _scheduleValidate(immediate: true);
    unawaited(refreshRuns());
  }

  Future<void> close() async {
    await flush();
    _reset();
    _notify();
    await refresh();
  }

  /// Move the pipeline's file into the project history; callers confirm first.
  Future<bool> delete(String id) => _run(() async {
    if (pipeline?.id == id) {
      _reset();
    }
    await engine.deletePipeline(id);
    app.notify('Pipeline deleted. A copy was kept in the project history.');
    await refresh();
  });

  Future<bool> importFile(String path) => _run(() async {
    await flush();
    final doc = PipelineDoc.fromJson(await engine.importPipelineFile(path));
    await refresh();
    _open(doc);
  });

  Future<bool> exportFile(String path) => _run(() async {
    final p = pipeline;
    if (p != null) {
      await engine.exportPipelineFile(p.toJson(), path);
      app.notify('Exported "${p.name}" to $path');
    }
  });

  // ---- editing ---------------------------------------------------------------------------

  /// Apply [change] as one undoable step; a change that alters nothing records nothing.
  void edit(void Function(PipelineDoc p) change) {
    final p = pipeline;
    if (p == null) {
      return;
    }
    final before = p.toJson();
    change(p);
    if (p.toJson() == before) {
      return;
    }
    _push(before);
    _changed();
  }

  void _push(String before) {
    _undo.add(before);
    if (_undo.length > maxUndo) {
      _undo.removeAt(0);
    }
    _redo.clear();
  }

  void _changed() {
    final p = pipeline;
    if (p != null && selected != null && p.activity(selected!) == null) {
      selected = null;
    }
    _notify();
    _scheduleSave();
    _scheduleValidate();
  }

  void undo() => _travel(_undo, _redo);

  void redo() => _travel(_redo, _undo);

  void _travel(List<String> from, List<String> to) {
    final p = pipeline;
    if (p == null || from.isEmpty) {
      return;
    }
    to.add(p.toJson());
    pipeline = PipelineDoc.fromJson(from.removeLast());
    _changed();
  }

  void select(String? id) {
    if (id != selected) {
      selected = id;
      _notify();
    }
  }

  void rename(String name) {
    final n = name.trim();
    if (n.isNotEmpty) {
      edit((PipelineDoc p) => p.name = n);
    }
  }

  /// Add an activity of [type] (at [at] on the canvas) and select it.
  void addActivity(String type, {Offset? at}) {
    final t = activityType(type);
    if (t == null) {
      return;
    }
    edit((PipelineDoc p) {
      final id = p.freshActivityId(type);
      p.activities.add(<String, Object?>{'id': id, 'name': '${t.label} ${p.activities.length + 1}', 'type': type, ...t.defaults()});
      p.setPosition(id, at ?? Offset(40 + (p.activities.length - 1) % 4 * 240.0, 40 + (p.activities.length - 1) ~/ 4 * 110.0));
      selected = id;
    });
  }

  void removeActivity(String id) => edit((PipelineDoc p) => p.removeActivity(id));

  void duplicateActivity(String id) {
    edit((PipelineDoc p) {
      final a = p.copy().activity(id);
      if (a == null) {
        return;
      }
      final fresh = p.freshActivityId(a['type']! as String);
      a
        ..['id'] = fresh
        ..['name'] = '${a['name']} (copy)'
        ..remove('depends_on');
      p.activities.add(a);
      p.setPosition(fresh, p.positionOf(id) + const Offset(30, 30));
      selected = fresh;
    });
  }

  /// Set parameter [key] of activity [id]; null removes it.
  void setField(String id, String key, Object? value) {
    edit((PipelineDoc p) {
      final a = p.activity(id);
      if (a == null) {
        return;
      }
      if (value == null) {
        a.remove(key);
      } else {
        a[key] = value;
      }
    });
  }

  /// Set [key] of the retry policy of activity [id].
  void setRetry(String id, String key, num value) {
    edit((PipelineDoc p) {
      final a = p.activity(id);
      if (a == null) {
        return;
      }
      final retry = (a['retry'] as Map<String, Object?>?) ?? <String, Object?>{'count': 0, 'interval_secs': 0, 'backoff': 1.0};
      retry[key] = value;
      if ((retry['count'] as num? ?? 0) == 0) {
        a.remove('retry');
      } else {
        a['retry'] = retry;
      }
    });
  }

  /// Make [to] depend on [from], as when a link is dragged from one box to
  /// another. Returns why it was refused, or null when it was added.
  String? connect(String from, String to) {
    final p = pipeline;
    final target = p?.activity(to);
    if (p == null || target == null || p.activity(from) == null) {
      return null;
    }
    if (from == to) {
      return 'An activity cannot depend on itself';
    }
    if (PipelineDoc.dependencies(target).any((Map<String, Object?> d) => d['activity'] == from)) {
      return '${target['name'] ?? to} already depends on ${p.activity(from)!['name'] ?? from}';
    }
    // `from` must not already wait for `to`, directly or through others.
    final seen = <String>{};
    final stack = <String>[from];
    while (stack.isNotEmpty) {
      final at = stack.removeLast();
      if (at == to) {
        return 'That link would make a loop: ${p.activity(from)!['name'] ?? from} already waits for ${target['name'] ?? to}';
      }
      if (seen.add(at)) {
        final a = p.activity(at);
        if (a != null) {
          stack.addAll(PipelineDoc.dependencies(a).map((Map<String, Object?> d) => '${d['activity']}'));
        }
      }
    }
    addDependency(to, from);
    return null;
  }

  void addDependency(String id, String on, {String condition = 'succeeded'}) {
    if (id == on) {
      return;
    }
    edit((PipelineDoc p) {
      final a = p.activity(id);
      if (a == null || PipelineDoc.dependencies(a).any((Map<String, Object?> d) => d['activity'] == on)) {
        return;
      }
      final deps = (a['depends_on'] as List<Object?>?) ?? <Object?>[];
      a['depends_on'] = deps..add(<String, Object?>{'activity': on, 'condition': condition});
    });
  }

  void setDependencyCondition(String id, String on, String condition) {
    edit((PipelineDoc p) {
      final a = p.activity(id);
      for (final d in a == null ? const <Map<String, Object?>>[] : PipelineDoc.dependencies(a)) {
        if (d['activity'] == on) {
          d['condition'] = condition;
        }
      }
    });
  }

  void removeDependency(String id, String on) {
    edit((PipelineDoc p) {
      final a = p.activity(id);
      final deps = a?['depends_on'] as List<Object?>?;
      deps?.removeWhere((Object? d) => (d as Map<String, Object?>?)?['activity'] == on);
      if (deps != null && deps.isEmpty) {
        a!.remove('depends_on');
      }
    });
  }

  /// Dragging a box: [beginMove], any number of [moveTo], then [endMove]
  /// records one undo step.
  void beginMove() => _moveStart = pipeline?.toJson();

  void moveTo(String id, Offset at) {
    final p = pipeline;
    if (p == null) {
      return;
    }
    p.setPosition(id, Offset(at.dx.clamp(0, 20000), at.dy.clamp(0, 20000)));
    _notify();
  }

  void endMove() {
    final before = _moveStart;
    _moveStart = null;
    if (before != null && pipeline != null && pipeline!.toJson() != before) {
      _push(before);
      _notify();
      _scheduleSave();
    }
  }

  // ---- validation ------------------------------------------------------------------------

  void _scheduleValidate({bool immediate = false}) {
    _validateTimer?.cancel();
    _validateTimer = Timer(immediate ? Duration.zero : validateDelay, () => unawaited(_validate()));
  }

  Future<void> _validate() async {
    final p = pipeline;
    if (p == null) {
      return;
    }
    final seq = ++_validateSeq;
    validating = true;
    _notify();
    try {
      final result = await engine.validatePipeline(p.toJson());
      if (seq == _validateSeq && !_disposed) {
        issues = result;
      }
    } catch (e) {
      if (seq == _validateSeq && !_disposed) {
        issues = <PipelineIssueDto>[PipelineIssueDto(message: describeError(e))];
      }
    } finally {
      if (seq == _validateSeq) {
        validating = false;
        _notify();
      }
    }
  }

  // ---- runs ------------------------------------------------------------------------------

  /// Save, then run the pipeline as it is (a debug run). With [resumeFrom],
  /// what succeeded in that run is reused.
  Future<void> startRun({int? resumeFrom}) async {
    final p = pipeline;
    if (p == null || busy) {
      return;
    }
    await flush();
    _validateTimer?.cancel();
    await _validate();
    if (pipeline != p) {
      return;
    }
    if (issues.isNotEmpty) {
      app.notify('Fix the problems listed before running the pipeline.', isError: true);
      return;
    }
    await _run(() async {
      if (!await _approve(p)) {
        return;
      }
      final id = await engine.startPipelineRun(p.toJson(), resumeFrom: resumeFrom);
      if (pipeline != p) {
        return;
      }
      shownRun = id;
      await refreshRuns();
    });
  }

  /// Asks the person to approve what a run needs approved (see
  /// [Engine.pipelineRunReview]); set by the Pipelines page while it is
  /// shown. Without it such a run is refused.
  Future<bool> Function(String title, String message)? confirmReview;

  /// Ask for and record approval of what a run of [p] needs approved; true
  /// when the run may start.
  Future<bool> _approve(PipelineDoc p) async {
    final items = await engine.pipelineRunReview(p.toJson());
    if (_disposed || pipeline != p) {
      return false;
    }
    if (items.isEmpty) {
      return true;
    }
    final confirm = confirmReview;
    if (confirm == null) {
      app.notify('This pipeline changes data or files and needs your approval; open Pipelines to run it.', isError: true);
      return false;
    }
    final ok = await confirm('Run these activities?', reviewMessage(items));
    if (!ok || _disposed || pipeline != p) {
      return false;
    }
    await engine.approvePipelineActivities(<String>[for (final i in items) i.fingerprint]);
    return !_disposed;
  }

  Future<void> cancelRun() async {
    final r = runs.where((PipelineRunDto r) => r.status == 'running').firstOrNull;
    if (r == null) {
      return;
    }
    try {
      await engine.cancelPipelineRun(r.id);
    } catch (e) {
      app.notify('Could not stop the run: ${describeError(e)}', isError: true);
    }
    await refreshRuns();
  }

  /// Show run [id] in the monitor and on the canvas.
  Future<void> showRun(int id) async {
    shownRun = id;
    _notify();
    await _loadAttempts();
  }

  /// Read the runs of the open pipeline (and the shown run's attempts); keep
  /// reading while one is in progress.
  Future<void> refreshRuns() async {
    final p = pipeline;
    if (p == null) {
      return;
    }
    try {
      final list = await engine.pipelineRuns(p.id);
      if (pipeline?.id != p.id || _disposed) {
        return;
      }
      runs = list;
      shownRun ??= list.firstOrNull?.id;
      await _loadAttempts();
    } catch (e) {
      app.notify('Could not read the runs: ${describeError(e)}', isError: true);
    }
    _pollTimer?.cancel();
    if (running && !_disposed) {
      _pollTimer = Timer(pollInterval, () => unawaited(refreshRuns()));
    }
    _notify();
  }

  Future<void> _loadAttempts() async {
    final id = shownRun;
    if (id == null) {
      attempts = <ActivityAttemptDto>[];
      return;
    }
    final list = await engine.pipelineRunAttempts(id);
    if (shownRun == id && !_disposed) {
      attempts = list;
      _notify();
    }
  }

  // ---- saving ----------------------------------------------------------------------------

  void _scheduleSave() {
    _saveTimer?.cancel();
    _saveTimer = Timer(autosaveDelay, () => unawaited(_save()));
  }

  /// Save now if there are unsaved edits.
  Future<void> flush() async {
    _saveTimer?.cancel();
    await _save();
  }

  Future<void> _save() async {
    final p = pipeline;
    if (p == null || !hasProject) {
      return;
    }
    final json = p.toJson();
    if (json == _savedJson) {
      return;
    }
    saving = true;
    _notify();
    try {
      await engine.savePipeline(json);
      _savedJson = json;
      saveError = null;
    } catch (e) {
      final msg = describeError(e);
      if (saveError != msg) {
        app.notify('Could not save the pipeline: $msg', isError: true);
      }
      saveError = msg;
    } finally {
      saving = false;
      _notify();
    }
  }

  /// Save pending edits and stop a run in progress before the app exits.
  Future<void> closeAll() async {
    if (running) {
      await cancelRun();
    }
    await flush();
    _reset();
    _notify();
  }

  Future<bool> _run(Future<void> Function() action) async {
    busy = true;
    _notify();
    try {
      await action();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    } finally {
      busy = false;
      _notify();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    app.removeBeforeProjectChange(flush);
    app.removeListener(_onApp);
    _saveTimer?.cancel();
    _validateTimer?.cancel();
    _pollTimer?.cancel();
    super.dispose();
  }
}
