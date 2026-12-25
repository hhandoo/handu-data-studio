import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:design_system/design_system.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../modeler/model_inspector.dart' show CommitField;
import '../shell/actions.dart';
import 'pipeline_doc.dart';
import 'pipelines_controller.dart';

/// Pipelines workspace: the project's pipelines, or the open pipeline's
/// activities on a canvas, the selected activity's settings and its runs.
class PipelinesPage extends StatefulWidget {
  const PipelinesPage({super.key});

  @override
  State<PipelinesPage> createState() => _PipelinesPageState();
}

class _PipelinesPageState extends State<PipelinesPage> {
  PipelinesController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).pipelines;
    if (!identical(ctl, _ctl)) {
      if (_ctl?.confirmReview == _confirm) {
        _ctl!.confirmReview = null;
      }
      _ctl = ctl..confirmReview = _confirm;
      if (!ctl.listLoaded && !ctl.loadingList) {
        unawaited(ctl.refresh());
      }
    }
  }

  Future<bool> _confirm(String title, String message) async {
    if (!mounted) {
      return false;
    }
    return confirmAction(context, title: title, message: message, confirm: 'Approve and run');
  }

  @override
  void dispose() {
    if (_ctl?.confirmReview == _confirm) {
      _ctl!.confirmReview = null;
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.pipelines]),
      builder: (BuildContext context, _) {
        final ctl = scope.pipelines;
        if (scope.app.project == null) {
          final a = AppActions(context);
          return Material(
            color: context.hds.canvas,
            child: EmptyState(
              icon: Icons.account_tree_outlined,
              title: 'Pipelines are kept in a project',
              message: 'Create or open a project to chain SQL scripts, copies to files and recipes into pipelines you can run and resume.',
              actions: <Widget>[
                FilledButton(onPressed: a.newProject, child: const Text('New Project')),
                OutlinedButton(onPressed: a.openProject, child: const Text('Open Project')),
              ],
            ),
          );
        }
        if (ctl.pipeline == null) {
          return _PipelineList(controller: ctl);
        }
        return _PipelineEditor(key: ValueKey<String>('pipeline-${ctl.pipeline!.id}'), controller: ctl);
      },
    );
  }
}

Future<String?> _askName(BuildContext context, {required String title, required String confirm, String initial = ''}) async {
  final name = await showDialog<String>(
    context: context,
    builder: (BuildContext ctx) => _NameDialog(title: title, confirm: confirm, initial: initial),
  );
  final n = name?.trim();
  return n == null || n.isEmpty ? null : n;
}

/// Asks for a name; owns its text controller so it outlives the closing
/// animation.
class _NameDialog extends StatefulWidget {
  const _NameDialog({required this.title, required this.confirm, required this.initial});

  final String title;
  final String confirm;
  final String initial;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final TextEditingController _text = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: SizedBox(
      width: 380,
      child: TextField(
        key: const ValueKey<String>('pipeline-name-field'),
        controller: _text,
        autofocus: true,
        decoration: const InputDecoration(labelText: 'Name'),
        onSubmitted: (String v) => Navigator.pop(context, v),
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(onPressed: () => Navigator.pop(context, _text.text), child: Text(widget.confirm)),
    ],
  );
}

Future<void> newPipelineFlow(BuildContext context, PipelinesController ctl) async {
  final name = await _askName(context, title: 'New pipeline', confirm: 'Create');
  if (name != null) {
    await ctl.create(name);
  }
}

Future<void> _importPipeline(BuildContext context, PipelinesController ctl) async {
  final path = await AppScope.of(context).dialogs.openLocation(label: 'Pipeline', extensions: const <String>['json']);
  if (path != null) {
    await ctl.importFile(path);
  }
}

Future<void> _deletePipeline(BuildContext context, PipelinesController ctl, String id, String name) async {
  final ok = await confirmAction(
    context,
    title: 'Delete "$name"?',
    message: 'The pipeline is removed from the project. A copy is kept in the project history folder. Its run history is kept.',
  );
  if (ok) {
    await ctl.delete(id);
  }
}

class _PipelineList extends StatelessWidget {
  const _PipelineList({required this.controller});

  final PipelinesController controller;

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
            title: 'Pipelines',
            actions: <Widget>[
              ToolbarIconButton(icon: Icons.add, tooltip: 'New pipeline', onPressed: ctl.busy ? null : () => newPipelineFlow(context, ctl)),
              ToolbarIconButton(
                icon: Icons.file_download_outlined,
                tooltip: 'Import pipeline file',
                onPressed: ctl.busy ? null : () => _importPipeline(context, ctl),
              ),
              ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: ctl.loadingList ? null : ctl.refresh),
            ],
          ),
          if (ctl.loadingList || ctl.busy) const HdsActivityBar(),
          Expanded(
            child: ctl.pipelines.isEmpty
                ? EmptyState(
                    icon: Icons.account_tree_outlined,
                    title: ctl.listLoaded ? 'No pipelines yet' : 'Loading pipelines',
                    message:
                        'A pipeline runs activities (SQL scripts, copies to files, recipes, data-quality checks, waits) in dependency order, '
                        'with retries and timeouts, and keeps a history of every run.',
                    actions: <Widget>[
                      FilledButton(
                        key: const ValueKey<String>('new-pipeline'),
                        onPressed: ctl.busy ? null : () => newPipelineFlow(context, ctl),
                        child: const Text('New Pipeline'),
                      ),
                      OutlinedButton(onPressed: ctl.busy ? null : () => _importPipeline(context, ctl), child: const Text('Import File')),
                    ],
                  )
                : ListView(
                    children: <Widget>[
                      for (final p in ctl.pipelines)
                        ListTile(
                          key: ValueKey<String>('pipeline-${p.id}'),
                          leading: Icon(
                            p.error == null ? Icons.account_tree_outlined : Icons.error_outline,
                            color: p.error == null ? null : c.danger,
                          ),
                          title: Text(p.name),
                          subtitle: Text(
                            p.error ?? '${p.activities} activit${p.activities == 1 ? 'y' : 'ies'} · ${describeTime(p.modified)}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          onTap: p.error == null && !ctl.busy ? () => ctl.open(p.id) : null,
                          trailing: IconButton(
                            tooltip: 'Delete pipeline',
                            icon: const Icon(Icons.delete_outline, size: 18),
                            onPressed: ctl.busy ? null : () => _deletePipeline(context, ctl, p.id, p.name),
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

/// How a status reads, and in which tone.
(String, HdsTone) statusLook(String status) => switch (status) {
  'running' => ('Running', HdsTone.info),
  'succeeded' => ('Succeeded', HdsTone.success),
  'reused' => ('Reused', HdsTone.success),
  'failed' => ('Failed', HdsTone.danger),
  'timed_out' => ('Timed out', HdsTone.danger),
  'cancelled' => ('Cancelled', HdsTone.warning),
  'interrupted' => ('Interrupted', HdsTone.warning),
  'skipped' => ('Skipped', HdsTone.neutral),
  'disabled' => ('Disabled', HdsTone.neutral),
  'pending' => ('Pending', HdsTone.neutral),
  _ => (status, HdsTone.neutral),
};

class _PipelineEditor extends StatefulWidget {
  const _PipelineEditor({super.key, required this.controller});

  final PipelinesController controller;

  @override
  State<_PipelineEditor> createState() => _PipelineEditorState();
}

class _PipelineEditorState extends State<_PipelineEditor> {
  final FocusNode _canvasFocus = FocusNode(debugLabel: 'pipeline-canvas');

  PipelinesController get _ctl => widget.controller;

  @override
  void dispose() {
    _canvasFocus.dispose();
    super.dispose();
  }

  Future<void> _rename() async {
    final p = _ctl.pipeline;
    if (p == null) {
      return;
    }
    final name = await _askName(context, title: 'Rename pipeline', confirm: 'Rename', initial: p.name);
    if (name != null && mounted) {
      _ctl.rename(name);
    }
  }

  Future<void> _export() async {
    final p = _ctl.pipeline;
    if (p == null) {
      return;
    }
    final path = await AppScope.of(context).dialogs
        .saveLocation(suggestedName: '${p.name}.hdp.json', label: 'Pipeline', extensions: const <String>['json']);
    if (path != null) {
      await _ctl.exportFile(path);
    }
  }

  void _removeSelected() {
    final s = _ctl.selected;
    if (s != null) {
      _ctl.removeActivity(s);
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
    const SingleActivator(LogicalKeyboardKey.escape): () => _ctl.select(null),
  };

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _toolbar(context),
          if (_ctl.busy) const HdsActivityBar(),
          Expanded(
            child: ResizableSplit(
              axis: Axis.vertical,
              initialExtent: 420,
              minFirst: 200,
              minSecond: 140,
              first: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
                  axis: Axis.horizontal,
                  initialExtent: math.max(320, box.maxWidth - 360),
                  minFirst: 320,
                  minSecond: 300,
                  first: CallbackShortcuts(
                    bindings: _shortcuts,
                    child: Focus(
                      focusNode: _canvasFocus,
                      child: Listener(
                        onPointerDown: (_) => _canvasFocus.requestFocus(),
                        child: _PipelineCanvas(controller: _ctl),
                      ),
                    ),
                  ),
                  second: Material(
                    color: c.panel,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        border: Border(left: BorderSide(color: c.border)),
                      ),
                      child: _ctl.selected == null
                          ? _PipelineSettings(controller: _ctl)
                          : _ActivityInspector(key: ValueKey<String>('inspector-${_ctl.selected}'), controller: _ctl, id: _ctl.selected!),
                    ),
                  ),
                ),
              ),
              second: Material(
                color: c.panel,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border(top: BorderSide(color: c.border)),
                  ),
                  child: _RunMonitor(controller: _ctl),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _toolbar(BuildContext context) {
    final c = context.hds;
    final ctl = _ctl;
    final p = ctl.pipeline!;
    final busy = ctl.busy;
    final status = ctl.saveError != null
        ? 'Not saved'
        : ctl.saving
        ? 'Saving…'
        : ctl.dirty
        ? 'Edited'
        : 'Saved';
    final shown = ctl.shown;
    final canResume = !ctl.running && shown != null && const <String>{'failed', 'cancelled', 'interrupted'}.contains(shown.status);
    final canRun = !busy && !ctl.running && ctl.issues.isEmpty && p.activities.isNotEmpty;
    return HdsToolbar(
      children: <Widget>[
        ToolbarIconButton(icon: Icons.arrow_back, tooltip: 'All pipelines', onPressed: busy ? null : ctl.close),
        const SizedBox(width: HdsSpace.sm),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 320),
          child: InkWell(
            onTap: busy ? null : _rename,
            child: Tooltip(
              message: 'Rename',
              child: Text(p.name, overflow: TextOverflow.ellipsis, style: context.text.titleSmall),
            ),
          ),
        ),
        const SizedBox(width: HdsSpace.sm),
        Text(
          status,
          key: const ValueKey<String>('pipeline-status'),
          style: context.text.bodySmall?.copyWith(color: ctl.saveError != null ? c.danger : c.textMuted),
        ),
        const ToolbarSeparator(),
        ToolbarIconButton(icon: Icons.undo, tooltip: 'Undo', onPressed: ctl.canUndo && !busy ? ctl.undo : null),
        ToolbarIconButton(icon: Icons.redo, tooltip: 'Redo', onPressed: ctl.canRedo && !busy ? ctl.redo : null),
        const ToolbarSeparator(),
        PopupMenuButton<String>(
          key: const ValueKey<String>('add-activity'),
          tooltip: 'Add an activity',
          enabled: !busy,
          onSelected: (String t) => ctl.addActivity(t),
          itemBuilder: (_) => <PopupMenuEntry<String>>[
            for (final t in activityTypes)
              PopupMenuItem<String>(
                key: ValueKey<String>('add-${t.type}'),
                value: t.type,
                enabled: !isPlannedHere(t.type),
                child: ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  leading: Icon(t.icon, size: 18),
                  title: Text(isPlannedHere(t.type) ? '${t.label} (planned)' : t.label),
                  subtitle: Text(isPlannedHere(t.type) ? 'Spark comes with the Linux packages only for now' : t.summary),
                ),
              ),
          ],
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(Icons.add, size: 18, color: busy ? c.textMuted : null),
                const SizedBox(width: HdsSpace.xs),
                const Text('Add activity'),
              ],
            ),
          ),
        ),
        const Spacer(),
        if (ctl.issues.isNotEmpty)
          Tooltip(
            message: [for (final i in ctl.issues) i.activity == null ? i.message : '${i.activity}: ${i.message}'].join('\n'),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
              child: StatusBadge(
                key: const ValueKey<String>('pipeline-issues'),
                label: '${ctl.issues.length} problem${ctl.issues.length == 1 ? '' : 's'}',
                tone: HdsTone.danger,
                icon: Icons.error_outline,
              ),
            ),
          ),
        if (ctl.running)
          TextButton.icon(
            key: const ValueKey<String>('pipeline-stop'),
            onPressed: ctl.cancelRun,
            icon: Icon(Icons.stop_circle_outlined, size: 16, color: c.danger),
            label: const Text('Stop run'),
          ),
        if (canResume)
          Tooltip(
            message: 'Run again, reusing what succeeded in run #${shown.id}',
            child: TextButton.icon(
              key: const ValueKey<String>('pipeline-resume'),
              onPressed: busy ? null : () => ctl.startRun(resumeFrom: shown.id),
              icon: const Icon(Icons.replay, size: 16),
              label: const Text('Resume'),
            ),
          ),
        const SizedBox(width: HdsSpace.xs),
        Tooltip(
          message: 'Save and run the pipeline now (a debug run)',
          child: FilledButton.icon(
            key: const ValueKey<String>('pipeline-run'),
            onPressed: canRun ? ctl.startRun : null,
            icon: const Icon(Icons.play_arrow, size: 16),
            label: const Text('Run'),
          ),
        ),
        PopupMenuButton<String>(
          tooltip: 'More',
          icon: const Icon(Icons.more_horiz, size: HdsSize.iconMd),
          onSelected: (String v) => switch (v) {
            'rename' => _rename(),
            'export' => _export(),
            'delete' => _deletePipeline(context, ctl, p.id, p.name),
            _ => null,
          },
          itemBuilder: (_) => const <PopupMenuEntry<String>>[
            PopupMenuItem<String>(value: 'rename', child: Text('Rename…')),
            PopupMenuItem<String>(value: 'export', child: Text('Export pipeline file…')),
            PopupMenuItem<String>(value: 'delete', child: Text('Delete pipeline…')),
          ],
        ),
      ],
    );
  }
}

