import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show askText, confirmAction;
import '../engine/engine.dart';
import '../explorer/export_flow.dart';
import 'sql_code_editor.dart';
import 'sql_studio_controller.dart';

/// SQL Studio: a multi-tab SQL editor against Local DuckDB or any open
/// connection, with per-statement results, plans, formatting, completion,
/// and the project's history and saved queries.
class SqlStudioPage extends StatefulWidget {
  const SqlStudioPage({super.key});

  @override
  State<SqlStudioPage> createState() => _SqlStudioPageState();
}

class _SqlStudioPageState extends State<SqlStudioPage> {
  bool _loaded = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!_loaded) {
      _loaded = true;
      unawaited(AppScope.of(context).sqlStudio.loadLibrary());
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = AppScope.of(context).sqlStudio;
    return ListenableBuilder(
      listenable: ctl,
      builder: (BuildContext context, _) => ResizableSplit(
        initialExtent: 260,
        minFirst: 180,
        minSecond: 360,
        first: _Library(ctl: ctl),
        second: _Editors(ctl: ctl),
      ),
    );
  }
}

// ---- editors -------------------------------------------------------------------

class _Editors extends StatelessWidget {
  const _Editors({required this.ctl});

  final SqlStudioController ctl;

  @override
  Widget build(BuildContext context) {
    final tab = ctl.active;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _TabStrip(ctl: ctl),
        Expanded(
          child: tab == null
              ? EmptyState(
                  icon: Icons.code,
                  title: 'No query open',
                  message:
                      'Write SQL against Local DuckDB (files on this computer) or an open connection. '
                      'Statements run one by one, each with its own result.',
                  actions: <Widget>[
                    FilledButton.icon(onPressed: () => ctl.newTab(), icon: const Icon(Icons.add), label: const Text('New query')),
                  ],
                )
              : _TabView(key: ValueKey<String>(tab.id), ctl: ctl, tab: tab),
        ),
      ],
    );
  }
}

/// Close a tab, asking first when it has unsaved text.
Future<void> closeSqlTab(BuildContext context, SqlStudioController ctl, SqlStudioTab t) async {
  if (t.dirty) {
    final ok = await confirmAction(
      context,
      title: 'Close "${t.title}"?',
      message: t.savedQueryId == null
          ? 'This query is not saved. Its text will be lost.'
          : 'Changes since the query was last saved will be lost.',
      confirm: 'Close',
    );
    if (!ok || !context.mounted) {
      return;
    }
  }
  await ctl.closeTab(t);
}

class _TabStrip extends StatelessWidget {
  const _TabStrip({required this.ctl});

  final SqlStudioController ctl;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      height: 34,
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Expanded(
            child: ListView(
              scrollDirection: Axis.horizontal,
              children: <Widget>[
                for (final t in ctl.tabs)
                  _TabChip(
                    tab: t,
                    active: identical(t, ctl.active),
                    onTap: () => ctl.activate(t),
                    onClose: () => closeSqlTab(context, ctl, t),
                  ),
              ],
            ),
          ),
          ToolbarIconButton(icon: Icons.add, tooltip: 'New query', onPressed: () => ctl.newTab()),
        ],
      ),
    );
  }
}

class _TabChip extends StatelessWidget {
  const _TabChip({required this.tab, required this.active, required this.onTap, required this.onClose});

  final SqlStudioTab tab;
  final bool active;
  final VoidCallback onTap;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return InkWell(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.only(left: HdsSpace.md, right: HdsSpace.xs),
        decoration: BoxDecoration(
          color: active ? c.canvas : null,
          border: Border(
            right: BorderSide(color: c.border),
            bottom: BorderSide(color: active ? c.accent : Colors.transparent, width: 2),
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(tab.target is LocalTarget ? Icons.memory : Icons.storage_outlined, size: 14, color: c.textMuted),
            const SizedBox(width: HdsSpace.xs),
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 180),
              child: Text(tab.title, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 12.5)),
            ),
            if (tab.dirty)
              Padding(
                padding: const EdgeInsets.only(left: HdsSpace.xs),
                child: Tooltip(
                  message: 'Unsaved changes',
                  child: Icon(Icons.circle, size: 7, color: c.textMuted),
                ),
              ),
            if (tab.running)
              const Padding(
                padding: EdgeInsets.only(left: HdsSpace.xs),
                child: SizedBox(width: 10, height: 10, child: CircularProgressIndicator(strokeWidth: 1.5)),
              ),
            IconButton(
              tooltip: 'Close',
              iconSize: 14,
              visualDensity: VisualDensity.compact,
              onPressed: onClose,
              icon: const Icon(Icons.close),
            ),
          ],
        ),
      ),
    );
  }
}

