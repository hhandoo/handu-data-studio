import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../tokens.dart';
import 'spinner.dart';
import 'toolbar.dart';

/// One document in a [DocumentTabStrip].
@immutable
class DocumentTab {
  const DocumentTab({required this.id, required this.title, required this.icon, this.tooltip, this.dirty = false, this.busy = false});

  /// Stable identity (kept across reorders and rebuilds).
  final String id;
  final String title;
  final IconData icon;

  /// Shown on hover, e.g. the full path of a file.
  final String? tooltip;

  /// Has unsaved changes.
  final bool dirty;

  /// Something is running in it.
  final bool busy;
}

/// The multi-document tab strip shared by every workspace that keeps
/// several documents open (ADR-0018). It renders state only: the
/// workspace's controller owns the tabs and decides what closing means
/// (for example asking about unsaved text).
///
/// Interactions: click to activate, middle-click or the close button to
/// close, right-click for Close / Close Others / Close to the Right /
/// Close All, and drag to reorder when [onReorder] is given. The active
/// tab is scrolled into view when it changes.
class DocumentTabStrip extends StatefulWidget {
  const DocumentTabStrip({
    super.key,
    required this.tabs,
    required this.activeIndex,
    required this.onActivate,
    required this.onClose,
    this.onCloseOthers,
    this.onCloseToRight,
    this.onCloseAll,
    this.onReorder,
    this.trailing = const <Widget>[],
    this.closeTooltip = 'Close tab',
  });

  final List<DocumentTab> tabs;
  final int activeIndex;
  final ValueChanged<int> onActivate;
  final ValueChanged<int> onClose;
  final ValueChanged<int>? onCloseOthers;
  final ValueChanged<int>? onCloseToRight;
  final VoidCallback? onCloseAll;

  /// Moves the tab at `from` so that it ends up at index `to` (the index
  /// after the tab was taken out of the list).
  final void Function(int from, int to)? onReorder;

  /// Widgets after the tabs, such as a "new" button.
  final List<Widget> trailing;
  final String closeTooltip;

  @override
  State<DocumentTabStrip> createState() => _DocumentTabStripState();
}

class _DocumentTabStripState extends State<DocumentTabStrip> {
  final ScrollController _scroll = ScrollController();
  final Map<String, GlobalKey> _keys = <String, GlobalKey>{};
  String? _shownActive;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  GlobalKey _keyFor(String id) => _keys.putIfAbsent(id, () => GlobalKey(debugLabel: 'tab-$id'));

  void _revealActive() {
    final i = widget.activeIndex;
    if (i < 0 || i >= widget.tabs.length) {
      return;
    }
    final id = widget.tabs[i].id;
    if (id == _shownActive) {
      return;
    }
    _shownActive = id;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final ctx = _keys[id]?.currentContext;
      if (mounted && ctx != null && ctx.mounted) {
        Scrollable.ensureVisible(
          ctx,
          duration: HdsMotion.of(context, HdsMotion.fast),
          alignmentPolicy: ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
        );
        Scrollable.ensureVisible(
          ctx,
          duration: HdsMotion.of(context, HdsMotion.fast),
          alignmentPolicy: ScrollPositionAlignmentPolicy.keepVisibleAtStart,
        );
      }
    });
  }

  Future<void> _menu(BuildContext context, int index, Offset position) async {
    final n = widget.tabs.length;
    final overlay = Overlay.of(context).context.findRenderObject()! as RenderBox;
    final choice = await showMenu<String>(
      context: context,
      position: RelativeRect.fromRect(position & const Size(1, 1), Offset.zero & overlay.size),
      items: <PopupMenuEntry<String>>[
        const PopupMenuItem<String>(value: 'close', child: Text('Close')),
        PopupMenuItem<String>(value: 'others', enabled: widget.onCloseOthers != null && n > 1, child: const Text('Close Others')),
        PopupMenuItem<String>(
          value: 'right',
          enabled: widget.onCloseToRight != null && index < n - 1,
          child: const Text('Close to the Right'),
        ),
        PopupMenuItem<String>(value: 'all', enabled: widget.onCloseAll != null, child: const Text('Close All')),
      ],
    );
    if (!mounted) {
      return;
    }
    switch (choice) {
      case 'close':
        widget.onClose(index);
      case 'others':
        widget.onCloseOthers?.call(index);
      case 'right':
        widget.onCloseToRight?.call(index);
      case 'all':
        widget.onCloseAll?.call();
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    _keys.removeWhere((String id, _) => !widget.tabs.any((DocumentTab t) => t.id == id));
    _revealActive();
    Widget item(int i) {
      final t = widget.tabs[i];
      Widget chip = _TabChip(
        key: _keyFor(t.id),
        tab: t,
        active: i == widget.activeIndex,
        closeTooltip: widget.closeTooltip,
        onTap: () => widget.onActivate(i),
        onClose: () => widget.onClose(i),
        onMenu: (Offset p) => _menu(context, i, p),
      );
      if (widget.onReorder != null) {
        chip = ReorderableDragStartListener(index: i, child: chip);
      }
      return KeyedSubtree(key: ValueKey<String>('doc-tab-${t.id}'), child: chip);
    }

    return Container(
      height: 34,
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Expanded(
            child: widget.onReorder == null
                ? ListView(
                    controller: _scroll,
                    scrollDirection: Axis.horizontal,
                    children: <Widget>[for (var i = 0; i < widget.tabs.length; i++) item(i)],
                  )
                : ReorderableListView(
                    scrollController: _scroll,
                    scrollDirection: Axis.horizontal,
                    buildDefaultDragHandles: false,
                    proxyDecorator: (Widget child, int index, Animation<double> a) =>
                        Material(elevation: 4, color: c.panel, shadowColor: Colors.black26, child: child),
                    onReorderItem: (int from, int to) => widget.onReorder!(from, to),
                    children: <Widget>[for (var i = 0; i < widget.tabs.length; i++) item(i)],
                  ),
          ),
          ...widget.trailing,
        ],
      ),
    );
  }
}

