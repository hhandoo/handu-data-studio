import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart' show describeTime;
import '../app/scope.dart';
import '../connections/connection_dialogs.dart';
import '../engine/engine.dart';
import '../shell/actions.dart';
import 'model_canvas.dart';
import 'model_doc.dart';
import 'model_inspector.dart';
import 'modeler_controller.dart';
import 'modeler_dialogs.dart';

/// Data Modeler workspace: the project's models, or the open model's
/// canvas, inspector and issues.
class ModelerPage extends StatefulWidget {
  const ModelerPage({super.key});

  @override
  State<ModelerPage> createState() => _ModelerPageState();
}

class _ModelerPageState extends State<ModelerPage> {
  ModelerController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).modeler;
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
      listenable: Listenable.merge(<Listenable>[scope.app, scope.modeler]),
      builder: (BuildContext context, _) {
        final ctl = scope.modeler;
        if (scope.app.project == null) {
          final a = AppActions(context);
          return Material(
            color: context.hds.canvas,
            child: EmptyState(
              icon: Icons.schema_outlined,
              title: 'Data models are kept in a project',
              message: 'Create or open a project to design tables and relationships, generate DDL, or import a database schema.',
              actions: <Widget>[
                FilledButton(onPressed: a.newProject, child: const Text('New Project')),
                OutlinedButton(onPressed: a.openProject, child: const Text('Open Project')),
              ],
            ),
          );
        }
        if (ctl.model == null) {
          return _ModelList(controller: ctl);
        }
        return _ModelEditorView(controller: ctl);
      },
    );
  }
}

Future<void> _newModel(BuildContext context, ModelerController ctl) async {
  final r = await askNewModel(context);
  if (r != null) {
    await ctl.create(r.$1, r.$2);
  }
}

Future<void> _importModel(BuildContext context, ModelerController ctl) async {
  final path = await AppScope.of(context).dialogs.openLocation(label: 'Data model', extensions: const <String>['json']);
  if (path != null) {
    await ctl.importFile(path);
  }
}

class _ModelList extends StatelessWidget {
  const _ModelList({required this.controller});

