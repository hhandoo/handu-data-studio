import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// The kernel of the open notebook.
enum KernelState { none, starting, idle, busy, dead }

/// One cell of the open notebook, as the editor holds it.
class NbCell {
  NbCell({
    required this.id,
    required this.type,
    required this.source,
    required this.outputs,
    required this.metadataJson,
    this.executionCount,
  });

  factory NbCell.fromDto(NotebookCellDto d) => NbCell(
    id: d.id,
    type: d.cellType,
    source: d.source,
    outputs: decodeOutputs(d.outputsJson),
    metadataJson: d.metadataJson,
    executionCount: d.executionCount,
  );

  final String id;

  /// `code`, `sql`, `markdown` or `raw`.
  String type;
  String source;
  List<Map<String, Object?>> outputs;
  String metadataJson;
  int? executionCount;

  bool queued = false;
  bool running = false;

  /// `ok` or `error` after a run in this session.
  String? status;
  int? elapsedMs;

  bool get runs => type == 'code' || type == 'sql';

  NotebookCellDto toDto() => NotebookCellDto(
    id: id,
    cellType: type,
    source: source,
    executionCount: executionCount,
    outputsJson: jsonEncode(outputs),
    metadataJson: metadataJson,
  );
}

/// nbformat outputs from JSON; anything that is not a list of objects is dropped.
List<Map<String, Object?>> decodeOutputs(String? json) {
  if (json == null || json.isEmpty) {
    return <Map<String, Object?>>[];
  }
  try {
    final v = jsonDecode(json);
    if (v is List) {
      return <Map<String, Object?>>[
        for (final o in v)
          if (o is Map) o.cast<String, Object?>(),
      ];
    }
  } on FormatException {
    // Not JSON: shown as no outputs.
  }
  return <Map<String, Object?>>[];
}

String _newCellId() {
  final r = Random.secure();
  return List<String>.generate(12, (_) => r.nextInt(16).toRadixString(16)).join();
}

/// State of the Notebooks workspace: the base Python and its environments,
/// the project's notebooks, the open notebook with its kernel, and cell
/// runs. Notebooks made in the app, or trusted after review, may run; any
/// other is shown read-only until the person trusts it.
class NotebookController extends ChangeNotifier {
  NotebookController(this.engine, this.app) {
    app.addListener(_onApp);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;

  static const Duration autosaveDelay = Duration(milliseconds: 800);

  PythonStatusDto? python;
  List<PythonEnvDto> envs = <PythonEnvDto>[];
  List<NotebookSummaryDto> notebooks = <NotebookSummaryDto>[];
  List<String> warehouses = <String>[];
  bool loaded = false;
  bool loading = false;

  /// The open notebook (project-relative path), if any.
  String? path;
  List<NbCell> cells = <NbCell>[];
  String metadataJson = '{}';
  bool trusted = false;
  String? warehouse;
  String? environment;

  /// The engine's code fingerprint of the notebook as last opened, saved or
  /// trusted: sent back with each save, which keeps trust only when it is
  /// the trusted file's (content held from an untrusted version never
  /// becomes trusted by saving it).
  String fingerprint = '';
  String? selectedId;

  KernelDto? kernel;
  KernelState kernelState = KernelState.none;

  bool dirty = false;
  bool saving = false;
  String? saveError;

  /// The `input()` the running cell waits for.
  ({String cellId, String prompt, bool password})? pendingInput;

  /// Values the last run recorded with `hds.output`.
  Map<String, Object?> runOutputs = <String, Object?>{};

  /// The running operation ("Creating environment…"), if any.
  String? busy;

  final List<String> _queue = <String>[];
  bool _draining = false;
  Timer? _saveTimer;
  String? _projectPath;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  bool get pythonReady => python?.problem == null && python?.executable != null;
  bool get running => _draining;

  NbCell? cell(String id) => cells.where((NbCell c) => c.id == id).firstOrNull;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final p = app.project?.path;
    if (p != _projectPath) {
      _projectPath = p;
      unawaited(_closeNotebook());
      notebooks = <NotebookSummaryDto>[];
      loaded = false;
      _notify();
      if (p != null) {
        unawaited(refresh());
      }
    }
  }

