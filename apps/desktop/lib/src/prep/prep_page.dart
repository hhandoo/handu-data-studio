import 'dart:async';
import 'dart:convert';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../explorer/export_flow.dart';
import '../shell/actions.dart';
import 'prep_controller.dart';
import 'recipe_doc.dart';
import 'source_pickers.dart';
import 'step_editor.dart';

/// Data Preparation workspace: the project's recipes, or the open recipe's
/// steps, the selected step's parameters and a preview of its output.
class PrepPage extends StatefulWidget {
  const PrepPage({super.key});

  @override
  State<PrepPage> createState() => _PrepPageState();
}

class _PrepPageState extends State<PrepPage> {
  PrepController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).prep;
    if (!identical(ctl, _ctl)) {
      _ctl = ctl;
      if (!ctl.listLoaded && !ctl.loadingList) {
        unawaited(ctl.refresh());
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.prep]),
      builder: (BuildContext context, _) {
        final ctl = scope.prep;
        if (scope.app.project == null) {
          final a = AppActions(context);
          return Material(
            color: context.hds.canvas,
            child: EmptyState(
              icon: Icons.auto_fix_high_outlined,
              title: 'Recipes are kept in a project',
              message: 'Create or open a project to clean, reshape and combine data files with step-by-step recipes.',
              actions: <Widget>[
                FilledButton(onPressed: a.newProject, child: const Text('New Project')),
                OutlinedButton(onPressed: a.openProject, child: const Text('Open Project')),
              ],
            ),
          );
        }
        if (ctl.recipe == null) {
          return _RecipeList(controller: ctl);
        }
        return _RecipeEditor(key: ValueKey<String>('recipe-${ctl.recipe!.id}'), controller: ctl);
      },
    );
  }
}

Future<void> newRecipeFlow(BuildContext context, PrepController ctl) async {
  final r = await showDialog<(String, String)>(context: context, builder: (BuildContext ctx) => const _NewRecipeDialog());
  if (r != null) {
    await ctl.create(r.$1, r.$2);
  }
}

Future<void> _importRecipe(BuildContext context, PrepController ctl) async {
  final path = await AppScope.of(context).dialogs.openLocation(label: 'Recipe', extensions: const <String>['json']);
  if (path != null) {
    await ctl.importFile(path);
  }
}

class _NewRecipeDialog extends StatefulWidget {
  const _NewRecipeDialog();

  @override
  State<_NewRecipeDialog> createState() => _NewRecipeDialogState();
}

class _NewRecipeDialogState extends State<_NewRecipeDialog> {
  final TextEditingController _name = TextEditingController();
  Map<String, Object?>? _source;
  String? _sourceJson;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _choose(Future<String?> chosen) async {
    final json = await chosen;
    if (!mounted || json == null) {
      return;
    }
    final source = jsonDecode(json) as Map<String, Object?>;
    setState(() {
      _sourceJson = json;
      _source = source;
      if (_name.text.trim().isEmpty) {
        _name.text = 'Prepare ${source['name']}';
      }
    });
  }

  void _create() => Navigator.pop(context, (_name.text.trim(), _sourceJson!));

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final source = _source;
    final ok = source != null && _name.text.trim().isNotEmpty;
    return AlertDialog(
      title: const Text('New recipe'),
      content: SizedBox(
        width: 500,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'A recipe reads a data file (CSV, TSV, Parquet, JSON, JSON Lines, or a sheet of an Excel or OpenDocument workbook) '
              'or a table of a connected database, and never changes it.',
              style: context.text.bodySmall?.copyWith(color: c.textMuted),
            ),
            const SizedBox(height: HdsSpace.md),
            Row(
              children: <Widget>[
                if (source != null) ...<Widget>[Icon(sourceIcon(source), size: 16, color: c.textMuted), const SizedBox(width: HdsSpace.xs)],
                Expanded(
                  child: Text(
                    source == null ? 'No source chosen' : describeSource(context, source),
                    key: const ValueKey<String>('new-recipe-path'),
                    overflow: TextOverflow.ellipsis,
                    style: source == null ? TextStyle(color: c.textMuted) : context.mono,
                  ),
                ),
              ],
            ),
            const SizedBox(height: HdsSpace.sm),
            Row(
              children: <Widget>[
                OutlinedButton.icon(
                  key: const ValueKey<String>('new-recipe-choose'),
                  onPressed: () => _choose(chooseFileSource(context)),
                  icon: const Icon(Icons.attach_file, size: 16),
                  label: const Text('Choose file…'),
                ),
                const SizedBox(width: HdsSpace.sm),
                OutlinedButton.icon(
                  key: const ValueKey<String>('new-recipe-table'),
                  onPressed: () => _choose(chooseTableSource(context)),
                  icon: const Icon(Icons.table_chart_outlined, size: 16),
                  label: const Text('Database table…'),
                ),
              ],
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('new-recipe-name'),
              controller: _name,
              decoration: const InputDecoration(labelText: 'Name'),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) {
                if (ok) {
                  _create();
                }
              },
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(key: const ValueKey<String>('new-recipe-create'), onPressed: ok ? _create : null, child: const Text('Create')),
      ],
    );
  }
}