class _TabView extends StatefulWidget {
  const _TabView({super.key, required this.ctl, required this.tab});

  final SqlStudioController ctl;
  final SqlStudioTab tab;

  @override
  State<_TabView> createState() => _TabViewState();
}

class _TabViewState extends State<_TabView> {
  final GlobalKey<SqlCodeEditorState> _editorKey = GlobalKey<SqlCodeEditorState>();

  SqlStudioTab get tab => widget.tab;

  Future<void> _save() async {
    final ctl = widget.ctl;
    if (!ctl.hasProject) {
      ctl.app.notify('Open or create a project to save queries.', isError: true);
      return;
    }
    if (tab.editor.text.trim().isEmpty) {
      return;
    }
    if (tab.savedQueryId != null) {
      await ctl.saveChanges(tab);
      return;
    }
    await _saveAs();
  }

  Future<void> _saveAs() async {
    final ctl = widget.ctl;
    if (!ctl.hasProject || tab.editor.text.trim().isEmpty) {
      return;
    }
    final name = await askText(context, title: 'Save query', initial: tab.savedQueryId == null ? '' : tab.title, confirm: 'Save');
    if (name == null || name.trim().isEmpty || !mounted) {
      return;
    }
    await ctl.saveAs(tab, name);
  }

  Future<void> _export(ExportFormatDto f) => runExport(context, baseName: 'query-result', format: f, attempt: tab.export);

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final isMac = Theme.of(context).platform == TargetPlatform.macOS;
    final mod = isMac ? '⌘' : 'Ctrl';
    return ListenableBuilder(
      listenable: tab,
      builder: (BuildContext context, _) {
        final unavailable = tab.unavailableReason;
        final canRun = !tab.running && unavailable == null;
        final session = tab.session;
        final shortcuts = <ShortcutActivator, VoidCallback>{
          const SingleActivator(LogicalKeyboardKey.enter, control: true): () => unawaited(tab.run()),
          const SingleActivator(LogicalKeyboardKey.enter, meta: true): () => unawaited(tab.run()),
          const SingleActivator(LogicalKeyboardKey.enter, control: true, shift: true): () => unawaited(tab.run(RunScope.script)),
          const SingleActivator(LogicalKeyboardKey.enter, meta: true, shift: true): () => unawaited(tab.run(RunScope.script)),
          const SingleActivator(LogicalKeyboardKey.keyE, control: true): () => unawaited(tab.explain()),
          const SingleActivator(LogicalKeyboardKey.keyE, meta: true): () => unawaited(tab.explain()),
          const SingleActivator(LogicalKeyboardKey.keyF, control: true, shift: true): tab.format,
          const SingleActivator(LogicalKeyboardKey.keyF, meta: true, shift: true): tab.format,
          const SingleActivator(LogicalKeyboardKey.keyS, control: true): () => unawaited(_save()),
          const SingleActivator(LogicalKeyboardKey.keyS, meta: true): () => unawaited(_save()),
          const SingleActivator(LogicalKeyboardKey.escape): () => unawaited(tab.cancel()),
        };
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                final labels = box.maxWidth >= 860;
                return HdsToolbar(
                  children: <Widget>[
                    _TargetPicker(ctl: widget.ctl, tab: tab),
                    const ToolbarSeparator(),
                    ToolbarButton(
                      icon: Icons.play_arrow,
                      label: 'Run',
                      showLabel: labels,
                      primary: true,
                      tooltip: 'Run statement at cursor or selection ($mod+Enter)',
                      onPressed: canRun ? () => unawaited(tab.run()) : null,
                    ),
                    const SizedBox(width: HdsSpace.xs),
                    ToolbarButton(
                      icon: Icons.fast_forward,
                      label: 'Run all',
                      showLabel: labels,
                      color: c.success,
                      tooltip: 'Run all statements ($mod+Shift+Enter)',
                      onPressed: canRun ? () => unawaited(tab.run(RunScope.script)) : null,
                    ),
                    ToolbarButton(
                      icon: Icons.account_tree_outlined,
                      label: 'Explain',
                      showLabel: labels,
                      tooltip: 'Show plan (EXPLAIN, $mod+E). Nothing is executed.',
                      onPressed: canRun ? () => unawaited(tab.explain()) : null,
                    ),
                    ToolbarIconButton(
                      icon: Icons.stop,
                      tooltip: 'Cancel (Esc)',
                      color: c.danger,
                      onPressed: tab.running ? () => unawaited(tab.cancel()) : null,
                    ),
                    const ToolbarSeparator(),
                    ToolbarIconButton(icon: Icons.format_align_left, tooltip: 'Format ($mod+Shift+F)', onPressed: tab.format),
                    ToolbarIconButton(
                      icon: Icons.save_outlined,
                      tooltip: widget.ctl.hasProject
                          ? (tab.savedQueryId == null ? 'Save to project ($mod+S)' : 'Save changes ($mod+S)')
                          : 'Open or create a project to save queries',
                      onPressed: widget.ctl.hasProject ? () => unawaited(_save()) : null,
                    ),
                    if (tab.savedQueryId != null)
                      ToolbarIconButton(
                        icon: Icons.bookmark_add_outlined,
                        tooltip: 'Save as a new query',
                        onPressed: widget.ctl.hasProject ? () => unawaited(_saveAs()) : null,
                      ),
                    if (tab.target is LocalTarget)
                      ExportMenuButton(
                        formats: const <ExportFormatDto>[ExportFormatDto.csv, ExportFormatDto.parquet, ExportFormatDto.jsonLines],
                        enabled: tab.exportableSql != null,
                        busy: tab.exporting,
                        onCancel: tab.cancelExport,
                        tooltip: tab.exportableSql != null
                            ? 'Export the full result of this statement (ignores the row limit)'
                            : 'Run a query that returns rows to export it',
                        onSelected: (ExportFormatDto f) => unawaited(_export(f)),
                      )
                    else
                      const ToolbarIconButton(
                        icon: Icons.file_download_outlined,
                        tooltip: 'Export of connection results is planned',
                        onPressed: null,
                      ),
                    const ToolbarSeparator(),
                    Tooltip(
                      message: 'Most rows each result keeps',
                      child: DropdownButton<int>(
                        value: tab.maxRows,
                        isDense: true,
                        underline: const SizedBox.shrink(),
                        style: Theme.of(context).textTheme.bodySmall,
                        items: sqlRowLimits.map((int v) => DropdownMenuItem<int>(value: v, child: Text('${formatCount(v)} rows'))).toList(),
                        onChanged: (int? v) => tab.setMaxRows(v ?? 10000),
                      ),
                    ),
                    const SizedBox(width: HdsSpace.sm),
                    Expanded(
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.end,
                        children: <Widget>[
                          if (session != null || tab.target is LocalTarget)
                            Flexible(
                              child: Text(
                                session != null ? '${session.currentDatabase} · ${session.driver}' : 'DuckDB · local files only',
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 12, color: c.textMuted),
                              ),
                            ),
                          if (session?.readOnly ?? false) ...<Widget>[
                            const SizedBox(width: HdsSpace.sm),
                            _Badge(label: 'read-only', color: c.warning),
                          ],
                        ],
                      ),
                    ),
                  ],
                );
              },
            ),
            if (unavailable != null)
              Container(
                color: c.warning.withValues(alpha: 0.12),
                padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
                child: Row(
                  children: <Widget>[
                    Icon(Icons.link_off, size: 16, color: c.warning),
                    const SizedBox(width: HdsSpace.sm),
                    Expanded(child: Text(unavailable, style: const TextStyle(fontSize: 12.5))),
                    TextButton(onPressed: () => widget.ctl.app.setWorkspace(Workspace.connections), child: const Text('Open Connections')),
                  ],
                ),
              ),
            Expanded(
              child: ResizableSplit(
                axis: Axis.vertical,
                initialExtent: 240,
                minFirst: 80,
                minSecond: 120,
                first: CallbackShortcuts(
                  bindings: shortcuts,
                  child: ColoredBox(
                    color: c.canvas,
                    child: SqlCodeEditor(
                      key: _editorKey,
                      tab: tab,
                      hintText: tab.target is LocalTarget
                          ? "-- DuckDB SQL over local files, e.g. SELECT * FROM 'data.csv'"
                          : '-- SQL for ${tab.targetLabel}',
                    ),
                  ),
                ),
                second: _Results(tab: tab),
              ),
            ),
          ],
        );
      },
    );
  }
}