  Future<void> ensureLoaded() async {
    if (!loaded && !loading) {
      await refresh();
    }
  }

  /// Python status, environments, warehouses and the notebook list.
  Future<void> refresh() async {
    loading = true;
    _notify();
    try {
      final py = await engine.pythonStatus();
      final e = await engine.pythonEnvs();
      final w = await engine.warehouseList();
      final n = hasProject ? await engine.notebooksList() : <NotebookSummaryDto>[];
      if (_disposed) {
        return;
      }
      python = py;
      envs = e;
      warehouses = <String>[for (final x in w) x.name];
      notebooks = n;
      loaded = true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
    } finally {
      loading = false;
      _notify();
    }
  }

  Future<T?> _run<T>(String label, Future<T> Function() op, {String Function(T)? done}) async {
    busy = label;
    _notify();
    try {
      final r = await op();
      if (done != null && !_disposed) {
        app.notify(done(r));
      }
      return r;
    } catch (e) {
      if (!_disposed) {
        app.notify(describeError(e), isError: true);
      }
      return null;
    } finally {
      busy = null;
      _notify();
    }
  }

  /// Like [_run] for operations without a result; returns whether it succeeded.
  Future<bool> _runOk(String label, Future<void> Function() op, {String? done}) async {
    busy = label;
    _notify();
    try {
      await op();
      if (done != null && !_disposed) {
        app.notify(done);
      }
      return true;
    } catch (e) {
      if (!_disposed) {
        app.notify(describeError(e), isError: true);
      }
      return false;
    } finally {
      busy = null;
      _notify();
    }
  }

  // ---- Python -------------------------------------------------------------------------

  Future<void> setInterpreter(String? exe) async {
    final r = await _run<PythonStatusDto>(
      'Checking Python…',
      () => engine.pythonSetInterpreter(exe),
      done: (PythonStatusDto s) => exe == null ? 'Python choice cleared' : 'Using Python ${s.version ?? ''}',
    );
    if (r != null) {
      python = r;
      _notify();
    }
  }

  Future<void> setLimits({int? memoryMb, int? cpuSecs}) async {
    final r = await _run<PythonStatusDto>(
      'Saving kernel limits…',
      () => engine.pythonSetLimits(
        memoryMb: memoryMb == null ? null : BigInt.from(memoryMb),
        cpuSecs: cpuSecs == null ? null : BigInt.from(cpuSecs),
      ),
      done: (PythonStatusDto s) => 'Kernel limits saved; they apply to kernels started from now on',
    );
    if (r != null) {
      python = r;
      _notify();
    }
  }

  Future<void> setBlockNetwork(bool blocked) async {
    final r = await _run<PythonStatusDto>(
      blocked ? 'Blocking network access for Python…' : 'Allowing network access for Python…',
      () => engine.pythonSetBlockNetwork(blocked),
      done: (PythonStatusDto s) => blocked
          ? 'Python kernels started from now on cannot reach the network'
          : s.networkBlocked
          ? 'Saved; Python stays cut off from the network while offline mode is on'
          : 'Python kernels started from now on may reach the network',
    );
    if (r != null) {
      python = r;
      _notify();
    }
  }

  Future<void> createEnv(String name, {required bool inherit}) async {
    final r = await _run<PythonEnvDto>(
      'Creating environment…',
      () => engine.pythonEnvCreate(name.trim(), inherit: inherit),
      done: (PythonEnvDto e) => 'Environment "${e.name}" created',
    );
    if (r != null) {
      envs = await engine.pythonEnvs();
      _notify();
    }
  }