class _RecipeList extends StatelessWidget {
  const _RecipeList({required this.controller});

  final PrepController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(
            title: 'Data Preparation',
            actions: <Widget>[
              ToolbarIconButton(icon: Icons.add, tooltip: 'New recipe', onPressed: ctl.busy ? null : () => newRecipeFlow(context, ctl)),
              ToolbarIconButton(
                icon: Icons.file_download_outlined,
                tooltip: 'Import recipe file',
                onPressed: ctl.busy ? null : () => _importRecipe(context, ctl),
              ),
              ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: ctl.loadingList ? null : ctl.refresh),
            ],
          ),
          if (ctl.loadingList || ctl.busy) const HdsActivityBar(),
          Expanded(
            child: ctl.recipes.isEmpty
                ? EmptyState(
                    icon: Icons.auto_fix_high_outlined,
                    title: ctl.listLoaded ? 'No recipes yet' : 'Loading recipes',
                    message:
                        'A recipe is a list of steps (filter, clean, reshape, join) applied to a data file. '
                        'Preview any step, then write the result to a new file.',
                    actions: <Widget>[
                      FilledButton(
                        key: const ValueKey<String>('new-recipe'),
                        onPressed: ctl.busy ? null : () => newRecipeFlow(context, ctl),
                        child: const Text('New Recipe'),
                      ),
                      OutlinedButton(onPressed: ctl.busy ? null : () => _importRecipe(context, ctl), child: const Text('Import File')),
                    ],
                  )
                : ListView(
                    children: <Widget>[
                      for (final r in ctl.recipes)
                        ListTile(
                          key: ValueKey<String>('recipe-${r.id}'),
                          leading: Icon(
                            r.error == null ? Icons.auto_fix_high_outlined : Icons.error_outline,
                            color: r.error == null ? null : c.danger,
                          ),
                          title: Text(r.name),
                          subtitle: Text(
                            r.error ?? '${r.input} · ${r.steps} step${r.steps == 1 ? '' : 's'} · ${describeTime(r.modified)}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          onTap: r.error == null && !ctl.busy ? () => ctl.open(r.id) : null,
                          trailing: IconButton(
                            tooltip: 'Delete recipe',
                            icon: const Icon(Icons.delete_outline, size: 18),
                            onPressed: ctl.busy
                                ? null
                                : () async {
                                    final ok = await confirmAction(
                                      context,
                                      title: 'Delete "${r.name}"?',
                                      message:
                                          'The recipe is removed from the project. A copy is kept in the project history folder. '
                                          'Data files are not touched.',
                                    );
                                    if (ok) {
                                      await ctl.delete(r.id);
                                    }
                                  },
                          ),
                        ),
                    ],
                  ),
          ),
        ],
      ),
    );
  }
}

class _RecipeEditor extends StatefulWidget {
  const _RecipeEditor({super.key, required this.controller});

  final PrepController controller;

  @override
  State<_RecipeEditor> createState() => _RecipeEditorState();
}

class _RecipeEditorState extends State<_RecipeEditor> {
  final FocusNode _listFocus = FocusNode(debugLabel: 'prep-steps');
  bool _showSchema = false;

  PrepController get _ctl => widget.controller;

  @override
  void dispose() {
    _listFocus.dispose();
    super.dispose();
  }

