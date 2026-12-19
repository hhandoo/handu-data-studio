import 'dart:math' as math;

import 'package:design_system/design_system.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';
import 'alignment.dart';
import 'model_doc.dart';
import 'modeler_controller.dart';

/// Card geometry; matches `hds_modeler::layout` so engine auto layout and
/// the canvas agree on sizes.
abstract final class CardMetrics {
  static const double width = 240;
  static const double header = 36;
  static const double row = 24;
  static const double padding = 8;

  static double height(int columns) => header + row * math.max(columns, 1) + padding;

  static Rect rect(EntityDoc e) => Rect.fromLTWH(e.x, e.y, width, height(e.columns.length));

  /// Vertical centre of a column row, or of the header when [columnId] is
  /// not on the entity.
  static double rowCentre(EntityDoc e, String? columnId) {
    final i = columnId == null ? -1 : e.columns.indexWhere((ColumnDoc c) => c.id == columnId);
    return i < 0 ? e.y + header / 2 : e.y + header + row * i + row / 2;
  }
}

/// Bounds of all entity cards, or null for an empty model.
Rect? modelBounds(ModelDoc m) {
  Rect? r;
  for (final e in m.entities) {
    final c = CardMetrics.rect(e);
    r = r == null ? c : r.expandToInclude(c);
  }
  return r;
}

/// Top-left position for a new one-column card, as close to [preferred] as
/// possible without covering (or touching) an existing card.
Offset freeSpot(ModelDoc m, Offset preferred) {
  const gap = 32.0;
  final size = Size(CardMetrics.width, CardMetrics.height(1));
  final taken = <Rect>[for (final e in m.entities) CardMetrics.rect(e).inflate(gap)];
  bool free(Offset o) => !taken.any((Rect r) => r.overlaps(o & size));
  final steps = <Offset>[
    for (var i = -8; i <= 8; i++)
      for (var j = -8; j <= 8; j++) Offset(i * (CardMetrics.width + gap) / 2, j * (CardMetrics.header + CardMetrics.row * 2)),
  ]..sort((Offset a, Offset b) => a.distanceSquared.compareTo(b.distanceSquared));
  for (final s in steps) {
    if (free(preferred + s)) {
      return preferred + s;
    }
  }
  final bounds = modelBounds(m);
  return bounds == null ? preferred : Offset(bounds.right + gap * 2, bounds.top);
}

/// Room kept between a relationship line and a card it passes.
const double _clearance = 12;

/// The polyline drawn for a relationship, from the parent end to the child
/// end. Lines leave and enter cards horizontally, and run around other cards
/// rather than behind them.
///
/// Each end may use the left or right edge of its card. For each choice the
/// candidates are a "Z" with one vertical channel, and a detour with one
/// horizontal channel; channels are tried in the gap between the cards and
/// beside every card near the line. The shortest candidate that crosses no
/// card wins, with a cost per bend so simple lines are preferred. When every
/// candidate crosses a card, the one crossing fewest is used.
List<Offset> relationshipRoute(ModelDoc m, RelationshipDoc r) {
  final p = m.entity(r.parent);
  final c = m.entity(r.child);
  if (p == null || c == null) {
    return const <Offset>[];
  }
  final pr = CardMetrics.rect(p);
  final cr = CardMetrics.rect(c);
  final pair = r.columns.isEmpty ? null : r.columns.first;
  final py = CardMetrics.rowCentre(p, pair?.parent);
  final cy = CardMetrics.rowCentre(c, pair?.child);
  const stub = 24.0;
  if (identical(p, c)) {
    final x = pr.right + stub * 1.5;
    return <Offset>[Offset(pr.right, py), Offset(x, py), Offset(x, cy + CardMetrics.row), Offset(pr.right, cy + CardMetrics.row)];
  }

  // Only cards near the two ends can be in the way.
  final near = pr.expandToInclude(cr).inflate(CardMetrics.width);
  final others = <Rect>[
    for (final e in m.entities)
      if (e.id != p.id && e.id != c.id && CardMetrics.rect(e).overlaps(near)) CardMetrics.rect(e).inflate(_clearance),
  ];
  // The line may touch its own cards only where it leaves and enters them.
  final own = <Rect>[pr.deflate(1), cr.deflate(1)];

  List<Offset> best = const <Offset>[];
  var bestCost = double.infinity;
  void consider(List<Offset> points) {
    final route = _simplify(points);
    var cost = (route.length - 2) * 24.0;
    for (var i = 0; i + 1 < route.length && cost < bestCost; i++) {
      final seg = Rect.fromPoints(route[i], route[i + 1]);
      cost += (route[i + 1] - route[i]).distance;
      for (final o in others) {
        if (seg.overlaps(o)) {
          cost += 100000;
        }
      }
      for (final o in own) {
        if (seg.overlaps(o)) {
          cost += 100000;
        }
      }
    }
    if (cost < bestCost) {
      bestCost = cost;
      best = route;
    }
  }

  final channelsX = <double>{
    for (final o in others) ...<double>[o.left, o.right],
  };
  final channelsY = <double>{
    py,
    cy,
    pr.top - _clearance,
    pr.bottom + _clearance,
    cr.top - _clearance,
    cr.bottom + _clearance,
    for (final o in others) ...<double>[o.top, o.bottom],
  };
  for (final parentRight in <bool>[true, false]) {
    for (final childRight in <bool>[false, true]) {
      final s = Offset(parentRight ? pr.right : pr.left, py);
      final s1 = Offset(s.dx + (parentRight ? stub : -stub), py);
      final e = Offset(childRight ? cr.right : cr.left, cy);
      final e1 = Offset(e.dx + (childRight ? stub : -stub), cy);
      bool fits(double x) => (parentRight ? x >= s1.dx : x <= s1.dx) && (childRight ? x >= e1.dx : x <= e1.dx);
      for (final x in <double>{(s1.dx + e1.dx) / 2, s1.dx, e1.dx, ...channelsX}) {
        if (fits(x)) {
          consider(<Offset>[s, Offset(x, py), Offset(x, cy), e]);
        }
      }
      for (final y in channelsY) {
        consider(<Offset>[s, s1, Offset(s1.dx, y), Offset(e1.dx, y), e1, e]);
      }
    }
  }
  return best;
}