class _TabChip extends StatefulWidget {
  const _TabChip({
    super.key,
    required this.tab,
    required this.active,
    required this.closeTooltip,
    required this.onTap,
    required this.onClose,
    required this.onMenu,
  });

  final DocumentTab tab;
  final bool active;
  final String closeTooltip;
  final VoidCallback onTap;
  final VoidCallback onClose;
  final ValueChanged<Offset> onMenu;

  @override
  State<_TabChip> createState() => _TabChipState();
}

class _TabChipState extends State<_TabChip> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final t = widget.tab;
    final active = widget.active;
    final onSurface = Theme.of(context).colorScheme.onSurface;
    Widget chip = Container(
      constraints: const BoxConstraints(maxWidth: 240),
      padding: const EdgeInsets.only(left: HdsSpace.md, right: HdsSpace.xxs),
      decoration: BoxDecoration(
        color: active
            ? c.panel
            : _hover
            ? c.hover
            : null,
        border: Border(
          right: BorderSide(color: c.border),
          top: BorderSide(color: active ? c.accent : Colors.transparent, width: 2),
        ),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Icon(t.icon, size: 14, color: active ? c.accent : c.textMuted),
          const SizedBox(width: HdsSpace.sm),
          Flexible(
            // The tab's own semantics label names it.
            child: ExcludeSemantics(
              child: Text(
                t.title,
                overflow: TextOverflow.ellipsis,
                maxLines: 1,
                style: TextStyle(
                  fontSize: HdsType.body,
                  fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                  color: active ? onSurface : c.textMuted,
                ),
              ),
            ),
          ),
          if (t.busy)
            const Padding(
              padding: EdgeInsets.only(left: HdsSpace.sm),
              child: HdsSpinner(size: 10, strokeWidth: 1.5, semanticsLabel: null),
            ),
          const SizedBox(width: HdsSpace.xs),
          // An unsaved background tab shows a dot that turns into the close
          // button on hover; the active tab always shows its close button.
          if (t.dirty && !_hover && !active)
            SizedBox(
              width: 28,
              height: 28,
              child: Tooltip(
                message: 'Unsaved changes',
                child: Icon(Icons.circle, size: 8, color: c.textMuted),
              ),
            )
          else ...<Widget>[
            if (t.dirty)
              Tooltip(
                message: 'Unsaved changes',
                child: Icon(Icons.circle, size: 6, color: c.accent),
              ),
            ToolbarIconButton(icon: Icons.close, tooltip: widget.closeTooltip, onPressed: widget.onClose),
          ],
        ],
      ),
    );
    if (t.tooltip != null) {
      chip = Tooltip(message: t.tooltip!, waitDuration: const Duration(milliseconds: 700), child: chip);
    }
    return Semantics(
      selected: active,
      button: true,
      label: 'Tab ${t.title}${t.dirty ? ', unsaved' : ''}',
      child: MouseRegion(
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: Listener(
          onPointerDown: (PointerDownEvent e) {
            if (e.buttons == kMiddleMouseButton) {
              widget.onClose();
            }
          },
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: widget.onTap,
            onSecondaryTapUp: (TapUpDetails d) => widget.onMenu(d.globalPosition),
            onLongPressStart: (LongPressStartDetails d) => widget.onMenu(d.globalPosition),
            child: chip,
          ),
        ),
      ),
    );
  }
}