  Future<void> _rename() async {
    final r = _ctl.recipe;
    if (r == null) {
      return;
    }
    final text = TextEditingController(text: r.name);
    final name = await showDialog<String>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: const Text('Rename recipe'),
        content: SizedBox(
          width: 380,
          child: TextField(
            controller: text,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Name'),
            onSubmitted: (String v) => Navigator.pop(ctx, v),
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, text.text), child: const Text('Rename')),
        ],
      ),
    );
    text.dispose();
    if (name != null) {
      _ctl.rename(name);
    }
  }

  Future<void> _showSql() async {
    final sql = await _ctl.sql();
    if (sql == null || !mounted) {
      return;
    }
    final scope = AppScope.of(context);
    final r = _ctl.recipe!;
    final upto = _ctl.selected < 0 ? 'the source' : 'step ${_ctl.selected + 1}';
    await showDialog<void>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: Text('Query up to $upto'),
        content: SizedBox(
          width: 680,
          height: 420,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Text(
                'Previews add a row limit to this query; a full run writes all of its rows.',
                style: ctx.text.bodySmall?.copyWith(color: ctx.hds.textMuted),
              ),
              const SizedBox(height: HdsSpace.sm),
              Expanded(
                child: Container(
                  decoration: BoxDecoration(
                    border: Border.all(color: ctx.hds.border),
                    borderRadius: BorderRadius.circular(HdsRadius.md),
                  ),
                  child: SingleChildScrollView(
                    padding: const EdgeInsets.all(HdsSpace.md),
                    child: SelectableText(sql, key: const ValueKey<String>('prep-sql-text'), style: ctx.mono),
                  ),
                ),
              ),
            ],
          ),
        ),
        actions: <Widget>[
          TextButton(
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: sql));
              scope.app.notify('Query copied');
            },
            child: const Text('Copy'),
          ),
          TextButton(
            onPressed: () {
              Navigator.pop(ctx);
              scope.sqlStudio.newTab(sql: sql, title: r.name);
              scope.app.setWorkspace(Workspace.sqlStudio);
            },
            child: const Text('Open in SQL Studio'),
          ),
          FilledButton(onPressed: () => Navigator.pop(ctx), child: const Text('Close')),
        ],
      ),
    );
  }

  Future<void> _run(ExportFormatDto format) async {
    final r = _ctl.recipe;
    if (r == null) {
      return;
    }
    await runExport(
      context,
      baseName: r.name.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_'),
      format: format,
      attempt: (String dest, ExportFormatDto f, {required bool overwrite, required bool neutraliseFormulas}) =>
          _ctl.runToFile(dest, f, overwrite: overwrite, neutraliseFormulas: neutraliseFormulas),
    );
  }

  Future<void> _export() async {
    final r = _ctl.recipe;
    if (r == null) {
      return;
    }
    final path = await AppScope.of(context).dialogs
        .saveLocation(suggestedName: '${r.name}.hdr.json', label: 'Recipe', extensions: const <String>['json']);
    if (path != null) {
      await _ctl.exportFile(path);
    }
  }

  Future<void> _delete() async {
    final r = _ctl.recipe;
    if (r == null) {
      return;
    }
    final ok = await confirmAction(
      context,
      title: 'Delete "${r.name}"?',
      message: 'The recipe is removed from the project. A copy is kept in the project history folder. Data files are not touched.',
    );
    if (ok) {
      await _ctl.delete(r.id);
    }
  }

  void _removeSelected() {
    if (_ctl.selected >= 0) {
      _ctl.removeStep(_ctl.selected);
    }
  }

  Map<ShortcutActivator, VoidCallback> get _shortcuts => <ShortcutActivator, VoidCallback>{
    const SingleActivator(LogicalKeyboardKey.keyZ, control: true): _ctl.undo,
    const SingleActivator(LogicalKeyboardKey.keyZ, meta: true): _ctl.undo,
    const SingleActivator(LogicalKeyboardKey.keyZ, control: true, shift: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyZ, meta: true, shift: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyY, control: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyS, control: true): () => unawaited(_ctl.flush()),
    const SingleActivator(LogicalKeyboardKey.keyS, meta: true): () => unawaited(_ctl.flush()),
    const SingleActivator(LogicalKeyboardKey.delete): _removeSelected,
    const SingleActivator(LogicalKeyboardKey.arrowUp): () => _ctl.select(_ctl.selected - 1),
    const SingleActivator(LogicalKeyboardKey.arrowDown): () => _ctl.select(_ctl.selected + 1),
  };

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final r = _ctl.recipe!;
    final sel = _ctl.selected;
    final app = AppScope.of(context).app;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _toolbar(context, r),
          if (_ctl.busy || _ctl.running || _ctl.readingSources) const HdsActivityBar(),
          Expanded(
            child: ResizableSplit(
              axis: Axis.horizontal,
              initialExtent: app.layout.prepStepsWidth,
              onExtentChanged: (double w) => app.updateLayout(app.layout.copyWith(prepStepsWidth: w)),
              minFirst: 240,
              minSecond: 420,
              first: CallbackShortcuts(
                bindings: _shortcuts,
                child: Focus(
                  focusNode: _listFocus,
                  child: Listener(
                    onPointerDown: (_) => _listFocus.requestFocus(),
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: c.panel,
                        border: Border(right: BorderSide(color: c.border)),
                      ),
                      child: _StepList(controller: _ctl),
                    ),
                  ),
                ),
              ),
              second: ResizableSplit(
                axis: Axis.vertical,
                initialExtent: 300,
                minFirst: 120,
                minSecond: 160,
                first: sel < 0
                    ? SourcePanel(controller: _ctl)
                    : StepEditor(key: ValueKey<Object?>('editor-${r.steps[sel]['id']}'), controller: _ctl, index: sel),
                second: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border(top: BorderSide(color: c.border)),
                  ),
                  child: _previewPane(context, r),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _toolbar(BuildContext context, RecipeDoc r) {
    final c = context.hds;
    final scope = AppScope.of(context);
    final ctl = _ctl;
    final busy = ctl.busy || ctl.running;
    final status = ctl.saveError != null
        ? 'Not saved'
        : ctl.saving
        ? 'Saving…'
        : ctl.dirty
        ? 'Edited'
        : 'Saved';
    return HdsToolbar(
      children: <Widget>[
        ToolbarIconButton(icon: Icons.arrow_back, tooltip: 'All recipes', onPressed: busy ? null : ctl.close),
        const SizedBox(width: HdsSpace.sm),
        ConstrainedBox(
          // A fixed cap, not Flexible: a Flexible next to the Spacer below
          // would take half of the free space.
          constraints: const BoxConstraints(maxWidth: 360),
          child: InkWell(
            onTap: busy ? null : _rename,
            child: Tooltip(
              message: 'Rename',
              child: Text(r.name, overflow: TextOverflow.ellipsis, style: context.text.titleSmall),
            ),
          ),
        ),
        const SizedBox(width: HdsSpace.sm),
        Text(
          status,
          key: const ValueKey<String>('recipe-status'),
          style: context.text.bodySmall?.copyWith(color: ctl.saveError != null ? c.danger : c.textMuted),
        ),
        const ToolbarSeparator(),
        ToolbarIconButton(icon: Icons.undo, tooltip: 'Undo', onPressed: ctl.canUndo && !busy ? ctl.undo : null),
        ToolbarIconButton(icon: Icons.redo, tooltip: 'Redo', onPressed: ctl.canRedo && !busy ? ctl.redo : null),
        const ToolbarSeparator(),
        AddStepButton(controller: ctl, enabled: !busy),
        const Spacer(),
        if (ctl.previewLoading || ctl.counting || ctl.running || ctl.readingSources || (ctl.analyzing && ctl.readsTables))
          TextButton.icon(
            key: const ValueKey<String>('prep-stop'),
            onPressed: ctl.stop,
            icon: Icon(Icons.stop_circle_outlined, size: 16, color: c.danger),
            label: Text(ctl.running ? 'Stop run' : 'Stop'),
          ),
        ToolbarIconButton(icon: Icons.refresh, tooltip: 'Read the data again', onPressed: busy ? null : ctl.reload),
        if (ctl.readsTables)
          ToolbarIconButton(
            key: const ValueKey<String>('prep-reload-sources'),
            icon: Icons.sync,
            tooltip: 'Read database tables again',
            onPressed: busy || ctl.readingSources ? null : ctl.reloadSources,
          ),
        ToolbarIconButton(icon: Icons.code, tooltip: 'Show the query', onPressed: busy ? null : _showSql),
        PopupMenuButton<ExportFormatDto>(
          key: const ValueKey<String>('prep-run'),
          tooltip: 'Run the recipe and write every row to a file',
          enabled: !busy && ctl.firstError == null,
          onSelected: _run,
          itemBuilder: (_) => <PopupMenuEntry<ExportFormatDto>>[
            for (final f in ExportFormatDto.values) PopupMenuItem<ExportFormatDto>(value: f, child: Text('Run to ${f.label} file…')),
            const PopupMenuDivider(),
            CheckedPopupMenuItem<ExportFormatDto>(
              key: const Key('export.neutraliseFormulas'),
              checked: scope.app.layout.neutraliseCsvFormulas,
              onTap: () => setNeutraliseCsvFormulas(scope.app, !scope.app.layout.neutraliseCsvFormulas),
              child: const Tooltip(message: neutraliseFormulasHint, child: Text(neutraliseFormulasLabel)),
            ),
          ],
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(Icons.play_arrow, size: 18, color: !busy && ctl.firstError == null ? c.accent : c.textMuted),
                const SizedBox(width: HdsSpace.xs),
                Text('Run', style: TextStyle(color: !busy && ctl.firstError == null ? c.accent : c.textMuted)),
              ],
            ),
          ),
        ),
        PopupMenuButton<String>(
          tooltip: 'More',
          icon: const Icon(Icons.more_horiz, size: HdsSize.iconMd),
          onSelected: (String v) => switch (v) {
            'rename' => _rename(),
            'export' => _export(),
            'delete' => _delete(),
            _ => null,
          },
          itemBuilder: (_) => const <PopupMenuEntry<String>>[
            PopupMenuItem<String>(value: 'rename', child: Text('Rename…')),
            PopupMenuItem<String>(value: 'export', child: Text('Export recipe file…')),
            PopupMenuItem<String>(value: 'delete', child: Text('Delete recipe…')),
          ],
        ),
      ],
    );
  }

  Widget _previewPane(BuildContext context, RecipeDoc r) {
    final c = context.hds;
    final ctl = _ctl;
    final sel = ctl.selected;
    final title = sel < 0 ? 'Source' : 'After step ${sel + 1}: ${specFor(r.steps[sel]['op'] as String?)?.label ?? r.steps[sel]['op']}';
    final out = ctl.preview;
    final shown = ctl.previewSource?.rowCount;
    final columns = ctl.stateOf(sel)?.columns ?? const <PrepColumnDto>[];
    final String rows;
    if (shown == null) {
      rows = '';
    } else if (out != null && out.truncated) {
      rows = 'first ${_thousands(shown)} rows';
    } else {
      rows = '${_thousands(shown)} row${shown == 1 ? '' : 's'}';
    }
    final Widget body;
    if (ctl.previewError != null) {
      body = Center(
        child: Padding(
          padding: const EdgeInsets.all(HdsSpace.lg),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(Icons.error_outline, size: HdsSize.iconMd, color: c.danger),
              const SizedBox(width: HdsSpace.sm),
              Flexible(child: SelectableText(ctl.previewError!, key: const ValueKey<String>('preview-error'))),
            ],
          ),
        ),
      );
    } else if (_showSchema) {
      body = SchemaList(columns: columns);
    } else if (ctl.previewSource != null) {
      body = DataGrid(key: ValueKey<PagedGridSource>(ctl.previewSource!), source: ctl.previewSource!);
    } else {
      body = const HdsLoadingView();
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Container(
          height: 34,
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
          color: c.panel,
          child: Row(
            children: <Widget>[
              Expanded(
                child: Row(
                  children: <Widget>[
                    Flexible(
                      child: Text(title, overflow: TextOverflow.ellipsis, style: context.text.labelLarge),
                    ),
                    const SizedBox(width: HdsSpace.md),
                    Flexible(
                      child: Text(
                        ctl.previewError != null
                            ? ''
                            : <String>[if (rows.isNotEmpty) rows, '${columns.length} column${columns.length == 1 ? '' : 's'}'].join(' · '),
                        key: const ValueKey<String>('preview-summary'),
                        overflow: TextOverflow.ellipsis,
                        style: context.text.bodySmall?.copyWith(color: c.textMuted),
                      ),
                    ),
                    if (ctl.previewLoading || ctl.analyzing) ...<Widget>[
                      const SizedBox(width: HdsSpace.md),
                      const HdsSpinner(size: 12, strokeWidth: 2, semanticsLabel: null),
                    ],
                  ],
                ),
              ),
              if (ctl.rowCount != null)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  child: Text(
                    '${_thousands(ctl.rowCount!)} rows in all',
                    key: const ValueKey<String>('row-count'),
                    style: context.text.bodySmall,
                  ),
                )
              else
                TextButton(
                  key: const ValueKey<String>('count-rows'),
                  onPressed: ctl.counting || ctl.previewError != null ? null : ctl.countRows,
                  child: Text(ctl.counting ? 'Counting…' : 'Count rows'),
                ),
              PopupMenuButton<int>(
                key: const ValueKey<String>('preview-limit'),
                tooltip: 'Rows to preview',
                initialValue: ctl.previewLimit,
                onSelected: (int n) => unawaited(ctl.setPreviewLimit(n)),
                itemBuilder: (_) => <PopupMenuEntry<int>>[
                  for (final n in prepPreviewLimits) PopupMenuItem<int>(value: n, child: Text('Preview ${_thousands(n)} rows')),
                ],
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text('Limit ${_thousands(ctl.previewLimit)}', style: context.text.bodySmall),
                      const Icon(Icons.arrow_drop_down, size: 16),
                    ],
                  ),
                ),
              ),
              ToolbarIconButton(
                icon: Icons.table_rows_outlined,
                tooltip: 'Rows',
                active: !_showSchema,
                onPressed: () => setState(() => _showSchema = false),
              ),
              ToolbarIconButton(
                icon: Icons.view_column_outlined,
                tooltip: 'Columns and types',
                active: _showSchema,
                onPressed: () => setState(() => _showSchema = true),
              ),
            ],
          ),
        ),
        Expanded(child: body),
      ],
    );
  }
}

