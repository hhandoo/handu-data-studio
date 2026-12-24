import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

import '../app/app_controller.dart';
import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import '../explorer/explorer_tabs.dart' show ExportCancelled;

/// Where a SQL Studio tab runs its statements.
sealed class SqlTarget {
  const SqlTarget();

  /// History / saved-query target: `local-duckdb` or the connection id.
  String get key;
}

/// The tab's own in-memory DuckDB session (local files, no network).
class LocalTarget extends SqlTarget {
  const LocalTarget();

  @override
  String get key => localDuckDbTarget;

  @override
  bool operator ==(Object other) => other is LocalTarget;

  @override
  int get hashCode => 0;
}

/// An open connection from the Connection Manager.
class ConnectionTarget extends SqlTarget {
  const ConnectionTarget(this.profileId);

  final String profileId;

  @override
  String get key => profileId;

  @override
  bool operator ==(Object other) => other is ConnectionTarget && other.profileId == profileId;

  @override
  int get hashCode => profileId.hashCode;
}

enum StatementStatus { pending, running, ok, error, cancelled, skipped }

/// One statement of a run and what it produced.
class StatementRun extends ChangeNotifier {
  StatementRun({required this.sql, required this.offset, this.isPlan = false});

  final String sql;

  /// Where the statement starts in the editor text when the run began.
  final int offset;

  /// An EXPLAIN run: the result is a plan.
  final bool isPlan;

  StatementStatus status = StatementStatus.pending;
  RowSetDto? rows;
  bool truncated = false;
  int? rowsAffected;
  int elapsedMs = 0;
  String? error;
  PagedGridSource? source;

  bool get returnsRows => rows != null && rows!.columns.isNotEmpty;

  /// The statement's first line, for result tabs and lists.
  String get title {
    final line = sql.trim().split('\n').firstWhere((String l) => l.trim().isNotEmpty && !l.trim().startsWith('--'), orElse: () => sql);
    final t = line.trim();
    return t.length > 40 ? '${t.substring(0, 40)}…' : t;
  }

  void _setRows(RowSetDto r) {
    rows = r;
    source?.dispose();
    final data = r.rows;
    source = r.columns.isEmpty
        ? null
        : PagedGridSource(
            columns: r.columns.map((ColumnDto c) => GridColumn(name: c.name, dataType: c.dataType)).toList(),
            rowCount: data.length,
            // Results are bounded by the tab's row limit; pages come from memory.
            loader: (int offset, int limit) async => GridPage(
              offset: offset,
              rows: data.sublist(offset.clamp(0, data.length), (offset + limit).clamp(0, data.length)),
              totalRows: data.length,
            ),
          );
  }

  @override
  void dispose() {
    source?.dispose();
    super.dispose();
  }
}

/// How much of the editor a run covers.
enum RunScope {
  /// The selection if there is one, else the statement at the cursor.
  current,

  /// Every statement in the editor (or the selection).
  script,
}

/// Row limits offered for results.
const List<int> sqlRowLimits = <int>[100, 1000, 10000, 100000];

/// Session ids for SQL Studio's DuckDB sessions, apart from the Data
/// Explorer consoles' (which count up from 1).
const int _localSessionBase = 1 << 20;

/// One SQL Studio editor tab.
class SqlStudioTab extends ChangeNotifier {
  SqlStudioTab._(
    this._owner, {
    required this.id,
    required this.title,
    required SqlTarget target,
    required this.localSession,
    String sql = '',
  }) : // A private field cannot be a named initializing formal.
       // ignore: prefer_initializing_formals
       _target = target,
       editor = SqlEditingController(text: sql) {
    editor
      ..dialect = dialect
      ..addListener(_onEdit);
  }

  final SqlStudioController _owner;
  final String id;
  String title;

  /// The DuckDB session used when the target is [LocalTarget].
  final int localSession;
  final SqlEditingController editor;
  SqlTarget _target;
  SqlTarget get target => _target;

  /// The saved query this tab edits, if any, and its text when last saved.
  String? savedQueryId;
  String? _savedSql;

