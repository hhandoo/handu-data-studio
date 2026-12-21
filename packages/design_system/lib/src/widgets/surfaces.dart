import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Semantic tone of a badge, dot or stat.
enum HdsTone { neutral, accent, success, warning, danger, info }

extension HdsToneColors on HdsTone {
  /// The tone's foreground colour.
  Color color(HdsColors c) => switch (this) {
    HdsTone.neutral => c.textMuted,
    HdsTone.accent => c.accent,
    HdsTone.success => c.success,
    HdsTone.warning => c.warning,
    HdsTone.danger => c.danger,
    HdsTone.info => c.info,
  };
}

/// Title row at the top of a workspace: icon, title, subtitle and actions,
/// with an optional row below (tabs, filters).
class WorkspaceHeader extends StatelessWidget {
  const WorkspaceHeader({
    super.key,
    required this.title,
    this.subtitle,
    this.icon,
    this.actions = const <Widget>[],
    this.bottom,
    this.leading,
  });

  final String title;
  final String? subtitle;
  final IconData? icon;
  final List<Widget> actions;
  final Widget? bottom;

  /// Replaces the icon, for example with a back button.
  final Widget? leading;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Padding(
            padding: const EdgeInsets.fromLTRB(HdsSpace.xl, HdsSpace.lg, HdsSpace.lg, HdsSpace.lg),
            child: Row(
              children: <Widget>[
                if (leading != null) ...<Widget>[leading!, const SizedBox(width: HdsSpace.md)],
                if (leading == null && icon != null) ...<Widget>[IconTile(icon: icon!, size: 34), const SizedBox(width: HdsSpace.lg)],
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: context.text.titleLarge),
                      if (subtitle != null)
                        Padding(
                          padding: const EdgeInsets.only(top: 2),
                          child: Text(
                            subtitle!,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: context.text.bodySmall?.copyWith(color: c.textMuted),
                          ),
                        ),
                    ],
                  ),
                ),
                if (actions.isNotEmpty) ...<Widget>[
                  const SizedBox(width: HdsSpace.lg),
                  Wrap(spacing: HdsSpace.sm, crossAxisAlignment: WrapCrossAlignment.center, children: actions),
                ],
              ],
            ),
          ),
          ?bottom,
        ],
      ),
    );
  }
}

/// A square tile holding an icon on a tinted background.
class IconTile extends StatelessWidget {
  const IconTile({super.key, required this.icon, this.size = 32, this.tone = HdsTone.accent});

  final IconData icon;
  final double size;
  final HdsTone tone;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = tone.color(c);
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: color.withValues(alpha: Theme.of(context).brightness == Brightness.dark ? 0.16 : 0.1),
        borderRadius: BorderRadius.circular(HdsRadius.md),
      ),
      child: Icon(icon, size: size * 0.55, color: color),
    );
  }
}

/// A bordered card with a header (title, description, trailing actions) and
/// a body.
class SectionCard extends StatelessWidget {
  const SectionCard({
    super.key,
    required this.title,
    this.description,
    this.icon,
    this.trailing = const <Widget>[],
    required this.child,
    this.padding = const EdgeInsets.all(HdsSpace.xl),
  });

  final String title;
  final String? description;
  final IconData? icon;
  final List<Widget> trailing;
  final Widget child;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      decoration: BoxDecoration(
        color: c.panel,
        borderRadius: BorderRadius.circular(HdsRadius.md),
        border: Border.all(color: c.border),
        boxShadow: HdsElevation.raised(Theme.of(context).brightness),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Container(
            padding: const EdgeInsets.fromLTRB(HdsSpace.xl, HdsSpace.lg, HdsSpace.md, HdsSpace.lg),
            decoration: BoxDecoration(
              border: Border(bottom: BorderSide(color: c.border)),
            ),
            child: Row(
              children: <Widget>[
                if (icon != null) ...<Widget>[Icon(icon, size: HdsSize.iconMd, color: c.textMuted), const SizedBox(width: HdsSpace.md)],
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(title, style: context.text.titleSmall),
                      if (description != null)
                        Padding(
                          padding: const EdgeInsets.only(top: 2),
                          child: Text(description!, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                        ),
                    ],
                  ),
                ),
                ...trailing,
              ],
            ),
          ),
          Padding(padding: padding, child: child),
        ],
      ),
    );
  }
}