  Future<List<PythonPackageDto>?> packages(String env) =>
      _run<List<PythonPackageDto>>('Listing packages…', () => engine.pythonEnvPackages(env));

  Future<bool> install(
    String env, {
    List<String> wheels = const <String>[],
    String? requirements,
    List<String> findLinks = const <String>[],
  }) async =>
      await _run<String>(
        'Installing offline…',
        () => engine.pythonEnvInstall(env, wheels: wheels, requirements: requirements, findLinks: findLinks),
        done: (String _) => 'Installed into "$env"',
      ) !=
      null;

  Future<bool> uninstall(String env, String package) =>
      _runOk('Removing $package…', () => engine.pythonEnvUninstall(env, package), done: 'Removed $package from "$env"');

  Future<void> exportEnv(String env, String dest) async {
    await _runOk('Exporting…', () => engine.pythonEnvExport(env, dest), done: 'Requirements written to $dest');
  }

  Future<void> retireEnv(String env) async {
    final r = await _run<String>(
      'Removing environment…',
      () => engine.pythonEnvRetire(env),
      done: (String to) => 'Environment moved to $to',
    );
    if (r != null) {
      envs = await engine.pythonEnvs();
      if (environment == env) {
        await setEnvironment(null);
      }
      _notify();
    }
  }

  // ---- notebook files -----------------------------------------------------------------

  void _load(NotebookDocDto d) {
    path = d.path;
    cells = <NbCell>[for (final c in d.cells) NbCell.fromDto(c)];
    metadataJson = d.metadataJson;
    trusted = d.trusted;
    warehouse = d.warehouse;
    environment = d.environment;
    fingerprint = d.fingerprint;
    selectedId = cells.firstOrNull?.id;
    dirty = false;
    saveError = null;
    pendingInput = null;
    runOutputs = <String, Object?>{};
  }

  Future<void> _closeNotebook() async {
    _saveTimer?.cancel();
    if (dirty && path != null) {
      await save();
    }
    await _stopKernel();
    path = null;
    cells = <NbCell>[];
    selectedId = null;
    _queue.clear();
  }

  Future<void> open(String p) async {
    if (p == path) {
      return;
    }
    await _closeNotebook();
    final d = await _run<NotebookDocDto>('Opening…', () => engine.notebookOpen(p));
    if (d != null && !_disposed) {
      _load(d);
      _notify();
    }
  }

  Future<void> create(String name) async {
    await _closeNotebook();
    final d = await _run<NotebookDocDto>('Creating…', () => engine.notebookCreate(name.trim()));
    if (d != null && !_disposed) {
      _load(d);
      notebooks = await engine.notebooksList();
      _notify();
    }
  }

  Future<void> importFile(String source) async {
    await _closeNotebook();
    final d = await _run<NotebookDocDto>(
      'Importing…',
      () => engine.notebookImport(source),
      done: (NotebookDocDto d) => 'Imported as ${d.path}. Review its code, then trust it to run it.',
    );
    if (d != null && !_disposed) {
      _load(d);
      notebooks = await engine.notebooksList();
      _notify();
    }
  }

  Future<void> delete(String p) async {
    if (p == path) {
      await _closeNotebook();
    }
    final r = await _run<String>('Removing…', () => engine.notebookDelete(p), done: (String to) => 'Notebook moved to $to');
    if (r != null) {
      notebooks = await engine.notebooksList();
      _notify();
    }
  }

  NotebookDocDto _doc() => NotebookDocDto(
    path: path!,
    cells: <NotebookCellDto>[for (final c in cells) c.toDto()],
    metadataJson: metadataJson,
    trusted: trusted,
    warehouse: warehouse,
    environment: environment,
    fingerprint: fingerprint,
  );

