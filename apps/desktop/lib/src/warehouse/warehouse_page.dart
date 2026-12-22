import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../source_control/source_control_dialogs.dart' show askFields;
import '../updates/update_dialog.dart' show formatBytes;
import 'warehouse_controller.dart';
import 'warehouse_dialogs.dart';

String _ident(String s) => '"${s.replaceAll('"', '""')}"';

/// Warehouse workspace: local DuckDB warehouses with managed and external
/// tables, loads, SCD2, a SQL console, backups and storage usage.
class WarehousePage extends StatefulWidget {
  const WarehousePage({super.key});

  @override
  State<WarehousePage> createState() => _WarehousePageState();
}

class _WarehousePageState extends State<WarehousePage> {
  WarehouseController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).warehouse;
    if (!identical(ctl, _ctl)) {
      _ctl = ctl;
      unawaited(ctl.ensureLoaded());
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = AppScope.of(context).warehouse;
    return ListenableBuilder(
      listenable: ctl,
      builder: (BuildContext context, _) {
        final c = context.hds;
        if (!ctl.listLoaded) {
          return Material(
            color: c.canvas,
            child: Center(
              child: ctl.loading ? const HdsSpinner(size: 28) : OutlinedButton(onPressed: ctl.refreshList, child: const Text('Try Again')),
            ),
          );
        }
        if (ctl.warehouses.isEmpty) {
          return Material(
            color: c.canvas,
            child: EmptyState(
              icon: Icons.warehouse_outlined,
              title: 'No warehouses yet',
              message:
                  'A warehouse is a DuckDB database on this computer for curated tables: load files and query results '
                  'into it, keep history with SCD2, query Parquet files in place, and back it up. Nothing leaves this computer.',
              actions: <Widget>[
                FilledButton(
                  key: const ValueKey<String>('wh-new'),
                  onPressed: ctl.busy == null ? () => _newWarehouse(context, ctl) : null,
                  child: const Text('New Warehouse'),
                ),
              ],
            ),
          );
        }
        return _Workspace(controller: ctl);
      },
    );
  }
}

Future<void> _newWarehouse(BuildContext context, WarehouseController ctl) async {
  final v = await askFields(
    context,
    title: 'New warehouse',
    confirm: 'Create',
    fields: const <String>['Name'],
    message: 'Letters, digits, "-" and "_". It is stored in the app\'s data folder on this computer.',
  );
  if (v != null && v[0].trim().isNotEmpty) {
    await ctl.create(v[0]);
  }
}

Future<void> _newSchema(BuildContext context, WarehouseController ctl) async {
  final v = await askFields(context, title: 'New schema', confirm: 'Create', fields: const <String>['Name']);
  if (v != null && v[0].trim().isNotEmpty) {
    await ctl.createSchema(v[0]);
  }
}

Future<void> _newTable(BuildContext context, WarehouseController ctl, {required bool view}) async {
  final schema = ctl.selected?.$1 ?? 'main';
  final v = await askFields(
    context,
    title: view ? 'New view' : 'New table from a query',
    confirm: 'Create',
    fields: const <String>['Schema', 'Name', 'Query'],
    initial: <String>[schema, '', ''],
    message: view ? 'A view stores the query, not its rows.' : 'The table is created with the query\'s columns and filled with its rows.',
  );
  if (v == null || v[1].trim().isEmpty || v[2].trim().isEmpty) {
    return;
  }
  if (view) {
    await ctl.createView(v[0].trim(), v[1], v[2]);
  } else {
    await ctl.createTable(v[0].trim(), v[1], v[2]);
  }
}

Future<void> _load(BuildContext context, WarehouseController ctl) async {
  final sel = ctl.selectedObject;
  final req = await showLoadDialog(context, schemas: ctl.schemas, schema: sel?.schema, table: sel?.kind == 'table' ? sel?.name : null);
  if (req != null) {
    await ctl.load(req);
  }
}