  int maxRows = 10000;
  bool running = false;
  DateTime? runStartedAt;
  bool _cancelRequested = false;
  bool _closed = false;
  bool exporting = false;
  bool _exportCancelled = false;
  SqlTarget? _exportTarget;

  /// The statements of the last run, in order.
  final List<StatementRun> runs = <StatementRun>[];
  int activeRun = 0;

  /// What completion knows about the target. Columns load lazily.
  SqlCatalog catalog = SqlCatalog.empty;
  bool catalogLoading = false;
  String? catalogError;
  final Set<String> _describing = <String>{};
  String _lastText = '';

  Engine get _engine => _owner.engine;
  bool get isClosed => _closed;

  /// Unsaved changes relative to the saved query (or any text, when the tab
  /// is not a saved query).
  bool get dirty => savedQueryId == null ? editor.text.trim().isNotEmpty : editor.text != _savedSql;

  StatementRun? get currentRun => runs.isEmpty ? null : runs[activeRun.clamp(0, runs.length - 1)];

  /// The open session of a connection target, or null (local, or closed).
  SessionInfoDto? get session => switch (_target) {
    ConnectionTarget(:final profileId) => _owner.connections.sessions[profileId],
    LocalTarget() => null,
  };

  /// Driver token for EXPLAIN and identifier quoting.
  String? get driver => switch (_target) {
    LocalTarget() => 'duckdb',
    ConnectionTarget() => session?.driver,
  };

  /// Functions for signature help: the curated built-ins of the driver,
  /// plus the database's own functions where the connector reports their
  /// arguments (PostgreSQL).
  List<SqlFunctionSignature> get functions => <SqlFunctionSignature>[...builtinSqlFunctions(driver), ...catalog.functions];

  /// The lexical rules of the target database: statements are split,
  /// checked, formatted and highlighted as that database reads them.
  SqlDialect get dialect => SqlDialect.forDriver(driver);

  SqlIdentifierQuote get quoteStyle =>
      driver == 'mysql' || driver == 'mariadb' ? SqlIdentifierQuote.backtick : SqlIdentifierQuote.doubleQuote;

  /// Why the tab cannot run right now, or null.
  String? get unavailableReason => switch (_target) {
    LocalTarget() => null,
    ConnectionTarget(:final profileId) =>
      _owner.connections.sessions.containsKey(profileId)
          ? null
          : '${_owner.connections.profile(profileId)?.name ?? 'This connection'} is not open. Connect it in Connections.',
  };

  String get targetLabel => switch (_target) {
    LocalTarget() => 'Local DuckDB',
    ConnectionTarget(:final profileId) => _owner.connections.profile(profileId)?.name ?? 'Closed connection',
  };

  void _onEdit() {
    if (editor.text != _lastText) {
      _lastText = editor.text;
      notifyListeners(); // dirty flag
    }
  }

  void setTarget(SqlTarget t) {
    if (t == _target || running) {
      return;
    }
    _target = t;
    editor.dialect = dialect;
    catalog = SqlCatalog.empty;
    catalogError = null;
    notifyListeners();
    unawaited(loadCatalog());
  }

  void setMaxRows(int v) {
    maxRows = v;
    notifyListeners();
  }

  void selectRun(int i) {
    activeRun = i.clamp(0, runs.isEmpty ? 0 : runs.length - 1);
    notifyListeners();
  }