class _TargetPicker extends StatelessWidget {
  const _TargetPicker({required this.ctl, required this.tab});

  final SqlStudioController ctl;
  final SqlStudioTab tab;

  String _label(SqlTarget t) => switch (t) {
    LocalTarget() => 'Local DuckDB',
    ConnectionTarget(:final profileId) => ctl.connections.profile(profileId)?.name ?? 'Deleted connection',
  };

  @override
  Widget build(BuildContext context) {
    final targets = ctl.targets;
    final current = tab.target;
    final all = <SqlTarget>[...targets, if (!targets.contains(current)) current];
    return Tooltip(
      message: 'Where this tab runs. Open more connections in Connections.',
      child: SizedBox(
        width: 170,
        child: DropdownButton<SqlTarget>(
          key: const ValueKey<String>('sql-target'),
          value: current,
          isDense: true,
          isExpanded: true,
          underline: const SizedBox.shrink(),
          style: Theme.of(context).textTheme.bodySmall,
          items: <DropdownMenuItem<SqlTarget>>[
            for (final t in all)
              DropdownMenuItem<SqlTarget>(
                value: t,
                enabled: targets.contains(t),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Icon(t is LocalTarget ? Icons.memory : Icons.storage_outlined, size: 14),
                    const SizedBox(width: HdsSpace.xs),
                    Flexible(child: Text(targets.contains(t) ? _label(t) : '${_label(t)} (not open)', overflow: TextOverflow.ellipsis)),
                  ],
                ),
              ),
          ],
          onChanged: tab.running ? null : (SqlTarget? t) => t == null ? null : tab.setTarget(t),
        ),
      ),
    );
  }
}