/// A figure with a label, for overview dashboards. Values come from real
/// state only; there is no placeholder value.
class StatTile extends StatelessWidget {
  const StatTile({
    super.key,
    required this.label,
    required this.value,
    required this.icon,
    this.caption,
    this.onTap,
    this.tone = HdsTone.accent,
  });

  final String label;
  final String value;
  final IconData icon;
  final String? caption;
  final VoidCallback? onTap;
  final HdsTone tone;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Material(
      color: c.panel,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.md),
        side: BorderSide(color: c.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        hoverColor: c.hover,
        child: Padding(
          padding: const EdgeInsets.all(HdsSpace.lg + 2),
          child: Row(
            children: <Widget>[
              IconTile(icon: icon, size: 36, tone: tone),
              const SizedBox(width: HdsSpace.lg),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Text(
                      label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodySmall?.copyWith(color: c.textMuted),
                    ),
                    const SizedBox(height: 2),
                    Text(value, maxLines: 1, overflow: TextOverflow.ellipsis, style: context.text.titleLarge),
                    if (caption != null)
                      Text(
                        caption!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: context.text.labelSmall?.copyWith(color: c.textSubtle, letterSpacing: 0, fontWeight: FontWeight.w500),
                      ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A small label with a tone, for statuses (Connected, Read-only, Error…).
class StatusBadge extends StatelessWidget {
  const StatusBadge({super.key, required this.label, this.tone = HdsTone.neutral, this.icon, this.dot = false});

  final String label;
  final HdsTone tone;
  final IconData? icon;

  /// Shows a coloured dot before the label.
  final bool dot;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = tone.color(c);
    final dark = Theme.of(context).brightness == Brightness.dark;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
      decoration: BoxDecoration(
        color: tone == HdsTone.neutral ? c.panelAlt : color.withValues(alpha: dark ? 0.16 : 0.1),
        borderRadius: BorderRadius.circular(HdsRadius.sm),
        border: Border.all(color: tone == HdsTone.neutral ? c.border : color.withValues(alpha: 0.3)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          if (dot) ...<Widget>[
            Container(
              width: 6,
              height: 6,
              decoration: BoxDecoration(color: color, shape: BoxShape.circle),
            ),
            const SizedBox(width: 5),
          ],
          if (icon != null) ...<Widget>[Icon(icon, size: 12, color: color), const SizedBox(width: 4)],
          Flexible(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: HdsType.caption,
                fontWeight: FontWeight.w600,
                color: tone == HdsTone.neutral ? c.textMuted : color,
                height: 1.3,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Label–value rows, aligned in two columns.
class KeyValueTable extends StatelessWidget {
  const KeyValueTable({super.key, required this.rows, this.labelWidth = 170, this.selectable = false});

  final List<(String, String)> rows;
  final double labelWidth;

  /// Values can be selected and copied.
  final bool selectable;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        for (var i = 0; i < rows.length; i++)
          Container(
            padding: const EdgeInsets.symmetric(vertical: 6),
            decoration: BoxDecoration(
              border: i == rows.length - 1 ? null : Border(bottom: BorderSide(color: c.border.withValues(alpha: 0.6))),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                SizedBox(
                  width: labelWidth,
                  child: Text(rows[i].$1, style: context.text.bodyMedium?.copyWith(color: c.textMuted)),
                ),
                Expanded(child: selectable ? SelectableText(rows[i].$2) : Text(rows[i].$2)),
              ],
            ),
          ),
      ],
    );
  }
}

/// A setting: title and description on the left, its control on the right.
/// Tapping the row toggles [onTap] when given.
class SettingRow extends StatelessWidget {
  const SettingRow({super.key, required this.title, this.description, required this.control, this.onTap, this.divider = true});

  final String title;
  final String? description;
  final Widget control;
  final VoidCallback? onTap;

  /// Draws a hairline below the row.
  final bool divider;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return InkWell(
      onTap: onTap,
      hoverColor: onTap == null ? Colors.transparent : c.hover.withValues(alpha: 0.5),
      child: Container(
        padding: const EdgeInsets.symmetric(vertical: HdsSpace.lg),
        decoration: BoxDecoration(
          border: divider ? Border(bottom: BorderSide(color: c.border.withValues(alpha: 0.6))) : null,
        ),
        child: Row(
          children: <Widget>[
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(title, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w500)),
                  if (description != null)
                    Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: Text(description!, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                    ),
                ],
              ),
            ),
            const SizedBox(width: HdsSpace.xl),
            control,
          ],
        ),
      ),
    );
  }
}

/// A compact switch sized for dense settings rows.
class HdsSwitch extends StatelessWidget {
  const HdsSwitch({super.key, required this.value, required this.onChanged, this.semanticLabel});

