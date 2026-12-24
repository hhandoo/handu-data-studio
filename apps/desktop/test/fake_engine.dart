import 'dart:async';
import 'dart:convert';

import 'package:handu_forge/src/engine/engine.dart';

/// In-memory [Engine] for widget tests. It models a single CSV-like dataset
/// with [rowCount] rows so paging, sorting and search requests can be
/// asserted without the native library. Calls are recorded in [calls].
class FakeEngine implements Engine {
  FakeEngine({this.rowCount = 1000, this.update});

  final int rowCount;
  final UpdateStatus? update;
  final List<String> calls = <String>[];

  /// The `neutraliseFormulas` choice of each export call, in order.
  final List<bool> exportNeutralise = <bool>[];
  NetworkSettingsDto network = const NetworkSettingsDto(offlineMode: false, blockDatabaseConnections: false, updateChecksEnabled: true);
  ProjectSummary? project;

  /// When set, [runSql] waits for it, simulating a long-running query.
  Completer<void>? sqlGate;

  /// SQL console sessions that have run a query and are not closed.
  final Set<int> sqlSessions = <int>{};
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
    name: 'handuFORGE',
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

  /// Clearly fake component versions for tests; none is a real version.
  List<ComponentVersion> components = const <ComponentVersion>[
    ComponentVersion(group: 'Application', name: 'handuFORGE engine', version: '0.1.0', note: 'workspace version'),
    ComponentVersion(group: 'Application', name: 'Background runtime (hds-runtime)', note: 'not bundled in this build'),
    ComponentVersion(group: 'Toolchain', name: 'Rust compiler', version: 'fake-rustc', note: 'test value'),
    ComponentVersion(group: 'Engine libraries', name: 'DuckDB', version: 'fake-duckdb', note: 'test value'),
    ComponentVersion(group: 'Engine libraries', name: 'SQLite', version: 'fake-sqlite', note: 'test value'),
    ComponentVersion(group: 'Bundled runtimes', name: 'Python', note: 'not bundled in this build'),
    ComponentVersion(group: 'Bundled runtimes', name: 'Java runtime', version: 'fake-java', note: 'test value'),
  ];

  /// When set, [componentVersions] waits for it.
  Completer<void>? componentsGate;

  @override
  Future<List<ComponentVersion>> componentVersions() async {
    calls.add('componentVersions');
    await componentsGate?.future;
    return components;
  }

  @override
  Future<EngineStatus> init({String? dataDirOverride}) async {
    calls.add('init');
    return const EngineStatus(
      info: info,
      dataDir: '/data',
      logDir: '/data/logs',
      defaultProjectsDir: '/home/projects',
      migrationSummary: '', // The real engine reports nothing when no migration ran.
    );
  }

  @override
  Future<NetworkSettingsDto> networkSettings() async => network;
  @override
  Future<void> setNetworkSettings(NetworkSettingsDto settings) async => network = settings;

  /// The stored theme preference: system, light or dark.
  String theme = 'system';

  @override
  Future<String> themeMode() async => theme;
  @override
  Future<void> setThemeMode(String mode) async => calls.add('theme:$mode');

  /// The persisted workbench layout document.
  String layout = '{}';
  @override
  Future<String> uiLayout() async => layout;
  @override
  Future<void> setUiLayout(String json) async => layout = json;

  String openTabsJson = '{}';
  int openTabsWrites = 0;

  @override
  Future<String> openTabs() async => openTabsJson;

  @override
  Future<void> setOpenTabs(String json) async {
    openTabsWrites++;
    openTabsJson = json;
  }

  ProjectSummary _summary(String path, String name) =>
      ProjectSummary(id: 'p1', name: name, path: path, createdAt: '2026-01-01', updatedAt: '2026-01-01', migrationNote: '');

  @override
  Future<ProjectSummary> createProject(String parentDir, String name) async => project = _summary('$parentDir/$name.hdw', name);
  @override
  Future<ProjectSummary> openProject(String path) async => project = _summary(path, 'Opened');
  @override
  Future<void> closeProject() async {
    calls.add('closeProject');
    project = null;
  }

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
  Future<SavedQueryDto> saveQuery(String name, String sql, {String target = localDuckDbTarget}) async {
    final q = SavedQueryDto(id: 'q${saved.length}', name: name, sql: sql, target: target, updatedAt: '');
    saved.add(q);
    return q;
  }

  @override
  Future<void> updateSavedQuery(String id, String name, String sql) async {
    final i = saved.indexWhere((SavedQueryDto q) => q.id == id);
    if (i < 0) {
      throw Exception('query $id not found');
    }
    final old = saved[i];
    saved[i] = SavedQueryDto(id: id, name: name, sql: sql, target: old.target, updatedAt: 'now');
  }

  @override
  Future<void> deleteSavedQuery(String id) async => saved.removeWhere((SavedQueryDto q) => q.id == id);

  /// Newest first, as the engine returns it.
  final List<HistoryEntryDto> history = <HistoryEntryDto>[];
  void _record(String sql, String target, String status, {int? rows, String? error}) => history.insert(
    0,
    HistoryEntryDto(
      id: history.length + 1,
      sql: sql,
      target: target,
      startedAt: '2026-01-01T00:00:0${history.length % 10}Z',
      durationMs: 1,
      rowCount: rows,
      status: status,
      error: error,
    ),
  );

  @override
  Future<List<HistoryEntryDto>> queryHistory(int limit) async => history.take(limit).toList();
  @override
  Future<int> clearQueryHistory() async {
    calls.add('clearQueryHistory');
    final n = history.length;
    history.clear();
    return n;
  }

  @override
  Future<List<DatasetRefDto>> projectDatasets() async => const <DatasetRefDto>[];

  /// Paths that behave as if the file was deleted.
  final Set<String> missingFiles = <String>{};

