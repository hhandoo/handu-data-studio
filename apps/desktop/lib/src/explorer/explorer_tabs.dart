import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// Base class for Data Explorer tabs. Each tab owns its native resources and
/// releases them in [close].
///
/// Engine calls can complete after the tab was closed. Work resumed after an
/// `await` must check [isClosed] before touching resources, and notifications
/// after [dispose] are dropped.
sealed class ExplorerTab extends ChangeNotifier {
  ExplorerTab({required this.id, required this.title});

  final String id;
  final String title;
  bool _closed = false;
  bool _disposed = false;

  IconData get icon;
  String? get path => null;

  /// Work is running in the tab (shown on its tab).
  bool get busy => false;

  bool get isClosed => _closed;

  /// Overrides must call `super.close()` first.
  @mustCallSuper
  Future<void> close() async {
    _closed = true;
  }

  @override
  void notifyListeners() {
    if (!_disposed) {
      super.notifyListeners();
    }
  }

  @override
  void dispose() {
    _closed = true;
    _disposed = true;
    super.dispose();
  }
}

GridColumn _col(ColumnDto c) => GridColumn(name: c.name, dataType: c.dataType);

/// Thrown by a tab's `export` when the user cancelled it.
class ExportCancelled implements Exception {
  const ExportCancelled();

  @override
  String toString() => 'The export was cancelled.';
}

// ---- tabular dataset --------------------------------------------------------

class DatasetTab extends ExplorerTab {
  DatasetTab({required super.id, required this.engine, required this.opened, this.databasePath, this.databaseObject, String? title})
    : super(title: title ?? opened.path.split(RegExp(r'[\\/]')).last) {
    source = PagedGridSource(columns: opened.columns.map(_col).toList(), rowCount: opened.rowCount, loader: _load);
  }

  final Engine engine;
  final DatasetOpened opened;

  /// Set when this dataset is a table of a database file (read-only).
  final String? databasePath;

  /// `schema.name` of the database object, with [databasePath].
  final String? databaseObject;
  late final PagedGridSource source;
  final List<GridSort> sort = <GridSort>[];
  final Set<String> hidden = <String>{};
  final List<FilterDto> filters = <FilterDto>[];
  String search = '';
  bool exporting = false;
  List<ColumnProfileDto>? profile;
  bool profiling = false;
  DateTime? profileStartedAt;
  bool showProfile = false;
  String? profileError;
  int matchingRows = -1;
  Timer? _debounce;

  /// Bumped whenever sort, filters or search change, so a page answered for an
  /// earlier query cannot overwrite [matchingRows].
  int _generation = 0;

  @override
  IconData get icon => Icons.table_chart_outlined;
  @override
  String get path => opened.path;

  @override
  bool get busy => profiling || exporting;

  Future<GridPage> _load(int offset, int limit) async {
    final generation = _generation;
    final page = await engine.datasetPage(opened.handle, offset, limit, _sortDtos, List<FilterDto>.of(filters), _searchTerm);
    if (generation == _generation && !isClosed && matchingRows != page.matchingRows) {
      matchingRows = page.matchingRows;
      scheduleMicrotask(notifyListeners);
    }
    return GridPage(offset: page.offset, rows: page.rows.rows, totalRows: page.matchingRows);
  }

  void _requery() {
    _generation++;
    matchingRows = -1;
    source.reset();
  }

  String? get _searchTerm => search.trim().isEmpty ? null : search.trim();

  List<SortDto> get _sortDtos =>
      sort.map((GridSort s) => SortDto(column: s.column, descending: s.direction == SortDirection.descending)).toList();

  /// True when filters or search narrow the rows shown.
  bool get isNarrowed => filters.isNotEmpty || _searchTerm != null;

  /// Database tables can be queried only through their own file, which the
  /// DuckDB SQL console does not attach; files can.
  bool get canQueryInConsole => databasePath == null;