class _Badge extends StatelessWidget {
  const _Badge({required this.label, required this.color});

  final String label;
  final Color color;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
    decoration: BoxDecoration(color: color.withValues(alpha: 0.14), borderRadius: BorderRadius.circular(HdsRadius.sm)),
    child: Text(label, style: TextStyle(fontSize: 11, color: color)),
  );
}

// ---- results -------------------------------------------------------------------

class _Results extends StatelessWidget {
  const _Results({required this.tab});

  final SqlStudioTab tab;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final isMac = Theme.of(context).platform == TargetPlatform.macOS;
    if (tab.runs.isEmpty) {
      return EmptyState(
        icon: Icons.play_arrow_outlined,
        title: 'No results yet',
        message:
            '${isMac ? '⌘' : 'Ctrl'}+Enter runs the statement at the cursor (or the selection); '
            '${isMac ? '⌘' : 'Ctrl'}+Shift+Enter runs them all. Each statement gets its own result.',
      );
    }
    final run = tab.currentRun!;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (tab.runs.length > 1)
          Container(
            height: 30,
            decoration: BoxDecoration(
              color: c.panel,
              border: Border(bottom: BorderSide(color: c.border)),
            ),
            child: ListView(
              scrollDirection: Axis.horizontal,
              children: <Widget>[
                for (var i = 0; i < tab.runs.length; i++)
                  _RunChip(index: i, run: tab.runs[i], active: i == tab.activeRun, onTap: () => tab.selectRun(i)),
              ],
            ),
          ),
        Expanded(
          child: _RunBody(tab: tab, run: run),
        ),
        _RunInfo(tab: tab, run: run),
      ],
    );
  }
}

