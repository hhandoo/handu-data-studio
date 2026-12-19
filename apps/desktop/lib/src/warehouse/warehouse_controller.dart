import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// What the right side of the Warehouse workspace shows.
enum WarehouseTab { data, sql, loads, backups, storage }

/// State of the Warehouse workspace: the local warehouses, the objects of the
/// chosen one, a preview of the selected object, a SQL console, the load
/// history, backups and storage usage. Errors go to the Messages panel.
/// Nothing here uses the network.
class WarehouseController extends ChangeNotifier {
  WarehouseController(this.engine, this.app);

  final Engine engine;
  final AppController app;

  static const int previewLimit = 500;
  static const int sqlRowLimit = 10000;

  List<WarehouseInfoDto> warehouses = <WarehouseInfoDto>[];
  bool listLoaded = false;
  bool loading = false;

  /// The warehouse being worked on.
  String? current;
  List<String> schemas = <String>[];
  List<WarehouseObjectDto> objects = <WarehouseObjectDto>[];

  WarehouseTab tab = WarehouseTab.data;

  /// The selected object, as (schema, name).
  (String, String)? selected;
  List<WarehouseColumnDto> columns = <WarehouseColumnDto>[];
  WarehousePreviewDto? preview;
  String? previewError;
  bool previewLoading = false;

  String sql = '';
  SqlResultDto? sqlResult;
  String? sqlError;
  bool sqlRunning = false;

  List<WarehouseLoadDto> history = <WarehouseLoadDto>[];
  List<WarehouseBackupDto> backups = <WarehouseBackupDto>[];
  WarehouseUsageDto? usage;

  /// The running operation ("Loading…"), if any.
  String? busy;

  int _seq = 0;
  bool _disposed = false;

  WarehouseObjectDto? get selectedObject {
    final s = selected;
    if (s == null) {
      return null;
    }
    return objects.where((WarehouseObjectDto o) => o.schema == s.$1 && o.name == s.$2).firstOrNull;
  }

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  /// Load the list of warehouses once; the page calls it when shown.
  Future<void> ensureLoaded() async {
    if (!listLoaded && !loading) {
      await refreshList();
    }
  }

  Future<void> refreshList() async {
    loading = true;
    _notify();
    try {
      warehouses = await engine.warehouseList();
      listLoaded = true;
      if (_disposed) {
        return;
      }
      if (current != null && !warehouses.any((WarehouseInfoDto w) => w.name == current)) {
        current = null;
        _clearCurrent();
      }
      if (current == null && warehouses.isNotEmpty) {
        await open(warehouses.first.name);
      }
    } catch (e) {
      app.notify(describeError(e), isError: true);
    } finally {
      loading = false;
      _notify();
    }
  }

  void _clearCurrent() {
    schemas = <String>[];
    objects = <WarehouseObjectDto>[];
    selected = null;
    columns = <WarehouseColumnDto>[];
    preview = null;
    previewError = null;
    sqlResult = null;
    sqlError = null;
    history = <WarehouseLoadDto>[];
    backups = <WarehouseBackupDto>[];
    usage = null;
    _seq++;
  }

  /// Switch to warehouse [name].
  Future<void> open(String name) async {
    if (current != name) {
      current = name;
      _clearCurrent();
      _notify();
    }
    await refresh();
  }