Future<void> _scd2(BuildContext context, WarehouseController ctl) async {
  final sel = ctl.selectedObject;
  final req = await showScd2Dialog(context, schemas: ctl.schemas, schema: sel?.schema, table: sel?.kind == 'table' ? sel?.name : null);
  if (req != null) {
    await ctl.scd2(req);
  }
}

Future<void> _external(BuildContext context, WarehouseController ctl) async {
  final r = await showExternalDialog(context, schemas: ctl.schemas, schema: ctl.selected?.$1);
  if (r != null) {
    await ctl.registerExternal(r.schema, r.name, location: r.location, format: r.format, hivePartitioning: r.hive);
  }
}

Future<void> _drop(BuildContext context, WarehouseController ctl, WarehouseObjectDto o) async {
  final what = switch (o.kind) {
    'external' => 'external table',
    'view' => 'view',
    _ => 'table',
  };
  final ok = await confirmAction(
    context,
    title: 'Drop $what ${o.schema}.${o.name}?',
    message: switch (o.kind) {
      'external' => 'Only the definition is removed. The files at ${o.location ?? 'its location'} are not touched.',
      'view' => 'The view\'s query is removed. Its tables keep their rows.',
      _ => 'The table and all its rows are deleted from the warehouse. Take a backup first if you may need them.',
    },
    confirm: 'Drop',
  );
  if (ok) {
    await ctl.dropObject(o.schema, o.name);
  }
}

Future<void> _retire(BuildContext context, WarehouseController ctl) async {
  final name = ctl.current;
  if (name == null) {
    return;
  }
  final ok = await confirmAction(
    context,
    title: 'Remove warehouse "$name"?',
    message:
        'It is closed and its folder, with its backups, is moved to "warehouses/.deleted" in the app\'s data folder. '
        'Nothing is erased; move the folder back to restore it.',
    confirm: 'Remove',
  );
  if (ok) {
    await ctl.retire();
  }
}

class _Workspace extends StatelessWidget {
  const _Workspace({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final idle = ctl.busy == null;
    final open = ctl.current != null;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          HdsToolbar(
            children: <Widget>[
              const Icon(Icons.warehouse_outlined, size: 16),
              const SizedBox(width: HdsSpace.sm),
              DropdownButton<String>(
                key: const ValueKey<String>('wh-select'),
                value: ctl.current,
                isDense: true,
                underline: const SizedBox.shrink(),
                items: <DropdownMenuItem<String>>[
                  for (final w in ctl.warehouses) DropdownMenuItem<String>(value: w.name, child: Text(w.name)),
                ],
                onChanged: idle
                    ? (String? v) {
                        if (v != null) {
                          unawaited(ctl.open(v));
                        }
                      }
                    : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-new'),
                icon: Icons.add,
                tooltip: 'New warehouse',
                onPressed: idle ? () => _newWarehouse(context, ctl) : null,
              ),
              const ToolbarSeparator(),
              TextButton.icon(
                key: const ValueKey<String>('wh-load'),
                onPressed: idle && open ? () => _load(context, ctl) : null,
                icon: const Icon(Icons.download_outlined, size: 16),
                label: const Text('Load Data'),
              ),
              TextButton.icon(
                key: const ValueKey<String>('wh-scd2'),
                onPressed: idle && open ? () => _scd2(context, ctl) : null,
                icon: const Icon(Icons.history_toggle_off, size: 16),
                label: const Text('SCD2'),
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-external'),
                icon: Icons.link,
                tooltip: 'Register external files',
                onPressed: idle && open ? () => _external(context, ctl) : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-new-table'),
                icon: Icons.table_chart_outlined,
                tooltip: 'New table from a query',
                onPressed: idle && open ? () => _newTable(context, ctl, view: false) : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-new-view'),
                icon: Icons.visibility_outlined,
                tooltip: 'New view',
                onPressed: idle && open ? () => _newTable(context, ctl, view: true) : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-new-schema'),
                icon: Icons.create_new_folder_outlined,
                tooltip: 'New schema',
                onPressed: idle && open ? () => _newSchema(context, ctl) : null,
              ),
              const ToolbarSeparator(),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-backup'),
                icon: Icons.backup_outlined,
                tooltip: 'Back up now',
                onPressed: idle && open ? ctl.backup : null,
              ),
              ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: idle ? ctl.refreshList : null),
              ToolbarIconButton(
                key: const ValueKey<String>('wh-retire'),
                icon: Icons.delete_outline,
                tooltip: 'Remove warehouse',
                onPressed: idle && open ? () => _retire(context, ctl) : null,
              ),
              const Spacer(),
              if (ctl.busy != null) ...<Widget>[
                Text(ctl.busy!, style: TextStyle(color: c.textMuted)),
                const SizedBox(width: HdsSpace.sm),
                TextButton(key: const ValueKey<String>('wh-cancel'), onPressed: ctl.cancel, child: const Text('Cancel')),
              ],
            ],
          ),
          if (ctl.busy != null || ctl.loading) const HdsActivityBar() else const SizedBox(height: 2),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
                axis: Axis.horizontal,
                initialExtent: box.maxWidth < 900 ? 240 : 300,
                minFirst: 200,
                minSecond: 360,
                first: Material(
                  color: c.panel,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      border: Border(right: BorderSide(color: c.border)),
                    ),
                    child: _ObjectTree(controller: ctl),
                  ),
                ),
                second: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    _Tabs(controller: ctl),
                    Expanded(
                      child: switch (ctl.tab) {
                        WarehouseTab.data => _DataTab(controller: ctl),
                        WarehouseTab.sql => _SqlTab(controller: ctl),
                        WarehouseTab.loads => _LoadsTab(controller: ctl),
                        WarehouseTab.backups => _BackupsTab(controller: ctl),
                        WarehouseTab.storage => _StorageTab(controller: ctl),
                      },
                    ),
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

