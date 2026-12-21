import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Application status bar.
class HdsStatusBar extends StatelessWidget {
  const HdsStatusBar({super.key, required this.leading, this.trailing = const <Widget>[]});

  final List<Widget> leading;
  final List<Widget> trailing;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: HdsSize.statusBarHeight,
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(top: BorderSide(color: c.border)),
      ),
      child: DefaultTextStyle.merge(
        style: context.text.bodySmall?.copyWith(color: c.textMuted),
        child: Row(
          children: <Widget>[
            for (var i = 0; i < leading.length; i++) ...<Widget>[if (i > 0) const _StatusDivider(), leading[i]],
            const Spacer(),
            for (var i = 0; i < trailing.length; i++) ...<Widget>[if (i > 0) const _StatusDivider(), trailing[i]],
          ],
        ),
      ),
    );
  }
}

class _StatusDivider extends StatelessWidget {
  const _StatusDivider();

  @override
  Widget build(BuildContext context) => Container(
    width: 1,
    height: 12,
    margin: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
    color: context.hds.border,
  );
}

/// A status bar entry: optional icon + text, optionally clickable.
class StatusItem extends StatelessWidget {
  const StatusItem({super.key, required this.text, this.icon, this.color, this.onTap, this.tooltip});

  final String text;
  final IconData? icon;
  final Color? color;
  final VoidCallback? onTap;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    Widget child = Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        if (icon != null) ...<Widget>[Icon(icon, size: 13, color: color ?? context.hds.textMuted), const SizedBox(width: HdsSpace.xs)],
        Text(text, style: color == null ? null : TextStyle(color: color)),
      ],
    );
    if (onTap != null) {
      // 24 px tall, the WCAG 2.2 minimum target size, though the text is small.
      child = InkWell(
        onTap: onTap,
        child: SizedBox(
          height: 24,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 2),
            child: Center(widthFactor: 1, child: child),
          ),
        ),
      );
    }
    if (tooltip != null) {
      child = Tooltip(message: tooltip!, child: child);
    }
    return child;
  }
}
