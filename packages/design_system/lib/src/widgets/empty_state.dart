import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Centered message for empty panes, with optional actions.
class EmptyState extends StatelessWidget {
  const EmptyState({super.key, required this.icon, required this.title, this.message, this.actions = const <Widget>[]});

  final IconData icon;
  final String title;
  final String? message;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 440),
        child: Padding(
          padding: const EdgeInsets.all(HdsSpace.xxl),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Container(
                width: 52,
                height: 52,
                decoration: BoxDecoration(
                  color: c.panelAlt,
                  borderRadius: BorderRadius.circular(HdsRadius.lg),
                  border: Border.all(color: c.border),
                ),
                child: Icon(icon, size: 26, color: c.textMuted),
              ),
              const SizedBox(height: HdsSpace.lg),
              Text(title, style: context.text.titleMedium, textAlign: TextAlign.center),
              if (message != null) ...<Widget>[
                const SizedBox(height: HdsSpace.sm),
                Text(
                  message!,
                  style: context.text.bodyMedium?.copyWith(color: c.textMuted, height: 1.45),
                  textAlign: TextAlign.center,
                ),
              ],
              if (actions.isNotEmpty) ...<Widget>[
                const SizedBox(height: HdsSpace.xl),
                Wrap(spacing: HdsSpace.md, runSpacing: HdsSpace.md, alignment: WrapAlignment.center, children: actions),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
