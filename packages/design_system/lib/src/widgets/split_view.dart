import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../tokens.dart';

/// Two panes separated by a draggable divider.
///
/// [initialFirstExtent] sizes the first pane in logical pixels. The divider is
/// keyboard accessible: focus it and use the arrow keys.
class ResizableSplit extends StatefulWidget {
  const ResizableSplit({
    super.key,
    required this.first,
    required this.second,
    this.axis = Axis.horizontal,
    this.initialFirstExtent = 260,
    this.minFirst = 120,
    this.minSecond = 160,
    this.collapsedFirst = false,
    this.onExtentChanged,
  });

  final Widget first;
  final Widget second;
  final Axis axis;
  final double initialFirstExtent;
  final double minFirst;
  final double minSecond;
  final bool collapsedFirst;
  final ValueChanged<double>? onExtentChanged;

  @override
  State<ResizableSplit> createState() => _ResizableSplitState();
}

class _ResizableSplitState extends State<ResizableSplit> {
  late double _extent = widget.initialFirstExtent;
  static const double _handle = 5;

  double _clamp(double v, double total) {
    final max = (total - widget.minSecond - _handle).clamp(widget.minFirst, double.infinity);
    return v.clamp(widget.minFirst, max);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final horizontal = widget.axis == Axis.horizontal;
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final total = horizontal ? constraints.maxWidth : constraints.maxHeight;
        if (widget.collapsedFirst) {
          return widget.second;
        }
        final first = _clamp(_extent, total);
        final divider = Focus(
          onKeyEvent: (FocusNode node, KeyEvent e) {
            if (e is KeyUpEvent) {
              return KeyEventResult.ignored;
            }
            final dec = horizontal ? LogicalKeyboardKey.arrowLeft : LogicalKeyboardKey.arrowUp;
            final inc = horizontal ? LogicalKeyboardKey.arrowRight : LogicalKeyboardKey.arrowDown;
            if (e.logicalKey == dec || e.logicalKey == inc) {
              setState(() => _extent = _clamp(first + (e.logicalKey == inc ? 16 : -16), total));
              widget.onExtentChanged?.call(_extent);
              return KeyEventResult.handled;
            }
            return KeyEventResult.ignored;
          },
          child: Semantics(
            label: 'Resize panel',
            slider: true,
            child: MouseRegion(
              cursor: horizontal ? SystemMouseCursors.resizeColumn : SystemMouseCursors.resizeRow,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onPanUpdate: (DragUpdateDetails d) {
                  setState(() => _extent = _clamp(first + (horizontal ? d.delta.dx : d.delta.dy), total));
                },
                onPanEnd: (_) => widget.onExtentChanged?.call(_extent),
                child: SizedBox(
                  width: horizontal ? _handle : null,
                  height: horizontal ? null : _handle,
                  child: Center(
                    child: Container(width: horizontal ? 1 : null, height: horizontal ? null : 1, color: c.border),
                  ),
                ),
              ),
            ),
          ),
        );
        return Flex(
          direction: widget.axis,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            SizedBox(width: horizontal ? first : null, height: horizontal ? null : first, child: widget.first),
            divider,
            Expanded(child: widget.second),
          ],
        );
      },
    );
  }
}
