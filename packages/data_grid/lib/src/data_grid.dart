import 'dart:math' as math;

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:two_dimensional_scrollables/two_dimensional_scrollables.dart';

import 'model.dart';
import 'paged_source.dart';

/// High-density virtualized grid over a [PagedGridSource].
///
/// * Pinned header row and row-number column.
/// * Column resize (drag the header edge), click a header to sort.
/// * NULL rendered distinctly from empty strings.
/// * Cell selection with keyboard navigation; Ctrl/Cmd+C copies the cell,
///   Ctrl/Cmd+Shift+C copies the row as TSV. Context menu for more.
class DataGrid extends StatefulWidget {
  const DataGrid({
    super.key,
    required this.source,
    this.sort = const <GridSort>[],
    this.onSortRequested,
    this.hiddenColumns = const <String>{},
    this.onSelectionChanged,
  });

  final PagedGridSource source;
  final List<GridSort> sort;

  /// Called with the column name when its header is clicked.
  final ValueChanged<String>? onSortRequested;

  /// Column names that are not displayed.
  final Set<String> hiddenColumns;
  final ValueChanged<CellRef?>? onSelectionChanged;

  @override
  State<DataGrid> createState() => DataGridState();
}

class DataGridState extends State<DataGrid> {
  final Map<String, double> _widths = <String, double>{};
  final ScrollController _vertical = ScrollController();
  final ScrollController _horizontal = ScrollController();
  final FocusNode _focus = FocusNode(debugLabel: 'DataGrid');
  CellRef? _selected;

  static const double _rowHeight = HdsSize.rowHeight;
  static const double _headerHeight = 40;
  static const double _minWidth = 48;

  List<int> get _visibleColumns => <int>[
    for (var i = 0; i < widget.source.columns.length; i++)
      if (!widget.hiddenColumns.contains(widget.source.columns[i].name)) i,
  ];

  CellRef? get selection => _selected;

  @override
  void initState() {
    super.initState();
    widget.source.addListener(_onSource);
  }