const Size _nodeSize = Size(208, 66);

/// The activities as boxes, with arrows from each activity to those that
/// depend on it. Drag a box to move it; click it to select it.
class _PipelineCanvas extends StatefulWidget {
  const _PipelineCanvas({required this.controller});

  final PipelinesController controller;

  @override
  State<_PipelineCanvas> createState() => _PipelineCanvasState();
}

/// A link being dragged from a box's output handle.
class _Link {
  _Link(this.from, this.start, this.end);

  final String from;
  final Offset start;
  Offset end;
}

class _PipelineCanvasState extends State<_PipelineCanvas> {
  _Link? _link;
  final TransformationController _transform = TransformationController();
  final GlobalKey _viewerKey = GlobalKey(debugLabel: 'pipeline-canvas');

  @override
  void dispose() {
    _transform.dispose();
    super.dispose();
  }

  /// The activity whose box holds [point], if any.
  String? _boxAt(Map<String, Offset> positions, Offset point) {
    for (final e in positions.entries) {
      if ((e.value & _nodeSize).contains(point)) {
        return e.key;
      }
    }
    return null;
  }

  void _endLink(Map<String, Offset> positions) {
    final link = _link;
    setState(() => _link = null);
    if (link == null) {
      return;
    }
    final to = _boxAt(positions, link.end);
    if (to == null || to == link.from) {
      return;
    }
    final refused = widget.controller.connect(link.from, to);
    if (refused != null) {
      widget.controller.app.notify(refused, isError: true);
    } else {
      widget.controller.select(to);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = widget.controller;
    final p = ctl.pipeline!;
    if (p.activities.isEmpty) {
      return EmptyState(
        icon: Icons.account_tree_outlined,
        title: 'No activities yet',
        message: 'Add an activity from the toolbar. Drag the dot on a box\'s right edge onto another box to make it run after it, or set dependencies in the panel on the right.',
        actions: <Widget>[
          for (final t in activityTypes.take(3))
            OutlinedButton.icon(
              key: ValueKey<String>('empty-add-${t.type}'),
              onPressed: () => ctl.addActivity(t.type),
              icon: Icon(t.icon, size: 16),
              label: Text(t.label),
            ),
        ],
      );
    }
    final positions = <String, Offset>{for (final a in p.activities) a['id']! as String: p.positionOf(a['id']! as String)};
    var width = 0.0;
    var height = 0.0;
    for (final o in positions.values) {
      width = math.max(width, o.dx + _nodeSize.width + 80);
      height = math.max(height, o.dy + _nodeSize.height + 80);
    }
    final latest = ctl.latestAttempts;
    final boxes = <Rect>[for (final o in positions.values) o & _nodeSize];
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints box) {
        final viewport = box.biggest;
        return Stack(
          children: <Widget>[
            Positioned.fill(
              child: DiagramCanvas(
                key: const ValueKey<String>('pipe-canvas'),
                viewerKey: _viewerKey,
                transform: _transform,
                sceneSize: Size(math.max(width + 800, 2400), math.max(height + 800, 1600)),
                onBackgroundTap: (_) => ctl.select(null),
                edges: _EdgePainter(
                  edges: <_Edge>[
                    for (final a in p.activities)
                      for (final d in PipelineDoc.dependencies(a))
                        if (positions.containsKey(d['activity']))
                          _Edge(positions[d['activity']]!, positions[a['id']]!, (d['condition'] as String?) ?? 'succeeded'),
                  ],
                  colors: c,
                  labelStyle: context.text.labelSmall?.copyWith(color: c.textMuted) ?? const TextStyle(fontSize: 10),
                ),
                children: <Widget>[
                  for (final a in p.activities)
                    Positioned(
                      left: positions[a['id']]!.dx,
                      top: positions[a['id']]!.dy,
                      child: _ActivityNode(
                        controller: ctl,
                        activity: a,
                        attempt: latest[a['id']],
                        problems: ctl.issuesOf(a['id']! as String).length,
                        linkTarget: _link != null && _link!.from != a['id'] && _boxAt(positions, _link!.end) == a['id'],
                      ),
                    ),
                  // Output handles: drag one onto another box to make that box wait for this one.
                  for (final a in p.activities)
                    Positioned(
                      left: positions[a['id']]!.dx + _nodeSize.width - _handle / 2,
                      top: positions[a['id']]!.dy + _nodeSize.height / 2 - _handle / 2,
                      child: _LinkHandle(
                        key: ValueKey<String>('node-link-${a['id']}'),
                        active: _link?.from == a['id'],
                        onStart: () {
                          final from = a['id']! as String;
                          final at = positions[from]! + Offset(_nodeSize.width, _nodeSize.height / 2);
                          setState(() => _link = _Link(from, at, at));
                        },
                        onMove: (Offset global) {
                          final at = DiagramCanvas.toScene(_viewerKey, _transform, global);
                          if (at != null) {
                            setState(() => _link?.end = at);
                          }
                        },
                        onEnd: () => _endLink(positions),
                      ),
                    ),
                  if (_link != null)
                    Positioned.fill(
                      child: IgnorePointer(child: CustomPaint(painter: _LinkPainter(_link!.start, _link!.end, c.accent))),
                    ),
                ],
              ),
            ),
            Positioned(
              right: HdsSpace.md,
              top: HdsSpace.md,
              child: Material(
                color: c.panel,
                shape: RoundedRectangleBorder(
                  side: BorderSide(color: c.border),
                  borderRadius: BorderRadius.circular(HdsRadius.md),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    ToolbarIconButton(
                      key: const ValueKey<String>('pipe-zoom-out'),
                      icon: Icons.remove,
                      tooltip: 'Zoom out',
                      onPressed: () => _zoom(viewport, 1 / 1.25),
                    ),
                    ToolbarIconButton(
                      key: const ValueKey<String>('pipe-zoom-in'),
                      icon: Icons.add,
                      tooltip: 'Zoom in',
                      onPressed: () => _zoom(viewport, 1.25),
                    ),
                    ToolbarIconButton(
                      key: const ValueKey<String>('pipe-fit'),
                      icon: Icons.fit_screen_outlined,
                      tooltip: 'Fit the pipeline in view',
                      onPressed: () => _transform.value = fitDiagram(boxes, viewport),
                    ),
                  ],
                ),
              ),
            ),
            if (boxes.length > 1 && viewport.width > 600 && viewport.height > 300)
              Positioned(
                right: HdsSpace.md,
                bottom: HdsSpace.md,
                child: DiagramMinimap(
                  key: const ValueKey<String>('pipe-minimap'),
                  label: 'Pipeline overview',
                  boxes: boxes,
                  transform: _transform,
                  viewport: viewport,
                ),
              ),
          ],
        );
      },
    );
  }

  void _zoom(Size viewport, double factor) {
    final now = _transform.value.getMaxScaleOnAxis();
    final next = (now * factor).clamp(0.2, 2.5);
    final centre = _transform.toScene(viewport.center(Offset.zero));
    _transform.value = centreDiagramOn(Rect.fromCenter(center: centre, width: 0, height: 0), viewport, next);
  }
}

