import 'dart:async';

import 'package:design_system/design_system.dart';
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

  SqlCompletionResult _completion = SqlCompletionResult.none;
  int _selected = 0;
  Offset _anchor = Offset.zero;
  String _prevText = '';
  int _requestSeq = 0;

  /// The completion candidates shown, if any (for tests and the page).
  SqlCompletionResult get completion => _completion;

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
    super.dispose();
  }

  void focus() => _focus.requestFocus();

  void _onChanged() {
    final editor = widget.tab.editor;
    final text = editor.text;
    final sel = editor.selection;
    final typed = text.length == _prevText.length + 1 && sel.isValid && sel.isCollapsed && sel.baseOffset > 0;
    _prevText = text;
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

  /// Where the list goes: below the caret, in the editor's coordinates.
  Offset _caretAnchor(int offset) {
    final state = _fieldKey.currentState;
    final stack = _stackKey.currentContext?.findRenderObject();
    if (state is! TextSelectionGestureDetectorBuilderDelegate || stack is! RenderBox) {
      return const Offset(HdsSpace.md, HdsSpace.xl);
    }
    final editable = (state as TextSelectionGestureDetectorBuilderDelegate).editableTextKey.currentState?.renderEditable;
    if (editable == null || !editable.attached) {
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
    return Stack(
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
              style: context.mono.copyWith(fontSize: 13.5, height: 1.4),
              onTapOutside: (_) => _hide(),
              onTap: _hide,
              decoration: InputDecoration(
                border: InputBorder.none,
                contentPadding: const EdgeInsets.all(HdsSpace.md),
                hintText: widget.hintText,
              ),
            ),
          ),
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
  }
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
                  style: TextStyle(fontSize: 11, color: c.textMuted),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
