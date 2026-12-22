import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sql_editor/sql_editor.dart';

import 'sql_studio_controller.dart';

/// Height of one completion row; the list scrolls by whole rows.
const double _rowHeight = 28;

/// The SQL editor of a SQL Studio tab, with completion from the tab's
/// catalog. Completion opens as you type a name or after `.`, and on
/// Ctrl+Space; Up/Down choose, Enter or Tab insert, Esc closes.
class SqlCodeEditor extends StatefulWidget {
  const SqlCodeEditor({super.key, required this.tab, this.hintText = '-- Write SQL here'});

  final SqlStudioTab tab;
  final String hintText;

  @override
  State<SqlCodeEditor> createState() => SqlCodeEditorState();
}

class SqlCodeEditorState extends State<SqlCodeEditor> {
  final GlobalKey _fieldKey = GlobalKey(debugLabel: 'sql-field');
  final GlobalKey _stackKey = GlobalKey(debugLabel: 'sql-stack');
  final FocusNode _focus = FocusNode(debugLabel: 'sql-editor');
  final ScrollController _listScroll = ScrollController();
  final ScrollController _editorScroll = ScrollController();

  SqlCompletionResult _completion = SqlCompletionResult.none;
  SqlSignatureHelp? _signature;

  /// The call whose hint Escape dismissed; the hint stays hidden until the
  /// cursor leaves that call.
  int? _dismissedCall;
  Offset _signatureAnchor = Offset.zero;
  int _selected = 0;
  Offset _anchor = Offset.zero;
  String _prevText = '';
  int _requestSeq = 0;

  /// The completion candidates shown, if any (for tests and the page).
  SqlCompletionResult get completion => _completion;

  /// The function signature shown, if any.
  SqlSignatureHelp? get signature => _signature;

  bool get _open => !_completion.isEmpty;

  @override
  void initState() {
    super.initState();
    _prevText = widget.tab.editor.text;
    widget.tab.editor.addListener(_onChanged);
  }