  void addFilter(FilterDto filter) {
    filters.add(filter);
    _requery();
    notifyListeners();
  }

  void removeFilterAt(int index) {
    filters.removeAt(index);
    _requery();
    notifyListeners();
  }

  void clearFilters() {
    if (filters.isEmpty) {
      return;
    }
    filters.clear();
    _requery();
    notifyListeners();
  }

  /// Export the rows matching the current sort, filters and search, with the
  /// visible columns in order. Returns the engine's outcome; when the file
  /// exists and [overwrite] is false nothing is written.
  Future<ExportResultDto> export(String dest, ExportFormatDto format, {required bool overwrite, bool neutraliseFormulas = true}) async {
    exporting = true;
    _exportCancelled = false;
    notifyListeners();
    try {
      return await engine.exportDataset(
        opened.handle,
        sort: _sortDtos,
        filters: List<FilterDto>.of(filters),
        search: _searchTerm,
        columns: <String>[
          for (final c in opened.columns)
            if (!hidden.contains(c.name)) c.name,
        ],
        dest: dest,
        format: format,
        overwrite: overwrite,
        neutraliseFormulas: neutraliseFormulas,
      );
    } catch (_) {
      if (_exportCancelled) {
        throw const ExportCancelled();
      }
      rethrow;
    } finally {
      exporting = false;
      notifyListeners();
    }
  }

  bool _exportCancelled = false;

  /// Stops a running export. The engine writes to a temporary file, so a
  /// cancelled export leaves the destination untouched.
  Future<void> cancelExport() async {
    if (!exporting) {
      return;
    }
    _exportCancelled = true;
    await engine.cancelDatasetWork(opened.handle);
  }

  /// Cycles a column through ascending → descending → unsorted.
  void toggleSort(String column) {
    final i = sort.indexWhere((GridSort s) => s.column == column);
    if (i < 0) {
      sort
        ..clear()
        ..add(GridSort(column, SortDirection.ascending));
    } else if (sort[i].direction == SortDirection.ascending) {
      sort[i] = GridSort(column, SortDirection.descending);
    } else {
      sort.removeAt(i);
    }
    _requery();
    notifyListeners();
  }

  void setSearch(String text) {
    search = text;
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 300), () {
      _requery();
      notifyListeners();
    });
  }

  void toggleColumn(String name) {
    hidden.contains(name) ? hidden.remove(name) : hidden.add(name);
    notifyListeners();
  }

  Future<void> loadProfile() async {
    if (!opened.canProfile) {
      return;
    }
    showProfile = true;
    if (profile != null || profiling) {
      notifyListeners();
      return;
    }
    profiling = true;
    profileStartedAt = DateTime.now();
    profileError = null;
    notifyListeners();
    try {
      profile = await engine.datasetProfile(opened.handle);
    } catch (e) {
      profileError = describeError(e);
    } finally {
      profiling = false;
      profileStartedAt = null;
      notifyListeners();
    }
  }

  void hideProfile() {
    showProfile = false;
    notifyListeners();
  }

  Future<void> cancel() => engine.cancelDatasetWork(opened.handle);

  @override
  Future<void> close() async {
    await super.close();
    _debounce?.cancel();
    source.dispose();
    await engine.closeDataset(opened.handle);
  }
}

// ---- spreadsheet ------------------------------------------------------------

class SheetTab extends ExplorerTab {
  SheetTab({required super.id, required super.title, required this.engine, required this.filePath, required this.workbook});

  final Engine engine;
  final String filePath;
  final WorkbookOpened workbook;
  String? activeSheet;
  bool firstRowIsHeader = true;
  PagedGridSource? source;
  SheetPageDto? firstPage;
  String? error;
  bool loading = false;
  int _selection = 0;

  @override
  IconData get icon => Icons.grid_on_outlined;
  @override
  String get path => filePath;