  /// Save now. Saving never makes an untrusted notebook trusted.
  Future<void> save() async {
    _saveTimer?.cancel();
    final p = path;
    if (p == null || saving) {
      return;
    }
    saving = true;
    final doc = _doc();
    dirty = false;
    _notify();
    try {
      final saved = await engine.notebookSave(doc);
      if (path == p) {
        trusted = saved.trusted;
        fingerprint = saved.fingerprint;
        saveError = null;
      }
      // Keep the list's cell count current without rereading every file.
      notebooks = <NotebookSummaryDto>[
        for (final n in notebooks)
          n.path == p ? NotebookSummaryDto(path: n.path, name: n.name, cells: doc.cells.length, modified: n.modified, error: n.error) : n,
      ];
    } catch (e) {
      dirty = true;
      saveError = describeError(e);
      app.notify(saveError!, isError: true);
    } finally {
      saving = false;
      _notify();
    }
    if (dirty && path == p && !_disposed) {
      _scheduleSave();
    }
  }

  void _scheduleSave() {
    _saveTimer?.cancel();
    _saveTimer = Timer(autosaveDelay, () => unawaited(save()));
  }

  void _edited() {
    dirty = true;
    _scheduleSave();
    _notify();
  }

  /// The person reviewed the code and allows the notebook to run.
  Future<void> trust() async {
    final p = path;
    if (p == null) {
      return;
    }
    if (dirty) {
      await save();
    }
    final ok = await _runOk('Trusting…', () => engine.notebookTrust(_doc()), done: 'This notebook may now run');
    if (ok) {
      final d = await engine.notebookOpen(p);
      if (path == p) {
        trusted = d.trusted;
        fingerprint = d.fingerprint;
        _notify();
      }
    }
  }

  // ---- editing ------------------------------------------------------------------------

  void select(String id) {
    selectedId = id;
    _notify();
  }

  void setSource(String id, String text) {
    final c = cell(id);
    if (c != null && c.source != text) {
      c.source = text;
      _edited();
    }
  }

  /// A new cell of [type] after the selected one (or at the end).
  String addCell(String type, {String? after}) {
    final anchor = after ?? selectedId;
    final at = anchor == null ? cells.length : cells.indexWhere((NbCell c) => c.id == anchor) + 1;
    final c = NbCell(
      id: _newCellId(),
      type: type,
      source: '',
      outputs: <Map<String, Object?>>[],
      metadataJson: type == 'sql' ? '{"hds":{"language":"sql"}}' : '{}',
    );
    cells.insert(at <= 0 ? cells.length : at, c);
    selectedId = c.id;
    _edited();
    return c.id;
  }

  void deleteCell(String id) {
    final i = cells.indexWhere((NbCell c) => c.id == id);
    if (i < 0 || cells[i].running) {
      return;
    }
    cells.removeAt(i);
    if (selectedId == id) {
      selectedId = cells.isEmpty ? null : cells[i.clamp(0, cells.length - 1)].id;
    }
    _edited();
  }

  void moveCell(String id, int delta) {
    final i = cells.indexWhere((NbCell c) => c.id == id);
    final j = i + delta;
    if (i < 0 || j < 0 || j >= cells.length) {
      return;
    }
    final c = cells.removeAt(i);
    cells.insert(j, c);
    _edited();
  }

  void setCellType(String id, String type) {
    final c = cell(id);
    if (c == null || c.type == type || c.running) {
      return;
    }
    c.type = type;
    if (!c.runs) {
      c.outputs = <Map<String, Object?>>[];
      c.executionCount = null;
    }
    _edited();
  }

  void clearOutputs() {
    for (final c in cells) {
      c.outputs = <Map<String, Object?>>[];
      c.executionCount = null;
      c.status = null;
      c.elapsedMs = null;
    }
    _edited();
  }

  void setWarehouse(String? w) {
    warehouse = w;
    _edited();
  }

