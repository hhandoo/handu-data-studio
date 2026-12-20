import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'lineage_controller.dart';
import 'quality_controller.dart';

/// Which list the Catalogue workspace shows.
enum CatalogView { assets, lineage, quality, glossary }

/// Asset kinds, as the engine names them, with the labels shown for them.
const List<(String, String)> catalogKinds = <(String, String)>[
  ('warehouse_table', 'Warehouse table'),
  ('warehouse_view', 'Warehouse view'),
  ('warehouse_external', 'External table'),
  ('db_table', 'Database table'),
  ('db_view', 'Database view'),
  ('file', 'File'),
  ('model_table', 'Designed table'),
  ('recipe', 'Recipe'),
  ('pipeline', 'Pipeline'),
  ('notebook', 'Notebook'),
];

const List<(String, String)> catalogClassifications = <(String, String)>[
  ('public', 'Public'),
  ('internal', 'Internal'),
  ('confidential', 'Confidential'),
  ('restricted', 'Restricted'),
];

const List<(String, String)> catalogSensitivities = <(String, String)>[
  ('personal', 'Personal'),
  ('contact', 'Contact details'),
  ('financial', 'Financial'),
  ('health', 'Health'),
  ('secret', 'Secret'),
  ('other', 'Other'),
];

String catalogKindLabel(String? kind) =>
    kind == null ? 'Notes only' : catalogKinds.where(((String, String) k) => k.$1 == kind).firstOrNull?.$2 ?? kind;

String catalogLabel(List<(String, String)> list, String token) =>
    list.where(((String, String) e) => e.$1 == token).firstOrNull?.$2 ?? token;

const CatalogFilterDto noCatalogFilter = CatalogFilterDto(
  kinds: <String>[],
  tags: <String>[],
  classifications: <String>[],
  sensitivities: <String>[],
  sensitiveOnly: false,
  driftOnly: false,
  hideMissing: false,
);

bool catalogFilterActive(CatalogFilterDto f) =>
    f.kinds.isNotEmpty ||
    f.tags.isNotEmpty ||
    f.classifications.isNotEmpty ||
    f.sensitivities.isNotEmpty ||
    f.sensitiveOnly ||
    f.driftOnly ||
    f.hideMissing ||
    (f.owner ?? '').isNotEmpty ||
    (f.term ?? '').isNotEmpty;

/// A copy of [f] with the given parts changed. `owner: ''` and `term: ''` clear them.
CatalogFilterDto copyFilter(
  CatalogFilterDto f, {
  List<String>? kinds,
  List<String>? tags,
  List<String>? classifications,
  List<String>? sensitivities,
  bool? sensitiveOnly,
  bool? driftOnly,
  bool? hideMissing,
  String? owner,
  String? term,
}) => CatalogFilterDto(
  kinds: kinds ?? f.kinds,
  tags: tags ?? f.tags,
  classifications: classifications ?? f.classifications,
  sensitivities: sensitivities ?? f.sensitivities,
  sensitiveOnly: sensitiveOnly ?? f.sensitiveOnly,
  driftOnly: driftOnly ?? f.driftOnly,
  hideMissing: hideMissing ?? f.hideMissing,
  owner: owner == null ? f.owner : (owner.isEmpty ? null : owner),
  term: term == null ? f.term : (term.isEmpty ? null : term),
);

/// A copy of [a] with the given parts changed. `classification: ''` and
/// `retentionDays: 0` clear them.
CatalogAnnotationDto copyAnnotation(
  CatalogAnnotationDto a, {
  String? description,
  String? owner,
  String? classification,
  List<String>? tags,
  List<String>? sensitivity,
  List<String>? terms,
  int? retentionDays,
  String? retentionNote,
  List<CatalogColumnNoteDto>? columns,
}) => CatalogAnnotationDto(
  description: description ?? a.description,
  owner: owner ?? a.owner,
  classification: classification == null ? a.classification : (classification.isEmpty ? null : classification),
  tags: tags ?? a.tags,
  sensitivity: sensitivity ?? a.sensitivity,
  terms: terms ?? a.terms,
  retentionDays: retentionDays == null ? a.retentionDays : (retentionDays <= 0 ? null : retentionDays),
  retentionNote: retentionNote ?? a.retentionNote,
  updatedAt: a.updatedAt,
  columns: columns ?? a.columns,
);

/// What a person can change in an annotation, as one comparable string.
String _signature(CatalogAnnotationDto a) {
  String list(List<String> l) => l.join('\u0001');
  final cols = <String>[
    for (final c in a.columns)
      if (c.description.trim().isNotEmpty || c.sensitivity.isNotEmpty || c.tags.isNotEmpty || c.terms.isNotEmpty)
        '${c.column}\u0002${c.description.trim()}\u0002${list(c.sensitivity)}\u0002${list(c.tags)}\u0002${list(c.terms)}',
  ]..sort();
  return <String>[
    a.description.trim(),
    a.owner.trim(),
    a.classification ?? '',
    list(a.tags),
    list(a.sensitivity),
    list(a.terms),
    '${a.retentionDays ?? ''}',
    a.retentionNote.trim(),
    ...cols,
  ].join('\u0003');
}

