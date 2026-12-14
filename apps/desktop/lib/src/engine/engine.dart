import '../rust/api/app.dart';
import '../rust/api/app.dart' as rust;
import '../rust/api/explorer.dart';
import '../rust/api/explorer.dart' as rust;
import '../rust/api/projects.dart';
import '../rust/api/projects.dart' as rust;
import '../rust/api/updates.dart';
import '../rust/api/updates.dart' as rust;

export '../rust/api/app.dart';
export '../rust/api/explorer.dart';
export '../rust/api/projects.dart';
export '../rust/api/updates.dart';

/// The UI's only gateway to the native engine.
///
/// Controllers depend on this interface rather than on generated bridge
/// functions, so UI logic can be tested with an in-memory fake and so the
/// boundary between Flutter and Rust stays explicit.
abstract interface class Engine {
  AppInfo appInfo();
  Future<EngineStatus> init({String? dataDirOverride});
  Future<NetworkSettingsDto> networkSettings();
  Future<void> setNetworkSettings(NetworkSettingsDto settings);
  Future<String> themeMode();
  Future<void> setThemeMode(String mode);

  // Projects
  Future<ProjectSummary> createProject(String parentDir, String name);
  Future<ProjectSummary> openProject(String path);
  Future<void> closeProject();
  Future<ProjectSummary> renameProject(String name);
  Future<List<RecentProjectDto>> recentProjects();
  Future<void> forgetRecentProject(String path);
  Future<List<String>> checkProjectIntegrity();
  Future<String> backupProject();
  Future<ProjectSummary> saveProjectAs(String destPath);
  Future<List<SavedQueryDto>> savedQueries();
  Future<SavedQueryDto> saveQuery(String name, String sql);
  Future<void> deleteSavedQuery(String id);
  Future<List<HistoryEntryDto>> queryHistory(int limit);
  Future<List<DatasetRefDto>> projectDatasets();

  // Explorer
  Future<FileDetection> detectFile(String path);
  Future<DatasetOpened> openDataset(String path);
  Future<PageDto> datasetPage(int handle, int offset, int limit, List<SortDto> sort, List<FilterDto> filters, String? search);
  Future<List<ColumnProfileDto>> datasetProfile(int handle);
  Future<void> cancelDatasetWork(int handle);
  Future<void> closeDataset(int handle);
  Future<WorkbookOpened> openWorkbook(String path);
  Future<SheetPageDto> workbookPage(int handle, String sheet, int offset, int limit, bool firstRowIsHeader);
  Future<void> closeWorkbook(int handle);
  Future<TextPageDto> textPage(String path, int startOffset, int maxLines);
  Future<SqlResultDto> runSql(String sql, int maxRows);
  Future<void> cancelSql();
  Future<String> readerSqlFor(String path);
  Future<List<DbObjectDto>> listDatabaseObjects(String path);
  Future<DatasetOpened> openDatabaseTable(String path, String schema, String name);
  Future<ExportResultDto> exportDataset(
    int handle, {
    required List<SortDto> sort,
    required List<FilterDto> filters,
    required String? search,
    required List<String> columns,
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
  });
  Future<ExportResultDto> exportSql(String sql, {required String dest, required ExportFormatDto format, required bool overwrite});

  // Updates
  UpdateSourceInfo updateSourceInfo();
  Future<UpdatePreferencesDto> updatePreferences();
  Future<void> setUpdatePreferences({required bool checkOnStartup, required bool prereleaseChannel, required int frequencyHours});
  Future<void> clearSkippedVersions();
  Future<UpdateStatus> checkUpdates({required bool manual});
  Future<void> skipUpdateVersion(String version);
  Future<void> remindUpdateLater(int hours);
  Stream<DownloadProgress> downloadUpdate();
  Future<void> cancelUpdateDownload();
  Future<void> installDownloadedUpdate();
  Future<List<ReleaseHistoryEntry>> releaseHistory();
}

/// [Engine] backed by the Rust library through flutter_rust_bridge.
class BridgeEngine implements Engine {
  const BridgeEngine();

  @override
  AppInfo appInfo() => rust.appInfo();

  @override
  Future<EngineStatus> init({String? dataDirOverride}) => rust.initEngine(dataDirOverride: dataDirOverride);
  @override
  Future<NetworkSettingsDto> networkSettings() => rust.getNetworkSettings();
  @override
  Future<void> setNetworkSettings(NetworkSettingsDto settings) => rust.setNetworkSettings(settings: settings);
  @override
  Future<String> themeMode() => rust.getThemeMode();
  @override
  Future<void> setThemeMode(String mode) => rust.setThemeMode(mode: mode);

