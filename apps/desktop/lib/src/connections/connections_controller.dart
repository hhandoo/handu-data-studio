import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// What a row of the connection tree represents.
enum NodeKind { folder, connection, database, schema, group, object, message }

/// One visible row of the flattened connection tree.
class TreeRow {
  const TreeRow({
    required this.key,
    required this.kind,
    required this.depth,
    required this.label,
    this.detail = '',
    this.expandable = false,
    this.expanded = false,
    this.loading = false,
    this.isError = false,
    this.folder,
    this.profile,
    this.profileId,
    this.database,
    this.schema,
    this.groupKind,
    this.object,
  });

  final String key;
  final NodeKind kind;
  final int depth;
  final String label;
  final String detail;
  final bool expandable;
  final bool expanded;
  final bool loading;
  final bool isError;
  final ConnectionFolderDto? folder;
  final ConnectionProfileDto? profile;
  final String? profileId;
  final String? database;
  final String? schema;

  /// Object kind token for group rows (`table`, `view`, ...).
  final String? groupKind;
  final DbObjectInfoDto? object;
}

/// Lazily loaded children of a navigator node.
class _Loaded {
  bool loading = true;
  String? error;
  List<String> names = <String>[];
  List<DbObjectInfoDto> objects = <DbObjectInfoDto>[];
}

/// Details of the selected database object.
class ObjectDetails {
  ObjectDetails({required this.profileId, required this.database, required this.schema, required this.object});

  final String profileId;
  final String database;
  final String? schema;
  final DbObjectInfoDto object;
  bool loading = true;
  String? error;
  TableDetailsDto? structure;
  RowSetDto? preview;
  String? previewError;
  bool previewLoading = false;

  String get qualifiedName => schema == null ? object.name : '$schema.${object.name}';
}

/// Group rows in navigator order, with labels.
const List<(String, String)> objectGroups = <(String, String)>[
  ('table', 'Tables'),
  ('view', 'Views'),
  ('materialized_view', 'Materialized Views'),
  ('function', 'Functions'),
  ('procedure', 'Procedures'),
  ('sequence', 'Sequences'),
];

/// Connection Manager state: profiles, folders, open sessions, the
/// navigator tree and the selected object. All database work goes through
/// [Engine]; widgets only render this state.
class ConnectionsController extends ChangeNotifier {
  ConnectionsController(this.engine, this.app, {this.healthInterval = const Duration(seconds: 30)});

  final Engine engine;
  final AppController app;

  /// Period of the background health check of open sessions; `null` disables it.
  final Duration? healthInterval;

  static const int previewLimit = 200;

  List<DriverInfoDto> drivers = <DriverInfoDto>[];
  List<ConnectionFolderDto> folders = <ConnectionFolderDto>[];
  List<ConnectionProfileDto> connections = <ConnectionProfileDto>[];
  CredentialStatusDto? credentials;
  bool loaded = false;
  bool loading = false;
  String? loadError;
  String filter = '';
  bool favoritesOnly = false;

  /// Open sessions by profile id.
  final Map<String, SessionInfoDto> sessions = <String, SessionInfoDto>{};
  final Map<String, SessionStatusDto> health = <String, SessionStatusDto>{};
  final Set<String> connecting = <String>{};
  final Set<String> expanded = <String>{};
  final Set<String> _seenFolders = <String>{};
  final Map<String, _Loaded> _children = <String, _Loaded>{};
  String? selectedKey;
  ObjectDetails? details;
  Timer? _healthTimer;
  bool _disposed = false;

  // ---- lookups ------------------------------------------------------------

  DriverInfoDto? driver(String token) {
    for (final d in drivers) {
      if (d.token == token) {
        return d;
      }
    }
    return null;
  }

  ConnectionProfileDto? profile(String id) {
    for (final c in connections) {
      if (c.id == id) {
        return c;
      }
    }
    return null;
  }

  ConnectionFolderDto? folder(String id) {
    for (final f in folders) {
      if (f.id == id) {
        return f;
      }
    }
    return null;
  }

  bool isConnected(String id) => sessions.containsKey(id);

  CapabilitiesDto? capabilitiesOf(String profileId) =>
      sessions[profileId]?.capabilities ?? driver(profile(profileId)?.settings?.driver ?? '')?.capabilities;