/// Drops repeated points and points in the middle of a straight run.
List<Offset> _simplify(List<Offset> points) {
  final out = <Offset>[];
  for (final p in points) {
    if (out.isNotEmpty && out.last == p) {
      continue;
    }
    if (out.length >= 2) {
      final a = out[out.length - 2];
      final b = out.last;
      if ((a.dx == b.dx && b.dx == p.dx) || (a.dy == b.dy && b.dy == p.dy)) {
        out.removeLast();
      }
    }
    out.add(p);
  }
  return out;
}

double _distanceToSegment(Offset p, Offset a, Offset b) {
  final ab = b - a;
  final len2 = ab.dx * ab.dx + ab.dy * ab.dy;
  if (len2 == 0) {
    return (p - a).distance;
  }
  final t = (((p - a).dx * ab.dx + (p - a).dy * ab.dy) / len2).clamp(0.0, 1.0);
  return (p - (a + ab * t)).distance;
}

/// The relationship whose line passes within [tolerance] of [point].
String? relationshipAt(ModelDoc m, Offset point, {double tolerance = 6}) {
  for (final r in m.relationships.reversed) {
    final route = relationshipRoute(m, r);
    for (var i = 0; i + 1 < route.length; i++) {
      if (_distanceToSegment(point, route[i], route[i + 1]) <= tolerance) {
        return r.id;
      }
    }
  }
  return null;
}

/// Pan/zoom canvas with draggable entity cards and crow's-foot
/// relationship lines.
class ModelCanvas extends StatefulWidget {
  const ModelCanvas({super.key, required this.controller, required this.transform, this.highlight = const <String>{}});

  final ModelerController controller;
  final TransformationController transform;

  /// Entities matching the current search.
  final Set<String> highlight;

  @override
  State<ModelCanvas> createState() => _ModelCanvasState();
}

class _ModelCanvasState extends State<ModelCanvas> {
  final GlobalKey _viewerKey = GlobalKey(debugLabel: 'model-canvas');
  Offset? _lastScene;

  ModelerController get _ctl => widget.controller;

  Offset? _toScene(Offset global) {
    final box = _viewerKey.currentContext?.findRenderObject();
    if (box is! RenderBox || !box.hasSize) {
      return null;
    }
    return widget.transform.toScene(box.globalToLocal(global));
  }

  void _panStart(String id, DragStartDetails d) {
    _lastScene = _toScene(d.globalPosition);
    _ctl.beginDrag(id);
  }

  void _panUpdate(DragUpdateDetails d) {
    final now = _toScene(d.globalPosition);
    final last = _lastScene;
    if (now == null || last == null) {
      return;
    }
    _lastScene = now;
    _ctl.dragBy(now - last);
  }

