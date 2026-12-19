import 'dart:io';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/gestures.dart' show kMiddleMouseButton;
import 'package:flutter/services.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import '../shell/actions.dart';
import '../updates/update_dialog.dart' show formatBytes;
import 'explorer_controller.dart';
import 'explorer_tabs.dart';
import 'export_flow.dart';
import 'filter_dialog.dart';

/// Data Explorer workspace: session file list on the left, tabbed viewers
/// on the right. All state lives in [ExplorerController] and the tab models;
/// widgets here only render and forward user intent.
class ExplorerPage extends StatelessWidget {
  const ExplorerPage({super.key});

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    final explorer = scope.explorer;
    final app = scope.app;
    return ListenableBuilder(
      listenable: explorer,
      builder: (BuildContext context, _) => ResizableSplit(
        initialFirstExtent: app.layout.explorerFilesWidth,
        onExtentChanged: (double w) => app.updateLayout(app.layout.copyWith(explorerFilesWidth: w)),
        first: _FilesPanel(explorer: explorer),
        second: _TabsArea(explorer: explorer),
      ),
    );
  }
}

String _baseName(String path) => path.split(RegExp(r'[\\/]')).last;

// ---- left panel -------------------------------------------------------------

class _FilesPanel extends StatelessWidget {
  const _FilesPanel({required this.explorer});

  final ExplorerController explorer;