  @override
  Future<ProjectSummary> createProject(String parentDir, String name) => rust.createProject(parentDir: parentDir, name: name);
  @override
  Future<ProjectSummary> openProject(String path) => rust.openProject(path: path);
  @override
  Future<void> closeProject() => rust.closeProject();
  @override
  Future<ProjectSummary> renameProject(String name) => rust.renameProject(name: name);
  @override
  Future<List<RecentProjectDto>> recentProjects() => rust.recentProjects();
  @override
  Future<void> forgetRecentProject(String path) => rust.forgetRecentProject(path: path);
  @override
  Future<List<String>> checkProjectIntegrity() => rust.checkProjectIntegrity();
  @override
  Future<String> backupProject() => rust.backupProject();
  @override
  Future<ProjectSummary> saveProjectAs(String destPath) => rust.saveProjectAs(destPath: destPath);
  @override
  Future<List<SavedQueryDto>> savedQueries() => rust.listSavedQueries();
  @override
  Future<SavedQueryDto> saveQuery(String name, String sql) => rust.saveQuery(name: name, sql: sql);
  @override
  Future<void> deleteSavedQuery(String id) => rust.deleteSavedQuery(id: id);
  @override
  Future<List<HistoryEntryDto>> queryHistory(int limit) => rust.queryHistory(limit: limit);
  @override
  Future<List<DatasetRefDto>> projectDatasets() => rust.listProjectDatasets();

  @override
  Future<FileDetection> detectFile(String path) => rust.detectFile(path: path);
  @override
  Future<DatasetOpened> openDataset(String path) => rust.openDataset(path: path);
  @override
  Future<PageDto> datasetPage(int handle, int offset, int limit, List<SortDto> sort, List<FilterDto> filters, String? search) =>
      rust.datasetPage(handle: handle, offset: offset, limit: limit, sort: sort, filters: filters, search: search);
  @override
  Future<List<ColumnProfileDto>> datasetProfile(int handle) => rust.datasetProfile(handle: handle);
  @override
  Future<void> cancelDatasetWork(int handle) => rust.cancelDatasetWork(handle: handle);
  @override
  Future<void> closeDataset(int handle) => rust.closeDataset(handle: handle);
  @override
  Future<WorkbookOpened> openWorkbook(String path) => rust.openWorkbook(path: path);
  @override
  Future<SheetPageDto> workbookPage(int handle, String sheet, int offset, int limit, bool firstRowIsHeader) =>
      rust.workbookPage(handle: handle, sheet: sheet, offset: offset, limit: limit, firstRowIsHeader: firstRowIsHeader);
  @override
  Future<void> closeWorkbook(int handle) => rust.closeWorkbook(handle: handle);
  @override
  Future<TextPageDto> textPage(String path, int startOffset, int maxLines) =>
      rust.textPage(path: path, startOffset: startOffset, maxLines: maxLines);
  @override
  Future<SqlResultDto> runSql(String sql, int maxRows) => rust.runSql(sql: sql, maxRows: maxRows);
  @override
  Future<void> cancelSql() => rust.cancelSql();
  @override
  Future<String> readerSqlFor(String path) => rust.readerSqlFor(path: path);
  @override
  Future<List<DbObjectDto>> listDatabaseObjects(String path) => rust.listDatabaseObjects(path: path);
  @override
  Future<DatasetOpened> openDatabaseTable(String path, String schema, String name) =>
      rust.openDatabaseTable(path: path, schema: schema, name: name);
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
  }) => rust.exportDataset(
    handle: handle,
    sort: sort,
    filters: filters,
    search: search,
    columns: columns,
    dest: dest,
    format: format,
    overwrite: overwrite,
  );
  @override
  Future<ExportResultDto> exportSql(String sql, {required String dest, required ExportFormatDto format, required bool overwrite}) =>
      rust.exportSql(sql: sql, dest: dest, format: format, overwrite: overwrite);

  @override
  UpdateSourceInfo updateSourceInfo() => rust.updateSourceInfo();
  @override
  Future<UpdatePreferencesDto> updatePreferences() => rust.getUpdatePreferences();
  @override
  Future<void> setUpdatePreferences({required bool checkOnStartup, required bool prereleaseChannel, required int frequencyHours}) =>
      rust.setUpdatePreferences(checkOnStartup: checkOnStartup, prereleaseChannel: prereleaseChannel, frequencyHours: frequencyHours);
  @override
  Future<void> clearSkippedVersions() => rust.clearSkippedVersions();
  @override
  Future<UpdateStatus> checkUpdates({required bool manual}) => rust.checkUpdates(manual: manual);
  @override
  Future<void> skipUpdateVersion(String version) => rust.skipUpdateVersion(version: version);
  @override
  Future<void> remindUpdateLater(int hours) => rust.remindUpdateLater(hours: hours);
  @override
  Stream<DownloadProgress> downloadUpdate() => rust.downloadUpdate();
  @override
  Future<void> cancelUpdateDownload() => rust.cancelUpdateDownload();
  @override
  Future<void> installDownloadedUpdate() => rust.installDownloadedUpdate();
  @override
  Future<List<ReleaseHistoryEntry>> releaseHistory() => rust.releaseHistory();
}