  /// The notebook's parameters (`hds.params()`), as a JSON object text.
  String get parametersJson {
    try {
      final m = jsonDecode(metadataJson);
      final p = m is Map ? (m['hds'] is Map ? (m['hds'] as Map)['parameters'] : null) : null;
      return p is Map ? const JsonEncoder.withIndent('  ').convert(p) : '{}';
    } on FormatException {
      return '{}';
    }
  }

  /// Returns an error message, or null when [json] was stored.
  String? setParameters(String json) {
    Object? v;
    try {
      v = jsonDecode(json.trim().isEmpty ? '{}' : json);
    } on FormatException catch (e) {
      return 'Not valid JSON: ${e.message}';
    }
    if (v is! Map) {
      return 'Parameters must be a JSON object, such as {"day": "2026-12-19"}';
    }
    Map<String, Object?> meta;
    try {
      final m = jsonDecode(metadataJson);
      meta = m is Map ? m.cast<String, Object?>() : <String, Object?>{};
    } on FormatException {
      meta = <String, Object?>{};
    }
    final hds = meta['hds'] is Map ? (meta['hds']! as Map).cast<String, Object?>() : <String, Object?>{};
    if (v.isEmpty) {
      hds.remove('parameters');
    } else {
      hds['parameters'] = v;
    }
    meta['hds'] = hds;
    metadataJson = jsonEncode(meta);
    _edited();
    return null;
  }

  /// Switch the notebook's environment; a running kernel is stopped.
  Future<void> setEnvironment(String? env) async {
    if (env == environment) {
      return;
    }
    environment = env;
    _edited();
    await _stopKernel();
  }

  // ---- kernel and runs ----------------------------------------------------------------

  Future<void> _stopKernel() async {
    final k = kernel;
    kernel = null;
    kernelState = KernelState.none;
    pendingInput = null;
    if (k != null) {
      try {
        await engine.kernelShutdown(k.id);
      } catch (e) {
        app.notify(describeError(e), isError: true);
      }
    }
    _notify();
  }

  Future<bool> _ensureKernel() async {
    if (kernel != null && kernelState != KernelState.dead) {
      return true;
    }
    final p = path;
    if (p == null) {
      return false;
    }
    if (kernel != null) {
      await _stopKernel();
    }
    kernelState = KernelState.starting;
    _notify();
    try {
      final k = await engine.kernelStart(p, environment: environment);
      if (_disposed || path != p) {
        await engine.kernelShutdown(k.id);
        return false;
      }
      kernel = k;
      kernelState = KernelState.idle;
      _notify();
      return true;
    } catch (e) {
      kernelState = KernelState.none;
      app.notify(describeError(e), isError: true);
      _notify();
      return false;
    }
  }

  /// Run one cell (queued behind any cell already running).
  Future<void> runCell(String id) => _enqueue(<String>[id]);

  /// Run every code and SQL cell in order; stops at the first error.
  Future<void> runAll() => _enqueue(<String>[
    for (final c in cells)
      if (c.runs) c.id,
  ]);

  /// Run the selected cell and select the next one.
  Future<void> runSelectedAndAdvance() async {
    final id = selectedId;
    if (id == null) {
      return;
    }
    final i = cells.indexWhere((NbCell c) => c.id == id);
    if (i + 1 < cells.length) {
      selectedId = cells[i + 1].id;
    }
    await runCell(id);
  }

  Future<void> _enqueue(List<String> ids) async {
    if (!trusted) {
      app.notify('Review this notebook\'s code and choose Trust before running it.', isError: true);
      return;
    }
    for (final id in ids) {
      final c = cell(id);
      if (c != null && c.runs && !_queue.contains(id) && !c.running) {
        c.queued = true;
        _queue.add(id);
      }
    }
    _notify();
    await _drain();
  }

  void _clearQueue() {
    for (final id in _queue) {
      cell(id)?.queued = false;
    }
    _queue.clear();
  }