  @override
  Widget build(BuildContext context) {
    final a = AppActions(context);
    final c = context.hds;
    return HdsPanel(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(
            title: 'Files',
            actions: <Widget>[
              ToolbarIconButton(icon: Icons.file_open_outlined, tooltip: 'Open data file', onPressed: a.openDataFile),
              ToolbarIconButton(icon: Icons.terminal, tooltip: 'New SQL console', onPressed: a.newSqlConsole),
            ],
          ),
          if (explorer.opening) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: explorer.sessionFiles.isEmpty
                ? Padding(
                    padding: const EdgeInsets.all(HdsSpace.lg),
                    child: Text(
                      'Files you open appear here. Supported for viewing: CSV, TSV, Parquet, JSON, JSON Lines, '
                      'Excel (XLSX/XLS/ODS), SQLite and DuckDB database files (read-only), text and log files, YAML, XML and images.',
                      style: context.text.bodySmall?.copyWith(color: c.textMuted),
                    ),
                  )
                : ListView.builder(
                    itemCount: explorer.sessionFiles.length,
                    itemBuilder: (BuildContext context, int i) {
                      final path = explorer.sessionFiles[i];
                      final isActive = explorer.activeTab?.path == path;
                      return Tooltip(
                        message: path,
                        waitDuration: const Duration(milliseconds: 600),
                        child: ListTile(
                          dense: true,
                          visualDensity: VisualDensity.compact,
                          selected: isActive,
                          leading: const Icon(Icons.description_outlined, size: HdsSize.iconSm),
                          title: Text(_baseName(path), overflow: TextOverflow.ellipsis),
                          onTap: () => explorer.openFile(path),
                          trailing: PopupMenuButton<String>(
                            tooltip: 'More',
                            iconSize: HdsSize.iconSm,
                            onSelected: (String v) {
                              if (v == 'query') {
                                explorer.queryFile(path);
                              } else if (v == 'copy') {
                                Clipboard.setData(ClipboardData(text: path));
                              }
                            },
                            itemBuilder: (_) => const <PopupMenuEntry<String>>[
                              PopupMenuItem<String>(value: 'query', child: Text('Query in SQL console')),
                              PopupMenuItem<String>(value: 'copy', child: Text('Copy path')),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }
}

// ---- tabs -------------------------------------------------------------------

class _TabsArea extends StatelessWidget {
  const _TabsArea({required this.explorer});

  final ExplorerController explorer;

  @override
  Widget build(BuildContext context) {
    final tab = explorer.activeTab;
    final a = AppActions(context);
    if (tab == null) {
      return EmptyState(
        icon: Icons.travel_explore,
        title: 'Data Explorer',
        message: 'Open a local file to inspect its schema and browse its rows, or start a SQL console to query files with DuckDB.',
        actions: <Widget>[
          FilledButton.icon(
            onPressed: a.openDataFile,
            icon: const Icon(Icons.file_open_outlined, size: 16),
            label: const Text('Open Data File'),
          ),
          OutlinedButton.icon(onPressed: a.newSqlConsole, icon: const Icon(Icons.terminal, size: 16), label: const Text('New SQL Console')),
        ],
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _TabStrip(explorer: explorer),
        Expanded(
          child: KeyedSubtree(
            key: ValueKey<String>(tab.id),
            child: ListenableBuilder(
              listenable: tab,
              builder: (BuildContext context, _) => switch (tab) {
                DatasetTab t => _DatasetView(tab: t),
                SheetTab t => _SheetView(tab: t),
                TextTab t => _TextView(tab: t),
                ImageTab t => _ImageView(tab: t),
                UnsupportedTab t => _UnsupportedView(tab: t),
                DatabaseTab t => _DatabaseView(tab: t),
                SqlTab t => _SqlView(tab: t),
              },
            ),
          ),
        ),
      ],
    );
  }
}

class _TabStrip extends StatelessWidget {
  const _TabStrip({required this.explorer});

  final ExplorerController explorer;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: 32,
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: ListView.builder(
        scrollDirection: Axis.horizontal,
        itemCount: explorer.tabs.length,
        itemBuilder: (BuildContext context, int i) {
          final t = explorer.tabs[i];
          final active = i == explorer.active;
          return Listener(
            onPointerDown: (PointerDownEvent e) {
              if (e.buttons == kMiddleMouseButton) {
                explorer.closeTab(i);
              }
            },
            child: Semantics(
              selected: active,
              button: true,
              label: 'Tab ${t.title}',
              child: InkWell(
                onTap: () => explorer.activate(i),
                child: Container(
                  constraints: const BoxConstraints(maxWidth: 240),
                  padding: const EdgeInsets.only(left: HdsSpace.md, right: HdsSpace.xs),
                  decoration: BoxDecoration(
                    color: active ? c.canvas : null,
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
                        child: Text(t.title, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 12.5)),
                      ),
                      const SizedBox(width: HdsSpace.xs),
                      ToolbarIconButton(icon: Icons.close, tooltip: 'Close tab', onPressed: () => explorer.closeTab(i)),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}

// ---- tabular dataset --------------------------------------------------------

class _DatasetView extends StatefulWidget {
  const _DatasetView({required this.tab});

  final DatasetTab tab;

  @override
  State<_DatasetView> createState() => _DatasetViewState();
}

class _DatasetViewState extends State<_DatasetView> {
  late final TextEditingController _search = TextEditingController(text: widget.tab.search);

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<void> _addFilter(BuildContext context) async {
    final f = await showDialog<FilterDto>(
      context: context,
      builder: (_) => FilterDialog(columns: widget.tab.opened.columns),
    );
    if (f != null) {
      widget.tab.addFilter(f);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = widget.tab;
    final o = t.opened;
    final c = context.hds;
    final explorer = AppScope.of(context).explorer;
    final grid = DataGrid(
      key: ValueKey<PagedGridSource>(t.source),
      source: t.source,
      sort: t.sort,
      onSortRequested: t.toggleSort,
      hiddenColumns: t.hidden,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            SizedBox(
              width: 280,
              height: 26,
              child: TextField(
                controller: _search,
                onChanged: t.setSearch,
                style: const TextStyle(fontSize: 13),
                decoration: InputDecoration(
                  isDense: true,
                  hintText: 'Search all columns',
                  prefixIcon: const Icon(Icons.search, size: 16),
                  prefixIconConstraints: const BoxConstraints(minWidth: 28),
                  suffixIcon: _search.text.isEmpty
                      ? null
                      : IconButton(
                          tooltip: 'Clear search',
                          iconSize: 14,
                          icon: const Icon(Icons.close),
                          onPressed: () {
                            _search.clear();
                            t.setSearch('');
                          },
                        ),
                  contentPadding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  border: const OutlineInputBorder(),
                ),
              ),
            ),
            const ToolbarSeparator(),
            ToolbarButton(
              icon: Icons.filter_alt_outlined,
              label: t.filters.isEmpty ? 'Filter' : 'Filter (${t.filters.length})',
              tooltip: 'Add column filter',
              active: t.filters.isNotEmpty,
              onPressed: o.columns.isEmpty ? null : () => _addFilter(context),
            ),
            ToolbarButton(
              icon: Icons.analytics_outlined,
              label: 'Profile',
              tooltip: !o.canProfile
                  ? 'Column profiles are available for files and DuckDB tables'
                  : t.showProfile
                  ? 'Hide column profile'
                  : 'Profile columns',
              active: t.showProfile,
              onPressed: !o.canProfile ? null : (t.showProfile ? t.hideProfile : t.loadProfile),
            ),
            _ColumnsMenu(tab: t),
            ToolbarButton(
              icon: Icons.terminal,
              label: 'Query',
              tooltip: t.canQueryInConsole ? 'Query this file in a SQL console' : 'Database tables are browsed read-only here',
              onPressed: t.canQueryInConsole ? () => explorer.queryFile(o.path) : null,
            ),
            ExportMenuButton(
              formats: o.exportFormats,
              busy: t.exporting,
              onCancel: t.cancelExport,
              tooltip: t.isNarrowed ? 'Export matching rows' : 'Export rows',
              onSelected: (ExportFormatDto f) => runExport(context, baseName: _exportBase(t.title), format: f, attempt: t.export),
            ),
            ToolbarIconButton(icon: Icons.refresh, tooltip: 'Reload rows', onPressed: t.source.reset),
            if (t.profiling) ToolbarIconButton(icon: Icons.stop_circle_outlined, tooltip: 'Cancel', color: c.danger, onPressed: t.cancel),
            const Spacer(),
            StatusBadge(label: o.kindLabel, icon: Icons.insert_drive_file_outlined),
          ],
        ),
        if (t.filters.isNotEmpty) _FilterBar(tab: t),
        Expanded(
          child: t.showProfile
              ? ResizableSplit(
                  axis: Axis.vertical,
                  initialFirstExtent: 360,
                  first: grid,
                  second: _ProfilePanel(tab: t),
                )
              : grid,
        ),
        _InfoLine(
          parts: <String>[
            if (t.isNarrowed && t.matchingRows >= 0) '${_n(t.matchingRows)} of ${_n(o.rowCount)} rows match' else '${_n(o.rowCount)} rows',
            '${o.columns.length} columns${t.hidden.isEmpty ? '' : ' (${t.hidden.length} hidden)'}',
            formatBytes(o.sizeBytes),
            o.path,
          ],
        ),
      ],
    );
  }
}

String _exportBase(String title) {
  final dot = title.lastIndexOf('.');
  return dot > 0 ? title.substring(0, dot) : title;
}

class _FilterBar extends StatelessWidget {
  const _FilterBar({required this.tab});

  final DatasetTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Wrap(
        spacing: HdsSpace.sm,
        runSpacing: HdsSpace.xs,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: <Widget>[
          for (var i = 0; i < tab.filters.length; i++)
            InputChip(
              visualDensity: VisualDensity.compact,
              label: Text(describeFilter(tab.filters[i]), style: const TextStyle(fontSize: 12)),
              onDeleted: () => tab.removeFilterAt(i),
              deleteButtonTooltipMessage: 'Remove filter',
            ),
          TextButton(onPressed: tab.clearFilters, child: const Text('Clear filters')),
        ],
      ),
    );
  }
}

String _n(int v) {
  final s = v.toString();
  final b = StringBuffer();
  for (var i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 == 0 && s[i - 1] != '-') {
      b.write(',');
    }
    b.write(s[i]);
  }
  return b.toString();
}

class _InfoLine extends StatelessWidget {
  const _InfoLine({required this.parts, this.color});

  final List<String> parts;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: 24,
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
      alignment: Alignment.centerLeft,
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(top: BorderSide(color: c.border)),
      ),
      child: Text(
        parts.join('   ·   '),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(fontSize: 12, color: color ?? c.textMuted),
      ),
    );
  }
}

class _ColumnsMenu extends StatelessWidget {
  const _ColumnsMenu({required this.tab});

  final DatasetTab tab;

  @override
  Widget build(BuildContext context) {
    return MenuAnchor(
      menuChildren: <Widget>[
        MenuItemButton(
          onPressed: tab.hidden.isEmpty
              ? null
              : () {
                  for (final h in tab.hidden.toList()) {
                    tab.toggleColumn(h);
                  }
                },
          child: const Text('Show all columns'),
        ),
        const Divider(height: 1),
        ConstrainedBox(
          constraints: const BoxConstraints(maxHeight: 420, maxWidth: 360),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                for (final col in tab.opened.columns)
                  CheckboxMenuButton(
                    value: !tab.hidden.contains(col.name),
                    closeOnActivate: false,
                    onChanged: (_) => tab.toggleColumn(col.name),
                    child: Text('${col.name}  ·  ${col.dataType}', overflow: TextOverflow.ellipsis),
                  ),
              ],
            ),
          ),
        ),
      ],
      builder: (BuildContext context, MenuController m, _) => ToolbarIconButton(
        icon: Icons.view_column_outlined,
        tooltip: 'Show or hide columns',
        active: tab.hidden.isNotEmpty,
        onPressed: () => m.isOpen ? m.close() : m.open(),
      ),
    );
  }
}

class _ProfilePanel extends StatelessWidget {
  const _ProfilePanel({required this.tab});

