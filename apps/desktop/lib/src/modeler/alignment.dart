import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

/// A line shown while dragging: the moved tables line up with others along it.
@immutable
class AlignmentGuide {
  const AlignmentGuide.vertical(this.position, this.start, this.end) : vertical = true;
  const AlignmentGuide.horizontal(this.position, this.start, this.end) : vertical = false;

  /// A vertical line at x = [position], or a horizontal one at y = [position].
  final bool vertical;
  final double position;

  /// Extent of the line along its own direction.
  final double start;
  final double end;

  @override
  bool operator ==(Object other) =>
      other is AlignmentGuide && other.vertical == vertical && other.position == position && other.start == start && other.end == end;

  @override
  int get hashCode => Object.hash(vertical, position, start, end);

  @override
  String toString() => '${vertical ? 'x' : 'y'}=$position [$start, $end]';
}

/// How far to nudge a moving rectangle so that one of its edges or its centre
/// lines up with another rectangle, and the guides that show it.
@immutable
class AlignmentResult {
  const AlignmentResult(this.adjust, this.guides, {required this.alignedX, required this.alignedY});

  final Offset adjust;
  final List<AlignmentGuide> guides;
  final bool alignedX;
  final bool alignedY;
}

List<double> _xs(Rect r) => <double>[r.left, r.center.dx, r.right];
List<double> _ys(Rect r) => <double>[r.top, r.center.dy, r.bottom];

/// The nearest alignment of [moving] with [others], within [threshold]
/// canvas pixels on each axis independently.
AlignmentResult alignTo(Rect moving, Iterable<Rect> others, {double threshold = 6}) {
  final list = others.toList();
  double? best(List<double> Function(Rect) edges) {
    double? delta;
    for (final o in list) {
      for (final a in edges(moving)) {
        for (final b in edges(o)) {
          final d = b - a;
          if (d.abs() <= threshold && (delta == null || d.abs() < delta.abs())) {
            delta = d;
          }
        }
      }
    }
    return delta;
  }

  final dx = best(_xs);
  final dy = best(_ys);
  final moved = moving.shift(Offset(dx ?? 0, dy ?? 0));
  final guides = <AlignmentGuide>{};
  bool near(double a, double b) => (a - b).abs() < 0.5;
  if (dx != null) {
    for (final x in _xs(moved)) {
      final hits = list.where((Rect o) => _xs(o).any((double v) => near(v, x))).toList();
      if (hits.isNotEmpty) {
        final top = hits.map((Rect o) => o.top).fold(moved.top, math.min);
        final bottom = hits.map((Rect o) => o.bottom).fold(moved.bottom, math.max);
        guides.add(AlignmentGuide.vertical(x, top, bottom));
      }
    }
  }
  if (dy != null) {
    for (final y in _ys(moved)) {
      final hits = list.where((Rect o) => _ys(o).any((double v) => near(v, y))).toList();
      if (hits.isNotEmpty) {
        final left = hits.map((Rect o) => o.left).fold(moved.left, math.min);
        final right = hits.map((Rect o) => o.right).fold(moved.right, math.max);
        guides.add(AlignmentGuide.horizontal(y, left, right));
      }
    }
  }
  return AlignmentResult(Offset(dx ?? 0, dy ?? 0), guides.toList(), alignedX: dx != null, alignedY: dy != null);
}