  @override
  void didUpdateWidget(DataGrid oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.source != widget.source) {
      oldWidget.source.removeListener(_onSource);
      widget.source.addListener(_onSource);
      _selected = null;
    }
  }

  @override
  void dispose() {
    widget.source.removeListener(_onSource);
    _vertical.dispose();
    _horizontal.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _onSource() {
    if (mounted) {
      setState(() {});
    }
  }

  double _defaultWidth(GridColumn c) {
    final byName = c.name.length * 7.5 + 28;
    final byType = c.isNumeric ? 96.0 : 150.0;
    return math.min(320, math.max(byName, byType));
  }

  double _width(GridColumn c) => _widths[c.name] ?? _defaultWidth(c);

  double get _rowNumberWidth {
    final digits = math.max(3, widget.source.rowCount.toString().length);
    return digits * 8.0 + 18;
  }

  void _select(CellRef? ref) {
    setState(() => _selected = ref);
    widget.onSelectionChanged?.call(ref);
  }

  String? _cellValue(CellRef ref) {
    final row = widget.source.rowAt(ref.row);
    if (row == null || ref.column >= row.length) {
      return null;
    }
    return row[ref.column];
  }

  Future<void> _copy(String text) => Clipboard.setData(ClipboardData(text: text));

  Future<void> copySelectedCell() async {
    final s = _selected;
    if (s != null) {
      await _copy(_cellValue(s) ?? '');
    }
  }

  Future<void> copySelectedRow() async {
    final s = _selected;
    final row = s == null ? null : widget.source.rowAt(s.row);
    if (row != null) {
      await _copy(rowsToTsv(widget.source.columns, <List<String?>>[row], header: false).trimRight());
    }
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    final mod = keys.isControlPressed || keys.isMetaPressed;
    if (mod && event.logicalKey == LogicalKeyboardKey.keyC) {
      keys.isShiftPressed ? copySelectedRow() : copySelectedCell();
      return KeyEventResult.handled;
    }
    final s = _selected;
    if (s == null) {
      return KeyEventResult.ignored;
    }
    final cols = _visibleColumns;
    final ci = cols.indexOf(s.column);
    var row = s.row;
    var col = ci;
    final pageRows = math.max(1, (context.size?.height ?? 400) ~/ _rowHeight - 2);
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowDown:
        row++;
      case LogicalKeyboardKey.arrowUp:
        row--;
      case LogicalKeyboardKey.arrowRight:
        col++;
      case LogicalKeyboardKey.arrowLeft:
        col--;
      case LogicalKeyboardKey.pageDown:
        row += pageRows;
      case LogicalKeyboardKey.pageUp:
        row -= pageRows;
      case LogicalKeyboardKey.home:
        col = 0;
      case LogicalKeyboardKey.end:
        col = cols.length - 1;
      default:
        return KeyEventResult.ignored;
    }
    row = row.clamp(0, math.max(0, widget.source.rowCount - 1));
    col = col.clamp(0, math.max(0, cols.length - 1));
    if (cols.isEmpty) {
      return KeyEventResult.handled;
    }
    _select(CellRef(row, cols[col]));
    _ensureVisible(row);
    return KeyEventResult.handled;
  }

  void _ensureVisible(int row) {
    if (!_vertical.hasClients) {
      return;
    }
    final top = row * _rowHeight;
    final viewport = _vertical.position.viewportDimension - _headerHeight;
    if (top < _vertical.offset) {
      _vertical.jumpTo(top);
    } else if (top + _rowHeight > _vertical.offset + viewport) {
      _vertical.jumpTo(math.min(_vertical.position.maxScrollExtent, top + _rowHeight - viewport));
    }
  }

  Future<void> _showContextMenu(Offset globalPosition, CellRef ref) async {
    _select(ref);
    final colName = widget.source.columns[ref.column].name;
    final value = _cellValue(ref);
    final choice = await showMenu<String>(
      context: context,
      position: RelativeRect.fromLTRB(globalPosition.dx, globalPosition.dy, globalPosition.dx, globalPosition.dy),
      items: <PopupMenuEntry<String>>[
        const PopupMenuItem<String>(value: 'cell', height: 30, child: Text('Copy value')),
        const PopupMenuItem<String>(value: 'row', height: 30, child: Text('Copy row (TSV)')),
        const PopupMenuItem<String>(value: 'rowh', height: 30, child: Text('Copy row with header')),
        const PopupMenuItem<String>(value: 'col', height: 30, child: Text('Copy column name')),
        if (value != null && value.length > 60) const PopupMenuItem<String>(value: 'view', height: 30, child: Text('View full value')),
      ],
    );
    if (!mounted) {
      return;
    }
    final row = widget.source.rowAt(ref.row);
    switch (choice) {
      case 'cell':
        await _copy(value ?? '');
      case 'row':
        if (row != null) {
          await _copy(rowsToTsv(widget.source.columns, <List<String?>>[row], header: false).trimRight());
        }
      case 'rowh':
        if (row != null) {
          await _copy(rowsToTsv(widget.source.columns, <List<String?>>[row]).trimRight());
        }
      case 'col':
        await _copy(colName);
      case 'view':
        if (mounted) {
          await showDialog<void>(
            context: context,
            builder: (BuildContext ctx) => AlertDialog(
              title: Text(colName),
              content: SizedBox(
                width: 560,
                child: SingleChildScrollView(child: SelectableText(value ?? '', style: ctx.mono)),
              ),
              actions: <Widget>[TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Close'))],
            ),
          );
        }
    }
  }

  GridSort? _sortFor(String column) {
    for (final s in widget.sort) {
      if (s.column == column) {
        return s;
      }
    }
    return null;
  }

  Widget _header(BuildContext context, GridColumn col, int dataIndex) {
    final c = context.hds;
    final sort = _sortFor(col.name);
    return Container(
      decoration: BoxDecoration(
        color: c.gridHeader,
        border: Border(bottom: BorderSide(color: c.borderStrong)),
      ),
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: InkWell(
              onTap: widget.onSortRequested == null ? null : () => widget.onSortRequested!(col.name),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(HdsSpace.md, HdsSpace.xs, 10, HdsSpace.xs),
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: <Widget>[
                          Text(
                            col.name,
                            overflow: TextOverflow.ellipsis,
                            maxLines: 1,
                            style: context.text.labelMedium?.copyWith(fontWeight: FontWeight.w600),
                          ),
                          if (col.dataType.isNotEmpty)
                            Row(
                              children: <Widget>[
                                Icon(gridTypeIcon(col.dataType), size: 11, color: c.textSubtle),
                                const SizedBox(width: 3),
                                Expanded(
                                  child: Text(
                                    col.dataType,
                                    overflow: TextOverflow.ellipsis,
                                    maxLines: 1,
                                    style: context.text.labelSmall?.copyWith(
                                      color: c.textMuted,
                                      fontWeight: FontWeight.w500,
                                      letterSpacing: 0.2,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                        ],
                      ),
                    ),
                    if (sort != null)
                      Icon(
                        sort.direction == SortDirection.ascending ? Icons.arrow_upward : Icons.arrow_downward,
                        size: 13,
                        color: c.accent,
                      ),
                  ],
                ),
              ),
            ),
          ),
          Positioned(
            right: 0,
            top: 0,
            bottom: 0,
            width: 6,
            child: MouseRegion(
              cursor: SystemMouseCursors.resizeColumn,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  setState(() => _widths[col.name] = math.max(_minWidth, _width(col) + d.delta.dx));
                },
                onDoubleTap: () => setState(() => _widths.remove(col.name)),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _cell(BuildContext context, int row, int dataIndex, List<String?>? data) {
    final c = context.hds;
    final col = widget.source.columns[dataIndex];
    final ref = CellRef(row, dataIndex);
    final selected = _selected == ref;
    final String? value = data == null || dataIndex >= data.length ? null : data[dataIndex];
    final Widget content;
    if (data == null) {
      content = Container(height: 8, width: 40, color: c.border.withValues(alpha: 0.5));
    } else if (value == null) {
      content = Text(
        'NULL',
        style: context.mono.copyWith(color: c.nullValue, fontStyle: FontStyle.italic, fontSize: 11.5),
      );
    } else {
      content = Text(value.replaceAll('\n', '⏎'), maxLines: 1, overflow: TextOverflow.ellipsis, softWrap: false, style: context.mono);
    }
    return GestureDetector(
      onTap: () {
        _focus.requestFocus();
        _select(ref);
      },
      onSecondaryTapDown: (TapDownDetails d) => _showContextMenu(d.globalPosition, ref),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
        alignment: col.isNumeric ? Alignment.centerRight : Alignment.centerLeft,
        decoration: selected
            ? BoxDecoration(
                color: c.selection,
                border: Border.all(color: c.accent),
              )
            : null,
        child: content,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final src = widget.source;
    final cols = _visibleColumns;
    if (src.columns.isEmpty) {
      return Center(
        child: Text('No columns', style: TextStyle(color: c.textMuted)),
      );
    }
    final grid = Focus(
      focusNode: _focus,
      onKeyEvent: _onKey,
      child: Semantics(
        label: 'Data grid with ${src.rowCount} rows and ${cols.length} columns',
        child: Scrollbar(
          controller: _vertical,
          thumbVisibility: true,
          child: Scrollbar(
            controller: _horizontal,
            thumbVisibility: true,
            notificationPredicate: (ScrollNotification n) => n.depth == 0 && n.metrics.axis == Axis.horizontal,
            child: TableView.builder(
              verticalDetails: ScrollableDetails.vertical(controller: _vertical),
              horizontalDetails: ScrollableDetails.horizontal(controller: _horizontal),
              pinnedRowCount: 1,
              pinnedColumnCount: 1,
              rowCount: src.rowCount + 1,
              columnCount: cols.length + 1,
              columnBuilder: (int index) => TableSpan(
                extent: FixedTableSpanExtent(index == 0 ? _rowNumberWidth : _width(src.columns[cols[index - 1]])),
                foregroundDecoration: TableSpanDecoration(
                  border: SpanBorder(trailing: BorderSide(color: c.border, width: 0.5)),
                ),
              ),
              rowBuilder: (int index) => TableSpan(
                extent: FixedTableSpanExtent(index == 0 ? _headerHeight : _rowHeight),
                backgroundDecoration: index > 0 && index.isEven ? TableSpanDecoration(color: c.gridStripe) : null,
              ),
              cellBuilder: (BuildContext context, TableVicinity v) {
                if (v.row == 0 && v.column == 0) {
                  return TableViewCell(
                    child: Container(
                      decoration: BoxDecoration(
                        color: c.gridHeader,
                        border: Border(bottom: BorderSide(color: c.borderStrong)),
                      ),
                    ),
                  );
                }
                if (v.row == 0) {
                  final di = cols[v.column - 1];
                  return TableViewCell(child: _header(context, src.columns[di], di));
                }
                final row = v.row - 1;
                if (v.column == 0) {
                  return TableViewCell(
                    child: Container(
                      color: c.gridHeader,
                      alignment: Alignment.centerRight,
                      padding: const EdgeInsets.only(right: HdsSpace.sm),
                      child: Text(
                        '${row + 1}',
                        style: context.mono.copyWith(color: c.textMuted, fontSize: HdsType.caption),
                      ),
                    ),
                  );
                }
                return TableViewCell(child: _cell(context, row, cols[v.column - 1], src.rowAt(row)));
              },
            ),
          ),
        ),
      ),
    );
    final error = src.error;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (error != null) _LoadErrorBanner(error: error, onRetry: src.retry),
        Expanded(child: grid),
      ],
    );
  }
}

class _LoadErrorBanner extends StatelessWidget {
  const _LoadErrorBanner({required this.error, required this.onRetry});

  final Object error;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      color: c.danger.withValues(alpha: 0.12),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
      child: Row(
        children: <Widget>[
          Icon(Icons.error_outline, size: 16, color: c.danger),
          const SizedBox(width: HdsSpace.sm),
          Expanded(
            child: Text(
              'Could not load rows: $error',
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: c.danger, fontSize: HdsType.small),
            ),
          ),
          TextButton(onPressed: onRetry, child: const Text('Retry')),
        ],
      ),
    );
  }
}