  final DatasetTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    if (tab.profiling) {
      return LongOperationPanel(
        title: 'Profiling columns',
        stage: 'Computing counts, nulls, distinct values and ranges',
        startedAt: tab.profileStartedAt ?? DateTime.now(),
        onCancel: tab.cancel,
      );
    }
    if (tab.profileError != null) {
      return Center(
        child: Text(tab.profileError!, style: TextStyle(color: c.danger)),
      );
    }
    final p = tab.profile ?? const <ColumnProfileDto>[];
    const headers = <String>['Column', 'Type', 'Non-null', 'Null %', '≈ Distinct', 'Min', 'Max', 'Mean', 'Median'];
    const widths = <double>[200, 120, 100, 70, 90, 160, 160, 110, 110];
    Widget row(List<String> cells, {bool header = false}) => Container(
      height: HdsSize.rowHeight,
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          for (var i = 0; i < cells.length; i++)
            Container(
              width: widths[i],
              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
              alignment: Alignment.centerLeft,
              child: Text(
                cells[i],
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: header ? const TextStyle(fontWeight: FontWeight.w600, fontSize: 12) : context.mono.copyWith(fontSize: 12),
              ),
            ),
        ],
      ),
    );
    return ColoredBox(
      color: c.panel,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: SizedBox(
          width: widths.reduce((double a, double b) => a + b),
          child: Column(
            children: <Widget>[
              row(headers, header: true),
              Expanded(
                child: ListView.builder(
                  itemCount: p.length,
                  itemExtent: HdsSize.rowHeight,
                  itemBuilder: (BuildContext context, int i) {
                    final x = p[i];
                    return row(<String>[
                      x.name,
                      x.dataType,
                      _n(x.count),
                      x.nullPercentage.toStringAsFixed(1),
                      x.approxDistinct == null ? '' : _n(x.approxDistinct!),
                      x.min ?? '',
                      x.max ?? '',
                      x.mean ?? '',
                      x.median ?? '',
                    ]);
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// ---- spreadsheet ------------------------------------------------------------

class _SheetView extends StatelessWidget {
  const _SheetView({required this.tab});

  final SheetTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final first = tab.firstPage;
    final Widget body;
    if (tab.error != null) {
      body = Center(
        child: Text(tab.error!, style: TextStyle(color: c.danger)),
      );
    } else if (tab.source == null) {
      body = tab.loading ? const Center(child: CircularProgressIndicator()) : const SizedBox.shrink();
    } else {
      body = DataGrid(key: ValueKey<PagedGridSource>(tab.source!), source: tab.source!);
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            Checkbox(value: tab.firstRowIsHeader, onChanged: tab.loading ? null : (bool? v) => tab.setHeaderMode(v ?? true)),
            const Text('First row is header', style: TextStyle(fontSize: 13)),
            if (tab.loading) ...<Widget>[
              const SizedBox(width: HdsSpace.md),
              const SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2)),
            ],
            const Spacer(),
            Text('Read-only view', style: TextStyle(color: c.textMuted, fontSize: 12)),
          ],
        ),
        Expanded(child: body),
        if (first != null)
          _InfoLine(
            parts: <String>[
              '${_n(first.totalRows)} rows',
              '${first.totalColumns} columns',
              if (first.formulaTexts.isNotEmpty) '${first.formulaTexts.length} formulas on first page (cached values shown)',
              if (first.errorCells > 0) '${first.errorCells} error cells on first page',
              tab.filePath,
            ],
          ),
        Container(
          height: 30,
          decoration: BoxDecoration(
            color: c.panelAlt,
            border: Border(top: BorderSide(color: c.border)),
          ),
          child: ListView(
            scrollDirection: Axis.horizontal,
            children: <Widget>[
              for (final s in tab.workbook.sheets)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 3),
                  child: ChoiceChip(
                    label: Text(s, style: const TextStyle(fontSize: 12)),
                    visualDensity: VisualDensity.compact,
                    selected: s == tab.activeSheet,
                    onSelected: tab.loading ? null : (_) => tab.selectSheet(s),
                  ),
                ),
            ],
          ),
        ),
      ],
    );
  }
}

