import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// The app's activity indicator: a soft track with a sweeping arc that fades
/// from transparent to the accent colour and turns smoothly. Use it wherever
/// something is being loaded or run, so the app never looks stuck.
///
/// It animates only while it is in the tree and its [TickerMode] is enabled.
class HdsSpinner extends StatefulWidget {
  const HdsSpinner({super.key, this.size = 20, this.strokeWidth, this.color, this.semanticsLabel = 'Loading'});

  final double size;

  /// Defaults to about a tenth of [size], at least 1.5.
  final double? strokeWidth;

  /// Defaults to the theme's accent.
  final Color? color;

  /// Read by screen readers; null hides the spinner from them (when a label
  /// next to it already says what is happening).
  final String? semanticsLabel;

  @override
  State<HdsSpinner> createState() => _HdsSpinnerState();
}

class _HdsSpinnerState extends State<HdsSpinner> with SingleTickerProviderStateMixin {
  late final AnimationController _turn = AnimationController(vsync: this, duration: const Duration(milliseconds: 1100))..repeat();

  @override
  void dispose() {
    _turn.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final color = widget.color ?? context.hds.accent;
    final stroke = widget.strokeWidth ?? math.max(1.5, widget.size / 10);
    final spinner = SizedBox.square(
      dimension: widget.size,
      child: RepaintBoundary(
        child: CustomPaint(
          painter: _SpinnerPainter(turn: _turn, color: color, stroke: stroke),
        ),
      ),
    );
    final label = widget.semanticsLabel;
    if (label == null) {
      return ExcludeSemantics(child: spinner);
    }
    return Semantics(label: label, liveRegion: true, child: spinner);
  }
}

class _SpinnerPainter extends CustomPainter {
  _SpinnerPainter({required this.turn, required this.color, required this.stroke}) : super(repaint: turn);

  final Animation<double> turn;
  final Color color;
  final double stroke;

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    final arcRect = rect.deflate(stroke / 2);
    final track = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..color = color.withValues(alpha: 0.14);
    canvas.drawArc(arcRect, 0, math.pi * 2, false, track);

    // The arc breathes between a quarter and three quarters of the circle
    // while the whole of it turns, which reads as smooth, continuous motion.
    final t = turn.value;
    final sweep = math.pi * (0.5 + 1.0 * (0.5 - 0.5 * math.cos(t * math.pi * 2)));
    final start = t * math.pi * 2 * 1.5 - math.pi / 2;
    canvas.save();
    canvas.translate(size.width / 2, size.height / 2);
    canvas.rotate(start);
    canvas.translate(-size.width / 2, -size.height / 2);
    final arc = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..strokeCap = StrokeCap.round
      ..shader = SweepGradient(
        endAngle: sweep,
        colors: <Color>[color.withValues(alpha: 0), color],
        stops: const <double>[0, 1],
      ).createShader(arcRect);
    canvas.drawArc(arcRect, 0, sweep, false, arc);
    canvas.restore();
  }

  @override
  bool shouldRepaint(_SpinnerPainter old) => old.color != color || old.stroke != stroke || old.turn != turn;
}

/// A slim bar with a soft highlight gliding across it: the app's
/// "working" line at the top of a panel or page while it loads or runs.
class HdsActivityBar extends StatefulWidget {
  const HdsActivityBar({super.key, this.height = 2, this.color, this.semanticsLabel = 'Working'});

  final double height;

  /// Defaults to the theme's accent.
  final Color? color;
  final String? semanticsLabel;

  @override
  State<HdsActivityBar> createState() => _HdsActivityBarState();
}

class _HdsActivityBarState extends State<HdsActivityBar> with SingleTickerProviderStateMixin {
  late final AnimationController _glide = AnimationController(vsync: this, duration: const Duration(milliseconds: 1400))..repeat();

  @override
  void dispose() {
    _glide.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final color = widget.color ?? context.hds.accent;
    final bar = SizedBox(
      height: widget.height,
      width: double.infinity,
      child: RepaintBoundary(
        child: CustomPaint(
          painter: _ActivityPainter(glide: _glide, color: color),
        ),
      ),
    );
    final label = widget.semanticsLabel;
    if (label == null) {
      return ExcludeSemantics(child: bar);
    }
    return Semantics(label: label, child: bar);
  }
}

class _ActivityPainter extends CustomPainter {
  _ActivityPainter({required this.glide, required this.color}) : super(repaint: glide);

  final Animation<double> glide;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    canvas.drawRect(rect, Paint()..color = color.withValues(alpha: 0.14));
    // Eased so the highlight slows near the edges, like something settling.
    final t = Curves.easeInOutCubic.transform(glide.value);
    final w = size.width * 0.38;
    final left = -w + (size.width + w) * t;
    final glow = Rect.fromLTWH(left, 0, w, size.height);
    canvas.drawRect(
      glow.intersect(rect),
      Paint()..shader = LinearGradient(colors: <Color>[color.withValues(alpha: 0), color, color.withValues(alpha: 0)]).createShader(glow),
    );
  }

  @override
  bool shouldRepaint(_ActivityPainter old) => old.color != color || old.glide != glide;
}

/// A centred spinner with a short line saying what is loading, for panels
/// and pages whose content is not there yet.
class HdsLoadingView extends StatelessWidget {
  const HdsLoadingView({super.key, this.label = 'Loading…', this.size = 28});

  final String label;
  final double size;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(HdsSpace.lg),
        child: Semantics(
          label: label,
          liveRegion: true,
          child: ExcludeSemantics(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                HdsSpinner(size: size, semanticsLabel: null),
                if (label.isNotEmpty) ...<Widget>[
                  const SizedBox(height: HdsSpace.md),
                  Text(
                    label,
                    textAlign: TextAlign.center,
                    style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