IconData _statusIcon(StatementStatus s) => switch (s) {
  StatementStatus.pending => Icons.schedule,
  StatementStatus.running => Icons.sync,
  StatementStatus.ok => Icons.check_circle_outline,
  StatementStatus.error => Icons.error_outline,
  StatementStatus.cancelled => Icons.stop_circle_outlined,
  StatementStatus.skipped => Icons.remove_circle_outline,
};

class _RunChip extends StatelessWidget {
  const _RunChip({required this.index, required this.run, required this.active, required this.onTap});

  final int index;
  final StatementRun run;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = switch (run.status) {
      StatementStatus.ok => c.success,
      StatementStatus.error => c.danger,
      StatementStatus.cancelled => c.warning,
      _ => c.textMuted,
    };
    return Tooltip(
      message: run.sql,
      waitDuration: const Duration(milliseconds: 600),
      child: InkWell(
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
          decoration: BoxDecoration(
            color: active ? c.canvas : null,
            border: Border(
              right: BorderSide(color: c.border),
              bottom: BorderSide(color: active ? c.accent : Colors.transparent, width: 2),
            ),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(_statusIcon(run.status), size: 14, color: color),
              const SizedBox(width: HdsSpace.xs),
              Text('${index + 1}', style: TextStyle(fontSize: 12, color: c.textMuted)),
              const SizedBox(width: HdsSpace.xs),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 200),
                child: Text(run.title, overflow: TextOverflow.ellipsis, style: context.mono.copyWith(fontSize: 12)),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _RunBody extends StatelessWidget {
  const _RunBody({required this.tab, required this.run});

  final SqlStudioTab tab;
  final StatementRun run;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    switch (run.status) {
      case StatementStatus.running:
        return LongOperationPanel(
          title: run.isPlan ? 'Getting plan' : 'Running statement ${tab.runs.indexOf(run) + 1} of ${tab.runs.length}',
          stage: run.title,
          startedAt: tab.runStartedAt ?? DateTime.now(),
          onCancel: () => unawaited(tab.cancel()),
        );
      case StatementStatus.pending:
        return const EmptyState(icon: Icons.schedule, title: 'Waiting to run');
      case StatementStatus.skipped:
        return const EmptyState(
          icon: Icons.remove_circle_outline,
          title: 'Not run',
          message: 'An earlier statement failed or the run was cancelled.',
        );
      case StatementStatus.cancelled:
        return EmptyState(icon: Icons.stop_circle_outlined, title: 'Cancelled', message: run.error);
      case StatementStatus.error:
        return SingleChildScrollView(
          padding: const EdgeInsets.all(HdsSpace.lg),
          child: SelectableText(run.error ?? 'The statement failed.', style: context.mono.copyWith(color: c.danger)),
        );
      case StatementStatus.ok:
        final source = run.source;
        if (source == null) {
          final n = run.rowsAffected;
          return EmptyState(
            icon: Icons.check_circle_outline,
            title: n == null ? 'Statement executed' : '${formatCount(n)} ${n == 1 ? 'row' : 'rows'} affected',
            message: 'It returned no rows.',
          );
        }
        if (run.isPlan) {
          return _PlanView(run: run);
        }
        return DataGrid(key: ValueKey<PagedGridSource>(source), source: source);
    }
  }
}

/// A plan as text: engines return it as rows of one or more text columns.
class _PlanView extends StatelessWidget {
  const _PlanView({required this.run});

  final StatementRun run;

  @override
  Widget build(BuildContext context) {
    final rows = run.rows!;
    final text = rows.rows.map((List<String?> r) => r.map((String? v) => v ?? '').join('  ')).join('\n');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Plan',
          actions: <Widget>[
            ToolbarIconButton(
              icon: Icons.copy,
              tooltip: 'Copy plan',
              onPressed: () => unawaited(Clipboard.setData(ClipboardData(text: text))),
            ),
          ],
        ),
        Expanded(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(HdsSpace.md),
            child: SelectableText(text, style: context.mono.copyWith(fontSize: 12.5)),
          ),
        ),
      ],
    );
  }
}

