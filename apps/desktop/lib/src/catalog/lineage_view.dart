import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show PathMetric;

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart' show describeError;
import '../engine/engine.dart';
import 'catalog_controller.dart';
import 'catalog_page.dart' show catalogKindIcon, catalogTime;
import 'lineage_controller.dart';

// ---- layout ---------------------------------------------------------------------------------

const double lineageNodeWidth = 200;
const double lineageNodeHeight = 54;
const double _colGap = 96;
const double _rowGap = 18;
const double _margin = 40;

/// Room on each side of a node for its "more" markers, so all of them can be tapped.
const double _markerRoom = 11;

Rect _withMarkerRoom(Rect r) => Rect.fromLTRB(r.left - _markerRoom, r.top, r.right + _markerRoom, r.bottom);

/// Where each node of a lineage graph is drawn: one column per depth,
/// upstream on the left, and within a column an order that keeps linked
/// nodes level with each other.
class LineageLayout {
  LineageLayout._(this.positions, this.size, this.columnOf);

  /// Top-left corner of each node, by key.
  final Map<String, Offset> positions;
  final Size size;
  final Map<String, int> columnOf;

  Rect rectOf(String key) => positions[key]! & const Size(lineageNodeWidth, lineageNodeHeight);

  static LineageLayout of(LineageGraphDto g) {
    if (g.nodes.isEmpty) {
      return LineageLayout._(const <String, Offset>{}, Size.zero, const <String, int>{});
    }
    final depths = g.nodes.map((LineageNodeDto n) => n.depth).toSet().toList()..sort();
    final columnOf = <String, int>{for (final n in g.nodes) n.key: depths.indexOf(n.depth)};
    final columns = <List<LineageNodeDto>>[
      for (final d in depths)
        g.nodes.where((LineageNodeDto n) => n.depth == d).toList()..sort((LineageNodeDto a, LineageNodeDto b) {
          final p = (a.process ? 1 : 0).compareTo(b.process ? 1 : 0);
          return p != 0 ? p : a.name.toLowerCase().compareTo(b.name.toLowerCase());
        }),
    ];
    final ins = <String, List<String>>{};
    final outs = <String, List<String>>{};
    for (final e in g.edges) {
      outs.putIfAbsent(e.from, () => <String>[]).add(e.to);
      ins.putIfAbsent(e.to, () => <String>[]).add(e.from);
    }
    final index = <String, int>{};
    void reindex() {
      for (final col in columns) {
        for (var i = 0; i < col.length; i++) {
          index[col[i].key] = i;
        }
      }
    }

    // A few sweeps of the barycentre heuristic: each node goes to the
    // average position of its neighbours in the column it was swept from.
    reindex();
    for (var pass = 0; pass < 4; pass++) {
      final forward = pass.isEven;
      final order = forward
          ? List<int>.generate(columns.length, (int i) => i)
          : List<int>.generate(columns.length, (int i) => columns.length - 1 - i);
      for (final ci in order.skip(1)) {
        final from = forward ? ci - 1 : ci + 1;
        final col = columns[ci];
        double centre(LineageNodeDto n) {
          final links = <String>[...?(forward ? ins[n.key] : outs[n.key])].where((String k) => columnOf[k] == from).toList();
          if (links.isEmpty) {
            return index[n.key]!.toDouble();
          }
          return links.map((String k) => index[k]!).reduce((int a, int b) => a + b) / links.length;
        }

        final keyed = <(double, int, LineageNodeDto)>[for (var i = 0; i < col.length; i++) (centre(col[i]), i, col[i])]
          ..sort(((double, int, LineageNodeDto) a, (double, int, LineageNodeDto) b) {
            final c = a.$1.compareTo(b.$1);
            return c != 0 ? c : a.$2.compareTo(b.$2);
          });
        columns[ci] = <LineageNodeDto>[for (final k in keyed) k.$3];
        reindex();
      }
    }

    final tallest = columns.map((List<LineageNodeDto> c) => c.length).reduce(math.max);
    final height = tallest * lineageNodeHeight + (tallest - 1) * _rowGap;
    final positions = <String, Offset>{};
    for (var ci = 0; ci < columns.length; ci++) {
      final col = columns[ci];
      final h = col.length * lineageNodeHeight + (col.length - 1) * _rowGap;
      final top = _margin + (height - h) / 2;
      for (var i = 0; i < col.length; i++) {
        positions[col[i].key] = Offset(_margin + ci * (lineageNodeWidth + _colGap), top + i * (lineageNodeHeight + _rowGap));
      }
    }
    final size = Size(_margin * 2 + columns.length * lineageNodeWidth + (columns.length - 1) * _colGap, _margin * 2 + height);
    return LineageLayout._(positions, size, columnOf);
  }
}

// ---- the view ---------------------------------------------------------------------------------

/// The Lineage view of the Catalogue workspace.
class LineageView extends StatelessWidget {
  const LineageView({super.key, required this.controller, required this.onOpenAsset});

  final CatalogController controller;

  /// Shows an asset in the Assets view.
  final void Function(String key) onOpenAsset;

