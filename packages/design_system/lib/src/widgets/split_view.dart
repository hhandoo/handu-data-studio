import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../tokens.dart';

/// Which pane of a [ResizableSplit] has the fixed, user-resizable extent.
enum SplitPane { first, second }

/// Two panes separated by a draggable divider.
///
/// [initialExtent] sizes the [sizedPane] in logical pixels; the other pane
/// takes the remaining space. The divider is keyboard accessible: focus it
/// and use the arrow keys.
class ResizableSplit extends StatefulWidget {
  const ResizableSplit({
    super.key,
    required this.first,
    required this.second,
    this.axis = Axis.horizontal,
    double? initialFirstExtent,
    double? initialExtent,
    this.sizedPane = SplitPane.first,
    this.minFirst = 120,
    this.minSecond = 160,
    this.collapsedFirst = false,
    this.onExtentChanged,
  }) : initialExtent = initialExtent ?? initialFirstExtent ?? 260;

  final Widget first;
  final Widget second;
  final Axis axis;

  /// Initial extent of [sizedPane].
  final double initialExtent;
  final SplitPane sizedPane;
  final double minFirst;
  final double minSecond;
  final bool collapsedFirst;

  /// Called with the new extent of [sizedPane] after a drag or key press.
  final ValueChanged<double>? onExtentChanged;

  @override
  State<ResizableSplit> createState() => _ResizableSplitState();
}

class _ResizableSplitState extends State<ResizableSplit> {
  late double _extent = widget.initialExtent;
  static const double _handle = 5;

  bool get _sizedFirst => widget.sizedPane == SplitPane.first;

  double _clamp(double v, double total) {
    final minSized = _sizedFirst ? widget.minFirst : widget.minSecond;
    final minOther = _sizedFirst ? widget.minSecond : widget.minFirst;
    final max = (total - minOther - _handle).clamp(minSized, double.infinity);
    return v.clamp(minSized, max);
  }

  /// Moving the divider by [delta] towards the end grows the first pane.
  void _move(double current, double delta, double total) {
    setState(() => _extent = _clamp(current + (_sizedFirst ? delta : -delta), total));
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
        final sized = _clamp(_extent, total);
        final divider = Focus(
          onKeyEvent: (FocusNode node, KeyEvent e) {
            if (e is KeyUpEvent) {
              return KeyEventResult.ignored;
            }
            final dec = horizontal ? LogicalKeyboardKey.arrowLeft : LogicalKeyboardKey.arrowUp;
            final inc = horizontal ? LogicalKeyboardKey.arrowRight : LogicalKeyboardKey.arrowDown;
            if (e.logicalKey == dec || e.logicalKey == inc) {
              _move(sized, e.logicalKey == inc ? 16 : -16, total);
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
                onPanUpdate: (DragUpdateDetails d) => _move(_clamp(_extent, total), horizontal ? d.delta.dx : d.delta.dy, total),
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
        Widget fixed(Widget child) => SizedBox(width: horizontal ? sized : null, height: horizontal ? null : sized, child: child);
        return Flex(
          direction: widget.axis,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: _sizedFirst
              ? <Widget>[fixed(widget.first), divider, Expanded(child: widget.second)]
              : <Widget>[Expanded(child: widget.first), divider, fixed(widget.second)],
        );
      },
    );
  }
}