  final ModelerController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final actions = <Widget>[
      ToolbarIconButton(icon: Icons.add, tooltip: 'New model', onPressed: ctl.busy ? null : () => _newModel(context, ctl)),
      ToolbarIconButton(
        icon: Icons.file_download_outlined,
        tooltip: 'Import model file',
        onPressed: ctl.busy ? null : () => _importModel(context, ctl),
      ),
      ToolbarIconButton(
        icon: Icons.settings_backup_restore,
        tooltip: 'Import from database',
        onPressed: ctl.busy ? null : () => reverseEngineerFlow(context, ctl),
      ),
      ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: ctl.loadingList ? null : ctl.refresh),
    ];
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(title: 'Data Models', actions: actions),
          if (ctl.loadingList || ctl.busy) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: ctl.models.isEmpty
                ? EmptyState(
                    icon: Icons.schema_outlined,
                    title: ctl.listLoaded ? 'No data models yet' : 'Loading data models',
                    message: 'Design tables and relationships, check them, and generate DDL for SQLite, PostgreSQL, MySQL or DuckDB.',
                    actions: <Widget>[
                      FilledButton(
                        key: const ValueKey<String>('new-model'),
                        onPressed: ctl.busy ? null : () => _newModel(context, ctl),
                        child: const Text('New Model'),
                      ),
                      OutlinedButton(
                        onPressed: ctl.busy ? null : () => reverseEngineerFlow(context, ctl),
                        child: const Text('Import from Database'),
                      ),
                      OutlinedButton(onPressed: ctl.busy ? null : () => _importModel(context, ctl), child: const Text('Import File')),
                    ],
                  )
                : ListView(
                    children: <Widget>[
                      for (final m in ctl.models)
                        ListTile(
                          key: ValueKey<String>('model-${m.id}'),
                          leading: Icon(
                            m.error == null ? Icons.schema_outlined : Icons.error_outline,
                            color: m.error == null ? null : c.danger,
                          ),
                          title: Text(m.name),
                          subtitle: Text(
                            m.error ?? '${m.entities} tables · ${m.relationships} relationships · ${describeTime(m.modified)}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          onTap: m.error == null && !ctl.busy ? () => ctl.open(m.id) : null,
                          trailing: IconButton(
                            tooltip: 'Delete model',
                            icon: const Icon(Icons.delete_outline, size: 18),
                            onPressed: ctl.busy
                                ? null
                                : () async {
                                    final ok = await confirmAction(
                                      context,
                                      title: 'Delete "${m.name}"?',
                                      message: 'The model is removed from the project. A copy is kept in the project history folder.',
                                    );
                                    if (ok) {
                                      await ctl.delete(m.id);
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

class _ModelEditorView extends StatefulWidget {
  const _ModelEditorView({required this.controller});

  final ModelerController controller;

  @override
  State<_ModelEditorView> createState() => _ModelEditorViewState();
}

class _ModelEditorViewState extends State<_ModelEditorView> {
  final TransformationController _transform = TransformationController();
  final TextEditingController _search = TextEditingController();
  final FocusNode _canvasFocus = FocusNode(debugLabel: 'model-canvas');
  bool _issuesOpen = false;
  Size _viewport = Size.zero;
  String? _fittedModel;

  ModelerController get _ctl => widget.controller;

  @override
  void dispose() {
    _transform.dispose();
    _search.dispose();
    _canvasFocus.dispose();
    super.dispose();
  }

  Set<String> get _matches {
    final q = _search.text.trim().toLowerCase();
    final m = _ctl.model;
    if (q.isEmpty || m == null) {
      return const <String>{};
    }
    return <String>{
      for (final e in m.entities)
        if (e.name.toLowerCase().contains(q) || e.columns.any((ColumnDoc c) => c.name.toLowerCase().contains(q))) e.id,
    };
  }

  void _fit() {
    final m = _ctl.model;
    if (m != null) {
      _transform.value = fitTransform(m, _viewport);
    }
  }

  void _zoom(double factor) {
    final current = _transform.value.getMaxScaleOnAxis();
    final next = (current * factor).clamp(0.2, 2.5);
    final centre = _transform.toScene(Offset(_viewport.width / 2, _viewport.height / 2));
    _transform.value = centreOn(Rect.fromCenter(center: centre, width: 0, height: 0), _viewport, next);
  }

  void _jumpToMatch() {
    final m = _ctl.model;
    final ids = _matches;
    if (m == null || ids.isEmpty) {
      return;
    }
    final e = m.entity(ids.first)!;
    _ctl.selectEntity(e.id);
    _transform.value = centreOn(CardMetrics.rect(e), _viewport, _transform.value.getMaxScaleOnAxis());
  }

  void _focusIssue(ModelIssueDto i) {
    final m = _ctl.model;
    if (m == null) {
      return;
    }
    if (i.relationshipId != null && m.relationship(i.relationshipId!) != null) {
      _ctl.selectRelationship(i.relationshipId!);
      final r = m.relationship(i.relationshipId!)!;
      final e = m.entity(r.child) ?? m.entity(r.parent);
      if (e != null) {
        _transform.value = centreOn(CardMetrics.rect(e), _viewport, _transform.value.getMaxScaleOnAxis());
      }
    } else if (i.entityId != null && m.entity(i.entityId!) != null) {
      _ctl.selectEntity(i.entityId!);
      _transform.value = centreOn(CardMetrics.rect(m.entity(i.entityId!)!), _viewport, _transform.value.getMaxScaleOnAxis());
    }
  }

  Future<void> _addRelationship() async {
    final m = _ctl.model;
    if (m == null || m.entities.isEmpty) {
      return;
    }
    final sel = _ctl.selectedEntities.toList();
    final r = await askRelationship(context, m, parent: sel.isNotEmpty ? sel.first : null, child: sel.length > 1 ? sel[1] : null);
    if (r != null) {
      _ctl.addRelationship(r.$1, r.$2, r.$3);
    }
  }

  Future<void> _suggest() async {
    final list = await _ctl.suggestions();
    final m = _ctl.model;
    if (!mounted || m == null) {
      return;
    }
    final chosen = await chooseSuggestions(context, m, list);
    if (chosen != null) {
      _ctl.acceptSuggestions(chosen);
    }
  }

  Future<void> _ddl() async {
    final r = await _ctl.generateDdl();
    if (r != null && mounted) {
      await showDdl(context, _ctl, r);
    }
  }

  Future<void> _export() async {
    final m = _ctl.model;
    if (m == null) {
      return;
    }
    final path = await AppScope.of(context).dialogs
        .saveLocation(suggestedName: '${m.name}.hdm.json', label: 'Data model', extensions: const <String>['json']);
    if (path != null) {
      await _ctl.exportFile(path);
    }
  }

  Future<void> _delete() async {
    final m = _ctl.model;
    if (m == null) {
      return;
    }
    final ok = await confirmAction(
      context,
      title: 'Delete "${m.name}"?',
      message: 'The model is removed from the project. A copy is kept in the project history folder.',
    );
    if (ok) {
      await _ctl.delete(m.id);
    }
  }

  Map<ShortcutActivator, VoidCallback> get _shortcuts => <ShortcutActivator, VoidCallback>{
    const SingleActivator(LogicalKeyboardKey.delete): _ctl.deleteSelection,
    const SingleActivator(LogicalKeyboardKey.backspace): _ctl.deleteSelection,
    const SingleActivator(LogicalKeyboardKey.keyZ, control: true): _ctl.undo,
    const SingleActivator(LogicalKeyboardKey.keyZ, meta: true): _ctl.undo,
    const SingleActivator(LogicalKeyboardKey.keyZ, control: true, shift: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyZ, meta: true, shift: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyY, control: true): _ctl.redo,
    const SingleActivator(LogicalKeyboardKey.keyA, control: true): _ctl.selectAll,
    const SingleActivator(LogicalKeyboardKey.keyA, meta: true): _ctl.selectAll,
    const SingleActivator(LogicalKeyboardKey.keyS, control: true): () => unawaited(_ctl.flush()),
    const SingleActivator(LogicalKeyboardKey.keyS, meta: true): () => unawaited(_ctl.flush()),
    const SingleActivator(LogicalKeyboardKey.escape): _ctl.clearSelection,
  };

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final m = _ctl.model!;
    final matches = _matches;
    final app = AppScope.of(context).app;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _toolbar(context, m, matches),
          if (_ctl.busy) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: ResizableSplit(
              axis: Axis.horizontal,
              sizedPane: SplitPane.second,
              initialExtent: app.layout.modelerInspectorWidth,
              onExtentChanged: (double w) => app.updateLayout(app.layout.copyWith(modelerInspectorWidth: w)),
              minFirst: 240,
              minSecond: 260,
              first: CallbackShortcuts(
                bindings: _shortcuts,
                child: Focus(
                  focusNode: _canvasFocus,
                  child: Listener(
                    onPointerDown: (_) => _canvasFocus.requestFocus(),
                    child: LayoutBuilder(
                      builder: (BuildContext context, BoxConstraints box) {
                        _viewport = box.biggest;
                        if (_fittedModel != m.id && m.entities.isNotEmpty) {
                          _fittedModel = m.id;
                          WidgetsBinding.instance.addPostFrameCallback((_) {
                            if (mounted) {
                              _fit();
                            }
                          });
                        }
                        return Stack(
                          children: <Widget>[
                            Positioned.fill(
                              child: ModelCanvas(controller: _ctl, transform: _transform, highlight: matches),
                            ),
                            if (m.entities.isEmpty)
                              const Center(child: IgnorePointer(child: Text('Double-click to add a table, or use + in the toolbar.'))),
                            Positioned(
                              right: HdsSpace.lg,
                              bottom: HdsSpace.lg,
                              child: ModelMinimap(model: m, transform: _transform, viewport: _viewport),
                            ),
                          ],
                        );
                      },
                    ),
                  ),
                ),
              ),
              second: DecoratedBox(
                decoration: BoxDecoration(
                  border: Border(left: BorderSide(color: c.border)),
                ),
                child: ModelInspector(controller: _ctl),
              ),
            ),
          ),
          if (_issuesOpen) _issuesPanel(context),
        ],
      ),
    );
  }

  Widget _issuesPanel(BuildContext context) {
    final c = context.hds;
    // A Material (not a coloured box) so the issue tiles can paint ink.
    return SizedBox(
      height: 180,
      child: Material(
        color: c.panel,
        shape: Border(top: BorderSide(color: c.border)),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            PanelHeader(
              title: 'Issues',
              actions: <Widget>[
                ToolbarIconButton(icon: Icons.close, tooltip: 'Close', onPressed: () => setState(() => _issuesOpen = false)),
              ],
            ),
            Expanded(
              child: _ctl.issues.isEmpty
                  ? Center(child: Text('No issues', style: context.text.bodySmall))
                  : ListView(
                      children: <Widget>[for (final i in _ctl.issues) IssueTile(issue: i, onTap: () => _focusIssue(i))],
                    ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _toolbar(BuildContext context, ModelDoc m, Set<String> matches) {
    final c = context.hds;
    final ctl = _ctl;
    final busy = ctl.busy;
    final status = ctl.saveError != null
        ? 'Not saved'
        : ctl.saving
        ? 'Saving…'
        : ctl.dirty
        ? 'Edited'
        : 'Saved';
    final hasSelection = ctl.selectedEntities.isNotEmpty || ctl.selectedRelationship != null;
    final errors = ctl.errorCount;
    final warnings = ctl.warningCount;
    return HdsToolbar(
      children: <Widget>[
        ToolbarIconButton(icon: Icons.arrow_back, tooltip: 'All models', onPressed: busy ? null : ctl.close),
        const SizedBox(width: HdsSpace.sm),
        Flexible(
          child: Text(m.name, overflow: TextOverflow.ellipsis, style: context.text.titleSmall),
        ),
        const SizedBox(width: HdsSpace.sm),
        Text(
          '${ModelDoc.dialectLabel(m.dialect)} · $status',
          key: const ValueKey<String>('model-status'),
          style: context.text.bodySmall?.copyWith(color: ctl.saveError != null ? c.danger : c.textMuted),
        ),
        const ToolbarSeparator(),
        ToolbarIconButton(icon: Icons.undo, tooltip: 'Undo', onPressed: ctl.canUndo && !busy ? ctl.undo : null),
        ToolbarIconButton(icon: Icons.redo, tooltip: 'Redo', onPressed: ctl.canRedo && !busy ? ctl.redo : null),
        const ToolbarSeparator(),
        ToolbarIconButton(
          icon: Icons.add_box_outlined,
          tooltip: 'Add table',
          onPressed: busy
              ? null
              : () {
                  final centre = _transform.toScene(Offset(_viewport.width / 2, _viewport.height / 2));
                  ctl.addEntity(freeSpot(m, centre - const Offset(CardMetrics.width / 2, 40)));
                },
        ),
        ToolbarIconButton(
          icon: Icons.share_outlined,
          tooltip: 'Add relationship',
          onPressed: busy || m.entities.isEmpty ? null : _addRelationship,
        ),
        ToolbarIconButton(
          icon: Icons.delete_outline,
          tooltip: 'Remove selection',
          onPressed: hasSelection && !busy ? ctl.deleteSelection : null,
        ),
        const ToolbarSeparator(),
        ToolbarIconButton(
          icon: Icons.account_tree_outlined,
          tooltip: 'Auto layout',
          onPressed: busy || m.entities.isEmpty
              ? null
              : () async {
                  await ctl.autoLayout();
                  if (mounted) {
                    _fit();
                  }
                },
        ),
        ToolbarIconButton(
          icon: Icons.auto_fix_high_outlined,
          tooltip: 'Suggest relationships',
          onPressed: busy || m.entities.length < 2 ? null : _suggest,
        ),
        const ToolbarSeparator(),
        ToolbarIconButton(icon: Icons.fit_screen_outlined, tooltip: 'Fit to screen', onPressed: _fit),
        ToolbarIconButton(icon: Icons.zoom_in, tooltip: 'Zoom in', onPressed: () => _zoom(1.25)),
        ToolbarIconButton(icon: Icons.zoom_out, tooltip: 'Zoom out', onPressed: () => _zoom(0.8)),
        const SizedBox(width: HdsSpace.sm),
        SizedBox(
          width: 180,
          height: 26,
          child: TextField(
            key: const ValueKey<String>('model-search'),
            controller: _search,
            style: context.text.bodySmall,
            decoration: InputDecoration(
              isDense: true,
              hintText: matches.isEmpty || _search.text.isEmpty ? 'Find table or column' : '${matches.length} found',
              prefixIcon: const Icon(Icons.search, size: 16),
              prefixIconConstraints: const BoxConstraints(minWidth: 28),
              contentPadding: const EdgeInsets.symmetric(vertical: 6),
            ),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _jumpToMatch(),
          ),
        ),
        const Spacer(),
        TextButton.icon(
          key: const ValueKey<String>('issues-toggle'),
          onPressed: () => setState(() => _issuesOpen = !_issuesOpen),
          icon: Icon(
            errors > 0
                ? Icons.error_outline
                : warnings > 0
                ? Icons.warning_amber_outlined
                : Icons.check_circle_outline,
            size: 16,
            color: errors > 0
                ? c.danger
                : warnings > 0
                ? c.warning
                : c.success,
          ),
          label: Text(
            errors == 0 && warnings == 0
                ? 'No issues'
                : '$errors error${errors == 1 ? '' : 's'}, $warnings warning${warnings == 1 ? '' : 's'}',
          ),
        ),
        ToolbarIconButton(icon: Icons.code, tooltip: 'Generate DDL', onPressed: busy || m.entities.isEmpty ? null : _ddl),
        ToolbarIconButton(
          icon: Icons.compare_arrows,
          tooltip: 'Compare with database',
          onPressed: busy || m.entities.isEmpty ? null : () => compareWithDatabaseFlow(context, ctl),
        ),
        ToolbarIconButton(icon: Icons.history, tooltip: 'Versions', onPressed: busy ? null : () => showVersions(context, ctl)),
        PopupMenuButton<String>(
          tooltip: 'More',
          icon: const Icon(Icons.more_horiz, size: HdsSize.iconMd),
          onSelected: (String v) => switch (v) {
            'export' => _export(),
            'delete' => _delete(),
            _ => null,
          },
          itemBuilder: (_) => const <PopupMenuEntry<String>>[
            PopupMenuItem<String>(value: 'export', child: Text('Export model file…')),
            PopupMenuItem<String>(value: 'delete', child: Text('Delete model…')),
          ],
        ),
      ],
    );
  }
}