  @override
  Widget build(BuildContext context) {
    final lin = controller.lineage;
    return ListenableBuilder(
      listenable: lin,
      builder: (BuildContext context, _) {
        final c = context.hds;
        final g = lin.graph;
        final Widget body;
        if (lin.focus == null) {
          body = EmptyState(
            key: const ValueKey<String>('lin-empty'),
            icon: Icons.account_tree_outlined,
            title: 'Pick an asset to see its lineage',
            message:
                'Lineage shows what an asset comes from and what it feeds: warehouse loads, views, pipelines, recipes, '
                'notebooks and data models, and links people declare. Each link says how it is known.',
            actions: <Widget>[
              FilledButton(
                key: const ValueKey<String>('lin-choose-empty'),
                onPressed: () => _chooseFocus(context, controller),
                child: const Text('Choose Asset…'),
              ),
            ],
          );
        } else if (lin.problem != null && g == null) {
          body = EmptyState(
            key: const ValueKey<String>('lin-none'),
            icon: Icons.link_off,
            title: 'No lineage for ${_shortName(lin.focus!)}',
            message:
                'Nothing is known about where it comes from or goes. Lineage comes from warehouse loads, views, pipeline '
                'and recipe definitions and runs, notebooks that ran, data models, and links declared here.',
            actions: <Widget>[
              if (lineageDeclarable(lin.focus!))
                FilledButton(
                  key: const ValueKey<String>('lin-declare-none'),
                  onPressed: () => _declareFlow(context, controller, lin.focus!, _shortName(lin.focus!)),
                  child: const Text('Declare Lineage…'),
                ),
              TextButton(onPressed: () => _chooseFocus(context, controller), child: const Text('Choose Another Asset…')),
            ],
          );
        } else if (g == null) {
          body = const Center(child: CircularProgressIndicator());
        } else {
          body = LayoutBuilder(
            builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
              axis: Axis.horizontal,
              sizedPane: SplitPane.second,
              initialExtent: box.maxWidth < 1000 ? 320 : 380,
              minFirst: 360,
              minSecond: 280,
              first: _GraphPane(controller: controller),
              second: Material(
                color: c.panel,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border(left: BorderSide(color: c.border)),
                  ),
                  child: _NodeDetail(controller: controller, onOpenAsset: onOpenAsset),
                ),
              ),
            ),
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _LineageBar(controller: controller),
            if (lin.loading) const LinearProgressIndicator(minHeight: 2) else const SizedBox(height: 2),
            Expanded(child: body),
          ],
        );
      },
    );
  }
}

String _shortName(String key) {
  final rest = key.contains(':') ? key.substring(key.indexOf(':') + 1) : key;
  final last = rest.split('/').last;
  try {
    return Uri.decodeComponent(last);
  } on ArgumentError {
    return last;
  }
}

String lineageKindLabel(String kind) => kind == 'run_table' ? 'Table of a pipeline run' : catalogKindLabel(kind);

IconData lineageKindIcon(String kind) => kind == 'run_table' ? Icons.table_rows_outlined : catalogKindIcon(kind);

class _LineageBar extends StatelessWidget {
  const _LineageBar({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final lin = controller.lineage;
    final focus = lin.focus == null ? null : (lin.node(lin.focus!)?.name ?? _shortName(lin.focus!));
    Widget stepper(String label, String key, int value, void Function(int) set) => Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        Text(label, style: TextStyle(color: c.textMuted)),
        const SizedBox(width: HdsSpace.xs),
        ToolbarIconButton(
          key: ValueKey<String>('lin-$key-less'),
          icon: Icons.remove,
          tooltip: '$label: fewer steps',
          onPressed: lin.focus != null && value > 0 ? () => set(value - 1) : null,
        ),
        SizedBox(
          width: 22,
          child: Text(
            '$value',
            key: ValueKey<String>('lin-$key-value'),
            textAlign: TextAlign.center,
            style: const TextStyle(fontWeight: FontWeight.w600),
          ),
        ),
        ToolbarIconButton(
          key: ValueKey<String>('lin-$key-more'),
          icon: Icons.add,
          tooltip: '$label: more steps',
          onPressed: lin.focus != null && value < LineageController.maxDepth ? () => set(value + 1) : null,
        ),
      ],
    );
    return Container(
      height: HdsSize.toolbarHeight,
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Tooltip(
            message: 'Show the lineage of another asset',
            child: TextButton.icon(
              key: const ValueKey<String>('lin-choose'),
              onPressed: () => _chooseFocus(context, controller),
              icon: const Icon(Icons.center_focus_strong_outlined, size: 16),
              label: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 220),
                child: Text(focus ?? 'Choose Asset…', overflow: TextOverflow.ellipsis),
              ),
            ),
          ),
          const ToolbarSeparator(),
          stepper('Upstream', 'up', lin.up, (int v) => unawaited(lin.setDepth(up: v))),
          const SizedBox(width: HdsSpace.lg),
          stepper('Downstream', 'down', lin.down, (int v) => unawaited(lin.setDepth(down: v))),
          const ToolbarSeparator(),
          Tooltip(
            message: 'Reads the project, warehouses and run history again',
            child: TextButton.icon(
              key: const ValueKey<String>('lin-rebuild'),
              onPressed: lin.focus != null && !lin.loading ? () => unawaited(lin.refresh()) : null,
              icon: const Icon(Icons.refresh, size: 16),
              label: const Text('Rebuild'),
            ),
          ),
          const Spacer(),
          if (lin.graph != null)
            Text(
              '${lin.graph!.nodes.length} shown · built ${catalogTime(lin.graph!.builtAt)}',
              key: const ValueKey<String>('lin-summary'),
              style: TextStyle(color: c.textMuted),
            ),
        ],
      ),
    );
  }
}