  /// The statements a run of [scope] covers, with their offsets.
  List<(String, int)> statementsFor(RunScope scope) {
    final text = editor.text;
    final sel = editor.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final start = sel.start;
      final inner = splitSqlStatements(sel.textInside(text), dialect: dialect);
      return inner.map((SqlStatement s) => (s.text, start + s.start)).toList();
    }
    final all = splitSqlStatements(text, dialect: dialect);
    if (scope == RunScope.script) {
      return all.map((SqlStatement s) => (s.text, s.start)).toList();
    }
    final at = statementAt(all, sel.isValid ? sel.baseOffset : text.length);
    return at == null ? const <(String, int)>[] : <(String, int)>[(at.text, at.start)];
  }

  /// Statement kinds that, on the tab's own in-memory DuckDB session, read
  /// or write files on this computer or fetch and load extensions.
  static const Set<String> _localFileKinds = <String>{'COPY', 'EXPORT', 'IMPORT', 'ATTACH', 'INSTALL', 'LOAD'};

  /// Statements of a run are being checked (and maybe confirmed).
  bool _checking = false;

  /// Runs on this target are checked before they start. On a writable
  /// server connection, statements that may drop, empty or change data or
  /// structure run only after the user confirms them; when the check cannot
  /// tell, it asks ([sqlChangeKinds]). On Local DuckDB (an in-memory
  /// database) only statements that use files or extensions
  /// ([_localFileKinds]) ask. With no page to ask (`confirmChanges` unset)
  /// they are refused.
  bool get _confirmsChanges => switch (_target) {
    LocalTarget() => true,
    ConnectionTarget() => !(session?.readOnly ?? true),
  };

  /// The kinds of the statements in [statements] that need confirmation on
  /// this target, as the editor reads them for the tab's dialect.
  Set<String> _editorKinds(List<(String, int)> statements) {
    final kinds = <String>{for (final s in statements) ...sqlChangeKinds(s.$1, dialect: dialect)};
    return switch (_target) {
      LocalTarget() => kinds.intersection(_localFileKinds),
      ConnectionTarget() => (session?.readOnly ?? true) ? <String>{} : kinds,
    };
  }

  /// [_editorKinds] and, on a server connection, the engine's reading too,
  /// which follows every engine's lexical rules: a statement the editor
  /// takes for a comment or a string (a `--` comment ended by a carriage
  /// return, a MySQL backslash escape) is still found. The engine reports
  /// only statements that change data or structure, never the file and
  /// extension statements Local DuckDB asks about, so it is not asked there.
  Future<Set<String>> _changeKinds(List<(String, int)> statements) async {
    final kinds = _editorKinds(statements);
    if (_target is ConnectionTarget) {
      for (final s in statements) {
        kinds.addAll(await _engine.destructiveStatementKinds(s.$1));
      }
    }
    return kinds;
  }

  Future<bool> _confirmChanges(List<(String, int)> statements, Set<String> kinds) async {
    final confirm = _owner.confirmChanges;
    final local = _target is LocalTarget;
    if (confirm == null) {
      _owner.app.notify(
        local
            ? 'Statements that use files need confirmation; open SQL Studio to run them.'
            : 'Statements that change the database need confirmation; open SQL Studio to run them.',
        isError: true,
      );
      return false;
    }
    final n = statements.length;
    final what =
        '${n == 1 ? 'This statement' : 'These $n statements'} will run on $targetLabel and include ${(kinds.toList()..sort()).join(', ')}.';
    final ok = await confirm(
      local ? 'Use files on this computer?' : 'Change the database?',
      local
          ? '$what They can read or write files on this computer, or fetch and load extensions.'
          : '$what This cannot be undone from here.',
    );
    return ok && !_closed;
  }

  /// Runs statements one by one in the target's session, stopping at the
  /// first error. Each statement gets its own result.
  Future<void> run([RunScope scope = RunScope.current]) => _execute(statementsFor(scope), plan: false);

  /// Shows the plan of the current statement without running it.
  Future<void> explain() async {
    final stmts = statementsFor(RunScope.current);
    if (stmts.length != 1) {
      _owner.app.notify('Put the cursor in one statement (or select it) to see its plan.', isError: true);
      return;
    }
    final d = driver;
    final sql = d == null ? null : _engine.explainSql(d, stmts.single.$1);
    if (sql == null) {
      _owner.app.notify('There is no plan for this statement here: EXPLAIN covers SELECT, INSERT, UPDATE and DELETE.', isError: true);
      return;
    }
    await _execute(<(String, int)>[(sql, stmts.single.$2)], plan: true);
  }

  Future<void> _execute(List<(String, int)> statements, {required bool plan}) async {
    if (running || _checking || statements.isEmpty) {
      return;
    }
    final reason = unavailableReason;
    if (reason != null) {
      _owner.app.notify(reason, isError: true);
      return;
    }
    if (!plan && _confirmsChanges && !(_target is LocalTarget && _editorKinds(statements).isEmpty)) {
      // A second run cannot start while this one is being checked.
      _checking = true;
      try {
        final Set<String> kinds;
        try {
          kinds = await _changeKinds(statements);
        } catch (e) {
          if (!_closed) {
            _owner.app.notify('The statements could not be checked before they run: ${describeError(e)}', isError: true);
          }
          return;
        }
        if (_closed || (kinds.isNotEmpty && !await _confirmChanges(statements, kinds))) {
          return;
        }
      } finally {
        _checking = false;
      }
    }
    for (final r in runs) {
      r.dispose();
    }
    runs
      ..clear()
      ..addAll(statements.map(((String, int) s) => StatementRun(sql: s.$1, offset: s.$2, isPlan: plan)));
    activeRun = 0;
    running = true;
    _cancelRequested = false;
    runStartedAt = DateTime.now();
    notifyListeners();
    final target = _target;
    try {
      for (var i = 0; i < runs.length; i++) {
        final r = runs[i];
        if (_closed) {
          return;
        }
        if (_cancelRequested) {
          r.status = StatementStatus.skipped;
          continue;
        }
        r.status = StatementStatus.running;
        activeRun = i;
        notifyListeners();
        try {
          switch (target) {
            case LocalTarget():
              final out = await _engine.runSql(localSession, r.sql, maxRows);
              if (out.cancelled) {
                r.status = StatementStatus.cancelled;
                _cancelRequested = true;
                break;
              }
              r
                ..truncated = out.truncated
                ..elapsedMs = out.elapsedMs.toInt()
                .._setRows(out.result)
                ..status = StatementStatus.ok;
            case ConnectionTarget(:final profileId):
              final out = await _engine.executeOnConnection(profileId, session?.currentDatabase, r.sql, maxRows);
              r
                ..truncated = out.truncated
                ..elapsedMs = out.elapsedMs.toInt()
                ..rowsAffected = out.rowsAffected?.toInt()
                .._setRows(out.result)
                ..status = StatementStatus.ok;
          }
        } catch (e) {
          if (_closed) {
            return;
          }
          r
            ..status = _cancelRequested ? StatementStatus.cancelled : StatementStatus.error
            ..error = describeError(e);
          // Stop at the first failure; later statements may depend on it.
          for (final rest in runs.skip(i + 1)) {
            rest.status = StatementStatus.skipped;
          }
          break;
        }
      }
      // Show the last result that returned rows, else the failing one.
      final failed = runs.indexWhere((StatementRun r) => r.status == StatementStatus.error || r.status == StatementStatus.cancelled);
      if (failed >= 0) {
        activeRun = failed;
      } else {
        final withRows = runs.lastIndexWhere((StatementRun r) => r.returnsRows);
        activeRun = withRows >= 0 ? withRows : runs.length - 1;
      }
    } finally {
      if (!_closed) {
        running = false;
        runStartedAt = null;
        notifyListeners();
        unawaited(_owner.loadHistory());
        // DDL may have changed what completion should offer.
        if (runs.any((StatementRun r) => r.status == StatementStatus.ok && !r.returnsRows)) {
          unawaited(loadCatalog());
        }
      }
    }
  }

  /// Stops the running statement; the statements after it are skipped.
  Future<void> cancel() async {
    if (!running) {
      return;
    }
    _cancelRequested = true;
    notifyListeners();
    switch (_target) {
      case LocalTarget():
        await _engine.cancelSql(localSession);
      case ConnectionTarget(:final profileId):
        await _engine.cancelConnectionWork(profileId);
    }
  }

  /// Reformat the selection, or the whole text when nothing is selected.
  void format() {
    final text = editor.text;
    final sel = editor.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final formatted = formatSql(sel.textInside(text), dialect: dialect);
      editor.value = TextEditingValue(
        text: text.replaceRange(sel.start, sel.end, formatted),
        selection: TextSelection(baseOffset: sel.start, extentOffset: sel.start + formatted.length),
      );
    } else {
      final formatted = formatSql(text, dialect: dialect);
      editor.value = TextEditingValue(
        text: formatted,
        selection: TextSelection.collapsed(offset: formatted.length),
      );
    }
  }

  /// The query whose full result can be exported: the current result, when
  /// it came from a statement that returned rows. On a connection the
  /// export runs the query again, without the row limit.
  String? get exportableSql {
    final r = currentRun;
    if (running || r == null || r.isPlan || r.status != StatementStatus.ok || !r.returnsRows) {
      return null;
    }
    if (_target is ConnectionTarget && session == null) {
      return null;
    }
    return r.sql;
  }

  /// Parquet needs typed columns, which only the local engine has.
  List<ExportFormatDto> get exportFormats => _target is LocalTarget
      ? const <ExportFormatDto>[ExportFormatDto.csv, ExportFormatDto.parquet, ExportFormatDto.jsonLines]
      : const <ExportFormatDto>[ExportFormatDto.csv, ExportFormatDto.jsonLines];

  Future<ExportResultDto> export(String dest, ExportFormatDto format, {required bool overwrite, bool neutraliseFormulas = true}) async {
    final sql = exportableSql;
    if (sql == null) {
      throw StateError('Run a query that returns rows before exporting.');
    }
    final target = _target;
    _exportTarget = target;
    exporting = true;
    _exportCancelled = false;
    notifyListeners();
    try {
      return await switch (target) {
        LocalTarget() => _engine.exportSql(
          localSession,
          sql,
          dest: dest,
          format: format,
          overwrite: overwrite,
          neutraliseFormulas: neutraliseFormulas,
        ),
        ConnectionTarget(:final profileId) => _engine.exportFromConnection(
          profileId,
          session?.currentDatabase,
          sql,
          dest: dest,
          format: format,
          overwrite: overwrite,
          neutraliseFormulas: neutraliseFormulas,
        ),
      };
    } catch (_) {
      if (_exportCancelled) {
        throw const ExportCancelled();
      }
      rethrow;
    } finally {
      if (!_closed) {
        exporting = false;
        notifyListeners();
      }
    }
  }

  Future<void> cancelExport() async {
    if (!exporting) {
      return;
    }
    _exportCancelled = true;
    switch (_exportTarget) {
      case ConnectionTarget(:final profileId):
        await _engine.cancelConnectionWork(profileId);
      case LocalTarget() || null:
        await _engine.cancelSql(localSession);
    }
  }

  /// Load relations (and, for Local DuckDB, columns) for completion. A
  /// request made while a load is running is not dropped: one more load runs
  /// when the current one ends, so DDL run meanwhile is picked up.
  Future<void> loadCatalog() async {
    if (_closed) {
      return;
    }
    if (catalogLoading) {
      _catalogReloadPending = true;
      return _catalogDone?.future;
    }
    _catalogDone = Completer<void>();
    catalogLoading = true;
    notifyListeners();
    try {
      do {
        _catalogReloadPending = false;
        await _loadCatalogOnce();
      } while (_catalogReloadPending && !_closed);
    } finally {
      catalogLoading = false;
      if (!_closed) {
        notifyListeners();
      }
      _catalogDone?.complete();
      _catalogDone = null;
    }
  }

  bool _catalogReloadPending = false;
  Completer<void>? _catalogDone;

  Future<void> _loadCatalogOnce() async {
    final target = _target;
    catalogError = null;
    try {
      final SqlCatalog next;
      switch (target) {
        case LocalTarget():
          final cols = await _engine.sqlSessionCatalog(localSession);
          final relations = <String, SqlCatalogRelation>{};
          final columns = <String, List<SqlCatalogColumn>>{};
          for (final c in cols) {
            relations.putIfAbsent(SqlCatalog.columnsKey(c.schema, c.table), () => SqlCatalogRelation(name: c.table, schema: c.schema));
            columns
                .putIfAbsent(SqlCatalog.columnsKey(c.schema, c.table), () => <SqlCatalogColumn>[])
                .add(SqlCatalogColumn(c.column, c.dataType));
          }
          next = SqlCatalog(
            schemas: relations.values.map((SqlCatalogRelation r) => r.schema ?? '').where((String s) => s.isNotEmpty).toSet().toList(),
            relations: relations.values.toList(),
            columns: columns,
          );
        case ConnectionTarget(:final profileId):
          final s = _owner.connections.sessions[profileId];
          if (s == null) {
            next = SqlCatalog.empty;
            break;
          }
          final db = s.currentDatabase;
          final schemas = s.capabilities.schemas ? await _engine.listSchemas(profileId, db) : const <String>[];
          final relations = <SqlCatalogRelation>[];
          final functions = <SqlFunctionSignature>[];
          // Only PostgreSQL lists routine arguments; elsewhere the detail is empty.
          final withArguments = s.driver == 'postgres';
          // Objects of each schema (at most 50 schemas, to keep this quick).
          for (final String? schema in schemas.isEmpty ? <String?>[null] : schemas.take(50).toList()) {
            final objects = await _engine.listDbObjects(profileId, db, schema);
            if (_closed || _target != target) {
              return;
            }
            relations.addAll(
              objects
                  .where((DbObjectInfoDto o) => o.isRelation)
                  .map((DbObjectInfoDto o) => SqlCatalogRelation(name: o.name, schema: schema, kind: o.kind)),
            );
            if (withArguments) {
              functions.addAll(
                objects
                    .where((DbObjectInfoDto o) => o.kind == 'function')
                    .map((DbObjectInfoDto o) => SqlFunctionSignature.fromDetail(o.name, o.detail)),
              );
            }
          }
          next = SqlCatalog(schemas: schemas, relations: relations, functions: functions);
      }
      if (_closed || _target != target) {
        return;
      }
      catalog = next;
    } catch (e) {
      if (!_closed) {
        catalogError = describeError(e);
      }
    }
  }

  /// Load the columns of relations the statement at [offset] refers to,
  /// when the target is a connection (Local DuckDB loads them up front).
  /// Returns true when new columns arrived.
  Future<bool> ensureColumnsFor(int offset) async {
    final target = _target;
    if (target is! ConnectionTarget) {
      return false;
    }
    final s = session;
    if (s == null) {
      return false;
    }
    final stmt = statementAt(splitSqlStatements(editor.text, dialect: dialect), offset);
    if (stmt == null) {
      return false;
    }
    var added = false;
    for (final ref in referencedRelations(stmt.text)) {
      final r = catalog.resolve(ref.schema, ref.name);
      if (r == null || catalog.columnsOf(r) != null) {
        continue;
      }
      final key = SqlCatalog.columnsKey(r.schema, r.name);
      if (!_describing.add(key)) {
        continue;
      }
      try {
        final d = await _engine.describeDbObject(target.profileId, s.currentDatabase, r.schema, r.name);
        if (_closed || _target != target) {
          return false;
        }
        catalog = catalog.withColumns(r.schema, r.name, d.columns.map((ColumnInfoDto c) => SqlCatalogColumn(c.name, c.dataType)).toList());
        added = true;
      } catch (_) {
        // Completion is best-effort: a relation that cannot be described
        // simply offers no columns. It is not retried this session.
      } finally {
        _describing.remove(key);
      }
    }
    return added;
  }

  void _markSaved(String id, String sql) {
    savedQueryId = id;
    _savedSql = sql;
    notifyListeners();
  }

  Future<void> _close() async {
    if (_closed) {
      return;
    }
    if (running) {
      await cancel();
    }
    _closed = true;
    editor
      ..removeListener(_onEdit)
      ..dispose();
    for (final r in runs) {
      r.dispose();
    }
    runs.clear();
    await _engine.closeSqlSession(localSession);
  }
}

