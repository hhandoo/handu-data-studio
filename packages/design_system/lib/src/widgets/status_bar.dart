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
            ...leading.expand((Widget w) => <Widget>[w, const SizedBox(width: HdsSpace.lg)]),
            const Spacer(),
            ...trailing.expand((Widget w) => <Widget>[const SizedBox(width: HdsSpace.lg), w]),
          ],
        ),
      ),
    );
  }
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
      child = InkWell(
        onTap: onTap,
        child: Padding(padding: const EdgeInsets.symmetric(horizontal: 2), child: child),
      );
    }
    if (tooltip != null) {
      child = Tooltip(message: tooltip!, child: child);
    }
    return child;
  }
}