Future<void> _chooseFocus(BuildContext context, CatalogController ctl) async {
  final key = await showDialog<String>(
    context: context,
    builder: (BuildContext ctx) => _ChooseAssetDialog(engine: ctl.engine),
  );
  if (key != null) {
    await ctl.lineage.show(key, rebuild: ctl.lineage.graph == null);
  }
}

Future<void> _declareFlow(BuildContext context, CatalogController ctl, String key, String name) async {
  final before = await ctl.lineage.declared(key);
  if (before == null || !context.mounted) {
    return;
  }
  final result = await showDialog<(List<String>, List<String>)>(
    context: context,
    builder: (BuildContext ctx) => _DeclareDialog(engine: ctl.engine, keyOf: key, name: name, before: before),
  );
  if (result != null) {
    await ctl.lineage.declare(key, result.$1, result.$2);
  }
}

// ---- the graph ------------------------------------------------------------------------------

class _GraphPane extends StatefulWidget {
  const _GraphPane({required this.controller});

  final CatalogController controller;

  @override
  State<_GraphPane> createState() => _GraphPaneState();
}

class _GraphPaneState extends State<_GraphPane> {
  final TransformationController _view = TransformationController();
  LineageGraphDto? _laidOut;
  LineageLayout? _layout;
  String? _centredOn;
  Size _viewport = Size.zero;

  @override
  void dispose() {
    _view.dispose();
    super.dispose();
  }

  LineageLayout _layoutOf(LineageGraphDto g) {
    if (!identical(g, _laidOut)) {
      _laidOut = g;
      _layout = LineageLayout.of(g);
    }
    return _layout!;
  }

  /// Puts the focus in the middle of the view (at the current zoom).
  void _centre(LineageLayout layout, String focus) {
    final p = layout.positions[focus];
    if (p == null || _viewport.isEmpty) {
      return;
    }
    final scale = _view.value.getMaxScaleOnAxis();
    final centre = p + const Offset(lineageNodeWidth / 2, lineageNodeHeight / 2);
    final dx = _viewport.width / 2 - centre.dx * scale;
    final dy = _viewport.height / 2 - centre.dy * scale;
    _view.value = Matrix4.identity()
      ..translateByDouble(dx, dy, 0, 1)
      ..scaleByDouble(scale, scale, 1, 1);
  }