  @override
  void didUpdateWidget(SqlCodeEditor oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.tab, widget.tab)) {
      oldWidget.tab.editor.removeListener(_onChanged);
      widget.tab.editor.addListener(_onChanged);
      _prevText = widget.tab.editor.text;
      _hide();
    }
  }

  @override
  void dispose() {
    widget.tab.editor.removeListener(_onChanged);
    _focus.dispose();
    _listScroll.dispose();
    _editorScroll.dispose();
    super.dispose();
  }

  void focus() => _focus.requestFocus();

  void _onChanged() {
    final editor = widget.tab.editor;
    final text = editor.text;
    final sel = editor.selection;
    final typed = text.length == _prevText.length + 1 && sel.isValid && sel.isCollapsed && sel.baseOffset > 0;
    _prevText = text;
    _updateSignature();
    if (!sel.isValid || !sel.isCollapsed) {
      _hide();
      return;
    }
    if (_open) {
      // Keep filtering while the list is open; close it when nothing fits.
      _update(explicit: false);
      return;
    }
    if (typed) {
      final c = text.codeUnitAt(sel.baseOffset - 1);
      final isName = (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x5F || (c >= 0x30 && c <= 0x39);
      if (isName || c == 0x2E) {
        _update(explicit: false);
      }
    }
  }

  void _updateSignature() {
    final editor = widget.tab.editor;
    final sel = editor.selection;
    final next = sel.isValid && sel.isCollapsed ? signatureHelpAt(editor.text, sel.baseOffset, widget.tab.functions) : null;
    if (next == null || next.callStart != _dismissedCall) {
      _dismissedCall = null;
    }
    final shown = _dismissedCall == null ? next : null;
    if (shown == null && _signature == null) {
      return;
    }
    if (shown != null) {
      _signatureAnchor = _signatureAnchorFor(sel.baseOffset);
    }
    if (mounted) {
      setState(() => _signature = shown);
    } else {
      _signature = shown;
    }
  }

  /// Where the hint goes: above the caret's line, or below it on the first line.
  Offset _signatureAnchorFor(int offset) {
    final stack = _stackKey.currentContext?.findRenderObject();
    final editable = _editable;
    if (stack is! RenderBox || editable == null) {
      return const Offset(HdsSpace.md, 0);
    }
    final caret = editable.getLocalRectForCaret(TextPosition(offset: offset));
    final top = stack.globalToLocal(editable.localToGlobal(caret.topLeft));
    final dx = top.dx.clamp(0.0, (stack.size.width - 360).clamp(0.0, double.infinity));
    const height = 30.0;
    final dy = top.dy - height - 2 >= 0 ? top.dy - height - 2 : top.dy + caret.height + 2;
    return Offset(dx, dy);
  }

  /// Open completion at the cursor even with nothing typed.
  void showCompletion() => _update(explicit: true);

  void _update({required bool explicit}) {
    final tab = widget.tab;
    final offset = tab.editor.selection.baseOffset;
    if (offset < 0) {
      _hide();
      return;
    }
    final r = completeSql(tab.editor.text, offset, tab.catalog, explicit: explicit, quote: tab.quoteStyle);
    setState(() {
      _completion = r;
      _selected = 0;
      _anchor = _caretAnchor(offset);
    });
    if (_listScroll.hasClients) {
      _listScroll.jumpTo(0);
    }
    // Connection targets load columns on demand; refresh when they arrive.
    final seq = ++_requestSeq;
    unawaited(
      tab.ensureColumnsFor(offset).then((bool added) {
        if (added && mounted && seq == _requestSeq && (explicit || _open)) {
          final now = tab.editor.selection.baseOffset;
          if (now >= 0) {
            setState(() => _completion = completeSql(tab.editor.text, now, tab.catalog, explicit: explicit, quote: tab.quoteStyle));
          }
        }
      }),
    );
  }

  void _hide() {
    _requestSeq++;
    if (_open && mounted) {
      setState(() => _completion = SqlCompletionResult.none);
    } else {
      _completion = SqlCompletionResult.none;
    }
  }

  /// The text field's render object, once laid out.
  RenderEditable? get _editable {
    final state = _fieldKey.currentState;
    if (state is! TextSelectionGestureDetectorBuilderDelegate) {
      return null;
    }
    final editable = (state as TextSelectionGestureDetectorBuilderDelegate).editableTextKey.currentState?.renderEditable;
    return editable != null && editable.attached && editable.hasSize ? editable : null;
  }

  /// Where the list goes: below the caret, in the editor's coordinates.
  Offset _caretAnchor(int offset) {
    final stack = _stackKey.currentContext?.findRenderObject();
    final editable = _editable;
    if (stack is! RenderBox || editable == null) {
      return const Offset(HdsSpace.md, HdsSpace.xl);
    }
    final caret = editable.getLocalRectForCaret(TextPosition(offset: offset));
    final global = editable.localToGlobal(caret.bottomLeft);
    final local = stack.globalToLocal(global);
    final size = stack.size;
    // Keep the list inside the editor.
    final dx = local.dx.clamp(0.0, (size.width - 320).clamp(0.0, double.infinity));
    final dy = local.dy + 2 + 240 > size.height ? (local.dy - caret.height - 242).clamp(0.0, double.infinity) : local.dy + 2;
    return Offset(dx, dy);
  }

  void accept([int? index]) {
    if (!_open) {
      return;
    }
    final item = _completion.items[index ?? _selected];
    final editor = widget.tab.editor;
    final text = editor.text;
    final start = _completion.replaceStart.clamp(0, text.length);
    final end = _completion.replaceEnd.clamp(start, text.length);
    _hide();
    final next = text.replaceRange(start, end, item.insertText);
    _prevText = next; // not "typed": inserting does not reopen the list
    editor.value = TextEditingValue(
      text: next,
      selection: TextSelection.collapsed(offset: start + item.insertText.length),
    );
    _focus.requestFocus();
  }

  void _move(int delta) {
    final n = _completion.items.length;
    setState(() => _selected = (_selected + delta) % n); // Dart's % is never negative here
    if (_listScroll.hasClients) {
      final top = _selected * _rowHeight;
      final view = _listScroll.position.viewportDimension;
      if (top < _listScroll.offset) {
        _listScroll.jumpTo(top);
      } else if (top + _rowHeight > _listScroll.offset + view) {
        _listScroll.jumpTo(top + _rowHeight - view);
      }
    }
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final keys = HardwareKeyboard.instance;
    if (key == LogicalKeyboardKey.space && keys.isControlPressed) {
      showCompletion();
      return KeyEventResult.handled;
    }
    if (!_open) {
      if (key == LogicalKeyboardKey.escape && _signature != null) {
        setState(() {
          _dismissedCall = _signature!.callStart;
          _signature = null;
        });
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored; // Ctrl+Enter still runs
    }
    if (key == LogicalKeyboardKey.arrowDown) {
      _move(1);
    } else if (key == LogicalKeyboardKey.arrowUp) {
      _move(-1);
    } else if (key == LogicalKeyboardKey.enter || key == LogicalKeyboardKey.numpadEnter || key == LogicalKeyboardKey.tab) {
      accept();
    } else if (key == LogicalKeyboardKey.escape) {
      _hide();
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final style = context.mono.copyWith(fontSize: 13.5, height: 1.4);
    final editor = Stack(
      key: _stackKey,
      children: <Widget>[
        Positioned.fill(
          child: Focus(
            onKeyEvent: _onKey,
            skipTraversal: true,
            canRequestFocus: false,
            child: TextField(
              key: _fieldKey,
              controller: widget.tab.editor,
              focusNode: _focus,
              expands: true,
              maxLines: null,
              autofocus: true,
              textAlignVertical: TextAlignVertical.top,
              keyboardType: TextInputType.multiline,
              scrollController: _editorScroll,
              style: style,
              onTapOutside: (_) => _hide(),
              onTap: _hide,
              // A code surface, not a form field: no fill and no focus outline.
              decoration: InputDecoration(
                filled: false,
                border: InputBorder.none,
                enabledBorder: InputBorder.none,
                focusedBorder: InputBorder.none,
                disabledBorder: InputBorder.none,
                errorBorder: InputBorder.none,
                focusedErrorBorder: InputBorder.none,
                contentPadding: const EdgeInsets.fromLTRB(HdsSpace.md, HdsSpace.md, HdsSpace.md, HdsSpace.md),
                hintText: widget.hintText,
                hintStyle: style.copyWith(color: c.textSubtle),
              ),
            ),
          ),
        ),
        if (_signature case final SqlSignatureHelp help)
          Positioned(
            left: _signatureAnchor.dx,
            top: _signatureAnchor.dy,
            child: IgnorePointer(child: _SignatureHint(help: help)),
          ),
        if (_open)
          Positioned(
            left: _anchor.dx,
            top: _anchor.dy,
            child: Material(
              key: const ValueKey<String>('sql-completion'),
              elevation: 6,
              color: c.panel,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(HdsRadius.sm),
                side: BorderSide(color: c.border),
              ),
              clipBehavior: Clip.antiAlias,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 320, maxHeight: 240, minWidth: 220),
                child: ListView.builder(
                  controller: _listScroll,
                  shrinkWrap: true,
                  padding: EdgeInsets.zero,
                  itemExtent: _rowHeight,
                  itemCount: _completion.items.length,
                  itemBuilder: (BuildContext context, int i) =>
                      _CompletionRow(item: _completion.items[i], selected: i == _selected, onTap: () => accept(i)),
                ),
              ),
            ),
          ),
      ],
    );
    final lines = '\n'.allMatches(widget.tab.editor.text).length + 1;
    final gutterWidth = 20.0 + 8.0 * '$lines'.length.clamp(2, 6);
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        ExcludeSemantics(
          child: Container(
            width: gutterWidth,
            decoration: BoxDecoration(
              color: c.panelAlt,
              border: Border(right: BorderSide(color: c.border)),
            ),
            child: ClipRect(
              child: CustomPaint(
                key: const ValueKey<String>('sql-gutter'),
                painter: _GutterPainter(
                  editable: () => _editable,
                  stack: () => _stackKey.currentContext?.findRenderObject() as RenderBox?,
                  controller: widget.tab.editor,
                  repaint: Listenable.merge(<Listenable>[_editorScroll, widget.tab.editor]),
                  style: style.copyWith(fontSize: HdsType.small, color: c.textSubtle),
                  activeColor: Theme.of(context).colorScheme.onSurface,
                ),
              ),
            ),
          ),
        ),
        Expanded(child: editor),
      ],
    );
  }
}