const double _handle = 14;

class _LinkHandle extends StatelessWidget {
  const _LinkHandle({super.key, required this.active, required this.onStart, required this.onMove, required this.onEnd});

  final bool active;
  final VoidCallback onStart;
  final ValueChanged<Offset> onMove;
  final VoidCallback onEnd;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Tooltip(
      message: 'Drag onto another activity to make it run after this one',
      waitDuration: const Duration(milliseconds: 600),
      child: MouseRegion(
        cursor: SystemMouseCursors.precise,
        child: RawGestureDetector(
          behavior: HitTestBehavior.opaque,
          // The canvas pans and zooms on a drag; a drag that starts on a handle
          // draws a link instead, so the handle claims the pointer at once.
          gestures: <Type, GestureRecognizerFactory>{
            _EagerPanGestureRecognizer: GestureRecognizerFactoryWithHandlers<_EagerPanGestureRecognizer>(_EagerPanGestureRecognizer.new, (
              _EagerPanGestureRecognizer r,
            ) {
              r
                ..onStart = ((_) => onStart())
                ..onUpdate = ((DragUpdateDetails d) => onMove(d.globalPosition))
                ..onEnd = ((_) => onEnd())
                ..onCancel = onEnd;
            }),
          },
          child: Container(
            width: _handle,
            height: _handle,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: active ? c.accent : c.panel,
              border: Border.all(color: c.accent, width: 1.6),
            ),
          ),
        ),
      ),
    );
  }
}

/// A pan recogniser that wins the gesture arena as soon as the pointer goes down,
/// so the canvas underneath does not take the drag.
class _EagerPanGestureRecognizer extends PanGestureRecognizer {
  @override
  void addAllowedPointer(PointerDownEvent event) {
    super.addAllowedPointer(event);
    resolve(GestureDisposition.accepted);
  }
}

class _LinkPainter extends CustomPainter {
  _LinkPainter(this.start, this.end, this.color);

  final Offset start;
  final Offset end;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final dx = math.max(40.0, (end.dx - start.dx).abs() / 2);
    final path = Path()
      ..moveTo(start.dx, start.dy)
      ..cubicTo(start.dx + dx, start.dy, end.dx - dx, end.dy, end.dx, end.dy);
    canvas.drawPath(
      path,
      Paint()
        ..color = color
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.6,
    );
    canvas.drawCircle(end, 3.5, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_LinkPainter old) => old.start != start || old.end != end || old.color != color;
}

class _ActivityNode extends StatelessWidget {
  const _ActivityNode({
    required this.controller,
    required this.activity,
    required this.attempt,
    required this.problems,
    this.linkTarget = false,
  });

  final PipelinesController controller;
  final Map<String, Object?> activity;
  final ActivityAttemptDto? attempt;
  final int problems;