// ---- text -------------------------------------------------------------------

class _TextView extends StatelessWidget {
  const _TextView({required this.tab});

  final TextTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final style = context.mono.copyWith(fontSize: 12.5);
    final gutter = (tab.lines.length.toString().length * 8.0) + 16;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Expanded(
          child: tab.error != null && tab.lines.isEmpty
              ? Center(
                  child: Text(tab.error!, style: TextStyle(color: c.danger)),
                )
              : NotificationListener<ScrollNotification>(
                  onNotification: (ScrollNotification n) {
                    if (n.metrics.extentAfter < 600 && tab.hasMore && !tab.loading) {
                      tab.loadMore();
                    }
                    return false;
                  },
                  child: SelectionArea(
                    child: ListView.builder(
                      itemCount: tab.lines.length,
                      itemExtent: 18,
                      itemBuilder: (BuildContext context, int i) => Row(
                        children: <Widget>[
                          Container(
                            width: gutter,
                            padding: const EdgeInsets.only(right: HdsSpace.md),
                            alignment: Alignment.centerRight,
                            child: SelectionContainer.disabled(
                              child: Text('${i + 1}', style: style.copyWith(color: c.textMuted)),
                            ),
                          ),
                          Expanded(
                            child: Text(tab.lines[i], maxLines: 1, softWrap: false, overflow: TextOverflow.clip, style: style),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
        ),
        _InfoLine(
          parts: <String>[
            '${_n(tab.lines.length)} lines loaded${tab.hasMore ? ' (more available — scroll to load)' : ''}',
            formatBytes(tab.fileSize),
            if (tab.truncatedLines > 0) '${tab.truncatedLines} very long lines truncated for display',
            tab.filePath,
          ],
        ),
      ],
    );
  }
}

// ---- image / unsupported ----------------------------------------------------

class _ImageView extends StatelessWidget {
  const _ImageView({required this.tab});

  final ImageTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Expanded(
          child: InteractiveViewer(
            maxScale: 16,
            child: Center(
              child: Image.file(
                File(tab.filePath),
                filterQuality: FilterQuality.medium,
                errorBuilder: (BuildContext context, Object e, StackTrace? _) =>
                    Text('This image could not be decoded: $e', style: TextStyle(color: c.danger)),
              ),
            ),
          ),
        ),
        _InfoLine(parts: <String>['Scroll or pinch to zoom', tab.filePath]),
      ],
    );
  }
}