  void _zoom(double by) {
    final s = (_view.value.getMaxScaleOnAxis() * by).clamp(0.3, 2.0);
    final centre = Offset(_viewport.width / 2, _viewport.height / 2);
    final scene = _view.toScene(centre);
    _view.value = Matrix4.identity()
      ..translateByDouble(centre.dx - scene.dx * s, centre.dy - scene.dy * s, 0, 1)
      ..scaleByDouble(s, s, 1, 1);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final lin = widget.controller.lineage;
    final g = lin.graph!;
    final layout = _layoutOf(g);
    final lit = lin.highlighted;
    final via = _processesOnFlows(lin, lit);
    final selected = lin.selected;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          for (final n in g.notes) _Note(tone: HdsTone.warning, text: n),
          if (g.truncated)
            _Note(
              key: const ValueKey<String>('lin-truncated'),
              tone: HdsTone.info,
              text: 'Only the nearest ${g.nodes.length} are shown. Focus on a node further out to see past it.',
            ),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                _viewport = box.biggest;
                if (_centredOn != '${g.focus}@${identityHashCode(g)}') {
                  _centredOn = '${g.focus}@${identityHashCode(g)}';
                  // The focus may have moved: centre it once the frame is laid out.
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (mounted) {
                      _centre(layout, g.focus);
                    }
                  });
                }
                return Stack(
                  children: <Widget>[
                    Positioned.fill(
                      child: InteractiveViewer(
                        key: const ValueKey<String>('lin-canvas'),
                        transformationController: _view,
                        constrained: false,
                        minScale: 0.3,
                        maxScale: 2,
                        boundaryMargin: const EdgeInsets.all(600),
                        child: SizedBox.fromSize(
                          size: layout.size,
                          child: Stack(
                            children: <Widget>[
                              Positioned.fill(
                                child: CustomPaint(
                                  painter: _EdgePainter(
                                    graph: g,
                                    layout: layout,
                                    colors: c,
                                    selected: selected,
                                    lit: lit.isEmpty ? null : <String>{...lit.keys, ...via},
                                  ),
                                ),
                              ),
                              for (final n in g.nodes)
                                Positioned.fromRect(
                                  // Room on each side for the "more" markers, so they can be tapped.
                                  rect: _withMarkerRoom(layout.rectOf(n.key)),
                                  child: _NodeCard(
                                    node: n,
                                    focus: n.key == g.focus,
                                    selected: n.key == selected,
                                    lit: lit[n.key],
                                    dimmed: lit.isNotEmpty && !lit.containsKey(n.key) && !via.contains(n.key),
                                    onTap: () => lin.select(n.key),
                                    onFocus: () => unawaited(lin.show(n.key)),
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                    Positioned(
                      left: HdsSpace.md,
                      bottom: HdsSpace.md,
                      child: _Legend(colors: c),
                    ),
                    Positioned(
                      right: HdsSpace.md,
                      bottom: HdsSpace.md,
                      child: DecoratedBox(
                        decoration: BoxDecoration(
                          color: c.panel,
                          borderRadius: BorderRadius.circular(HdsRadius.md),
                          border: Border.all(color: c.border),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            ToolbarIconButton(icon: Icons.zoom_out, tooltip: 'Zoom out', onPressed: () => _zoom(1 / 1.25)),
                            ToolbarIconButton(icon: Icons.zoom_in, tooltip: 'Zoom in', onPressed: () => _zoom(1.25)),
                            ToolbarIconButton(
                              key: const ValueKey<String>('lin-centre'),
                              icon: Icons.filter_center_focus,
                              tooltip: 'Centre on the focus',
                              onPressed: () => _centre(layout, g.focus),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

/// Processes (pipelines, recipes, notebooks) that sit between the two ends
/// of a highlighted column flow.
Set<String> _processesOnFlows(LineageController lin, Map<String, Set<String>> lit) {
  final g = lin.graph;
  final ref = lin.column;
  if (g == null || ref == null) {
    return const <String>{};
  }
  final out = <String>{};
  for (final f in lin.flowsOf(ref)) {
    for (final e in g.edges.where((LineageEdgeDto e) => e.from == f.from)) {
      if (g.edges.any((LineageEdgeDto x) => x.from == e.to && x.to == f.to)) {
        out.add(e.to);
      }
    }
  }
  return out;
}

class _Note extends StatelessWidget {
  const _Note({super.key, required this.tone, required this.text});

  final HdsTone tone;
  final String text;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = tone.color(c);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.08),
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Icon(tone == HdsTone.warning ? Icons.warning_amber_rounded : Icons.info_outline, size: 16, color: color),
          const SizedBox(width: HdsSpace.md),
          Expanded(child: Text(text)),
        ],
      ),
    );
  }
}

Color _evidenceColor(HdsColors c, LineageEvidence e) => switch (e) {
  LineageEvidence.observed => c.success,
  LineageEvidence.declared => c.info,
  LineageEvidence.inferred => c.textMuted,
};

/// Solid for observed, dashed for declared, dotted for inferred.
List<double>? _dashes(LineageEvidence e) => switch (e) {
  LineageEvidence.observed => null,
  LineageEvidence.declared => const <double>[7, 4],
  LineageEvidence.inferred => const <double>[1.5, 4],
};

Path _dashed(Path path, List<double>? pattern) {
  if (pattern == null) {
    return path;
  }
  final out = Path();
  for (final PathMetric m in path.computeMetrics()) {
    var d = 0.0;
    var i = 0;
    while (d < m.length) {
      final len = pattern[i % pattern.length];
      if (i.isEven) {
        out.addPath(m.extractPath(d, math.min(d + len, m.length)), Offset.zero);
      }
      d += len;
      i++;
    }
  }
  return out;
}

class _EdgePainter extends CustomPainter {
  _EdgePainter({required this.graph, required this.layout, required this.colors, required this.selected, required this.lit});

  final LineageGraphDto graph;
  final LineageLayout layout;
  final HdsColors colors;
  final String? selected;

  /// Nodes on a highlighted column flow; null when no column is selected.
  final Set<String>? lit;

  @override
  void paint(Canvas canvas, Size size) {
    // Edges of the selected node last, so they are drawn on top.
    final edges = <LineageEdgeDto>[...graph.edges]
      ..sort((LineageEdgeDto a, LineageEdgeDto b) => (_touches(a) ? 1 : 0).compareTo(_touches(b) ? 1 : 0));
    for (final e in edges) {
      final from = layout.positions[e.from];
      final to = layout.positions[e.to];
      if (from == null || to == null) {
        continue;
      }
      final evidence = lineageEvidence(e.evidence);
      final forward = layout.columnOf[e.to]! > layout.columnOf[e.from]!;
      final start = from + const Offset(lineageNodeWidth, lineageNodeHeight / 2);
      final end = forward ? to + const Offset(0, lineageNodeHeight / 2) : to + const Offset(lineageNodeWidth, lineageNodeHeight / 2);
      final bend = forward ? (end.dx - start.dx) / 2 : 56.0;
      final path = Path()
        ..moveTo(start.dx, start.dy)
        ..cubicTo(start.dx + bend, start.dy, forward ? end.dx - bend : end.dx + bend, end.dy, end.dx, end.dy);
      final onFlow = lit != null && lit!.contains(e.from) && lit!.contains(e.to);
      final emphasised = _touches(e) || onFlow;
      final faded = (lit != null && !onFlow) || (lit == null && selected != null && !_touches(e) && selected != graph.focus);
      final color = onFlow ? colors.accent : _evidenceColor(colors, evidence);
      final paint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeWidth = emphasised ? 2.4 : 1.5
        ..color = color.withValues(alpha: faded ? 0.3 : (emphasised ? 1 : 0.8));
      canvas.drawPath(_dashed(path, _dashes(evidence)), paint);
      // Arrowhead along the curve's last direction.
      final dir = forward ? 0.0 : math.pi;
      const len = 8.0;
      final head = Path()
        ..moveTo(end.dx, end.dy)
        ..lineTo(end.dx - len * math.cos(dir - 0.45), end.dy - len * math.sin(dir - 0.45))
        ..lineTo(end.dx - len * math.cos(dir + 0.45), end.dy - len * math.sin(dir + 0.45))
        ..close();
      canvas.drawPath(head, Paint()..color = paint.color);
    }
  }

  bool _touches(LineageEdgeDto e) => selected != null && (e.from == selected || e.to == selected);

  @override
  bool shouldRepaint(_EdgePainter old) =>
      !identical(old.graph, graph) || old.selected != selected || old.colors != colors || !_sameSet(old.lit, lit);
}

bool _sameSet(Set<String>? a, Set<String>? b) => a == null ? b == null : b != null && a.length == b.length && a.containsAll(b);

class _NodeCard extends StatelessWidget {
  const _NodeCard({
    required this.node,
    required this.focus,
    required this.selected,
    required this.lit,
    required this.dimmed,
    required this.onTap,
    required this.onFocus,
  });

  final LineageNodeDto node;
  final bool focus;
  final bool selected;

  /// Columns of a highlighted flow on this node.
  final Set<String>? lit;
  final bool dimmed;
  final VoidCallback onTap;
  final VoidCallback onFocus;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final radius = BorderRadius.circular(node.process ? lineageNodeHeight / 2 : HdsRadius.lg);
    final border = node.missing
        ? c.danger
        : selected
        ? c.accent
        : (lit != null ? c.accent : (node.catalogued ? c.borderStrong : c.textSubtle));
    final subtitle = lit != null && lit!.isNotEmpty
        ? lit!.join(', ')
        : <String>[lineageKindLabel(node.kind), if (node.location.isNotEmpty) node.location].join(' · ');
    final card = Opacity(
      opacity: dimmed ? 0.4 : 1,
      child: Material(
        color: focus ? c.accentSoft : (node.process ? c.panelAlt : c.panel),
        shape: RoundedRectangleBorder(
          borderRadius: radius,
          side: BorderSide(color: border, width: selected || focus ? 2 : 1),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          onDoubleTap: focus ? null : onFocus,
          child: Padding(
            padding: EdgeInsets.symmetric(horizontal: node.process ? HdsSpace.lg : HdsSpace.md),
            child: Row(
              children: <Widget>[
                Icon(lineageKindIcon(node.kind), size: 18, color: node.missing ? c.danger : (focus ? c.accent : c.textMuted)),
                const SizedBox(width: HdsSpace.md),
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        node.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontWeight: FontWeight.w600,
                          fontStyle: node.catalogued ? FontStyle.normal : FontStyle.italic,
                          decoration: node.missing ? TextDecoration.lineThrough : null,
                        ),
                      ),
                      Text(
                        subtitle,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(fontSize: HdsType.caption, color: lit != null ? c.accent : c.textMuted),
                      ),
                    ],
                  ),
                ),
                if (node.notes.isNotEmpty)
                  Tooltip(
                    message: 'Its lineage may be incomplete',
                    child: Icon(Icons.error_outline, key: ValueKey<String>('lin-incomplete-${node.key}'), size: 16, color: c.warning),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
    Widget more(String side, bool left) => Positioned(
      left: left ? 0 : null,
      right: left ? null : 0,
      top: lineageNodeHeight / 2 - 11,
      child: Tooltip(
        message: 'More ${left ? 'upstream' : 'downstream'}: focus here to see it',
        child: InkWell(
          key: ValueKey<String>('lin-more-$side-${node.key}'),
          onTap: onFocus,
          customBorder: const CircleBorder(),
          child: Container(
            width: 22,
            height: 22,
            decoration: BoxDecoration(
              color: c.panel,
              shape: BoxShape.circle,
              border: Border.all(color: c.borderStrong),
            ),
            child: Icon(Icons.more_horiz, size: 14, color: c.textMuted),
          ),
        ),
      ),
    );
    return Semantics(
      label: '${lineageKindLabel(node.kind)} ${node.name}${focus ? ', focus' : ''}${node.notes.isNotEmpty ? ', may be incomplete' : ''}',
      selected: selected,
      child: Stack(
        key: ValueKey<String>('lin-node-${node.key}'),
        clipBehavior: Clip.none,
        children: <Widget>[
          Positioned(left: _markerRoom, right: _markerRoom, top: 0, bottom: 0, child: card),
          if (node.moreUpstream && !focus) more('up', true),
          if (node.moreDownstream && !focus) more('down', false),
        ],
      ),
    );
  }
}

class _Legend extends StatelessWidget {
  const _Legend({required this.colors});

  final HdsColors colors;

  @override
  Widget build(BuildContext context) {
    final c = colors;
    return Container(
      key: const ValueKey<String>('lin-legend'),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.sm),
      decoration: BoxDecoration(
        color: c.panel,
        borderRadius: BorderRadius.circular(HdsRadius.md),
        border: Border.all(color: c.border),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          for (final e in LineageEvidence.values.reversed) ...<Widget>[
            Tooltip(
              message: lineageEvidenceHelp(e),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  CustomPaint(size: const Size(26, 10), painter: _SamplePainter(_evidenceColor(c, e), _dashes(e))),
                  const SizedBox(width: HdsSpace.xs),
                  Text(lineageEvidenceLabel(e), style: const TextStyle(fontSize: HdsType.caption)),
                ],
              ),
            ),
            const SizedBox(width: HdsSpace.lg),
          ],
          Icon(Icons.error_outline, size: 14, color: c.warning),
          const SizedBox(width: HdsSpace.xs),
          const Text('May be incomplete', style: TextStyle(fontSize: HdsType.caption)),
          const SizedBox(width: HdsSpace.lg),
          Text(
            'Italic: not in the catalogue',
            style: TextStyle(fontSize: HdsType.caption, color: c.textMuted),
          ),
        ],
      ),
    );
  }
}

class _SamplePainter extends CustomPainter {
  _SamplePainter(this.color, this.pattern);

  final Color color;
  final List<double>? pattern;

  @override
  void paint(Canvas canvas, Size size) {
    final path = Path()
      ..moveTo(0, size.height / 2)
      ..lineTo(size.width, size.height / 2);
    canvas.drawPath(
      _dashed(path, pattern),
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeWidth = 2
        ..color = color,
    );
  }

  @override
  bool shouldRepaint(_SamplePainter old) => old.color != color;
}

// ---- details --------------------------------------------------------------------------------

class _NodeDetail extends StatelessWidget {
  const _NodeDetail({required this.controller, required this.onOpenAsset});

  final CatalogController controller;
  final void Function(String key) onOpenAsset;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final lin = controller.lineage;
    final n = lin.selectedNode;
    final g = lin.graph!;
    if (n == null) {
      return const SizedBox.shrink();
    }
    final ins = lin.edgesInto(n.key);
    final outs = lin.edgesOutOf(n.key);
    final col = lin.column;
    return ListView(
      key: const ValueKey<String>('lin-detail'),
      padding: const EdgeInsets.all(HdsSpace.lg),
      children: <Widget>[
        Row(
          children: <Widget>[
            IconTile(icon: lineageKindIcon(n.kind), size: 30),
            const SizedBox(width: HdsSpace.md),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  SelectableText(n.name, key: const ValueKey<String>('lin-detail-name'), style: context.text.titleSmall),
                  Text(
                    <String>[lineageKindLabel(n.kind), if (n.location.isNotEmpty) n.location].join(' · '),
                    style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                  ),
                ],
              ),
            ),
          ],
        ),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.xs,
          runSpacing: HdsSpace.xs,
          children: <Widget>[
            if (n.key == g.focus) const StatusBadge(label: 'Focus', tone: HdsTone.accent),
            if (n.process) const StatusBadge(label: 'Process'),
            if (!n.catalogued) const StatusBadge(label: 'Not in the catalogue'),
            if (n.missing) const StatusBadge(label: 'Missing', tone: HdsTone.danger),
            if (n.notes.isNotEmpty) const StatusBadge(label: 'May be incomplete', tone: HdsTone.warning),
          ],
        ),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.sm,
          runSpacing: HdsSpace.xs,
          children: <Widget>[
            if (n.key != g.focus)
              OutlinedButton(
                key: const ValueKey<String>('lin-focus-here'),
                onPressed: () => unawaited(lin.show(n.key)),
                child: const Text('Focus Here'),
              ),
            if (n.catalogued)
              OutlinedButton(
                key: const ValueKey<String>('lin-open-asset'),
                onPressed: () => onOpenAsset(n.key),
                child: const Text('Open in Assets'),
              ),
            if (lineageDeclarable(n.key))
              OutlinedButton(
                key: const ValueKey<String>('lin-declare'),
                onPressed: lin.saving ? null : () => _declareFlow(context, controller, n.key, n.name),
                child: const Text('Declare Lineage…'),
              ),
          ],
        ),
        for (final note in n.notes) ...<Widget>[
          const SizedBox(height: HdsSpace.md),
          Container(
            padding: const EdgeInsets.all(HdsSpace.md),
            decoration: BoxDecoration(
              color: c.warning.withValues(alpha: 0.08),
              borderRadius: BorderRadius.circular(HdsRadius.md),
              border: Border.all(color: c.warning.withValues(alpha: 0.3)),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Icon(Icons.error_outline, size: 16, color: c.warning),
                const SizedBox(width: HdsSpace.sm),
                Expanded(child: Text(note)),
              ],
            ),
          ),
        ],
        _Links(title: 'Comes from', empty: 'Nothing shown upstream.', edges: ins, other: (LineageEdgeDto e) => e.from, controller: lin),
        _Links(title: 'Feeds', empty: 'Nothing shown downstream.', edges: outs, other: (LineageEdgeDto e) => e.to, controller: lin),
        if (n.columns.isNotEmpty) ...<Widget>[
          const SizedBox(height: HdsSpace.lg),
          const _Heading('Columns', help: 'Pick one to follow where it comes from and goes, where that can be read reliably.'),
          Wrap(
            spacing: HdsSpace.xs,
            runSpacing: HdsSpace.xs,
            children: <Widget>[
              for (final name in n.columns)
                ChoiceChip(
                  key: ValueKey<String>('lin-col-$name'),
                  label: Text(name),
                  visualDensity: VisualDensity.compact,
                  selected: col != null && col.node == n.key && col.column == name,
                  onSelected: (_) => lin.selectColumn((node: n.key, column: name)),
                ),
            ],
          ),
        ],
        if (col != null) ...<Widget>[const SizedBox(height: HdsSpace.lg), _ColumnFlows(controller: lin, column: col)],
        const SizedBox(height: HdsSpace.lg),
        KeyValueTable(selectable: true, labelWidth: 70, rows: <(String, String)>[('Key', n.key)]),
      ],
    );
  }
}