  Future<void> _drain() async {
    if (_draining) {
      return;
    }
    _draining = true;
    try {
      while (_queue.isNotEmpty && !_disposed) {
        final c = cell(_queue.removeAt(0));
        if (c == null) {
          continue;
        }
        c.queued = false;
        if (!await _execute(c)) {
          _clearQueue();
        }
      }
    } finally {
      _draining = false;
      _notify();
    }
  }

  Future<bool> _execute(NbCell c) async {
    if (dirty) {
      await save();
    }
    if (_disposed || !trusted) {
      return false;
    }
    c.running = true;
    c.status = null;
    _notify();
    try {
      if (c.type == 'sql') {
        final r = await engine.notebookRunSql(path!, warehouse, c.source);
        if (_disposed) {
          return false;
        }
        c.outputs = decodeOutputs(r.outputsJson);
        c.status = r.ok ? 'ok' : 'error';
        c.elapsedMs = r.elapsedMs;
        return r.ok;
      }
      if (!await _ensureKernel()) {
        return false;
      }
      final k = kernel!;
      kernelState = KernelState.busy;
      c.outputs = <Map<String, Object?>>[];
      _notify();
      var ok = false;
      await for (final ev in engine.kernelExecute(k.id, c.source, warehouse: warehouse, paramsJson: parametersJson)) {
        if (_disposed) {
          return false;
        }
        switch (ev.kind) {
          case 'outputs':
            c.outputs = decodeOutputs(ev.outputsJson);
          case 'input':
            pendingInput = (cellId: c.id, prompt: ev.prompt ?? '', password: ev.password);
          case 'done':
            pendingInput = null;
            c.outputs = decodeOutputs(ev.outputsJson);
            c.executionCount = ev.executionCount ?? c.executionCount;
            c.elapsedMs = ev.elapsedMs;
            c.status = ev.status;
            ok = ev.status == 'ok';
            try {
              final o = jsonDecode(ev.runOutputsJson ?? '{}');
              if (o is Map && o.isNotEmpty) {
                runOutputs = o.cast<String, Object?>();
              }
            } on FormatException {
              // Not produced by the bridge; ignored.
            }
            if (ev.message != null) {
              kernelState = KernelState.dead;
              app.notify(ev.message!, isError: true);
            }
        }
        _notify();
      }
      if (kernelState == KernelState.busy) {
        kernelState = KernelState.idle;
      }
      return ok;
    } catch (e) {
      c.status = 'error';
      app.notify(describeError(e), isError: true);
      return false;
    } finally {
      c.running = false;
      dirty = true;
      _scheduleSave();
      _notify();
    }
  }

  Future<void> replyInput(String value) async {
    final k = kernel;
    if (k == null || pendingInput == null) {
      return;
    }
    pendingInput = null;
    _notify();
    try {
      await engine.kernelInputReply(k.id, value);
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
  }

  Future<void> interrupt() async {
    final k = kernel;
    _clearQueue();
    if (k == null) {
      _notify();
      return;
    }
    pendingInput = null;
    _notify();
    try {
      await engine.kernelInterrupt(k.id);
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
  }

  /// Restart the kernel: every variable is lost.
  Future<void> restart() async {
    final k = kernel;
    if (k == null) {
      return;
    }
    _clearQueue();
    pendingInput = null;
    kernelState = KernelState.starting;
    _notify();
    try {
      kernel = await engine.kernelRestart(k.id);
      kernelState = KernelState.idle;
      app.notify('Kernel restarted');
    } catch (e) {
      kernelState = KernelState.dead;
      app.notify(describeError(e), isError: true);
    }
    _notify();
  }

  Future<void> stopKernel() async {
    _clearQueue();
    await _stopKernel();
  }

  @override
  void dispose() {
    _disposed = true;
    _saveTimer?.cancel();
    app.removeListener(_onApp);
    final k = kernel;
    if (k != null) {
      unawaited(engine.kernelShutdown(k.id).catchError((Object _) {}));
    }
    super.dispose();
  }
}