String _thousands(int n) {
  final s = n.toString();
  final out = StringBuffer();
  for (var i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 == 0) {
      out.write(',');
    }
    out.write(s[i]);
  }
  return out.toString();
}

/// "Add step": every step kind, grouped; planned kinds are shown disabled.
class AddStepButton extends StatelessWidget {
  const AddStepButton({super.key, required this.controller, this.enabled = true});

  final PrepController controller;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final groups = <String>[];
    for (final s in stepSpecs) {
      if (!groups.contains(s.group)) {
        groups.add(s.group);
      }
    }
    return PopupMenuButton<String>(
      key: const ValueKey<String>('add-step'),
      tooltip: 'Add a step after the selected one',
      enabled: enabled,
      constraints: const BoxConstraints(minWidth: 260, maxWidth: 340),
      onSelected: controller.addStep,
      itemBuilder: (BuildContext context) => <PopupMenuEntry<String>>[
        for (final g in groups) ...<PopupMenuEntry<String>>[
          PopupMenuItem<String>(
            enabled: false,
            height: 26,
            child: Text(g.toUpperCase(), style: context.text.labelSmall?.copyWith(color: c.textMuted, letterSpacing: 0.6)),
          ),
          for (final s in stepSpecs.where((StepSpec s) => s.group == g))
            PopupMenuItem<String>(
              key: ValueKey<String>('add-step-${s.op}'),
              value: s.op,
              height: 34,
              child: Row(
                children: <Widget>[
                  Icon(s.icon, size: HdsSize.iconSm),
                  const SizedBox(width: HdsSpace.sm),
                  Flexible(child: Text(s.label, overflow: TextOverflow.ellipsis)),
                ],
              ),
            ),
        ],
        const PopupMenuDivider(),
        for (final p in plannedSteps)
          PopupMenuItem<String>(
            enabled: false,
            height: 30,
            child: Row(
              children: <Widget>[
                const Icon(Icons.schedule, size: HdsSize.iconSm),
                const SizedBox(width: HdsSpace.sm),
                Flexible(child: Text('${p.$1} (planned)', overflow: TextOverflow.ellipsis)),
              ],
            ),
          ),
      ],
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(Icons.add, size: 18, color: enabled ? c.accent : c.textMuted),
            const SizedBox(width: HdsSpace.xs),
            Text('Add step', style: TextStyle(color: enabled ? c.accent : c.textMuted)),
          ],
        ),
      ),
    );
  }
}