class _Heading extends StatelessWidget {
  const _Heading(this.text, {this.help});

  final String text;
  final String? help;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Padding(
      padding: const EdgeInsets.only(bottom: HdsSpace.sm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Text(text, style: const TextStyle(fontWeight: FontWeight.w600)),
          if (help != null)
            Text(
              help!,
              style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
            ),
        ],
      ),
    );
  }
}

class _Links extends StatelessWidget {
  const _Links({required this.title, required this.empty, required this.edges, required this.other, required this.controller});

  final String title;
  final String empty;
  final List<LineageEdgeDto> edges;
  final String Function(LineageEdgeDto) other;
  final LineageController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Padding(
      padding: const EdgeInsets.only(top: HdsSpace.lg),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _Heading('$title (${edges.length})'),
          if (edges.isEmpty) Text(empty, style: TextStyle(color: c.textMuted)),
          for (final e in edges)
            Container(
              key: ValueKey<String>('lin-link-${e.from}>${e.to}'),
              margin: const EdgeInsets.only(bottom: HdsSpace.sm),
              padding: const EdgeInsets.all(HdsSpace.md),
              decoration: BoxDecoration(
                color: c.canvas,
                borderRadius: BorderRadius.circular(HdsRadius.md),
                border: Border.all(color: c.border),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: InkWell(
                          onTap: () => controller.select(other(e)),
                          child: Text(
                            controller.node(other(e))?.name ?? other(e),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: c.accent, fontWeight: FontWeight.w600),
                          ),
                        ),
                      ),
                      _EvidenceBadge(lineageEvidence(e.evidence)),
                    ],
                  ),
                  for (final v in e.via)
                    Padding(
                      padding: const EdgeInsets.only(top: HdsSpace.xs),
                      child: Text.rich(
                        TextSpan(
                          children: <InlineSpan>[
                            TextSpan(
                              text: '${lineageEvidenceLabel(lineageEvidence(v.evidence))}: ',
                              style: TextStyle(color: c.textMuted),
                            ),
                            TextSpan(text: v.text),
                          ],
                        ),
                        style: const TextStyle(fontSize: HdsType.caption),
                      ),
                    ),
                  if (e.observedAt != null)
                    Padding(
                      padding: const EdgeInsets.only(top: HdsSpace.xs),
                      child: Text(
                        'Last seen ${catalogTime(e.observedAt)}',
                        style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                      ),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _EvidenceBadge extends StatelessWidget {
  const _EvidenceBadge(this.evidence);

  final LineageEvidence evidence;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: lineageEvidenceHelp(evidence),
    child: StatusBadge(
      label: lineageEvidenceLabel(evidence),
      tone: switch (evidence) {
        LineageEvidence.observed => HdsTone.success,
        LineageEvidence.declared => HdsTone.info,
        LineageEvidence.inferred => HdsTone.neutral,
      },
    ),
  );
}