  void _panEnd() {
    _lastScene = null;
    _ctl.endDrag();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final m = _ctl.model;
    if (m == null) {
      return const SizedBox.shrink();
    }
    final bounds = modelBounds(m);
    final size = Size(math.max(3000, (bounds?.right ?? 0) + 1200), math.max(2000, (bounds?.bottom ?? 0) + 1200));
    return Container(
      color: c.canvas,
      child: InteractiveViewer(
        key: _viewerKey,
        transformationController: widget.transform,
        constrained: false,
        minScale: 0.2,
        maxScale: 2.5,
        boundaryMargin: const EdgeInsets.all(400),
        child: SizedBox(
          width: size.width,
          height: size.height,
          child: Stack(
            children: <Widget>[
              Positioned.fill(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTapUp: (TapUpDetails d) {
                    final rel = relationshipAt(m, d.localPosition);
                    if (rel != null) {
                      _ctl.selectRelationship(rel);
                    } else {
                      _ctl.clearSelection();
                    }
                  },
                  onDoubleTapDown: (TapDownDetails d) => _ctl.addEntity(d.localPosition),
                  child: CustomPaint(
                    painter: _ModelPainter(
                      model: m,
                      selectedRelationship: _ctl.selectedRelationship,
                      selectedEntities: _ctl.selectedEntities,
                      line: c.textMuted,
                      accent: c.accent,
                      warning: c.warning,
                      grid: c.border.withValues(alpha: 0.35),
                      guides: _ctl.guides,
                    ),
                  ),
                ),
              ),
              for (final e in m.entities)
                Positioned(
                  left: e.x,
                  top: e.y,
                  width: CardMetrics.width,
                  height: CardMetrics.height(e.columns.length),
                  child: GestureDetector(
                    onTap: () => _ctl.selectEntity(e.id, additive: HardwareKeyboard.instance.isShiftPressed),
                    onPanStart: (DragStartDetails d) => _panStart(e.id, d),
                    onPanUpdate: _panUpdate,
                    onPanEnd: (_) => _panEnd(),
                    onPanCancel: _panEnd,
                    child: EntityCard(
                      entity: e,
                      model: m,
                      selected: _ctl.selectedEntities.contains(e.id),
                      highlighted: widget.highlight.contains(e.id),
                      issues: _ctl.issues.where((ModelIssueDto i) => i.entityId == e.id).length,
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class EntityCard extends StatelessWidget {
  const EntityCard({
    super.key,
    required this.entity,
    required this.model,
    this.selected = false,
    this.highlighted = false,
    this.issues = 0,
  });

  final EntityDoc entity;
  final ModelDoc model;
  final bool selected;
  final bool highlighted;
  final int issues;

  static IconData roleIcon(String role) => switch (role) {
    'fact' => Icons.functions,
    'dimension' => Icons.view_in_ar_outlined,
    'bridge' => Icons.link,
    _ => Icons.table_chart_outlined,
  };

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final fkColumns = <String>{
      for (final r in model.relationships)
        if (r.child == entity.id) ...r.columns.map((ColumnPairDoc p) => p.child),
    };
    final borderColor = selected
        ? c.accent
        : highlighted
        ? c.warning
        : c.border;
    return Semantics(
      label: 'Table ${entity.qualifiedName}',
      selected: selected,
      child: Container(
        decoration: BoxDecoration(
          color: c.panel,
          borderRadius: BorderRadius.circular(HdsRadius.md),
          border: Border.all(color: borderColor, width: selected || highlighted ? 2 : 1),
          boxShadow: const <BoxShadow>[BoxShadow(color: Color(0x22000000), blurRadius: 6, offset: Offset(0, 2))],
        ),
        clipBehavior: Clip.antiAlias,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Container(
              height: CardMetrics.header - (selected || highlighted ? 2 : 1),
              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
              color: c.panelAlt,
              child: Row(
                children: <Widget>[
                  Icon(roleIcon(entity.role), size: HdsSize.iconSm, color: c.accent),
                  const SizedBox(width: HdsSpace.sm),
                  Expanded(
                    child: Text(
                      entity.qualifiedName,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ),
                  if (issues > 0)
                    Tooltip(
                      message: '$issues issue${issues == 1 ? '' : 's'}',
                      child: Icon(Icons.error_outline, size: HdsSize.iconSm, color: c.danger),
                    ),
                ],
              ),
            ),
            for (final col in entity.columns)
              SizedBox(
                height: CardMetrics.row,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
                  child: Row(
                    children: <Widget>[
                      SizedBox(
                        width: 18,
                        child: col.primaryKey
                            ? Icon(Icons.key, size: 13, color: c.warning)
                            : fkColumns.contains(col.id)
                            ? Icon(Icons.link, size: 13, color: c.accent)
                            : col.expression != null
                            ? Icon(Icons.functions, size: 13, color: c.textMuted)
                            : null,
                      ),
                      Expanded(
                        child: Text(
                          col.name,
                          overflow: TextOverflow.ellipsis,
                          style: context.text.bodySmall?.copyWith(fontWeight: col.nullable ? FontWeight.normal : FontWeight.w600),
                        ),
                      ),
                      const SizedBox(width: HdsSpace.sm),
                      Flexible(
                        child: Text(
                          col.dataType,
                          overflow: TextOverflow.ellipsis,
                          style: context.mono.copyWith(fontSize: HdsType.caption, color: c.textMuted),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ModelPainter extends CustomPainter {
  _ModelPainter({
    required this.model,
    required this.selectedRelationship,
    required this.selectedEntities,
    required this.line,
    required this.accent,
    required this.warning,
    required this.grid,
    this.guides = const <AlignmentGuide>[],
  }) : _signature = model.toJson();

  final ModelDoc model;
  final String? selectedRelationship;
  final Set<String> selectedEntities;
  final Color line;
  final Color accent;
  final Color warning;
  final Color grid;
  final List<AlignmentGuide> guides;
  final String _signature;
  late final String _selection = '${selectedRelationship ?? ''}|${(selectedEntities.toList()..sort()).join(',')}';

  @override
  void paint(Canvas canvas, Size size) {
    final dot = Paint()..color = grid;
    const step = ModelerController.grid * 4;
    for (var x = 0.0; x < size.width; x += step) {
      for (var y = 0.0; y < size.height; y += step) {
        canvas.drawCircle(Offset(x, y), 1, dot);
      }
    }
    for (final r in model.relationships) {
      final route = relationshipRoute(model, r);
      if (route.length < 2) {
        continue;
      }
      final selected = r.id == selectedRelationship || selectedEntities.contains(r.parent) || selectedEntities.contains(r.child);
      final paint = Paint()
        ..color = r.cardinality == 'many_to_many'
            ? warning
            : selected
            ? accent
            : line
        ..strokeWidth = r.id == selectedRelationship ? 2.5 : 1.4
        ..style = PaintingStyle.stroke;
      final path = Path()..moveTo(route.first.dx, route.first.dy);
      for (final p in route.skip(1)) {
        path.lineTo(p.dx, p.dy);
      }
      canvas.drawPath(path, paint);
      // Ends: the parent is "one" except for many-to-many; the child is
      // "many" except for one-to-one.
      _end(canvas, route[0], route[1], many: r.cardinality == 'many_to_many', paint: paint);
      _end(canvas, route[route.length - 1], route[route.length - 2], many: r.cardinality != 'one_to_one', paint: paint);
    }
    final guide = Paint()
      ..color = accent
      ..strokeWidth = 1;
    for (final g in guides) {
      // Dashed, 6 on and 4 off, a little past the tables it joins.
      for (var t = g.start - 12; t < g.end + 12; t += 10) {
        final a = g.vertical ? Offset(g.position, t) : Offset(t, g.position);
        final b = g.vertical ? Offset(g.position, t + 6) : Offset(t + 6, g.position);
        canvas.drawLine(a, b, guide);
      }
    }
  }

  /// Draws a crow's foot ([many]) or a bar at [tip], the point on the card
  /// edge; [towards] is the next point along the line.
  void _end(Canvas canvas, Offset tip, Offset towards, {required bool many, required Paint paint}) {
    final d = towards - tip;
    final len = d.distance;
    if (len == 0) {
      return;
    }
    final dir = d / len;
    final normal = Offset(-dir.dy, dir.dx);
    if (many) {
      final base = tip + dir * 12;
      canvas
        ..drawLine(base, tip + normal * 7, paint)
        ..drawLine(base, tip - normal * 7, paint)
        ..drawLine(base, tip, paint);
      final bar = tip + dir * 16;
      canvas.drawLine(bar + normal * 6, bar - normal * 6, paint);
    } else {
      for (final at in <double>[8, 13]) {
        final p = tip + dir * at;
        canvas.drawLine(p + normal * 6, p - normal * 6, paint);
      }
    }
  }

  @override
  bool shouldRepaint(_ModelPainter old) =>
      old._signature != _signature ||
      old._selection != _selection ||
      old.line != line ||
      old.accent != accent ||
      old.grid != grid ||
      !listEquals(old.guides, guides);
}

/// Overview of the whole model with the visible area; tapping or dragging
/// moves the view.
class ModelMinimap extends StatelessWidget {
  const ModelMinimap({super.key, required this.model, required this.transform, required this.viewport});

  final ModelDoc model;
  final TransformationController transform;
  final Size viewport;

  static const Size size = Size(180, 120);

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final bounds = modelBounds(model);
    if (bounds == null) {
      return const SizedBox.shrink();
    }
    final world = bounds.inflate(80);
    final scale = math.min(size.width / world.width, size.height / world.height);

    void jump(Offset local) {
      final scene = world.topLeft + local / scale;
      final zoom = transform.value.getMaxScaleOnAxis();
      transform.value = Matrix4.identity()
        ..translateByDouble(viewport.width / 2 - scene.dx * zoom, viewport.height / 2 - scene.dy * zoom, 0, 1)
        ..scaleByDouble(zoom, zoom, 1, 1);
    }

    return Semantics(
      label: 'Model overview',
      child: Container(
        width: size.width,
        height: size.height,
        decoration: BoxDecoration(
          color: c.panel.withValues(alpha: 0.92),
          border: Border.all(color: c.border),
          borderRadius: BorderRadius.circular(HdsRadius.md),
        ),
        child: GestureDetector(
          onTapDown: (TapDownDetails d) => jump(d.localPosition),
          onPanUpdate: (DragUpdateDetails d) => jump(d.localPosition),
          child: ListenableBuilder(
            listenable: transform,
            builder: (BuildContext context, _) => CustomPaint(
              size: size,
              painter: _MinimapPainter(
                model: model,
                world: world,
                scale: scale,
                visible: _visible(),
                fill: c.textMuted.withValues(alpha: 0.5),
                frame: c.accent,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Rect _visible() {
    final inv = Matrix4.inverted(transform.value);
    final tl = MatrixUtils.transformPoint(inv, Offset.zero);
    final br = MatrixUtils.transformPoint(inv, Offset(viewport.width, viewport.height));
    return Rect.fromPoints(tl, br);
  }
}

class _MinimapPainter extends CustomPainter {
  _MinimapPainter({
    required this.model,
    required this.world,
    required this.scale,
    required this.visible,
    required this.fill,
    required this.frame,
  });

  final ModelDoc model;
  final Rect world;
  final double scale;
  final Rect visible;
  final Color fill;
  final Color frame;

  Rect _map(Rect r) => Rect.fromLTWH((r.left - world.left) * scale, (r.top - world.top) * scale, r.width * scale, r.height * scale);

  @override
  void paint(Canvas canvas, Size size) {
    canvas.clipRect(Offset.zero & size);
    final p = Paint()..color = fill;
    for (final e in model.entities) {
      canvas.drawRect(_map(CardMetrics.rect(e)), p);
    }
    canvas.drawRect(
      _map(visible),
      Paint()
        ..color = frame
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.5,
    );
  }

  @override
  bool shouldRepaint(_MinimapPainter old) => true;
}

/// A transform that shows all of [m] inside [viewport].
Matrix4 fitTransform(ModelDoc m, Size viewport) {
  final bounds = modelBounds(m);
  if (bounds == null || viewport.isEmpty) {
    return Matrix4.identity();
  }
  final world = bounds.inflate(40);
  final scale = math.min(viewport.width / world.width, viewport.height / world.height).clamp(0.2, 1.0);
  final dx = (viewport.width - world.width * scale) / 2 - world.left * scale;
  final dy = (viewport.height - world.height * scale) / 2 - world.top * scale;
  return Matrix4.identity()
    ..translateByDouble(dx, dy, 0, 1)
    ..scaleByDouble(scale, scale, 1, 1);
}

/// A transform that centres [r] at the current zoom.
Matrix4 centreOn(Rect r, Size viewport, double zoom) => Matrix4.identity()
  ..translateByDouble(viewport.width / 2 - r.center.dx * zoom, viewport.height / 2 - r.center.dy * zoom, 0, 1)
  ..scaleByDouble(zoom, zoom, 1, 1);