/// The note on [column] in [a], or an empty one.
CatalogColumnNoteDto columnNote(CatalogAnnotationDto a, String column) =>
    a.columns.where((CatalogColumnNoteDto c) => c.column == column).firstOrNull ??
    CatalogColumnNoteDto(column: column, description: '', sensitivity: const <String>[], tags: const <String>[], terms: const <String>[]);

/// [a] with [note] in place of the note on the same column.
CatalogAnnotationDto withColumnNote(CatalogAnnotationDto a, CatalogColumnNoteDto note) =>
    copyAnnotation(a, columns: <CatalogColumnNoteDto>[...a.columns.where((CatalogColumnNoteDto c) => c.column != note.column), note]);

/// The catalogue of the open project: search over what this computer found
/// and what the project says about it, one asset's details with an edit that
/// is saved only when the person saves it, and the glossary.
///
/// Refreshing reads the project's files and the local warehouses. A database
/// connection is read only by [scanConnection], which the person starts, over
/// a session they opened. Errors go to the Messages panel.
class CatalogController extends ChangeNotifier {
  CatalogController(this.engine, this.app, {this.searchDelay = const Duration(milliseconds: 200)}) {
    app.addListener(_onApp);
    _projectPath = app.project?.path;
    lineage = LineageController(engine, app);
    quality = QualityController(engine, app);
  }

  final Engine engine;
  final AppController app;
  final Duration searchDelay;

  /// The Lineage view's graph around one asset.
  late final LineageController lineage;

  /// The Quality view's rules, scorecards and runs.
  late final QualityController quality;

  CatalogView view = CatalogView.assets;
  String query = '';
  CatalogFilterDto filter = noCatalogFilter;
  CatalogSearchDto? result;
  bool searching = false;

  /// The first search for this project has finished.
  bool loaded = false;

  /// The running operation ("Reading the project…"), if any.
  String? busy;
  CatalogScanDto? lastScan;

  String? selectedKey;
  CatalogAssetDto? asset;
  bool assetLoading = false;

  /// The selected asset's annotation as being edited; saved only by [save].
  CatalogAnnotationDto? draft;

  /// Changes when [draft] is replaced from outside the editor (a new
  /// selection, a save or a discard), so the editor's fields are rebuilt.
  int draftGeneration = 0;

  List<CatalogTermDto> glossary = <CatalogTermDto>[];
  List<CatalogSourceDto> sources = <CatalogSourceDto>[];

  static const int searchLimit = 500;

  String? _projectPath;
  Timer? _searchTimer;
  int _searchSeq = 0;
  int _assetSeq = 0;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  List<CatalogHitDto> get hits => result?.hits ?? const <CatalogHitDto>[];
  bool get dirty => asset != null && draft != null && _signature(draft!) != _signature(asset!.annotation);

