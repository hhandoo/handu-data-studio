import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// How an edge or column flow is known, strongest last.
enum LineageEvidence { inferred, declared, observed }

LineageEvidence lineageEvidence(String token) => switch (token) {
  'observed' => LineageEvidence.observed,
  'declared' => LineageEvidence.declared,
  _ => LineageEvidence.inferred,
};

String lineageEvidenceLabel(LineageEvidence e) => switch (e) {
  LineageEvidence.observed => 'Observed',
  LineageEvidence.declared => 'Declared',
  LineageEvidence.inferred => 'Inferred',
};

String lineageEvidenceHelp(LineageEvidence e) => switch (e) {
  LineageEvidence.observed => 'The app did it and recorded it (a load, a pipeline run, a notebook read or write).',
  LineageEvidence.declared => 'Written down: a definition the app runs, or a link someone declared in the catalogue.',
  LineageEvidence.inferred => 'Read from SQL text or matched by name. It may be incomplete.',
};

/// Whether people can declare lineage for [key] (catalogue keys; tables a
/// pipeline run keeps only for itself are not).
bool lineageDeclarable(String key) => !key.startsWith('run:');

/// One column of one node.
typedef LineageColumnRef = ({String node, String column});

/// The lineage view of the Catalogue: the graph around one asset, a
/// selected node, and a selected column whose flows are highlighted.
///
/// The graph is built by the engine from what the project holds; [show]
/// with `rebuild` reads everything again, other changes (a new focus, a
/// depth) reuse the last build. Errors go to the Messages panel, except
/// "nothing is known", which the view shows.
class LineageController extends ChangeNotifier {
  LineageController(this.engine, this.app);

  final Engine engine;
  final AppController app;

  static const int maxDepth = 10;

  String? focus;
  int up = 2;
  int down = 2;
  LineageGraphDto? graph;
  bool loading = false;

  /// Why there is no graph for [focus] (nothing is known about it).
  String? problem;

  /// The node whose details are shown; the focus by default.
  String? selected;
  LineageColumnRef? column;

  /// A declaration being saved.
  bool saving = false;

  int _seq = 0;
  bool _disposed = false;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  LineageNodeDto? node(String key) => graph?.nodes.where((LineageNodeDto n) => n.key == key).firstOrNull;
  LineageNodeDto? get selectedNode => selected == null ? null : node(selected!);

  /// Forgets everything (another project was opened).
  void clear() {
    _seq++;
    focus = null;
    graph = null;
    problem = null;
    selected = null;
    column = null;
    loading = false;
    _notify();
  }

  /// Shows the lineage around [key]. [rebuild] reads the project again.
  Future<void> show(String key, {bool rebuild = false}) async {
    if (key != focus) {
      column = null;
    }
    focus = key;
    selected = key;
    await _load(rebuild: rebuild);
  }

  /// Builds the graph again from what the project holds now.
  Future<void> refresh() async {
    if (focus != null) {
      await _load(rebuild: true);
    }
  }

  Future<void> setDepth({int? up, int? down}) async {
    this.up = (up ?? this.up).clamp(0, maxDepth);
    this.down = (down ?? this.down).clamp(0, maxDepth);
    if (focus != null) {
      await _load(rebuild: false);
    } else {
      _notify();
    }
  }

  void select(String? key) {
    selected = key ?? focus;
    _notify();
  }

  /// Highlights where [ref] comes from and goes; the same column again clears it.
  void selectColumn(LineageColumnRef? ref) {
    column = ref == column ? null : ref;
    _notify();
  }

  Future<void> _load({required bool rebuild}) async {
    final key = focus;
    if (key == null) {
      return;
    }
    final seq = ++_seq;
    loading = true;
    _notify();
    try {
      final g = await engine.lineageGraph(key, up: up, down: down, rebuild: rebuild);
      if (seq == _seq && !_disposed) {
        graph = g;
        problem = null;
        if (selected == null || !g.nodes.any((LineageNodeDto n) => n.key == selected)) {
          selected = g.focus;
        }
        final col = column;
        if (col != null && !g.nodes.any((LineageNodeDto n) => n.key == col.node)) {
          column = null;
        }
      }
    } catch (e) {
      if (seq == _seq && !_disposed) {
        final text = describeError(e);
        if (text.contains('no lineage yet')) {
          graph = null;
          problem = text;
        } else {
          app.notify('Could not build the lineage: $text', isError: true);
        }
      }
    } finally {
      if (seq == _seq) {
        loading = false;
        _notify();
      }
    }
  }

  /// What people declared about [key].
  Future<LineageDeclaredDto?> declared(String key) async {
    try {
      return await engine.lineageDeclared(key);
    } catch (e) {
      app.notify('Could not read the declared lineage: ${describeError(e)}', isError: true);
      return null;
    }
  }

  /// Saves what [key] comes from and feeds, then shows the graph again.
  Future<bool> declare(String key, List<String> upstream, List<String> downstream) async {
    if (saving) {
      return false;
    }
    saving = true;
    _notify();
    try {
      await engine.lineageDeclare(key, upstream, downstream);
      if (_disposed) {
        return true;
      }
      app.notify('Saved the declared lineage of ${node(key)?.name ?? key}');
      await _load(rebuild: false);
      return true;
    } catch (e) {
      app.notify('Could not save the declared lineage: ${describeError(e)}', isError: true);
      return false;
    } finally {
      saving = false;
      _notify();
    }
  }

  // ---- reading the graph -------------------------------------------------------------------

  List<LineageEdgeDto> edgesInto(String key) => <LineageEdgeDto>[...?graph?.edges.where((LineageEdgeDto e) => e.to == key)];
  List<LineageEdgeDto> edgesOutOf(String key) => <LineageEdgeDto>[...?graph?.edges.where((LineageEdgeDto e) => e.from == key)];

  /// The column flows that lead into [ref] (all the way up) and out of it
  /// (all the way down), within the graph shown.
  List<LineageColumnDto> flowsOf(LineageColumnRef ref) {
    final g = graph;
    if (g == null) {
      return const <LineageColumnDto>[];
    }
    final found = <LineageColumnDto>{};
    void walk(LineageColumnRef start, bool upstream) {
      final todo = <LineageColumnRef>[start];
      final seen = <LineageColumnRef>{start};
      while (todo.isNotEmpty) {
        final at = todo.removeLast();
        for (final f in g.columns) {
          final hit = upstream ? (f.to == at.node && f.toColumn == at.column) : (f.from == at.node && f.fromColumn == at.column);
          if (!hit) {
            continue;
          }
          found.add(f);
          final next = upstream ? (node: f.from, column: f.fromColumn) : (node: f.to, column: f.toColumn);
          if (seen.add(next)) {
            todo.add(next);
          }
        }
      }
    }

    walk(ref, true);
    walk(ref, false);
    return found.toList();
  }

  /// The nodes a selected column's flows touch, with the columns on each.
  Map<String, Set<String>> get highlighted {
    final ref = column;
    if (ref == null) {
      return const <String, Set<String>>{};
    }
    final out = <String, Set<String>>{
      ref.node: <String>{ref.column},
    };
    for (final f in flowsOf(ref)) {
      out.putIfAbsent(f.from, () => <String>{}).add(f.fromColumn);
      out.putIfAbsent(f.to, () => <String>{}).add(f.toColumn);
    }
    return out;
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