class _ColumnFlows extends StatelessWidget {
  const _ColumnFlows({required this.controller, required this.column});

  final LineageController controller;
  final LineageColumnRef column;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final flows = controller.flowsOf(column);
    String name(String key) => controller.node(key)?.name ?? key;
    return Column(
      key: const ValueKey<String>('lin-column-flows'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _Heading('Column lineage of ${name(column.node)}.${column.column}'),
        if (flows.isEmpty)
          Text(
            'No column-level lineage is known for it. It is kept only where it can be read reliably: a single SELECT '
            'whose columns name their tables.',
            style: TextStyle(color: c.textMuted),
          ),
        for (final f in flows)
          Padding(
            padding: const EdgeInsets.only(bottom: HdsSpace.sm),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text('${name(f.from)}.${f.fromColumn} → ${name(f.to)}.${f.toColumn}'),
                      Text(
                        '${f.direct ? 'Copied as is' : 'Computed from it'} · ${f.via}',
                        style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                      ),
                    ],
                  ),
                ),
                _EvidenceBadge(lineageEvidence(f.evidence)),
              ],
            ),
          ),
      ],
    );
  }
}

// ---- dialogs --------------------------------------------------------------------------------

/// The catalogue's assets, filtered as the person types; the tapped one is picked.
class _AssetPicker extends StatefulWidget {
  const _AssetPicker({required this.engine, required this.selected, required this.onSelect, this.exclude = const <String>{}});

