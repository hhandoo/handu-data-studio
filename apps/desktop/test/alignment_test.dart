import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/modeler/alignment.dart';

void main() {
  const other = Rect.fromLTWH(100, 100, 200, 120);

  test('a near edge is pulled into line and a guide spans both tables', () {
    // Left edge 4 px right of the other's left edge, far below it.
    final a = alignTo(const Rect.fromLTWH(104, 400, 200, 80), <Rect>[other]);
    expect(a.alignedX, isTrue);
    expect(a.alignedY, isFalse);
    expect(a.adjust, const Offset(-4, 0));
    expect(a.guides, contains(const AlignmentGuide.vertical(100, 100, 480)));
  });

  test('centres align, the nearest candidate wins, and far tables are ignored', () {
    // Centre y of the moving card is 162; the other's centre is 160.
    final a = alignTo(const Rect.fromLTWH(500, 122, 200, 80), <Rect>[other, const Rect.fromLTWH(900, 900, 50, 50)]);
    expect(a.alignedY, isTrue);
    expect(a.adjust.dy, -2);
    expect(a.guides.single, const AlignmentGuide.horizontal(160, 100, 700));

    final none = alignTo(const Rect.fromLTWH(600, 600, 50, 50), <Rect>[other]);
    expect(none.adjust, Offset.zero);
    expect(none.guides, isEmpty);
    expect(none.alignedX || none.alignedY, isFalse);
  });

  test('both axes can align at once', () {
    final a = alignTo(const Rect.fromLTWH(97, 223, 200, 120), <Rect>[other]);
    expect(a.adjust, const Offset(3, -3));
    expect(a.alignedX && a.alignedY, isTrue);
  });
}