  /// A link being dragged would end on this box.
  final bool linkTarget;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final id = activity['id']! as String;
    final type = activityType(activity['type'] as String?);
    final selected = ctl.selected == id;
    final enabled = activity['enabled'] != false;
    final connections = AppScope.of(context).connections;
    final look = attempt == null ? null : statusLook(attempt!.status);
    final border = selected || linkTarget
        ? c.accent
        : problems > 0
        ? c.danger
        : look?.$2.color(c) ?? c.borderStrong;
    return GestureDetector(
      key: ValueKey<String>('node-$id'),
      onTap: () => ctl.select(id),
      onPanStart: (_) {
        ctl
          ..select(id)
          ..beginMove();
      },
      onPanUpdate: (DragUpdateDetails d) => ctl.moveTo(id, ctl.pipeline!.positionOf(id) + d.delta),
      onPanEnd: (_) => ctl.endMove(),
      onPanCancel: ctl.endMove,
      child: Opacity(
        opacity: enabled ? 1 : 0.55,
        child: Container(
          width: _nodeSize.width,
          height: _nodeSize.height,
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
          decoration: BoxDecoration(
            color: selected ? c.selection : c.panel,
            borderRadius: BorderRadius.circular(HdsRadius.md),
            border: Border.all(color: border, width: linkTarget ? 2.4 : (selected || look != null || problems > 0 ? 1.6 : 1)),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Icon(type?.icon ?? Icons.help_outline, size: 16, color: c.accent),
                  const SizedBox(width: HdsSpace.xs),
                  Expanded(
                    child: Text(activity['name'] as String? ?? id, overflow: TextOverflow.ellipsis, style: context.text.labelLarge),
                  ),
                  if (problems > 0) Icon(Icons.error_outline, size: 14, color: c.danger),
                ],
              ),
              const SizedBox(height: HdsSpace.xxs),
              Text(
                describeActivity(
                  activity,
                  connectionName: (String cid) => connections.connections.where((x) => x.id == cid).firstOrNull?.name,
                  pipelineName: (String pid) => ctl.pipelines.where((PipelineSummaryDto p) => p.id == pid).firstOrNull?.name,
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: context.text.bodySmall?.copyWith(color: c.textMuted),
              ),
              if (look != null || !enabled)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.xxs),
                  child: Text(
                    !enabled ? 'Disabled' : '${look!.$1}${attempt!.attempt > 1 ? ' · attempt ${attempt!.attempt}' : ''}',
                    key: ValueKey<String>('node-status-$id'),
                    style: context.text.labelSmall?.copyWith(color: !enabled ? c.textMuted : look!.$2.color(c)),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Edge {
  const _Edge(this.from, this.to, this.condition);

  final Offset from;
  final Offset to;
  final String condition;
}

class _EdgePainter extends CustomPainter {
  _EdgePainter({required this.edges, required this.colors, required this.labelStyle});

  final List<_Edge> edges;
  final HdsColors colors;
  final TextStyle labelStyle;

  @override
  void paint(Canvas canvas, Size size) {
    for (final e in edges) {
      final color = switch (e.condition) {
        'failed' => colors.danger,
        'completed' => colors.info,
        'skipped' => colors.warning,
        _ => colors.borderStrong,
      };
      final paint = Paint()
        ..color = color
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.4;
      final start = e.from + Offset(_nodeSize.width, _nodeSize.height / 2);
      final end = e.to + Offset(0, _nodeSize.height / 2);
      final dx = math.max(40.0, (end.dx - start.dx).abs() / 2);
      final path = Path()
        ..moveTo(start.dx, start.dy)
        ..cubicTo(start.dx + dx, start.dy, end.dx - dx, end.dy, end.dx, end.dy);
      canvas.drawPath(path, paint);
      final head = Path()
        ..moveTo(end.dx, end.dy)
        ..lineTo(end.dx - 8, end.dy - 4.5)
        ..lineTo(end.dx - 8, end.dy + 4.5)
        ..close();
      canvas.drawPath(head, Paint()..color = color);
      if (e.condition != 'succeeded') {
        final tp = TextPainter(
          text: TextSpan(
            text: conditionLabel(e.condition),
            style: labelStyle.copyWith(color: color),
          ),
          textDirection: TextDirection.ltr,
        )..layout();
        final mid = Offset((start.dx + end.dx) / 2, (start.dy + end.dy) / 2);
        final rect = Rect.fromCenter(center: mid, width: tp.width + 8, height: tp.height + 2);
        canvas.drawRRect(RRect.fromRectAndRadius(rect, const Radius.circular(3)), Paint()..color = colors.canvas);
        tp
          ..paint(canvas, rect.topLeft + const Offset(4, 1))
          ..dispose();
      }
    }
  }

  @override
  bool shouldRepaint(_EdgePainter old) => true;
}

class _PipelineSettings extends StatelessWidget {
  const _PipelineSettings({required this.controller});

  final PipelinesController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final p = ctl.pipeline!;
    final general = <PipelineIssueDto>[for (final i in ctl.issues) i];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        const PanelHeader(title: 'Pipeline'),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.all(HdsSpace.lg),
            children: <Widget>[
              CommitField(key: const ValueKey<String>('pipeline-field-name'), label: 'Name', value: p.name, onCommit: ctl.rename),
              const SizedBox(height: HdsSpace.md),
              CommitField(
                key: const ValueKey<String>('pipeline-field-parallel'),
                label: 'Activities run at the same time (at most)',
                value: '${p.maxParallel}',
                onCommit: (String v) {
                  final n = int.tryParse(v.trim());
                  if (n != null && n >= 1 && n <= 64) {
                    ctl.edit((PipelineDoc d) => d.maxParallel = n);
                  } else {
                    ctl.app.notify('Use a whole number from 1 to 64', isError: true);
                  }
                },
              ),
              const SizedBox(height: HdsSpace.lg),
              Text(
                'Select an activity to change it. An activity runs once every activity it depends on has finished '
                'as its condition asks; an activity that fails with nothing handling the failure fails the run.',
                style: context.text.bodySmall?.copyWith(color: c.textMuted),
              ),
              if (general.isNotEmpty) ...<Widget>[
                const SizedBox(height: HdsSpace.lg),
                Text('Problems', style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.xs),
                for (final i in general)
                  Padding(
                    padding: const EdgeInsets.only(bottom: HdsSpace.xs),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Icon(Icons.error_outline, size: 14, color: c.danger),
                        const SizedBox(width: HdsSpace.xs),
                        Expanded(child: Text(i.activity == null ? i.message : '${i.activity}: ${i.message}')),
                      ],
                    ),
                  ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}

class _ActivityInspector extends StatefulWidget {
  const _ActivityInspector({super.key, required this.controller, required this.id});

  final PipelinesController controller;
  final String id;

  @override
  State<_ActivityInspector> createState() => _ActivityInspectorState();
}

class _ActivityInspectorState extends State<_ActivityInspector> {
  List<RecipeSummaryDto>? _recipes;
  List<QualityRuleDto>? _rules;
  List<NotebookSummaryDto>? _notebooks;
  List<ScriptSummaryDto>? _scripts;
  List<String>? _warehouses;
  ScriptDocDto? _script;
  bool _trusting = false;

  PipelinesController get _ctl => widget.controller;

  @override
  void initState() {
    super.initState();
    final type = _ctl.pipeline?.activity(widget.id)?['type'];
    if (type == 'run_recipe') {
      unawaited(_loadRecipes());
    }
    if (type == 'data_quality') {
      unawaited(_loadRules());
    }
    if (type == 'notebook') {
      unawaited(_loadNotebooks());
    }
    if (type == 'python' || type == 'spark') {
      unawaited(_loadScripts());
    }
    if (type == 'warehouse_load') {
      unawaited(_loadWarehouses());
    }
  }

  Future<void> _loadWarehouses() async {
    try {
      final list = await _ctl.engine.warehouseList();
      if (mounted) {
        setState(() => _warehouses = <String>[for (final w in list) w.name]);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _warehouses = const <String>[]);
      }
      _ctl.app.notify('Could not list warehouses: ${describeError(e)}', isError: true);
    }
  }

  Future<void> _loadScripts() async {
    try {
      final list = await _ctl.engine.scriptsList();
      if (mounted) {
        setState(() => _scripts = list);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _scripts = const <ScriptSummaryDto>[]);
      }
      _ctl.app.notify('Could not list scripts: ${describeError(e)}', isError: true);
    }
    final current = _ctl.pipeline?.activity(widget.id)?['script'] as String? ?? '';
    if (current.isNotEmpty) {
      await _openScript(current);
    }
  }

  Future<void> _openScript(String path) async {
    try {
      final doc = await _ctl.engine.scriptOpen(path);
      if (mounted) {
        setState(() => _script = doc);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _script = null);
      }
      _ctl.app.notify('Could not read $path: ${describeError(e)}', isError: true);
    }
  }

  Future<void> _trustScript(ScriptDocDto doc) async {
    setState(() => _trusting = true);
    try {
      await _ctl.engine.scriptTrust(doc.path, doc.text);
      _ctl.app.notify('${doc.path} may run in pipelines on this computer');
    } catch (e) {
      _ctl.app.notify('Could not trust ${doc.path}: ${describeError(e)}', isError: true);
    }
    if (!mounted) {
      return;
    }
    setState(() => _trusting = false);
    await _openScript(doc.path);
  }

  Future<void> _loadNotebooks() async {
    try {
      final list = await _ctl.engine.notebooksList();
      if (mounted) {
        setState(() => _notebooks = list);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _notebooks = const <NotebookSummaryDto>[]);
      }
      _ctl.app.notify('Could not list notebooks: ${describeError(e)}', isError: true);
    }
  }

  Future<void> _loadRules() async {
    try {
      final list = await _ctl.engine.qualityRules();
      if (mounted) {
        setState(() => _rules = list);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _rules = const <QualityRuleDto>[]);
      }
      _ctl.app.notify('Could not list data-quality rules: ${describeError(e)}', isError: true);
    }
  }

  Future<void> _loadRecipes() async {
    try {
      final list = await _ctl.engine.listRecipes();
      if (mounted) {
        setState(() => _recipes = list);
      }
    } catch (e) {
      _ctl.app.notify('Could not list recipes: ${describeError(e)}', isError: true);
    }
  }

  Future<void> _browse(Map<String, Object?> a) async {
    final format = a['format'] as String? ?? 'csv';
    final name = (a['name'] as String? ?? 'output').replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    final path = await AppScope.of(context).dialogs.saveLocation(
      suggestedName: '$name.$format',
      label: pipelineFormats.where(((String, String) f) => f.$1 == format).firstOrNull?.$2 ?? format,
      extensions: <String>[format],
    );
    if (path != null && mounted) {
      _ctl.setField(widget.id, 'dest', path);
    }
  }

