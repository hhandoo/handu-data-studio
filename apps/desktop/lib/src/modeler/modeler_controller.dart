import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'alignment.dart';
import 'model_canvas.dart' show CardMetrics;
import 'model_doc.dart';

/// Data Modeler state: the project's models, the open model, selection,
/// undo history and the engine's validation of the current document.
///
/// Edits change [model] in memory, record an undo snapshot and schedule a
/// save into the open project ([autosaveDelay]); the project is also saved
/// before it is closed or switched, so edits are not lost.
class ModelerController extends ChangeNotifier {
  ModelerController(
    this.engine,
    this.app, {
    this.autosaveDelay = const Duration(milliseconds: 800),
    this.validateDelay = const Duration(milliseconds: 250),
  }) {
    app.addBeforeProjectChange(_beforeProjectChange);
    app.addListener(_onApp);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;
  final Duration autosaveDelay;
  final Duration validateDelay;

  static const int maxUndo = 200;

  List<ModelSummaryDto> models = <ModelSummaryDto>[];
  bool loadingList = false;
  bool listLoaded = false;

  ModelDoc? model;
  final Set<String> selectedEntities = <String>{};
  String? selectedRelationship;
  List<ModelIssueDto> issues = <ModelIssueDto>[];
  bool saving = false;
  bool busy = false;
  String? saveError;

  final List<String> _undo = <String>[];
  final List<String> _redo = <String>[];
  String? _savedJson;
  String? _dragStart;
  Map<String, Offset> _dragOrigin = <String, Offset>{};
  Offset _dragTotal = Offset.zero;
  bool _alignedX = false;
  bool _alignedY = false;

  /// Alignment guides to draw while tables are being dragged.
  List<AlignmentGuide> guides = const <AlignmentGuide>[];
  String? _projectPath;
  Timer? _saveTimer;
  Timer? _validateTimer;
  int _validateSeq = 0;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  bool get canUndo => _undo.isNotEmpty;
  bool get canRedo => _redo.isNotEmpty;
  bool get dirty => model != null && model!.toJson() != _savedJson;
  int get errorCount => issues.where((ModelIssueDto i) => i.severity == 'error').length;
  int get warningCount => issues.length - errorCount;

  EntityDoc? get selectedEntity => selectedEntities.length == 1 ? model?.entity(selectedEntities.first) : null;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      _reset();
      listLoaded = false;
      models = <ModelSummaryDto>[];
      _notify();
      if (path != null) {
        unawaited(refresh());
      }
    }
  }

  void _reset() {
    _saveTimer?.cancel();
    _validateTimer?.cancel();
    model = null;
    selectedEntities.clear();
    selectedRelationship = null;
    issues = <ModelIssueDto>[];
    _undo.clear();
    _redo.clear();
    _savedJson = null;
    _dragStart = null;
    saveError = null;
  }

  Future<void> _beforeProjectChange() => flush();

  // ---- model list -------------------------------------------------------------

  Future<void> refresh() async {
    if (!hasProject) {
      models = <ModelSummaryDto>[];
      listLoaded = true;
      _notify();
      return;
    }
    loadingList = true;
    _notify();
    try {
      models = await engine.listModels();
    } catch (e) {
      app.notify('Could not list data models: ${describeError(e)}', isError: true);
    } finally {
      loadingList = false;
      listLoaded = true;
      _notify();
    }
  }

  Future<bool> create(String name, String dialect) => _run(() async {
    await flush();
    final json = await engine.createModel(name, dialect);
    _open(ModelDoc.fromJson(json));
    await refresh();
  });

  Future<bool> open(String id) => _run(() async {
    await flush();
    _open(ModelDoc.fromJson(await engine.loadModel(id)));
  });

  void _open(ModelDoc doc) {
    _reset();
    model = doc;
    _savedJson = doc.toJson();
    _notify();
    _scheduleValidate(immediate: true);
  }

  /// Save pending edits and return to the model list.
  Future<void> close() async {
    await flush();
    _reset();
    _notify();
    await refresh();
  }

  /// Move the model's file into the project's history (it can be restored
  /// from there); callers confirm first.
  Future<bool> delete(String id) => _run(() async {
    if (model?.id == id) {
      _reset();
    }
    await engine.deleteModel(id);
    app.notify('Data model deleted. A copy was kept in the project history.');
    await refresh();
  });

  Future<bool> importFile(String path) => _run(() async {
    await flush();
    final id = await engine.importModelFile(path);
    await refresh();
    _open(ModelDoc.fromJson(await engine.loadModel(id)));
  });

  Future<bool> exportFile(String path) => _run(() async {
    final m = model;
    if (m != null) {
      await engine.exportModelFile(m.toJson(), path);
      app.notify('Exported "${m.name}" to $path');
    }
  });

  /// Import a database schema from an open connection as a new model.
  Future<ReverseResultDto?> reverseEngineer(String connectionId, String database, String? schema, String name) async {
    ReverseResultDto? result;
    final ok = await _run(() async {
      await flush();
      result = await engine.reverseEngineerModel(connectionId, database, schema, name);
      _open(ModelDoc.fromJson(result!.modelJson));
      await refresh();
    });
    return ok ? result : null;
  }

  // ---- versions -----------------------------------------------------------------

  Future<bool> saveVersion(String label) => _run(() async {
    final m = model;
    if (m != null) {
      await _save();
      await engine.saveModelVersion(m.toJson(), label);
      app.notify('Saved version "$label"');
    }
  });

  Future<List<ModelVersionDto>> versions() async {
    final m = model;
    if (m == null) {
      return const <ModelVersionDto>[];
    }
    try {
      return await engine.listModelVersions(m.id);
    } catch (e) {
      app.notify('Could not list versions: ${describeError(e)}', isError: true);
      return const <ModelVersionDto>[];
    }
  }

  /// Replace the open model with a saved version. The replacement can be
  /// undone and is saved like any other edit.
  Future<bool> restoreVersion(String path) => _run(() async {
    final doc = ModelDoc.fromJson(await engine.loadModelVersion(path));
    final m = model;
    if (m == null) {
      return;
    }
    if (doc.id != m.id) {
      throw StateError('That version belongs to another model');
    }
    _replace(doc);
  });

  // ---- editing ------------------------------------------------------------------

  /// Apply [change] to the open model as one undoable step. A change that
  /// leaves the model as it was records nothing, so a field that commits the
  /// same value twice (on Enter, then on losing focus) needs one undo.
  void edit(void Function(ModelDoc m) change) {
    final m = model;
    if (m == null) {
      return;
    }
    final before = m.toJson();
    change(m);
    if (m.toJson() == before) {
      return;
    }
    _pushUndo(before);
    _changed();
  }

  void _pushUndo(String json) {
    _undo.add(json);
    if (_undo.length > maxUndo) {
      _undo.removeAt(0);
    }
    _redo.clear();
  }

  void _replace(ModelDoc doc) {
    final m = model;
    if (m == null) {
      return;
    }
    _pushUndo(m.toJson());
    model = doc;
    _dropStaleSelection();
    _changed();
  }

  void _changed() {
    _notify();
    _scheduleSave();
    _scheduleValidate();
  }

  void undo() {
    final m = model;
    if (m == null || _undo.isEmpty) {
      return;
    }
    _redo.add(m.toJson());
    model = ModelDoc.fromJson(_undo.removeLast());
    _dropStaleSelection();
    _changed();
  }

  void redo() {
    final m = model;
    if (m == null || _redo.isEmpty) {
      return;
    }
    _undo.add(m.toJson());
    model = ModelDoc.fromJson(_redo.removeLast());
    _dropStaleSelection();
    _changed();
  }

  void _dropStaleSelection() {
    final m = model;
    selectedEntities.removeWhere((String id) => m?.entity(id) == null);
    if (selectedRelationship != null && m?.relationship(selectedRelationship!) == null) {
      selectedRelationship = null;
    }
  }

  // Selection ----------------------------------------------------------------------

  void selectEntity(String id, {bool additive = false}) {
    selectedRelationship = null;
    if (additive) {
      if (!selectedEntities.remove(id)) {
        selectedEntities.add(id);
      }
    } else {
      selectedEntities
        ..clear()
        ..add(id);
    }
    _notify();
  }

  void selectRelationship(String id) {
    selectedEntities.clear();
    selectedRelationship = id;
    _notify();
  }

  void selectAll() {
    final m = model;
    if (m == null) {
      return;
    }
    selectedRelationship = null;
    selectedEntities
      ..clear()
      ..addAll(m.entities.map((EntityDoc e) => e.id));
    _notify();
  }

  void clearSelection() {
    if (selectedEntities.isEmpty && selectedRelationship == null) {
      return;
    }
    selectedEntities.clear();
    selectedRelationship = null;
    _notify();
  }

  // Dragging: one undo step per drag, not per frame --------------------------------

  void beginDrag(String entityId) {
    final m = model;
    if (m == null) {
      return;
    }
    if (!selectedEntities.contains(entityId)) {
      selectedEntities
        ..clear()
        ..add(entityId);
      selectedRelationship = null;
    }
    _dragStart = m.toJson();
    _dragOrigin = <String, Offset>{
      for (final id in selectedEntities)
        if (m.entity(id) case final e?) id: Offset(e.x, e.y),
    };
    _dragTotal = Offset.zero;
    guides = const <AlignmentGuide>[];
    _notify();
  }

  /// Move the selected tables by [delta] from where the drag started. When
  /// the group comes within a few pixels of lining up with another table
  /// (edges or centres), it is pulled into line and [guides] show it.
  void dragBy(Offset delta) {
    final m = model;
    if (m == null || _dragStart == null) {
      return;
    }
    _dragTotal += delta;
    Rect? moving;
    final raw = <String, Offset>{};
    for (final MapEntry(key: id, value: origin) in _dragOrigin.entries) {
      final e = m.entity(id);
      if (e == null) {
        continue;
      }
      final p = origin + _dragTotal;
      final at = Offset(p.dx.clamp(0, maxCoordinate), p.dy.clamp(0, maxCoordinate));
      raw[id] = at;
      final r = Rect.fromLTWH(at.dx, at.dy, CardMetrics.width, CardMetrics.height(e.columns.length));
      moving = moving?.expandToInclude(r) ?? r;
    }
    var adjust = Offset.zero;
    if (moving != null) {
      final others = <Rect>[
        for (final e in m.entities)
          if (!_dragOrigin.containsKey(e.id)) CardMetrics.rect(e),
      ];
      final a = alignTo(moving, others);
      adjust = a.adjust;
      guides = a.guides;
      _alignedX = a.alignedX;
      _alignedY = a.alignedY;
    }
    for (final MapEntry(key: id, value: at) in raw.entries) {
      final e = m.entity(id)!;
      e
        ..x = (at.dx + adjust.dx).clamp(0, maxCoordinate)
        ..y = (at.dy + adjust.dy).clamp(0, maxCoordinate);
    }
    _notify();
  }

  /// Snap the moved entities to the grid and record the move.
  void endDrag() {
    final m = model;
    final start = _dragStart;
    _dragStart = null;
    if (m == null || start == null) {
      return;
    }
    // An axis that lines up with another table keeps that alignment;
    // the other axis snaps to the grid.
    for (final id in selectedEntities) {
      final e = m.entity(id);
      if (e != null) {
        e
          ..x = _alignedX ? e.x : snap(e.x)
          ..y = _alignedY ? e.y : snap(e.y);
      }
    }
    guides = const <AlignmentGuide>[];
    _dragOrigin = <String, Offset>{};
    _alignedX = _alignedY = false;
    if (m.toJson() != start) {
      _pushUndo(start);
      _changed();
    } else {
      _notify();
    }
  }

  static const double grid = 16;
  static const double maxCoordinate = 100000;

  static double snap(double v) => (v / grid).round() * grid;

  // Model operations ----------------------------------------------------------------

  /// Add a table with an `id` primary key at [at] (canvas coordinates).
  String? addEntity(Offset at) {
    String? id;
    edit((ModelDoc m) {
      id = m.freshId('e');
      final name = m.freshEntityName('new_table');
      final col = ColumnDoc(id: '${id}c1', name: 'id', dataType: 'integer', nullable: false, primaryKey: true);
      m.entities.add(EntityDoc(id: id!, name: name, columns: <ColumnDoc>[col], x: snap(at.dx), y: snap(at.dy)));
    });
    if (id != null) {
      selectEntity(id!);
    }
    return id;
  }

  /// Delete the selected entities (with their relationships) or the
  /// selected relationship.
  void deleteSelection() {
    final rel = selectedRelationship;
    if (rel != null) {
      edit((ModelDoc m) => m.relationships.removeWhere((RelationshipDoc r) => r.id == rel));
      selectedRelationship = null;
      _notify();
      return;
    }
    if (selectedEntities.isEmpty) {
      return;
    }
    final ids = Set<String>.of(selectedEntities);
    edit((ModelDoc m) {
      for (final id in ids) {
        m.removeEntity(id);
      }
    });
    selectedEntities.clear();
    _notify();
  }

  void addColumn(String entityId) {
    edit((ModelDoc m) {
      final e = m.entity(entityId);
      if (e == null) {
        return;
      }
      final names = <String>{for (final c in e.columns) c.name.toLowerCase()};
      var n = e.columns.length + 1;
      while (names.contains('column_$n')) {
        n++;
      }
      e.columns.add(ColumnDoc(id: m.freshId('${e.id}c'), name: 'column_$n', dataType: 'varchar(255)'));
    });
  }

  void moveColumn(String entityId, String columnId, int delta) {
    edit((ModelDoc m) {
      final cols = m.entity(entityId)?.columns;
      if (cols == null) {
        return;
      }
      final i = cols.indexWhere((ColumnDoc c) => c.id == columnId);
      final j = i + delta;
      if (i < 0 || j < 0 || j >= cols.length) {
        return;
      }
      final c = cols.removeAt(i);
      cols.insert(j, c);
    });
  }

  /// Add a relationship from [parentId] to [childId]. For one-to-one and
  /// one-to-many the child gets a foreign key column per parent key column
  /// (an existing column of the same name is reused).
  String? addRelationship(String parentId, String childId, String cardinality, {String onDelete = 'no_action'}) {
    String? id;
    edit((ModelDoc m) {
      final parent = m.entity(parentId);
      final child = m.entity(childId);
      if (parent == null || child == null) {
        return;
      }
      id = m.freshId('r');
      final rel = RelationshipDoc(id: id!, parent: parentId, child: childId, cardinality: cardinality, onDelete: onDelete);
      if (cardinality != 'many_to_many') {
        for (final key in parent.primaryKey) {
          final fkName = '${singular(parent.name)}_${key.name}';
          var fk = child.columns.where((ColumnDoc c) => c.name.toLowerCase() == fkName.toLowerCase()).firstOrNull;
          if (fk == null) {
            fk = ColumnDoc(id: m.freshId('${child.id}c'), name: fkName, dataType: key.dataType, nullable: onDelete == 'set_null');
            child.columns.add(fk);
          }
          if (cardinality == 'one_to_one' && !fk.primaryKey) {
            fk.unique = true;
          }
          rel.columns.add(ColumnPairDoc(parent: key.id, child: fk.id));
        }
      }
      m.relationships.add(rel);
    });
    if (id != null) {
      selectRelationship(id!);
    }
    return id;
  }

  /// Singular form used for foreign key names (`customers` → `customer`).
  static String singular(String name) {
    final n = name.toLowerCase();
    if (n.endsWith('ies') && n.length > 3) {
      return '${name.substring(0, name.length - 3)}y';
    }
    if (n.endsWith('ses') || n.endsWith('xes')) {
      return name.substring(0, name.length - 2);
    }
    if (n.endsWith('s') && !n.endsWith('ss') && !n.endsWith('us') && n.length > 1) {
      return name.substring(0, name.length - 1);
    }
    return name;
  }

  Future<bool> autoLayout() => _run(() async {
    final m = model;
    if (m != null) {
      _replace(ModelDoc.fromJson(await engine.autoLayoutModel(m.toJson())));
    }
  });

  Future<List<RelationshipSuggestionDto>> suggestions() async {
    final m = model;
    if (m == null) {
      return const <RelationshipSuggestionDto>[];
    }
    try {
      return await engine.suggestModelRelationships(m.toJson());
    } catch (e) {
      app.notify('Could not suggest relationships: ${describeError(e)}', isError: true);
      return const <RelationshipSuggestionDto>[];
    }
  }

  /// Add the relationships the user accepted, as one undoable step.
  void acceptSuggestions(List<RelationshipSuggestionDto> accepted) {
    if (accepted.isEmpty) {
      return;
    }
    edit((ModelDoc m) {
      for (final s in accepted) {
        final rel = RelationshipDoc(
          id: m.freshId('r'),
          parent: s.parentId,
          child: s.childId,
          cardinality: s.cardinality,
          columns: <ColumnPairDoc>[ColumnPairDoc(parent: s.parentColumnId, child: s.childColumnId)],
        );
        m.relationships.add(rel);
      }
    });
  }

  Future<bool> resolveManyToMany(String relationshipId) => _run(() async {
    final m = model;
    if (m != null) {
      _replace(ModelDoc.fromJson(await engine.resolveModelManyToMany(m.toJson(), relationshipId)));
      selectedRelationship = null;
      _notify();
    }
  });

  Future<DdlResultDto?> generateDdl() async {
    final m = model;
    if (m == null) {
      return null;
    }
    try {
      return await engine.generateModelDdl(m.toJson());
    } catch (e) {
      app.notify('Could not generate DDL: ${describeError(e)}', isError: true);
      return null;
    }
  }

  /// The statements that would bring a connection's tables in line with the
  /// open model. Nothing is run.
  Future<MigrationPlanDto?> compareWithDatabase(
    String connectionId,
    String database,
    String? schema, {
    bool dropMissingTables = false,
  }) async {
    final m = model;
    if (m == null) {
      return null;
    }
    busy = true;
    _notify();
    try {
      return await engine.diffModelWithConnection(m.toJson(), connectionId, database, schema, dropMissingTables: dropMissingTables);
    } catch (e) {
      app.notify('Could not compare with the database: ${describeError(e)}', isError: true);
      return null;
    } finally {
      busy = false;
      _notify();
    }
  }

  // ---- persistence ----------------------------------------------------------------

  void _scheduleSave() {
    _saveTimer?.cancel();
    _saveTimer = Timer(autosaveDelay, () => unawaited(_save()));
  }

  /// Save now if there are unsaved edits.
  Future<void> flush() async {
    _saveTimer?.cancel();
    await _save();
  }

  Future<void> _save() async {
    final m = model;
    if (m == null || !hasProject) {
      return;
    }
    final json = m.toJson();
    if (json == _savedJson) {
      return;
    }
    saving = true;
    _notify();
    try {
      await engine.saveModel(json);
      _savedJson = json;
      saveError = null;
    } catch (e) {
      final msg = describeError(e);
      if (saveError != msg) {
        app.notify('Could not save the data model: $msg', isError: true);
      }
      saveError = msg;
    } finally {
      saving = false;
      _notify();
    }
  }

  void _scheduleValidate({bool immediate = false}) {
    _validateTimer?.cancel();
    _validateTimer = Timer(immediate ? Duration.zero : validateDelay, () => unawaited(_validate()));
  }

  Future<void> _validate() async {
    final m = model;
    if (m == null) {
      return;
    }
    final seq = ++_validateSeq;
    try {
      final result = await engine.validateModel(m.toJson());
      if (seq == _validateSeq && !_disposed) {
        issues = result;
        _notify();
      }
    } catch (e) {
      app.notify('Could not check the data model: ${describeError(e)}', isError: true);
    }
  }

  /// Runs [action] with [busy] set, reporting failures as notices.
  Future<bool> _run(Future<void> Function() action) async {
    busy = true;
    _notify();
    try {
      await action();
      return true;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return false;
    } finally {
      busy = false;
      _notify();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    app.removeBeforeProjectChange(_beforeProjectChange);
    app.removeListener(_onApp);
    _saveTimer?.cancel();
    _validateTimer?.cancel();
    if (dirty && hasProject) {
      // Best effort: the engine call does not touch this controller.
      unawaited(engine.saveModel(model!.toJson()).catchError((Object _) {}));
    }
    super.dispose();
  }
}