class _StepList extends StatelessWidget {
  const _StepList({required this.controller});

  final PrepController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final r = ctl.recipe!;
    return ListView(
      padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
      children: <Widget>[
        _StepTile(
          key: const ValueKey<String>('step-source'),
          icon: sourceIcon(r.input),
          title: r.input['name'] as String? ?? 'Source',
          subtitle: describeSource(context, r.input),
          selected: ctl.selected == -1,
          state: ctl.stateOf(-1),
          onTap: () => ctl.select(-1),
        ),
        for (final (i, s) in r.steps.indexed)
          _StepTile(
            key: ValueKey<String>('step-${s['id']}'),
            number: i + 1,
            icon: specFor(s['op'] as String?)?.icon ?? Icons.help_outline,
            title: specFor(s['op'] as String?)?.label ?? '${s['op']}',
            subtitle: describeStep(s, r),
            selected: ctl.selected == i,
            enabled: s['enabled'] != false,
            state: ctl.stateOf(i),
            onTap: () => ctl.select(i),
            onToggle: () => ctl.toggleStep(i),
            menu: (String v) => switch (v) {
              'up' => ctl.moveStep(i, -1),
              'down' => ctl.moveStep(i, 1),
              'duplicate' => ctl.duplicateStep(i),
              'delete' => ctl.removeStep(i),
              _ => null,
            },
            canUp: i > 0,
            canDown: i < r.steps.length - 1,
          ),
        Padding(
          padding: const EdgeInsets.all(HdsSpace.md),
          child: Align(
            alignment: Alignment.centerLeft,
            child: AddStepButton(controller: ctl, enabled: !ctl.busy && !ctl.running),
          ),
        ),
      ],
    );
  }
}