class _UnsupportedView extends StatelessWidget {
  const _UnsupportedView({required this.tab});

  final UnsupportedTab tab;

  @override
  Widget build(BuildContext context) {
    final d = tab.detection;
    return EmptyState(
      icon: Icons.insert_drive_file_outlined,
      title: '${d.kindLabel} · ${formatBytes(d.sizeBytes)}',
      message: d.note ?? 'This file type cannot be previewed yet.',
    );
  }
}

// ---- database file -----------------------------------------------------------

class _DatabaseView extends StatefulWidget {
  const _DatabaseView({required this.tab});

  final DatabaseTab tab;

  @override
  State<_DatabaseView> createState() => _DatabaseViewState();
}

class _DatabaseViewState extends State<_DatabaseView> {
  /// Seeded from the tab, so the box still shows the filter after switching tabs.
  late final TextEditingController _filter = TextEditingController(text: widget.tab.filter);

  @override
  void dispose() {
    _filter.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final tab = widget.tab;
    final c = context.hds;
    final explorer = AppScope.of(context).explorer;
    final Widget body;
    if (tab.loading) {
      body = const Center(child: CircularProgressIndicator());
    } else if (tab.error != null) {
      body = EmptyState(
        icon: Icons.error_outline,
        title: 'Could not read the database',
        message: tab.error,
        actions: <Widget>[OutlinedButton(onPressed: tab.load, child: const Text('Try again'))],
      );
    } else if (tab.objects.isEmpty) {
      body = const EmptyState(
        icon: Icons.storage_outlined,
        title: 'No tables or views',
        message: 'This database file contains no user tables or views.',
      );
    } else {
      final items = tab.visibleObjects;
      final showSchema = tab.objects.any((DbObjectDto o) => o.schema != tab.objects.first.schema);
      body = ListView.builder(
        itemCount: items.length,
        itemBuilder: (BuildContext context, int i) {
          final o = items[i];
          return ListTile(
            dense: true,
            leading: Icon(o.isView ? Icons.visibility_outlined : Icons.table_rows_outlined, size: HdsSize.iconSm),
            title: Text(showSchema ? '${o.schema}.${o.name}' : o.name),
            subtitle: Text(o.isView ? 'View' : 'Table', style: TextStyle(color: c.textMuted, fontSize: 12)),
            trailing: const Icon(Icons.chevron_right, size: HdsSize.iconSm),
            onTap: () => explorer.openDatabaseObject(tab, o),
          );
        },
      );
    }
    final tables = tab.objects.where((DbObjectDto o) => !o.isView).length;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            SizedBox(
              width: 280,
              height: 26,
              child: TextField(
                key: const ValueKey<String>('database-filter'),
                controller: _filter,
                onChanged: tab.setFilter,
                style: const TextStyle(fontSize: 13),
                decoration: const InputDecoration(
                  isDense: true,
                  hintText: 'Filter tables and views',
                  prefixIcon: Icon(Icons.search, size: 16),
                  prefixIconConstraints: BoxConstraints(minWidth: 28),
                  contentPadding: EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  border: OutlineInputBorder(),
                ),
              ),
            ),
            ToolbarIconButton(icon: Icons.refresh, tooltip: 'Reload', onPressed: tab.loading ? null : tab.load),
            const Spacer(),
            Text('${tab.kindLabel} · read-only', style: TextStyle(color: c.textMuted, fontSize: 12)),
          ],
        ),
        Expanded(child: body),
        _InfoLine(parts: <String>['$tables tables', '${tab.objects.length - tables} views', tab.filePath]),
      ],
    );
  }
}