class _RunInfo extends StatelessWidget {
  const _RunInfo({required this.tab, required this.run});

  final SqlStudioTab tab;
  final StatementRun run;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final parts = <String>[];
    if (run.status == StatementStatus.ok) {
      if (run.returnsRows) {
        final n = run.rows!.rows.length;
        parts.add(run.truncated ? 'First ${formatCount(n)} rows (row limit reached)' : '${formatCount(n)} ${n == 1 ? 'row' : 'rows'}');
      }
      parts.add('${run.elapsedMs} ms');
    }
    final done = tab.runs.where((StatementRun r) => r.status == StatementStatus.ok).length;
    if (tab.runs.length > 1) {
      parts.add('$done of ${tab.runs.length} statements succeeded');
    }
    if (parts.isEmpty) {
      return const SizedBox.shrink();
    }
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
        style: TextStyle(fontSize: 12, color: run.truncated ? c.warning : c.textMuted),
      ),
    );
  }
}

/// `12345` → `12,345`.
String formatCount(int v) {
  final s = v.abs().toString();
  final b = StringBuffer(v < 0 ? '-' : '');
  for (var i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 == 0) {
      b.write(',');
    }
    b.write(s[i]);
  }
  return b.toString();
}

// ---- library (saved queries and history) ---------------------------------------

class _Library extends StatefulWidget {
  const _Library({required this.ctl});

  final SqlStudioController ctl;

  @override
  State<_Library> createState() => _LibraryState();
}

class _LibraryState extends State<_Library> {
  bool _history = false;
  final TextEditingController _filter = TextEditingController();

  @override
  void initState() {
    super.initState();
    _filter.addListener(_refresh);
  }

  void _refresh() => setState(() {});

  @override
  void dispose() {
    _filter
      ..removeListener(_refresh)
      ..dispose();
    super.dispose();
  }

  Future<void> _rename(SavedQueryDto q) async {
    final name = await askText(context, title: 'Rename query', initial: q.name, confirm: 'Rename');
    if (name == null || name.trim().isEmpty || !mounted) {
      return;
    }
    await widget.ctl.renameSaved(q, name);
  }

  Future<void> _delete(SavedQueryDto q) async {
    final ok = await confirmAction(
      context,
      title: 'Delete "${q.name}"?',
      message: 'The saved query is removed from the project. Open tabs keep their text.',
    );
    if (!ok || !mounted) {
      return;
    }
    await widget.ctl.deleteSaved(q);
  }

