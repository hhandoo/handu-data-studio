import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Icon button for dense toolbars. Disabled when [onPressed] is null.
class ToolbarIconButton extends StatelessWidget {
  const ToolbarIconButton({super.key, required this.icon, required this.tooltip, required this.onPressed, this.active = false, this.color});

  final IconData icon;
  final String tooltip;
  final VoidCallback? onPressed;
  final bool active;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Tooltip(
      message: tooltip,
      child: Semantics(
        button: true,
        label: tooltip,
        enabled: onPressed != null,
        child: InkWell(
          borderRadius: BorderRadius.circular(HdsSize.radius),
          hoverColor: c.hover,
          onTap: onPressed,
          child: Container(
            width: 28,
            height: 28,
            decoration: active ? BoxDecoration(color: c.selection, borderRadius: BorderRadius.circular(HdsSize.radius)) : null,
            child: Icon(
              icon,
              size: HdsSize.iconMd,
              color: onPressed == null ? c.textSubtle.withValues(alpha: 0.6) : (color ?? (active ? c.accent : c.textMuted)),
            ),
          ),
        ),
      ),
    );
  }
}

class ToolbarSeparator extends StatelessWidget {
  const ToolbarSeparator({super.key});

  @override
  Widget build(BuildContext context) => Container(
    width: 1,
    height: 20,
    margin: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
    color: context.hds.border,
  );
}

/// Horizontal toolbar strip.
class HdsToolbar extends StatelessWidget {
  const HdsToolbar({super.key, required this.children});

  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: HdsSize.toolbarHeight,
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(children: children),
    );
  }
}