/// Paints line numbers beside the editor, at the y of each line's first
/// character as the editor laid it out, so wrapped lines stay aligned.
/// Only visible lines are measured (found by binary search), so long
/// scripts cost the same as short ones.
class _GutterPainter extends CustomPainter {
  _GutterPainter({
    required this.editable,
    required this.stack,
    required this.controller,
    required super.repaint,
    required this.style,
    required this.activeColor,
  });

  final RenderEditable? Function() editable;

  /// The editor's stack: it shares its top edge with the gutter.
  final RenderBox? Function() stack;
  final TextEditingController controller;
  final TextStyle style;
  final Color activeColor;

  @override
  void paint(Canvas canvas, Size size) {
    final r = editable();
    final top = stack();
    if (r == null || top == null || !top.attached) {
      return;
    }
    final text = controller.text;
    final starts = <int>[0];
    for (var i = 0; i < text.length; i++) {
      if (text.codeUnitAt(i) == 0x0A) {
        starts.add(i + 1);
      }
    }
    final caret = controller.selection.isValid ? controller.selection.extentOffset : -1;
    // The editable sits inside the field's content padding.
    final dy = r.localToGlobal(Offset.zero, ancestor: top).dy;
    double yOf(int line) => r.getLocalRectForCaret(TextPosition(offset: starts[line])).top;
    // First line whose top is at or below the view's top, minus one.
    var lo = 0;
    var hi = starts.length - 1;
    while (lo < hi) {
      final mid = (lo + hi) ~/ 2;
      if (yOf(mid) < -40 - dy) {
        lo = mid + 1;
      } else {
        hi = mid;
      }
    }
    for (var line = lo; line < starts.length; line++) {
      final rect = r.getLocalRectForCaret(TextPosition(offset: starts[line]));
      final y = rect.top + dy;
      if (y > size.height) {
        break;
      }
      final next = line + 1 < starts.length ? starts[line + 1] : text.length + 1;
      final current = caret >= starts[line] && caret < next;
      final tp = TextPainter(
        text: TextSpan(
          text: '${line + 1}',
          style: current ? style.copyWith(color: activeColor, fontWeight: FontWeight.w600) : style,
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      tp.paint(canvas, Offset(size.width - tp.width - 8, y + (rect.height - tp.height) / 2));
      tp.dispose();
    }
  }

  @override
  bool shouldRepaint(_GutterPainter old) => old.style != style || old.activeColor != activeColor || old.controller != controller;
}

class _CompletionRow extends StatelessWidget {
  const _CompletionRow({required this.item, required this.selected, required this.onTap});

  final SqlCompletionItem item;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final icon = switch (item.kind) {
      SqlCompletionKind.column => Icons.view_column_outlined,
      SqlCompletionKind.table => Icons.table_chart_outlined,
      SqlCompletionKind.view => Icons.visibility_outlined,
      SqlCompletionKind.schema => Icons.folder_outlined,
      SqlCompletionKind.keyword => Icons.code,
    };
    return InkWell(
      onTap: onTap,
      canRequestFocus: false,
      child: Container(
        color: selected ? c.accent.withValues(alpha: 0.16) : null,
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
        child: Row(
          children: <Widget>[
            Icon(icon, size: 14, color: c.textMuted),
            const SizedBox(width: HdsSpace.sm),
            Flexible(
              child: Text(item.label, overflow: TextOverflow.ellipsis, style: context.mono.copyWith(fontSize: 12.5)),
            ),
            if (item.detail.isNotEmpty) ...<Widget>[
              const SizedBox(width: HdsSpace.sm),
              Expanded(
                child: Text(
                  item.detail,
                  textAlign: TextAlign.end,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: HdsType.caption, color: c.textMuted),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// The signature of the call around the cursor, with the current parameter
/// in bold. Other overloads are counted, not listed.
class _SignatureHint extends StatelessWidget {
  const _SignatureHint({required this.help});

  final SqlSignatureHelp help;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final sig = help.best;
    final active = help.activeParameter;
    final base = context.mono.copyWith(fontSize: HdsType.small, color: Theme.of(context).colorScheme.onSurface);
    final spans = <InlineSpan>[TextSpan(text: '${sig.name}(')];
    for (var i = 0; i < sig.parameters.length; i++) {
      if (i > 0) {
        spans.add(const TextSpan(text: ', '));
      }
      spans.add(
        TextSpan(
          text: sig.parameters[i],
          style: i == active ? TextStyle(fontWeight: FontWeight.w700, color: c.accent, decoration: TextDecoration.underline) : null,
        ),
      );
    }
    spans.add(TextSpan(text: ')${sig.returns.isEmpty ? '' : ' → ${sig.returns}'}'));
    final more = help.signatures.length - 1;
    return Material(
      key: const ValueKey<String>('sql-signature'),
      elevation: 4,
      color: c.panel,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.sm),
        side: BorderSide(color: c.border),
      ),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 360),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
          child: Tooltip(
            message: sig.summary,
            child: Text.rich(
              TextSpan(
                style: base,
                children: <InlineSpan>[
                  ...spans,
                  if (more > 0)
                    TextSpan(
                      text: '   +$more',
                      style: TextStyle(color: c.textSubtle),
                    ),
                ],
              ),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ),
      ),
    );
  }
}