  /// Only the most recent selection is applied; a slower response for a
  /// sheet the user already switched away from is discarded.
  Future<void> selectSheet(String sheet) async {
    final ticket = ++_selection;
    activeSheet = sheet;
    loading = true;
    error = null;
    notifyListeners();
    try {
      final first = await engine.workbookPage(workbook.handle, sheet, 0, 200, firstRowIsHeader);
      if (isClosed || ticket != _selection) {
        return;
      }
      firstPage = first;
      source?.dispose();
      source = PagedGridSource(
        columns: <GridColumn>[
          for (var i = 0; i < first.headers.length; i++) GridColumn(name: first.headers[i], dataType: first.inferredTypes[i]),
        ],
        rowCount: first.totalRows,
        loader: (int offset, int limit) async {
          final p = await engine.workbookPage(workbook.handle, sheet, offset, limit, firstRowIsHeader);
          return GridPage(offset: p.offset, rows: p.rows, totalRows: p.totalRows);
        },
      );
    } catch (e) {
      if (ticket == _selection) {
        error = describeError(e);
      }
    } finally {
      if (ticket == _selection) {
        loading = false;
        notifyListeners();
      }
    }
  }

  Future<void> setHeaderMode(bool header) async {
    firstRowIsHeader = header;
    if (activeSheet != null) {
      await selectSheet(activeSheet!);
    }
  }

  @override
  Future<void> close() async {
    await super.close();
    source?.dispose();
    await engine.closeWorkbook(workbook.handle);
  }
}

// ---- text -------------------------------------------------------------------

class TextTab extends ExplorerTab {
  TextTab({required super.id, required super.title, required this.engine, required this.filePath});

  final Engine engine;
  final String filePath;
  final List<String> lines = <String>[];
  int? nextOffset = 0;
  int fileSize = 0;
  int truncatedLines = 0;
  bool loading = false;
  String? error;

  @override
  IconData get icon => Icons.article_outlined;
  @override
  String get path => filePath;

  /// Lines kept in memory at most; past this the viewer stops loading and
  /// says so, so a huge log can't exhaust memory (HDS-086).
  static const int maxLoadedLines = 100000;

  bool get capped => lines.length >= maxLoadedLines;
  bool get hasMore => nextOffset != null && !capped;

  Future<void> loadMore() async {
    if (loading || !hasMore) {
      return;
    }
    loading = true;
    notifyListeners();
    try {
      final p = await engine.textPage(filePath, nextOffset!, 2000);
      lines.addAll(p.lines);
      nextOffset = p.nextOffset;
      fileSize = p.fileSize;
      truncatedLines += p.truncatedLines;
    } catch (e) {
      error = describeError(e);
    } finally {
      loading = false;
      notifyListeners();
    }
  }
}

// ---- image / unsupported ----------------------------------------------------

class ImageTab extends ExplorerTab {
  ImageTab({required super.id, required super.title, required this.filePath});

  final String filePath;

  @override
  IconData get icon => Icons.image_outlined;
  @override
  String get path => filePath;
}

class UnsupportedTab extends ExplorerTab {
  UnsupportedTab({required super.id, required super.title, required this.detection});

  final FileDetection detection;

  @override
  IconData get icon => Icons.insert_drive_file_outlined;
  @override
  String get path => detection.path;
}

// ---- database file ----------------------------------------------------------

/// Lists the tables and views of a local SQLite or DuckDB file. The file is
/// only ever opened read-only; objects open as [DatasetTab]s.
class DatabaseTab extends ExplorerTab {
  DatabaseTab({required super.id, required super.title, required this.engine, required this.filePath, required this.kindLabel});

  final Engine engine;
  final String filePath;
  final String kindLabel;
  List<DbObjectDto> objects = const <DbObjectDto>[];
  bool loading = false;
  String? error;
  String filter = '';

  @override
  IconData get icon => Icons.storage_outlined;
  @override
  String get path => filePath;

  List<DbObjectDto> get visibleObjects {
    final f = filter.trim().toLowerCase();
    if (f.isEmpty) {
      return objects;
    }
    return objects.where((DbObjectDto o) => '${o.schema}.${o.name}'.toLowerCase().contains(f)).toList();
  }