  /// Folder path ("Prod / EU") of a folder id.
  String folderPath(String? id) {
    final parts = <String>[];
    var cur = id == null ? null : folder(id);
    final seen = <String>{};
    while (cur != null && seen.add(cur.id)) {
      parts.insert(0, cur.name);
      cur = cur.parentId == null ? null : folder(cur.parentId!);
    }
    return parts.join(' / ');
  }

  // ---- loading ------------------------------------------------------------

  Future<void> load() async {
    loading = true;
    _notify();
    try {
      if (drivers.isEmpty) {
        drivers = await engine.listDrivers();
      }
      final tree = await engine.connectionTree();
      _setTree(tree);
      credentials = await engine.credentialStatus();
      loadError = null;
      loaded = true;
    } catch (e) {
      loadError = describeError(e);
    } finally {
      loading = false;
      _notify();
    }
  }

  Future<void> refreshCredentials() async {
    try {
      credentials = await engine.credentialStatus();
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
    _notify();
  }

  void setFilter(String value) {
    filter = value.trim().toLowerCase();
    _notify();
  }

  void setFavoritesOnly(bool value) {
    favoritesOnly = value;
    _notify();
  }

  // ---- profiles and folders --------------------------------------------------

  Future<ConnectionProfileDto?> save(SaveConnectionRequest request) async {
    try {
      final before = request.id == null ? null : profile(request.id!)?.settings;
      final saved = await engine.saveConnection(request);
      if (isConnected(saved.id) && before != null && before != request.settings) {
        // The engine closed the session: changed settings (read-only, TLS)
        // never stay unapplied on an open connection.
        _forgetSession(saved.id);
        app.notify('Saved. "${saved.name}" was disconnected; connect again to use the new settings.');
      }
      await load();
      return saved;
    } catch (e) {
      app.notify('Could not save the connection: ${describeError(e)}', isError: true);
      return null;
    }
  }

  Future<bool> delete(String id) => _run(() async {
    await engine.deleteConnection(id);
    _forgetSession(id);
    if (selectedKey != null && selectedKey!.startsWith('c:$id')) {
      selectedKey = null;
      details = null;
    }
    await load();
  });

  Future<bool> duplicate(String id) => _run(() async {
    final copy = await engine.duplicateConnection(id);
    await load();
    selectedKey = 'c:${copy.id}';
    app.notify('Created "${copy.name}".');
  });

  Future<bool> toggleFavorite(ConnectionProfileDto p) => _run(() async {
    await engine.setConnectionFavorite(p.id, !p.favorite);
    await load();
  });

  Future<bool> moveConnection(String id, String? folderId) => _run(() async {
    await engine.moveConnection(id, folderId);
    await load();
  });

  Future<bool> createFolder(String name, String? parentId) => _run(() async {
    final f = await engine.createConnectionFolder(name, parentId);
    if (parentId != null) {
      expanded.add('f:$parentId');
    }
    await load();
    selectedKey = 'f:${f.id}';
  });

  Future<bool> renameFolder(String id, String name) => _run(() async {
    await engine.renameConnectionFolder(id, name);
    await load();
  });

  Future<bool> moveFolder(String id, String? parentId) => _run(() async {
    await engine.moveConnectionFolder(id, parentId);
    await load();
  });

  Future<bool> deleteFolder(String id) => _run(() async {
    await engine.deleteConnectionFolder(id);
    if (selectedKey == 'f:$id') {
      selectedKey = null;
    }
    await load();
  });

  // ---- sessions -------------------------------------------------------------

  /// Connect a profile. The caller handles [ConnectStatus.passwordRequired]
  /// and [ConnectStatus.vaultLocked] by asking the user and calling again.
  ///
  /// A second request while one is in flight for the same profile (for example
  /// a double-click) shares the first attempt instead of opening a second session.
  Future<ConnectResultDto> connect(String id, {String? password, bool savePassword = false, String? passwordStore}) {
    final inFlight = _connectInFlight[id];
    if (inFlight != null) {
      return inFlight;
    }
    final attempt = _connect(id, password: password, savePassword: savePassword, passwordStore: passwordStore);
    _connectInFlight[id] = attempt;
    return attempt.whenComplete(() => _connectInFlight.remove(id));
  }

  final Map<String, Future<ConnectResultDto>> _connectInFlight = <String, Future<ConnectResultDto>>{};

  Future<ConnectResultDto> _connect(String id, {String? password, bool savePassword = false, String? passwordStore}) async {
    connecting.add(id);
    _notify();
    try {
      final r = await engine.connect(
        id,
        password: password,
        savePassword: savePassword,
        passwordStore: passwordStore ?? credentials?.recommendedStore ?? 'os',
      );
      final s = r.session;
      if (r.status == ConnectStatus.connected && s != null) {
        sessions[id] = s;
        health.remove(id);
        expanded.add('c:$id');
        _clearChildren('c:$id');
        _startHealthChecks();
        unawaited(_ensureLoaded(_findConnectionRow(id)));
        if (savePassword) {
          await load();
        } else {
          unawaited(_reloadTreeQuietly());
        }
      }
      return r;
    } catch (e) {
      return ConnectResultDto(status: ConnectStatus.failed, errorKind: 'internal', message: describeError(e));
    } finally {
      connecting.remove(id);
      _notify();
    }
  }

  void _setTree(ConnectionTreeDto tree) {
    folders = tree.folders;
    connections = tree.connections;
    // Folders start expanded so their connections are visible; a folder
    // the user collapsed stays collapsed for the session.
    for (final f in folders) {
      if (_seenFolders.add(f.id)) {
        expanded.add('f:${f.id}');
      }
    }
  }

  Future<void> _reloadTreeQuietly() async {
    try {
      final tree = await engine.connectionTree();
      _setTree(tree);
      _notify();
    } catch (_) {
      // The next explicit load reports the problem.
    }
  }

  Future<void> disconnect(String id) async {
    try {
      await engine.disconnect(id);
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
    _forgetSession(id);
    _notify();
  }

  Future<bool> reconnect(String id) => _run(() async {
    final s = await engine.reconnect(id);
    sessions[id] = s;
    health.remove(id);
    _clearChildren('c:$id');
    if (details?.profileId == id) {
      details = null;
      selectedKey = 'c:$id';
    }
    unawaited(_ensureLoaded(_findConnectionRow(id)));
    app.notify('Reconnected to ${profile(id)?.name ?? 'the database'}.');
  });

  Future<SessionStatusDto?> checkHealth(String id) async {
    try {
      final h = await engine.checkConnection(id);
      health[id] = h;
      _notify();
      return h;
    } catch (e) {
      // The session vanished (for example closed elsewhere).
      _forgetSession(id);
      _notify();
      return null;
    }
  }

  void _forgetSession(String id) {
    sessions.remove(id);
    health.remove(id);
    _clearChildren('c:$id');
    if (details?.profileId == id) {
      details = null;
      selectedKey = 'c:$id';
    }
    if (sessions.isEmpty) {
      _healthTimer?.cancel();
      _healthTimer = null;
    }
  }

  void _startHealthChecks() {
    final every = healthInterval;
    if (every == null || _healthTimer != null) {
      return;
    }
    _healthTimer = Timer.periodic(every, (_) async {
      // A slow server can make one round outlast the period; skip the tick.
      if (_checkingHealth) {
        return;
      }
      _checkingHealth = true;
      try {
        for (final id in sessions.keys.toList()) {
          if (_disposed) {
            return;
          }
          await checkHealth(id);
        }
      } finally {
        _checkingHealth = false;
      }
    });
  }

  bool _checkingHealth = false;

  Future<TestResultDto> test(ConnectionSettingsDto settings, {String? password, String? profileId}) =>
      engine.testConnection(settings, password: password, profileId: profileId);

  // ---- tree -----------------------------------------------------------------

  void _clearChildren(String prefix) {
    _children.removeWhere((String k, _) => k == prefix || k.startsWith('$prefix/'));
    expanded.removeWhere((String k) => k.startsWith('$prefix/'));
  }

  bool _matches(ConnectionProfileDto c) {
    if (favoritesOnly && !c.favorite) {
      return false;
    }
    if (filter.isEmpty) {
      return true;
    }
    final s = c.settings;
    return c.name.toLowerCase().contains(filter) ||
        c.driverLabel.toLowerCase().contains(filter) ||
        c.tags.any((String t) => t.toLowerCase().contains(filter)) ||
        (s != null &&
            (s.host.toLowerCase().contains(filter) ||
                s.database.toLowerCase().contains(filter) ||
                s.filePath.toLowerCase().contains(filter)));
  }

  bool get filtering => filter.isNotEmpty || favoritesOnly;

  /// The visible rows: folders and connections, and the navigator of each
  /// expanded open connection.
  List<TreeRow> rows() {
    final out = <TreeRow>[];
    final visible = connections.where(_matches).toList();
    void addFolder(String? parentId, int depth) {
      for (final f in folders.where((ConnectionFolderDto f) => f.parentId == parentId)) {
        final hasContent = _folderHasVisible(f.id, visible);
        if (filtering && !hasContent) {
          continue;
        }
        final key = 'f:${f.id}';
        final open = expanded.contains(key) || filtering;
        out.add(TreeRow(key: key, kind: NodeKind.folder, depth: depth, label: f.name, expandable: true, expanded: open, folder: f));
        if (open) {
          addFolder(f.id, depth + 1);
          for (final c in visible.where((ConnectionProfileDto c) => c.folderId == f.id)) {
            _addConnection(out, c, depth + 1);
          }
        }
      }
    }

    addFolder(null, 0);
    final known = folders.map((ConnectionFolderDto f) => f.id).toSet();
    for (final c in visible.where((ConnectionProfileDto c) => c.folderId == null || !known.contains(c.folderId))) {
      _addConnection(out, c, 0);
    }
    return out;
  }

  bool _folderHasVisible(String folderId, List<ConnectionProfileDto> visible) {
    if (visible.any((ConnectionProfileDto c) => c.folderId == folderId)) {
      return true;
    }
    return folders
        .where((ConnectionFolderDto f) => f.parentId == folderId)
        .any((ConnectionFolderDto f) => _folderHasVisible(f.id, visible));
  }

  void _addConnection(List<TreeRow> out, ConnectionProfileDto c, int depth) {
    final key = 'c:${c.id}';
    final open = isConnected(c.id) && expanded.contains(key);
    out.add(
      TreeRow(
        key: key,
        kind: NodeKind.connection,
        depth: depth,
        label: c.name,
        detail: c.driverLabel,
        expandable: true,
        expanded: open,
        loading: connecting.contains(c.id),
        profile: c,
        profileId: c.id,
      ),
    );
    if (open) {
      _addNavigator(out, c.id, key, depth + 1);
    }
  }

  void _addNavigator(List<TreeRow> out, String id, String key, int depth) {
    final loaded = _children[key];
    if (loaded == null || loaded.loading) {
      out.add(TreeRow(key: '$key/…', kind: NodeKind.message, depth: depth, label: 'Loading…', loading: true));
      return;
    }
    if (loaded.error != null) {
      out.add(TreeRow(key: '$key/!', kind: NodeKind.message, depth: depth, label: loaded.error!, isError: true));
      return;
    }
    final caps = capabilitiesOf(id);
    // Engines with a single database (SQLite main, a DuckDB file) skip the level.
    if (caps != null && !caps.multipleDatabases && loaded.names.length == 1) {
      _addDatabaseChildren(out, id, '$key/d:${loaded.names.first}', loaded.names.first, depth, autoLoad: true);
      return;
    }
    for (final db in loaded.names) {
      final dkey = '$key/d:$db';
      final open = expanded.contains(dkey);
      out.add(
        TreeRow(key: dkey, kind: NodeKind.database, depth: depth, label: db, expandable: true, expanded: open, profileId: id, database: db),
      );
      if (open) {
        _addDatabaseChildren(out, id, dkey, db, depth + 1);
      }
    }
  }

  void _addDatabaseChildren(List<TreeRow> out, String id, String dkey, String db, int depth, {bool autoLoad = false}) {
    final loaded = _children[dkey];
    if (loaded == null) {
      if (autoLoad) {
        // Called while building rows: record the load now, run it after the frame.
        final l = _Loaded();
        _children[dkey] = l;
        scheduleMicrotask(() => _fetch(l, id, NodeKind.database, db, null));
      }
      out.add(TreeRow(key: '$dkey/…', kind: NodeKind.message, depth: depth, label: 'Loading…', loading: true));
      return;
    }
    if (loaded.loading) {
      out.add(TreeRow(key: '$dkey/…', kind: NodeKind.message, depth: depth, label: 'Loading…', loading: true));
      return;
    }
    if (loaded.error != null) {
      out.add(TreeRow(key: '$dkey/!', kind: NodeKind.message, depth: depth, label: loaded.error!, isError: true));
      return;
    }
    final caps = capabilitiesOf(id);
    if (caps?.schemas ?? false) {
      for (final s in loaded.names) {
        final skey = '$dkey/s:$s';
        final open = expanded.contains(skey);
        out.add(
          TreeRow(
            key: skey,
            kind: NodeKind.schema,
            depth: depth,
            label: s,
            expandable: true,
            expanded: open,
            profileId: id,
            database: db,
            schema: s,
          ),
        );
        if (open) {
          _addGroups(out, id, skey, db, s, depth + 1);
        }
      }
      if (loaded.names.isEmpty) {
        out.add(TreeRow(key: '$dkey/0', kind: NodeKind.message, depth: depth, label: 'No schemas'));
      }
    } else {
      _addGroupRows(out, id, dkey, db, null, loaded.objects, depth);
    }
  }

  void _addGroups(List<TreeRow> out, String id, String skey, String db, String schema, int depth) {
    final loaded = _children[skey];
    if (loaded == null || loaded.loading) {
      out.add(TreeRow(key: '$skey/…', kind: NodeKind.message, depth: depth, label: 'Loading…', loading: true));
      return;
    }
    if (loaded.error != null) {
      out.add(TreeRow(key: '$skey/!', kind: NodeKind.message, depth: depth, label: loaded.error!, isError: true));
      return;
    }
    _addGroupRows(out, id, skey, db, schema, loaded.objects, depth);
  }

  void _addGroupRows(List<TreeRow> out, String id, String parent, String db, String? schema, List<DbObjectInfoDto> objects, int depth) {
    if (objects.isEmpty) {
      out.add(TreeRow(key: '$parent/0', kind: NodeKind.message, depth: depth, label: 'No objects'));
      return;
    }
    for (final (kind, label) in objectGroups) {
      final items = objects.where((DbObjectInfoDto o) => o.kind == kind).toList();
      if (items.isEmpty) {
        continue;
      }
      final gkey = '$parent/g:$kind';
      final open = expanded.contains(gkey);
      out.add(
        TreeRow(
          key: gkey,
          kind: NodeKind.group,
          depth: depth,
          label: label,
          detail: '${items.length}',
          expandable: true,
          expanded: open,
          profileId: id,
          database: db,
          schema: schema,
          groupKind: kind,
        ),
      );
      if (open) {
        for (final o in items) {
          out.add(
            TreeRow(
              key: '$gkey/o:${o.name}\u{1f}${o.detail}',
              kind: NodeKind.object,
              depth: depth + 1,
              label: o.name,
              detail: o.detail,
              profileId: id,
              database: db,
              schema: schema,
              object: o,
            ),
          );
        }
      }
    }
  }

  TreeRow? _findConnectionRow(String id) {
    final p = profile(id);
    if (p == null) {
      return null;
    }
    return TreeRow(key: 'c:$id', kind: NodeKind.connection, depth: 0, label: p.name, profile: p, profileId: id);
  }

  Future<void> _ensureLoaded(TreeRow? row) async {
    if (row == null || row.profileId == null) {
      return;
    }
    if (_children[row.key] != null) {
      return;
    }
    await _load(row.key, row.profileId!, row.kind, row.database, row.schema);
  }

  Future<void> _load(String key, String id, NodeKind kind, String? db, String? schema) async {
    final l = _Loaded();
    _children[key] = l;
    _notify();
    await _fetch(l, id, kind, db, schema);
  }

  Future<void> _fetch(_Loaded l, String id, NodeKind kind, String? db, String? schema) async {
    try {
      switch (kind) {
        case NodeKind.connection:
          l.names = await engine.listDatabases(id);
        case NodeKind.database:
          if (capabilitiesOf(id)?.schemas ?? false) {
            l.names = await engine.listSchemas(id, db!);
          } else {
            l.objects = await engine.listDbObjects(id, db!, null);
          }
        case NodeKind.schema:
          l.objects = await engine.listDbObjects(id, db!, schema);
        case NodeKind.folder || NodeKind.group || NodeKind.object || NodeKind.message:
          break;
      }
    } catch (e) {
      l.error = describeError(e);
    } finally {
      l.loading = false;
      _notify();
    }
  }

  /// Expand or collapse a row. Expanding a closed connection connects it;
  /// the caller handles password prompts (see `connectFlow`).
  Future<void> toggle(TreeRow row) async {
    if (!row.expandable) {
      return;
    }
    if (row.expanded) {
      expanded.remove(row.key);
      _notify();
      return;
    }
    expanded.add(row.key);
    _notify();
    if (row.kind == NodeKind.database || row.kind == NodeKind.schema || row.kind == NodeKind.connection) {
      await _ensureLoaded(row);
    }
  }

  /// Reload the children of a navigator row.
  Future<void> refresh(TreeRow row) async {
    if (row.profileId == null) {
      await load();
      return;
    }
    final key = row.kind == NodeKind.group || row.kind == NodeKind.object ? row.key.substring(0, row.key.indexOf('/g:')) : row.key;
    _clearChildren(key);
    _children.remove(key);
    expanded.add(key);
    final kind = key.contains('/s:')
        ? NodeKind.schema
        : key.contains('/d:')
        ? NodeKind.database
        : NodeKind.connection;
    await _load(key, row.profileId!, kind, row.database, row.schema);
  }

  // ---- selection and object details -------------------------------------------

  /// Select a folder or connection row by key and refresh the details panel.
  void selectKey(String key) {
    if (selectedKey == key) {
      return;
    }
    selectedKey = key;
    details = null;
    _notify();
  }

  Future<void> select(TreeRow row) async {
    selectedKey = row.key;
    final o = row.object;
    if (row.kind == NodeKind.object && o != null && o.isRelation) {
      final d = ObjectDetails(profileId: row.profileId!, database: row.database!, schema: row.schema, object: o);
      details = d;
      _notify();
      try {
        d.structure = await engine.describeDbObject(d.profileId, d.database, d.schema, o.name);
      } catch (e) {
        d.error = describeError(e);
      } finally {
        d.loading = false;
        _notify();
      }
      if (d.error == null && identical(details, d)) {
        await loadPreview();
      }
      return;
    }
    details = row.kind == NodeKind.object && o != null
        ? (ObjectDetails(profileId: row.profileId!, database: row.database!, schema: row.schema, object: o)..loading = false)
        : null;
    _notify();
  }

  Future<void> loadPreview() async {
    final d = details;
    if (d == null || !d.object.isRelation) {
      return;
    }
    d.previewLoading = true;
    d.previewError = null;
    _notify();
    try {
      d.preview = await engine.previewDbObject(d.profileId, d.database, d.schema, d.object.name, previewLimit);
    } catch (e) {
      d.previewError = describeError(e);
    } finally {
      d.previewLoading = false;
      _notify();
    }
  }

  Future<void> cancelWork(String id) async {
    try {
      await engine.cancelConnectionWork(id);
    } catch (e) {
      app.notify(describeError(e), isError: true);
    }
  }

  // ---- credentials, import and export ---------------------------------------

  Future<bool> createCredentialFile(String passphrase) => _run(() async {
    credentials = await engine.createCredentialFile(passphrase);
  });

  /// Returns an error message, or null on success.
  Future<String?> unlockCredentialFile(String passphrase) async {
    try {
      credentials = await engine.unlockCredentialFile(passphrase);
      _notify();
      return null;
    } catch (e) {
      return describeError(e);
    }
  }

  Future<bool> lockCredentialFile() => _run(() async {
    credentials = await engine.lockCredentialFile();
  });

  Future<bool> changeCredentialPassphrase(String passphrase) => _run(() async {
    credentials = await engine.changeCredentialFilePassphrase(passphrase);
    app.notify('The credential file passphrase was changed.');
  });

  Future<ImportReportDto?> importFile(String path, {String? passphrase, bool acceptUnboundPasswords = false}) async {
    try {
      final r = await engine.importConnectionsFile(
        path,
        passphrase: passphrase,
        passwordStore: credentials?.recommendedStore ?? 'os',
        acceptUnboundPasswords: acceptUnboundPasswords,
      );
      await load();
      return r;
    } catch (e) {
      app.notify('Import failed: ${describeError(e)}', isError: true);
      return null;
    }
  }

  // ---- helpers ------------------------------------------------------------------

  Future<bool> _run(Future<void> Function() body) async {
    try {
      await body();
      _notify();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      _notify();
      return false;
    }
  }

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _healthTimer?.cancel();
    super.dispose();
  }
}