/// An icon for a column's data type family (number, text, date, …), from
/// the type name the engine reports.
IconData gridTypeIcon(String dataType) {
  final t = dataType.toUpperCase();
  bool any(List<String> names) => names.any(t.contains);
  // Nested types first: STRUCT(a INTEGER) is a struct, not a number.
  if (any(<String>['JSON', 'STRUCT', 'MAP', 'LIST', '[]', 'ARRAY', 'UNION'])) {
    return Icons.data_object;
  }
  if (any(<String>['TIMESTAMP', 'DATETIME'])) {
    return Icons.event_note_outlined;
  }
  if (any(<String>['DATE'])) {
    return Icons.calendar_today_outlined;
  }
  if (any(<String>['TIME', 'INTERVAL'])) {
    return Icons.schedule;
  }
  if (any(<String>['BOOL'])) {
    return Icons.toggle_on_outlined;
  }
  if (any(<String>['INT', 'DOUBLE', 'FLOAT', 'REAL', 'DECIMAL', 'NUMERIC', 'NUMBER', 'MONEY', 'SERIAL'])) {
    return Icons.tag;
  }
  if (any(<String>['BLOB', 'BYTEA', 'BINARY', 'BIT'])) {
    return Icons.memory;
  }
  if (any(<String>['UUID'])) {
    return Icons.fingerprint;
  }
  if (any(<String>['CHAR', 'TEXT', 'STRING', 'VARCHAR', 'ENUM'])) {
    return Icons.text_fields;
  }
  return Icons.label_outline;
}
