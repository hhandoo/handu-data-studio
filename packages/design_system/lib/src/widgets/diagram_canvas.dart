import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// The pan-and-zoom drawing surface shared by the Data Modeler and the
/// pipeline editor (ADR-0052). It draws the dotted grid, the [edges]
/// painter above it, then [children] (usually [Positioned] boxes) in scene
/// coordinates. Gestures inside children win over panning, so boxes can be
/// dragged while the empty surface pans.
class DiagramCanvas extends StatelessWidget {
  const DiagramCanvas({
    super.key,
    required this.transform,
    required this.sceneSize,
    required this.children,
    this.edges,
    this.onBackgroundTap,
    this.onBackgroundDoubleTap,
    this.gridStep = 32,
    this.minScale = 0.2,
    this.maxScale = 2.5,
    this.viewerKey,
  });

  final TransformationController transform;

  /// How large the drawing area is, in scene units.
  final Size sceneSize;
  final List<Widget> children;

  /// Painted above the grid and below [children] (lines between boxes).
  final CustomPainter? edges;

  /// A tap or double tap on the empty surface, in scene coordinates.
  final ValueChanged<Offset>? onBackgroundTap;
  final ValueChanged<Offset>? onBackgroundDoubleTap;
  final double gridStep;
  final double minScale;
  final double maxScale;

  /// Key of the viewer, for [DiagramCanvas.toScene].
  final GlobalKey? viewerKey;

  /// [global] in scene coordinates of the canvas whose viewer has [viewerKey].
  static Offset? toScene(GlobalKey viewerKey, TransformationController transform, Offset global) {
    final box = viewerKey.currentContext?.findRenderObject();
    if (box is! RenderBox || !box.hasSize) {
      return null;
    }
    return transform.toScene(box.globalToLocal(global));
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return ColoredBox(
      color: c.canvas,
      child: InteractiveViewer(
        key: viewerKey,
        transformationController: transform,
        constrained: false,
        minScale: minScale,
        maxScale: maxScale,
        boundaryMargin: const EdgeInsets.all(400),
        child: SizedBox(
          width: sceneSize.width,
          height: sceneSize.height,
          child: Stack(
            children: <Widget>[
              Positioned.fill(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTapUp: onBackgroundTap == null ? null : (TapUpDetails d) => onBackgroundTap!(d.localPosition),
                  onDoubleTapDown: onBackgroundDoubleTap == null ? null : (TapDownDetails d) => onBackgroundDoubleTap!(d.localPosition),
                  child: CustomPaint(
                    painter: DiagramGridPainter(step: gridStep, color: c.border.withValues(alpha: 0.35)),
                    foregroundPainter: edges,
                  ),
                ),
              ),
              ...children,
            ],
          ),
        ),
      ),
    );
  }
}

/// Dots every [step] scene units.
class DiagramGridPainter extends CustomPainter {
  const DiagramGridPainter({required this.step, required this.color});

  final double step;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final dot = Paint()..color = color;
    for (var x = 0.0; x < size.width; x += step) {
      for (var y = 0.0; y < size.height; y += step) {
        canvas.drawCircle(Offset(x, y), 1, dot);
      }
    }
  }

  @override
  bool shouldRepaint(DiagramGridPainter old) => old.step != step || old.color != color;
}

/// The smallest rectangle around [rects], or null when there are none.
Rect? diagramBounds(Iterable<Rect> rects) {
  Rect? out;
  for (final r in rects) {
    out = out == null ? r : out.expandToInclude(r);
  }
  return out;
}

/// A transform that shows all of [rects] inside [viewport], at most at 100 %.
Matrix4 fitDiagram(Iterable<Rect> rects, Size viewport) {
  final bounds = diagramBounds(rects);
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

/// A transform that centres [r] at [zoom].
Matrix4 centreDiagramOn(Rect r, Size viewport, double zoom) => Matrix4.identity()
  ..translateByDouble(viewport.width / 2 - r.center.dx * zoom, viewport.height / 2 - r.center.dy * zoom, 0, 1)
  ..scaleByDouble(zoom, zoom, 1, 1);

/// An overview of the boxes of a diagram with the visible area; tapping or
/// dragging moves the view there.
class DiagramMinimap extends StatelessWidget {
  const DiagramMinimap({super.key, required this.boxes, required this.transform, required this.viewport, this.label = 'Overview'});

  final List<Rect> boxes;
  final TransformationController transform;
  final Size viewport;
  final String label;

  static const Size size = Size(180, 120);

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final bounds = diagramBounds(boxes);
    if (bounds == null) {
      return const SizedBox.shrink();
    }
    final world = bounds.inflate(80);
    final scale = math.min(size.width / world.width, size.height / world.height);

    void jump(Offset local) {
      final scene = world.topLeft + local / scale;
      transform.value = centreDiagramOn(Rect.fromCenter(center: scene, width: 0, height: 0), viewport, transform.value.getMaxScaleOnAxis());
    }

    return Semantics(
      label: label,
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
                boxes: boxes,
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
    required this.boxes,
    required this.world,
    required this.scale,
    required this.visible,
    required this.fill,
    required this.frame,
  });

  final List<Rect> boxes;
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
    for (final b in boxes) {
      canvas.drawRect(_map(b), p);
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