  final Engine engine;
  final String? selected;
  final void Function(String key, String name) onSelect;
  final Set<String> exclude;

  @override
  State<_AssetPicker> createState() => _AssetPickerState();
}

class _AssetPickerState extends State<_AssetPicker> {
  List<CatalogHitDto>? _hits;
  String? _error;
  String _filter = '';

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final r = await widget.engine.catalogSearch('', noCatalogFilter, limit: 10000);
      if (mounted) {
        setState(() => _hits = r.hits);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _error = describeError(e));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final f = _filter.trim().toLowerCase();
    final shown = (_hits ?? const <CatalogHitDto>[])
        .where(
          (CatalogHitDto h) =>
              !widget.exclude.contains(h.key) &&
              (f.isEmpty || h.name.toLowerCase().contains(f) || h.location.toLowerCase().contains(f) || h.key.toLowerCase() == f),
        )
        .toList();
    // A key typed in full (for something not in this computer's catalogue).
    final typed = _filter.trim();
    final typedKey = typed.contains(':') && !shown.any((CatalogHitDto h) => h.key == typed) && !widget.exclude.contains(typed);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        TextField(
          key: const ValueKey<String>('lin-pick-filter'),
          autofocus: true,
          onChanged: (String v) => setState(() => _filter = v),
          decoration: const InputDecoration(
            isDense: true,
            hintText: 'Filter by name or place, or type a key such as file:exports/out.csv',
            prefixIcon: Icon(Icons.search, size: 16),
          ),
        ),
        const SizedBox(height: HdsSpace.sm),
        Expanded(
          child: _error != null
              ? Text(_error!, style: TextStyle(color: c.danger))
              : _hits == null
              ? const Center(child: CircularProgressIndicator())
              : ListView(
                  children: <Widget>[
                    if (typedKey)
                      ListTile(
                        key: const ValueKey<String>('lin-pick-typed'),
                        dense: true,
                        selected: widget.selected == typed,
                        selectedTileColor: c.selection,
                        leading: const Icon(Icons.key, size: 18),
                        title: Text('Use the key “$typed”'),
                        onTap: () => widget.onSelect(typed, _shortName(typed)),
                      ),
                    if (shown.isEmpty && !typedKey)
                      Padding(
                        padding: const EdgeInsets.all(HdsSpace.lg),
                        child: Text('Nothing in the catalogue matches.', style: TextStyle(color: c.textMuted)),
                      ),
                    for (final h in shown)
                      ListTile(
                        key: ValueKey<String>('lin-pick-${h.key}'),
                        dense: true,
                        selected: widget.selected == h.key,
                        selectedTileColor: c.selection,
                        leading: Icon(catalogKindIcon(h.kind), size: 18),
                        title: Text(h.name),
                        subtitle: Text(
                          <String>[catalogKindLabel(h.kind), if (h.location.isNotEmpty) h.location].join(' · '),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        onTap: () => widget.onSelect(h.key, h.name),
                      ),
                  ],
                ),
        ),
      ],
    );
  }
}

