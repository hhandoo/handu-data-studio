import '../rust/api/app.dart';
import '../rust/api/app.dart' as rust;
import '../rust/api/audit.dart';
import '../rust/api/audit.dart' as rust;
import '../rust/api/connections.dart';
import '../rust/api/connections.dart' as rust;
import '../rust/api/explorer.dart';
import '../rust/api/explorer.dart' as rust;
import '../rust/api/git.dart';
import '../rust/api/git.dart' as rust;
import '../rust/api/modeler.dart';
import '../rust/api/modeler.dart' as rust;
import '../rust/api/notebooks.dart';
import '../rust/api/notebooks.dart' as rust;
import '../rust/api/pipelines.dart';
import '../rust/api/pipelines.dart' as rust;
import '../rust/api/prep.dart';
import '../rust/api/prep.dart' as rust;
import '../rust/api/projects.dart';
import '../rust/api/projects.dart' as rust;
import '../rust/api/quality.dart';
import '../rust/api/quality.dart' as rust;
import '../rust/api/background.dart';
import '../rust/api/background.dart' as rust;
import '../rust/api/catalog.dart';
import '../rust/api/catalog.dart' as rust;
import '../rust/api/lineage.dart';
import '../rust/api/lineage.dart' as rust;
import '../rust/api/scheduler.dart';
import '../rust/api/scheduler.dart' as rust;
import '../rust/api/updates.dart';
import '../rust/api/updates.dart' as rust;
import '../rust/api/warehouse.dart';
import '../rust/api/warehouse.dart' as rust;

export '../rust/api/app.dart';
export '../rust/api/audit.dart';
export '../rust/api/connections.dart';
export '../rust/api/explorer.dart';
export '../rust/api/git.dart';
export '../rust/api/modeler.dart';
export '../rust/api/notebooks.dart';
export '../rust/api/pipelines.dart';
export '../rust/api/prep.dart';
export '../rust/api/projects.dart';
export '../rust/api/quality.dart';
export '../rust/api/background.dart';
export '../rust/api/catalog.dart';
export '../rust/api/lineage.dart';
export '../rust/api/scheduler.dart';
export '../rust/api/updates.dart';
export '../rust/api/warehouse.dart';

/// History and saved-query target of the local DuckDB console.
const String localDuckDbTarget = 'local-duckdb';

/// The UI's only gateway to the native engine.
///
/// Controllers depend on this interface rather than on generated bridge
/// functions, so UI logic can be tested with an in-memory fake and so the
/// boundary between Flutter and Rust stays explicit.
abstract interface class Engine {
  AppInfo appInfo();

  /// The versions of the technologies the engine is built with and the
  /// runtimes the installation carries (Settings > About > Components).
  Future<List<ComponentVersion>> componentVersions();
  Future<EngineStatus> init({String? dataDirOverride});
  Future<NetworkSettingsDto> networkSettings();
  Future<void> setNetworkSettings(NetworkSettingsDto settings);
  Future<String> themeMode();
  Future<void> setThemeMode(String mode);
  Future<String> uiLayout();
  Future<void> setUiLayout(String json);

  /// Documents open when the app last closed, as a JSON object (`{}` if none).
  Future<String> openTabs();
  Future<void> setOpenTabs(String json);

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

  /// Save a query for [target]: `local-duckdb` or a connection id.
  Future<SavedQueryDto> saveQuery(String name, String sql, {String target = localDuckDbTarget});
  Future<void> updateSavedQuery(String id, String name, String sql);
  Future<void> deleteSavedQuery(String id);
  Future<List<HistoryEntryDto>> queryHistory(int limit);

  /// Deletes all query history of the open project; returns how many
  /// entries were removed. Saved queries are kept.
  Future<int> clearQueryHistory();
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
  // SQL consoles: each [session] is a private DuckDB session, created on first use.
  Future<SqlResultDto> runSql(int session, String sql, int maxRows);
  Future<void> cancelSql(int session);
  Future<void> closeSqlSession(int session);
  Future<String> readerSqlFor(String path);

  /// Relations and columns visible in a console's DuckDB session.
  Future<List<CatalogColumnDto>> sqlSessionCatalog(int session);

