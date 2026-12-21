# ADR-0052: The modeler and the pipeline editor share one diagram canvas

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

The Data Modeler had a pan/zoom canvas built on `InteractiveViewer`, with a dot grid, fit to screen and a minimap. The pipeline editor had a plain scrolling area: no zoom, no fit and no minimap. Large pipelines were hard to see whole. The implementation plan asks for one canvas shared by both.

## Decision

1. **`DiagramCanvas` in `packages/design_system`** (`lib/src/widgets/diagram_canvas.dart`). It holds what both editors need:
   - pan and zoom on a `TransformationController` the editor owns (20–250 %);
   - a dot grid behind the content, and the editor's line painter drawn over the grid;
   - background tap and double-tap reported in scene coordinates;
   - `DiagramCanvas.toScene` to turn a pointer position into scene coordinates;
   - `fitDiagram` (show all boxes, never above 100 %) and `centreDiagramOn`;
   - `DiagramMinimap`, which you tap or drag to move the view.

   It knows nothing about tables or activities.
2. **The editors keep their own content and gestures.**
   - The modeler keeps its cards, routing, selection and alignment guides, and now builds on `DiagramCanvas`.
   - The pipeline editor gains zoom in, zoom out, Fit and a minimap (shown when there are two or more boxes).
3. **Drags inside the canvas.**
   - A drag on empty canvas pans the view.
   - A drag on a box moves the box, in scene units at any zoom.
   - A drag from a pipeline box's link handle draws a link. The handle uses a recogniser that claims the pointer as soon as it goes down, so the canvas does not pan instead.

## Consequences

- The two editors behave the same way for pan, zoom, fit and overview, and later diagram views (for example lineage) can reuse the canvas.
- The canvas's helpers are unit-tested in `design_system`. The editors' widget tests cover drag, link, zoom, pan, fit and minimap.
- Pipeline layouts are unchanged: positions are still scene coordinates in the pipeline file.