  @override
  Future<FileDetection> detectFile(String path) async {
    calls.add('detect:$path');
    if (missingFiles.contains(path)) {
      throw Exception('No such file: $path');
    }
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

  /// Holds connection exports until completed (to test cancelling).
  Completer<void>? exportGate;
  Object? exportError;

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
    required bool neutraliseFormulas,
  }) async {
    exportNeutralise.add(neutraliseFormulas);
    calls.add(
      'exportDataset:$dest:${format.name}:$overwrite:${columns.join(',')}:'
      '${filters.map((FilterDto f) => '${f.column} ${f.op.name} ${f.value}').join(';')}',
    );
    return _export(dest, overwrite, filters.isEmpty ? rowCount : 1);
  }

  @override
  Future<ExportResultDto> exportSql(
    int session,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) async {
    exportNeutralise.add(neutraliseFormulas);
    calls.add('exportSql:$session:$sql:$dest:${format.name}:$overwrite');
    return _export(dest, overwrite, 1);
  }

  @override
  Future<ExportResultDto> exportFromConnection(
    String id,
    String? database,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) async {
    exportNeutralise.add(neutraliseFormulas);
    calls.add('exportConnection:$id:${database ?? ''}:$sql:$dest:${format.name}:$overwrite');
    if (exportGate != null) {
      await exportGate!.future;
    }
    if (exportError != null) {
      throw exportError!;
    }
    return _export(dest, overwrite, 7);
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
  Future<SqlResultDto> runSql(int session, String sql, int maxRows) async {
    calls.add('sql:$sql');
    sqlSessions.add(session);
    await sqlGate?.future;
    if (sql.contains('boom')) {
      _record(sql, localDuckDbTarget, 'error', error: 'syntax error');
      throw Exception('Parser Error: syntax error at or near "boom"');
    }
    _record(sql, localDuckDbTarget, 'ok', rows: 1);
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
  Future<void> cancelSql(int session) async => calls.add('cancelSql:$session');
  @override
  Future<void> closeSqlSession(int session) async {
    calls.add('closeSqlSession:$session');
    sqlSessions.remove(session);
  }

  @override
  Future<String> readerSqlFor(String path) async => "read_csv_auto('$path')";

  @override
  Future<List<CatalogColumnDto>> sqlSessionCatalog(int session) async {
    calls.add('catalog:$session');
    await catalogGate?.future;
    return <CatalogColumnDto>[
      ...extraCatalog,
      const CatalogColumnDto(schema: 'main', table: 'trips', column: 'id', dataType: 'BIGINT'),
      const CatalogColumnDto(schema: 'main', table: 'trips', column: 'fare', dataType: 'DOUBLE'),
    ];
  }

  /// When set, [sqlSessionCatalog] waits for it.
  Completer<void>? catalogGate;

  /// Columns added to every console catalog (tables "created" by a test).
  final List<CatalogColumnDto> extraCatalog = <CatalogColumnDto>[];

  @override
  String? explainSql(String driver, String statement) {
    final s = statement.trim();
    final kw = s.split(RegExp(r'\s+')).first.toLowerCase();
    if (!<String>{'select', 'with', 'insert', 'update', 'delete', 'values'}.contains(kw)) {
      return null;
    }
    return driver == 'sqlite' ? 'EXPLAIN QUERY PLAN $s' : 'EXPLAIN $s';
  }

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

  // ---- Connection Manager -------------------------------------------------
  // A single fake server: database "app" with schema "public" holding table
  // "users" (3 rows) and view "active_users". Passwords: [serverPassword].

  String serverPassword = 'secret';

  /// The driver token sessions report when they connect.
  String sessionDriver = 'postgres';
  final Map<String, ConnectionProfileDto> profiles = <String, ConnectionProfileDto>{};
  final Map<String, String> savedPasswords = <String, String>{};
  final List<ConnectionFolderDto> connFolders = <ConnectionFolderDto>[];
  final Set<String> open = <String>{};
  bool osVault = true;
  int _ids = 0;

  static const CapabilitiesDto pgCaps = CapabilitiesDto(
    multipleDatabases: true,
    schemas: true,
    views: true,
    materializedViews: true,
    functions: true,
    procedures: true,
    sequences: true,
    indexes: true,
    foreignKeys: true,
    checkConstraints: true,
    tableDdl: false,
    tls: true,
    tlsPrefer: true,
    cancel: true,
    readOnly: true,
  );

  @override
  Future<List<DriverInfoDto>> listDrivers() async => const <DriverInfoDto>[
    DriverInfoDto(token: 'postgres', label: 'PostgreSQL', fileBased: false, defaultPort: 5432, capabilities: pgCaps),
  ];

  CredentialStatusDto get _cred => CredentialStatusDto(
    osVaultAvailable: osVault,
    osVaultName: 'Test Vault',
    fileVaultPath: '/data/credentials.vault.json',
    fileVaultExists: false,
    fileVaultUnlocked: false,
    recommendedStore: osVault ? 'os' : 'file',
  );

  @override
  Future<CredentialStatusDto> credentialStatus() async => _cred;
  @override
  Future<CredentialStatusDto> createCredentialFile(String passphrase) async => _cred;
  @override
  Future<CredentialStatusDto> unlockCredentialFile(String passphrase) async => _cred;
  @override
  Future<CredentialStatusDto> lockCredentialFile() async => _cred;
  @override
  Future<CredentialStatusDto> changeCredentialFilePassphrase(String newPassphrase) async => _cred;

  @override
  Future<ConnectionTreeDto> connectionTree() async =>
      ConnectionTreeDto(folders: List<ConnectionFolderDto>.of(connFolders), connections: profiles.values.toList());

  @override
  Future<ConnectionProfileDto> saveConnection(SaveConnectionRequest r) async {
    calls.add('saveConnection:${r.name}:${r.passwordAction.name}');
    if (r.settings.host.isEmpty) {
      throw Exception('a host is required');
    }
    final id = r.id ?? 'conn-${_ids++}';
    var storage = profiles[id]?.passwordStorage ?? 'none';
    switch (r.passwordAction) {
      case PasswordAction.keep:
        break;
      case PasswordAction.clear:
        storage = 'none';
        savedPasswords.remove(id);
      case PasswordAction.save:
        storage = r.passwordStore;
        savedPasswords[id] = r.password ?? '';
    }
    final p = ConnectionProfileDto(
      id: id,
      name: r.name,
      folderId: r.folderId,
      settings: r.settings,
      driverLabel: 'PostgreSQL',
      color: r.color,
      favorite: r.favorite,
      tags: r.tags,
      description: r.description,
      passwordStorage: storage,
      updatedAt: '2026-01-01',
    );
    if (profiles[id] != null && profiles[id]!.settings != r.settings) {
      // As the engine does: changed settings close the open session.
      open.remove(id);
    }
    profiles[id] = p;
    return p;
  }

  @override
  Future<void> deleteConnection(String id) async {
    calls.add('deleteConnection:$id');
    open.remove(id);
    profiles.remove(id);
    savedPasswords.remove(id);
  }

  ConnectionProfileDto _copy(
    ConnectionProfileDto p, {
    String? id,
    String? name,
    bool? favorite,
    String? folderId,
    bool moveFolder = false,
  }) => ConnectionProfileDto(
    id: id ?? p.id,
    name: name ?? p.name,
    folderId: moveFolder ? folderId : p.folderId,
    settings: p.settings,
    driverLabel: p.driverLabel,
    color: p.color,
    favorite: favorite ?? p.favorite,
    tags: p.tags,
    description: p.description,
    passwordStorage: p.passwordStorage,
    updatedAt: p.updatedAt,
  );

  @override
  Future<ConnectionProfileDto> duplicateConnection(String id) async {
    final src = profiles[id]!;
    final copy = _copy(src, id: 'conn-${_ids++}', name: '${src.name} (copy)');
    profiles[copy.id] = copy;
    if (savedPasswords.containsKey(id)) {
      savedPasswords[copy.id] = savedPasswords[id]!;
    }
    return copy;
  }

  @override
  Future<void> setConnectionFavorite(String id, bool favorite) async => profiles[id] = _copy(profiles[id]!, favorite: favorite);
  @override
  Future<void> moveConnection(String id, String? folderId) async =>
      profiles[id] = _copy(profiles[id]!, folderId: folderId, moveFolder: true);

  @override
  Future<ConnectionFolderDto> createConnectionFolder(String name, String? parentId) async {
    final f = ConnectionFolderDto(id: 'folder-${_ids++}', name: name, parentId: parentId);
    connFolders.add(f);
    return f;
  }

  @override
  Future<void> renameConnectionFolder(String id, String name) async {
    final i = connFolders.indexWhere((ConnectionFolderDto f) => f.id == id);
    connFolders[i] = ConnectionFolderDto(id: id, name: name, parentId: connFolders[i].parentId);
  }

  @override
  Future<void> moveConnectionFolder(String id, String? parentId) async {
    final i = connFolders.indexWhere((ConnectionFolderDto f) => f.id == id);
    connFolders[i] = ConnectionFolderDto(id: id, name: connFolders[i].name, parentId: parentId);
  }

  @override
  Future<void> deleteConnectionFolder(String id) async {
    final f = connFolders.firstWhere((ConnectionFolderDto f) => f.id == id);
    for (final p in profiles.values.toList()) {
      if (p.folderId == id) {
        profiles[p.id] = _copy(p, folderId: f.parentId, moveFolder: true);
      }
    }
    connFolders.remove(f);
  }

  @override
  Future<TestResultDto> testConnection(ConnectionSettingsDto settings, {String? password, String? profileId}) async {
    calls.add('testConnection:${settings.host}${password == null ? ':saved' : ''}');
    if (password == null && profileId != null && profiles[profileId]?.settings?.host != settings.host) {
      throw Exception('the server, port or TLS settings changed: type the password to test them');
    }
    final pw = password ?? (profileId == null ? null : savedPasswords[profileId]);
    final ok = pw == serverPassword;
    return TestResultDto(
      ok: ok,
      serverVersion: ok ? 'PostgreSQL 16 (fake)' : '',
      currentDatabase: ok ? 'app' : '',
      elapsedMs: 3,
      errorKind: ok ? null : 'auth',
      message: ok ? null : 'authentication failed: password authentication failed',
    );
  }

  @override
  Future<ConnectResultDto> connect(String id, {String? password, bool savePassword = false, String passwordStore = 'os'}) async {
    calls.add('connect:$id${password == null ? '' : ':pw'}');
    final pw = password ?? savedPasswords[id];
    if (pw == null) {
      return const ConnectResultDto(status: ConnectStatus.passwordRequired, errorKind: 'auth', message: 'password required');
    }
    if (pw != serverPassword) {
      return const ConnectResultDto(status: ConnectStatus.failed, errorKind: 'auth', message: 'authentication failed');
    }
    open.add(id);
    return ConnectResultDto(
      status: ConnectStatus.connected,
      session: SessionInfoDto(
        profileId: id,
        driver: sessionDriver,
        serverVersion: 'PostgreSQL 16 (fake)',
        currentDatabase: 'app',
        readOnly: false,
        connectedAt: '2026-01-01',
        capabilities: pgCaps,
      ),
    );
  }

  @override
  Future<void> disconnect(String id) async {
    calls.add('disconnect:$id');
    open.remove(id);
  }

  @override
  Future<SessionInfoDto> reconnect(String id) async {
    calls.add('reconnect:$id');
    return (await connect(id)).session!;
  }

  @override
  Future<SessionStatusDto> checkConnection(String id) async {
    if (!open.contains(id)) {
      throw Exception('this connection is not open');
    }
    return SessionStatusDto(profileId: id, connectedAt: '2026-01-01', healthy: true, busy: false, latencyMs: 1);
  }

  @override
  Future<List<String>> listDatabases(String id) async => <String>['app', 'postgres'];
  @override
  Future<List<String>> listSchemas(String id, String database) async => <String>['public'];
  @override
  Future<List<DbObjectInfoDto>> listDbObjects(String id, String database, String? schema) async => const <DbObjectInfoDto>[
    DbObjectInfoDto(name: 'users', kind: 'table', detail: '', isRelation: true),
    DbObjectInfoDto(name: 'active_users', kind: 'view', detail: '', isRelation: true),
    DbObjectInfoDto(name: 'touch', kind: 'function', detail: 'user_id integer, at timestamp with time zone', isRelation: false),
  ];

  @override
  Future<TableDetailsDto> describeDbObject(String id, String database, String? schema, String name) async {
    calls.add('describe:$database.$schema.$name');
    return const TableDetailsDto(
      columns: <ColumnInfoDto>[
        ColumnInfoDto(name: 'id', dataType: 'integer', nullable: false, primaryKey: true),
        ColumnInfoDto(name: 'email', dataType: 'text', nullable: true, primaryKey: false),
      ],
      indexes: <IndexInfoDto>[
        IndexInfoDto(name: 'users_pkey', columns: <String>['id'], unique: true, primary: true, definition: ''),
      ],
      constraints: <ConstraintInfoDto>[
        ConstraintInfoDto(name: 'users_pkey', kind: 'primary_key', columns: <String>['id'], referencedColumns: <String>[], definition: ''),
      ],
    );
  }

  @override
  Future<RowSetDto> previewDbObject(String id, String database, String? schema, String name, int limit) async {
    calls.add('preview:$name:$limit');
    return const RowSetDto(
      columns: <ColumnDto>[
        ColumnDto(name: 'id', dataType: 'integer'),
        ColumnDto(name: 'email', dataType: 'text'),
      ],
      rows: <List<String?>>[
        <String?>['1', 'ada@example.com'],
        <String?>['2', null],
        <String?>['3', 'grace@example.com'],
      ],
    );
  }

  @override
  Future<QueryResultDto> executeOnConnection(String id, String? database, String sql, int maxRows) async {
    executed.add((id, database, sql));
    await connectionGate?.future;
    if (sql.contains('boom')) {
      _record(sql, id, 'error', error: 'syntax error');
      throw Exception('ERROR: syntax error at or near "boom"');
    }
    final lower = sql.trimLeft().toLowerCase();
    if (lower.startsWith('update') || lower.startsWith('insert') || lower.startsWith('delete') || lower.startsWith('create')) {
      _record(sql, id, 'ok', rows: 2);
      return const QueryResultDto(
        result: RowSetDto(columns: <ColumnDto>[], rows: <List<String?>>[]),
        truncated: false,
        statementsExecuted: 1,
        rowsAffected: 2,
        elapsedMs: 1,
      );
    }
    _record(sql, id, 'ok', rows: 3);
    return QueryResultDto(
      result: await previewDbObject(id, database ?? 'app', null, 'q', maxRows),
      truncated: false,
      statementsExecuted: 1,
      elapsedMs: 1,
    );
  }

  /// What [destructiveStatementKinds] reports for a text, standing in for
  /// the engine's reading with every dialect. Texts not listed fall back to
  /// a simple keyword reading ([_engineChangeKeyword]).
  final Map<String, List<String>> destructiveKinds = <String, List<String>>{};

  @override
  Future<List<String>> destructiveStatementKinds(String sql) async {
    final known = destructiveKinds[sql];
    if (known != null) {
      return known;
    }
    final k = _engineChangeKeyword(sql);
    return k == null ? const <String>[] : <String>[k];
  }

  /// When set, [executeOnConnection] waits for it (a long-running query).
  Completer<void>? connectionGate;

  /// Scripts run through [executeOnConnection]: (connection, database, sql).
  final List<(String, String?, String)> executed = <(String, String?, String)>[];
  @override
  Future<void> cancelConnectionWork(String id) async => calls.add('cancelConnectionWork:$id');

  @override
  Future<ConnectionsExportResultDto> exportConnectionsFile(
    String dest,
    List<String> ids, {
    String? passphrase,
    required bool overwrite,
  }) async {
    calls.add('exportConnections:$dest:${passphrase != null}');
    return ConnectionsExportResultDto(
      path: dest,
      written: true,
      alreadyExists: false,
      connections: profiles.length,
      includesPasswords: passphrase != null,
    );
  }

  @override
  Future<ConnectionsFileSummaryDto> inspectConnectionsFile(String path) async => connectionsFileSummary;

  /// What [inspectConnectionsFile] reports.
  ConnectionsFileSummaryDto connectionsFileSummary = const ConnectionsFileSummaryDto(
    connections: 1,
    folders: 0,
    hasPasswords: false,
    passwordsBound: true,
    entries: <ConnectionsFileEntryDto>[],
  );

  /// Each import: (passphrase, acceptUnboundPasswords).
  final List<(String?, bool)> connectionImports = <(String?, bool)>[];

  @override
  Future<ImportReportDto> importConnectionsFile(
    String path, {
    String? passphrase,
    required String passwordStore,
    bool acceptUnboundPasswords = false,
  }) async {
    connectionImports.add((passphrase, acceptUnboundPasswords));
    if (connectionsFileSummary.hasPasswords && !connectionsFileSummary.passwordsBound && passphrase != null && !acceptUnboundPasswords) {
      throw Exception('this export was made by an older version');
    }
    final withPasswords = passphrase != null && connectionsFileSummary.hasPasswords;
    return ImportReportDto(
      connections: connectionsFileSummary.connections,
      folders: connectionsFileSummary.folders,
      passwords: withPasswords ? 1 : 0,
    );
  }

  // ---- Data Modeler -------------------------------------------------------------
  // Models are kept as JSON by id. Analysis results are configurable so tests
  // can drive the UI; the real checks are tested in the hds-modeler crate.

  final Map<String, String> modelFiles = <String, String>{};
  final Map<String, List<(String, String)>> modelVersions = <String, List<(String, String)>>{};
  List<ModelIssueDto> modelIssues = const <ModelIssueDto>[];
  List<RelationshipSuggestionDto> modelSuggestions = const <RelationshipSuggestionDto>[];
  int _modelSeq = 0;

  void _needProject() {
    if (project == null) {
      throw Exception('open or create a project to keep data models');
    }
  }

  static Map<String, Object?> _decodeModel(String json) => jsonDecode(json) as Map<String, Object?>;

  @override
  Future<List<ModelSummaryDto>> listModels() async {
    _needProject();
    return <ModelSummaryDto>[
      for (final json in modelFiles.values)
        () {
          final m = _decodeModel(json);
          return ModelSummaryDto(
            id: m['id']! as String,
            name: m['name']! as String,
            entities: (m['entities']! as List<Object?>).length,
            relationships: (m['relationships']! as List<Object?>).length,
            modified: '2026-12-18 10:00',
          );
        }(),
    ];
  }

  @override
  Future<String> createModel(String name, String dialect) async {
    _needProject();
    calls.add('createModel:$name:$dialect');
    final id = 'm${++_modelSeq}';
    final json = jsonEncode(<String, Object?>{
      'format_version': 1,
      'id': id,
      'name': name,
      'description': '',
      'kind': 'physical',
      'dialect': dialect,
      'entities': <Object?>[],
      'relationships': <Object?>[],
    });
    modelFiles[id] = json;
    return json;
  }

  @override
  Future<String> loadModel(String id) async {
    _needProject();
    final json = modelFiles[id];
    if (json == null) {
      throw Exception('no data model "$id"');
    }
    return json;
  }

  @override
  Future<void> saveModel(String modelJson) async {
    _needProject();
    calls.add('saveModel');
    modelFiles[_decodeModel(modelJson)['id']! as String] = modelJson;
  }

  @override
  Future<void> deleteModel(String id) async {
    _needProject();
    calls.add('deleteModel:$id');
    modelFiles.remove(id);
  }

  @override
  Future<void> saveModelVersion(String modelJson, String label) async {
    final id = _decodeModel(modelJson)['id']! as String;
    (modelVersions[id] ??= <(String, String)>[]).add((label, modelJson));
  }

  @override
  Future<List<ModelVersionDto>> listModelVersions(String id) async => <ModelVersionDto>[
    for (final (i, v) in (modelVersions[id] ?? const <(String, String)>[]).indexed)
      ModelVersionDto(path: '$id#$i', label: v.$1, savedAt: '2026-12-18 10:0$i'),
  ];

  @override
  Future<String> loadModelVersion(String path) async {
    final [id, i] = path.split('#');
    return modelVersions[id]![int.parse(i)].$2;
  }

  @override
  Future<String> importModelFile(String path) async {
    calls.add('importModelFile:$path');
    final json = await createModel('Imported', 'sqlite');
    return _decodeModel(json)['id']! as String;
  }

  @override
  Future<void> exportModelFile(String modelJson, String path) async {
    if (existingFiles.contains(path)) {
      throw Exception('$path already exists');
    }
    calls.add('exportModelFile:$path');
    existingFiles.add(path);
  }

  @override
  Future<List<ModelIssueDto>> validateModel(String modelJson) async => modelIssues;

  @override
  Future<DdlResultDto> generateModelDdl(String modelJson) async {
    final errors = modelIssues.where((ModelIssueDto i) => i.severity == 'error').toList();
    if (errors.isNotEmpty) {
      return DdlResultDto(issues: errors);
    }
    final m = _decodeModel(modelJson);
    final tables = <String>[
      for (final e in m['entities']! as List<Object?>) 'CREATE TABLE "${(e! as Map<String, Object?>)['name']}" (...);',
    ];
    return DdlResultDto(ddl: tables.join('\n'), issues: modelIssues);
  }

  /// What [diffModelWithConnection] returns.
  MigrationPlanDto migrationPlan = const MigrationPlanDto(
    steps: <MigrationStepDto>[],
    manual: <String>[],
    script: '',
    issues: <ModelIssueDto>[],
  );

  @override
  Future<MigrationPlanDto> diffModelWithConnection(
    String modelJson,
    String connectionId,
    String database,
    String? schema, {
    bool dropMissingTables = false,
  }) async {
    calls.add('diffModel:$connectionId:$database:${schema ?? ''}:drop=$dropMissingTables');
    return migrationPlan;
  }

  @override
  Future<List<RelationshipSuggestionDto>> suggestModelRelationships(String modelJson) async => modelSuggestions;

  @override
  Future<String> autoLayoutModel(String modelJson) async {
    calls.add('autoLayoutModel');
    final m = _decodeModel(modelJson);
    var x = 0.0;
    for (final e in m['entities']! as List<Object?>) {
      (e! as Map<String, Object?>)['position'] = <String, Object?>{'x': x, 'y': 0.0};
      x += 368;
    }
    return jsonEncode(m);
  }

  @override
  Future<String> resolveModelManyToMany(String modelJson, String relationshipId) async {
    calls.add('resolveModelManyToMany:$relationshipId');
    final m = _decodeModel(modelJson);
    (m['relationships']! as List<Object?>).removeWhere((Object? r) => (r! as Map<String, Object?>)['id'] == relationshipId);
    return jsonEncode(m);
  }

  @override
  Future<ReverseResultDto> reverseEngineerModel(String connectionId, String database, String? schema, String name) async {
    calls.add('reverseEngineerModel:$connectionId:$database:${schema ?? ''}');
    final json = await createModel(name, 'postgres');
    final m = _decodeModel(json);
    (m['entities']! as List<Object?>).add(<String, Object?>{
      'id': 'e1',
      'name': 'customers',
      'columns': <Object?>[
        <String, Object?>{'id': 'e1c1', 'name': 'id', 'data_type': 'integer', 'nullable': false, 'primary_key': true},
      ],
      'position': <String, Object?>{'x': 0.0, 'y': 0.0},
    });
    final out = jsonEncode(m);
    modelFiles[m['id']! as String] = out;
    return ReverseResultDto(modelJson: out, truncated: 0, unresolvedForeignKeys: const <String>[]);
  }

  // ---- Pipelines ---------------------------------------------------------------------
  // Documents are kept as JSON by id. A run finishes at once (or when
  // [pipelineGate] completes): each activity succeeds unless it is in
  // [pipelineFailures], and activities whose "succeeded" dependency did not
  // succeed are skipped.

  final Map<String, String> pipelineFiles = <String, String>{};
  final Map<String, String> pipelineFailures = <String, String>{};
  final Map<int, PipelineRunDto> pipelineRunRows = <int, PipelineRunDto>{};
  final Map<int, List<ActivityAttemptDto>> pipelineAttemptRows = <int, List<ActivityAttemptDto>>{};
  Completer<void>? pipelineGate;
  int _pipelineSeq = 0;
  int _runSeq = 0;

  /// What a run of a pipeline (by id), or a schedule of it, needs approved
  /// first; items whose fingerprint is in [approvedActivities] are not listed.
  final Map<String, List<RunReviewItemDto>> pipelineReviewItems = <String, List<RunReviewItemDto>>{};
  final Set<String> approvedActivities = <String>{};

  List<RunReviewItemDto> _unapproved(String pipelineId) => <RunReviewItemDto>[
    for (final i in pipelineReviewItems[pipelineId] ?? const <RunReviewItemDto>[])
      if (!approvedActivities.contains(i.fingerprint)) i,
  ];

  @override
  Future<List<RunReviewItemDto>> pipelineRunReview(String pipelineJson) async {
    final p = _decodeRecipe(pipelineJson);
    calls.add('pipelineRunReview:${p['id']}');
    return _unapproved(p['id']! as String);
  }

  @override
  Future<void> approvePipelineActivities(List<String> fingerprints) async {
    calls.add('approvePipelineActivities:${fingerprints.join(',')}');
    approvedActivities.addAll(fingerprints);
  }

  @override
  Future<List<RunReviewItemDto>> schedulerReviewPipeline(String pipelineId, {String sourceCommit = ''}) async {
    calls.add('schedulerReviewPipeline:$pipelineId');
    return _unapproved(pipelineId);
  }

  @override
  Future<List<PipelineSummaryDto>> listPipelines() async {
    _needRecipeProject();
    return <PipelineSummaryDto>[
      for (final json in pipelineFiles.values)
        () {
          final p = _decodeRecipe(json);
          return PipelineSummaryDto(
            id: p['id']! as String,
            name: p['name']! as String,
            path: '/home/projects/Demo/pipelines/${p['id']}.hdp.json',
            activities: (p['activities']! as List<Object?>).length,
            modified: '2026-12-19T10:00:00Z',
          );
        }(),
    ];
  }

  @override
  Future<String> createPipeline(String name) async {
    _needRecipeProject();
    calls.add('createPipeline:$name');
    final id = 'p${++_pipelineSeq}';
    final json = jsonEncode(<String, Object?>{
      'format': 1,
      'id': id,
      'name': name,
      'description': '',
      'variables': <String, Object?>{},
      'max_parallel': 4,
      'activities': <Object?>[],
    });
    pipelineFiles[id] = json;
    return json;
  }

  @override
  Future<String> loadPipeline(String id) async {
    _needRecipeProject();
    return pipelineFiles[id] ?? (throw Exception('no pipeline "$id"'));
  }

  @override
  Future<void> savePipeline(String pipelineJson) async {
    _needRecipeProject();
    calls.add('savePipeline');
    pipelineFiles[_decodeRecipe(pipelineJson)['id']! as String] = pipelineJson;
  }

  @override
  Future<void> deletePipeline(String id) async {
    calls.add('deletePipeline:$id');
    pipelineFiles.remove(id);
  }

  @override
  Future<String> importPipelineFile(String path) async {
    calls.add('importPipelineFile:$path');
    return createPipeline('Imported');
  }

  @override
  Future<void> exportPipelineFile(String pipelineJson, String path) async {
    if (existingFiles.contains(path)) {
      throw Exception('the file already exists');
    }
    calls.add('exportPipelineFile:$path');
  }

  static bool _qualityAssetOk(String asset) => asset.isEmpty || asset.startsWith('warehouse:') || asset.startsWith('connection:');

  @override
  Future<List<PipelineIssueDto>> validatePipeline(String pipelineJson) async {
    final p = _decodeRecipe(pipelineJson);
    final acts = (p['activities']! as List<Object?>).cast<Map<String, Object?>>();
    final ids = <String>{for (final a in acts) a['id']! as String};
    return <PipelineIssueDto>[
      if (acts.isEmpty) const PipelineIssueDto(message: 'the pipeline has no activities'),
      for (final a in acts)
        for (final d in (a['depends_on'] as List<Object?>? ?? const <Object?>[]).cast<Map<String, Object?>>())
          if (!ids.contains(d['activity']))
            PipelineIssueDto(activity: a['id']! as String, message: 'depends on "${d['activity']}", which does not exist'),
      for (final a in acts)
        if ((a['type'] == 'sql' || a['type'] == 'copy') && (a['sql'] as String? ?? '').trim().isEmpty)
          PipelineIssueDto(activity: a['id']! as String, message: 'the SQL is empty'),
      for (final a in acts)
        if (a['type'] == 'data_quality' && !_qualityAssetOk(a['asset'] as String? ?? ''))
          PipelineIssueDto(activity: a['id']! as String, message: 'rules check warehouse or connection tables; choose one of those'),
      for (final a in acts)
        if (a['type'] == 'notebook' && !RegExp(r'^notebooks/[^\\]+\.ipynb$').hasMatch(a['notebook'] as String? ?? ''))
          PipelineIssueDto(activity: a['id']! as String, message: 'choose a notebook of the project (notebooks/….ipynb)'),
      for (final a in acts)
        if (<String>['execute_pipeline', 'for_each', 'until'].contains(a['type']) && (a['pipeline_id'] as String? ?? '').isEmpty)
          PipelineIssueDto(activity: a['id']! as String, message: 'choose a pipeline to run'),
      for (final a in acts)
        if ((a['type'] == 'python' || a['type'] == 'spark') &&
            !RegExp(r'^scripts/([^/.][^/]*/)*[^/]+\.py$').hasMatch(a['script'] as String? ?? ''))
          PipelineIssueDto(activity: a['id']! as String, message: 'choose a Python script of the project (scripts/….py)'),
      for (final a in acts)
        if (a['type'] == 'warehouse_load') ...<PipelineIssueDto>[
          if ((a['warehouse'] as String? ?? '').trim().isEmpty)
            PipelineIssueDto(activity: a['id']! as String, message: 'choose a warehouse'),
          if ((a['table'] as String? ?? '').trim().isEmpty)
            PipelineIssueDto(activity: a['id']! as String, message: 'name the table to load'),
          if ((a['source'] as String? ?? '').trim().isEmpty)
            PipelineIssueDto(activity: a['id']! as String, message: 'choose a file to load'),
          if (a['mode'] == 'incremental' && (a['watermark'] as String? ?? '').trim().isEmpty)
            PipelineIssueDto(activity: a['id']! as String, message: 'an incremental load needs its watermark column'),
          if (a['mode'] == 'merge' && (a['keys'] as List<Object?>? ?? const <Object?>[]).isEmpty)
            PipelineIssueDto(activity: a['id']! as String, message: 'a merge load needs its key columns'),
        ],
      for (final a in acts)
        if (a['type'] == 'for_each' && (a['items'] as String? ?? '').isEmpty)
          PipelineIssueDto(activity: a['id']! as String, message: 'choose the list to go through'),
      for (final a in acts)
        if (a['type'] == 'for_each' && (a['item_variable'] as String? ?? '').isEmpty)
          PipelineIssueDto(activity: a['id']! as String, message: 'choose the variable that holds each item'),
    ];
  }

  @override
  Future<int> startPipelineRun(String pipelineJson, {int? resumeFrom}) async {
    final p = _decodeRecipe(pipelineJson);
    if (_unapproved(p['id']! as String).isNotEmpty) {
      throw Exception('an activity was not approved: run the pipeline from the editor and confirm it');
    }
    final id = ++_runSeq;
    calls.add('startPipelineRun:${p['id']}${resumeFrom == null ? '' : ':resume $resumeFrom'}');
    final started = '2026-12-19T10:00:0$id.000Z';
    pipelineRunRows[id] = PipelineRunDto(
      id: id,
      pipelineId: p['id']! as String,
      version: 1,
      resumedFrom: resumeFrom,
      startedBy: 'debug run',
      startedAt: started,
      status: 'running',
      message: '',
    );
    pipelineAttemptRows[id] = <ActivityAttemptDto>[];
    unawaited(() async {
      await pipelineGate?.future;
      final acts = (p['activities']! as List<Object?>).cast<Map<String, Object?>>();
      final status = <String, String>{};
      var failure = '';
      for (final (i, a) in acts.indexed) {
        final aid = a['id']! as String;
        final deps = (a['depends_on'] as List<Object?>? ?? const <Object?>[]).cast<Map<String, Object?>>();
        final blocked = deps.any(
          (Map<String, Object?> d) => (d['condition'] ?? 'succeeded') == 'succeeded' && status[d['activity']] != 'succeeded',
        );
        final fail = pipelineFailures[aid];
        final s = cancelledRuns.contains(id) ? 'cancelled' : (blocked ? 'skipped' : (fail != null ? 'failed' : 'succeeded'));
        status[aid] = s;
        if (s == 'failed' && failure.isEmpty) {
          failure = '$aid: $fail';
        }
        pipelineAttemptRows[id]!.add(
          ActivityAttemptDto(
            activityId: aid,
            attempt: s == 'skipped' || s == 'cancelled' ? 0 : 1,
            status: s,
            startedAt: '2026-12-19T10:00:${(i * 2).toString().padLeft(2, '0')}.000Z',
            finishedAt: '2026-12-19T10:00:${(i * 2 + 1).toString().padLeft(2, '0')}.000Z',
            message: fail ?? '',
            outputJson: s == 'succeeded' ? '{"rows":${i + 1}}' : 'null',
          ),
        );
      }
      final run = pipelineRunRows[id]!;
      pipelineRunRows[id] = PipelineRunDto(
        id: id,
        pipelineId: run.pipelineId,
        version: run.version,
        resumedFrom: run.resumedFrom,
        startedBy: run.startedBy,
        startedAt: run.startedAt,
        finishedAt: '2026-12-19T10:01:00.000Z',
        status: cancelledRuns.contains(id) ? 'cancelled' : (failure.isEmpty ? 'succeeded' : 'failed'),
        message: cancelledRuns.contains(id) ? 'the run was cancelled' : failure,
      );
    }());
    return id;
  }

  final Set<int> cancelledRuns = <int>{};

  @override
  Future<void> cancelPipelineRun(int runId) async {
    calls.add('cancelPipelineRun:$runId');
    cancelledRuns.add(runId);
  }

  @override
  Future<List<PipelineRunDto>> pipelineRuns(String pipelineId, {int limit = 50}) async => <PipelineRunDto>[
    for (final r in pipelineRunRows.values.toList().reversed)
      if (r.pipelineId == pipelineId) r,
  ].take(limit).toList();

  @override
  Future<List<ActivityAttemptDto>> pipelineRunAttempts(int runId) async =>
      List<ActivityAttemptDto>.of(pipelineAttemptRows[runId] ?? const <ActivityAttemptDto>[]);

  // ---- Data Preparation -------------------------------------------------------------
  // Recipes are kept as JSON by id. The column check follows a few step kinds
  // so the UI can be driven; the real compiler is tested in the hds-prep crate
  // and through the app in the integration tests.

  final Map<String, String> recipeFiles = <String, String>{};
  int _recipeSeq = 0;

  /// Columns of every source file.
  List<PrepColumnDto> prepSourceColumns = const <PrepColumnDto>[
    PrepColumnDto(name: 'id', dataType: 'BIGINT'),
    PrepColumnDto(name: 'name', dataType: 'VARCHAR'),
    PrepColumnDto(name: 'amount', dataType: 'DOUBLE'),
  ];

  /// Rows every preview returns at most.
  int prepRows = 3;

  /// When set, [prepPreview] waits for it.
  Completer<void>? prepGate;

  /// Step ids the fake engine refuses, with the message.
  final Map<String, String> prepFailures = <String, String>{};

  Map<String, Object?> _decodeRecipe(String json) => jsonDecode(json) as Map<String, Object?>;

  void _needRecipeProject() {
    if (project == null) {
      throw Exception('open or create a project to keep data preparation recipes');
    }
  }

  @override
  Future<List<RecipeSummaryDto>> listRecipes() async {
    _needRecipeProject();
    return <RecipeSummaryDto>[
      for (final json in recipeFiles.values)
        () {
          final r = _decodeRecipe(json);
          return RecipeSummaryDto(
            id: r['id']! as String,
            name: r['name']! as String,
            input: (r['input']! as Map<String, Object?>)['name']! as String,
            steps: (r['steps']! as List<Object?>).length,
            modified: '2026-12-18 10:00',
          );
        }(),
    ];
  }

  /// Sheets of the workbooks [recipeSourceSheets] knows, by path.
  final Map<String, List<String>> recipeSheets = <String, List<String>>{};

  /// What [prepReloadSources] reports for each table source.
  int stagedRows = 42;

  @override
  Future<String> createRecipe(String name, String sourceJson) async {
    _needRecipeProject();
    final source = _decodeRecipe(sourceJson)..['id'] = 'input';
    final table = source['table'] as Map<String, Object?>?;
    calls.add('createRecipe:$name:${table == null ? source['path'] : 'table ${table['name']}'}');
    final id = 'r${++_recipeSeq}';
    final json = jsonEncode(<String, Object?>{
      'format': table == null && (source['sheet'] as String? ?? '').isEmpty ? 1 : 2,
      'id': id,
      'name': name,
      'description': '',
      'input': source,
      'sources': <Object?>[],
      'steps': <Object?>[],
    });
    recipeFiles[id] = json;
    return json;
  }

  @override
  Future<List<String>> recipeSourceSheets(String path) async {
    calls.add('recipeSourceSheets:$path');
    return recipeSheets[path] ?? const <String>[];
  }

  @override
  Future<String> newRecipeSource(String path, {String? sheet}) async {
    calls.add('newRecipeSource:$path${sheet == null ? '' : ':$sheet'}');
    final stem = path.split('/').last.split('.').first;
    final sheets = recipeSheets[path] ?? const <String>[];
    return jsonEncode(<String, Object?>{
      'id': 's${++_recipeSeq}',
      'name': sheets.length > 1 ? '$stem · $sheet' : stem,
      'path': path,
      'format': '',
      'sheet': ?sheet,
    });
  }

  @override
  Future<String> newRecipeTableSource(String connectionId, String database, String? schema, String table) async {
    calls.add('newRecipeTableSource:$connectionId:$database:${schema ?? ''}:$table');
    return jsonEncode(<String, Object?>{
      'id': 's${++_recipeSeq}',
      'name': table,
      'path': '',
      'format': '',
      'table': <String, Object?>{'connection_id': connectionId, 'database': database, 'schema': schema, 'name': table},
    });
  }

  @override
  Future<List<StagedSourceDto>> prepReloadSources(int session, String recipeJson) async {
    calls.add('prepReloadSources:$session');
    final r = _decodeRecipe(recipeJson);
    return <StagedSourceDto>[
      for (final s in <Object?>[r['input'], ...(r['sources'] as List<Object?>? ?? const <Object?>[])].cast<Map<String, Object?>>())
        if (s['table'] != null) StagedSourceDto(name: s['name']! as String, rows: stagedRows, textColumns: const <String>[]),
    ];
  }

  @override
  Future<String> loadRecipe(String id) async {
    _needRecipeProject();
    final json = recipeFiles[id];
    if (json == null) {
      throw Exception('no recipe "$id"');
    }
    return json;
  }

  @override
  Future<void> saveRecipe(String recipeJson) async {
    _needRecipeProject();
    calls.add('saveRecipe');
    recipeFiles[_decodeRecipe(recipeJson)['id']! as String] = recipeJson;
  }

  @override
  Future<void> deleteRecipe(String id) async {
    _needRecipeProject();
    calls.add('deleteRecipe:$id');
    recipeFiles.remove(id);
  }

  @override
  Future<String> importRecipeFile(String path) async {
    calls.add('importRecipeFile:$path');
    return createRecipe('Imported', await newRecipeSource('/data/imported.csv'));
  }

  @override
  Future<void> exportRecipeFile(String recipeJson, String path) async {
    if (existingFiles.contains(path)) {
      throw Exception('$path already exists');
    }
    calls.add('exportRecipeFile:$path');
    existingFiles.add(path);
  }

  static List<String> _strs(Object? v) => <String>[for (final x in v as List<Object?>? ?? const <Object?>[]) '$x'];

  @override
  Future<List<PrepStepStateDto>> prepAnalyze(int session, String recipeJson) async {
    calls.add('prepAnalyze:$session');
    sqlSessions.add(session);
    final r = _decodeRecipe(recipeJson);
    var cols = List<PrepColumnDto>.of(prepSourceColumns);
    final out = <PrepStepStateDto>[PrepStepStateDto(columns: cols, blocked: false)];
    var failed = false;
    for (final raw in r['steps']! as List<Object?>) {
      final s = raw! as Map<String, Object?>;
      if (failed) {
        out.add(const PrepStepStateDto(columns: <PrepColumnDto>[], blocked: true));
        continue;
      }
      if (s['enabled'] == false) {
        out.add(PrepStepStateDto(columns: cols, blocked: false));
        continue;
      }
      final names = <String>{for (final c in cols) c.name};
      final used = <String>[
        if ((s['column'] as String? ?? '').isNotEmpty && s['op'] != 'window') s['column']! as String,
        if (s['op'] != 'unpivot') ..._strs(s['columns']),
      ];
      final missing = used.where((String c) => !names.contains(c)).toList();
      final error = prepFailures[s['id']] ?? (missing.isEmpty ? null : 'Step ${out.length}: there is no column "${missing.first}"');
      if (error != null) {
        failed = true;
        out.add(PrepStepStateDto(columns: const <PrepColumnDto>[], error: error, blocked: false));
        continue;
      }
      PrepColumnDto col(String n) => PrepColumnDto(name: n, dataType: 'VARCHAR');
      cols = switch (s['op']) {
        'select' => <PrepColumnDto>[for (final n in _strs(s['columns'])) cols.firstWhere((PrepColumnDto c) => c.name == n)],
        'remove' => cols.where((PrepColumnDto c) => !_strs(s['columns']).contains(c.name)).toList(),
        'rename' => <PrepColumnDto>[
          for (final c in cols)
            () {
              final to = (s['renames']! as List<Object?>)
                  .cast<Map<String, Object?>>()
                  .where((Map<String, Object?> m) => m['from'] == c.name)
                  .map((Map<String, Object?> m) => m['to']! as String)
                  .firstOrNull;
              return to == null ? c : PrepColumnDto(name: to, dataType: c.dataType);
            }(),
        ],
        'calculated' || 'conditional' || 'window' => <PrepColumnDto>[...cols, col(s['name']! as String)],
        _ => cols,
      };
      out.add(PrepStepStateDto(columns: cols, blocked: false));
    }
    return out;
  }

  @override
  Future<SqlResultDto> prepPreview(int session, String recipeJson, int step, int limit) async {
    calls.add('prepPreview:$step:$limit');
    sqlSessions.add(session);
    await prepGate?.future;
    final states = await prepAnalyze(session, recipeJson);
    calls.removeLast();
    final state = states[step + 1];
    if (state.error != null) {
      throw Exception(state.error);
    }
    final n = prepRows < limit ? prepRows : limit;
    return SqlResultDto(
      result: RowSetDto(
        columns: <ColumnDto>[for (final c in state.columns) ColumnDto(name: c.name, dataType: c.dataType)],
        rows: <List<String?>>[
          for (var i = 0; i < n; i++) <String?>[for (final c in state.columns) '${c.name}$i'],
        ],
      ),
      truncated: prepRows > limit,
      statementsExecuted: 1,
      elapsedMs: 1,
      cancelled: false,
    );
  }

  @override
  Future<int> prepCount(int session, String recipeJson, int step) async {
    calls.add('prepCount:$step');
    return 1234;
  }

  @override
  Future<String> prepSql(String recipeJson, int step) async {
    calls.add('prepSql:$step');
    return 'WITH "src_0" AS (SELECT 1)\nSELECT * FROM "src_0" -- step $step';
  }

  @override
  Future<ExportResultDto> prepRunToFile(
    int session,
    String recipeJson, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) async {
    exportNeutralise.add(neutraliseFormulas);
    calls.add('prepRunToFile:$dest:${format.name}:$overwrite');
    return _export(dest, overwrite, 1234);
  }

  // ---- Source control ----------------------------------------------------------------
  // A small in-memory repository: committed, staged and working copies of
  // text files. Paths ending in `.key` are blocking scanner findings and
  // content with "password" a warning. Merging a branch named `conflicting`
  // stops with a conflict on `models/sales.json`.

  bool gitRepo = false;
  String? gitName;
  String? gitEmail;
  String gitBranch = 'main';
  final Map<String, String> gitHead = <String, String>{};
  final Map<String, String?> gitIndex = <String, String?>{};
  final Map<String, String?> gitWork = <String, String?>{};
  final List<GitCommitDto> gitCommits = <GitCommitDto>[];
  final List<String> gitLocalBranches = <String>['main'];
  final List<GitStashDto> gitStashRows = <GitStashDto>[];
  final List<GitRemoteDto> gitRemoteRows = <GitRemoteDto>[];
  final Set<String> gitConflicts = <String>{};
  bool gitMerging = false;
  int gitAhead = 0;
  int gitBehind = 0;
  int _gitSeq = 0;

  String? _gitIndexOf(String p) => gitIndex.containsKey(p) ? gitIndex[p] : gitHead[p];

  List<GitFileDto> _gitFiles() {
    final paths = <String>{...gitHead.keys, ...gitIndex.keys, ...gitWork.keys, ...gitConflicts}.toList()..sort();
    final out = <GitFileDto>[];
    for (final p in paths) {
      final head = gitHead[p];
      final index = _gitIndexOf(p);
      final work = gitWork.containsKey(p) ? gitWork[p] : index;
      String? kind(String? from, String? to, {bool untracked = false}) {
        if (from == to) {
          return null;
        }
        if (from == null) {
          return untracked ? 'untracked' : 'added';
        }
        return to == null ? 'deleted' : 'modified';
      }

      final staged = kind(head, index);
      final unstaged = kind(index, work, untracked: index == null);
      if (gitConflicts.contains(p)) {
        out.add(GitFileDto(path: p, conflicted: true));
      } else if (staged != null || unstaged != null) {
        out.add(GitFileDto(path: p, staged: staged, unstaged: unstaged, conflicted: false));
      }
    }
    return out;
  }

  void _gitNeedRepo() {
    if (project == null) {
      throw Exception('open or create a project to use source control');
    }
    if (!gitRepo) {
      throw Exception('this project is not under version control yet');
    }
  }

  // ---- warehouses ---------------------------------------------------------------------

  /// In-memory warehouses by name.
  final Map<String, FakeWarehouse> warehouses = <String, FakeWarehouse>{};

  /// When set, [warehouseLoad] waits for it, simulating a long load.
  Completer<void>? warehouseGate;

  FakeWarehouse _wh(String name) {
    final w = warehouses[name];
    if (w == null) {
      throw Exception('warehouse "$name" was not found');
    }
    return w;
  }

  @override
  Future<List<WarehouseInfoDto>> warehouseList() async {
    final names = warehouses.keys.toList()..sort();
    return <WarehouseInfoDto>[
      for (final n in names)
        WarehouseInfoDto(name: n, path: '/data/warehouses/$n', sizeBytes: 12288 + warehouses[n]!.rowCount * 16, modifiedAt: null),
    ];
  }

  @override
  Future<WarehouseInfoDto> warehouseCreate(String name) async {
    calls.add('warehouseCreate:$name');
    if (!RegExp(r'^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$').hasMatch(name)) {
      throw Exception('"$name" is not a valid warehouse name');
    }
    if (warehouses.containsKey(name)) {
      throw Exception('warehouse "$name" already exists');
    }
    warehouses[name] = FakeWarehouse();
    return (await warehouseList()).firstWhere((WarehouseInfoDto w) => w.name == name);
  }

  @override
  Future<String> warehouseRetire(String name) async {
    calls.add('warehouseRetire:$name');
    _wh(name);
    warehouses.remove(name);
    return '/data/warehouses/.deleted/$name-20261219-120000';
  }

  @override
  Future<List<String>> warehouseSchemas(String name) async => List<String>.of(_wh(name).schemas);

  @override
  Future<List<WarehouseObjectDto>> warehouseObjects(String name) async {
    final w = _wh(name);
    final keys = w.objects.keys.toList()..sort();
    return <WarehouseObjectDto>[
      for (final k in keys)
        WarehouseObjectDto(
          schema: w.objects[k]!.schema,
          name: w.objects[k]!.name,
          kind: w.objects[k]!.kind,
          estimatedRows: w.objects[k]!.kind == 'table' ? w.objects[k]!.rows.length : null,
          columnCount: w.objects[k]!.columns.length,
          location: w.objects[k]!.location,
          format: w.objects[k]!.format,
        ),
    ];
  }

  FakeWarehouseObject _obj(String name, String schema, String object) {
    final o = _wh(name).objects['$schema.$object'];
    if (o == null) {
      throw Exception('"$schema"."$object" was not found');
    }
    return o;
  }

  @override
  Future<List<WarehouseColumnDto>> warehouseColumns(String name, String schema, String object) async => <WarehouseColumnDto>[
    for (final c in _obj(name, schema, object).columns) WarehouseColumnDto(name: c, dataType: 'VARCHAR', nullable: true),
  ];

  @override
  Future<WarehousePreviewDto> warehousePreview(String name, String schema, String object, int limit) async {
    final o = _obj(name, schema, object);
    return WarehousePreviewDto(
      result: RowSetDto(
        columns: <ColumnDto>[for (final c in o.columns) ColumnDto(name: c, dataType: 'VARCHAR')],
        rows: o.rows.take(limit).toList(),
      ),
      truncated: o.rows.length > limit,
    );
  }

  @override
  Future<int> warehouseCount(String name, String schema, String object) async => _obj(name, schema, object).rows.length;

  @override
  Future<SqlResultDto> warehouseQuery(String name, String sql, int maxRows) async {
    _wh(name);
    calls.add('warehouseQuery:$name:$sql');
    if (sql.toUpperCase().contains('INSTALL')) {
      throw Exception('installing or loading DuckDB extensions is disabled');
    }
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
  Future<void> warehouseCancel(String name) async => calls.add('warehouseCancel:$name');

  @override
  Future<void> warehouseCreateSchema(String name, String schema) async {
    final w = _wh(name);
    if (w.schemas.contains(schema)) {
      throw Exception('schema "$schema" already exists');
    }
    w.schemas.add(schema);
  }

  @override
  Future<void> warehouseDropSchema(String name, String schema) async {
    calls.add('warehouseDropSchema:$name:$schema');
    _wh(name).schemas.remove(schema);
  }

  @override
  Future<int> warehouseCreateTable(String name, String schema, String table, String sql) async {
    calls.add('warehouseCreateTable:$schema.$table:$sql');
    _wh(name).objects['$schema.$table'] = FakeWarehouseObject(
      schema,
      table,
      'table',
      <String>['x'],
      <List<String?>>[
        <String?>['1'],
      ],
    );
    return 1;
  }

  @override
  Future<void> warehouseCreateView(String name, String schema, String view, String sql) async {
    calls.add('warehouseCreateView:$schema.$view:$sql');
    _wh(name).objects['$schema.$view'] = FakeWarehouseObject(schema, view, 'view', <String>['x'], <List<String?>>[]);
  }

  @override
  Future<String> warehouseDropObject(String name, String schema, String object) async {
    calls.add('warehouseDropObject:$name:$schema.$object');
    final o = _obj(name, schema, object);
    _wh(name).objects.remove('$schema.$object');
    return o.kind;
  }

  @override
  Future<WarehouseObjectDto> warehouseRegisterExternal(
    String name,
    String schema,
    String object, {
    required String location,
    required String format,
    required bool hivePartitioning,
  }) async {
    calls.add('warehouseRegisterExternal:$schema.$object:$location:$format:$hivePartitioning');
    if (location.startsWith('http')) {
      throw Exception('only local files can be used: the warehouse never reads from the network');
    }
    _wh(name).objects['$schema.$object'] = FakeWarehouseObject(
      schema,
      object,
      'external',
      <String>['id'],
      <List<String?>>[
        <String?>['1'],
        <String?>['2'],
      ],
      location: location,
      format: format,
    );
    return (await warehouseObjects(name)).firstWhere((WarehouseObjectDto o) => o.schema == schema && o.name == object);
  }

  /// Rows a fake load reads: a file gives three, a query two.
  List<List<String?>> _sourceRows(String kind) => kind == 'file'
      ? <List<String?>>[
          <String?>['1', '10'],
          <String?>['2', '20'],
          <String?>['3', '30'],
        ]
      : <List<String?>>[
          <String?>['2', '22'],
          <String?>['3', '30'],
        ];

  @override
  Future<WarehouseLoadReportDto> warehouseLoad(String name, WarehouseLoadRequestDto req) async {
    calls.add('warehouseLoad:$name:${req.schema}.${req.table}:${req.sourceKind}:${req.mode}:${req.keys.join(',')}:${req.watermark}');
    await warehouseGate?.future;
    final w = _wh(name);
    final key = '${req.schema}.${req.table}';
    final rows = _sourceRows(req.sourceKind);
    var existing = w.objects[key];
    final created = existing == null;
    if (existing == null) {
      if (!req.createIfMissing) {
        throw Exception('"${req.schema}"."${req.table}" was not found');
      }
      existing = w.objects[key] = FakeWarehouseObject(req.schema, req.table, 'table', <String>['id', 'amount'], <List<String?>>[]);
    }
    var inserted = rows.length;
    var updated = 0;
    var deleted = 0;
    switch (req.mode) {
      case 'replace':
        deleted = existing.rows.length;
        existing.rows
          ..clear()
          ..addAll(rows);
      case 'merge':
        if (req.keys.isEmpty) {
          throw Exception('choose at least one key column');
        }
        for (final r in rows) {
          final i = existing.rows.indexWhere((List<String?> e) => e[0] == r[0]);
          if (i >= 0) {
            existing.rows[i] = r;
            updated++;
            inserted--;
          } else {
            existing.rows.add(r);
          }
        }
      default:
        existing.rows.addAll(rows);
    }
    w.record(key, req.mode, req.sourceKind, inserted, updated, deleted);
    return WarehouseLoadReportDto(
      created: created,
      rowsInserted: inserted,
      rowsUpdated: updated,
      rowsDeleted: deleted,
      watermarkBefore: null,
      watermarkAfter: req.mode == 'incremental' ? '2026-12-03' : null,
      elapsedMs: 5,
    );
  }

  @override
  Future<WarehouseScd2ReportDto> warehouseScd2(String name, WarehouseScd2RequestDto req) async {
    calls.add(
      'warehouseScd2:$name:${req.schema}.${req.table}:${req.keys.join(',')}:${req.tracked.join(',')}:${req.closeMissing}:${req.asOf}',
    );
    final w = _wh(name);
    final key = '${req.schema}.${req.table}';
    final created = !w.objects.containsKey(key);
    final o = w.objects.putIfAbsent(
      key,
      () => FakeWarehouseObject(req.schema, req.table, 'table', <String>[
        'id',
        'city',
        'valid_from',
        'valid_to',
        'is_current',
      ], <List<String?>>[]),
    );
    o.rows.add(<String?>['1', 'Oslo', '2026-01-01 00:00:00', null, 'true']);
    w.record(key, 'scd2', req.sourceKind, 1, 0, 0);
    return WarehouseScd2ReportDto(
      created: created,
      inserted: 1,
      versioned: 0,
      closed: 0,
      unchanged: 0,
      asOf: req.asOf.isEmpty ? '2026-12-19 12:00:00' : '${req.asOf} 00:00:00',
      elapsedMs: 4,
    );
  }

  @override
  Future<List<WarehouseLoadDto>> warehouseHistory(String name, {int limit = 100}) async => _wh(name).history.reversed.take(limit).toList();

  @override
  Future<WarehouseBackupDto> warehouseBackup(String name) async {
    calls.add('warehouseBackup:$name');
    return _wh(name).snapshot(name, beforeRestore: false);
  }

  @override
  Future<List<WarehouseBackupDto>> warehouseBackups(String name) async => _wh(name).backups.reversed.toList();

  @override
  Future<WarehouseBackupDto> warehouseRestore(String name, String backupId) async {
    calls.add('warehouseRestore:$name:$backupId');
    final w = _wh(name);
    final saved = w.saved[backupId];
    if (saved == null) {
      throw Exception('backup "$backupId" was not found');
    }
    final safety = w.snapshot(name, beforeRestore: true);
    w.objects
      ..clear()
      ..addAll(FakeWarehouse.copy(saved));
    return safety;
  }

  @override
  Future<void> warehouseDeleteBackup(String name, String backupId) async {
    calls.add('warehouseDeleteBackup:$name:$backupId');
    final w = _wh(name);
    w.backups.removeWhere((WarehouseBackupDto b) => b.id == backupId);
    w.saved.remove(backupId);
  }

  @override
  Future<WarehouseUsageDto> warehouseUsage(String name) async {
    final w = _wh(name);
    final tables = w.objects.values.where((FakeWarehouseObject o) => o.kind == 'table').toList()
      ..sort((FakeWarehouseObject a, FakeWarehouseObject b) => b.rows.length.compareTo(a.rows.length));
    return WarehouseUsageDto(
      databaseBytes: 12288 + w.rowCount * 16,
      walBytes: 0,
      backupBytes: w.backups.fold<int>(0, (int sum, WarehouseBackupDto b) => sum + b.sizeBytes),
      backupCount: w.backups.length,
      blockSize: 262144,
      usedBlocks: 3,
      freeBlocks: 1,
      tables: <WarehouseTableUsageDto>[
        for (final t in tables)
          WarehouseTableUsageDto(
            schema: t.schema,
            name: t.name,
            estimatedRows: t.rows.length,
            approxBytes: 262144 * (t.rows.isEmpty ? 0 : 1),
          ),
      ],
    );
  }

  @override
  Future<GitStatusDto> gitStatus() async {
    if (project == null) {
      throw Exception('open or create a project to use source control');
    }
    return GitStatusDto(
      isRepository: gitRepo,
      root: project!.path,
      branch: gitRepo ? gitBranch : null,
      headCommit: gitCommits.firstOrNull?.id,
      upstream: gitRemoteRows.isEmpty || gitCommits.isEmpty ? null : 'origin/$gitBranch',
      ahead: gitAhead,
      behind: gitBehind,
      state: gitMerging ? 'merge' : (gitRepo ? 'clean' : 'none'),
      identityName: gitName,
      identityEmail: gitEmail,
      files: gitRepo ? _gitFiles() : const <GitFileDto>[],
      remotes: List<GitRemoteDto>.of(gitRemoteRows),
    );
  }

  @override
  Future<GitStatusDto> gitInit(String branch) async {
    calls.add('gitInit:$branch');
    gitRepo = true;
    gitBranch = branch;
    gitWork['.gitignore'] ??= 'history/\nmetadata.sqlite\n.env\n';
    return gitStatus();
  }

  @override
  Future<void> gitSetIdentity(String name, String email) async {
    calls.add('gitSetIdentity:$name:$email');
    gitName = name;
    gitEmail = email;
  }

  @override
  Future<void> gitStage(List<String> paths) async {
    _gitNeedRepo();
    calls.add('gitStage:${paths.join(',')}');
    for (final p in paths) {
      gitIndex[p] = gitWork.containsKey(p) ? gitWork[p] : _gitIndexOf(p);
    }
  }

  @override
  Future<void> gitStageAll() async =>
      gitStage(_gitFiles().where((GitFileDto f) => f.unstaged != null).map((GitFileDto f) => f.path).toList());

  @override
  Future<void> gitUnstage(List<String> paths) async {
    _gitNeedRepo();
    calls.add('gitUnstage:${paths.join(',')}');
    for (final p in paths) {
      gitIndex.remove(p);
      if (!gitHead.containsKey(p) && !gitWork.containsKey(p)) {
        gitWork[p] = null;
      }
    }
  }

  @override
  Future<void> gitDiscard(List<String> paths) async {
    _gitNeedRepo();
    calls.add('gitDiscard:${paths.join(',')}');
    for (final p in paths) {
      if (_gitIndexOf(p) == null) {
        throw Exception('$p is a new file; discarding never deletes files');
      }
      gitWork.remove(p);
    }
  }

  GitDiffDto _gitTextDiff(String? old, String? now) {
    final a = old == null ? const <String>[] : old.split('\n').where((String l) => l.isNotEmpty).toList();
    final b = now == null ? const <String>[] : now.split('\n').where((String l) => l.isNotEmpty).toList();
    return GitDiffDto(
      kind: 'text',
      hunks: <GitHunkDto>[
        GitHunkDto(
          header: '@@ -1,${a.length} +1,${b.length} @@',
          lines: <GitDiffLineDto>[
            for (final (i, l) in a.indexed) GitDiffLineDto(kind: '-', oldLine: i + 1, text: l),
            for (final (i, l) in b.indexed) GitDiffLineDto(kind: '+', newLine: i + 1, text: l),
          ],
        ),
      ],
      added: b.length,
      removed: a.length,
      cells: const <GitCellDto>[],
      metadataChanged: false,
      oldSize: BigInt.zero,
      newSize: BigInt.zero,
    );
  }

  GitDiffDto _gitDiffOf(String path, String? old, String? now) {
    if (path.endsWith('.ipynb')) {
      return GitDiffDto(
        kind: 'notebook',
        hunks: const <GitHunkDto>[],
        added: 0,
        removed: 0,
        cells: <GitCellDto>[
          const GitCellDto(status: 'unchanged', oldIndex: 0, newIndex: 0, cellType: 'code', hunks: <GitHunkDto>[], outputsChanged: false),
          GitCellDto(
            status: 'modified',
            oldIndex: 1,
            newIndex: 1,
            cellType: 'code',
            hunks: _gitTextDiff(old, now).hunks,
            outputsChanged: true,
          ),
        ],
        metadataChanged: false,
        oldSize: BigInt.zero,
        newSize: BigInt.zero,
      );
    }
    return _gitTextDiff(old, now);
  }

  @override
  Future<GitDiffDto> gitDiff(String path, {required bool staged}) async {
    _gitNeedRepo();
    calls.add('gitDiff:$path:$staged');
    final index = _gitIndexOf(path);
    return staged ? _gitDiffOf(path, gitHead[path], index) : _gitDiffOf(path, index, gitWork.containsKey(path) ? gitWork[path] : index);
  }

  List<GitFindingDto> _gitFindings() => <GitFindingDto>[
    for (final f in _gitFiles().where((GitFileDto f) => f.staged != null && f.staged != 'deleted'))
      if (f.path.endsWith('.key'))
        GitFindingDto(path: f.path, rule: 'private-key-file', message: 'a private key or certificate file', blocking: true)
      else if ((_gitIndexOf(f.path) ?? '').contains('password'))
        GitFindingDto(path: f.path, line: 1, rule: 'assigned-secret', message: 'a value assigned to a name like password', blocking: false),
  ];

  @override
  Future<List<GitFindingDto>> gitScanStaged() async => _gitFindings();

  @override
  Future<GitCommitResultDto> gitCommit(String message, {required bool acceptWarnings}) async {
    _gitNeedRepo();
    calls.add('gitCommit:$message:$acceptWarnings');
    if (gitName == null) {
      throw Exception('set your name and email for commits first');
    }
    if (gitConflicts.isNotEmpty) {
      throw Exception('resolve the conflicts first');
    }
    final findings = _gitFindings();
    if (findings.any((GitFindingDto f) => f.blocking) || (findings.isNotEmpty && !acceptWarnings)) {
      return GitCommitResultDto(findings: findings);
    }
    if (!gitMerging && _gitFiles().every((GitFileDto f) => f.staged == null)) {
      throw Exception('nothing is staged to commit');
    }
    for (final e in gitIndex.entries) {
      if (e.value == null) {
        gitHead.remove(e.key);
      } else {
        gitHead[e.key] = e.value!;
      }
    }
    gitIndex.clear();
    final id = (++_gitSeq).toRadixString(16).padLeft(40, 'a');
    final c = GitCommitDto(
      id: id,
      shortId: id.substring(0, 7),
      summary: message.split('\n').first,
      message: message,
      author: gitName!,
      email: gitEmail!,
      time: '2026-12-19T10:00:00Z',
      parents: <String>[?gitCommits.firstOrNull?.id, if (gitMerging) 'f' * 40],
    );
    gitCommits.insert(0, c);
    gitMerging = false;
    if (gitRemoteRows.isNotEmpty) {
      gitAhead++;
    }
    return GitCommitResultDto(commit: c, findings: const <GitFindingDto>[]);
  }

  @override
  Future<List<GitCommitDto>> gitLog({String? rev, int skip = 0, int limit = 100}) async => gitCommits.skip(skip).take(limit).toList();

  @override
  Future<List<GitChangedFileDto>> gitCommitFiles(String id) async => <GitChangedFileDto>[
    for (final p in gitHead.keys) GitChangedFileDto(path: p, change: 'added'),
  ];

  @override
  Future<GitDiffDto> gitCommitDiff(String id, String path) async => _gitDiffOf(path, null, gitHead[path]);

  @override
  Future<List<GitBranchDto>> gitBranches() async => <GitBranchDto>[
    for (final b in gitLocalBranches)
      GitBranchDto(name: b, remote: false, current: b == gitBranch, commit: 'abc', summary: 'Last commit', time: '2026-12-19T10:00:00Z'),
  ];

  @override
  Future<void> gitCreateBranch(String name, {String? from, bool checkout = true}) async {
    calls.add('gitCreateBranch:$name:$checkout');
    if (gitLocalBranches.contains(name)) {
      throw Exception('a branch named "$name" already exists');
    }
    gitLocalBranches.add(name);
    if (checkout) {
      gitBranch = name;
    }
  }

  @override
  Future<void> gitCheckout(String name) async {
    calls.add('gitCheckout:$name');
    gitBranch = name;
  }

  @override
  Future<void> gitDeleteBranch(String name, {bool force = false}) async {
    calls.add('gitDeleteBranch:$name:$force');
    gitLocalBranches.remove(name);
  }

  @override
  Future<GitMergeDto> gitMerge(String branch) async {
    calls.add('gitMerge:$branch');
    if (branch == 'conflicting') {
      gitMerging = true;
      gitConflicts.add('models/sales.json');
      return const GitMergeDto(outcome: 'conflicts', conflicts: <String>['models/sales.json']);
    }
    return GitMergeDto(outcome: 'fast_forward', commit: gitCommits.firstOrNull?.id, conflicts: const <String>[]);
  }

  @override
  Future<GitConflictDto> gitConflict(String path) async => GitConflictDto(
    path: path,
    ancestor: '{"tables": []}',
    ours: '{"tables": ["customers"]}',
    theirs: '{"tables": ["orders"]}',
    binary: false,
  );

  @override
  Future<void> gitResolve(String path, String how) async {
    calls.add('gitResolve:$path:$how');
    gitConflicts.remove(path);
    gitIndex[path] = how == 'theirs' ? '{"tables": ["orders"]}' : '{"tables": ["customers"]}';
    gitWork[path] = gitIndex[path];
  }

  @override
  Future<void> gitAbortMerge() async {
    calls.add('gitAbortMerge');
    gitMerging = false;
    gitConflicts.clear();
  }

  @override
  Future<List<GitStashDto>> gitStashes() async => List<GitStashDto>.of(gitStashRows);

  @override
  Future<void> gitStashSave(String message, {bool includeUntracked = true}) async {
    calls.add('gitStashSave:$message');
    gitStashRows.insert(0, GitStashDto(index: 0, message: 'On $gitBranch: $message', commit: 'stash${gitStashRows.length}'));
    gitWork.clear();
    gitIndex.clear();
  }

  @override
  Future<void> gitStashApply(int index, {required bool pop}) async {
    calls.add('gitStashApply:$index:$pop');
    if (pop) {
      gitStashRows.removeAt(index);
    }
  }

  @override
  Future<void> gitStashDrop(int index) async {
    calls.add('gitStashDrop:$index');
    gitStashRows.removeAt(index);
  }

  @override
  Future<void> gitAddRemote(String name, String url) async {
    calls.add('gitAddRemote:$name');
    if (url.startsWith('http://')) {
      throw Exception('plain HTTP remotes are not allowed; use an https:// address');
    }
    gitRemoteRows.add(GitRemoteDto(name: name, url: url, local: !url.startsWith('https://'), hasToken: false));
  }

  @override
  Future<void> gitRemoveRemote(String name) async {
    calls.add('gitRemoveRemote:$name');
    gitRemoteRows.removeWhere((GitRemoteDto r) => r.name == name);
  }

  void _gitToken(String url, bool has) {
    for (final (i, r) in gitRemoteRows.indexed) {
      if (r.url == url) {
        gitRemoteRows[i] = GitRemoteDto(name: r.name, url: r.url, local: r.local, hasToken: has);
      }
    }
  }

  @override
  Future<void> gitSetToken(String url, String token, String store) async {
    // The token itself is never recorded.
    calls.add('gitSetToken:$store');
    _gitToken(url, true);
  }

  @override
  Future<void> gitForgetToken(String url) async {
    calls.add('gitForgetToken');
    _gitToken(url, false);
  }

  /// GitHub sign-in: whether it is offered, and the answers polls give in
  /// turn (`pending`, `signed_in`, `denied`, `expired`, or `error:…`).
  bool githubSignIn = true;
  List<String> githubPolls = <String>['pending', 'signed_in'];
  int _githubPoll = 0;

  @override
  bool gitGithubSignInAvailable() => githubSignIn;

  @override
  Future<GithubSignInDto> gitGithubStartSignIn() async {
    calls.add('gitGithubStartSignIn');
    if (network.offlineMode) {
      throw Exception('Git sync is disabled because offline mode is on');
    }
    _githubPoll = 0;
    return const GithubSignInDto(
      userCode: 'WDJB-MJHT',
      verificationUri: 'https://github.com/login/device',
      expiresInSecs: 900,
      intervalSecs: 30,
    );
  }

  @override
  Future<GithubSignInPollDto> gitGithubPollSignIn(String store) async {
    final answer = githubPolls[_githubPoll.clamp(0, githubPolls.length - 1)];
    _githubPoll++;
    calls.add('gitGithubPollSignIn:$store:$answer');
    if (answer.startsWith('error:')) {
      throw Exception(answer.substring(6));
    }
    if (answer == 'signed_in') {
      for (final r in gitRemoteRows.where((GitRemoteDto r) => Uri.tryParse(r.url)?.host == 'github.com').toList()) {
        _gitToken(r.url, true);
      }
    }
    return GithubSignInPollDto(state: answer, intervalSecs: answer == 'pending' ? 30 : 0);
  }

  @override
  Future<void> gitGithubCancelSignIn() async => calls.add('gitGithubCancelSignIn');

  void _gitSync(String remote) {
    final r = gitRemoteRows.firstWhere((GitRemoteDto x) => x.name == remote);
    if (network.offlineMode && !r.local) {
      throw Exception('Git sync is disabled because offline mode is on');
    }
  }

  @override
  Future<String> gitClone(String url, String dest) async {
    calls.add('gitClone:$url:$dest');
    if (network.offlineMode && url.startsWith('https://')) {
      throw Exception('Git sync is disabled because offline mode is on');
    }
    return dest;
  }

  @override
  Future<void> gitFetch(String remote) async {
    calls.add('gitFetch:$remote');
    _gitSync(remote);
  }

  @override
  Future<GitMergeDto> gitPull(String remote) async {
    calls.add('gitPull:$remote');
    _gitSync(remote);
    gitBehind = 0;
    return const GitMergeDto(outcome: 'up_to_date', conflicts: <String>[]);
  }

  @override
  Future<GitPushPreviewDto> gitPushPreview(String remote, String branch) async {
    calls.add('gitPushPreview:$remote:$branch');
    final r = gitRemoteRows.firstWhere((GitRemoteDto x) => x.name == remote);
    return GitPushPreviewDto(
      remote: remote,
      url: r.url,
      branch: branch,
      newBranch: false,
      commits: gitCommits.take(gitAhead).toList(),
      files: <GitChangedFileDto>[for (final p in gitHead.keys) GitChangedFileDto(path: p, change: 'modified')],
      findings: <GitFindingDto>[
        for (final p in gitHead.keys)
          if (gitHead[p]!.contains('password'))
            GitFindingDto(path: p, line: 1, rule: 'assigned-secret', message: 'a value assigned to a name like password', blocking: false),
      ],
      behind: gitBehind,
      blockedOffline: network.offlineMode && !r.local,
    );
  }

  @override
  Future<GitPushResultDto> gitPush(String remote, String branch, {required bool acceptWarnings}) async {
    calls.add('gitPush:$remote:$branch:$acceptWarnings');
    _gitSync(remote);
    gitAhead = 0;
    return const GitPushResultDto(pushed: true, findings: <GitFindingDto>[]);
  }

  // ---- schedules ----------------------------------------------------------------------
  // Triggers by id. Run now records a finished run at once (succeeded unless
  // [schedulerRunFailure] is set) with its occurrence, as the engine would.
  // A cron expression must have five fields; anything else is refused, as an
  // invalid schedule is by the engine.

  bool schedulerRunning = false;
  String? schedulerStartError;
  final Map<String, Map<String, Object?>> triggerRows = <String, Map<String, Object?>>{};

  /// Commits a schedule may be pinned to: what is typed → the full id.
  final Map<String, String> gitCommitIds = <String, String>{};
  final Map<String, List<OccurrenceDto>> triggerHistory = <String, List<OccurrenceDto>>{};
  final List<SchedulerEventDto> schedulerEventRows = <SchedulerEventDto>[];
  String? schedulerRunFailure;
  int _triggerSeq = 0;

  SchedulerStatusDto _schedulerStatus() => SchedulerStatusDto(
    running: schedulerRunning,
    leader: schedulerRunning && !runtimeRunning,
    runsInProgress: 0,
    queued: 0,
    lastTick: schedulerRunning ? '2026-12-20T08:00:00.000Z' : null,
    deferring: schedulerRunning && runtimeRunning,
    localTimezone: 'Europe/Berlin',
  );

  // ---- the background runtime ---------------------------------------------------------
  // Installing sets it to start at login and starts it; while it runs, the
  // app's scheduler defers to it, as the engine's does.

  bool runtimeSupported = true;
  String? runtimeBinary = '/opt/handu/hds-runtime';
  String runtimeMode = 'not_installed';
  bool runtimeRunning = false;
  String? runtimeInstallError;
  final Set<String> unattended = <String>{};

  BackgroundRuntimeDto _runtimeStatus() => BackgroundRuntimeDto(
    supported: runtimeSupported,
    binaryPath: runtimeBinary,
    startMode: runtimeSupported ? runtimeMode : 'unsupported',
    serviceManager: runtimeSupported ? 'systemd user unit' : null,
    serviceInstalled: runtimeMode != 'not_installed',
    serviceOurs: runtimeMode != 'not_installed',
    servicePath: runtimeSupported ? '/home/ana/.config/systemd/user/hds-runtime.service' : null,
    running: runtimeRunning,
    pid: runtimeRunning ? 4242 : null,
    version: runtimeRunning ? '0.1.0-alpha.4' : null,
    startedAt: runtimeRunning ? '2026-12-20T08:00:00.000Z' : null,
    leader: runtimeRunning,
    runsInProgress: 0,
  );

  @override
  Future<BackgroundRuntimeDto> backgroundRuntimeStatus() async => _runtimeStatus();

  // ---- audit log ---------------------------------------------------------------------------

  /// Entries oldest first; tests add to it directly.
  final List<AuditEntryDto> audit = <AuditEntryDto>[];
  int? auditBrokenAt;

  void addAudit(String category, String action, String target, {String outcome = 'ok', String detail = ''}) => audit.add(
    AuditEntryDto(
      id: audit.length + 1,
      occurredAt: '2026-12-20T10:${(audit.length % 60).toString().padLeft(2, '0')}:00.000Z',
      category: category,
      action: action,
      target: target,
      outcome: outcome,
      detail: detail,
      actor: 'app',
    ),
  );

  @override
  Future<List<AuditEntryDto>> auditList({String? category, String? text, int? beforeId, int limit = 200}) async {
    calls.add('auditList:${category ?? ''}:${text ?? ''}:${beforeId ?? ''}');
    final t = text?.toLowerCase() ?? '';
    return audit.reversed
        .where((AuditEntryDto e) => category == null || e.category == category)
        .where((AuditEntryDto e) => t.isEmpty || '${e.action} ${e.target} ${e.detail}'.toLowerCase().contains(t))
        .where((AuditEntryDto e) => beforeId == null || e.id < beforeId)
        .take(limit)
        .toList();
  }

  @override
  Future<AuditVerificationDto> auditVerify() async {
    calls.add('auditVerify');
    return AuditVerificationDto(entries: BigInt.from(audit.length), firstBrokenId: auditBrokenAt);
  }

  @override
  Future<int> auditExport(String dest, {bool overwrite = false}) async {
    calls.add('auditExport:$dest:$overwrite');
    return audit.length;
  }

  // ---- data catalogue --------------------------------------------------------------------

  /// What this computer's catalogue holds, by key.
  final Map<String, CatalogAssetDto> catalog = <String, CatalogAssetDto>{};

  /// Assets the next refresh finds for the first time.
  final List<CatalogAssetDto> catalogPending = <CatalogAssetDto>[];

  /// Assets a connection scan finds, by connection id.
  final Map<String, List<CatalogAssetDto>> catalogConnections = <String, List<CatalogAssetDto>>{};
  final List<CatalogTermDto> terms = <CatalogTermDto>[];
  final List<CatalogSourceDto> catalogSourceList = <CatalogSourceDto>[];

  /// When set, [catalogRefresh] waits for it.
  Completer<void>? catalogRefreshGate;

  void _catalogProject() {
    if (project == null) {
      throw Exception('open or create a project to keep a catalogue');
    }
  }

  CatalogScanDto _scan(List<CatalogAssetDto> found) {
    var added = 0;
    for (final a in found) {
      if (!catalog.containsKey(a.key)) {
        added++;
      }
      catalog[a.key] = a;
    }
    return CatalogScanDto(
      seen: found.length,
      added: added,
      drifted: <String>[
        for (final a in found)
          if (a.openDrift > 0) a.key,
      ],
      missing: <String>[
        for (final a in catalog.values)
          if (a.missingSince != null) a.key,
      ],
      returned: 0,
      errors: const <String>[],
      truncated: const <String>[],
    );
  }

  @override
  Future<CatalogScanDto> catalogRefresh() async {
    calls.add('catalogRefresh');
    _catalogProject();
    await catalogRefreshGate?.future;
    final found = <CatalogAssetDto>[...catalogPending, ...catalog.values.where((CatalogAssetDto a) => a.seenHere && a.source == 'project')];
    catalogPending.clear();
    return _scan(found);
  }

  @override
  Future<CatalogScanDto> catalogScanConnection(String id, {String? database, int maxObjects = 1000}) async {
    calls.add('catalogScan:$id:${database ?? ''}:$maxObjects');
    _catalogProject();
    return _scan(catalogConnections[id] ?? const <CatalogAssetDto>[]);
  }

  bool _matches(CatalogAssetDto a, String query, CatalogFilterDto f) {
    final ann = a.annotation;
    final hay = <String>[
      a.name,
      a.location,
      ann.description,
      ann.owner,
      ...ann.tags,
      for (final c in a.columns) c.name,
    ].join(' ').toLowerCase();
    final words = query.toLowerCase().split(RegExp(r'\s+')).where((String w) => w.isNotEmpty);
    final sensitive = ann.sensitivity.isNotEmpty || ann.columns.any((CatalogColumnNoteDto c) => c.sensitivity.isNotEmpty);
    return words.every(hay.contains) &&
        (f.kinds.isEmpty || f.kinds.contains(a.kind)) &&
        (f.tags.isEmpty || f.tags.every((String t) => ann.tags.any((String x) => x.toLowerCase() == t.toLowerCase()))) &&
        (f.classifications.isEmpty || f.classifications.contains(ann.classification)) &&
        (!f.sensitiveOnly || sensitive) &&
        (!f.driftOnly || a.openDrift > 0) &&
        (!f.hideMissing || a.missingSince == null) &&
        (f.owner == null || ann.owner.toLowerCase() == f.owner!.toLowerCase()) &&
        (f.term == null || ann.terms.contains(f.term) || ann.columns.any((CatalogColumnNoteDto c) => c.terms.contains(f.term)));
  }

  @override
  Future<CatalogSearchDto> catalogSearch(String query, CatalogFilterDto filter, {int limit = 500}) async {
    calls.add('catalogSearch:$query');
    _catalogProject();
    final found = catalog.values.where((CatalogAssetDto a) => _matches(a, query, filter)).toList()
      ..sort((CatalogAssetDto a, CatalogAssetDto b) => a.name.compareTo(b.name));
    final tags = <String, int>{};
    final owners = <String, int>{};
    for (final a in found) {
      for (final t in a.annotation.tags) {
        tags[t] = (tags[t] ?? 0) + 1;
      }
      if (a.annotation.owner.isNotEmpty) {
        owners[a.annotation.owner] = (owners[a.annotation.owner] ?? 0) + 1;
      }
    }
    return CatalogSearchDto(
      hits: <CatalogHitDto>[
        for (final a in found.take(limit))
          CatalogHitDto(
            key: a.key,
            kind: a.kind,
            name: a.name,
            location: a.location,
            matched: query.isEmpty ? const <String>[] : const <String>['name'],
            classification: a.annotation.classification,
            sensitive:
                a.annotation.sensitivity.isNotEmpty || a.annotation.columns.any((CatalogColumnNoteDto c) => c.sensitivity.isNotEmpty),
            tags: a.annotation.tags,
            owner: a.annotation.owner,
            described: a.annotation.description.isNotEmpty || a.sourceDescription.isNotEmpty,
            openDrift: a.openDrift,
            missing: a.missingSince != null,
            seenHere: a.seenHere,
          ),
      ],
      total: found.length,
      tags: <CatalogFacetDto>[for (final e in tags.entries) CatalogFacetDto(value: e.key, count: e.value)],
      owners: <CatalogFacetDto>[for (final e in owners.entries) CatalogFacetDto(value: e.key, count: e.value)],
    );
  }

  @override
  Future<CatalogAssetDto> catalogAsset(String key) async {
    calls.add('catalogAsset:$key');
    _catalogProject();
    final a = catalog[key];
    if (a == null) {
      throw Exception('the catalogue has nothing about $key');
    }
    return a;
  }

  @override
  Future<CatalogAssetDto> catalogSaveAnnotation(String key, CatalogAnnotationDto annotation) async {
    calls.add('catalogSave:$key');
    _catalogProject();
    final a = await catalogAsset(key);
    final unknown = annotation.terms.where((String t) => !terms.any((CatalogTermDto x) => x.id == t));
    if (unknown.isNotEmpty) {
      throw Exception('the glossary has no term "${unknown.first}"');
    }
    final saved = CatalogAnnotationDto(
      description: annotation.description.trim(),
      owner: annotation.owner.trim(),
      classification: annotation.classification,
      tags: annotation.tags,
      sensitivity: annotation.sensitivity,
      terms: annotation.terms,
      retentionDays: annotation.retentionDays,
      retentionNote: annotation.retentionNote,
      updatedAt: '2026-12-20T10:00:00.000Z',
      columns: annotation.columns,
    );
    return catalog[key] = fakeCatalogAsset(
      key: a.key,
      kind: a.kind,
      name: a.name,
      source: a.source,
      location: a.location,
      columns: a.columns,
      annotation: saved,
      drift: a.drift,
      missingSince: a.missingSince,
      seenHere: a.seenHere,
    );
  }

  @override
  Future<CatalogAssetDto> catalogReviewDrift(String key) async {
    calls.add('catalogReview:$key');
    final a = await catalogAsset(key);
    return catalog[key] = fakeCatalogAsset(
      key: a.key,
      kind: a.kind,
      name: a.name,
      source: a.source,
      location: a.location,
      columns: a.columns,
      annotation: a.annotation,
      drift: <CatalogDriftDto>[
        for (final d in a.drift)
          CatalogDriftDto(id: d.id, detectedAt: d.detectedAt, changes: d.changes, reviewedAt: d.reviewedAt ?? '2026-12-20T10:00:00.000Z'),
      ],
      missingSince: a.missingSince,
      seenHere: a.seenHere,
    );
  }

  @override
  Future<CatalogAssetDto> catalogMoveAnnotation(String from, String to) async {
    calls.add('catalogMove:$from>$to');
    final a = await catalogAsset(from);
    final b = await catalogAsset(to);
    catalog[from] = fakeCatalogAsset(
      key: a.key,
      kind: a.kind,
      name: a.name,
      source: a.source,
      location: a.location,
      columns: a.columns,
      missingSince: a.missingSince,
      seenHere: a.seenHere,
    );
    return catalog[to] = fakeCatalogAsset(
      key: b.key,
      kind: b.kind,
      name: b.name,
      source: b.source,
      location: b.location,
      columns: b.columns,
      annotation: a.annotation,
      drift: b.drift,
      missingSince: b.missingSince,
      seenHere: b.seenHere,
    );
  }

  @override
  Future<void> catalogForget(String key) async {
    calls.add('catalogForget:$key');
    final a = await catalogAsset(key);
    if (a.missingSince == null) {
      throw Exception('$key is still there; only a missing asset can be forgotten');
    }
    catalog.remove(key);
  }

  int _usedBy(String id) => catalog.values
      .where(
        (CatalogAssetDto a) =>
            a.annotation.terms.contains(id) || a.annotation.columns.any((CatalogColumnNoteDto c) => c.terms.contains(id)),
      )
      .length;

  CatalogTermDto _termWithUse(CatalogTermDto t) => CatalogTermDto(
    id: t.id,
    name: t.name,
    definition: t.definition,
    synonyms: t.synonyms,
    owner: t.owner,
    updatedAt: t.updatedAt,
    usedBy: _usedBy(t.id),
  );

  @override
  Future<List<CatalogTermDto>> catalogGlossary() async {
    calls.add('catalogGlossary');
    _catalogProject();
    return <CatalogTermDto>[for (final t in terms) _termWithUse(t)]..sort((CatalogTermDto a, CatalogTermDto b) => a.name.compareTo(b.name));
  }

  @override
  Future<CatalogTermDto> catalogSaveTerm(CatalogTermDto term) async {
    calls.add('catalogSaveTerm:${term.id}:${term.name}');
    _catalogProject();
    final name = term.name.trim();
    if (name.isEmpty) {
      throw Exception('a term needs a name');
    }
    if (terms.any((CatalogTermDto t) => t.id != term.id && t.name.toLowerCase() == name.toLowerCase())) {
      throw Exception('the glossary already has a term named "$name"');
    }
    final id = term.id.isEmpty ? name.toLowerCase().replaceAll(RegExp(r'[^a-z0-9]+'), '-') : term.id;
    final saved = CatalogTermDto(
      id: id,
      name: name,
      definition: term.definition.trim(),
      synonyms: term.synonyms,
      owner: term.owner.trim(),
      updatedAt: '2026-12-20T10:00:00.000Z',
      usedBy: 0,
    );
    terms
      ..removeWhere((CatalogTermDto t) => t.id == id)
      ..add(saved);
    return _termWithUse(saved);
  }

  @override
  Future<void> catalogDeleteTerm(String id) async {
    calls.add('catalogDeleteTerm:$id');
    final t = terms.firstWhere((CatalogTermDto t) => t.id == id, orElse: () => throw Exception('the glossary has no term "$id"'));
    final n = _usedBy(id);
    if (n > 0) {
      throw Exception('the term "${t.name}" is still used by $n asset(s); take it off them first');
    }
    terms.remove(t);
  }

  @override
  Future<List<CatalogSourceDto>> catalogSources() async {
    calls.add('catalogSources');
    _catalogProject();
    return catalogSourceList;
  }

  // ---- lineage ------------------------------------------------------------------------------

  /// The project's whole lineage graph (depths are filled in per request).
  final List<LineageNodeDto> lineageNodes = <LineageNodeDto>[];
  final List<LineageEdgeDto> lineageEdges = <LineageEdgeDto>[];
  final List<LineageColumnDto> lineageColumns = <LineageColumnDto>[];
  final List<String> lineageNotes = <String>[];

  /// What people declared, by key; shown as declared edges.
  final Map<String, LineageDeclaredDto> lineageDeclarations = <String, LineageDeclaredDto>{};

  /// How many times the graph was built (a request with `rebuild`).
  int lineageBuilds = 0;

  /// When set, [lineageGraph] waits for it.
  Completer<void>? lineageGate;

  List<LineageEdgeDto> _allLineageEdges() {
    final out = <LineageEdgeDto>[...lineageEdges];
    void add(String from, String to) {
      final i = out.indexWhere((LineageEdgeDto e) => e.from == from && e.to == to);
      const via = LineageViaDto(evidence: 'declared', text: 'declared in the catalogue');
      if (i < 0) {
        out.add(LineageEdgeDto(from: from, to: to, evidence: 'declared', via: const <LineageViaDto>[via]));
      } else if (!out[i].via.contains(via)) {
        final e = out[i];
        out[i] = LineageEdgeDto(
          from: e.from,
          to: e.to,
          evidence: e.evidence == 'observed' ? 'observed' : 'declared',
          via: <LineageViaDto>[...e.via, via],
          observedAt: e.observedAt,
        );
      }
    }

    for (final d in lineageDeclarations.values) {
      for (final u in d.upstream) {
        add(u, d.key);
      }
      for (final w in d.downstream) {
        add(d.key, w);
      }
    }
    return out;
  }

  LineageNodeDto _lineageNode(String key) {
    final known = lineageNodes.where((LineageNodeDto n) => n.key == key).firstOrNull;
    if (known != null) {
      return known;
    }
    final a = catalog[key];
    return fakeLineageNode(key, a?.kind ?? key.split(':').first, a?.name ?? key.split('/').last, catalogued: a != null);
  }

  @override
  Future<LineageGraphDto> lineageGraph(String focus, {int up = 2, int down = 2, bool rebuild = false}) async {
    calls.add('lineageGraph:$focus:$up:$down:$rebuild');
    if (project == null) {
      throw Exception('open or create a project to see its lineage');
    }
    await lineageGate?.future;
    if (rebuild) {
      lineageBuilds++;
    }
    final edges = _allLineageEdges();
    final keys = <String>{
      for (final n in lineageNodes) n.key,
      for (final e in edges) ...<String>[e.from, e.to],
    };
    if (!keys.contains(focus)) {
      throw Exception('nothing is known about where this comes from or goes; it has no lineage yet');
    }
    final depth = <String, int>{focus: 0};
    final queue = <(String, int)>[(focus, 0)];
    while (queue.isNotEmpty) {
      final (k, d) = queue.removeAt(0);
      if (d <= 0 && -d < up) {
        for (final e in edges.where((LineageEdgeDto e) => e.to == k && !depth.containsKey(e.from))) {
          depth[e.from] = d - 1;
          queue.add((e.from, d - 1));
        }
      }
      if (d >= 0 && d < down) {
        for (final e in edges.where((LineageEdgeDto e) => e.from == k && !depth.containsKey(e.to))) {
          depth[e.to] = d + 1;
          queue.add((e.to, d + 1));
        }
      }
    }
    final nodes = <LineageNodeDto>[
      for (final MapEntry<String, int>(:key, :value) in depth.entries)
        () {
          final n = _lineageNode(key);
          return LineageNodeDto(
            key: n.key,
            kind: n.kind,
            name: n.name,
            location: n.location,
            process: n.process,
            catalogued: n.catalogued,
            missing: n.missing,
            columns: n.columns,
            notes: n.notes,
            depth: value,
            moreUpstream: edges.any((LineageEdgeDto e) => e.to == key && !depth.containsKey(e.from)),
            moreDownstream: edges.any((LineageEdgeDto e) => e.from == key && !depth.containsKey(e.to)),
          );
        }(),
    ];
    return LineageGraphDto(
      focus: focus,
      nodes: nodes,
      edges: <LineageEdgeDto>[...edges.where((LineageEdgeDto e) => depth.containsKey(e.from) && depth.containsKey(e.to))],
      columns: <LineageColumnDto>[...lineageColumns.where((LineageColumnDto c) => depth.containsKey(c.from) && depth.containsKey(c.to))],
      truncated: false,
      notes: lineageNotes,
      builtAt: '2026-12-20T10:00:00.000Z',
    );
  }

  @override
  Future<LineageDeclaredDto> lineageDeclared(String key) async {
    calls.add('lineageDeclared:$key');
    return lineageDeclarations[key] ?? LineageDeclaredDto(key: key, upstream: const <String>[], downstream: const <String>[]);
  }

  @override
  Future<LineageDeclaredDto> lineageDeclare(String key, List<String> upstream, List<String> downstream) async {
    calls.add('lineageDeclare:$key:${upstream.join(',')}>${downstream.join(',')}');
    for (final k in <String>[...upstream, ...downstream]) {
      if (!k.contains(':')) {
        throw Exception('"$k" is not a catalogue key');
      }
      if (k == key) {
        throw Exception('an asset cannot come from or feed itself');
      }
    }
    final d = LineageDeclaredDto(key: key, upstream: <String>[...upstream]..sort(), downstream: <String>[...downstream]..sort());
    if (d.upstream.isEmpty && d.downstream.isEmpty) {
      lineageDeclarations.remove(key);
    } else {
      lineageDeclarations[key] = d;
    }
    return d;
  }

  // ---- data quality -------------------------------------------------------------------------

  /// Rules by id, in the order saved.
  final Map<String, QualityRuleDto> qualityRuleMap = <String, QualityRuleDto>{};

  /// What a rule's check finds, by rule id; a rule not listed passes 10 of 10.
  final Map<String, FakeQualityOutcome> qualityOutcomes = <String, FakeQualityOutcome>{};

  /// Every recorded result, oldest first, with the rule's fingerprint when it ran.
  final List<(QualityResultDto, String)> qualityResults = <(QualityResultDto, String)>[];

  /// Approved custom SQL by rule id.
  final Map<String, String> qualityApprovedSql = <String, String>{};

  /// The SQL or Python a rule runs only once approved, as the engine's `custom_code`.
  String? _qualityCustom(QualityRuleDto r) => switch (r.kind) {
    'custom_sql' => r.sql,
    'custom_python' => r.code,
    _ => null,
  };
  int qualityRunCount = 0;

  /// When set, [qualityRun] waits for it before checking.
  Completer<void>? qualityGate;
  bool _qualityCancel = false;
  bool _qualityRunning = false;
  int _qualityClock = 0;

  String _qualityNow() {
    _qualityClock++;
    final s = _qualityClock.toString().padLeft(2, '0');
    return '2026-12-20T10:00:$s.000Z';
  }

  void _qualityProject() {
    if (project == null) {
      throw Exception('open or create a project to keep data-quality rules');
    }
  }

  static String qualityFingerprint(QualityRuleDto r) => <Object?>[
    r.asset,
    r.kind,
    r.column,
    r.columns.join(','),
    r.valueType,
    r.min,
    r.max,
    r.values.join(','),
    r.pattern,
    r.refAsset,
    r.refColumns.join(','),
    r.maxAgeHours,
    r.expectedColumns.map((QualityExpectedColumnDto c) => '${c.name}:${c.dataType}').join(','),
    r.allowExtra,
    r.tolerancePercent,
    r.sql,
    r.severity,
    r.maxFailed,
    r.maxFailedPercent,
  ].join('|');

  QualityRuleDto _qualityView(QualityRuleDto r, {String? id, String? updatedAt}) {
    final fp = qualityFingerprint(r);
    final last = qualityResults.reversed
        .where(((QualityResultDto, String) x) => x.$1.ruleId == (id ?? r.id) && x.$2 == fp)
        .map(((QualityResultDto, String) x) => x.$1)
        .firstOrNull;
    return QualityRuleDto(
      id: id ?? r.id,
      asset: r.asset,
      name: r.name.trim(),
      description: r.description,
      kind: r.kind,
      unreadable: r.unreadable,
      column: r.column,
      columns: r.columns,
      valueType: r.valueType,
      min: r.min,
      max: r.max,
      values: r.values,
      pattern: r.pattern,
      refAsset: r.refAsset,
      refColumns: r.refColumns,
      maxAgeHours: r.maxAgeHours,
      expectedColumns: r.expectedColumns,
      allowExtra: r.allowExtra,
      tolerancePercent: r.tolerancePercent,
      sql: r.sql,
      code: r.code,
      severity: r.severity,
      maxFailed: r.maxFailed,
      maxFailedPercent: r.maxFailedPercent,
      enabled: r.enabled,
      updatedAt: updatedAt ?? r.updatedAt,
      approved: _qualityCustom(r) != null && qualityApprovedSql[id ?? r.id] == _qualityCustom(r),
      last: last,
    );
  }

  @override
  Future<List<QualityRuleDto>> qualityRules({String? asset}) async {
    calls.add('qualityRules:${asset ?? '*'}');
    _qualityProject();
    final out = qualityRuleMap.values.where((QualityRuleDto r) => asset == null || r.asset == asset).map(_qualityView).toList()
      ..sort((QualityRuleDto a, QualityRuleDto b) {
        final c = a.asset.compareTo(b.asset);
        return c != 0 ? c : a.name.toLowerCase().compareTo(b.name.toLowerCase());
      });
    return out;
  }

  @override
  Future<QualityRuleDto> qualitySaveRule(QualityRuleDto rule) async {
    calls.add('qualitySaveRule:${rule.id.isEmpty ? 'new' : rule.id}:${rule.kind}');
    _qualityProject();
    if (rule.name.trim().isEmpty) {
      throw Exception('give the rule a name');
    }
    const columnKinds = <String>{'not_null', 'type', 'range', 'allowed_values', 'pattern', 'freshness'};
    if (columnKinds.contains(rule.kind) && rule.column.trim().isEmpty) {
      throw Exception('choose the column');
    }
    if (rule.kind == 'custom_python') {
      if (!rule.asset.startsWith('warehouse:')) {
        throw Exception('Python rules check warehouse tables only');
      }
      if (!rule.code.contains('def check(')) {
        throw Exception('the Python code must define check(df), which returns the rows that break the rule');
      }
    }
    if (rule.kind == 'custom_sql') {
      final head = rule.sql.trim().toLowerCase();
      if (!head.startsWith('select') && !head.startsWith('with')) {
        throw Exception('only a query that reads (SELECT or WITH … SELECT) can be run');
      }
    }
    var id = rule.id;
    if (id.isEmpty) {
      final base = rule.name.trim().toLowerCase().replaceAll(RegExp('[^a-z0-9]+'), '-').replaceAll(RegExp(r'^-|-$'), '');
      id = base.isEmpty ? 'rule' : base;
      var n = 2;
      while (qualityRuleMap.containsKey(id)) {
        id = '$base-${n++}';
      }
    } else if (!qualityRuleMap.containsKey(id)) {
      throw Exception('there is no rule "$id"');
    }
    final saved = _qualityView(rule, id: id, updatedAt: _qualityNow());
    qualityRuleMap[id] = saved;
    final custom = _qualityCustom(rule);
    if (custom != null) {
      qualityApprovedSql[id] = custom;
    }
    return _qualityView(saved);
  }

  @override
  Future<void> qualityDeleteRule(String id) async {
    calls.add('qualityDeleteRule:$id');
    _qualityProject();
    if (qualityRuleMap.remove(id) == null) {
      throw Exception('there is no rule "$id"');
    }
    qualityResults.removeWhere(((QualityResultDto, String) x) => x.$1.ruleId == id);
    qualityApprovedSql.remove(id);
  }

  @override
  Future<QualityRuleDto> qualitySetEnabled(String id, bool enabled) async {
    calls.add('qualitySetEnabled:$id:$enabled');
    _qualityProject();
    final r = qualityRuleMap[id];
    if (r == null) {
      throw Exception('there is no rule "$id"');
    }
    final updated = _qualityView(r, updatedAt: _qualityNow());
    qualityRuleMap[id] = QualityRuleDto(
      id: updated.id,
      asset: updated.asset,
      name: updated.name,
      description: updated.description,
      kind: updated.kind,
      unreadable: updated.unreadable,
      column: updated.column,
      columns: updated.columns,
      valueType: updated.valueType,
      min: updated.min,
      max: updated.max,
      values: updated.values,
      pattern: updated.pattern,
      refAsset: updated.refAsset,
      refColumns: updated.refColumns,
      maxAgeHours: updated.maxAgeHours,
      expectedColumns: updated.expectedColumns,
      allowExtra: updated.allowExtra,
      tolerancePercent: updated.tolerancePercent,
      sql: updated.sql,
      code: updated.code,
      severity: updated.severity,
      maxFailed: updated.maxFailed,
      maxFailedPercent: updated.maxFailedPercent,
      enabled: enabled,
      updatedAt: updated.updatedAt,
      approved: false,
    );
    return _qualityView(qualityRuleMap[id]!);
  }

  @override
  Future<QualityRuleDto> qualityApprove(QualityRuleDto reviewed) async {
    final id = reviewed.id;
    calls.add('qualityApprove:$id');
    final r = qualityRuleMap[id];
    if (r == null) {
      throw Exception('there is no rule "$id"');
    }
    final custom = _qualityCustom(r);
    if (custom == null) {
      throw Exception('only custom SQL and Python rules need approving');
    }
    if (r.kind != reviewed.kind || r.asset != reviewed.asset || custom != _qualityCustom(reviewed)) {
      throw Exception('the rule changed in the project since it was shown: read it again and review it before approving it');
    }
    qualityApprovedSql[id] = custom;
    return _qualityView(r);
  }

  @override
  Future<QualityRunDto> qualityRun({String? asset, List<String> ruleIds = const <String>[]}) async {
    calls.add('qualityRun:${asset ?? '*'}:${ruleIds.join(',')}');
    _qualityProject();
    if (_qualityRunning) {
      throw Exception('checks are already running; wait for them or stop them');
    }
    final rules = qualityRuleMap.values
        .where((QualityRuleDto r) => asset == null || r.asset == asset)
        .where((QualityRuleDto r) => ruleIds.isEmpty || ruleIds.contains(r.id))
        .toList();
    if (rules.isEmpty) {
      throw Exception('there are no rules to check');
    }
    if (!rules.any((QualityRuleDto r) => r.enabled)) {
      throw Exception('every rule here is turned off');
    }
    _qualityRunning = true;
    _qualityCancel = false;
    try {
      await qualityGate?.future;
      final started = _qualityNow();
      final runId = ++qualityRunCount;
      final results = <QualityRunResultDto>[];
      var cancelled = false;
      for (final r in rules.where((QualityRuleDto r) => r.enabled)) {
        if (_qualityCancel) {
          cancelled = true;
          break;
        }
        final approved = _qualityCustom(r) == null || qualityApprovedSql[r.id] == _qualityCustom(r);
        final o = approved
            ? (qualityOutcomes[r.id] ?? const FakeQualityOutcome(status: 'passed', checked: 10, failed: 0))
            : const FakeQualityOutcome(
                status: 'skipped',
                message: "this rule's SQL has not been approved on this computer; review and approve it to run it",
              );
        final status = o.status == 'failed' && r.severity == 'warning' ? 'warning' : o.status;
        final result = QualityResultDto(
          runId: runId,
          ruleId: r.id,
          asset: r.asset,
          kind: r.kind,
          severity: r.severity,
          status: status,
          checked: o.checked,
          failed: o.failed,
          observed: o.observed,
          message: o.message,
          at: _qualityNow(),
          durationMs: 3,
        );
        qualityResults.add((result, qualityFingerprint(r)));
        results.add(QualityRunResultDto(ruleName: r.name, result: result, sample: o.sample));
      }
      return QualityRunDto(runId: runId, startedAt: started, finishedAt: _qualityNow(), cancelled: cancelled, results: results);
    } finally {
      _qualityRunning = false;
    }
  }

  @override
  Future<void> qualityCancel() async {
    calls.add('qualityCancel');
    if (_qualityRunning) {
      _qualityCancel = true;
    }
  }

  @override
  Future<List<QualityScorecardDto>> qualityScorecards() async {
    calls.add('qualityScorecards');
    _qualityProject();
    final byAsset = <String, List<QualityRuleDto>>{};
    for (final r in qualityRuleMap.values.where((QualityRuleDto r) => r.enabled)) {
      byAsset.putIfAbsent(r.asset, () => <QualityRuleDto>[]).add(_qualityView(r));
    }
    final keys = byAsset.keys.toList()..sort();
    return keys.map((String k) {
      final rules = byAsset[k]!;
      int count(String s) => rules.where((QualityRuleDto r) => r.last?.status == s).length;
      final passed = count('passed'), warnings = count('warning'), failed = count('failed');
      final checked = passed + warnings + failed;
      final times = rules.map((QualityRuleDto r) => r.last?.at).whereType<String>().toList()..sort();
      final name = k.split('/').last;
      return QualityScorecardDto(
        asset: k,
        name: name,
        rules: rules.length,
        passed: passed,
        warnings: warnings,
        failed: failed,
        errors: count('error'),
        skipped: count('skipped'),
        notRun: rules.where((QualityRuleDto r) => r.last == null).length,
        score: checked == 0 ? null : passed * 100.0 / checked,
        lastRunAt: times.isEmpty ? null : times.last,
      );
    }).toList();
  }

  @override
  Future<List<QualityTrendPointDto>> qualityTrend({String? asset, int limit = 30}) async {
    calls.add('qualityTrend:${asset ?? '*'}');
    _qualityProject();
    final runs = <int, List<QualityResultDto>>{};
    for (final (r, _) in qualityResults) {
      if (asset == null || r.asset == asset) {
        runs.putIfAbsent(r.runId, () => <QualityResultDto>[]).add(r);
      }
    }
    final ids = runs.keys.toList()..sort();
    final points = ids.map((int id) {
      final rs = runs[id]!;
      int count(String s) => rs.where((QualityResultDto r) => r.status == s).length;
      return QualityTrendPointDto(
        runId: id,
        at: rs.last.at,
        passed: count('passed'),
        warnings: count('warning'),
        failed: count('failed'),
        errors: count('error'),
      );
    }).toList();
    return points.length > limit ? points.sublist(points.length - limit) : points;
  }

  @override
  Future<List<QualityResultDto>> qualityHistory(String ruleId, {int limit = 20}) async {
    calls.add('qualityHistory:$ruleId');
    _qualityProject();
    return qualityResults.reversed
        .where(((QualityResultDto, String) x) => x.$1.ruleId == ruleId)
        .map(((QualityResultDto, String) x) => x.$1)
        .take(limit)
        .toList();
  }

  @override
  Future<BackgroundRuntimeDto> installBackgroundRuntime() async {
    if (runtimeInstallError != null) {
      throw StateError(runtimeInstallError!);
    }
    if (!runtimeSupported || runtimeBinary == null) {
      throw StateError('starting the background runtime with the system is not available on this platform yet');
    }
    runtimeMode = 'at_login';
    runtimeRunning = true;
    return _runtimeStatus();
  }

  @override
  Future<BackgroundRuntimeDto> removeBackgroundRuntime() async {
    runtimeMode = 'not_installed';
    runtimeRunning = false;
    return _runtimeStatus();
  }

  @override
  Future<BackgroundRuntimeDto> stopBackgroundRuntime() async {
    runtimeRunning = false;
    return _runtimeStatus();
  }

  @override
  Future<List<String>> unattendedConnections() async => unattended.toList()..sort();

  @override
  Future<void> setUnattendedConnection(String id, bool allowed) async {
    if (!profiles.containsKey(id)) {
      throw StateError('no connection $id');
    }
    if (allowed) {
      unattended.add(id);
    } else {
      unattended.remove(id);
    }
  }

  String? _scheduleProblem(String json) {
    final Object? d;
    try {
      d = jsonDecode(json);
    } on FormatException catch (e) {
      return 'the schedule is not valid: ${e.message}';
    }
    final s = d is Map<String, Object?> ? d['schedule'] : null;
    if (s is! Map<String, Object?>) {
      return 'the schedule is not valid: missing field `schedule`';
    }
    if (s['type'] == 'cron' && (s['expression']! as String).trim().split(RegExp(r'\s+')).length != 5) {
      return 'cron expression "${s['expression']}" is not valid';
    }
    if (s['type'] == 'file_arrival' && !(s['folder']! as String).startsWith('/')) {
      return 'choose the folder to watch by its full path';
    }
    if (s['type'] == 'quality_result' && !_qualityAssetOk(s['asset'] as String? ?? '')) {
      return 'data-quality triggers watch warehouse or connection tables';
    }
    if (s['type'] == 'sql_condition' && !RegExp(r'^\s*(select|with)\b', caseSensitive: false).hasMatch(s['sql'] as String? ?? '')) {
      return "the condition's query is refused: only one statement that reads can run";
    }
    return null;
  }

  @override
  Future<SchedulerStatusDto> schedulerStart() async {
    calls.add('schedulerStart');
    if (schedulerStartError != null) {
      throw Exception(schedulerStartError);
    }
    schedulerRunning = true;
    return _schedulerStatus();
  }

  @override
  Future<void> schedulerStop() async {
    calls.add('schedulerStop');
    schedulerRunning = false;
  }

  @override
  Future<SchedulerStatusDto> schedulerStatus() async => _schedulerStatus();

  @override
  Future<List<TriggerDto>> schedulerTriggers() async => <TriggerDto>[
    for (final MapEntry(key: id, value: t) in triggerRows.entries)
      TriggerDto(
        id: id,
        name: t['name']! as String,
        definitionJson: t['definition']! as String,
        enabled: t['enabled']! as bool,
        createdAt: '2026-12-20T08:00:00.000Z',
        pipelineId: t['pipeline'] as String?,
        pipelineVersion: t['version'] as int?,
        sourceCommit: (t['commit'] as String?) ?? '',
        projectPath: t['project'] as String?,
        maxConcurrent: t['max']! as int,
        nextRun: t['enabled']! as bool && !_isEventDefinition(t['definition']! as String) ? '2026-12-21T08:00:00.000Z' : null,
        last: triggerHistory[id]?.firstOrNull,
        runsInProgress: 0,
        problem: triggerProblems[id],
      ),
  ];

  @override
  Future<String> schedulerSaveTrigger({
    String? id,
    required String name,
    required String definitionJson,
    required bool enabled,
    required String pipelineId,
    int maxConcurrent = 1,
    String sourceCommit = '',
  }) async {
    if (project == null) {
      throw Exception('open the project the pipeline belongs to');
    }
    if (_unapproved(pipelineId).isNotEmpty) {
      throw Exception('approve what the pipeline does before scheduling it');
    }
    String commit = '';
    if (sourceCommit.isNotEmpty) {
      commit = gitCommitIds[sourceCommit] ?? (throw Exception('no commit $sourceCommit in this project'));
    }
    if (!pipelineFiles.containsKey(pipelineId)) {
      throw Exception('pipeline $pipelineId could not be read');
    }
    final problem = _scheduleProblem(definitionJson);
    if (problem != null) {
      throw Exception(problem);
    }
    final schedule = (jsonDecode(definitionJson) as Map<String, Object?>)['schedule']! as Map<String, Object?>;
    if (schedule['type'] == 'pipeline_finished' && schedule['pipeline_id'] == pipelineId) {
      throw Exception('a pipeline cannot be started by its own runs finishing; choose another pipeline to wait for');
    }
    if (name.trim().isEmpty) {
      throw Exception('give the trigger a name');
    }
    final tid = id ?? 't${++_triggerSeq}';
    final before = triggerRows[tid];
    final version = before == null
        ? 1
        : (before['pipelineJson'] == pipelineFiles[pipelineId] ? before['version']! as int : (before['version']! as int) + 1);
    calls.add('schedulerSaveTrigger:$tid:$name:$pipelineId:$maxConcurrent:$enabled');
    triggerRows[tid] = <String, Object?>{
      'name': name.trim(),
      'definition': definitionJson,
      'enabled': enabled,
      'pipeline': pipelineId,
      'pipelineJson': pipelineFiles[pipelineId],
      'version': version,
      'project': project!.path,
      'max': maxConcurrent,
      'commit': commit,
    };
    return tid;
  }

  /// Why an event trigger cannot detect its events (a folder it cannot
  /// watch, quality results it cannot read), by trigger id.
  final Map<String, String> triggerProblems = <String, String>{};

  bool _isEventDefinition(String json) {
    final type = ((jsonDecode(json) as Map<String, Object?>)['schedule'] as Map<String, Object?>?)?['type'];
    return type == 'app_start' ||
        type == 'pipeline_finished' ||
        type == 'file_arrival' ||
        type == 'quality_result' ||
        type == 'sql_condition' ||
        type == 'custom_event' ||
        type == 'login' ||
        type == 'resume';
  }

  Map<String, Object?> _trigger(String id) => triggerRows[id] ?? (throw Exception('no trigger "$id"'));

  @override
  Future<void> schedulerSetEnabled(String id, bool enabled) async {
    _trigger(id)['enabled'] = enabled;
    calls.add('schedulerSetEnabled:$id:$enabled');
  }

  @override
  Future<void> schedulerDeleteTrigger(String id) async {
    _trigger(id);
    triggerRows.remove(id);
    calls.add('schedulerDeleteTrigger:$id');
    schedulerEventRows.insert(
      0,
      SchedulerEventDto(
        triggerId: id,
        at: '2026-12-20T08:05:00.000Z',
        kind: 'removed',
        detail: 'the trigger was removed; 0 queued run(s) cancelled',
      ),
    );
  }

  /// Custom events raised, by name.
  final List<String> raisedEvents = <String>[];

  @override
  Future<int> schedulerRaiseEvent(String name) async {
    if (!RegExp(r'^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$').hasMatch(name)) {
      throw Exception('name the event with 1 to 64 letters, digits, _, . or -, starting with a letter or digit');
    }
    raisedEvents.add(name);
    calls.add('schedulerRaiseEvent:$name');
    schedulerEventRows.insert(
      0,
      SchedulerEventDto(triggerId: null, at: '2026-12-20T08:06:00.000Z', kind: 'custom_event', detail: '$name raised from the app'),
    );
    return raisedEvents.length;
  }

  @override
  Future<int> schedulerRunNow(String id) async {
    final t = _trigger(id);
    final run = ++_runSeq;
    final failed = schedulerRunFailure != null;
    calls.add('schedulerRunNow:$id');
    pipelineRunRows[run] = PipelineRunDto(
      id: run,
      pipelineId: t['pipeline']! as String,
      version: t['version']! as int,
      startedBy: 'run now: ${t['name']}',
      startedAt: '2026-12-20T08:10:00.000Z',
      finishedAt: '2026-12-20T08:10:05.000Z',
      status: failed ? 'failed' : 'succeeded',
      message: schedulerRunFailure ?? '',
    );
    final seq = (triggerHistory[id]?.length ?? 0) + 1;
    triggerHistory
        .putIfAbsent(id, () => <OccurrenceDto>[])
        .insert(
          0,
          OccurrenceDto(
            key: 'manual:2026-12-20T08:10:00.000Z:$seq',
            scheduledFor: '2026-12-20T08:10:00.000Z',
            detectedAt: '2026-12-20T08:10:00.000Z',
            decision: 'run',
            reason: 'run now, by you',
            requestState: failed ? 'failed' : 'succeeded',
            runId: run,
            runStatus: failed ? 'failed' : 'succeeded',
            runMessage: schedulerRunFailure ?? '',
            runStartedAt: '2026-12-20T08:10:00.000Z',
            runFinishedAt: '2026-12-20T08:10:05.000Z',
          ),
        );
    return seq;
  }

  @override
  Future<int> schedulerCancelRuns(String id) async {
    calls.add('schedulerCancelRuns:$id');
    return 0;
  }

  @override
  Future<List<OccurrenceDto>> schedulerHistory(String id, {int limit = 100}) async =>
      (triggerHistory[id] ?? const <OccurrenceDto>[]).take(limit).toList();

  @override
  Future<List<SchedulerEventDto>> schedulerEvents({String? triggerId, int limit = 100}) async =>
      schedulerEventRows.where((SchedulerEventDto e) => triggerId == null || e.triggerId == triggerId).take(limit).toList();

  @override
  Future<List<PreviewDto>> schedulerPreview(String definitionJson, {int count = 5}) async {
    final problem = _scheduleProblem(definitionJson);
    if (problem != null) {
      throw Exception(problem);
    }
    // Like the engine: an occurrence (all at 08:00 UTC here) inside a UTC
    // maintenance window is marked held or skipped.
    final windows = ((jsonDecode(definitionJson) as Map<String, Object?>)['maintenance'] as List<Object?>? ?? const <Object?>[])
        .cast<Map<String, Object?>>();
    String? note() {
      for (final w in windows) {
        final start = w['start']! as String;
        final end = w['end']! as String;
        final inside = start.compareTo(end) < 0
            ? start.compareTo('08:00') <= 0 && '08:00'.compareTo(end) < 0
            : start.compareTo('08:00') <= 0 || '08:00'.compareTo(end) < 0;
        if (inside) {
          final label = w['name'] == null ? 'the maintenance window $start–$end' : 'the maintenance window "${w['name']}"';
          return w['action'] == 'skip' ? 'skipped: due in $label' : 'held by $label until $end';
        }
      }
      return null;
    }

    return <PreviewDto>[for (var i = 0; i < count; i++) PreviewDto(at: '2026-12-2${1 + i}T08:00:00.000Z', maintenance: note())];
  }

  /// What [schedulerCalendar] returns; null throws "the scheduler is not running".
  List<CalendarEntryDto>? calendarEntries = <CalendarEntryDto>[];

  @override
  Future<List<CalendarEntryDto>> schedulerCalendar({int days = 7}) async {
    calls.add('schedulerCalendar:$days');
    final list = calendarEntries;
    if (list == null) {
      throw Exception('the scheduler is not running');
    }
    return list;
  }

  @override
  Future<List<String>> schedulerTimezones() async => const <String>['America/New_York', 'Europe/Berlin', 'UTC'];

  // ---- notebooks ----------------------------------------------------------------------

  /// The base Python as the engine reports it.
  PythonStatusDto python = const PythonStatusDto(
    source: 'configured',
    executable: '/opt/python/bin/python3',
    version: '3.12.3',
    ipykernel: '7.4.0',
    pyarrow: '26.0.1',
    pandas: '3.1.2',
    limitsEnforced: true,
    networkBlocked: false,
    networkBlockSetting: false,
    networkBlockAvailable: true,
  );

  /// Environments by name, with their packages.
  final Map<String, List<PythonPackageDto>> pythonEnvsByName = <String, List<PythonPackageDto>>{};

  /// Notebooks by project-relative path, as saved.
  final Map<String, NotebookDocDto> notebookFiles = <String, NotebookDocDto>{};

  /// Files [notebookImport] can read, by path.
  final Map<String, List<NotebookCellDto>> importable = <String, List<NotebookCellDto>>{};

  /// Running kernels: id → notebook path.
  final Map<int, String> kernels = <int, String>{};
  final Map<int, int> _kernelCounts = <int, int>{};
  int _nextKernel = 1;

  /// When set, [kernelExecute] waits for it before finishing a cell.
  Completer<void>? kernelGate;

  /// When set, [kernelStart] fails with this message.
  String? kernelStartError;
  Completer<String>? _inputReply;
  bool _interrupted = false;

  PythonEnvDto _env(String name) => PythonEnvDto(
    name: name,
    path: '/data/python-envs/$name',
    version: python.version,
    ipykernel: pythonEnvsByName[name]!.where((PythonPackageDto p) => p.name == 'ipykernel').firstOrNull?.version,
  );

  @override
  Future<PythonStatusDto> pythonStatus() async => python;

  @override
  Future<PythonStatusDto> pythonSetInterpreter(String? path) async {
    calls.add('pythonSetInterpreter:$path');
    if (path == null) {
      python = PythonStatusDto(
        source: 'none',
        problem: 'No Python is set up. Choose a Python interpreter.',
        limitsEnforced: true,
        networkBlocked: python.networkBlocked,
        networkBlockSetting: python.networkBlockSetting,
        networkBlockAvailable: true,
      );
    } else if (!path.contains('python')) {
      throw Exception('"$path" is not a Python interpreter');
    } else {
      python = PythonStatusDto(
        source: 'configured',
        executable: path,
        version: '3.12.3',
        ipykernel: '7.4.0',
        pyarrow: '26.0.1',
        memoryLimitMb: python.memoryLimitMb,
        cpuLimitSecs: python.cpuLimitSecs,
        limitsEnforced: true,
        networkBlocked: python.networkBlocked,
        networkBlockSetting: python.networkBlockSetting,
        networkBlockAvailable: true,
      );
    }
    return python;
  }

  @override
  Future<PythonStatusDto> pythonSetLimits({BigInt? memoryMb, BigInt? cpuSecs}) async {
    calls.add('pythonSetLimits:$memoryMb:$cpuSecs');
    if (memoryMb != null && memoryMb < BigInt.from(512)) {
      throw Exception('a kernel memory limit must be between 512 MiB and 4 TiB');
    }
    if (cpuSecs != null && cpuSecs < BigInt.from(10)) {
      throw Exception('a processor time limit must be between 10 seconds and 30 days');
    }
    final p = python;
    python = PythonStatusDto(
      source: p.source,
      executable: p.executable,
      version: p.version,
      ipykernel: p.ipykernel,
      pyarrow: p.pyarrow,
      pandas: p.pandas,
      problem: p.problem,
      memoryLimitMb: memoryMb,
      cpuLimitSecs: cpuSecs,
      limitsEnforced: p.limitsEnforced,
      networkBlocked: p.networkBlocked,
      networkBlockSetting: p.networkBlockSetting,
      networkBlockAvailable: p.networkBlockAvailable,
    );
    return python;
  }

  /// Offline mode, as [pythonStatus] reports it for kernels.
  bool pythonOffline = false;

  @override
  Future<PythonStatusDto> pythonSetBlockNetwork(bool blocked) async {
    calls.add('pythonSetBlockNetwork:$blocked');
    final p = python;
    python = PythonStatusDto(
      source: p.source,
      executable: p.executable,
      version: p.version,
      ipykernel: p.ipykernel,
      pyarrow: p.pyarrow,
      pandas: p.pandas,
      problem: p.problem,
      memoryLimitMb: p.memoryLimitMb,
      cpuLimitSecs: p.cpuLimitSecs,
      limitsEnforced: p.limitsEnforced,
      networkBlocked: blocked || pythonOffline,
      networkBlockSetting: blocked,
      networkBlockAvailable: p.networkBlockAvailable,
    );
    return python;
  }

  @override
  Future<List<PythonEnvDto>> pythonEnvs() async => <PythonEnvDto>[for (final n in pythonEnvsByName.keys.toList()..sort()) _env(n)];

  @override
  Future<PythonEnvDto> pythonEnvCreate(String name, {required bool inherit}) async {
    calls.add('pythonEnvCreate:$name:$inherit');
    if (!RegExp(r'^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$').hasMatch(name)) {
      throw Exception('"$name" is not a valid environment name');
    }
    if (pythonEnvsByName.containsKey(name)) {
      throw Exception('environment "$name" already exists');
    }
    pythonEnvsByName[name] = <PythonPackageDto>[
      const PythonPackageDto(name: 'pip', version: '25.0', local: true),
      if (inherit) const PythonPackageDto(name: 'ipykernel', version: '7.4.0', local: false),
    ];
    return _env(name);
  }

  @override
  Future<List<PythonPackageDto>> pythonEnvPackages(String name) async {
    final p = pythonEnvsByName[name];
    if (p == null) {
      throw Exception('environment "$name" was not found');
    }
    return List<PythonPackageDto>.of(p);
  }

  @override
  Future<String> pythonEnvInstall(
    String name, {
    List<String> wheels = const <String>[],
    String? requirements,
    List<String> findLinks = const <String>[],
  }) async {
    calls.add('pythonEnvInstall:$name:${wheels.join(',')}:$requirements:${findLinks.join(',')}');
    final p = pythonEnvsByName[name];
    if (p == null) {
      throw Exception('environment "$name" was not found');
    }
    for (final w in wheels) {
      if (!w.endsWith('.whl')) {
        throw Exception('"$w" is not a wheel file');
      }
      final parts = w.split('/').last.split('-');
      p.add(PythonPackageDto(name: parts.first, version: parts.length > 1 ? parts[1] : '0', local: true));
    }
    return 'Successfully installed ${wheels.length} package(s)';
  }

  @override
  Future<void> pythonEnvUninstall(String name, String package) async {
    calls.add('pythonEnvUninstall:$name:$package');
    pythonEnvsByName[name]?.removeWhere((PythonPackageDto p) => p.name == package);
  }

  @override
  Future<void> pythonEnvExport(String name, String path) async {
    calls.add('pythonEnvExport:$name:$path');
    written[path] = pythonEnvsByName[name]?.length ?? 0;
  }

  @override
  Future<String> pythonEnvRetire(String name) async {
    calls.add('pythonEnvRetire:$name');
    if (pythonEnvsByName.remove(name) == null) {
      throw Exception('environment "$name" was not found');
    }
    return '/data/python-envs/.deleted/$name-20261219-120000';
  }

  void _needNotebookProject() {
    if (project == null) {
      throw Exception('open a project first');
    }
  }

  @override
  Future<List<NotebookSummaryDto>> notebooksList() async {
    _needNotebookProject();
    final paths = notebookFiles.keys.toList()..sort();
    return <NotebookSummaryDto>[
      for (final p in paths)
        NotebookSummaryDto(
          path: p,
          name: p.split('/').last.replaceAll('.ipynb', ''),
          cells: notebookFiles[p]!.cells.length,
          modified: '2026-12-19T12:00:00Z',
        ),
    ];
  }

  /// Adds a notebook file to the project, as if written outside the app.
  NotebookDocDto addNotebook(String name, List<NotebookCellDto> cells, {bool trusted = true}) {
    final d = NotebookDocDto(
      path: 'notebooks/$name.ipynb',
      cells: cells,
      metadataJson: '{}',
      trusted: trusted,
      fingerprint: notebookFingerprint(cells, null, null),
    );
    notebookFiles[d.path] = d;
    return d;
  }

  /// Stands in for the engine's code fingerprint: what runs, and the
  /// default warehouse and environment.
  static String notebookFingerprint(List<NotebookCellDto> cells, String? warehouse, String? environment) => <String>[
    for (final c in cells)
      if (c.cellType == 'code' || c.cellType == 'sql') '${c.cellType}:${c.source.length}:${c.source}',
    'w:${warehouse ?? ''}',
    'e:${environment ?? ''}',
  ].join('|');

  /// Python scripts of the project, by path: text and whether trusted.
  final Map<String, (String, bool)> scriptFiles = <String, (String, bool)>{};

  @override
  Future<List<ScriptSummaryDto>> scriptsList() async {
    _needNotebookProject();
    final paths = scriptFiles.keys.toList()..sort();
    return <ScriptSummaryDto>[for (final p in paths) ScriptSummaryDto(path: p, size: BigInt.from(scriptFiles[p]!.$1.length))];
  }

  @override
  Future<ScriptDocDto> scriptOpen(String path) async {
    calls.add('scriptOpen:$path');
    final s = scriptFiles[path];
    if (s == null) {
      throw Exception('script "$path" was not found');
    }
    return ScriptDocDto(path: path, text: s.$1, trusted: s.$2);
  }

  @override
  Future<void> scriptTrust(String path, String shown) async {
    calls.add('scriptTrust:$path');
    final s = scriptFiles[path];
    if (s == null) {
      throw Exception('script "$path" was not found');
    }
    if (s.$1 != shown) {
      throw Exception('the script changed on disk since it was shown');
    }
    scriptFiles[path] = (s.$1, true);
  }

  @override
  Future<NotebookDocDto> notebookCreate(String name) async {
    calls.add('notebookCreate:$name');
    _needNotebookProject();
    if (!RegExp(r'^[A-Za-z0-9][A-Za-z0-9 ._-]{0,63}$').hasMatch(name)) {
      throw Exception('"$name" is not a valid notebook name');
    }
    if (notebookFiles.containsKey('notebooks/$name.ipynb')) {
      throw Exception('a notebook named "$name" already exists');
    }
    return addNotebook(name, <NotebookCellDto>[
      const NotebookCellDto(id: 'first-cell', cellType: 'code', source: '', outputsJson: '[]', metadataJson: '{}'),
    ]);
  }

  @override
  Future<NotebookDocDto> notebookOpen(String path) async {
    calls.add('notebookOpen:$path');
    final d = notebookFiles[path];
    if (d == null) {
      throw Exception('notebook "$path" was not found');
    }
    return d;
  }

  @override
  Future<NotebookSavedDto> notebookSave(NotebookDocDto notebook) async {
    calls.add('notebookSave:${notebook.path}');
    final old = notebookFiles[notebook.path];
    if (old == null) {
      throw Exception('notebook "${notebook.path}" was not found');
    }
    // As the engine: trust is kept only when the editor started from the
    // trusted file on disk.
    final keeps = old.trusted && notebook.trusted && notebook.fingerprint == old.fingerprint;
    final fp = notebookFingerprint(notebook.cells, notebook.warehouse, notebook.environment);
    notebookFiles[notebook.path] = NotebookDocDto(
      path: notebook.path,
      cells: notebook.cells,
      metadataJson: notebook.metadataJson,
      trusted: keeps,
      warehouse: notebook.warehouse,
      environment: notebook.environment,
      fingerprint: fp,
    );
    return NotebookSavedDto(trusted: keeps, fingerprint: fp);
  }

  @override
  Future<void> notebookTrust(NotebookDocDto notebook) async {
    final path = notebook.path;
    calls.add('notebookTrust:$path');
    final d = await notebookOpen(path);
    notebookFiles[path] = NotebookDocDto(
      path: d.path,
      cells: d.cells,
      metadataJson: d.metadataJson,
      trusted: true,
      warehouse: d.warehouse,
      environment: d.environment,
      fingerprint: d.fingerprint,
    );
  }

  @override
  Future<NotebookDocDto> notebookImport(String source) async {
    calls.add('notebookImport:$source');
    _needNotebookProject();
    final cells = importable[source];
    if (cells == null) {
      throw Exception('"$source" is not a notebook');
    }
    final base = source.split('/').last.replaceAll('.ipynb', '');
    var name = base;
    for (var i = 2; notebookFiles.containsKey('notebooks/$name.ipynb'); i++) {
      name = '$base $i';
    }
    return addNotebook(name, cells, trusted: false);
  }

  @override
  Future<String> notebookDelete(String path) async {
    calls.add('notebookDelete:$path');
    if (notebookFiles.remove(path) == null) {
      throw Exception('notebook "$path" was not found');
    }
    return 'notebooks/.history/${path.split('/').last}.20261219-120000';
  }

  @override
  Future<KernelDto> kernelStart(String notebook, {String? environment}) async {
    calls.add('kernelStart:$notebook:$environment');
    if (kernelStartError != null) {
      throw Exception(kernelStartError);
    }
    if (python.problem != null) {
      throw Exception(python.problem);
    }
    final id = _nextKernel++;
    kernels[id] = notebook;
    _kernelCounts[id] = 0;
    return KernelDto(
      id: id,
      notebook: notebook,
      environment: environment,
      python: python.executable!,
      pythonVersion: python.version!,
      pid: 4000 + id,
    );
  }

  @override
  Future<KernelDto> kernelRestart(int id) async {
    calls.add('kernelRestart:$id');
    final nb = kernels.remove(id);
    if (nb == null) {
      throw Exception('kernel $id is not running');
    }
    return kernelStart(nb);
  }

  @override
  Future<void> kernelInterrupt(int id) async {
    calls.add('kernelInterrupt:$id');
    _interrupted = true;
    final g = kernelGate;
    if (g != null && !g.isCompleted) {
      g.complete();
    }
  }

  @override
  Future<void> kernelShutdown(int id) async {
    calls.add('kernelShutdown:$id');
    kernels.remove(id);
  }

  @override
  Future<bool> kernelAlive(int id) async => kernels.containsKey(id);

  @override
  Future<void> kernelInputReply(int id, String value) async {
    calls.add('kernelInputReply:$id');
    _inputReply?.complete(value);
  }

  /// A fake kernel: `print("…")` writes its text, `raise` fails,
  /// `input("…")` asks for a value, `hds.output(…)` records `{"rows": 3}`,
  /// `os._exit` stops the kernel, and any other code echoes its last line.
  @override
  Stream<CellEventDto> kernelExecute(int id, String code, {String? warehouse, String paramsJson = '{}'}) async* {
    calls.add('kernelExecute:$id:$warehouse');
    if (!kernels.containsKey(id)) {
      throw Exception('kernel $id is not running');
    }
    _interrupted = false;
    final count = _kernelCounts[id] = (_kernelCounts[id] ?? 0) + 1;
    final out = StringBuffer();
    final outputs = <Map<String, Object?>>[];
    String collected() => jsonEncode(<Map<String, Object?>>[
      if (out.isNotEmpty) <String, Object?>{'output_type': 'stream', 'name': 'stdout', 'text': out.toString()},
      ...outputs,
    ]);
    for (final m in RegExp(r'print\("(.*?)"\)').allMatches(code)) {
      out.writeln(m.group(1));
    }
    if (out.isNotEmpty) {
      yield CellEventDto(kind: 'outputs', outputsJson: collected(), password: false);
    }
    final ask = RegExp(r'input\("(.*?)"\)').firstMatch(code);
    if (ask != null) {
      final reply = _inputReply = Completer<String>();
      yield CellEventDto(kind: 'input', prompt: ask.group(1), password: code.contains('getpass'), outputsJson: collected());
      final v = await reply.future;
      _inputReply = null;
      out.writeln('got $v');
    }
    final gate = kernelGate;
    if (gate != null) {
      await gate.future;
    }
    if (code.contains('os._exit')) {
      kernels.remove(id);
      yield CellEventDto(
        kind: 'done',
        outputsJson: collected(),
        password: false,
        status: 'error',
        executionCount: count,
        elapsedMs: 5,
        message: 'The kernel stopped (exit code 3). Restart it to go on.',
      );
      return;
    }
    var status = 'ok';
    if (_interrupted) {
      status = 'error';
      outputs.add(<String, Object?>{
        'output_type': 'error',
        'ename': 'KeyboardInterrupt',
        'evalue': '',
        'traceback': <String>['KeyboardInterrupt'],
      });
    } else if (code.contains('raise')) {
      status = 'error';
      outputs.add(<String, Object?>{
        'output_type': 'error',
        'ename': 'ValueError',
        'evalue': 'bad value',
        'traceback': <String>['\u001b[0;31mValueError\u001b[0m: bad value'],
      });
    } else if (code.trim().isNotEmpty && out.isEmpty) {
      outputs.add(<String, Object?>{
        'output_type': 'execute_result',
        'execution_count': count,
        'data': <String, Object?>{'text/plain': code.trim().split('\n').last},
        'metadata': <String, Object?>{},
      });
    }
    yield CellEventDto(
      kind: 'done',
      outputsJson: collected(),
      password: false,
      status: status,
      executionCount: count,
      elapsedMs: 12,
      runOutputsJson: code.contains('hds.output(') ? '{"rows":3}' : '{}',
    );
  }

  @override
  Future<SqlCellResultDto> notebookRunSql(String notebook, String? warehouse, String sql) async {
    calls.add('notebookRunSql:$notebook:$warehouse');
    if (!(notebookFiles[notebook]?.trusted ?? false)) {
      throw Exception('this notebook is not trusted');
    }
    if (warehouse == null) {
      return SqlCellResultDto(
        outputsJson: jsonEncode(<Map<String, Object?>>[
          <String, Object?>{
            'output_type': 'error',
            'ename': 'NoWarehouse',
            'evalue': 'Choose a warehouse for SQL cells',
            'traceback': <String>[],
          },
        ]),
        ok: false,
        elapsedMs: 1,
      );
    }
    final table = <String, Object?>{
      'schema': <String, Object?>{
        'fields': <Map<String, Object?>>[
          <String, Object?>{'name': 'id', 'type': 'integer'},
          <String, Object?>{'name': 'name', 'type': 'string'},
        ],
      },
      'data': <Map<String, Object?>>[
        <String, Object?>{'id': 1, 'name': 'ada'},
        <String, Object?>{'id': 2, 'name': null},
      ],
    };
    return SqlCellResultDto(
      outputsJson: jsonEncode(<Map<String, Object?>>[
        <String, Object?>{
          'output_type': 'execute_result',
          'execution_count': null,
          'data': <String, Object?>{'text/plain': 'id | name\n1 | ada\n2 | NULL', 'application/vnd.dataresource+json': table},
          'metadata': <String, Object?>{},
        },
      ]),
      ok: true,
      elapsedMs: 3,
    );
  }
}

/// One object of a [FakeWarehouse].
class FakeWarehouseObject {
  FakeWarehouseObject(this.schema, this.name, this.kind, this.columns, this.rows, {this.location, this.format});

  final String schema;
  final String name;
  final String kind;
  final List<String> columns;
  final List<List<String?>> rows;
  final String? location;
  final String? format;

  FakeWarehouseObject clone() => FakeWarehouseObject(
    schema,
    name,
    kind,
    List<String>.of(columns),
    <List<String?>>[for (final r in rows) List<String?>.of(r)],
    location: location,
    format: format,
  );
}

/// The in-memory state of one warehouse in [FakeEngine].
class FakeWarehouse {
  final List<String> schemas = <String>['main'];
  final Map<String, FakeWarehouseObject> objects = <String, FakeWarehouseObject>{};
  final List<WarehouseLoadDto> history = <WarehouseLoadDto>[];
  final List<WarehouseBackupDto> backups = <WarehouseBackupDto>[];

  /// Backup id → the objects at the time.
  final Map<String, Map<String, FakeWarehouseObject>> saved = <String, Map<String, FakeWarehouseObject>>{};
  int _seq = 0;

  int get rowCount => objects.values.fold<int>(0, (int sum, FakeWarehouseObject o) => sum + o.rows.length);

  static Map<String, FakeWarehouseObject> copy(Map<String, FakeWarehouseObject> m) => <String, FakeWarehouseObject>{
    for (final e in m.entries) e.key: e.value.clone(),
  };

  void record(String target, String op, String source, int ins, int upd, int del) {
    history.add(
      WarehouseLoadDto(
        id: history.length + 1,
        at: '2026-12-19 12:00:0${history.length}',
        target: target,
        operation: op,
        source: source,
        rowsInserted: ins,
        rowsUpdated: upd,
        rowsDeleted: del,
        watermark: null,
        elapsedMs: 5,
      ),
    );
  }

  WarehouseBackupDto snapshot(String name, {required bool beforeRestore}) {
    _seq++;
    final id = '$name-20261219-12000$_seq${beforeRestore ? '-before-restore' : ''}.duckdb';
    final b = WarehouseBackupDto(
      id: id,
      path: '/data/warehouses/$name/backups/$id',
      sizeBytes: 12288 + rowCount * 16,
      createdAt: '2026-12-19 12:00:0$_seq',
      beforeRestore: beforeRestore,
    );
    backups.add(b);
    saved[id] = copy(objects);
    return b;
  }
}

const CatalogAnnotationDto emptyAnnotation = CatalogAnnotationDto(
  description: '',
  owner: '',
  tags: <String>[],
  sensitivity: <String>[],
  terms: <String>[],
  retentionNote: '',
  updatedAt: '',
  columns: <CatalogColumnNoteDto>[],
);

/// A catalogue asset for [FakeEngine.catalog]. Suggestions hide the
/// sensitivities already declared, as the engine does.
CatalogAssetDto fakeCatalogAsset({
  required String key,
  String? kind = 'warehouse_table',
  required String name,
  String source = 'project',
  String location = '',
  List<CatalogAssetColumnDto> columns = const <CatalogAssetColumnDto>[],
  CatalogAnnotationDto annotation = emptyAnnotation,
  List<CatalogDriftDto> drift = const <CatalogDriftDto>[],
  String? missingSince,
  bool seenHere = true,
}) {
  final declared = <String>{...annotation.sensitivity};
  List<String> declaredOn(String column) =>
      annotation.columns.where((CatalogColumnNoteDto c) => c.column == column).expand((CatalogColumnNoteDto c) => c.sensitivity).toList();
  return CatalogAssetDto(
    key: key,
    kind: kind,
    name: name,
    source: source,
    location: location,
    detail: kind == null ? '' : kind.replaceAll('_', ' '),
    sourceDescription: '',
    firstSeen: seenHere ? '2026-12-19T09:00:00.000Z' : null,
    lastSeen: seenHere ? '2026-12-20T09:00:00.000Z' : null,
    missingSince: missingSince,
    seenHere: seenHere,
    openDrift: drift.where((CatalogDriftDto d) => d.reviewedAt == null).length,
    columns: <CatalogAssetColumnDto>[
      for (final c in columns)
        CatalogAssetColumnDto(
          name: c.name,
          dataType: c.dataType,
          nullable: c.nullable,
          sourceDescription: c.sourceDescription,
          suggestions: <CatalogSuggestionDto>[
            for (final s in c.suggestions)
              if (!declared.contains(s.sensitivity) && !declaredOn(c.name).contains(s.sensitivity)) s,
          ],
        ),
    ],
    annotation: annotation,
    drift: drift,
  );
}

/// A lineage node for tests (depth and "more" flags are filled in by the fake).
LineageNodeDto fakeLineageNode(
  String key,
  String kind,
  String name, {
  String location = '',
  bool process = false,
  bool catalogued = true,
  bool missing = false,
  List<String> columns = const <String>[],
  List<String> notes = const <String>[],
}) => LineageNodeDto(
  key: key,
  kind: kind,
  name: name,
  location: location,
  process: process,
  catalogued: catalogued,
  missing: missing,
  columns: columns,
  notes: notes,
  depth: 0,
  moreUpstream: false,
  moreDownstream: false,
);

/// A lineage edge for tests, with one way it is known.
LineageEdgeDto fakeLineageEdge(String from, String to, String evidence, String via, {String? observedAt}) => LineageEdgeDto(
  from: from,
  to: to,
  evidence: evidence,
  via: <LineageViaDto>[LineageViaDto(evidence: evidence, text: via)],
  observedAt: observedAt,
);

/// What the fake engine reports for one rule's check.
class FakeQualityOutcome {
  const FakeQualityOutcome({required this.status, this.checked, this.failed, this.observed = '', this.message = '', this.sample});

  /// `passed`, `failed` (shown as `warning` for a warning rule), `error` or `skipped`.
  final String status;
  final int? checked;
  final int? failed;
  final String observed;
  final String message;
  final QualitySampleDto? sample;
}

/// The fake engine's reading of a statement: the keyword of a statement
/// that drops, empties or changes data or structure, or null. Like the real
/// engine check it reports only what it knows changes data; leading
/// comments end at a line feed or a carriage return.
String? _engineChangeKeyword(String sql) {
  const words = <String>{'DELETE', 'DROP', 'TRUNCATE', 'ALTER', 'UPDATE', 'RENAME', 'GRANT', 'REVOKE', 'MERGE', 'REPLACE'};
  var s = sql;
  for (;;) {
    s = s.trimLeft();
    if (s.startsWith('--') || s.startsWith('#')) {
      final nl = s.indexOf(RegExp('[\r\n]'));
      s = nl < 0 ? '' : s.substring(nl + 1);
    } else if (s.startsWith('/*')) {
      final end = s.indexOf('*/', 2);
      s = end < 0 ? '' : s.substring(end + 2);
    } else {
      break;
    }
  }
  final first = RegExp(r'^[A-Za-z]+').stringMatch(s)?.toUpperCase();
  if (first == null) {
    return null;
  }
  if (words.contains(first)) {
    return first;
  }
  if (first == 'WITH') {
    for (final m in RegExp(r'\b(DELETE|UPDATE|MERGE)\b', caseSensitive: false).allMatches(s)) {
      return m.group(1)!.toUpperCase();
    }
  }
  return null;
}