  CatalogTermDto? termById(String id) => glossary.where((CatalogTermDto t) => t.id == id).firstOrNull;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      _clear();
      _notify();
    }
  }

  void _clear() {
    _searchTimer?.cancel();
    _searchSeq++;
    _assetSeq++;
    result = null;
    searching = false;
    loaded = false;
    lastScan = null;
    selectedKey = null;
    asset = null;
    draft = null;
    draftGeneration++;
    glossary = <CatalogTermDto>[];
    sources = <CatalogSourceDto>[];
    lineage.clear();
    quality.clear();
  }

  /// Called when the workspace is shown: the first time for a project it
  /// shows what is already known, then reads the project and warehouses.
  Future<void> ensureLoaded() async {
    if (!hasProject || loaded || searching) {
      return;
    }
    await Future.wait(<Future<void>>[search(), loadGlossary(), _loadSources()]);
    if (!_disposed && hasProject) {
      await refresh(quiet: true);
    }
  }

  /// Shows view [v]. The Lineage view is built again from what the project
  /// holds now, around its last focus or else the selected asset; the
  /// Quality view reads the rules and results again.
  void setView(CatalogView v) {
    final entering = v == CatalogView.lineage && view != CatalogView.lineage;
    final enteringQuality = v == CatalogView.quality && view != CatalogView.quality;
    view = v;
    _notify();
    if (enteringQuality && hasProject) {
      unawaited(quality.load());
    }
    if (entering) {
      final key = lineage.focus ?? selectedKey;
      if (key != null) {
        unawaited(lineage.show(key, rebuild: true));
      }
    }
  }

  /// Switches to the Quality view showing the rules of [key].
  Future<void> showQuality(String key) async {
    view = CatalogView.quality;
    quality.selected = key;
    _notify();
    await quality.load();
  }

  /// Switches to the Lineage view around [key], read afresh.
  Future<void> showLineage(String key) async {
    view = CatalogView.lineage;
    _notify();
    await lineage.show(key, rebuild: true);
  }

  // ---- search -------------------------------------------------------------------------

  void setQuery(String q) {
    if (q == query) {
      return;
    }
    query = q;
    _searchTimer?.cancel();
    _searchTimer = Timer(searchDelay, () => unawaited(search()));
    _notify();
  }

  void setFilter(CatalogFilterDto f) {
    filter = f;
    _notify();
    unawaited(search());
  }

  void clearFilter() => setFilter(noCatalogFilter);

  /// Shows the assets that use the glossary term [id].
  void showTerm(String id) {
    view = CatalogView.assets;
    setFilter(copyFilter(noCatalogFilter, term: id));
  }

  Future<void> search() async {
    _searchTimer?.cancel();
    if (!hasProject) {
      return;
    }
    final seq = ++_searchSeq;
    searching = true;
    _notify();
    try {
      final r = await engine.catalogSearch(query, filter, limit: searchLimit);
      if (seq == _searchSeq && !_disposed) {
        result = r;
      }
    } catch (e) {
      if (seq == _searchSeq) {
        app.notify('Could not search the catalogue: ${describeError(e)}', isError: true);
      }
    } finally {
      if (seq == _searchSeq) {
        searching = false;
        loaded = true;
        _notify();
      }
    }
  }

  // ---- selection and editing -----------------------------------------------------------

  /// Shows [key]'s details. Unsaved edits to the current asset are dropped:
  /// the page asks first.
  Future<void> select(String? key) async {
    if (key == selectedKey && asset != null) {
      return;
    }
    selectedKey = key;
    asset = null;
    draft = null;
    draftGeneration++;
    _notify();
    if (key != null) {
      await _loadAsset(key);
    }
  }

  Future<void> _loadAsset(String key) async {
    final seq = ++_assetSeq;
    assetLoading = true;
    _notify();
    try {
      final a = await engine.catalogAsset(key);
      if (seq == _assetSeq && !_disposed) {
        _setAsset(a);
      }
    } catch (e) {
      if (seq == _assetSeq) {
        app.notify('Could not read $key from the catalogue: ${describeError(e)}', isError: true);
      }
    } finally {
      if (seq == _assetSeq) {
        assetLoading = false;
        _notify();
      }
    }
  }

  void _setAsset(CatalogAssetDto a) {
    asset = a;
    selectedKey = a.key;
    draft = a.annotation;
    draftGeneration++;
  }

  /// Replaces the edit in progress; the editor calls this on every change.
  void edit(CatalogAnnotationDto d) {
    final before = dirty;
    draft = d;
    if (before != dirty) {
      _notify();
    }
  }

  /// Applies a change made outside the editor's text fields (a chip, a
  /// column note, an accepted suggestion) and rebuilds the editor.
  void editAndRebuild(CatalogAnnotationDto d) {
    draft = d;
    draftGeneration++;
    _notify();
  }

  void discard() {
    if (asset != null) {
      draft = asset!.annotation;
      draftGeneration++;
      _notify();
    }
  }

  /// Marks [column] with [sensitivity] in the draft (from a suggestion the
  /// person accepted). Nothing is saved until [save].
  void acceptSuggestion(String column, String sensitivity) {
    final d = draft;
    if (d == null) {
      return;
    }
    final note = columnNote(d, column);
    if (note.sensitivity.contains(sensitivity)) {
      return;
    }
    editAndRebuild(
      withColumnNote(
        d,
        CatalogColumnNoteDto(
          column: column,
          description: note.description,
          sensitivity: <String>[...note.sensitivity, sensitivity],
          tags: note.tags,
          terms: note.terms,
        ),
      ),
    );
  }

  /// Runs [op] as the one operation in progress. Returns its result, or
  /// null if it failed (the error is in the Messages panel).
  Future<T?> _run<T>(String label, Future<T> Function() op) async {
    if (busy != null) {
      return null;
    }
    busy = label;
    _notify();
    try {
      return await op();
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return null;
    } finally {
      busy = null;
      _notify();
    }
  }

  Future<bool> save() async {
    final key = selectedKey;
    final d = draft;
    if (key == null || d == null) {
      return false;
    }
    final a = await _run('Saving…', () => engine.catalogSaveAnnotation(key, d));
    if (a == null || _disposed) {
      return false;
    }
    if (selectedKey == key) {
      _setAsset(a);
    }
    app.notify('Saved what the project says about ${a.name}');
    await Future.wait(<Future<void>>[search(), loadGlossary()]);
    return true;
  }

  Future<void> reviewDrift() async {
    final key = selectedKey;
    if (key == null) {
      return;
    }
    final a = await _run('Marking reviewed…', () => engine.catalogReviewDrift(key));
    if (a != null && selectedKey == key) {
      _setAsset(a);
      await search();
    }
  }

  /// Removes a missing asset from this computer's catalogue.
  Future<void> forget() async {
    final key = selectedKey;
    if (key == null) {
      return;
    }
    final ok = await _run('Forgetting…', () async {
      await engine.catalogForget(key);
      return true;
    });
    if (ok == true && !_disposed) {
      app.notify('Forgot $key on this computer');
      await select(null);
      await search();
    }
  }

  /// Moves the selected asset's notes to [to], then shows [to].
  Future<void> moveNotes(String to) async {
    final key = selectedKey;
    if (key == null) {
      return;
    }
    final a = await _run('Moving notes…', () => engine.catalogMoveAnnotation(key, to));
    if (a != null && !_disposed) {
      app.notify('Moved the notes to ${a.name}');
      _setAsset(a);
      await search();
    }
  }

  // ---- reading sources -----------------------------------------------------------------

  /// Reads the project's files and the local warehouses again.
  Future<void> refresh({bool quiet = false}) async {
    if (!hasProject) {
      return;
    }
    final r = await _run('Reading the project and warehouses…', engine.catalogRefresh);
    await _after(r, quiet: quiet);
  }

  /// Reads one database of the open connection [id].
  Future<CatalogScanDto?> scanConnection(String id, String name, {String? database, int maxObjects = 1000}) async {
    final r = await _run('Reading $name…', () => engine.catalogScanConnection(id, database: database, maxObjects: maxObjects));
    await _after(r, quiet: false);
    return r;
  }

  Future<void> _after(CatalogScanDto? r, {required bool quiet}) async {
    if (r == null || _disposed) {
      return;
    }
    lastScan = r;
    for (final e in r.errors) {
      app.notify(e, isError: true);
    }
    if (!quiet || r.added > 0 || r.drifted.isNotEmpty || r.missing.isNotEmpty) {
      app.notify(describeScan(r));
    }
    await Future.wait(<Future<void>>[search(), _loadSources()]);
    final key = selectedKey;
    if (key != null && !dirty && !_disposed) {
      await _loadAsset(key);
    }
  }

  Future<void> _loadSources() async {
    try {
      final s = await engine.catalogSources();
      if (!_disposed && hasProject) {
        sources = s;
        _notify();
      }
    } catch (e) {
      app.notify('Could not list what the catalogue has read: ${describeError(e)}', isError: true);
    }
  }

  // ---- glossary ------------------------------------------------------------------------

  Future<void> loadGlossary() async {
    if (!hasProject) {
      return;
    }
    try {
      final g = await engine.catalogGlossary();
      if (!_disposed && hasProject) {
        glossary = g;
        _notify();
      }
    } catch (e) {
      app.notify('Could not read the glossary: ${describeError(e)}', isError: true);
    }
  }

  Future<CatalogTermDto?> saveTerm(CatalogTermDto term) async {
    final t = await _run('Saving term…', () => engine.catalogSaveTerm(term));
    if (t != null) {
      app.notify(term.id.isEmpty ? 'Added "${t.name}" to the glossary' : 'Saved "${t.name}"');
      await loadGlossary();
    }
    return t;
  }

  Future<bool> deleteTerm(CatalogTermDto term) async {
    final ok = await _run('Removing term…', () async {
      await engine.catalogDeleteTerm(term.id);
      return true;
    });
    if (ok == true) {
      app.notify('Removed "${term.name}" from the glossary');
      if (filter.term == term.id) {
        setFilter(copyFilter(filter, term: ''));
      }
      await loadGlossary();
    }
    return ok == true;
  }

  @override
  void dispose() {
    _disposed = true;
    _searchTimer?.cancel();
    app.removeListener(_onApp);
    lineage.dispose();
    quality.dispose();
    super.dispose();
  }
}

/// One line describing a finished read.
String describeScan(CatalogScanDto r) {
  final parts = <String>[
    '${r.seen} found',
    if (r.added > 0) '${r.added} new',
    if (r.drifted.isNotEmpty) '${r.drifted.length} with schema changes',
    if (r.missing.isNotEmpty) '${r.missing.length} missing',
    if (r.returned > 0) '${r.returned} back',
  ];
  final cut = r.truncated.isEmpty ? '' : ' (${r.truncated.join(', ')} read only up to the limit)';
  return 'Catalogue: ${parts.join(', ')}$cut';
}
