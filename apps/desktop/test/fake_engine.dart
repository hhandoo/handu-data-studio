import 'dart:async';

import 'package:handu_data_studio/src/engine/engine.dart';

/// In-memory [Engine] for widget tests. It models a single CSV-like dataset
/// with [rowCount] rows so paging, sorting and search requests can be
/// asserted without the native library. Calls are recorded in [calls].
class FakeEngine implements Engine {
  FakeEngine({this.rowCount = 1000, this.update});

  final int rowCount;
  final UpdateStatus? update;
  final List<String> calls = <String>[];
  NetworkSettingsDto network = const NetworkSettingsDto(offlineMode: false, blockDatabaseConnections: false, updateChecksEnabled: true);
  ProjectSummary? project;
  final List<SavedQueryDto> saved = <SavedQueryDto>[];

  /// Paths treated as existing files by the export methods.
  final Set<String> existingFiles = <String>{};

  /// Files written by exports, with the row count.
  final Map<String, int> written = <String, int>{};
  UpdatePreferencesDto prefs = const UpdatePreferencesDto(
    checkOnStartup: true,
    prereleaseChannel: false,
    frequencyHours: 24,
    skippedVersions: <String>[],
  );

  static const AppInfo info = AppInfo(
    name: 'handu Data Studio',
    company: 'Handu Corporation',
    tagline: 'Model. Connect. Explore.',
    version: '0.1.0',
    os: 'linux',
    arch: 'x86_64',
    duckdbVersion: 'test',
  );

  static const List<ColumnDto> columns = <ColumnDto>[
    ColumnDto(name: 'id', dataType: 'BIGINT'),
    ColumnDto(name: 'name', dataType: 'VARCHAR'),
  ];

  @override
  AppInfo appInfo() => info;

  @override
  Future<EngineStatus> init({String? dataDirOverride}) async {
    calls.add('init');
    return const EngineStatus(
      info: info,
      dataDir: '/data',
      logDir: '/data/logs',
      defaultProjectsDir: '/home/projects',
      migrationSummary: 'up to date',
    );
  }

  @override
  Future<NetworkSettingsDto> networkSettings() async => network;
  @override
  Future<void> setNetworkSettings(NetworkSettingsDto settings) async => network = settings;
  @override
  Future<String> themeMode() async => 'system';
  @override
  Future<void> setThemeMode(String mode) async => calls.add('theme:$mode');

  ProjectSummary _summary(String path, String name) =>
      ProjectSummary(id: 'p1', name: name, path: path, createdAt: '2026-01-01', updatedAt: '2026-01-01', migrationNote: '');

  @override
  Future<ProjectSummary> createProject(String parentDir, String name) async => project = _summary('$parentDir/$name.hdw', name);
  @override
  Future<ProjectSummary> openProject(String path) async => project = _summary(path, 'Opened');
  @override
  Future<void> closeProject() async => project = null;
  @override
  Future<ProjectSummary> renameProject(String name) async => project = _summary(project!.path, name);
  @override
  Future<List<RecentProjectDto>> recentProjects() async => const <RecentProjectDto>[];
  @override
  Future<void> forgetRecentProject(String path) async {}
  @override
  Future<List<String>> checkProjectIntegrity() async => const <String>[];
  @override
  Future<String> backupProject() async => '/backups/p.hdw';
  @override
  Future<ProjectSummary> saveProjectAs(String destPath) async => project = _summary(destPath, 'Copy');
  @override
  Future<List<SavedQueryDto>> savedQueries() async => saved;
  @override
  Future<SavedQueryDto> saveQuery(String name, String sql) async {
    final q = SavedQueryDto(id: 'q${saved.length}', name: name, sql: sql, target: 'duckdb', updatedAt: '');
    saved.add(q);
    return q;
  }

  @override
  Future<void> deleteSavedQuery(String id) async => saved.removeWhere((SavedQueryDto q) => q.id == id);
  @override
  Future<List<HistoryEntryDto>> queryHistory(int limit) async => const <HistoryEntryDto>[];
  @override
  Future<List<DatasetRefDto>> projectDatasets() async => const <DatasetRefDto>[];

  @override
  Future<FileDetection> detectFile(String path) async {
    calls.add('detect:$path');
    final name = path.split('/').last;
    final viewer = name.endsWith('.csv')
        ? ViewerType.table
        : name.endsWith('.log')
        ? ViewerType.text
        : name.endsWith('.db')
        ? ViewerType.database
        : ViewerType.unsupported;
    return FileDetection(
      path: path,
      fileName: name,
      kind: viewer.name,
      kindLabel: switch (viewer) {
        ViewerType.table => 'CSV',
        ViewerType.database => 'SQLite database',
        _ => 'Other',
      },
      viewer: viewer,
      sizeBytes: 2048,
      note: viewer == ViewerType.unsupported ? 'Planned for a later phase.' : null,
    );
  }

  @override
  Future<DatasetOpened> openDataset(String path) async {
    calls.add('open:$path');
    return DatasetOpened(
      handle: 1,
      path: path,
      kindLabel: 'CSV',
      columns: columns,
      rowCount: rowCount,
      sizeBytes: 2048,
      sourceSql: "read_csv_auto('$path')",
      canProfile: true,
      exportFormats: const <ExportFormatDto>[ExportFormatDto.csv, ExportFormatDto.parquet, ExportFormatDto.jsonLines],
    );
  }

  @override
  Future<List<DbObjectDto>> listDatabaseObjects(String path) async {
    calls.add('listDb:$path');
    return const <DbObjectDto>[
      DbObjectDto(schema: 'main', name: 'customers', isView: false),
      DbObjectDto(schema: 'main', name: 'big_customers', isView: true),
    ];
  }