  Future<void> load() async {
    loading = true;
    error = null;
    notifyListeners();
    try {
      objects = await engine.listDatabaseObjects(filePath);
    } catch (e) {
      error = describeError(e);
    } finally {
      loading = false;
      notifyListeners();
    }
  }

  void setFilter(String value) {
    filter = value;
    notifyListeners();
  }
}

// ---- SQL console ------------------------------------------------------------

/// A DuckDB SQL console. Each console has its own engine session ([session]):
/// tables it creates are private to it, and Cancel stops only its own query.
class SqlTab extends ExplorerTab {
  SqlTab({required super.id, required super.title, required this.engine, required this.session, String initialSql = ''})
    : editor = SqlEditingController(text: initialSql);

  final Engine engine;
  final int session;
  final SqlEditingController editor;
  int maxRows = 10000;
  @override
  bool get busy => running || exporting;

  bool running = false;

  /// When the current run started; null while idle.
  DateTime? runStartedAt;
  bool exporting = false;
  SqlResultDto? result;
  PagedGridSource? resultSource;
  String? error;
  String? lastSql;

  @override
  IconData get icon => Icons.terminal;

  /// Runs the selection, or the whole script when nothing is selected.
  Future<void> run() async {
    final sql = editor.selectionOrAll.trim();
    if (sql.isEmpty || running) {
      return;
    }
    running = true;
    runStartedAt = DateTime.now();
    error = null;
    lastSql = sql;
    notifyListeners();
    try {
      final r = await engine.runSql(session, sql, maxRows);
      if (isClosed) {
        return;
      }
      result = r;
      resultSource?.dispose();
      final rows = r.result.rows;
      resultSource = PagedGridSource(
        columns: r.result.columns.map(_col).toList(),
        rowCount: rows.length,
        // Results are already bounded by maxRows; serve pages from memory.
        loader: (int offset, int limit) async => GridPage(
          offset: offset,
          rows: rows.sublist(offset.clamp(0, rows.length), (offset + limit).clamp(0, rows.length)),
          totalRows: rows.length,
        ),
      );
    } catch (e) {
      error = describeError(e);
      result = null;
    } finally {
      running = false;
      runStartedAt = null;
      notifyListeners();
    }
  }

  /// Stops the running query or export of this console.
  Future<void> cancel() => engine.cancelSql(session);

  /// The query whose full result can be exported: the last successful run
  /// that returned rows. Export re-runs it without the row limit.
  String? get exportableSql {
    final r = result;
    if (running || r == null || r.cancelled || r.result.columns.isEmpty || r.statementsExecuted != 1) {
      return null;
    }
    return lastSql;
  }

  Future<ExportResultDto> export(String dest, ExportFormatDto format, {required bool overwrite, bool neutraliseFormulas = true}) async {
    final sql = exportableSql;
    if (sql == null) {
      throw StateError('Run a single query that returns rows before exporting.');
    }
    exporting = true;
    _exportCancelled = false;
    notifyListeners();
    try {
      return await engine.exportSql(session, sql, dest: dest, format: format, overwrite: overwrite, neutraliseFormulas: neutraliseFormulas);
    } catch (_) {
      if (_exportCancelled) {
        throw const ExportCancelled();
      }
      rethrow;
    } finally {
      exporting = false;
      notifyListeners();
    }
  }

  bool _exportCancelled = false;

  /// Stops a running export; the destination is left untouched.
  Future<void> cancelExport() async {
    if (!exporting) {
      return;
    }
    _exportCancelled = true;
    await engine.cancelSql(session);
  }

  void setMaxRows(int v) {
    maxRows = v;
    notifyListeners();
  }

  @override
  Future<void> close() async {
    await super.close();
    resultSource?.dispose();
    editor.dispose();
    await engine.closeSqlSession(session);
  }
}
