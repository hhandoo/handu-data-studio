import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../tokens.dart';
import 'spinner.dart';

/// Placeholder block shown where content is still loading. It is static (no
/// shimmer), so it never animates for users who prefer reduced motion.
class HdsSkeleton extends StatelessWidget {
  const HdsSkeleton({super.key, this.width, this.height = 12, this.radius = HdsRadius.sm});

  final double? width;
  final double height;
  final double radius;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      label: 'Loading',
      child: Container(
        width: width,
        height: height,
        decoration: BoxDecoration(color: context.hds.hover, borderRadius: BorderRadius.circular(radius)),
      ),
    );
  }
}

/// A column of skeleton lines for lists and panels that are loading.
class HdsSkeletonList extends StatelessWidget {
  const HdsSkeletonList({super.key, this.lines = 6, this.lineHeight = 12});

  final int lines;
  final double lineHeight;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(HdsSpace.lg),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          for (var i = 0; i < lines; i++)
            Padding(
              padding: const EdgeInsets.only(bottom: HdsSpace.md),
              child: FractionallySizedBox(
                widthFactor: i.isEven ? 0.9 : 0.6,
                child: HdsSkeleton(height: lineHeight),
              ),
            ),
        ],
      ),
    );
  }
}

/// A filled button that shows a spinner and ignores presses while [busy].
class BusyButton extends StatelessWidget {
  const BusyButton({super.key, required this.label, required this.onPressed, this.busy = false, this.icon});

  final String label;
  final VoidCallback? onPressed;
  final bool busy;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    final Widget leading = busy
        ? const HdsSpinner(size: 14, strokeWidth: 2, semanticsLabel: null)
        : Icon(icon ?? Icons.play_arrow, size: 16);
    return Semantics(
      button: true,
      enabled: !busy && onPressed != null,
      label: busy ? '$label, in progress' : label,
      child: ExcludeSemantics(
        child: FilledButton.icon(onPressed: busy ? null : onPressed, icon: leading, label: Text(label)),
      ),
    );
  }
}

/// Linear progress with an optional label. Determinate when [value] is set
/// (0–1, shown as a percentage), indeterminate otherwise.
class HdsProgress extends StatelessWidget {
  const HdsProgress({super.key, this.value, this.label});

  final double? value;
  final String? label;

  @override
  Widget build(BuildContext context) {
    final v = value?.clamp(0.0, 1.0);
    final c = context.hds;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (v == null) const HdsActivityBar(height: 3, semanticsLabel: null) else LinearProgressIndicator(value: v, minHeight: 3),
        if (label != null || v != null) ...<Widget>[
          const SizedBox(height: HdsSpace.xs),
          Row(
            children: <Widget>[
              if (label != null)
                Expanded(
                  child: Text(
                    label!,
                    overflow: TextOverflow.ellipsis,
                    style: context.text.bodySmall?.copyWith(color: c.textMuted),
                  ),
                )
              else
                const Spacer(),
              if (v != null) Text('${(v * 100).round()}%', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
            ],
          ),
        ],
      ],
    );
  }
}

/// Formats an elapsed duration as `m:ss` (or `h:mm:ss`).
String formatElapsed(Duration d) {
  final h = d.inHours;
  final m = d.inMinutes.remainder(60);
  final s = d.inSeconds.remainder(60).toString().padLeft(2, '0');
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:$s' : '$m:$s';
}

/// Status of a long-running operation: what it is, the current stage, the
/// real elapsed time, optional determinate progress, and Cancel.
class LongOperationPanel extends StatefulWidget {
  const LongOperationPanel({
    super.key,
    required this.title,
    required this.startedAt,
    this.stage,
    this.progress,
    this.onCancel,
    this.clock = DateTime.now,
  });

  final String title;
  final DateTime startedAt;
  final String? stage;

  /// 0–1 when the operation reports progress; null shows an indeterminate bar.
  final double? progress;
  final VoidCallback? onCancel;

  /// Time source, replaceable in tests.
  final DateTime Function() clock;

  @override
  State<LongOperationPanel> createState() => _LongOperationPanelState();
}

class _LongOperationPanelState extends State<LongOperationPanel> {
  Timer? _ticker;

  @override
  void initState() {
    super.initState();
    _ticker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) {
        setState(() {});
      }
    });
  }

  @override
  void dispose() {
    _ticker?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final elapsed = widget.clock().difference(widget.startedAt);
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Container(
          margin: const EdgeInsets.all(HdsSpace.xl),
          padding: const EdgeInsets.all(HdsSpace.lg),
          decoration: BoxDecoration(
            color: c.panel,
            border: Border.all(color: c.border),
            borderRadius: BorderRadius.circular(HdsRadius.md),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Expanded(child: Text(widget.title, style: context.text.titleSmall)),
                  Text(
                    formatElapsed(elapsed.isNegative ? Duration.zero : elapsed),
                    key: const ValueKey<String>('elapsed'),
                    style: context.mono.copyWith(color: c.textMuted),
                  ),
                ],
              ),
              const SizedBox(height: HdsSpace.md),
              HdsProgress(value: widget.progress, label: widget.stage),
              if (widget.onCancel != null) ...<Widget>[
                const SizedBox(height: HdsSpace.md),
                Align(
                  alignment: Alignment.centerRight,
                  child: OutlinedButton.icon(
                    onPressed: widget.onCancel,
                    icon: Icon(Icons.stop, size: 16, color: c.danger),
                    label: const Text('Cancel'),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