// ---- object tree --------------------------------------------------------------------------

IconData _kindIcon(String kind) => switch (kind) {
  'external' => Icons.link,
  'view' => Icons.visibility_outlined,
  _ => Icons.table_chart_outlined,
};

String _rowsLabel(int? n) => n == null ? '' : (n == 1 ? '1 row' : '$n rows');

class _ObjectTree extends StatelessWidget {
  const _ObjectTree({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    if (ctl.schemas.isEmpty) {
      return const SizedBox.shrink();
    }
    return ListView(
      children: <Widget>[
        for (final schema in ctl.schemas) ...<Widget>[
          Container(
            color: c.panelAlt,
            padding: const EdgeInsets.fromLTRB(HdsSpace.md, HdsSpace.xs, HdsSpace.xs, HdsSpace.xs),
            child: Row(
              children: <Widget>[
                Icon(Icons.folder_outlined, size: 16, color: c.textMuted),
                const SizedBox(width: HdsSpace.sm),
                Expanded(
                  child: Text(schema, style: const TextStyle(fontWeight: FontWeight.w600)),
                ),
                if (schema != 'main' && !ctl.objects.any((WarehouseObjectDto o) => o.schema == schema))
                  ToolbarIconButton(
                    key: ValueKey<String>('wh-drop-schema-$schema'),
                    icon: Icons.close,
                    tooltip: 'Drop empty schema',
                    onPressed: ctl.busy == null ? () => ctl.dropSchema(schema) : null,
                  ),
              ],
            ),
          ),
          for (final o in ctl.objects.where((WarehouseObjectDto o) => o.schema == schema)) _ObjectRow(controller: ctl, object: o),
          if (!ctl.objects.any((WarehouseObjectDto o) => o.schema == schema))
            Padding(
              padding: const EdgeInsets.fromLTRB(HdsSpace.xl, HdsSpace.xs, HdsSpace.md, HdsSpace.sm),
              child: Text('Empty', style: TextStyle(color: c.textSubtle)),
            ),
        ],
      ],
    );
  }
}

class _ObjectRow extends StatelessWidget {
  const _ObjectRow({required this.controller, required this.object});