/// SQL Studio: editor tabs against Local DuckDB or open connections, plus
/// the project's query history and saved queries.
/// The kind of change a statement may make (`DELETE`, `DROP`,
/// `EXPLAIN ANALYZE`…), or null when it only reads, as [sqlChangeKinds]
/// reads it with [dialect]. Several kinds come back sorted and joined.
String? destructiveKeyword(String sql, {SqlDialect dialect = SqlDialect.generic}) {
  final kinds = sqlChangeKinds(sql, dialect: dialect).toList()..sort();
  return kinds.isEmpty ? null : kinds.join(', ');
}

class SqlStudioController extends ChangeNotifier {
  SqlStudioController(this.engine, this.app, this.connections) {
    app.addListener(_onApp);
    connections.addListener(_onConnections);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;
  final ConnectionsController connections;

  /// Asks the user to confirm statements that change a server database;
  /// set by the SQL Studio page while it is shown.
  Future<bool> Function(String title, String message)? confirmChanges;

  final List<SqlStudioTab> tabs = <SqlStudioTab>[];
  int _active = -1;
  int _seq = 0;
  bool _disposed = false;
  String? _projectPath;
  Set<String> _openSessions = <String>{};

  List<HistoryEntryDto> history = <HistoryEntryDto>[];
  List<SavedQueryDto> saved = <SavedQueryDto>[];
  String? libraryError;

  /// How many history entries the panel shows.
  static const int historyLimit = 500;

  SqlStudioTab? get active => _active < 0 || _active >= tabs.length ? null : tabs[_active];
  bool get hasProject => app.project != null;

  /// Targets the user can pick: Local DuckDB and every open connection.
  List<SqlTarget> get targets => <SqlTarget>[const LocalTarget(), for (final id in connections.sessions.keys) ConnectionTarget(id)];

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      // Saved-query links belong to the previous project.
      for (final t in tabs) {
        t.savedQueryId = null;
        t._savedSql = null;
      }
      unawaited(loadLibrary());
    }
  }

  void _onConnections() {
    final open = connections.sessions.keys.toSet();
    if (open.length != _openSessions.length || !open.containsAll(_openSessions)) {
      final opened = open.difference(_openSessions);
      for (final t in tabs) {
        t.editor.dialect = t.dialect;
      }
      _openSessions = open;
      for (final t in tabs) {
        final target = t.target;
        if (target is ConnectionTarget && opened.contains(target.profileId)) {
          unawaited(t.loadCatalog());
        }
      }
      notifyListeners();
    }
  }

  SqlStudioTab newTab({SqlTarget? target, String sql = '', String? title, String? savedQueryId}) {
    _seq++;
    // Restored "Query N" titles push the counter past N, so new tabs don't repeat them.
    final n = title == null ? null : RegExp(r'^Query (\d+)$').firstMatch(title)?.group(1);
    if (n != null && int.parse(n) > _seq) {
      _seq = int.parse(n);
    }
    final t = SqlStudioTab._(
      this,
      id: 'sql-$_seq',
      title: title ?? 'Query $_seq',
      target: target ?? active?.target ?? const LocalTarget(),
      localSession: _localSessionBase + _seq,
      sql: sql,
    );
    if (savedQueryId != null) {
      t._markSaved(savedQueryId, sql);
    }
    t.addListener(_relay);
    tabs.add(t);
    _active = tabs.length - 1;
    notifyListeners();
    unawaited(t.loadCatalog());
    return t;
  }

  void _relay() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void activate(SqlStudioTab t) {
    final i = tabs.indexOf(t);
    if (i >= 0 && i != _active) {
      _active = i;
      notifyListeners();
    }
  }

  /// Move the tab at [from] to index [to] (counted after it was taken
  /// out); the same tab stays active.
  void moveTab(int from, int to) {
    if (from < 0 || from >= tabs.length || from == to) {
      return;
    }
    final current = active;
    final t = tabs.removeAt(from);
    tabs.insert(to.clamp(0, tabs.length), t);
    _active = current == null ? -1 : tabs.indexOf(current);
    notifyListeners();
  }

  /// Activate the next (+1) or previous (-1) tab, wrapping around.
  void activateRelative(int delta) {
    if (tabs.length > 1) {
      activate(tabs[(_active + delta) % tabs.length]);
    }
  }

  Future<void> closeTab(SqlStudioTab t) async {
    final i = tabs.indexOf(t);
    if (i < 0) {
      return;
    }
    tabs.removeAt(i);
    t.removeListener(_relay);
    if (_active >= tabs.length) {
      _active = tabs.length - 1;
    } else if (i < _active) {
      _active--;
    }
    notifyListeners();
    await t._close();
  }

  /// Close every tab without asking (used when the app exits), cancelling
  /// running statements and releasing their sessions.
  Future<void> closeAll() async {
    for (final t in tabs.toList()) {
      await closeTab(t);
    }
  }

  /// Open a saved query: its tab if it is open, else a new tab on its
  /// target (Local DuckDB when that connection is not open).
  SqlStudioTab openSaved(SavedQueryDto q) {
    for (final t in tabs) {
      if (t.savedQueryId == q.id) {
        activate(t);
        return t;
      }
    }
    final SqlTarget target = q.target == localDuckDbTarget || q.target == 'duckdb' ? const LocalTarget() : ConnectionTarget(q.target);
    return newTab(target: target, sql: q.sql, title: q.name, savedQueryId: q.id);
  }

  /// Open a history entry in a new tab on the target it ran on.
  SqlStudioTab openHistory(HistoryEntryDto h) {
    final SqlTarget target = h.target == localDuckDbTarget ? const LocalTarget() : ConnectionTarget(h.target);
    return newTab(target: target, sql: h.sql);
  }

  /// Label for a history or saved-query target.
  String targetName(String key) {
    if (key == localDuckDbTarget || key == 'duckdb') {
      return 'Local DuckDB';
    }
    return connections.profile(key)?.name ?? 'Deleted connection';
  }

  Future<void> loadLibrary() async {
    if (!hasProject) {
      history = <HistoryEntryDto>[];
      saved = <SavedQueryDto>[];
      libraryError = null;
      _relay();
      return;
    }
    try {
      final h = await engine.queryHistory(historyLimit);
      final s = await engine.savedQueries();
      if (_disposed) {
        return;
      }
      history = h;
      saved = s;
      libraryError = null;
    } catch (e) {
      if (_disposed) {
        return;
      }
      libraryError = describeError(e);
    }
    _relay();
  }

  Future<void> loadHistory() async {
    if (!hasProject || _disposed) {
      return;
    }
    try {
      final h = await engine.queryHistory(historyLimit);
      if (_disposed) {
        return;
      }
      history = h;
      _relay();
    } catch (e) {
      // The run itself succeeded or reported its own error; a history
      // refresh failure is shown in the panel, not as a run failure.
      if (!_disposed) {
        libraryError = describeError(e);
        _relay();
      }
    }
  }

  /// Save the tab as a new saved query named [name] (bound to its target).
  Future<bool> saveAs(SqlStudioTab t, String name) async {
    final sql = t.editor.text;
    try {
      final q = await engine.saveQuery(name.trim(), sql, target: t.target.key);
      if (t.isClosed) {
        return true;
      }
      t
        ..title = q.name
        .._markSaved(q.id, sql);
      app.notify('Saved query "${q.name}" to the project.');
      await loadLibrary();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    }
  }

  /// Save changes to the tab's saved query.
  Future<bool> saveChanges(SqlStudioTab t) async {
    final id = t.savedQueryId;
    if (id == null) {
      return false;
    }
    final sql = t.editor.text;
    try {
      await engine.updateSavedQuery(id, t.title, sql);
      if (!t.isClosed) {
        t._markSaved(id, sql);
      }
      await loadLibrary();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    }
  }

  Future<bool> renameSaved(SavedQueryDto q, String name) async {
    try {
      await engine.updateSavedQuery(q.id, name.trim(), q.sql);
      for (final t in tabs.where((SqlStudioTab t) => t.savedQueryId == q.id)) {
        t.title = name.trim();
      }
      await loadLibrary();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    }
  }

  Future<bool> deleteSaved(SavedQueryDto q) async {
    try {
      await engine.deleteSavedQuery(q.id);
      for (final t in tabs.where((SqlStudioTab t) => t.savedQueryId == q.id)) {
        t.savedQueryId = null;
        t._savedSql = null;
      }
      await loadLibrary();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    }
  }

  Future<bool> clearHistory() async {
    try {
      final n = await engine.clearQueryHistory();
      app.notify('Deleted $n history ${n == 1 ? 'entry' : 'entries'}.');
      await loadLibrary();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    app.removeListener(_onApp);
    connections.removeListener(_onConnections);
    for (final t in tabs) {
      t.removeListener(_relay);
      unawaited(t._close());
    }
    tabs.clear();
    super.dispose();
  }
}