class _StepTile extends StatelessWidget {
  const _StepTile({
    super.key,
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.selected,
    required this.onTap,
    this.state,
    this.number,
    this.enabled = true,
    this.onToggle,
    this.menu,
    this.canUp = false,
    this.canDown = false,
  });

  final IconData icon;
  final String title;
  final String subtitle;
  final bool selected;
  final VoidCallback onTap;
  final PrepStepStateDto? state;
  final int? number;
  final bool enabled;
  final VoidCallback? onToggle;
  final void Function(String)? menu;
  final bool canUp;
  final bool canDown;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final failed = state?.error != null && !(state?.blocked ?? false);
    final blocked = state?.blocked ?? false;
    final muted = !enabled || blocked;
    final style = context.text.bodyMedium?.copyWith(
      color: muted ? c.textMuted : null,
      decoration: enabled ? null : TextDecoration.lineThrough,
      fontWeight: selected ? FontWeight.w600 : null,
    );
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: 1),
      child: Material(
        color: selected ? c.selection : Colors.transparent,
        borderRadius: BorderRadius.circular(HdsRadius.md),
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(HdsRadius.md),
          hoverColor: c.hover,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(HdsSpace.sm, HdsSpace.xs, 0, HdsSpace.xs),
            child: Row(
              children: <Widget>[
                SizedBox(
                  width: 22,
                  child: Text(number == null ? '' : '$number', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                ),
                Icon(icon, size: HdsSize.iconSm, color: muted ? c.textMuted : c.accent),
                const SizedBox(width: HdsSpace.sm),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: style),
                      if (subtitle.isNotEmpty)
                        Text(
                          subtitle,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: context.text.bodySmall?.copyWith(color: c.textMuted),
                        ),
                    ],
                  ),
                ),
                if (failed)
                  Tooltip(
                    message: state!.error!,
                    child: Icon(Icons.error_outline, size: HdsSize.iconSm, color: c.danger),
                  ),
                if (blocked)
                  Tooltip(
                    message: 'Not checked: an earlier step has a problem',
                    child: Icon(Icons.block, size: HdsSize.iconSm, color: c.textMuted),
                  ),
                if (onToggle != null)
                  IconButton(
                    tooltip: enabled ? 'Disable step' : 'Enable step',
                    visualDensity: VisualDensity.compact,
                    icon: Icon(enabled ? Icons.visibility_outlined : Icons.visibility_off_outlined, size: 16),
                    onPressed: onToggle,
                  ),
                if (menu != null)
                  PopupMenuButton<String>(
                    tooltip: 'Step actions',
                    icon: const Icon(Icons.more_vert, size: 16),
                    onSelected: menu,
                    itemBuilder: (_) => <PopupMenuEntry<String>>[
                      PopupMenuItem<String>(value: 'up', enabled: canUp, child: const Text('Move up')),
                      PopupMenuItem<String>(value: 'down', enabled: canDown, child: const Text('Move down')),
                      const PopupMenuItem<String>(value: 'duplicate', child: Text('Duplicate')),
                      const PopupMenuItem<String>(value: 'delete', child: Text('Delete step')),
                    ],
                  )
                else
                  const SizedBox(width: HdsSpace.sm),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