  final WarehouseController controller;
  final WarehouseObjectDto object;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final o = object;
    final selected = controller.selected == (o.schema, o.name);
    return Material(
      color: selected ? c.selection : Colors.transparent,
      child: InkWell(
        key: ValueKey<String>('wh-object-${o.schema}.${o.name}'),
        onTap: () => controller.select(o.schema, o.name),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(HdsSpace.xl, HdsSpace.xs, HdsSpace.xs, HdsSpace.xs),
          child: Row(
            children: <Widget>[
              Icon(_kindIcon(o.kind), size: 16, color: o.kind == 'external' ? c.info : c.textMuted),
              const SizedBox(width: HdsSpace.sm),
              Expanded(child: Text(o.name, overflow: TextOverflow.ellipsis)),
              if (o.estimatedRows != null)
                Text(
                  _rowsLabel(o.estimatedRows),
                  style: TextStyle(color: c.textSubtle, fontSize: HdsType.small),
                ),
              ToolbarIconButton(
                key: ValueKey<String>('wh-drop-${o.schema}.${o.name}'),
                icon: Icons.delete_outline,
                tooltip: 'Drop',
                onPressed: controller.busy == null ? () => _drop(context, controller, o) : null,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// ---- tabs ---------------------------------------------------------------------------------

class _Tabs extends StatelessWidget {
  const _Tabs({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    String label(WarehouseTab t) => switch (t) {
      WarehouseTab.data => 'Data',
      WarehouseTab.sql => 'SQL',
      WarehouseTab.loads => 'Load History',
      WarehouseTab.backups => 'Backups',
      WarehouseTab.storage => 'Storage',
    };
    return Container(
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xs, vertical: HdsSpace.xs),
      child: Wrap(
        spacing: HdsSpace.xxs,
        children: <Widget>[
          for (final t in WarehouseTab.values)
            TextButton(
              key: ValueKey<String>('wh-tab-${t.name}'),
              style: TextButton.styleFrom(
                backgroundColor: ctl.tab == t ? c.accentSoft : null,
                foregroundColor: ctl.tab == t ? c.accent : c.textMuted,
                padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
                minimumSize: const Size(0, 28),
              ),
              onPressed: () => ctl.setTab(t),
              child: Text(label(t)),
            ),
        ],
      ),
    );
  }
}

/// A grid over rows already in memory (at most the preview or SQL row limit).
class _RowsGrid extends StatefulWidget {
  const _RowsGrid({required this.rows});

  final RowSetDto rows;

  @override
  State<_RowsGrid> createState() => _RowsGridState();
}

class _RowsGridState extends State<_RowsGrid> {
  PagedGridSource? _source;
  RowSetDto? _for;

  PagedGridSource _sourceFor(RowSetDto rs) {
    if (!identical(rs, _for) || _source == null) {
      _source?.dispose();
      final rows = rs.rows;
      _for = rs;
      _source = PagedGridSource(
        columns: <GridColumn>[for (final col in rs.columns) GridColumn(name: col.name, dataType: col.dataType)],
        rowCount: rows.length,
        loader: (int offset, int limit) async => GridPage(
          offset: offset,
          rows: rows.sublist(offset.clamp(0, rows.length), (offset + limit).clamp(0, rows.length)),
          totalRows: rows.length,
        ),
      );
    }
    return _source!;
  }

  @override
  void dispose() {
    _source?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => DataGrid(source: _sourceFor(widget.rows));
}

class _DataTab extends StatelessWidget {
  const _DataTab({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final o = ctl.selectedObject;
    if (o == null) {
      return EmptyState(
        icon: Icons.table_chart_outlined,
        title: ctl.objects.isEmpty ? 'This warehouse is empty' : 'Select a table or view',
        message: ctl.objects.isEmpty
            ? 'Load a file or a query result, register external Parquet files, or create a table from a query.'
            : 'Its columns and first rows appear here.',
        actions: ctl.objects.isEmpty
            ? <Widget>[
                FilledButton(onPressed: ctl.busy == null ? () => _load(context, ctl) : null, child: const Text('Load Data')),
                OutlinedButton(onPressed: ctl.busy == null ? () => _external(context, ctl) : null, child: const Text('Register Files')),
              ]
            : const <Widget>[],
      );
    }
    final p = ctl.preview;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(HdsSpace.md, HdsSpace.sm, HdsSpace.sm, 0),
          child: Row(
            children: <Widget>[
              Icon(_kindIcon(o.kind), size: 18, color: c.textMuted),
              const SizedBox(width: HdsSpace.sm),
              // Object names keep their case: DuckDB matches them case-insensitively but stores them as written.
              Expanded(
                child: Text(
                  '${o.schema}.${o.name}',
                  style: const TextStyle(fontSize: HdsType.title, fontWeight: FontWeight.w600),
                ),
              ),
              StatusBadge(
                key: const ValueKey<String>('wh-kind'),
                label: switch (o.kind) {
                  'external' => 'External ${o.format ?? ''}'.trim(),
                  'view' => 'View',
                  _ => 'Table',
                },
                tone: o.kind == 'external' ? HdsTone.info : HdsTone.neutral,
              ),
              const SizedBox(width: HdsSpace.sm),
              TextButton(
                key: const ValueKey<String>('wh-query-object'),
                onPressed: () {
                  ctl.setSql('SELECT * FROM ${_ident(o.schema)}.${_ident(o.name)} LIMIT 100');
                  ctl.setTab(WarehouseTab.sql);
                },
                child: const Text('Query'),
              ),
            ],
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
          child: Wrap(
            spacing: HdsSpace.sm,
            runSpacing: HdsSpace.xxs,
            children: <Widget>[
              if (o.location != null) Text('Reads ${o.location}', style: TextStyle(color: c.textMuted)),
              for (final col in ctl.columns)
                Text(
                  '${col.name} ${col.dataType.toLowerCase()}',
                  style: context.mono.copyWith(color: c.textMuted, fontSize: HdsType.small),
                ),
            ],
          ),
        ),
        const Divider(height: 1),
        Expanded(
          child: ctl.previewError != null
              ? EmptyState(icon: Icons.error_outline, title: 'Could not read rows', message: ctl.previewError)
              : p == null
              ? const HdsLoadingView()
              : _RowsGrid(rows: p.result),
        ),
        if (p != null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
            child: Text(
              p.truncated ? 'First ${WarehouseController.previewLimit} rows' : '${p.result.rows.length} row(s)',
              key: const ValueKey<String>('wh-preview-count'),
              style: TextStyle(color: c.textMuted),
            ),
          ),
      ],
    );
  }
}

class _SqlTab extends StatefulWidget {
  const _SqlTab({required this.controller});

  final WarehouseController controller;

  @override
  State<_SqlTab> createState() => _SqlTabState();
}

class _SqlTabState extends State<_SqlTab> {
  late final TextEditingController _text = TextEditingController(text: widget.controller.sql);

  @override
  void didUpdateWidget(_SqlTab old) {
    super.didUpdateWidget(old);
    if (_text.text != widget.controller.sql) {
      _text.text = widget.controller.sql;
    }
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = widget.controller;
    final r = ctl.sqlResult;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.all(HdsSpace.sm),
          child: TextField(
            key: const ValueKey<String>('wh-sql'),
            controller: _text,
            minLines: 4,
            maxLines: 10,
            style: context.mono,
            decoration: const InputDecoration(hintText: 'SELECT … FROM main.orders', isDense: true),
            onChanged: ctl.setSql,
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
          child: Row(
            children: <Widget>[
              FilledButton.icon(
                key: const ValueKey<String>('wh-run'),
                onPressed: ctl.sqlRunning ? null : ctl.runSql,
                icon: const Icon(Icons.play_arrow, size: 16),
                label: const Text('Run'),
              ),
              const SizedBox(width: HdsSpace.sm),
              if (ctl.sqlRunning) OutlinedButton(onPressed: ctl.cancel, child: const Text('Cancel')),
              const Spacer(),
              if (r != null)
                Text(
                  r.truncated
                      ? 'First ${WarehouseController.sqlRowLimit} rows · ${r.elapsedMs} ms'
                      : '${r.result.rows.length} row(s) · ${r.elapsedMs} ms',
                  key: const ValueKey<String>('wh-sql-count'),
                  style: TextStyle(color: c.textMuted),
                ),
            ],
          ),
        ),
        const SizedBox(height: HdsSpace.sm),
        const Divider(height: 1),
        Expanded(
          child: ctl.sqlError != null
              ? Padding(
                  padding: const EdgeInsets.all(HdsSpace.md),
                  child: SelectableText(
                    ctl.sqlError!,
                    key: const ValueKey<String>('wh-sql-error'),
                    style: TextStyle(color: c.danger),
                  ),
                )
              : r == null || r.result.columns.isEmpty
              ? Center(
                  child: Text(r == null ? 'Run a query against this warehouse.' : 'Done.', style: TextStyle(color: c.textMuted)),
                )
              : _RowsGrid(rows: r.result),
        ),
      ],
    );
  }
}

class _LoadsTab extends StatelessWidget {
  const _LoadsTab({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final h = controller.history;
    if (h.isEmpty) {
      return const EmptyState(icon: Icons.history, title: 'No loads yet', message: 'Every load and SCD2 run is recorded here.');
    }
    return ListView.separated(
      itemCount: h.length,
      separatorBuilder: (_, _) => const Divider(height: 1),
      itemBuilder: (BuildContext context, int i) {
        final l = h[i];
        return Padding(
          key: ValueKey<String>('wh-history-${l.id}'),
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.sm),
          child: Row(
            children: <Widget>[
              SizedBox(
                width: 96,
                child: StatusBadge(label: l.operation, tone: HdsTone.neutral),
              ),
              const SizedBox(width: HdsSpace.sm),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(l.target.replaceAll('"', '')),
                    Text(
                      '${l.source} · +${l.rowsInserted} · ~${l.rowsUpdated} · −${l.rowsDeleted}'
                      '${l.watermark == null ? '' : ' · ${l.operation == 'scd2' ? 'as of' : 'watermark'} ${l.watermark}'}',
                      style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                    ),
                  ],
                ),
              ),
              Text(
                '${l.at.split('.').first} · ${l.elapsedMs} ms',
                style: TextStyle(color: c.textSubtle, fontSize: HdsType.small),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _BackupsTab extends StatelessWidget {
  const _BackupsTab({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final idle = ctl.busy == null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Backups',
          actions: <Widget>[
            FilledButton.icon(
              key: const ValueKey<String>('wh-backup-now'),
              onPressed: idle ? ctl.backup : null,
              icon: const Icon(Icons.backup_outlined, size: 16),
              label: const Text('Back Up Now'),
            ),
          ],
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
          child: Text(
            'A backup is a complete copy of the warehouse file. Restoring one first backs up the current state, so it can be undone.',
            style: TextStyle(color: c.textMuted),
          ),
        ),
        const Divider(height: 1),
        Expanded(
          child: ctl.backups.isEmpty
              ? const EmptyState(icon: Icons.backup_outlined, title: 'No backups', message: 'Back up before large loads or schema changes.')
              : ListView.separated(
                  itemCount: ctl.backups.length,
                  separatorBuilder: (_, _) => const Divider(height: 1),
                  itemBuilder: (BuildContext context, int i) {
                    final b = ctl.backups[i];
                    return Padding(
                      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
                      child: Row(
                        children: <Widget>[
                          Icon(b.beforeRestore ? Icons.restore : Icons.inventory_2_outlined, size: 18, color: c.textMuted),
                          const SizedBox(width: HdsSpace.sm),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: <Widget>[
                                Text(b.createdAt),
                                Text(
                                  '${b.id} · ${formatBytes(b.sizeBytes)}${b.beforeRestore ? ' · taken before a restore' : ''}',
                                  style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                                ),
                              ],
                            ),
                          ),
                          TextButton(
                            key: ValueKey<String>('wh-restore-${b.id}'),
                            onPressed: idle
                                ? () async {
                                    final ok = await confirmAction(
                                      context,
                                      title: 'Restore the backup of ${b.createdAt}?',
                                      message:
                                          'The warehouse goes back to that state. Its current state is backed up first, '
                                          'so you can return to it from this list.',
                                      confirm: 'Restore',
                                    );
                                    if (ok) {
                                      await ctl.restore(b.id);
                                    }
                                  }
                                : null,
                            child: const Text('Restore'),
                          ),
                          ToolbarIconButton(
                            key: ValueKey<String>('wh-delete-backup-${b.id}'),
                            icon: Icons.delete_outline,
                            tooltip: 'Delete backup',
                            onPressed: idle
                                ? () async {
                                    final ok = await confirmAction(
                                      context,
                                      title: 'Delete the backup of ${b.createdAt}?',
                                      message: 'The file ${b.id} is deleted permanently.',
                                      confirm: 'Delete',
                                    );
                                    if (ok) {
                                      await ctl.deleteBackup(b.id);
                                    }
                                  }
                                : null,
                          ),
                        ],
                      ),
                    );
                  },
                ),
        ),
      ],
    );
  }
}

class _StorageTab extends StatelessWidget {
  const _StorageTab({required this.controller});

  final WarehouseController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final u = controller.usage;
    if (u == null) {
      return const HdsLoadingView();
    }
    Widget tile(String label, String value, {Key? key}) => Container(
      key: key,
      width: 180,
      padding: const EdgeInsets.all(HdsSpace.md),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border.all(color: c.border),
        borderRadius: BorderRadius.circular(HdsRadius.md),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Text(
            label,
            style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
          ),
          const SizedBox(height: HdsSpace.xs),
          Text(
            value,
            style: const TextStyle(fontSize: HdsType.headline, fontWeight: FontWeight.w600),
          ),
        ],
      ),
    );
    final total = u.blockSize * (u.usedBlocks + u.freeBlocks);
    return ListView(
      padding: const EdgeInsets.all(HdsSpace.md),
      children: <Widget>[
        Wrap(
          spacing: HdsSpace.md,
          runSpacing: HdsSpace.md,
          children: <Widget>[
            tile('Database file', formatBytes(u.databaseBytes), key: const ValueKey<String>('wh-usage-db')),
            tile('Write-ahead log', formatBytes(u.walBytes)),
            tile('Backups (${u.backupCount})', formatBytes(u.backupBytes), key: const ValueKey<String>('wh-usage-backups')),
            tile('Free space in file', total == 0 ? '0 B' : formatBytes(u.blockSize * u.freeBlocks)),
          ],
        ),
        const SizedBox(height: HdsSpace.lg),
        Text(
          'Tables',
          style: TextStyle(color: c.textMuted, fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: HdsSpace.xs),
        if (u.tables.isEmpty) Text('No managed tables.', style: TextStyle(color: c.textMuted)),
        for (final t in u.tables)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: HdsSpace.xxs),
            child: Row(
              children: <Widget>[
                Expanded(child: Text('${t.schema}.${t.name}')),
                SizedBox(
                  width: 120,
                  child: Text(
                    _rowsLabel(t.estimatedRows),
                    textAlign: TextAlign.right,
                    style: TextStyle(color: c.textMuted),
                  ),
                ),
                SizedBox(width: 100, child: Text('≈ ${formatBytes(t.approxBytes)}', textAlign: TextAlign.right)),
              ],
            ),
          ),
        const SizedBox(height: HdsSpace.sm),
        Text(
          'Table sizes count the storage blocks each table uses and are approximate. Deleted rows leave free space in the file, '
          'which later loads reuse.',
          style: TextStyle(color: c.textSubtle, fontSize: HdsType.small),
        ),
      ],
    );
  }
}