  @override
  Future<DatasetOpened> openDatabaseTable(String path, String schema, String name) async {
    calls.add('openTable:$schema.$name');
    return DatasetOpened(
      handle: 2,
      path: '$path › $name',
      kindLabel: 'SQLite database',
      columns: columns,
      rowCount: rowCount,
      sizeBytes: 4096,
      sourceSql: '"$name"',
      canProfile: false,
      exportFormats: const <ExportFormatDto>[ExportFormatDto.csv],
    );
  }

  ExportResultDto _export(String dest, bool overwrite, int rows) {
    if (existingFiles.contains(dest) && !overwrite) {
      return ExportResultDto(path: dest, written: false, alreadyExists: true, rows: 0);
    }
    existingFiles.add(dest);
    written[dest] = rows;
    return ExportResultDto(path: dest, written: true, alreadyExists: false, rows: rows);
  }

  @override
  Future<ExportResultDto> exportDataset(
    int handle, {
    required List<SortDto> sort,
    required List<FilterDto> filters,
    required String? search,
    required List<String> columns,
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
  }) async {
    calls.add(
      'exportDataset:$dest:${format.name}:$overwrite:${columns.join(',')}:'
      '${filters.map((FilterDto f) => '${f.column} ${f.op.name} ${f.value}').join(';')}',
    );
    return _export(dest, overwrite, filters.isEmpty ? rowCount : 1);
  }

  @override
  Future<ExportResultDto> exportSql(String sql, {required String dest, required ExportFormatDto format, required bool overwrite}) async {
    calls.add('exportSql:$sql:$dest:${format.name}:$overwrite');
    return _export(dest, overwrite, 1);
  }

  @override
  Future<PageDto> datasetPage(int handle, int offset, int limit, List<SortDto> sort, List<FilterDto> filters, String? search) async {
    calls.add(
      'page:$offset:$limit:${sort.map((SortDto s) => '${s.column}${s.descending ? '-' : '+'}').join(',')}:${search ?? ''}:'
      '${filters.map((FilterDto f) => '${f.column} ${f.op.name} ${f.value}').join(';')}',
    );
    final total = search == null && filters.isEmpty ? rowCount : 1;
    final end = (offset + limit).clamp(0, total);
    return PageDto(
      offset: offset,
      matchingRows: total,
      rows: RowSetDto(
        columns: columns,
        rows: <List<String?>>[
          for (var i = offset; i < end; i++) <String?>['$i', i.isEven ? 'row $i' : null],
        ],
      ),
    );
  }

  @override
  Future<List<ColumnProfileDto>> datasetProfile(int handle) async => const <ColumnProfileDto>[];
  @override
  Future<void> cancelDatasetWork(int handle) async {}
  @override
  Future<void> closeDataset(int handle) async => calls.add('closeDataset:$handle');
  @override
  Future<WorkbookOpened> openWorkbook(String path) async => throw UnimplementedError();
  @override
  Future<SheetPageDto> workbookPage(int handle, String sheet, int offset, int limit, bool firstRowIsHeader) async =>
      throw UnimplementedError();
  @override
  Future<void> closeWorkbook(int handle) async {}
  @override
  Future<TextPageDto> textPage(String path, int startOffset, int maxLines) async =>
      const TextPageDto(startOffset: 0, lines: <String>['first line', 'second line'], truncatedLines: 0, fileSize: 22);

  @override
  Future<SqlResultDto> runSql(String sql, int maxRows) async {
    calls.add('sql:$sql');
    if (sql.contains('boom')) {
      throw Exception('Parser Error: syntax error at or near "boom"');
    }
    return const SqlResultDto(
      result: RowSetDto(
        columns: <ColumnDto>[ColumnDto(name: 'answer', dataType: 'INTEGER')],
        rows: <List<String?>>[
          <String?>['42'],
        ],
      ),
      truncated: false,
      statementsExecuted: 1,
      elapsedMs: 3,
      cancelled: false,
    );
  }

  @override
  Future<void> cancelSql() async => calls.add('cancelSql');
  @override
  Future<String> readerSqlFor(String path) async => "read_csv_auto('$path')";

  @override
  UpdateSourceInfo updateSourceInfo() => const UpdateSourceInfo(
    configured: true,
    owner: 'owner',
    repository: 'repo',
    releasesPage: 'https://github.com/owner/repo/releases',
    canVerifyDownloads: true,
  );
  @override
  Future<UpdatePreferencesDto> updatePreferences() async => prefs;
  @override
  Future<void> setUpdatePreferences({required bool checkOnStartup, required bool prereleaseChannel, required int frequencyHours}) async =>
      prefs = UpdatePreferencesDto(
        checkOnStartup: checkOnStartup,
        prereleaseChannel: prereleaseChannel,
        frequencyHours: frequencyHours,
        skippedVersions: prefs.skippedVersions,
      );
  @override
  Future<void> clearSkippedVersions() async {}
  @override
  Future<UpdateStatus> checkUpdates({required bool manual}) async {
    calls.add('checkUpdates:$manual');
    return update ??
        const UpdateStatus(
          state: UpdateState.upToDate,
          currentVersion: '0.1.0',
          prerelease: false,
          message: 'You are up to date.',
          shouldNotify: false,
        );
  }

  @override
  Future<void> skipUpdateVersion(String version) async => calls.add('skip:$version');
  @override
  Future<void> remindUpdateLater(int hours) async => calls.add('remind:$hours');
  @override
  Stream<DownloadProgress> downloadUpdate() => const Stream<DownloadProgress>.empty();
  @override
  Future<void> cancelUpdateDownload() async {}
  @override
  Future<void> installDownloadedUpdate() async {}
  @override
  Future<List<ReleaseHistoryEntry>> releaseHistory() async => const <ReleaseHistoryEntry>[];
}