  final bool value;
  final ValueChanged<bool>? onChanged;
  final String? semanticLabel;

  @override
  // Merged, so the label and the switch's toggle are one node that a screen
  // reader announces and activates together.
  Widget build(BuildContext context) => MergeSemantics(
    child: Semantics(
      label: semanticLabel,
      child: SizedBox(
        width: 40,
        height: 24,
        child: FittedBox(
          fit: BoxFit.contain,
          child: Switch(value: value, onChanged: onChanged),
        ),
      ),
    ),
  );
}

/// A toolbar button with an icon and a short label. [primary] buttons are
/// filled with the accent colour.
class ToolbarButton extends StatelessWidget {
  const ToolbarButton({
    super.key,
    required this.icon,
    required this.label,
    required this.onPressed,
    this.tooltip,
    this.primary = false,
    this.active = false,
    this.showLabel = true,
    this.color,
  });

  final IconData icon;
  final String label;

  /// When false only the icon shows (for narrow toolbars); the label then
  /// becomes the tooltip if none is given.
  final bool showLabel;

  /// Shows the button as switched on (a toggle such as a visible panel).
  final bool active;
  final VoidCallback? onPressed;
  final String? tooltip;
  final bool primary;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final enabled = onPressed != null;
    final fg = !enabled
        ? c.textSubtle
        : primary
        ? c.onAccent
        : active
        ? c.accent
        : (color ?? Theme.of(context).colorScheme.onSurface);
    Widget button = Material(
      color: primary && enabled
          ? c.accent
          : active
          ? c.accentSoft
          : Colors.transparent,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsRadius.sm)),
      child: InkWell(
        onTap: onPressed,
        borderRadius: BorderRadius.circular(HdsRadius.sm),
        hoverColor: primary ? c.onAccent.withValues(alpha: 0.12) : c.hover,
        child: Container(
          height: 28,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          decoration: primary && !enabled ? BoxDecoration(color: c.hover, borderRadius: BorderRadius.circular(HdsRadius.sm)) : null,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(icon, size: 16, color: primary || active ? fg : (enabled ? (color ?? c.textMuted) : c.textSubtle)),
              if (showLabel) ...<Widget>[
                const SizedBox(width: 6),
                Text(
                  label,
                  style: TextStyle(fontSize: HdsType.body, fontWeight: FontWeight.w500, color: fg),
                ),
              ],
            ],
          ),
        ),
      ),
    );
    button = Semantics(button: true, enabled: enabled, toggled: active ? true : null, label: label, excludeSemantics: true, child: button);
    final tip = tooltip ?? (showLabel ? null : label);
    if (tip != null) {
      button = Tooltip(message: tip, child: button);
    }
    return button;
  }
}

/// A compact row of underlined tabs for switching views inside a panel
/// (a lighter alternative to a segmented button).
class HdsViewTabs extends StatelessWidget {
  const HdsViewTabs({super.key, required this.labels, required this.selected, required this.onChanged, this.counts});

  final List<String> labels;
  final int selected;
  final ValueChanged<int> onChanged;

  /// Optional count shown after each label.
  final List<int?>? counts;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: 32,
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          for (var i = 0; i < labels.length; i++)
            Semantics(
              selected: i == selected,
              button: true,
              child: InkWell(
                onTap: () => onChanged(i),
                hoverColor: c.hover,
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
                  decoration: BoxDecoration(
                    border: Border(bottom: BorderSide(color: i == selected ? c.accent : Colors.transparent, width: 2)),
                  ),
                  alignment: Alignment.center,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        labels[i],
                        style: TextStyle(
                          fontSize: HdsType.body,
                          fontWeight: i == selected ? FontWeight.w600 : FontWeight.w500,
                          color: i == selected ? Theme.of(context).colorScheme.onSurface : c.textMuted,
                        ),
                      ),
                      if (counts != null && i < counts!.length && counts![i] != null) ...<Widget>[
                        const SizedBox(width: 6),
                        Container(
                          padding: const EdgeInsets.symmetric(horizontal: 5),
                          decoration: BoxDecoration(color: c.panelAlt, borderRadius: BorderRadius.circular(HdsRadius.sm)),
                          child: Text(
                            '${counts![i]}',
                            style: TextStyle(fontSize: HdsType.caption, color: c.textMuted),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
