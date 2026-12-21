import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('fitting shows every box inside the viewport, never above 100 %', () {
    const viewport = Size(800, 600);
    final boxes = <Rect>[const Rect.fromLTWH(1000, 1000, 200, 80), const Rect.fromLTWH(3000, 2200, 200, 80)];
    final m = fitDiagram(boxes, viewport);
    for (final r in boxes) {
      final shown = MatrixUtils.transformRect(m, r);
      expect(Offset.zero & viewport, predicate<Rect>((Rect v) => v.contains(shown.topLeft) && v.contains(shown.bottomRight)));
    }
    final small = fitDiagram(<Rect>[const Rect.fromLTWH(0, 0, 100, 50)], viewport);
    expect(small.getMaxScaleOnAxis(), 1.0);
    expect(fitDiagram(const <Rect>[], viewport), Matrix4.identity());
  });

  test('centring puts a box in the middle of the viewport at the given zoom', () {
    const viewport = Size(800, 600);
    const box = Rect.fromLTWH(500, 400, 100, 100);
    final shown = MatrixUtils.transformRect(centreDiagramOn(box, viewport, 2), box);
    expect(shown.center, const Offset(400, 300));
    expect(shown.width, 200);
  });

  testWidgets('the minimap moves the view to the point tapped', (WidgetTester tester) async {
    final transform = TransformationController();
    addTearDown(transform.dispose);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: Scaffold(
          body: Align(
            alignment: Alignment.topLeft,
            child: DiagramMinimap(
              key: const ValueKey<String>('map'),
              boxes: const <Rect>[Rect.fromLTWH(0, 0, 200, 80), Rect.fromLTWH(2000, 1200, 200, 80)],
              transform: transform,
              viewport: const Size(800, 600),
            ),
          ),
        ),
      ),
    );
    final before = transform.value.clone();
    await tester.tapAt(tester.getRect(find.byKey(const ValueKey<String>('map'))).bottomRight - const Offset(10, 10));
    await tester.pump();
    expect(transform.value, isNot(before));
  });
}