  Future<void> _browseSource() async {
    final a = _ctl.pipeline?.activity(widget.id);
    final format = a?['format'] as String? ?? 'csv';
    final path = await AppScope.of(context).dialogs.openLocation(
      label: pipelineFormats.where(((String, String) f) => f.$1 == format).firstOrNull?.$2 ?? format,
      extensions: <String>[
        if (format == 'jsonl') ...<String>['jsonl', 'json'] else format,
      ],
    );
    if (path != null && mounted) {
      _ctl.setField(widget.id, 'source', path);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = _ctl;
    final p = ctl.pipeline!;
    final a = p.activity(widget.id);
    if (a == null) {
      return const SizedBox.shrink();
    }
    final id = widget.id;
    final type = activityType(a['type'] as String?);
    final problems = ctl.issuesOf(id);
    Widget gap() => const SizedBox(height: HdsSpace.md);
    Key k(String field) => ValueKey<String>('field-$id-$field');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: type?.label ?? '${a['type']}',
          actions: <Widget>[
            ToolbarIconButton(icon: Icons.copy_all_outlined, tooltip: 'Duplicate', onPressed: () => ctl.duplicateActivity(id)),
            ToolbarIconButton(
              key: const ValueKey<String>('remove-activity'),
              icon: Icons.delete_outline,
              tooltip: 'Remove activity',
              onPressed: () => ctl.removeActivity(id),
            ),
            ToolbarIconButton(icon: Icons.close, tooltip: 'Close', onPressed: () => ctl.select(null)),
          ],
        ),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.all(HdsSpace.lg),
            children: <Widget>[
              for (final m in problems)
                Padding(
                  padding: const EdgeInsets.only(bottom: HdsSpace.sm),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Icon(Icons.error_outline, size: 14, color: c.danger),
                      const SizedBox(width: HdsSpace.xs),
                      Expanded(
                        child: Text(m, style: TextStyle(color: c.danger)),
                      ),
                    ],
                  ),
                ),
              CommitField(
                key: k('name'),
                label: 'Name',
                value: a['name'] as String? ?? '',
                onCommit: (String v) => ctl.setField(id, 'name', v.trim().isEmpty ? id : v.trim()),
              ),
              const SizedBox(height: HdsSpace.xs),
              Text('Id: $id', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
              gap(),
              ..._parameters(context, a, k),
              const SizedBox(height: HdsSpace.lg),
              Text('Depends on', style: context.text.titleSmall),
              const SizedBox(height: HdsSpace.xs),
              ..._dependencies(context, p, a),
              const SizedBox(height: HdsSpace.lg),
              Text('Run settings', style: context.text.titleSmall),
              CheckboxListTile(
                key: k('enabled'),
                dense: true,
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                title: const Text('Enabled'),
                subtitle: const Text('A disabled activity is passed over; what depends on it runs as if it had succeeded.'),
                value: a['enabled'] != false,
                onChanged: (bool? v) => ctl.setField(id, 'enabled', v == false ? false : null),
              ),
              _number(
                k('timeout'),
                'Timeout in seconds (empty: none)',
                a['timeout_secs'],
                (int? n) => ctl.setField(id, 'timeout_secs', n == null || n == 0 ? null : n),
                allowEmpty: true,
              ),
              gap(),
              _number(k('retries'), 'Retries after a failure', (a['retry'] as Map<String, Object?>?)?['count'] ?? 0, (int? n) {
                ctl.setRetry(id, 'count', n ?? 0);
              }),
              if (((a['retry'] as Map<String, Object?>?)?['count'] as num? ?? 0) > 0) ...<Widget>[
                gap(),
                _number(
                  k('retry-interval'),
                  'Seconds between retries',
                  (a['retry']! as Map<String, Object?>)['interval_secs'] ?? 0,
                  (int? n) => ctl.setRetry(id, 'interval_secs', n ?? 0),
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }

  Widget _number(Key key, String label, Object? value, void Function(int? n) onChanged, {bool allowEmpty = false}) => CommitField(
    key: key,
    label: label,
    value: value == null ? '' : '$value',
    onCommit: (String v) {
      final t = v.trim();
      if (t.isEmpty && allowEmpty) {
        onChanged(null);
        return;
      }
      final n = int.tryParse(t);
      if (n != null && n >= 0) {
        onChanged(n);
      } else {
        _ctl.app.notify('$label needs a whole number of 0 or more', isError: true);
      }
    },
  );

  List<Widget> _parameters(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final ctl = _ctl;
    final id = widget.id;
    Widget gap() => const SizedBox(height: HdsSpace.md);
    String text(String key) => a[key]?.toString() ?? '';
    Widget field(String key, String label, {String? hint, bool mono = false, int maxLines = 1}) => CommitField(
      key: k(key),
      label: label,
      hint: hint,
      mono: mono,
      maxLines: maxLines,
      value: text(key),
      onCommit: (String v) => ctl.setField(id, key, v),
    );
    Widget dest() => CommitField(
      key: k('dest'),
      label: 'Output file',
      hint: 'Where to write the result',
      value: text('dest'),
      onCommit: (String v) => ctl.setField(id, 'dest', v.trim()),
      suffix: IconButton(tooltip: 'Choose…', icon: const Icon(Icons.folder_open, size: 18), onPressed: () => _browse(a)),
    );
    // Rows from a connection arrive as text, so Parquet is only offered on Local DuckDB.
    final formats = <(String, String)>[
      for (final f in pipelineFormats)
        if (f.$1 != 'parquet' || a['type'] != 'copy' || (a['connection_id'] as String? ?? '').isEmpty) f,
    ];
    Widget format() => DropdownButtonFormField<String>(
      key: k('format'),
      initialValue: formats.any(((String, String) f) => f.$1 == a['format']) ? a['format']! as String : null,
      isDense: true,
      isExpanded: true,
      decoration: const InputDecoration(labelText: 'Format', isDense: true),
      items: <DropdownMenuItem<String>>[for (final f in formats) DropdownMenuItem<String>(value: f.$1, child: Text(f.$2))],
      onChanged: (String? v) => v == null ? null : ctl.setField(id, 'format', v),
    );
    Widget overwrite() => CheckboxListTile(
      key: k('overwrite'),
      dense: true,
      contentPadding: EdgeInsets.zero,
      controlAffinity: ListTileControlAffinity.leading,
      title: const Text('Replace the file if it exists'),
      value: a['overwrite'] == true,
      onChanged: (bool? v) => ctl.setField(id, 'overwrite', v ?? false),
    );
    return switch (a['type']) {
      'sql' => <Widget>[
        _connection(context, a, k),
        gap(),
        field('database', 'Database', hint: 'Empty: the connection\'s current database'),
        gap(),
        field('sql', 'SQL', hint: 'One or more statements', mono: true, maxLines: 10),
      ],
      'copy' => <Widget>[
        _connection(context, a, k),
        gap(),
        field('database', 'Database', hint: 'Empty: the connection\'s current database'),
        gap(),
        field('sql', 'Query', hint: 'A SELECT whose rows are written', mono: true, maxLines: 8),
        gap(),
        dest(),
        gap(),
        format(),
        overwrite(),
      ],
      'run_recipe' => <Widget>[_recipe(a, k), gap(), dest(), gap(), format(), overwrite()],
      'warehouse_load' => _warehouseLoad(context, a, k, field, gap),
      'data_quality' => _quality(context, a, k),
      'notebook' => _notebook(context, a, k),
      'python' => _python(context, a, k),
      'spark' => _python(context, a, k, spark: true),
      'if' => _if(context, a, k),
      'execute_pipeline' => _runPipeline(context, a, k),
      'for_each' => _forEach(context, a, k),
      'until' => _until(context, a, k),
      'wait' => <Widget>[_number(k('seconds'), 'Seconds', a['seconds'], (int? n) => ctl.setField(id, 'seconds', n ?? 0))],
      'set_variable' => <Widget>[field('variable', 'Variable'), gap(), field('value', 'Value')],
      'fail' => <Widget>[field('message', 'Message', hint: 'Why the run stops here')],
      _ => <Widget>[Text('This app version cannot edit "${a['type']}" activities; they are kept as they are.')],
    };
  }

  Widget _connection(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final connections = AppScope.of(context).connections;
    final current = a['connection_id'] as String? ?? '';
    final known = current.isEmpty || connections.connections.any((x) => x.id == current);
    return DropdownButtonFormField<String>(
      key: k('connection'),
      initialValue: known ? current : null,
      isDense: true,
      isExpanded: true,
      decoration: InputDecoration(
        labelText: 'Run on',
        isDense: true,
        helperText: current.isEmpty
            ? 'Local DuckDB: an in-memory database for this run that can read local files.'
            : connections.isConnected(current)
            ? null
            : 'Connect it before running the pipeline.',
        errorText: known ? null : 'Unknown connection $current',
      ),
      items: <DropdownMenuItem<String>>[
        const DropdownMenuItem<String>(value: '', child: Text('Local DuckDB')),
        for (final x in connections.connections)
          DropdownMenuItem<String>(
            value: x.id,
            child: Text('${x.name}${connections.isConnected(x.id) ? '' : ' (not connected)'}', overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (String? v) => v == null ? null : _ctl.setField(widget.id, 'connection_id', v),
    );
  }

  Widget _recipe(Map<String, Object?> a, Key Function(String) k) {
    final recipes = _recipes;
    final current = a['recipe_id'] as String? ?? '';
    if (recipes == null) {
      return const HdsActivityBar();
    }
    final known = recipes.any((RecipeSummaryDto r) => r.id == current);
    return DropdownButtonFormField<String>(
      key: k('recipe'),
      initialValue: known ? current : null,
      isDense: true,
      isExpanded: true,
      decoration: InputDecoration(
        labelText: 'Recipe',
        isDense: true,
        errorText: current.isEmpty || known ? null : 'The recipe "$current" is not in this project',
        helperText: recipes.isEmpty ? 'This project has no recipes yet.' : null,
      ),
      items: <DropdownMenuItem<String>>[
        for (final r in recipes)
          DropdownMenuItem<String>(
            value: r.id,
            child: Text(r.name, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (String? v) => v == null ? null : _ctl.setField(widget.id, 'recipe_id', v),
    );
  }

  /// The other pipeline an Execute pipeline, ForEach or Until activity runs.
  Widget _pipelineChoice(Map<String, Object?> a, Key Function(String) k) {
    final self = _ctl.pipeline?.id;
    final others = <PipelineSummaryDto>[
      for (final p in _ctl.pipelines)
        if (p.id != self && p.error == null) p,
    ];
    final current = a['pipeline_id'] as String? ?? '';
    final known = others.any((PipelineSummaryDto p) => p.id == current);
    return DropdownButtonFormField<String>(
      key: k('pipeline'),
      initialValue: known ? current : null,
      isDense: true,
      isExpanded: true,
      decoration: InputDecoration(
        labelText: 'Pipeline',
        isDense: true,
        errorText: current.isEmpty || known ? null : 'The pipeline "$current" is not in this project',
        helperText: others.isEmpty ? 'This project has no other pipelines.' : null,
      ),
      items: <DropdownMenuItem<String>>[
        for (final p in others)
          DropdownMenuItem<String>(
            value: p.id,
            child: Text(p.name, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (String? v) => v == null ? null : _ctl.setField(widget.id, 'pipeline_id', v),
    );
  }

  /// The other pipeline's variables to set, as a JSON object.
  Widget _childVariables(
    Map<String, Object?> a,
    Key Function(String) k, {
    String label = 'Variables',
    String hint = 'A JSON object of the other pipeline\'s variables to set',
  }) {
    final id = widget.id;
    final params = a['parameters'] is Map ? a['parameters']! as Map<Object?, Object?> : const <Object?, Object?>{};
    return CommitField(
      key: k('parameters'),
      label: label,
      hint: hint,
      mono: true,
      maxLines: 4,
      value: params.isEmpty ? '' : const JsonEncoder.withIndent('  ').convert(params),
      onCommit: (String v) {
        final t = v.trim();
        if (t.isEmpty) {
          _ctl.setField(id, 'parameters', null);
          return;
        }
        Object? parsed;
        try {
          parsed = jsonDecode(t);
        } on FormatException {
          parsed = null;
        }
        if (parsed is Map<String, Object?>) {
          _ctl.setField(id, 'parameters', parsed.isEmpty ? null : parsed);
        } else {
          _ctl.app.notify('$label need a JSON object, such as {"day": "2026-12-20"}', isError: true);
        }
      },
    );
  }

  /// The reference, comparison and value of an If or Until activity.
  List<Widget> _test(Map<String, Object?> a, Key Function(String) k, {required String label, required String hint}) {
    final id = widget.id;
    final op = a['op'] as String? ?? 'eq';
    final takesValue = op != 'empty' && op != 'not_empty';
    return <Widget>[
      CommitField(
        key: k('reference'),
        label: label,
        hint: hint,
        mono: true,
        value: a['reference'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'reference', v.trim()),
      ),
      const SizedBox(height: HdsSpace.md),
      DropdownButtonFormField<String>(
        key: k('op'),
        initialValue: ifOperators.any(((String, String) o) => o.$1 == op) ? op : null,
        isDense: true,
        isExpanded: true,
        decoration: const InputDecoration(labelText: 'Comparison', isDense: true),
        items: <DropdownMenuItem<String>>[for (final o in ifOperators) DropdownMenuItem<String>(value: o.$1, child: Text(o.$2))],
        onChanged: (String? v) {
          if (v == null) {
            return;
          }
          _ctl.setField(id, 'op', v);
          if (v == 'empty' || v == 'not_empty') {
            _ctl.setField(id, 'value', null);
          }
        },
      ),
      if (takesValue) ...<Widget>[
        const SizedBox(height: HdsSpace.md),
        CommitField(
          key: k('value'),
          label: 'Value',
          hint: 'JSON: 100, "full", true, ["a", "b"]',
          mono: true,
          value: a['value'] == null ? '' : jsonEncode(a['value']),
          onCommit: (String v) {
            final t = v.trim();
            if (t.isEmpty) {
              _ctl.setField(id, 'value', null);
              return;
            }
            try {
              _ctl.setField(id, 'value', jsonDecode(t));
            } on FormatException {
              // Plain words are taken as text.
              _ctl.setField(id, 'value', t);
            }
          },
        ),
      ],
    ];
  }

  List<Widget> _python(BuildContext context, Map<String, Object?> a, Key Function(String) k, {bool spark = false}) {
    final c = context.hds;
    final scripts = _scripts;
    if (scripts == null) {
      return const <Widget>[HdsActivityBar()];
    }
    final id = widget.id;
    final current = a['script'] as String? ?? '';
    final known = scripts.any((ScriptSummaryDto s) => s.path == current);
    final doc = _script?.path == current ? _script : null;
    return <Widget>[
      DropdownButtonFormField<String>(
        key: k('script'),
        initialValue: known ? current : null,
        isDense: true,
        isExpanded: true,
        decoration: InputDecoration(
          labelText: 'Script',
          isDense: true,
          errorText: current.isEmpty || known ? null : 'The script "$current" is not in this project',
          helperText: scripts.isEmpty ? 'Put .py files in the project\'s scripts folder to run them here.' : null,
        ),
        items: <DropdownMenuItem<String>>[
          for (final s in scripts)
            DropdownMenuItem<String>(
              value: s.path,
              child: Text(s.path, overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: (String? v) {
          if (v == null) {
            return;
          }
          _ctl.setField(id, 'script', v);
          unawaited(_openScript(v));
        },
      ),
      if (doc != null) ...<Widget>[
        const SizedBox(height: HdsSpace.md),
        Row(
          children: <Widget>[
            Icon(
              doc.trusted ? Icons.verified_user_outlined : Icons.gpp_maybe_outlined,
              size: 16,
              color: doc.trusted ? c.success : c.warning,
            ),
            const SizedBox(width: HdsSpace.xs),
            Expanded(
              child: Text(
                doc.trusted ? 'Trusted on this computer' : 'Not trusted: review the code below before it can run',
                key: k('script-trust-state'),
                style: context.text.bodySmall,
              ),
            ),
            if (!doc.trusted)
              TextButton(
                key: k('script-trust'),
                onPressed: _trusting ? null : () => unawaited(_trustScript(doc)),
                child: const Text('Trust'),
              ),
          ],
        ),
        const SizedBox(height: HdsSpace.xs),
        Container(
          constraints: const BoxConstraints(maxHeight: 220),
          decoration: BoxDecoration(
            border: Border.all(color: c.border),
            borderRadius: BorderRadius.circular(HdsRadius.sm),
          ),
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(HdsSpace.sm),
            child: SelectableText(doc.text.isEmpty ? '(empty)' : doc.text, key: k('script-code'), style: context.mono),
          ),
        ),
      ],
      if (spark) ...<Widget>[
        const SizedBox(height: HdsSpace.md),
        _number(k('cores'), 'Spark threads (0: one per processor)', a['cores'] ?? 0, (int? n) {
          final cores = n == null || n < 0 ? 0 : n;
          _ctl.setField(id, 'cores', cores == 0 ? null : cores);
        }),
      ],
      const SizedBox(height: HdsSpace.md),
      _childVariables(a, k, label: 'Parameters', hint: 'A JSON object; hds.params() returns it'),
      const SizedBox(height: HdsSpace.md),
      CommitField(
        key: k('warehouse'),
        label: 'Warehouse',
        hint: spark ? 'Used by hds.spark_table and hds.write' : 'Used by hds.table, hds.sql and hds.write',
        value: a['warehouse'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'warehouse', v.trim().isEmpty ? null : v.trim()),
      ),
      const SizedBox(height: HdsSpace.md),
      CommitField(
        key: k('environment'),
        label: 'Python environment',
        hint: 'Empty: the base Python',
        value: a['environment'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'environment', v.trim().isEmpty ? null : v.trim()),
      ),
      const SizedBox(height: HdsSpace.md),
      _help(
        context,
        'Only a script you trusted runs, as it was when you trusted it; a change (an edit, a Git pull) needs a new review. '
        'It runs in a fresh kernel; values passed to hds.output() become the activity\'s output.'
        '${spark ? ' Spark starts first, in local mode on this computer only, and hds.spark() returns it. It needs a build that includes Spark, and does not run while Python is cut off from the network (offline mode).' : ''}',
      ),
    ];
  }

  Widget _help(BuildContext context, String text) => Text(text, style: context.text.bodySmall?.copyWith(color: context.hds.textMuted));

  List<Widget> _runPipeline(BuildContext context, Map<String, Object?> a, Key Function(String) k) => <Widget>[
    _pipelineChoice(a, k),
    const SizedBox(height: HdsSpace.md),
    _childVariables(a, k),
    const SizedBox(height: HdsSpace.md),
    _help(
      context,
      'The other pipeline runs to the end inside this run; this activity fails if it fails. A schedule keeps a copy of it '
      'as it is when the schedule is saved. A pipeline cannot run itself, directly or through others.',
    ),
  ];

  List<Widget> _forEach(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final id = widget.id;
    return <Widget>[
      CommitField(
        key: k('items'),
        label: 'Items',
        hint: 'A list: variables.<name> or activities.<id>.output.<field>',
        mono: true,
        value: a['items'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'items', v.trim()),
      ),
      const SizedBox(height: HdsSpace.md),
      _pipelineChoice(a, k),
      const SizedBox(height: HdsSpace.md),
      CommitField(
        key: k('item_variable'),
        label: 'Item variable',
        hint: 'The other pipeline\'s variable that holds each item',
        value: a['item_variable'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'item_variable', v.trim()),
      ),
      const SizedBox(height: HdsSpace.md),
      _childVariables(a, k, hint: 'A JSON object of its other variables to set'),
      const SizedBox(height: HdsSpace.md),
      _number(
        k('parallel'),
        'At once (1–8)',
        a['parallel'] ?? 1,
        (int? n) => _ctl.setField(id, 'parallel', n == null || n == 1 ? null : n),
      ),
      const SizedBox(height: HdsSpace.md),
      _help(
        context,
        'The other pipeline runs once for each item of the list, at most 1000. Once one run fails, no further item starts '
        'and this activity fails.',
      ),
    ];
  }

  List<Widget> _until(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final id = widget.id;
    return <Widget>[
      _pipelineChoice(a, k),
      const SizedBox(height: HdsSpace.md),
      _childVariables(a, k, hint: 'A JSON object of its variables for the first run'),
      const SizedBox(height: HdsSpace.md),
      ..._test(a, k, label: 'Stop when', hint: 'Of the run that ended: variables.<name> or activities.<id>.output.<field>'),
      const SizedBox(height: HdsSpace.md),
      _number(k('max_iterations'), 'At most (runs)', a['max_iterations'] ?? 10, (int? n) => _ctl.setField(id, 'max_iterations', n ?? 10)),
      const SizedBox(height: HdsSpace.md),
      _number(
        k('delay_secs'),
        'Seconds between runs',
        a['delay_secs'] ?? 0,
        (int? n) => _ctl.setField(id, 'delay_secs', n == null || n == 0 ? null : n),
      ),
      const SizedBox(height: HdsSpace.md),
      _help(
        context,
        'The other pipeline runs again, starting with the variables it ended with, until the test holds. It fails if a run fails '
        'or the test still does not hold after the last run.',
      ),
    ];
  }

  List<Widget> _if(BuildContext context, Map<String, Object?> a, Key Function(String) k) => <Widget>[
    ..._test(a, k, label: 'Test', hint: 'variables.<name> or activities.<id>.output.<field>'),
    const SizedBox(height: HdsSpace.md),
    _help(
      context,
      'Activities that depend on this one "when true" or "when false" run on one branch; the others are skipped. '
      'An output can be tested only from an activity this one runs after.',
    ),
  ];

  List<Widget> _notebook(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final c = context.hds;
    final notebooks = _notebooks;
    if (notebooks == null) {
      return const <Widget>[HdsActivityBar()];
    }
    final id = widget.id;
    final current = a['notebook'] as String? ?? '';
    final known = notebooks.any((NotebookSummaryDto n) => n.path == current);
    final params = a['parameters'] is Map ? a['parameters']! as Map<Object?, Object?> : const <Object?, Object?>{};
    return <Widget>[
      DropdownButtonFormField<String>(
        key: k('notebook'),
        initialValue: known ? current : null,
        isDense: true,
        isExpanded: true,
        decoration: InputDecoration(
          labelText: 'Notebook',
          isDense: true,
          errorText: current.isEmpty || known ? null : 'The notebook "$current" is not in this project',
          helperText: notebooks.isEmpty ? 'This project has no notebooks yet.' : null,
        ),
        items: <DropdownMenuItem<String>>[
          for (final n in notebooks)
            DropdownMenuItem<String>(
              value: n.path,
              child: Text(n.path, overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: (String? v) => v == null ? null : _ctl.setField(id, 'notebook', v),
      ),
      const SizedBox(height: HdsSpace.md),
      CommitField(
        key: k('parameters'),
        label: 'Parameters',
        hint: 'A JSON object; its values replace the notebook\'s own (hds.params())',
        mono: true,
        maxLines: 4,
        value: params.isEmpty ? '' : const JsonEncoder.withIndent('  ').convert(params),
        onCommit: (String v) {
          final t = v.trim();
          if (t.isEmpty) {
            _ctl.setField(id, 'parameters', null);
            return;
          }
          Object? parsed;
          try {
            parsed = jsonDecode(t);
          } on FormatException {
            parsed = null;
          }
          if (parsed is Map<String, Object?>) {
            _ctl.setField(id, 'parameters', parsed.isEmpty ? null : parsed);
          } else {
            _ctl.app.notify('Parameters need a JSON object, such as {"day": "2026-12-20"}', isError: true);
          }
        },
      ),
      const SizedBox(height: HdsSpace.md),
      Text(
        'Only a notebook you trusted runs, in its own Python environment. The run stops at the first cell that fails, and '
        'cell outputs are not saved to the file; values passed to hds.output() become the activity\'s output.',
        style: context.text.bodySmall?.copyWith(color: c.textMuted),
      ),
    ];
  }

  List<Widget> _warehouseLoad(
    BuildContext context,
    Map<String, Object?> a,
    Key Function(String) k,
    Widget Function(String key, String label, {String? hint, bool mono, int maxLines}) field,
    Widget Function() gap,
  ) {
    final warehouses = _warehouses;
    if (warehouses == null) {
      return const <Widget>[HdsActivityBar()];
    }
    final id = widget.id;
    final current = a['warehouse'] as String? ?? '';
    final known = current.isEmpty || warehouses.contains(current);
    final mode = a['mode'] as String? ?? 'replace';
    final keys = <String>[for (final x in a['keys'] as List<Object?>? ?? const <Object?>[]) '$x'];
    return <Widget>[
      DropdownButtonFormField<String>(
        key: k('warehouse'),
        initialValue: current.isNotEmpty && known ? current : null,
        isDense: true,
        isExpanded: true,
        decoration: InputDecoration(
          labelText: 'Warehouse',
          isDense: true,
          errorText: known ? null : 'There is no warehouse $current any more',
          helperText: warehouses.isEmpty ? 'There are no warehouses yet; create one in Warehouse.' : null,
          helperMaxLines: 2,
        ),
        items: <DropdownMenuItem<String>>[for (final w in warehouses) DropdownMenuItem<String>(value: w, child: Text(w))],
        onChanged: (String? v) => v == null ? null : _ctl.setField(id, 'warehouse', v),
      ),
      gap(),
      field('schema', 'Schema', hint: 'main'),
      gap(),
      field('table', 'Table', hint: 'Created on the first load'),
      gap(),
      CommitField(
        key: k('source'),
        label: 'File',
        hint: 'A file or a pattern such as /data/orders-*.csv',
        value: a['source'] as String? ?? '',
        onCommit: (String v) => _ctl.setField(id, 'source', v.trim()),
        suffix: IconButton(tooltip: 'Choose…', icon: const Icon(Icons.folder_open, size: 18), onPressed: () => _browseSource()),
      ),
      gap(),
      DropdownButtonFormField<String>(
        key: k('format'),
        initialValue: pipelineFormats.any(((String, String) f) => f.$1 == a['format']) ? a['format']! as String : null,
        isDense: true,
        isExpanded: true,
        decoration: const InputDecoration(labelText: 'Format', isDense: true),
        items: <DropdownMenuItem<String>>[for (final f in pipelineFormats) DropdownMenuItem<String>(value: f.$1, child: Text(f.$2))],
        onChanged: (String? v) => v == null ? null : _ctl.setField(id, 'format', v),
      ),
      gap(),
      DropdownButtonFormField<String>(
        key: k('mode'),
        initialValue: warehouseLoadModes.any(((String, String) m) => m.$1 == mode) ? mode : null,
        isDense: true,
        isExpanded: true,
        decoration: const InputDecoration(labelText: 'Load', isDense: true),
        items: <DropdownMenuItem<String>>[for (final m in warehouseLoadModes) DropdownMenuItem<String>(value: m.$1, child: Text(m.$2))],
        onChanged: (String? v) => v == null ? null : _ctl.setField(id, 'mode', v),
      ),
      if (mode == 'incremental') ...<Widget>[
        gap(),
        field('watermark', 'Watermark column', hint: 'A column that only grows, such as updated_at'),
      ],
      if (mode == 'merge') ...<Widget>[
        gap(),
        CommitField(
          key: k('keys'),
          label: 'Key columns',
          hint: 'Comma-separated, such as id',
          value: keys.join(', '),
          onCommit: (String v) {
            final list = <String>[
              for (final x in v.split(','))
                if (x.trim().isNotEmpty) x.trim(),
            ];
            _ctl.setField(id, 'keys', list.isEmpty ? null : list);
          },
        ),
        CheckboxListTile(
          key: k('delete_missing'),
          dense: true,
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          title: const Text('Delete rows whose key is not in the file'),
          value: a['delete_missing'] == true,
          onChanged: (bool? v) => _ctl.setField(id, 'delete_missing', v == true ? true : null),
        ),
      ],
    ];
  }

  List<Widget> _quality(BuildContext context, Map<String, Object?> a, Key Function(String) k) {
    final c = context.hds;
    final rules = _rules;
    if (rules == null) {
      return const <Widget>[HdsActivityBar()];
    }
    final id = widget.id;
    final asset = a['asset'] as String? ?? '';
    final chosen = <String>[for (final r in a['rule_ids'] as List<Object?>? ?? const <Object?>[]) '$r'];
    final tables = <String>{for (final r in rules) r.asset}.toList()..sort();
    final shown = <QualityRuleDto>[
      for (final r in rules)
        if (asset.isEmpty || r.asset == asset) r,
    ];
    final gone = chosen.where((String r) => !rules.any((QualityRuleDto x) => x.id == r)).length;
    void setRules(List<String> ids) => _ctl.setField(id, 'rule_ids', ids.isEmpty ? null : ids);
    final failOn = a['fail_on'] as String? ?? 'failure';
    return <Widget>[
      DropdownButtonFormField<String>(
        key: k('asset'),
        initialValue: asset.isEmpty || tables.contains(asset) ? asset : null,
        isDense: true,
        isExpanded: true,
        decoration: InputDecoration(
          labelText: 'Table',
          isDense: true,
          errorText: asset.isEmpty || tables.contains(asset) ? null : 'No rule is about ${qualityTableLabel(asset)} any more',
          helperText: rules.isEmpty ? 'This project has no data-quality rules yet; add them in Catalogue, Quality.' : null,
          helperMaxLines: 2,
        ),
        items: <DropdownMenuItem<String>>[
          const DropdownMenuItem<String>(value: '', child: Text('Every table with rules')),
          for (final t in tables)
            DropdownMenuItem<String>(
              value: t,
              child: Text(qualityTableLabel(t), overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: (String? v) {
          if (v == null) {
            return;
          }
          _ctl.setField(id, 'asset', v.isEmpty ? null : v);
          // Rules about other tables would never be checked.
          setRules(<String>[
            for (final r in chosen)
              if (v.isEmpty || rules.any((QualityRuleDto x) => x.id == r && x.asset == v)) r,
          ]);
        },
      ),
      const SizedBox(height: HdsSpace.md),
      Text('Rules', style: context.text.titleSmall),
      Text(
        chosen.isEmpty ? 'None ticked: every rule that is turned on is checked.' : 'Only the ticked rules are checked.',
        style: context.text.bodySmall?.copyWith(color: c.textMuted),
      ),
      if (gone > 0)
        Text(
          '$gone chosen rule${gone == 1 ? ' no longer exists' : 's no longer exist'}; the run will fail until they are unticked.',
          style: context.text.bodySmall?.copyWith(color: c.danger),
        ),
      if (gone > 0)
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            key: k('forget-rules'),
            onPressed: () => setRules(<String>[
              for (final r in chosen)
                if (rules.any((QualityRuleDto x) => x.id == r)) r,
            ]),
            child: const Text('Untick rules that no longer exist'),
          ),
        ),
      for (final r in shown)
        CheckboxListTile(
          key: k('rule-${r.id}'),
          dense: true,
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          title: Text(r.name, overflow: TextOverflow.ellipsis),
          subtitle: Text(
            <String>[
              if (asset.isEmpty) qualityTableLabel(r.asset).split(' · ').first,
              r.severity,
              if (!r.enabled) 'turned off',
              if (r.kind == 'custom_sql' && !r.approved) 'not approved on this computer',
            ].join(' · '),
            overflow: TextOverflow.ellipsis,
          ),
          value: chosen.contains(r.id),
          onChanged: (bool? v) => setRules(<String>[
            for (final x in chosen)
              if (x != r.id) x,
            if (v ?? false) r.id,
          ]),
        ),
      const SizedBox(height: HdsSpace.md),
      DropdownButtonFormField<String>(
        key: k('fail-on'),
        initialValue: qualityFailOn.any(((String, String) f) => f.$1 == failOn) ? failOn : null,
        isDense: true,
        isExpanded: true,
        decoration: const InputDecoration(labelText: 'Fail the activity when', isDense: true),
        items: <DropdownMenuItem<String>>[
          for (final f in qualityFailOn)
            DropdownMenuItem<String>(
              value: f.$1,
              child: Text(f.$2, overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: (String? v) => v == null ? null : _ctl.setField(id, 'fail_on', v == 'failure' ? null : v),
      ),
      const SizedBox(height: HdsSpace.sm),
      Text(
        'Results are recorded in Catalogue, Quality. A rule that cannot be checked, or custom SQL not approved on this computer, '
        'also fails the activity. To remediate, add activities that depend on this one on failure. Warehouses are read as the app '
        'has them; connection tables need their connection open (or, in the background runtime, allowed for runs without the app).',
        style: context.text.bodySmall?.copyWith(color: c.textMuted),
      ),
    ];
  }

  List<Widget> _dependencies(BuildContext context, PipelineDoc p, Map<String, Object?> a) {
    final c = context.hds;
    final ctl = _ctl;
    final id = widget.id;
    final deps = PipelineDoc.dependencies(a);
    final others = <Map<String, Object?>>[
      for (final o in p.activities)
        if (o['id'] != id && !deps.any((Map<String, Object?> d) => d['activity'] == o['id'])) o,
    ];
    String nameOf(Object? other) => p.activity('$other')?['name'] as String? ?? '$other';
    return <Widget>[
      if (deps.isEmpty) Text('Nothing: it starts when the run starts.', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
      for (final d in deps)
        Padding(
          key: ValueKey<String>('dep-$id-${d['activity']}'),
          padding: const EdgeInsets.only(bottom: HdsSpace.xs),
          child: Row(
            children: <Widget>[
              Expanded(child: Text(nameOf(d['activity']), overflow: TextOverflow.ellipsis)),
              const SizedBox(width: HdsSpace.sm),
              SizedBox(
                width: 140,
                child: DropdownButton<String>(
                  key: ValueKey<String>('dep-condition-$id-${d['activity']}'),
                  value: (d['condition'] as String?) ?? 'succeeded',
                  isDense: true,
                  isExpanded: true,
                  items: <DropdownMenuItem<String>>[
                    for (final cond in dependencyConditions) DropdownMenuItem<String>(value: cond.$1, child: Text(cond.$2)),
                    if (p.activity('${d['activity']}')?['type'] == 'if')
                      for (final cond in ifConditions) DropdownMenuItem<String>(value: cond.$1, child: Text(cond.$2)),
                  ],
                  onChanged: (String? v) => v == null ? null : ctl.setDependencyCondition(id, d['activity']! as String, v),
                ),
              ),
              IconButton(
                tooltip: 'Remove dependency',
                icon: const Icon(Icons.close, size: 16),
                onPressed: () => ctl.removeDependency(id, d['activity']! as String),
              ),
            ],
          ),
        ),
      if (others.isNotEmpty)
        Align(
          alignment: Alignment.centerLeft,
          child: PopupMenuButton<String>(
            key: ValueKey<String>('add-dependency-$id'),
            tooltip: 'Run after another activity',
            onSelected: (String on) => ctl.addDependency(id, on),
            itemBuilder: (_) => <PopupMenuEntry<String>>[
              for (final o in others)
                PopupMenuItem<String>(
                  key: ValueKey<String>('depend-on-${o['id']}'),
                  value: o['id']! as String,
                  child: Text(o['name'] as String? ?? '${o['id']}'),
                ),
            ],
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: HdsSpace.xs),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Icon(Icons.add, size: 16, color: c.accent),
                  const SizedBox(width: HdsSpace.xs),
                  Text('Add dependency', style: TextStyle(color: c.accent)),
                ],
              ),
            ),
          ),
        ),
    ];
  }
}

/// The open pipeline's runs, and the attempts of the shown run with a
/// timeline of when each ran.
class _RunMonitor extends StatelessWidget {
  const _RunMonitor({required this.controller});

  final PipelinesController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final run = ctl.shown;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        SizedBox(
          width: 260,
          child: DecoratedBox(
            decoration: BoxDecoration(
              border: Border(right: BorderSide(color: c.border)),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                PanelHeader(
                  title: 'Runs',
                  actions: <Widget>[ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh runs', onPressed: ctl.refreshRuns)],
                ),
                Expanded(
                  child: ctl.runs.isEmpty
                      ? Center(
                          child: Text('No runs yet', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                        )
                      : ListView(
                          children: <Widget>[
                            for (final r in ctl.runs)
                              ListTile(
                                key: ValueKey<String>('run-${r.id}'),
                                dense: true,
                                selected: r.id == ctl.shownRun,
                                title: Row(
                                  children: <Widget>[
                                    Text('#${r.id}'),
                                    const SizedBox(width: HdsSpace.sm),
                                    StatusBadge(label: statusLook(r.status).$1, tone: statusLook(r.status).$2, dot: true),
                                  ],
                                ),
                                subtitle: Text(
                                  '${describeTime(r.startedAt)} · v${r.version}${r.resumedFrom == null ? '' : ' · resumes #${r.resumedFrom}'}',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                onTap: () => ctl.showRun(r.id),
                              ),
                          ],
                        ),
                ),
              ],
            ),
          ),
        ),
        Expanded(
          child: run == null
              ? Center(
                  child: Text(
                    'Run the pipeline to see what each activity did.',
                    style: context.text.bodySmall?.copyWith(color: c.textMuted),
                  ),
                )
              : _RunDetail(controller: ctl, run: run),
        ),
      ],
    );
  }
}

class _RunDetail extends StatelessWidget {
  const _RunDetail({required this.controller, required this.run});

  final PipelinesController controller;
  final PipelineRunDto run;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final p = controller.pipeline!;
    final start = DateTime.tryParse(run.startedAt);
    final now = DateTime.now().toUtc();
    DateTime endOf(ActivityAttemptDto a) => DateTime.tryParse(a.finishedAt ?? '') ?? now;
    final runEnd = DateTime.tryParse(run.finishedAt ?? '') ?? now;
    var span = start == null ? 1 : math.max(1, runEnd.difference(start).inMilliseconds);
    for (final a in controller.attempts) {
      if (start != null) {
        span = math.max(span, endOf(a).difference(start).inMilliseconds);
      }
    }
    String duration(ActivityAttemptDto a) {
      final s = DateTime.tryParse(a.startedAt);
      if (s == null) {
        return '';
      }
      final ms = endOf(a).difference(s).inMilliseconds;
      return ms < 1000 ? '$ms ms' : '${(ms / 1000).toStringAsFixed(ms < 10000 ? 1 : 0)} s';
    }

    final look = statusLook(run.status);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.sm),
          child: Row(
            children: <Widget>[
              Text('Run #${run.id}', style: context.text.titleSmall),
              const SizedBox(width: HdsSpace.sm),
              StatusBadge(key: const ValueKey<String>('run-status'), label: look.$1, tone: look.$2, dot: true),
              const SizedBox(width: HdsSpace.sm),
              Expanded(
                child: Text(
                  run.message.isEmpty ? 'Started ${describeTime(run.startedAt)} by ${run.startedBy}' : run.message,
                  key: const ValueKey<String>('run-message'),
                  overflow: TextOverflow.ellipsis,
                  style: context.text.bodySmall?.copyWith(color: run.status == 'failed' ? c.danger : c.textMuted),
                ),
              ),
            ],
          ),
        ),
        Divider(height: 1, color: c.border),
        Expanded(
          child: controller.attempts.isEmpty
              ? Center(
                  child: Text('No activity has started yet.', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                )
              : ListView(
                  children: <Widget>[
                    for (final a in controller.attempts)
                      Padding(
                        key: ValueKey<String>('attempt-${a.activityId}-${a.attempt}'),
                        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: 3),
                        child: Row(
                          children: <Widget>[
                            SizedBox(
                              width: 180,
                              child: Text(
                                '${p.activity(a.activityId)?['name'] ?? a.activityId}${a.attempt > 1 ? ' (try ${a.attempt})' : ''}',
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            SizedBox(
                              width: 104,
                              child: Align(
                                alignment: Alignment.centerLeft,
                                child: StatusBadge(label: statusLook(a.status).$1, tone: statusLook(a.status).$2),
                              ),
                            ),
                            SizedBox(
                              width: 64,
                              child: Text(duration(a), style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                            ),
                            Expanded(
                              flex: 2,
                              child: _TimelineBar(
                                start: start == null
                                    ? 0
                                    : (DateTime.tryParse(a.startedAt) ?? start).difference(start).inMilliseconds / span,
                                end: start == null ? 1 : endOf(a).difference(start).inMilliseconds / span,
                                color: statusLook(a.status).$2.color(c),
                              ),
                            ),
                            const SizedBox(width: HdsSpace.md),
                            Expanded(
                              flex: 3,
                              child: Tooltip(
                                message: a.message,
                                child: Text(
                                  a.message,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: context.text.bodySmall?.copyWith(color: a.status == 'failed' ? c.danger : c.textMuted),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
        ),
      ],
    );
  }
}

class _TimelineBar extends StatelessWidget {
  const _TimelineBar({required this.start, required this.end, required this.color});

  final double start;
  final double end;
  final Color color;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints box) {
      final s = start.clamp(0.0, 1.0);
      final e = end.clamp(s, 1.0);
      return SizedBox(
        height: 10,
        child: Stack(
          children: <Widget>[
            Positioned.fill(
              child: DecoratedBox(
                decoration: BoxDecoration(color: context.hds.panelAlt, borderRadius: BorderRadius.circular(2)),
              ),
            ),
            Positioned(
              left: s * box.maxWidth,
              width: math.max(3, (e - s) * box.maxWidth),
              top: 0,
              bottom: 0,
              child: DecoratedBox(
                decoration: BoxDecoration(color: color, borderRadius: BorderRadius.circular(2)),
              ),
            ),
          ],
        ),
      );
    },
  );
}