class _ChooseAssetDialog extends StatefulWidget {
  const _ChooseAssetDialog({required this.engine});

  final Engine engine;

  @override
  State<_ChooseAssetDialog> createState() => _ChooseAssetDialogState();
}

class _ChooseAssetDialogState extends State<_ChooseAssetDialog> {
  String? _selected;

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Show the lineage of'),
    content: SizedBox(
      width: 520,
      height: 400,
      child: _AssetPicker(
        engine: widget.engine,
        selected: _selected,
        onSelect: (String key, String name) => setState(() => _selected = key),
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
      FilledButton(
        key: const ValueKey<String>('lin-choose-confirm'),
        onPressed: _selected == null ? null : () => Navigator.of(context).pop(_selected),
        child: const Text('Show Lineage'),
      ),
    ],
  );
}

class _DeclareDialog extends StatefulWidget {
  const _DeclareDialog({required this.engine, required this.keyOf, required this.name, required this.before});

  final Engine engine;
  final String keyOf;
  final String name;
  final LineageDeclaredDto before;

  @override
  State<_DeclareDialog> createState() => _DeclareDialogState();
}

class _DeclareDialogState extends State<_DeclareDialog> {
  late final List<String> _up = <String>[...widget.before.upstream];
  late final List<String> _down = <String>[...widget.before.downstream];
  final Map<String, String> _names = <String, String>{};
  String? _picked;

  static const int _max = 50;

  String _label(String key) => _names[key] ?? _shortName(key);

  void _add(List<String> to) {
    final k = _picked;
    if (k == null || to.contains(k) || to.length >= _max) {
      return;
    }
    setState(() {
      to.add(k);
      _picked = null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget list(String title, String help, List<String> keys, String side) => Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(title, style: const TextStyle(fontWeight: FontWeight.w600)),
        Text(
          help,
          style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
        ),
        const SizedBox(height: HdsSpace.xs),
        if (keys.isEmpty) Text('None', style: TextStyle(color: c.textSubtle)),
        Wrap(
          spacing: HdsSpace.xs,
          runSpacing: HdsSpace.xs,
          children: <Widget>[
            for (final k in keys)
              Tooltip(
                message: k,
                child: InputChip(
                  key: ValueKey<String>('lin-decl-$side-$k'),
                  label: Text(_label(k)),
                  visualDensity: VisualDensity.compact,
                  onDeleted: () => setState(() => keys.remove(k)),
                  deleteButtonTooltipMessage: 'Remove',
                ),
              ),
          ],
        ),
      ],
    );
    final canAdd = _picked != null;
    return AlertDialog(
      title: Text('Declare the lineage of ${widget.name}'),
      content: SizedBox(
        width: 600,
        height: 500,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'Write down links the app cannot see, such as what a notebook\'s Python code reads, or a file another '
              'tool exports. They are kept in the project\'s catalogue and shown as declared.',
              style: TextStyle(color: c.textMuted),
            ),
            const SizedBox(height: HdsSpace.md),
            list('Comes from', 'What it is made from', _up, 'up'),
            const SizedBox(height: HdsSpace.md),
            list('Feeds', 'What is made from it', _down, 'down'),
            const Divider(height: HdsSpace.xl),
            Expanded(
              child: _AssetPicker(
                engine: widget.engine,
                selected: _picked,
                exclude: <String>{widget.keyOf},
                onSelect: (String key, String name) => setState(() {
                  _picked = key;
                  _names[key] = name;
                }),
              ),
            ),
            const SizedBox(height: HdsSpace.sm),
            Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    _picked == null ? 'Pick an asset above, then add it.' : _label(_picked!),
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: c.textMuted),
                  ),
                ),
                OutlinedButton.icon(
                  key: const ValueKey<String>('lin-decl-add-up'),
                  onPressed: canAdd ? () => _add(_up) : null,
                  icon: const Icon(Icons.arrow_back, size: 16),
                  label: const Text('Comes From'),
                ),
                const SizedBox(width: HdsSpace.sm),
                OutlinedButton.icon(
                  key: const ValueKey<String>('lin-decl-add-down'),
                  onPressed: canAdd ? () => _add(_down) : null,
                  icon: const Icon(Icons.arrow_forward, size: 16),
                  label: const Text('Feeds'),
                ),
              ],
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('lin-decl-save'),
          onPressed: () => Navigator.of(context).pop((<String>[..._up], <String>[..._down])),
          child: const Text('Save'),
        ),
      ],
    );
  }
}