  /// The plan-only statement for [statement] on [driver] (`duckdb` for the
  /// local console), or null when it has no plan there. Cheap and synchronous.
  String? explainSql(String driver, String statement);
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
    required bool neutraliseFormulas,
  });
  Future<ExportResultDto> exportSql(
    int session,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  });

  /// Stream the full result of one query on a connection to a CSV or JSON
  /// Lines file. Cancelled with [cancelConnectionWork]. With
  /// [neutraliseFormulas], CSV text cells that start like a spreadsheet
  /// formula get a leading `'` (also for the other exports).
  Future<ExportResultDto> exportFromConnection(
    String id,
    String? database,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  });

  // Connection Manager
  Future<List<DriverInfoDto>> listDrivers();
  Future<CredentialStatusDto> credentialStatus();
  Future<CredentialStatusDto> createCredentialFile(String passphrase);
  Future<CredentialStatusDto> unlockCredentialFile(String passphrase);
  Future<CredentialStatusDto> lockCredentialFile();
  Future<CredentialStatusDto> changeCredentialFilePassphrase(String newPassphrase);
  Future<ConnectionTreeDto> connectionTree();
  Future<ConnectionProfileDto> saveConnection(SaveConnectionRequest request);
  Future<void> deleteConnection(String id);
  Future<ConnectionProfileDto> duplicateConnection(String id);
  Future<void> setConnectionFavorite(String id, bool favorite);
  Future<void> moveConnection(String id, String? folderId);
  Future<ConnectionFolderDto> createConnectionFolder(String name, String? parentId);
  Future<void> renameConnectionFolder(String id, String name);
  Future<void> moveConnectionFolder(String id, String? parentId);
  Future<void> deleteConnectionFolder(String id);
  Future<TestResultDto> testConnection(ConnectionSettingsDto settings, {String? password, String? profileId});
  Future<ConnectResultDto> connect(String id, {String? password, bool savePassword = false, String passwordStore = 'os'});
  Future<void> disconnect(String id);
  Future<SessionInfoDto> reconnect(String id);
  Future<SessionStatusDto> checkConnection(String id);
  Future<List<String>> listDatabases(String id);
  Future<List<String>> listSchemas(String id, String database);
  Future<List<DbObjectInfoDto>> listDbObjects(String id, String database, String? schema);
  Future<TableDetailsDto> describeDbObject(String id, String database, String? schema, String name);
  Future<RowSetDto> previewDbObject(String id, String database, String? schema, String name, int limit);
  Future<QueryResultDto> executeOnConnection(String id, String? database, String sql, int maxRows);

  /// The kinds (`DROP`, `DELETE`, …) of the statements in [sql] that drop,
  /// empty or change data or structure, read with the lexical rules of every
  /// engine: a statement the editor takes for a comment or a string is found
  /// too.
  Future<List<String>> destructiveStatementKinds(String sql);
  Future<void> cancelConnectionWork(String id);
  Future<ConnectionsExportResultDto> exportConnectionsFile(String dest, List<String> ids, {String? passphrase, required bool overwrite});
  Future<ConnectionsFileSummaryDto> inspectConnectionsFile(String path);

  /// Passwords of an older export (not tied to their connection settings,
  /// see `ConnectionsFileSummaryDto.passwordsBound`) are only imported with
  /// [acceptUnboundPasswords].
  Future<ImportReportDto> importConnectionsFile(
    String path, {
    String? passphrase,
    required String passwordStore,
    bool acceptUnboundPasswords = false,
  });

  // Data Modeler: models cross the boundary as JSON documents.
  Future<List<ModelSummaryDto>> listModels();
  Future<String> createModel(String name, String dialect);
  Future<String> loadModel(String id);
  Future<void> saveModel(String modelJson);
  Future<void> deleteModel(String id);
  Future<void> saveModelVersion(String modelJson, String label);
  Future<List<ModelVersionDto>> listModelVersions(String id);
  Future<String> loadModelVersion(String path);
  Future<String> importModelFile(String path);
  Future<void> exportModelFile(String modelJson, String path);
  Future<List<ModelIssueDto>> validateModel(String modelJson);
  Future<DdlResultDto> generateModelDdl(String modelJson);

  /// Compare a model with the tables of an open connection: the statements
  /// that would make the database match it. Nothing is run.
  Future<MigrationPlanDto> diffModelWithConnection(
    String modelJson,
    String connectionId,
    String database,
    String? schema, {
    bool dropMissingTables = false,
  });
  Future<List<RelationshipSuggestionDto>> suggestModelRelationships(String modelJson);
  Future<String> autoLayoutModel(String modelJson);
  Future<String> resolveModelManyToMany(String modelJson, String relationshipId);
  Future<ReverseResultDto> reverseEngineerModel(String connectionId, String database, String? schema, String name);

  // Pipelines: documents in the project as JSON; runs execute a published
  // version in the background and are followed through their history.
  Future<List<PipelineSummaryDto>> listPipelines();
  Future<String> createPipeline(String name);
  Future<String> loadPipeline(String id);
  Future<void> savePipeline(String pipelineJson);
  Future<void> deletePipeline(String id);
  Future<String> importPipelineFile(String path);
  Future<void> exportPipelineFile(String pipelineJson, String path);
  Future<List<PipelineIssueDto>> validatePipeline(String pipelineJson);

  /// What a run of the pipeline from the editor needs the person to approve
  /// first (data changes on a connection, Local DuckDB SQL, files written
  /// outside the project), in it and in the pipelines it runs.
  Future<List<RunReviewItemDto>> pipelineRunReview(String pipelineJson);

  /// Records that the person approved these activities (their fingerprints).
  Future<void> approvePipelineActivities(List<String> fingerprints);

  /// Publishes the pipeline (a new version only if it changed) and starts a
  /// run of it; [resumeFrom] reuses what succeeded in that run. Activities
  /// that need approval run only once approved.
  Future<int> startPipelineRun(String pipelineJson, {int? resumeFrom});
  Future<void> cancelPipelineRun(int runId);
  Future<List<PipelineRunDto>> pipelineRuns(String pipelineId, {int limit = 50});
  Future<List<ActivityAttemptDto>> pipelineRunAttempts(int runId);

  // Source control for the open project's folder. Only the sync calls
  // (clone, fetch, pull, push) may use the network, and only for HTTPS
  // remotes while offline mode is off.
  Future<GitStatusDto> gitStatus();
  Future<GitStatusDto> gitInit(String branch);
  Future<void> gitSetIdentity(String name, String email);
  Future<void> gitStage(List<String> paths);
  Future<void> gitStageAll();
  Future<void> gitUnstage(List<String> paths);

  /// Throws away unstaged changes to tracked files; never deletes untracked ones.
  Future<void> gitDiscard(List<String> paths);
  Future<GitDiffDto> gitDiff(String path, {required bool staged});
  Future<List<GitFindingDto>> gitScanStaged();

  /// Commits the staged files, or returns the scanner findings that stopped it.
  Future<GitCommitResultDto> gitCommit(String message, {required bool acceptWarnings});
  Future<List<GitCommitDto>> gitLog({String? rev, int skip = 0, int limit = 100});
  Future<List<GitChangedFileDto>> gitCommitFiles(String id);
  Future<GitDiffDto> gitCommitDiff(String id, String path);
  Future<List<GitBranchDto>> gitBranches();
  Future<void> gitCreateBranch(String name, {String? from, bool checkout = true});
  Future<void> gitCheckout(String name);
  Future<void> gitDeleteBranch(String name, {bool force = false});
  Future<GitMergeDto> gitMerge(String branch);
  Future<GitConflictDto> gitConflict(String path);

  /// [how] is `ours`, `theirs` or `working`.
  Future<void> gitResolve(String path, String how);
  Future<void> gitAbortMerge();
  Future<List<GitStashDto>> gitStashes();
  Future<void> gitStashSave(String message, {bool includeUntracked = true});
  Future<void> gitStashApply(int index, {required bool pop});
  Future<void> gitStashDrop(int index);
  Future<void> gitAddRemote(String name, String url);
  Future<void> gitRemoveRemote(String name);

  /// Saves a token for the HTTPS host of [url] in [store] (`os` or `file`).
  Future<void> gitSetToken(String url, String token, String store);
  Future<void> gitForgetToken(String url);

  /// Whether this build can sign in to GitHub (a client id was set when it
  /// was built; ADR-0050).
  bool gitGithubSignInAvailable();

  /// Starts GitHub sign-in: the person enters the returned code on GitHub.
  Future<GithubSignInDto> gitGithubStartSignIn();

  /// Asks whether the code was entered; once signed in the token is saved
  /// for github.com in [store] (`os` or `file`).
  Future<GithubSignInPollDto> gitGithubPollSignIn(String store);
  Future<void> gitGithubCancelSignIn();
  Future<String> gitClone(String url, String dest);
  Future<void> gitFetch(String remote);
  Future<GitMergeDto> gitPull(String remote);

  /// Everything a push would send, for review before [gitPush].
  Future<GitPushPreviewDto> gitPushPreview(String remote, String branch);
  Future<GitPushResultDto> gitPush(String remote, String branch, {required bool acceptWarnings});

  // Warehouses (Phase 7): local DuckDB databases under the app's data folder,
  // addressed by name. The app is their single writer.
  Future<List<WarehouseInfoDto>> warehouseList();
  Future<WarehouseInfoDto> warehouseCreate(String name);

  /// Close the warehouse and move its folder aside (never erased); returns where it went.
  Future<String> warehouseRetire(String name);
  Future<List<String>> warehouseSchemas(String name);
  Future<List<WarehouseObjectDto>> warehouseObjects(String name);
  Future<List<WarehouseColumnDto>> warehouseColumns(String name, String schema, String object);
  Future<WarehousePreviewDto> warehousePreview(String name, String schema, String object, int limit);
  Future<int> warehouseCount(String name, String schema, String object);
  Future<SqlResultDto> warehouseQuery(String name, String sql, int maxRows);
  Future<void> warehouseCancel(String name);
  Future<void> warehouseCreateSchema(String name, String schema);
  Future<void> warehouseDropSchema(String name, String schema);
  Future<int> warehouseCreateTable(String name, String schema, String table, String sql);
  Future<void> warehouseCreateView(String name, String schema, String view, String sql);

  /// Drops a table or view; an external table loses only its definition. Returns the kind.
  Future<String> warehouseDropObject(String name, String schema, String object);
  Future<WarehouseObjectDto> warehouseRegisterExternal(
    String name,
    String schema,
    String object, {
    required String location,
    required String format,
    required bool hivePartitioning,
  });
  Future<WarehouseLoadReportDto> warehouseLoad(String name, WarehouseLoadRequestDto req);
  Future<WarehouseScd2ReportDto> warehouseScd2(String name, WarehouseScd2RequestDto req);
  Future<List<WarehouseLoadDto>> warehouseHistory(String name, {int limit = 100});
  Future<WarehouseBackupDto> warehouseBackup(String name);
  Future<List<WarehouseBackupDto>> warehouseBackups(String name);

  /// Restores [backupId]; the state before is backed up first and returned.
  Future<WarehouseBackupDto> warehouseRestore(String name, String backupId);
  Future<void> warehouseDeleteBackup(String name, String backupId);
  Future<WarehouseUsageDto> warehouseUsage(String name);

  // Notebooks: Python interpreters and environments (offline), notebook
  // files in the project with trust, kernels, and SQL cells in a warehouse.
  Future<PythonStatusDto> pythonStatus();

  /// Use [path] as the base Python (checked first); null clears the choice.
  Future<PythonStatusDto> pythonSetInterpreter(String? path);

  /// The most memory (MiB) and processor time (seconds) a kernel may use; null for no limit.
  Future<PythonStatusDto> pythonSetLimits({BigInt? memoryMb, BigInt? cpuSecs});

  /// Cut Python kernels and scripts off from the network even when the app is online (offline mode always does).
  Future<PythonStatusDto> pythonSetBlockNetwork(bool blocked);
  Future<List<PythonEnvDto>> pythonEnvs();
  Future<PythonEnvDto> pythonEnvCreate(String name, {required bool inherit});
  Future<List<PythonPackageDto>> pythonEnvPackages(String name);

  /// Install wheel files, or a requirements file from local folders. Nothing is downloaded.
  Future<String> pythonEnvInstall(String name, {List<String> wheels, String? requirements, List<String> findLinks});
  Future<void> pythonEnvUninstall(String name, String package);
  Future<void> pythonEnvExport(String name, String path);

  /// Moves the environment aside (never erased); returns where it went.
  Future<String> pythonEnvRetire(String name);
  Future<List<NotebookSummaryDto>> notebooksList();
  Future<NotebookDocDto> notebookCreate(String name);
  Future<NotebookDocDto> notebookOpen(String path);

  /// Returns whether the notebook is (still) trusted, and its fingerprint for
  /// the next save: trust is kept only when the notebook's fingerprint (as
  /// last opened or saved) is the trusted file's.
  Future<NotebookSavedDto> notebookSave(NotebookDocDto notebook);

  /// Trusts the notebook on disk if its code and parameters are those of
  /// [notebook], the document that was shown.
  Future<void> notebookTrust(NotebookDocDto notebook);
  Future<NotebookDocDto> notebookImport(String source);

  /// The project's Python scripts (`scripts/…/*.py`).
  Future<List<ScriptSummaryDto>> scriptsList();

  /// A script's text, for review, and whether it may run.
  Future<ScriptDocDto> scriptOpen(String path);

  /// Trusts the script if the file still holds [shown], the text that was reviewed.
  Future<void> scriptTrust(String path, String shown);

  /// Moves the notebook into the project history; returns where it went.
  Future<String> notebookDelete(String path);
  Future<KernelDto> kernelStart(String notebook, {String? environment});
  Future<KernelDto> kernelRestart(int id);
  Future<void> kernelInterrupt(int id);
  Future<void> kernelShutdown(int id);
  Future<bool> kernelAlive(int id);
  Future<void> kernelInputReply(int id, String value);
  Stream<CellEventDto> kernelExecute(int id, String code, {String? warehouse, String paramsJson = '{}'});
  Future<SqlCellResultDto> notebookRunSql(String notebook, String? warehouse, String sql);

  // Schedules: triggers that run a pinned version of a pipeline while the
  // app is open. Definitions cross as JSON (see `hds_scheduler::TriggerDefinition`).
  Future<SchedulerStatusDto> schedulerStart();
  Future<void> schedulerStop();
  Future<SchedulerStatusDto> schedulerStatus();
  Future<List<TriggerDto>> schedulerTriggers();

  /// Creates (no [id]) or updates a trigger for [pipelineId] of the open
  /// project; the pipeline is published as it is and that version pinned.
  /// With [sourceCommit] (a commit, branch or tag of the project's Git
  /// repository) the pipeline and its inputs are taken as that commit holds
  /// them (ADR-0049).
  Future<String> schedulerSaveTrigger({
    String? id,
    required String name,
    required String definitionJson,
    required bool enabled,
    required String pipelineId,
    int maxConcurrent = 1,
    String sourceCommit = '',
  });
  Future<void> schedulerSetEnabled(String id, bool enabled);

  /// What must be approved before a schedule of the pipeline (as the
  /// working folder holds it, or as [sourceCommit] does) can be saved.
  Future<List<RunReviewItemDto>> schedulerReviewPipeline(String pipelineId, {String sourceCommit = ''});

  /// Removes the trigger (history kept); its queued and running runs are cancelled.
  Future<void> schedulerDeleteTrigger(String id);

  /// Queues a run now; returns the request id.
  Future<int> schedulerRunNow(String id);

  /// Raise the custom event [name]: triggers waiting for it start (ADR-0044).
  Future<int> schedulerRaiseEvent(String name);
  Future<int> schedulerCancelRuns(String id);
  Future<List<OccurrenceDto>> schedulerHistory(String id, {int limit = 100});
  Future<List<SchedulerEventDto>> schedulerEvents({String? triggerId, int limit = 100});

  /// The next [count] occurrences from now; throws with the reason when the schedule is invalid.
  Future<List<PreviewDto>> schedulerPreview(String definitionJson, {int count = 5});
  Future<List<String>> schedulerTimezones();

  /// Runs that turned-on timed triggers are due to start over the next [days] days.
  Future<List<CalendarEntryDto>> schedulerCalendar({int days = 7});

  // The data catalogue (Phase 9) of the open project: what this computer found
  // in the project's files, the local warehouses and the connections scanned
  // on request, and what the project says about it (kept in its catalog/ folder).

  /// Reads the project's files and the local warehouses again.
  Future<CatalogScanDto> catalogRefresh();

  /// Reads one database of an open connection, up to [maxObjects] tables and views.
  Future<CatalogScanDto> catalogScanConnection(String id, {String? database, int maxObjects = 1000});
  Future<CatalogSearchDto> catalogSearch(String query, CatalogFilterDto filter, {int limit = 500});
  Future<CatalogAssetDto> catalogAsset(String key);

  /// Replaces what the project says about [key]; returns the asset as now known.
  Future<CatalogAssetDto> catalogSaveAnnotation(String key, CatalogAnnotationDto annotation);
  Future<CatalogAssetDto> catalogReviewDrift(String key);

  /// Moves the project's notes from [from] (an asset that was renamed) to [to].
  Future<CatalogAssetDto> catalogMoveAnnotation(String from, String to);

  /// Removes a missing asset from this computer's catalogue; the project's notes stay.
  Future<void> catalogForget(String key);
  Future<List<CatalogTermDto>> catalogGlossary();

  /// Adds a term (empty id) or changes one.
  Future<CatalogTermDto> catalogSaveTerm(CatalogTermDto term);

  /// Removes a term no asset uses; throws with the reason otherwise.
  Future<void> catalogDeleteTerm(String id);
  Future<List<CatalogSourceDto>> catalogSources();

  // Lineage (Phase 9) of the open project: where data comes from and goes,
  // built from what the project holds. Each edge says how it is known.

  /// The graph around [focus], [up] steps upstream and [down] downstream (0 to 10).
  /// [rebuild] reads everything again; otherwise the last graph of this project is used.
  /// Throws when nothing is known about [focus].
  Future<LineageGraphDto> lineageGraph(String focus, {int up = 2, int down = 2, bool rebuild = false});

  /// What people declared [key] comes from and feeds.
  Future<LineageDeclaredDto> lineageDeclared(String key);

  /// Replaces what is declared about [key]; other notes about it are kept.
  Future<LineageDeclaredDto> lineageDeclare(String key, List<String> upstream, List<String> downstream);

  // Data quality (Phase 9) of the open project: rules about warehouse and
  // connection tables, kept in the project; results kept on this computer.

  /// Every rule, or those about [asset], each with its latest result when that
  /// is about the rule as it is now.
  Future<List<QualityRuleDto>> qualityRules({String? asset});

  /// Saves a rule (a new one when its id is empty); throws with what is wrong.
  /// Custom SQL saved here is approved on this computer.
  Future<QualityRuleDto> qualitySaveRule(QualityRuleDto rule);

  /// Removes a rule and, here, its results.
  Future<void> qualityDeleteRule(String id);

  /// Turns a rule on or off. Approves nothing.
  Future<QualityRuleDto> qualitySetEnabled(String id, bool enabled);

  /// Approves a custom SQL rule's query, or a Python rule's code, on this
  /// computer: only if the rule in the project is still [reviewed], the rule
  /// as it was shown (its kind, table and code).
  Future<QualityRuleDto> qualityApprove(QualityRuleDto reviewed);

  /// Checks the enabled rules about [asset] (every table when null), or only
  /// [ruleIds], and records the run. One run at a time.
  Future<QualityRunDto> qualityRun({String? asset, List<String> ruleIds = const <String>[]});

  /// Asks a running check to stop after the rule it is on.
  Future<void> qualityCancel();
  Future<List<QualityScorecardDto>> qualityScorecards();

  /// The last [limit] runs that checked [asset] (or any table), oldest first.
  Future<List<QualityTrendPointDto>> qualityTrend({String? asset, int limit = 30});

  /// A rule's last [limit] results, newest first.
  Future<List<QualityResultDto>> qualityHistory(String ruleId, {int limit = 20});

  // The background runtime (hds-runtime): runs schedules while the app is
  // closed. Its start mode is what the system reports.
  Future<BackgroundRuntimeDto> backgroundRuntimeStatus();

  // ---- audit log --------------------------------------------------------------------------

  /// Audit entries newest first; [beforeId] pages back.
  Future<List<AuditEntryDto>> auditList({String? category, String? text, int? beforeId, int limit = 200});

  /// Checks the whole chain of entries.
  Future<AuditVerificationDto> auditVerify();

  /// Writes every entry as JSON Lines; returns how many.
  Future<int> auditExport(String dest, {bool overwrite = false});

  /// Has the system start the runtime (and starts it now).
  Future<BackgroundRuntimeDto> installBackgroundRuntime();

  /// Stops the runtime and removes its start-up entry.
  Future<BackgroundRuntimeDto> removeBackgroundRuntime();
  Future<BackgroundRuntimeDto> stopBackgroundRuntime();

  /// Ids of the connections runs may open without the app.
  Future<List<String>> unattendedConnections();
  Future<void> setUnattendedConnection(String id, bool allowed);

  // Data Preparation: recipes cross the boundary as JSON documents. Previews,
  // counts and runs use a SQL [session] (see [cancelSql], [closeSqlSession]);
  // `step` -1 is the source, 0.. are steps.
  Future<List<RecipeSummaryDto>> listRecipes();

  /// A new recipe reading [sourceJson] (from [newRecipeSource] or [newRecipeTableSource]).
  Future<String> createRecipe(String name, String sourceJson);

  /// The sheets of a spreadsheet file, in workbook order; empty for other files.
  Future<List<String>> recipeSourceSheets(String path);

  /// A source entry for a file; [sheet] picks a spreadsheet's sheet.
  Future<String> newRecipeSource(String path, {String? sheet});

  /// A source entry for a table or view of a connection profile.
  Future<String> newRecipeTableSource(String connectionId, String database, String? schema, String table);

  /// Reads the recipe's database tables again (and sheets whose file changed).
  Future<List<StagedSourceDto>> prepReloadSources(int session, String recipeJson);
  Future<String> loadRecipe(String id);
  Future<void> saveRecipe(String recipeJson);
  Future<void> deleteRecipe(String id);
  Future<String> importRecipeFile(String path);
  Future<void> exportRecipeFile(String recipeJson, String path);
  Future<List<PrepStepStateDto>> prepAnalyze(int session, String recipeJson);
  Future<SqlResultDto> prepPreview(int session, String recipeJson, int step, int limit);
  Future<int> prepCount(int session, String recipeJson, int step);

  /// The recipe's query up to [step]; any step past the end means the whole recipe.
  Future<String> prepSql(String recipeJson, int step);
  Future<ExportResultDto> prepRunToFile(
    int session,
    String recipeJson, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  });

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
  Future<List<ComponentVersion>> componentVersions() => rust.componentVersions();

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
  Future<String> uiLayout() => rust.getUiLayout();
  @override
  Future<void> setUiLayout(String json) => rust.setUiLayout(json: json);

  @override
  Future<String> openTabs() => rust.getOpenTabs();

  @override
  Future<void> setOpenTabs(String json) => rust.setOpenTabs(json: json);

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
  Future<SavedQueryDto> saveQuery(String name, String sql, {String target = localDuckDbTarget}) =>
      rust.saveQuery(name: name, sql: sql, target: target);
  @override
  Future<void> updateSavedQuery(String id, String name, String sql) => rust.updateSavedQuery(id: id, name: name, sql: sql);
  @override
  Future<void> deleteSavedQuery(String id) => rust.deleteSavedQuery(id: id);
  @override
  Future<List<HistoryEntryDto>> queryHistory(int limit) => rust.queryHistory(limit: limit);
  @override
  Future<int> clearQueryHistory() => rust.clearQueryHistory();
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
  Future<SqlResultDto> runSql(int session, String sql, int maxRows) => rust.runSql(session: session, sql: sql, maxRows: maxRows);
  @override
  Future<void> cancelSql(int session) => rust.cancelSql(session: session);
  @override
  Future<void> closeSqlSession(int session) => rust.closeSqlSession(session: session);
  @override
  Future<String> readerSqlFor(String path) => rust.readerSqlFor(path: path);
  @override
  Future<List<CatalogColumnDto>> sqlSessionCatalog(int session) => rust.sqlSessionCatalog(session: session);
  @override
  String? explainSql(String driver, String statement) => rust.explainSql(driver: driver, statement: statement);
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
    required bool neutraliseFormulas,
  }) => rust.exportDataset(
    handle: handle,
    sort: sort,
    filters: filters,
    search: search,
    columns: columns,
    dest: dest,
    format: format,
    overwrite: overwrite,
    neutraliseFormulas: neutraliseFormulas,
  );
  @override
  Future<ExportResultDto> exportSql(
    int session,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) =>
      rust.exportSql(session: session, sql: sql, dest: dest, format: format, overwrite: overwrite, neutraliseFormulas: neutraliseFormulas);
  @override
  Future<ExportResultDto> exportFromConnection(
    String id,
    String? database,
    String sql, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) => rust.exportFromConnection(
    id: id,
    database: database,
    sql: sql,
    dest: dest,
    format: format,
    overwrite: overwrite,
    neutraliseFormulas: neutraliseFormulas,
  );

  @override
  Future<List<DriverInfoDto>> listDrivers() => rust.listDrivers();
  @override
  Future<CredentialStatusDto> credentialStatus() => rust.credentialStatus();
  @override
  Future<CredentialStatusDto> createCredentialFile(String passphrase) => rust.createCredentialFile(passphrase: passphrase);
  @override
  Future<CredentialStatusDto> unlockCredentialFile(String passphrase) => rust.unlockCredentialFile(passphrase: passphrase);
  @override
  Future<CredentialStatusDto> lockCredentialFile() => rust.lockCredentialFile();
  @override
  Future<CredentialStatusDto> changeCredentialFilePassphrase(String newPassphrase) =>
      rust.changeCredentialFilePassphrase(newPassphrase: newPassphrase);
  @override
  Future<ConnectionTreeDto> connectionTree() => rust.connectionTree();
  @override
  Future<ConnectionProfileDto> saveConnection(SaveConnectionRequest request) => rust.saveConnection(request: request);
  @override
  Future<void> deleteConnection(String id) => rust.deleteConnection(id: id);
  @override
  Future<ConnectionProfileDto> duplicateConnection(String id) => rust.duplicateConnection(id: id);
  @override
  Future<void> setConnectionFavorite(String id, bool favorite) => rust.setConnectionFavorite(id: id, favorite: favorite);
  @override
  Future<void> moveConnection(String id, String? folderId) => rust.moveConnection(id: id, folderId: folderId);
  @override
  Future<ConnectionFolderDto> createConnectionFolder(String name, String? parentId) =>
      rust.createConnectionFolder(name: name, parentId: parentId);
  @override
  Future<void> renameConnectionFolder(String id, String name) => rust.renameConnectionFolder(id: id, name: name);
  @override
  Future<void> moveConnectionFolder(String id, String? parentId) => rust.moveConnectionFolder(id: id, parentId: parentId);
  @override
  Future<void> deleteConnectionFolder(String id) => rust.deleteConnectionFolder(id: id);
  @override
  Future<TestResultDto> testConnection(ConnectionSettingsDto settings, {String? password, String? profileId}) =>
      rust.testConnection(settings: settings, password: password, profileId: profileId);
  @override
  Future<ConnectResultDto> connect(String id, {String? password, bool savePassword = false, String passwordStore = 'os'}) =>
      rust.connect(id: id, password: password, savePassword: savePassword, passwordStore: passwordStore);
  @override
  Future<void> disconnect(String id) => rust.disconnect(id: id);
  @override
  Future<SessionInfoDto> reconnect(String id) => rust.reconnect(id: id);
  @override
  Future<SessionStatusDto> checkConnection(String id) => rust.checkConnection(id: id);
  @override
  Future<List<String>> listDatabases(String id) => rust.listDatabases(id: id);
  @override
  Future<List<String>> listSchemas(String id, String database) => rust.listSchemas(id: id, database: database);
  @override
  Future<List<DbObjectInfoDto>> listDbObjects(String id, String database, String? schema) =>
      rust.listDbObjects(id: id, database: database, schema: schema);
  @override
  Future<TableDetailsDto> describeDbObject(String id, String database, String? schema, String name) =>
      rust.describeDbObject(id: id, database: database, schema: schema, name: name);
  @override
  Future<RowSetDto> previewDbObject(String id, String database, String? schema, String name, int limit) =>
      rust.previewDbObject(id: id, database: database, schema: schema, name: name, limit: limit);
  @override
  Future<QueryResultDto> executeOnConnection(String id, String? database, String sql, int maxRows) =>
      rust.executeOnConnection(id: id, database: database, sql: sql, maxRows: maxRows);
  @override
  Future<List<String>> destructiveStatementKinds(String sql) => rust.destructiveStatementKinds(sql: sql);
  @override
  Future<void> cancelConnectionWork(String id) => rust.cancelConnectionWork(id: id);
  @override
  Future<ConnectionsExportResultDto> exportConnectionsFile(String dest, List<String> ids, {String? passphrase, required bool overwrite}) =>
      rust.exportConnectionsFile(dest: dest, ids: ids, passphrase: passphrase, overwrite: overwrite);
  @override
  Future<ConnectionsFileSummaryDto> inspectConnectionsFile(String path) => rust.inspectConnectionsFile(path: path);
  @override
  Future<ImportReportDto> importConnectionsFile(
    String path, {
    String? passphrase,
    required String passwordStore,
    bool acceptUnboundPasswords = false,
  }) => rust.importConnectionsFile(
    path: path,
    passphrase: passphrase,
    passwordStore: passwordStore,
    acceptUnboundPasswords: acceptUnboundPasswords,
  );

  @override
  Future<List<ModelSummaryDto>> listModels() => rust.listModels();
  @override
  Future<String> createModel(String name, String dialect) => rust.createModel(name: name, dialect: dialect);
  @override
  Future<String> loadModel(String id) => rust.loadModel(id: id);
  @override
  Future<void> saveModel(String modelJson) => rust.saveModel(modelJson: modelJson);
  @override
  Future<void> deleteModel(String id) => rust.deleteModel(id: id);
  @override
  Future<void> saveModelVersion(String modelJson, String label) => rust.saveModelVersion(modelJson: modelJson, label: label);
  @override
  Future<List<ModelVersionDto>> listModelVersions(String id) => rust.listModelVersions(id: id);
  @override
  Future<String> loadModelVersion(String path) => rust.loadModelVersion(path: path);
  @override
  Future<String> importModelFile(String path) => rust.importModelFile(path: path);
  @override
  Future<void> exportModelFile(String modelJson, String path) => rust.exportModelFile(modelJson: modelJson, path: path);
  @override
  Future<List<ModelIssueDto>> validateModel(String modelJson) => rust.validateModel(modelJson: modelJson);
  @override
  Future<DdlResultDto> generateModelDdl(String modelJson) => rust.generateModelDdl(modelJson: modelJson);
  @override
  Future<MigrationPlanDto> diffModelWithConnection(
    String modelJson,
    String connectionId,
    String database,
    String? schema, {
    bool dropMissingTables = false,
  }) => rust.diffModelWithConnection(
    modelJson: modelJson,
    connectionId: connectionId,
    database: database,
    schema: schema,
    dropMissingTables: dropMissingTables,
  );
  @override
  Future<List<RelationshipSuggestionDto>> suggestModelRelationships(String modelJson) =>
      rust.suggestModelRelationships(modelJson: modelJson);
  @override
  Future<String> autoLayoutModel(String modelJson) => rust.autoLayoutModel(modelJson: modelJson);
  @override
  Future<String> resolveModelManyToMany(String modelJson, String relationshipId) =>
      rust.resolveModelManyToMany(modelJson: modelJson, relationshipId: relationshipId);
  @override
  Future<ReverseResultDto> reverseEngineerModel(String connectionId, String database, String? schema, String name) =>
      rust.reverseEngineerModel(connectionId: connectionId, database: database, schema: schema, name: name);

  @override
  Future<List<PipelineSummaryDto>> listPipelines() => rust.listPipelines();

  @override
  Future<String> createPipeline(String name) => rust.createPipeline(name: name);

  @override
  Future<String> loadPipeline(String id) => rust.loadPipeline(id: id);

  @override
  Future<void> savePipeline(String pipelineJson) => rust.savePipeline(pipelineJson: pipelineJson);

  @override
  Future<void> deletePipeline(String id) => rust.deletePipeline(id: id);

  @override
  Future<String> importPipelineFile(String path) => rust.importPipelineFile(path: path);

  @override
  Future<void> exportPipelineFile(String pipelineJson, String path) => rust.exportPipelineFile(pipelineJson: pipelineJson, path: path);

  @override
  Future<List<PipelineIssueDto>> validatePipeline(String pipelineJson) => rust.validatePipeline(pipelineJson: pipelineJson);

  @override
  Future<List<RunReviewItemDto>> pipelineRunReview(String pipelineJson) => rust.pipelineRunReview(pipelineJson: pipelineJson);

  @override
  Future<void> approvePipelineActivities(List<String> fingerprints) => rust.approvePipelineActivities(fingerprints: fingerprints);

  @override
  Future<int> startPipelineRun(String pipelineJson, {int? resumeFrom}) =>
      rust.startPipelineRun(pipelineJson: pipelineJson, resumeFrom: resumeFrom);

  @override
  Future<void> cancelPipelineRun(int runId) => rust.cancelPipelineRun(runId: runId);

  @override
  Future<List<PipelineRunDto>> pipelineRuns(String pipelineId, {int limit = 50}) => rust.pipelineRuns(pipelineId: pipelineId, limit: limit);

  @override
  Future<List<ActivityAttemptDto>> pipelineRunAttempts(int runId) => rust.pipelineRunAttempts(runId: runId);

  @override
  Future<GitStatusDto> gitStatus() => rust.gitStatus();
  @override
  Future<GitStatusDto> gitInit(String branch) => rust.gitInit(branch: branch);
  @override
  Future<void> gitSetIdentity(String name, String email) => rust.gitSetIdentity(name: name, email: email);
  @override
  Future<void> gitStage(List<String> paths) => rust.gitStage(paths: paths);
  @override
  Future<void> gitStageAll() => rust.gitStageAll();
  @override
  Future<void> gitUnstage(List<String> paths) => rust.gitUnstage(paths: paths);
  @override
  Future<void> gitDiscard(List<String> paths) => rust.gitDiscard(paths: paths);
  @override
  Future<GitDiffDto> gitDiff(String path, {required bool staged}) => rust.gitDiff(path: path, staged: staged);
  @override
  Future<List<GitFindingDto>> gitScanStaged() => rust.gitScanStaged();
  @override
  Future<GitCommitResultDto> gitCommit(String message, {required bool acceptWarnings}) =>
      rust.gitCommit(message: message, acceptWarnings: acceptWarnings);
  @override
  Future<List<GitCommitDto>> gitLog({String? rev, int skip = 0, int limit = 100}) => rust.gitLog(rev: rev, skip: skip, limit: limit);
  @override
  Future<List<GitChangedFileDto>> gitCommitFiles(String id) => rust.gitCommitFiles(id: id);
  @override
  Future<GitDiffDto> gitCommitDiff(String id, String path) => rust.gitCommitDiff(id: id, path: path);
  @override
  Future<List<GitBranchDto>> gitBranches() => rust.gitBranches();
  @override
  Future<void> gitCreateBranch(String name, {String? from, bool checkout = true}) =>
      rust.gitCreateBranch(name: name, from: from, checkout: checkout);
  @override
  Future<void> gitCheckout(String name) => rust.gitCheckout(name: name);
  @override
  Future<void> gitDeleteBranch(String name, {bool force = false}) => rust.gitDeleteBranch(name: name, force: force);
  @override
  Future<GitMergeDto> gitMerge(String branch) => rust.gitMerge(branch: branch);
  @override
  Future<GitConflictDto> gitConflict(String path) => rust.gitConflict(path: path);
  @override
  Future<void> gitResolve(String path, String how) => rust.gitResolve(path: path, how: how);
  @override
  Future<void> gitAbortMerge() => rust.gitAbortMerge();
  @override
  Future<List<GitStashDto>> gitStashes() => rust.gitStashes();
  @override
  Future<void> gitStashSave(String message, {bool includeUntracked = true}) =>
      rust.gitStashSave(message: message, includeUntracked: includeUntracked);
  @override
  Future<void> gitStashApply(int index, {required bool pop}) => rust.gitStashApply(index: index, pop: pop);
  @override
  Future<void> gitStashDrop(int index) => rust.gitStashDrop(index: index);
  @override
  Future<void> gitAddRemote(String name, String url) => rust.gitAddRemote(name: name, url: url);
  @override
  Future<void> gitRemoveRemote(String name) => rust.gitRemoveRemote(name: name);
  @override
  Future<void> gitSetToken(String url, String token, String store) => rust.gitSetToken(url: url, token: token, store: store);
  @override
  Future<void> gitForgetToken(String url) => rust.gitForgetToken(url: url);
  @override
  bool gitGithubSignInAvailable() => rust.gitGithubSignInAvailable();
  @override
  Future<GithubSignInDto> gitGithubStartSignIn() => rust.gitGithubStartSignIn();
  @override
  Future<GithubSignInPollDto> gitGithubPollSignIn(String store) => rust.gitGithubPollSignIn(store: store);
  @override
  Future<void> gitGithubCancelSignIn() => rust.gitGithubCancelSignIn();
  @override
  Future<String> gitClone(String url, String dest) => rust.gitClone(url: url, dest: dest);
  @override
  Future<void> gitFetch(String remote) => rust.gitFetch(remote: remote);
  @override
  Future<GitMergeDto> gitPull(String remote) => rust.gitPull(remote: remote);
  @override
  Future<GitPushPreviewDto> gitPushPreview(String remote, String branch) => rust.gitPushPreview(remote: remote, branch: branch);
  @override
  Future<GitPushResultDto> gitPush(String remote, String branch, {required bool acceptWarnings}) =>
      rust.gitPush(remote: remote, branch: branch, acceptWarnings: acceptWarnings);

  @override
  Future<List<WarehouseInfoDto>> warehouseList() => rust.warehouseList();
  @override
  Future<WarehouseInfoDto> warehouseCreate(String name) => rust.warehouseCreate(name: name);
  @override
  Future<String> warehouseRetire(String name) => rust.warehouseRetire(name: name);
  @override
  Future<List<String>> warehouseSchemas(String name) => rust.warehouseSchemas(name: name);
  @override
  Future<List<WarehouseObjectDto>> warehouseObjects(String name) => rust.warehouseObjects(name: name);
  @override
  Future<List<WarehouseColumnDto>> warehouseColumns(String name, String schema, String object) =>
      rust.warehouseColumns(name: name, schema: schema, object: object);
  @override
  Future<WarehousePreviewDto> warehousePreview(String name, String schema, String object, int limit) =>
      rust.warehousePreview(name: name, schema: schema, object: object, limit: limit);
  @override
  Future<int> warehouseCount(String name, String schema, String object) => rust.warehouseCount(name: name, schema: schema, object: object);
  @override
  Future<SqlResultDto> warehouseQuery(String name, String sql, int maxRows) => rust.warehouseQuery(name: name, sql: sql, maxRows: maxRows);
  @override
  Future<void> warehouseCancel(String name) => rust.warehouseCancel(name: name);
  @override
  Future<void> warehouseCreateSchema(String name, String schema) => rust.warehouseCreateSchema(name: name, schema: schema);
  @override
  Future<void> warehouseDropSchema(String name, String schema) => rust.warehouseDropSchema(name: name, schema: schema);
  @override
  Future<int> warehouseCreateTable(String name, String schema, String table, String sql) =>
      rust.warehouseCreateTable(name: name, schema: schema, table: table, sql: sql);
  @override
  Future<void> warehouseCreateView(String name, String schema, String view, String sql) =>
      rust.warehouseCreateView(name: name, schema: schema, view: view, sql: sql);
  @override
  Future<String> warehouseDropObject(String name, String schema, String object) =>
      rust.warehouseDropObject(name: name, schema: schema, object: object);
  @override
  Future<WarehouseObjectDto> warehouseRegisterExternal(
    String name,
    String schema,
    String object, {
    required String location,
    required String format,
    required bool hivePartitioning,
  }) => rust.warehouseRegisterExternal(
    name: name,
    schema: schema,
    object: object,
    location: location,
    format: format,
    hivePartitioning: hivePartitioning,
  );
  @override
  Future<WarehouseLoadReportDto> warehouseLoad(String name, WarehouseLoadRequestDto req) => rust.warehouseLoad(name: name, req: req);
  @override
  Future<WarehouseScd2ReportDto> warehouseScd2(String name, WarehouseScd2RequestDto req) => rust.warehouseScd2(name: name, req: req);
  @override
  Future<List<WarehouseLoadDto>> warehouseHistory(String name, {int limit = 100}) => rust.warehouseHistory(name: name, limit: limit);
  @override
  Future<WarehouseBackupDto> warehouseBackup(String name) => rust.warehouseBackup(name: name);
  @override
  Future<List<WarehouseBackupDto>> warehouseBackups(String name) => rust.warehouseBackups(name: name);
  @override
  Future<WarehouseBackupDto> warehouseRestore(String name, String backupId) => rust.warehouseRestore(name: name, backupId: backupId);
  @override
  Future<void> warehouseDeleteBackup(String name, String backupId) => rust.warehouseDeleteBackup(name: name, backupId: backupId);
  @override
  Future<WarehouseUsageDto> warehouseUsage(String name) => rust.warehouseUsage(name: name);

  @override
  Future<List<RecipeSummaryDto>> listRecipes() => rust.listRecipes();
  @override
  Future<String> createRecipe(String name, String sourceJson) => rust.createRecipe(name: name, sourceJson: sourceJson);

  @override
  Future<List<String>> recipeSourceSheets(String path) => rust.recipeSourceSheets(path: path);
  @override
  Future<String> newRecipeSource(String path, {String? sheet}) => rust.newRecipeSource(path: path, sheet: sheet);

  @override
  Future<String> newRecipeTableSource(String connectionId, String database, String? schema, String table) =>
      rust.newRecipeTableSource(connectionId: connectionId, database: database, schema: schema, table: table);

  @override
  Future<List<StagedSourceDto>> prepReloadSources(int session, String recipeJson) =>
      rust.prepReloadSources(sessionId: session, recipeJson: recipeJson);
  @override
  Future<String> loadRecipe(String id) => rust.loadRecipe(id: id);
  @override
  Future<void> saveRecipe(String recipeJson) => rust.saveRecipe(recipeJson: recipeJson);
  @override
  Future<void> deleteRecipe(String id) => rust.deleteRecipe(id: id);
  @override
  Future<String> importRecipeFile(String path) => rust.importRecipeFile(path: path);
  @override
  Future<void> exportRecipeFile(String recipeJson, String path) => rust.exportRecipeFile(recipeJson: recipeJson, path: path);
  @override
  Future<List<PrepStepStateDto>> prepAnalyze(int session, String recipeJson) =>
      rust.prepAnalyze(sessionId: session, recipeJson: recipeJson);
  @override
  Future<SqlResultDto> prepPreview(int session, String recipeJson, int step, int limit) =>
      rust.prepPreview(sessionId: session, recipeJson: recipeJson, step: step, limit: limit);
  @override
  Future<int> prepCount(int session, String recipeJson, int step) => rust.prepCount(sessionId: session, recipeJson: recipeJson, step: step);
  @override
  Future<String> prepSql(String recipeJson, int step) => rust.prepSql(recipeJson: recipeJson, step: step);
  @override
  Future<ExportResultDto> prepRunToFile(
    int session,
    String recipeJson, {
    required String dest,
    required ExportFormatDto format,
    required bool overwrite,
    required bool neutraliseFormulas,
  }) => rust.prepRunToFile(
    sessionId: session,
    recipeJson: recipeJson,
    dest: dest,
    format: format,
    overwrite: overwrite,
    neutraliseFormulas: neutraliseFormulas,
  );

  @override
  Future<PythonStatusDto> pythonStatus() => rust.pythonStatus();
  @override
  Future<PythonStatusDto> pythonSetInterpreter(String? path) => rust.pythonSetInterpreter(path: path);

  @override
  Future<PythonStatusDto> pythonSetLimits({BigInt? memoryMb, BigInt? cpuSecs}) =>
      rust.pythonSetLimits(memoryMb: memoryMb, cpuSecs: cpuSecs);

  @override
  Future<PythonStatusDto> pythonSetBlockNetwork(bool blocked) => rust.pythonSetBlockNetwork(blocked: blocked);
  @override
  Future<List<PythonEnvDto>> pythonEnvs() => rust.pythonEnvs();
  @override
  Future<PythonEnvDto> pythonEnvCreate(String name, {required bool inherit}) => rust.pythonEnvCreate(name: name, inherit: inherit);
  @override
  Future<List<PythonPackageDto>> pythonEnvPackages(String name) => rust.pythonEnvPackages(name: name);
  @override
  Future<String> pythonEnvInstall(
    String name, {
    List<String> wheels = const <String>[],
    String? requirements,
    List<String> findLinks = const <String>[],
  }) => rust.pythonEnvInstall(name: name, wheels: wheels, requirements: requirements, findLinks: findLinks);
  @override
  Future<void> pythonEnvUninstall(String name, String package) => rust.pythonEnvUninstall(name: name, package: package);
  @override
  Future<void> pythonEnvExport(String name, String path) => rust.pythonEnvExport(name: name, path: path);
  @override
  Future<String> pythonEnvRetire(String name) => rust.pythonEnvRetire(name: name);
  @override
  Future<List<NotebookSummaryDto>> notebooksList() => rust.notebooksList();
  @override
  Future<NotebookDocDto> notebookCreate(String name) => rust.notebookCreate(name: name);
  @override
  Future<NotebookDocDto> notebookOpen(String path) => rust.notebookOpen(path: path);
  @override
  Future<NotebookSavedDto> notebookSave(NotebookDocDto notebook) => rust.notebookSave(notebook: notebook);
  @override
  Future<void> notebookTrust(NotebookDocDto notebook) => rust.notebookTrust(notebook: notebook);

  @override
  Future<List<ScriptSummaryDto>> scriptsList() => rust.scriptsList();

  @override
  Future<ScriptDocDto> scriptOpen(String path) => rust.scriptOpen(path: path);

  @override
  Future<void> scriptTrust(String path, String shown) => rust.scriptTrust(path: path, shown: shown);
  @override
  Future<NotebookDocDto> notebookImport(String source) => rust.notebookImport(source: source);
  @override
  Future<String> notebookDelete(String path) => rust.notebookDelete(path: path);
  @override
  Future<KernelDto> kernelStart(String notebook, {String? environment}) => rust.kernelStart(notebook: notebook, environment: environment);
  @override
  Future<KernelDto> kernelRestart(int id) => rust.kernelRestart(id: id);
  @override
  Future<void> kernelInterrupt(int id) => rust.kernelInterrupt(id: id);
  @override
  Future<void> kernelShutdown(int id) => rust.kernelShutdown(id: id);
  @override
  Future<bool> kernelAlive(int id) => rust.kernelAlive(id: id);
  @override
  Future<void> kernelInputReply(int id, String value) => rust.kernelInputReply(id: id, value: value);
  @override
  Stream<CellEventDto> kernelExecute(int id, String code, {String? warehouse, String paramsJson = '{}'}) =>
      rust.kernelExecute(id: id, code: code, warehouse: warehouse, paramsJson: paramsJson);
  @override
  Future<SqlCellResultDto> notebookRunSql(String notebook, String? warehouse, String sql) =>
      rust.notebookRunSql(notebook: notebook, warehouse: warehouse, sql: sql);

  @override
  Future<CatalogScanDto> catalogRefresh() => rust.catalogRefresh();
  @override
  Future<CatalogScanDto> catalogScanConnection(String id, {String? database, int maxObjects = 1000}) =>
      rust.catalogScanConnection(id: id, database: database, maxObjects: maxObjects);
  @override
  Future<CatalogSearchDto> catalogSearch(String query, CatalogFilterDto filter, {int limit = 500}) =>
      rust.catalogSearch(query: query, filterDto: filter, limit: limit);
  @override
  Future<CatalogAssetDto> catalogAsset(String key) => rust.catalogAsset(key: key);
  @override
  Future<CatalogAssetDto> catalogSaveAnnotation(String key, CatalogAnnotationDto annotation) =>
      rust.catalogSaveAnnotation(key: key, annotation: annotation);
  @override
  Future<CatalogAssetDto> catalogReviewDrift(String key) => rust.catalogReviewDrift(key: key);
  @override
  Future<CatalogAssetDto> catalogMoveAnnotation(String from, String to) => rust.catalogMoveAnnotation(from: from, to: to);
  @override
  Future<void> catalogForget(String key) => rust.catalogForget(key: key);
  @override
  Future<List<CatalogTermDto>> catalogGlossary() => rust.catalogGlossary();
  @override
  Future<CatalogTermDto> catalogSaveTerm(CatalogTermDto term) => rust.catalogSaveTerm(term: term);
  @override
  Future<void> catalogDeleteTerm(String id) => rust.catalogDeleteTerm(id: id);
  @override
  Future<List<CatalogSourceDto>> catalogSources() => rust.catalogSources();

  @override
  Future<LineageGraphDto> lineageGraph(String focus, {int up = 2, int down = 2, bool rebuild = false}) =>
      rust.lineageGraph(focus: focus, up: up, down: down, rebuild: rebuild);
  @override
  Future<LineageDeclaredDto> lineageDeclared(String key) => rust.lineageDeclared(key: key);
  @override
  Future<LineageDeclaredDto> lineageDeclare(String key, List<String> upstream, List<String> downstream) =>
      rust.lineageDeclare(key: key, upstream: upstream, downstream: downstream);

  @override
  Future<List<QualityRuleDto>> qualityRules({String? asset}) => rust.qualityRules(asset: asset);
  @override
  Future<QualityRuleDto> qualitySaveRule(QualityRuleDto rule) => rust.qualitySaveRule(rule: rule);
  @override
  Future<void> qualityDeleteRule(String id) => rust.qualityDeleteRule(id: id);
  @override
  Future<QualityRuleDto> qualitySetEnabled(String id, bool enabled) => rust.qualitySetEnabled(id: id, enabled: enabled);
  @override
  Future<QualityRuleDto> qualityApprove(QualityRuleDto reviewed) => rust.qualityApprove(reviewed: reviewed);
  @override
  Future<QualityRunDto> qualityRun({String? asset, List<String> ruleIds = const <String>[]}) =>
      rust.qualityRun(asset: asset, ruleIds: ruleIds);
  @override
  Future<void> qualityCancel() => rust.qualityCancel();
  @override
  Future<List<QualityScorecardDto>> qualityScorecards() => rust.qualityScorecards();
  @override
  Future<List<QualityTrendPointDto>> qualityTrend({String? asset, int limit = 30}) => rust.qualityTrend(asset: asset, limit: limit);
  @override
  Future<List<QualityResultDto>> qualityHistory(String ruleId, {int limit = 20}) => rust.qualityHistory(ruleId: ruleId, limit: limit);

  @override
  Future<BackgroundRuntimeDto> backgroundRuntimeStatus() => rust.backgroundRuntimeStatus();

  @override
  Future<List<AuditEntryDto>> auditList({String? category, String? text, int? beforeId, int limit = 200}) =>
      rust.auditList(category: category, text: text, beforeId: beforeId, limit: limit);

  @override
  Future<AuditVerificationDto> auditVerify() => rust.auditVerify();

  @override
  Future<int> auditExport(String dest, {bool overwrite = false}) async =>
      (await rust.auditExport(dest: dest, overwrite: overwrite)).toInt();

  @override
  Future<BackgroundRuntimeDto> installBackgroundRuntime() => rust.installBackgroundRuntime();

  @override
  Future<BackgroundRuntimeDto> removeBackgroundRuntime() => rust.removeBackgroundRuntime();

  @override
  Future<BackgroundRuntimeDto> stopBackgroundRuntime() => rust.stopBackgroundRuntime();

  @override
  Future<List<String>> unattendedConnections() => rust.unattendedConnections();

  @override
  Future<void> setUnattendedConnection(String id, bool allowed) => rust.setUnattendedConnection(id: id, allowed: allowed);

  @override
  Future<SchedulerStatusDto> schedulerStart() => rust.schedulerStart();
  @override
  Future<void> schedulerStop() => rust.schedulerStop();
  @override
  Future<SchedulerStatusDto> schedulerStatus() => rust.schedulerStatus();
  @override
  Future<List<TriggerDto>> schedulerTriggers() => rust.schedulerTriggers();
  @override
  Future<String> schedulerSaveTrigger({
    String? id,
    required String name,
    required String definitionJson,
    required bool enabled,
    required String pipelineId,
    int maxConcurrent = 1,
    String sourceCommit = '',
  }) => rust.schedulerSaveTrigger(
    id: id,
    name: name,
    definitionJson: definitionJson,
    enabled: enabled,
    pipelineId: pipelineId,
    maxConcurrent: maxConcurrent,
    sourceCommit: sourceCommit,
  );
  @override
  Future<void> schedulerSetEnabled(String id, bool enabled) => rust.schedulerSetEnabled(id: id, enabled: enabled);
  @override
  Future<List<RunReviewItemDto>> schedulerReviewPipeline(String pipelineId, {String sourceCommit = ''}) =>
      rust.schedulerReviewPipeline(pipelineId: pipelineId, sourceCommit: sourceCommit);
  @override
  Future<void> schedulerDeleteTrigger(String id) => rust.schedulerDeleteTrigger(id: id);
  @override
  Future<int> schedulerRunNow(String id) async => (await rust.schedulerRunNow(id: id)).toInt();
  @override
  Future<int> schedulerRaiseEvent(String name) async => (await rust.schedulerRaiseEvent(name: name)).toInt();
  @override
  Future<int> schedulerCancelRuns(String id) => rust.schedulerCancelRuns(id: id);
  @override
  Future<List<OccurrenceDto>> schedulerHistory(String id, {int limit = 100}) => rust.schedulerHistory(id: id, limit: limit);
  @override
  Future<List<SchedulerEventDto>> schedulerEvents({String? triggerId, int limit = 100}) =>
      rust.schedulerEvents(triggerId: triggerId, limit: limit);
  @override
  Future<List<PreviewDto>> schedulerPreview(String definitionJson, {int count = 5}) =>
      rust.schedulerPreview(definitionJson: definitionJson, count: count);
  @override
  Future<List<String>> schedulerTimezones() => rust.schedulerTimezones();

  @override
  Future<List<CalendarEntryDto>> schedulerCalendar({int days = 7}) => rust.schedulerCalendar(days: days);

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
