import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// Base class for Data Explorer tabs. Each tab owns its native resources and
/// releases them in [close].
sealed class ExplorerTab extends ChangeNotifier {
  ExplorerTab({required this.id, required this.title});

  final String id;
  final String title;

  IconData get icon;
  String? get path => null;

  Future<void> close() async {}
}

GridColumn _col(ColumnDto c) => GridColumn(name: c.name, dataType: c.dataType);

// ---- tabular dataset --------------------------------------------------------

class DatasetTab extends ExplorerTab {
  DatasetTab({required super.id, required this.engine, required this.opened}) : super(title: opened.path.split(RegExp(r'[\\/]')).last) {
    source = PagedGridSource(columns: opened.columns.map(_col).toList(), rowCount: opened.rowCount, loader: _load);
  }

  final Engine engine;
  final DatasetOpened opened;
  late final PagedGridSource source;
  final List<GridSort> sort = <GridSort>[];
  final Set<String> hidden = <String>{};
  String search = '';
  List<ColumnProfileDto>? profile;
  bool profiling = false;
  bool showProfile = false;
  String? profileError;
  int matchingRows = -1;
  Timer? _debounce;

  @override
  IconData get icon => Icons.table_chart_outlined;
  @override
  String get path => opened.path;

  Future<GridPage> _load(int offset, int limit) async {
    final page = await engine.datasetPage(
      opened.handle,
      offset,
      limit,
      sort.map((GridSort s) => SortDto(column: s.column, descending: s.direction == SortDirection.descending)).toList(),
      const <FilterDto>[],
      search.trim().isEmpty ? null : search.trim(),
    );
    if (matchingRows != page.matchingRows) {
      matchingRows = page.matchingRows;
      scheduleMicrotask(notifyListeners);
    }
    return GridPage(offset: page.offset, rows: page.rows.rows, totalRows: page.matchingRows);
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
    source.reset();
    notifyListeners();
  }

  void setSearch(String text) {
    search = text;
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 300), () {
      source.reset();
      notifyListeners();
    });
  }

  void toggleColumn(String name) {
    hidden.contains(name) ? hidden.remove(name) : hidden.add(name);
    notifyListeners();
  }

  Future<void> loadProfile() async {
    showProfile = true;
    if (profile != null || profiling) {
      notifyListeners();
      return;
    }
    profiling = true;
    profileError = null;
    notifyListeners();
    try {
      profile = await engine.datasetProfile(opened.handle);
    } catch (e) {
      profileError = describeError(e);
    } finally {
      profiling = false;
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

  @override
  IconData get icon => Icons.grid_on_outlined;
  @override
  String get path => filePath;

  Future<void> selectSheet(String sheet) async {
    activeSheet = sheet;
    loading = true;
    error = null;
    notifyListeners();
    try {
      final first = await engine.workbookPage(workbook.handle, sheet, 0, 200, firstRowIsHeader);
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
      error = describeError(e);
    } finally {
      loading = false;
      notifyListeners();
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

  bool get hasMore => nextOffset != null;

  Future<void> loadMore() async {
    if (loading || nextOffset == null) {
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

// ---- SQL console ------------------------------------------------------------

class SqlTab extends ExplorerTab {
  SqlTab({required super.id, required super.title, required this.engine, String initialSql = ''})
    : editor = SqlEditingController(text: initialSql);

  final Engine engine;
  final SqlEditingController editor;
  int maxRows = 10000;
  bool running = false;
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
    error = null;
    lastSql = sql;
    notifyListeners();
    try {
      final r = await engine.runSql(sql, maxRows);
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
      notifyListeners();
    }
  }

  Future<void> cancel() => engine.cancelSql();

  void setMaxRows(int v) {
    maxRows = v;
    notifyListeners();
  }

  @override
  Future<void> close() async {
    if (running) {
      await engine.cancelSql();
    }
    resultSource?.dispose();
    editor.dispose();
  }
}