  Future<void> _clearHistory() async {
    final ok = await confirmAction(
      context,
      title: 'Clear query history?',
      message: 'All ${widget.ctl.history.length} history entries of this project are deleted. Saved queries are kept.',
      confirm: 'Clear history',
    );
    if (!ok || !mounted) {
      return;
    }
    await widget.ctl.clearHistory();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = widget.ctl;
    final q = _filter.text.trim().toLowerCase();
    final Widget body;
    if (!ctl.hasProject) {
      body = const EmptyState(
        icon: Icons.folder_open_outlined,
        title: 'No project open',
        message: 'Query history and saved queries are kept in a project. Queries still run without one.',
      );
    } else if (ctl.libraryError != null) {
      body = Padding(
        padding: const EdgeInsets.all(HdsSpace.md),
        child: Text(ctl.libraryError!, style: TextStyle(color: c.danger)),
      );
    } else if (_history) {
      final items = ctl.history.where((HistoryEntryDto h) => q.isEmpty || h.sql.toLowerCase().contains(q)).toList();
      body = items.isEmpty
          ? EmptyState(icon: Icons.history, title: q.isEmpty ? 'No history yet' : 'No matches')
          : ListView.builder(
              itemCount: items.length,
              itemBuilder: (BuildContext context, int i) => _HistoryTile(ctl: ctl, entry: items[i]),
            );
    } else {
      final items = ctl.saved
          .where((SavedQueryDto s) => q.isEmpty || s.name.toLowerCase().contains(q) || s.sql.toLowerCase().contains(q))
          .toList();
      body = items.isEmpty
          ? EmptyState(
              icon: Icons.bookmark_border,
              title: q.isEmpty ? 'No saved queries' : 'No matches',
              message: q.isEmpty ? 'Save a query from its tab to keep it in the project.' : null,
            )
          : ListView.builder(
              itemCount: items.length,
              itemBuilder: (BuildContext context, int i) {
                final s = items[i];
                return ListTile(
                  dense: true,
                  leading: const Icon(Icons.bookmark_outline, size: 18),
                  title: Text(s.name, overflow: TextOverflow.ellipsis),
                  subtitle: Text(ctl.targetName(s.target), overflow: TextOverflow.ellipsis),
                  onTap: () => ctl.openSaved(s),
                  trailing: PopupMenuButton<String>(
                    tooltip: 'More',
                    iconSize: 18,
                    onSelected: (String a) => switch (a) {
                      'rename' => unawaited(_rename(s)),
                      'delete' => unawaited(_delete(s)),
                      _ => ctl.openSaved(s),
                    },
                    itemBuilder: (_) => const <PopupMenuEntry<String>>[
                      PopupMenuItem<String>(value: 'open', child: Text('Open')),
                      PopupMenuItem<String>(value: 'rename', child: Text('Rename…')),
                      PopupMenuItem<String>(value: 'delete', child: Text('Delete…')),
                    ],
                  ),
                );
              },
            );
    }
    return Material(
      color: c.panel,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(
            title: 'Query library',
            actions: <Widget>[
              if (_history)
                ToolbarIconButton(
                  icon: Icons.delete_sweep_outlined,
                  tooltip: 'Clear history…',
                  onPressed: ctl.hasProject && ctl.history.isNotEmpty ? () => unawaited(_clearHistory()) : null,
                ),
              ToolbarIconButton(
                icon: Icons.refresh,
                tooltip: 'Refresh',
                onPressed: ctl.hasProject ? () => unawaited(ctl.loadLibrary()) : null,
              ),
            ],
          ),
          HdsViewTabs(
            labels: const <String>['Saved', 'History'],
            counts: <int?>[if (ctl.hasProject) ctl.saved.length else null, null],
            selected: _history ? 1 : 0,
            onChanged: (int i) => setState(() => _history = i == 1),
          ),
          Padding(
            padding: const EdgeInsets.all(HdsSpace.sm),
            child: TextField(
              controller: _filter,
              style: const TextStyle(fontSize: HdsType.body),
              decoration: const InputDecoration(
                isDense: true,
                prefixIcon: Icon(Icons.search, size: 16),
                prefixIconConstraints: BoxConstraints(minWidth: 30, minHeight: 28),
                contentPadding: EdgeInsets.symmetric(horizontal: 8, vertical: 7),
                hintText: 'Filter saved queries and history',
              ),
            ),
          ),
          Expanded(child: body),
        ],
      ),
    );
  }
}

class _HistoryTile extends StatelessWidget {
  const _HistoryTile({required this.ctl, required this.entry});

  final SqlStudioController ctl;
  final HistoryEntryDto entry;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final (IconData icon, Color color) = switch (entry.status) {
      'ok' => (Icons.check_circle_outline, c.success),
      'cancelled' => (Icons.stop_circle_outlined, c.warning),
      _ => (Icons.error_outline, c.danger),
    };
    final firstLine = entry.sql.trim().split('\n').first;
    final when = entry.startedAt.length >= 19 ? entry.startedAt.substring(0, 19).replaceFirst('T', ' ') : entry.startedAt;
    final rows = entry.rowCount == null ? '' : ' · ${formatCount(entry.rowCount!.toInt())} rows';
    return Tooltip(
      message: entry.error == null ? entry.sql : '${entry.sql}\n\n${entry.error}',
      waitDuration: const Duration(milliseconds: 700),
      child: ListTile(
        dense: true,
        leading: Icon(icon, size: 16, color: color),
        title: Text(firstLine, maxLines: 1, overflow: TextOverflow.ellipsis, style: context.mono.copyWith(fontSize: 12)),
        subtitle: Text(
          '${ctl.targetName(entry.target)} · $when UTC · ${entry.durationMs} ms$rows',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 11),
        ),
        onTap: () => ctl.openHistory(entry),
      ),
    );
  }
}