// ---- SQL console ------------------------------------------------------------

class _SqlView extends StatelessWidget {
  const _SqlView({required this.tab});

  final SqlTab tab;

  Future<void> _save(BuildContext context) async {
    final scope = AppScope.of(context);
    final sql = tab.editor.text.trim();
    if (sql.isEmpty) {
      return;
    }
    final name = await showDialog<String>(context: context, builder: (_) => const _NameDialog());
    if (name == null || name.trim().isEmpty) {
      return;
    }
    try {
      await scope.engine.saveQuery(name.trim(), sql);
      scope.app.notify('Saved query "${name.trim()}" to the project.');
    } catch (e) {
      scope.app.notify(describeError(e), isError: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final scope = AppScope.of(context);
    final hasProject = scope.app.project != null;
    final isMac = Theme.of(context).platform == TargetPlatform.macOS;
    final r = tab.result;
    final Widget results;
    if (tab.running) {
      results = LongOperationPanel(
        title: 'Running query',
        stage: 'Executing in this console session',
        startedAt: tab.runStartedAt ?? DateTime.now(),
        onCancel: tab.cancel,
      );
    } else if (tab.error != null) {
      results = SingleChildScrollView(
        padding: const EdgeInsets.all(HdsSpace.lg),
        child: SelectableText(tab.error!, style: context.mono.copyWith(color: c.danger)),
      );
    } else if (r == null) {
      results = EmptyState(
        icon: Icons.play_arrow_outlined,
        title: 'No results yet',
        message: 'Run the script with ${isMac ? '⌘' : 'Ctrl'}+Enter. If text is selected, only the selection runs.',
      );
    } else if (r.cancelled) {
      results = const EmptyState(icon: Icons.stop_circle_outlined, title: 'Query cancelled');
    } else if (r.result.columns.isEmpty) {
      results = EmptyState(
        icon: Icons.check_circle_outline,
        title: 'Executed ${r.statementsExecuted} statement(s)',
        message: 'The last statement returned no rows.',
      );
    } else {
      results = DataGrid(key: ValueKey<PagedGridSource>(tab.resultSource!), source: tab.resultSource!);
    }

    final editor = CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.enter, control: true): tab.run,
        const SingleActivator(LogicalKeyboardKey.enter, meta: true): tab.run,
        const SingleActivator(LogicalKeyboardKey.escape): () {
          if (tab.running) {
            tab.cancel();
          }
        },
      },
      child: TextField(
        controller: tab.editor,
        expands: true,
        maxLines: null,
        autofocus: true,
        textAlignVertical: TextAlignVertical.top,
        keyboardType: TextInputType.multiline,
        style: context.mono.copyWith(fontSize: 13.5, height: 1.4),
        decoration: const InputDecoration(
          border: InputBorder.none,
          contentPadding: EdgeInsets.all(HdsSpace.md),
          hintText: '-- Write DuckDB SQL here',
        ),
      ),
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            ToolbarIconButton(
              icon: Icons.play_arrow,
              tooltip: 'Run (${isMac ? '⌘' : 'Ctrl'}+Enter)',
              color: c.success,
              onPressed: tab.running ? null : tab.run,
            ),
            ToolbarIconButton(icon: Icons.stop, tooltip: 'Cancel (Esc)', color: c.danger, onPressed: tab.running ? tab.cancel : null),
            const ToolbarSeparator(),
            ToolbarIconButton(
              icon: Icons.bookmark_add_outlined,
              tooltip: hasProject ? 'Save query to project' : 'Open or create a project to save queries',
              onPressed: hasProject ? () => _save(context) : null,
            ),
            ExportMenuButton(
              formats: const <ExportFormatDto>[ExportFormatDto.csv, ExportFormatDto.parquet, ExportFormatDto.jsonLines],
              enabled: tab.exportableSql != null,
              busy: tab.exporting,
              onCancel: tab.cancelExport,
              tooltip: tab.exportableSql != null
                  ? 'Export the full result (ignores the row limit)'
                  : 'Run a single query that returns rows to export',
              onSelected: (ExportFormatDto f) => runExport(context, baseName: 'query-result', format: f, attempt: tab.export),
            ),
            const ToolbarSeparator(),
            Text('Row limit', style: TextStyle(fontSize: 12, color: c.textMuted)),
            const SizedBox(width: HdsSpace.sm),
            DropdownButton<int>(
              value: tab.maxRows,
              isDense: true,
              underline: const SizedBox.shrink(),
              style: Theme.of(context).textTheme.bodySmall,
              items: const <int>[100, 1000, 10000, 100000].map((int v) => DropdownMenuItem<int>(value: v, child: Text(_n(v)))).toList(),
              onChanged: (int? v) => tab.setMaxRows(v ?? 10000),
            ),
            const Spacer(),
            Text('DuckDB · local files only', style: TextStyle(fontSize: 12, color: c.textMuted)),
          ],
        ),
        Expanded(
          child: ResizableSplit(
            axis: Axis.vertical,
            initialFirstExtent: 220,
            minFirst: 80,
            first: ColoredBox(color: c.canvas, child: editor),
            second: results,
          ),
        ),
        if (r != null && !tab.running && tab.error == null)
          _InfoLine(
            color: r.truncated ? c.warning : null,
            parts: <String>[
              if (r.truncated) 'Showing first ${_n(r.result.rows.length)} rows (row limit reached)' else '${_n(r.result.rows.length)} rows',
              '${r.statementsExecuted} statement(s)',
              '${r.elapsedMs} ms',
            ],
          ),
      ],
    );
  }
}

class _NameDialog extends StatefulWidget {
  const _NameDialog();

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  final TextEditingController _c = TextEditingController();

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Save query'),
    content: SizedBox(
      width: 360,
      child: TextField(
        controller: _c,
        autofocus: true,
        decoration: const InputDecoration(labelText: 'Name'),
        onSubmitted: (String v) => Navigator.pop(context, v),
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(onPressed: () => Navigator.pop(context, _c.text), child: const Text('Save')),
    ],
  );
}