  /// Reload schemas and objects, the selection and the open tab.
  Future<void> refresh() async {
    final name = current;
    if (name == null) {
      return;
    }
    final seq = ++_seq;
    try {
      final s = await engine.warehouseSchemas(name);
      final o = await engine.warehouseObjects(name);
      if (_disposed || seq != _seq) {
        return;
      }
      schemas = s;
      objects = o;
      if (selected != null && selectedObject == null) {
        selected = null;
        columns = <WarehouseColumnDto>[];
        preview = null;
      }
      _notify();
      await _loadTab();
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
  }

  void setTab(WarehouseTab t) {
    tab = t;
    _notify();
    unawaited(_loadTab());
  }

  Future<void> _loadTab() async {
    final name = current;
    if (name == null || _disposed) {
      return;
    }
    try {
      switch (tab) {
        case WarehouseTab.data:
          if (selected != null) {
            await _loadPreview();
          }
        case WarehouseTab.sql:
          break;
        case WarehouseTab.loads:
          final h = await engine.warehouseHistory(name);
          if (!_disposed && current == name) {
            history = h;
          }
        case WarehouseTab.backups:
          final b = await engine.warehouseBackups(name);
          if (!_disposed && current == name) {
            backups = b;
          }
        case WarehouseTab.storage:
          final u = await engine.warehouseUsage(name);
          if (!_disposed && current == name) {
            usage = u;
          }
      }
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
    _notify();
  }

  Future<void> select(String schema, String name) async {
    selected = (schema, name);
    if (tab != WarehouseTab.data) {
      tab = WarehouseTab.data;
    }
    _notify();
    await _loadPreview();
  }

  Future<void> _loadPreview() async {
    final name = current;
    final s = selected;
    if (name == null || s == null) {
      return;
    }
    final seq = ++_seq;
    previewLoading = true;
    previewError = null;
    _notify();
    try {
      final cols = await engine.warehouseColumns(name, s.$1, s.$2);
      final p = await engine.warehousePreview(name, s.$1, s.$2, previewLimit);
      if (_disposed || seq != _seq) {
        return;
      }
      columns = cols;
      preview = p;
    } catch (e) {
      if (_disposed || seq != _seq) {
        return;
      }
      preview = null;
      previewError = describeError(e);
    } finally {
      if (seq == _seq) {
        previewLoading = false;
      }
      _notify();
    }
  }

  /// Runs [op] as the workspace's one operation, reporting the outcome.
  Future<T?> _run<T>(String label, Future<T> Function() op, {String Function(T)? done, bool refreshAfter = true}) async {
    if (busy != null) {
      return null;
    }
    busy = label;
    _notify();
    try {
      final out = await op();
      if (done != null) {
        app.notify(done(out));
      }
      return out;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return null;
    } finally {
      busy = null;
      _notify();
      if (refreshAfter && !_disposed) {
        await refresh();
      }
    }
  }

  // ---- warehouses ------------------------------------------------------------------------

  Future<bool> create(String name) async {
    final info = await _run(
      'Creating…',
      () => engine.warehouseCreate(name.trim()),
      done: (WarehouseInfoDto w) => 'Created warehouse "${w.name}"',
      refreshAfter: false,
    );
    if (info == null) {
      return false;
    }
    current = info.name;
    _clearCurrent();
    await refreshList();
    await refresh();
    return true;
  }

  /// The page confirms first. The folder is moved aside, not erased.
  Future<void> retire() async {
    final name = current;
    if (name == null) {
      return;
    }
    final moved = await _run(
      'Removing…',
      () => engine.warehouseRetire(name),
      done: (String path) => 'Warehouse "$name" removed from the list. Its files were moved to $path',
      refreshAfter: false,
    );
    if (moved != null) {
      current = null;
      _clearCurrent();
      await refreshList();
    }
  }

  // ---- schemas and objects ---------------------------------------------------------------

  Future<void> createSchema(String schema) => _run(
    'Creating schema…',
    () => engine.warehouseCreateSchema(current!, schema.trim()),
    done: (_) => 'Created schema "${schema.trim()}"',
  );

  Future<void> dropSchema(String schema) =>
      _run('Dropping schema…', () => engine.warehouseDropSchema(current!, schema), done: (_) => 'Dropped schema "$schema"');

  Future<bool> createTable(String schema, String table, String query) async =>
      await _run(
        'Creating table…',
        () => engine.warehouseCreateTable(current!, schema, table.trim(), query),
        done: (int n) => 'Created table $schema.${table.trim()} with $n row(s)',
      ) !=
      null;

  Future<bool> createView(String schema, String view, String query) async =>
      await _run('Creating view…', () async {
        await engine.warehouseCreateView(current!, schema, view.trim(), query);
        return true;
      }, done: (_) => 'Created view $schema.${view.trim()}') !=
      null;

  /// The page confirms first.
  Future<void> dropObject(String schema, String object) => _run<String>(
    'Dropping…',
    () => engine.warehouseDropObject(current!, schema, object),
    done: (String kind) =>
        kind == 'external' ? 'Removed external table $schema.$object (its files were not touched)' : 'Dropped $kind $schema.$object',
  );

  Future<bool> registerExternal(
    String schema,
    String object, {
    required String location,
    required String format,
    required bool hivePartitioning,
  }) async {
    final o = await _run(
      'Registering…',
      () => engine.warehouseRegisterExternal(
        current!,
        schema,
        object.trim(),
        location: location,
        format: format,
        hivePartitioning: hivePartitioning,
      ),
      done: (WarehouseObjectDto o) => 'Registered external table ${o.schema}.${o.name}',
    );
    if (o != null) {
      await select(o.schema, o.name);
    }
    return o != null;
  }

  // ---- loads -----------------------------------------------------------------------------

  Future<WarehouseLoadReportDto?> load(WarehouseLoadRequestDto req) async {
    final r = await _run('Loading…', () => engine.warehouseLoad(current!, req), done: (WarehouseLoadReportDto r) => describeLoad(req, r));
    if (r != null) {
      await select(req.schema, req.table.trim());
    }
    return r;
  }

  Future<WarehouseScd2ReportDto?> scd2(WarehouseScd2RequestDto req) async {
    final r = await _run(
      'Updating history…',
      () => engine.warehouseScd2(current!, req),
      done: (WarehouseScd2ReportDto r) =>
          '${req.schema}.${req.table.trim()} as of ${r.asOf}: ${r.inserted} new, ${r.versioned} changed, '
          '${r.closed} closed, ${r.unchanged} unchanged${r.created ? ' (table created)' : ''}',
    );
    if (r != null) {
      await select(req.schema, req.table.trim());
    }
    return r;
  }

  /// Interrupt the running load, SCD2 run or query.
  Future<void> cancel() async {
    final name = current;
    if (name != null) {
      await engine.warehouseCancel(name);
    }
  }

  // ---- SQL -------------------------------------------------------------------------------

  void setSql(String text) {
    sql = text;
  }

  Future<void> runSql() async {
    final name = current;
    if (name == null || sql.trim().isEmpty || sqlRunning) {
      return;
    }
    sqlRunning = true;
    sqlError = null;
    _notify();
    try {
      final r = await engine.warehouseQuery(name, sql, sqlRowLimit);
      if (_disposed || current != name) {
        return;
      }
      sqlResult = r;
      if (r.cancelled) {
        app.notify('The query was cancelled');
      }
    } catch (e) {
      if (_disposed || current != name) {
        return;
      }
      sqlResult = null;
      sqlError = describeError(e);
    } finally {
      sqlRunning = false;
      _notify();
    }
    // A script may have created or dropped objects.
    if (!_disposed) {
      final seq = ++_seq;
      try {
        final s = await engine.warehouseSchemas(name);
        final o = await engine.warehouseObjects(name);
        if (!_disposed && seq == _seq && current == name) {
          schemas = s;
          objects = o;
          _notify();
        }
      } catch (e) {
        app.notify(describeError(e), isError: true);
      }
    }
  }

  // ---- backups ---------------------------------------------------------------------------

  Future<void> backup() => _run<WarehouseBackupDto>(
    'Backing up…',
    () => engine.warehouseBackup(current!),
    done: (WarehouseBackupDto b) => 'Backup saved: ${b.id}',
  );

  /// The page confirms first. The current state is backed up before.
  Future<void> restore(String id) => _run<WarehouseBackupDto>(
    'Restoring…',
    () => engine.warehouseRestore(current!, id),
    done: (WarehouseBackupDto safety) => 'Restored $id. The state before was saved as ${safety.id}',
  );

  /// The page confirms first.
  Future<void> deleteBackup(String id) =>
      _run('Deleting backup…', () => engine.warehouseDeleteBackup(current!, id), done: (_) => 'Deleted backup $id');

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// One line describing a finished load.
String describeLoad(WarehouseLoadRequestDto req, WarehouseLoadReportDto r) {
  final target = '${req.schema}.${req.table.trim()}';
  final parts = <String>[
    '${r.rowsInserted} inserted',
    if (r.rowsUpdated > 0) '${r.rowsUpdated} updated',
    if (r.rowsDeleted > 0) '${r.rowsDeleted} ${req.mode == 'replace' ? 'replaced' : 'deleted'}',
  ];
  final wm = r.watermarkAfter == null ? '' : ', watermark now ${r.watermarkAfter}';
  return '${r.created ? 'Created' : 'Loaded'} $target: ${parts.join(', ')}$wm';
}
