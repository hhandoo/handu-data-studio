import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart' show describeError, describeTime;
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../pipelines/pipeline_doc.dart' show qualityTableLabel;
import 'schedule_draft.dart';
import 'scheduler_controller.dart';

/// Schedules workspace: triggers that run a pinned version of a pipeline
/// while the app is open, with the history that explains each run or skip.
class SchedulerPage extends StatefulWidget {
  const SchedulerPage({super.key});

  @override
  State<SchedulerPage> createState() => _SchedulerPageState();
}

class _SchedulerPageState extends State<SchedulerPage> {
  SchedulerController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).scheduler;
    if (!identical(ctl, _ctl)) {
      _release();
      _ctl = ctl
        ..watch()
        ..confirmReview = _confirm;
    }
  }

  Future<bool> _confirm(String title, String message) async {
    if (!mounted) {
      return false;
    }
    return confirmAction(context, title: title, message: message, confirm: 'Approve and save');
  }

  void _release() {
    final ctl = _ctl;
    if (ctl == null) {
      return;
    }
    ctl.unwatch();
    if (ctl.confirmReview == _confirm) {
      ctl.confirmReview = null;
    }
  }

  @override
  void dispose() {
    _release();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctl = AppScope.of(context).scheduler;
    return ListenableBuilder(
      listenable: ctl,
      builder: (BuildContext context, _) {
        final c = context.hds;
        return Material(
          color: c.canvas,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              _ModeBanner(controller: ctl),
              for (final (k, message) in <(String, String?)>[('sch-start-error', ctl.startError), ('sch-error', ctl.error)])
                if (message != null)
                  Container(
                    key: ValueKey<String>(k),
                    color: c.danger.withValues(alpha: 0.1),
                    padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm),
                    child: Text(message, style: TextStyle(color: c.danger)),
                  ),
              Expanded(
                child: ctl.triggers.isEmpty
                    ? _NoTriggers(controller: ctl)
                    : LayoutBuilder(
                        builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
                          axis: Axis.horizontal,
                          initialExtent: box.maxWidth < 1000 ? 280 : 340,
                          minFirst: 240,
                          minSecond: 460,
                          first: Material(
                            color: c.panel,
                            child: DecoratedBox(
                              decoration: BoxDecoration(
                                border: Border(right: BorderSide(color: c.border)),
                              ),
                              child: _TriggerList(controller: ctl),
                            ),
                          ),
                          second: ctl.current == null
                              ? const EmptyState(icon: Icons.schedule, title: 'Select a trigger')
                              : _Detail(controller: ctl, trigger: ctl.current!),
                        ),
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}

Future<void> _edit(BuildContext context, SchedulerController ctl, {TriggerDto? trigger}) async {
  await showDialog<void>(
    context: context,
    builder: (BuildContext context) => TriggerDialog(controller: ctl, trigger: trigger),
  );
}

HdsTone _tone(String? status) => switch (status) {
  'succeeded' => HdsTone.success,
  'failed' || 'interrupted' => HdsTone.danger,
  'cancelled' => HdsTone.warning,
  'running' || 'dispatched' => HdsTone.info,
  'queued' => HdsTone.accent,
  _ => HdsTone.neutral,
};

/// The outcome of an occurrence in a word: skipped, queued, running, or how its run ended.
String outcomeOf(OccurrenceDto o) {
  if (o.decision == 'skipped') {
    return 'skipped';
  }
  if (o.runStatus != null) {
    return o.runStatus!;
  }
  return switch (o.requestState) {
    'dispatched' => 'running',
    null => 'run',
    final s => s,
  };
}

// ---- banner -------------------------------------------------------------------------------

class _ModeBanner extends StatelessWidget {
  const _ModeBanner({required this.controller});

  final SchedulerController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final s = ctl.status;
    final (label, tone) = switch (s) {
      null => ('Starting', HdsTone.neutral),
      SchedulerStatusDto(running: false) => ('Stopped', HdsTone.warning),
      SchedulerStatusDto(deferring: true) => ('Background runtime runs the schedules', HdsTone.success),
      SchedulerStatusDto(leader: false, lastTick: != null) => ('Another window runs the schedules', HdsTone.warning),
      _ => ('Running', HdsTone.success),
    };
    return Container(
      key: const ValueKey<String>('sch-banner'),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Icon(Icons.schedule, size: 18, color: c.textMuted),
          const SizedBox(width: HdsSpace.sm),
          Expanded(
            child: Text(
              s?.deferring ?? false
                  ? 'The background runtime runs these schedules, also while the app is closed. Runs there open only the '
                        'connections allowed in Settings, Background runtime.'
                  : 'Schedules run while handuFORGE is open. Runs missed while it is closed or asleep follow each '
                        'trigger\'s missed-run policy when it opens again. To run them while it is closed, set up the '
                        'background runtime in Settings.',
              style: TextStyle(color: c.textMuted),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: HdsSpace.md),
          if (s != null && s.runsInProgress > 0) ...<Widget>[
            StatusBadge(key: const ValueKey<String>('sch-running-count'), label: '${s.runsInProgress} running', tone: HdsTone.info),
            const SizedBox(width: HdsSpace.xs),
          ],
          if (s != null && s.queued > 0) ...<Widget>[
            StatusBadge(label: '${s.queued} queued', tone: HdsTone.accent),
            const SizedBox(width: HdsSpace.xs),
          ],
          StatusBadge(key: const ValueKey<String>('sch-mode'), label: label, tone: tone, dot: true),
          const SizedBox(width: HdsSpace.xs),
          if (ctl.running)
            ToolbarIconButton(
              key: const ValueKey<String>('sch-stop'),
              icon: Icons.pause_circle_outline,
              tooltip: 'Stop running schedules in this window (runs in progress are cancelled)',
              onPressed: ctl.busy == null ? () => unawaited(ctl.stop()) : null,
            )
          else
            ToolbarIconButton(
              key: const ValueKey<String>('sch-start'),
              icon: Icons.play_circle_outline,
              tooltip: 'Start running schedules',
              onPressed: ctl.busy == null ? () => unawaited(ctl.start()) : null,
            ),
        ],
      ),
    );
  }
}

class _NoTriggers extends StatelessWidget {
  const _NoTriggers({required this.controller});

  final SchedulerController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final String message;
    if (!ctl.hasProject) {
      message = 'Open a project and make a pipeline, then add a trigger to run it on a schedule.';
    } else if (ctl.pipelines.isEmpty) {
      message = 'This project has no pipelines yet. Make one in Pipelines, then add a trigger to run it on a schedule.';
    } else {
      message =
          'A trigger runs a pipeline daily, on weekdays, every few minutes, once, or for consecutive time windows; '
          'or when the app starts, another pipeline finishes, or a file arrives in a folder.';
    }
    return EmptyState(
      icon: Icons.schedule,
      title: 'No schedules yet',
      message: message,
      actions: <Widget>[
        if (ctl.hasProject && ctl.pipelines.isNotEmpty)
          FilledButton.icon(
            key: const ValueKey<String>('sch-new'),
            onPressed: () => _edit(context, ctl),
            icon: const Icon(Icons.add, size: 18),
            label: const Text('New trigger'),
          ),
      ],
    );
  }
}

// ---- list ---------------------------------------------------------------------------------

class _TriggerList extends StatelessWidget {
  const _TriggerList({required this.controller});

  final SchedulerController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final canCreate = ctl.hasProject && ctl.pipelines.isNotEmpty;
    return ListView(
      children: <Widget>[
        PanelHeader(
          title: 'Triggers',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('sch-calendar'),
              icon: Icons.calendar_month_outlined,
              tooltip: 'Runs due in the next 7 days',
              onPressed: () => unawaited(
                showDialog<void>(
                  context: context,
                  builder: (BuildContext context) => _CalendarDialog(controller: ctl),
                ),
              ),
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('sch-new'),
              icon: Icons.add,
              tooltip: canCreate ? 'New trigger' : 'Open a project with a pipeline to add a trigger',
              onPressed: canCreate && ctl.busy == null ? () => _edit(context, ctl) : null,
            ),
          ],
        ),
        for (final t in ctl.triggers)
          ListTile(
            key: ValueKey<String>('sch-item-${t.name}'),
            dense: true,
            selected: t.id == ctl.selected,
            selectedTileColor: c.selection,
            leading: Icon(
              !t.enabled
                  ? Icons.pause_circle_outline
                  : t.problem != null
                  ? Icons.warning_amber
                  : _isEvent(t)
                  ? Icons.bolt
                  : Icons.schedule,
              size: 18,
            ),
            title: Text(t.name, maxLines: 1, overflow: TextOverflow.ellipsis),
            subtitle: Text(
              !t.enabled
                  ? 'Off'
                  : t.problem != null
                  ? t.problem!
                  : _isEvent(t)
                  ? describeSchedule(
                      t.definitionJson,
                      pipelineName: ctl.pipelineName,
                      tableName: qualityTableLabel,
                      connectionName: (String id) =>
                          AppScope.of(context).connections.connections.where((x) => x.id == id).firstOrNull?.name ?? id,
                    )
                  : (t.nextRun == null ? 'No further runs' : 'Next ${describeTime(t.nextRun!)}'),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: t.runsInProgress > 0
                ? const StatusBadge(label: 'running', tone: HdsTone.info)
                : t.last == null
                ? null
                : StatusBadge(label: outcomeOf(t.last!), tone: _tone(outcomeOf(t.last!))),
            onTap: () => unawaited(ctl.select(t.id)),
          ),
      ],
    );
  }
}

// ---- detail -------------------------------------------------------------------------------

class _Detail extends StatelessWidget {
  const _Detail({required this.controller, required this.trigger});

  final SchedulerController controller;
  final TriggerDto trigger;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final t = trigger;
    final c = context.hds;
    final idle = ctl.busy == null;
    final draft = ScheduleDraft.fromJson(t.definitionJson);
    final pipeline = ctl.pipelines.where((PipelineSummaryDto p) => p.id == t.pipelineId).firstOrNull;
    final sameProject = ctl.hasProject && AppScope.of(context).app.project?.path == t.projectPath;
    final event = draft.isEvent;
    final missed = switch (draft.missed) {
      MissedPolicy.skip => 'skip them',
      MissedPolicy.runLatest => 'run the latest once',
      MissedPolicy.runAll => 'run up to ${draft.catchUpMax}, oldest first',
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            Flexible(
              child: Text(t.name, style: context.text.titleSmall, maxLines: 1, overflow: TextOverflow.ellipsis),
            ),
            const SizedBox(width: HdsSpace.sm),
            StatusBadge(label: t.enabled ? 'On' : 'Off', tone: t.enabled ? HdsTone.success : HdsTone.neutral, dot: true),
            const Spacer(),
            if (draft.kind == ScheduleKind.customEvent)
              ToolbarIconButton(
                key: const ValueKey<String>('sch-raise'),
                icon: Icons.campaign_outlined,
                tooltip: 'Raise the event "${draft.eventName}" (starts every trigger waiting for it)',
                onPressed: idle && t.enabled ? () => unawaited(ctl.raiseEvent(draft.eventName)) : null,
              ),
            ToolbarIconButton(
              key: const ValueKey<String>('sch-run-now'),
              icon: Icons.play_arrow,
              tooltip: 'Run now',
              onPressed: idle && t.pipelineId != null ? () => unawaited(ctl.runNow(t)) : null,
            ),
            if (t.runsInProgress > 0)
              ToolbarIconButton(
                key: const ValueKey<String>('sch-cancel'),
                icon: Icons.stop,
                tooltip: 'Cancel the runs in progress',
                onPressed: idle ? () => unawaited(ctl.cancelRuns(t)) : null,
              ),
            ToolbarIconButton(
              key: const ValueKey<String>('sch-toggle'),
              icon: t.enabled ? Icons.pause : Icons.schedule,
              tooltip: t.enabled ? 'Turn off (queued scheduled runs are cancelled)' : 'Turn on',
              onPressed: idle ? () => unawaited(ctl.setEnabled(t, !t.enabled)) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('sch-edit'),
              icon: Icons.edit_outlined,
              tooltip: sameProject ? 'Edit (saving pins the pipeline as it is now)' : 'Open the trigger\'s project to edit it',
              onPressed: idle && sameProject ? () => _edit(context, ctl, trigger: t) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('sch-delete'),
              icon: Icons.delete_outline,
              tooltip: 'Remove the trigger',
              onPressed: idle ? () => _delete(context) : null,
            ),
          ],
        ),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.all(HdsSpace.lg),
            children: <Widget>[
              Wrap(
                spacing: HdsSpace.xl,
                runSpacing: HdsSpace.md,
                children: <Widget>[
                  _Fact(
                    event ? 'Runs' : 'Schedule',
                    describeSchedule(
                      t.definitionJson,
                      pipelineName: ctl.pipelineName,
                      tableName: qualityTableLabel,
                      connectionName: (String id) =>
                          AppScope.of(context).connections.connections.where((x) => x.id == id).firstOrNull?.name ?? id,
                    ),
                    key: const ValueKey<String>('sch-fact-schedule'),
                  ),
                  if (!event) _Fact('Next run', t.enabled ? (t.nextRun == null ? 'none' : describeTime(t.nextRun!)) : 'off'),
                  if (draft.kind == ScheduleKind.fileArrival)
                    _Fact('Counts once unchanged for', draft.stableSecs == 1 ? '1 second' : '${draft.stableSecs} seconds'),
                  if (draft.kind == ScheduleKind.pipelineFinished)
                    _Fact('Counts', draft.includeManual ? 'all its runs' : 'runs started by triggers'),
                  if (draft.kind == ScheduleKind.qualityResult)
                    const _Fact('Counts', 'checks from the Catalogue and from pipelines, not those of the runs it starts'),
                  if (draft.kind == ScheduleKind.sqlCondition)
                    _Fact('Query', draft.conditionSql, key: const ValueKey<String>('sch-fact-query')),
                  _Fact(
                    'Pipeline',
                    t.pipelineId == null
                        ? 'none: edit and save the trigger'
                        : '${pipeline?.name ?? t.pipelineId!} · version ${t.pipelineVersion ?? '?'}',
                  ),
                  _Fact(
                    'Runs',
                    t.sourceCommit.isEmpty
                        ? 'the project folder as it was when saved'
                        : 'Git commit ${t.sourceCommit.substring(0, t.sourceCommit.length.clamp(0, 12))}',
                    key: const ValueKey<String>('sch-fact-commit'),
                  ),
                  if (!event) _Fact('Missed runs', missed),
                  _Fact('Runs at once', '${t.maxConcurrent}'),
                  if (draft.activeFrom != null || draft.activeUntil != null)
                    _Fact(
                      'Active',
                      '${formatLocal(draft.activeFrom).ifEmpty('from now')} to ${formatLocal(draft.activeUntil).ifEmpty('no end')}',
                    ),
                  if (t.projectPath != null) _Fact('Project', t.projectPath!),
                ],
              ),
              if (t.enabled && t.problem != null) ...<Widget>[
                const SizedBox(height: HdsSpace.lg),
                Row(
                  key: const ValueKey<String>('sch-watch-problem'),
                  children: <Widget>[
                    Icon(Icons.warning_amber, size: 18, color: c.danger),
                    const SizedBox(width: HdsSpace.sm),
                    Expanded(
                      child: Text(switch (draft.kind) {
                        ScheduleKind.qualityResult =>
                          'Data-quality results cannot be read: ${t.problem}. They are read again every few seconds.',
                        ScheduleKind.login => 'Logins cannot be seen: ${t.problem}. They are looked for again every few seconds.',
                        ScheduleKind.sqlCondition => 'The condition cannot be checked: ${t.problem}. It is checked again at its next time.',
                        _ => 'The folder cannot be watched: ${t.problem}. It is checked again every few seconds.',
                      }, style: TextStyle(color: c.danger)),
                    ),
                  ],
                ),
              ],
              const SizedBox(height: HdsSpace.xl),
              Text('History', style: context.text.titleSmall),
              const SizedBox(height: HdsSpace.xs),
              Text(
                event
                    ? 'Every event the scheduler saw, with what it decided and why, and the run it started.'
                    : 'Every occurrence the scheduler saw, with what it decided and why, and the run it started.',
                style: TextStyle(color: c.textMuted),
              ),
              const SizedBox(height: HdsSpace.sm),
              if (ctl.history.isEmpty)
                Text(
                  'Nothing yet.',
                  key: const ValueKey<String>('sch-history-empty'),
                  style: TextStyle(color: c.textMuted),
                )
              else
                _HistoryTable(rows: ctl.history),
              const SizedBox(height: HdsSpace.xl),
              if (ctl.events.isNotEmpty) ...<Widget>[
                Text('Events', style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.sm),
                for (final e in ctl.events)
                  Padding(
                    padding: const EdgeInsets.only(bottom: HdsSpace.xs),
                    child: Text('${describeTime(e.at)}  ${e.detail}', style: TextStyle(color: c.textMuted)),
                  ),
              ],
            ],
          ),
        ),
      ],
    );
  }

  Future<void> _delete(BuildContext context) async {
    final ok = await confirmAction(
      context,
      title: 'Remove trigger "${trigger.name}"?',
      message: 'It stops running. Queued runs and runs in progress are cancelled. Its history and the pipeline are kept.',
      confirm: 'Remove',
    );
    if (ok) {
      await controller.delete(trigger);
    }
  }
}

bool _isEvent(TriggerDto t) {
  try {
    return ScheduleDraft.fromJson(t.definitionJson).isEvent;
  } on Object {
    return false;
  }
}

extension on String {
  String ifEmpty(String other) => isEmpty ? other : this;
}

class _Fact extends StatelessWidget {
  const _Fact(this.label, this.value, {super.key});

  final String label;
  final String value;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(minWidth: 140, maxWidth: 360),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          label,
          style: TextStyle(color: context.hds.textMuted, fontSize: HdsType.small),
        ),
        const SizedBox(height: HdsSpace.xxs),
        Text(value),
      ],
    ),
  );
}

class _HistoryTable extends StatelessWidget {
  const _HistoryTable({required this.rows});

  final List<OccurrenceDto> rows;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget cell(Widget child, {int flex = 1}) => Expanded(
      flex: flex,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
        child: child,
      ),
    );
    Widget head(String s, {int flex = 1}) => cell(
      Text(
        s,
        style: TextStyle(color: c.textMuted, fontSize: HdsType.small, fontWeight: FontWeight.w600),
      ),
      flex: flex,
    );
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: c.border),
        borderRadius: BorderRadius.circular(HdsRadius.sm),
      ),
      child: Column(
        children: <Widget>[
          Container(
            color: c.gridHeader,
            child: Row(children: <Widget>[head('Due', flex: 3), head('Outcome', flex: 2), head('Why', flex: 4), head('Run', flex: 4)]),
          ),
          for (final (i, o) in rows.indexed)
            Container(
              key: ValueKey<String>('sch-history-$i'),
              color: i.isOdd ? c.gridStripe : null,
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  cell(Text(o.key.startsWith('manual:') ? '${describeTime(o.scheduledFor)} (now)' : describeTime(o.scheduledFor)), flex: 3),
                  cell(
                    Align(
                      alignment: Alignment.centerLeft,
                      child: StatusBadge(label: outcomeOf(o), tone: _tone(outcomeOf(o))),
                    ),
                    flex: 2,
                  ),
                  cell(Text(o.reason), flex: 4),
                  cell(
                    Text(
                      o.runId == null
                          ? (o.requestState == 'cancelled' || o.requestState == 'failed' ? 'did not start; see events' : '')
                          : 'Run ${o.runId}${o.runFinishedAt == null ? '' : ', ended ${describeTime(o.runFinishedAt!)}'}'
                                '${(o.runMessage ?? '').isEmpty ? '' : ': ${o.runMessage}'}',
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                    ),
                    flex: 4,
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

// ---- editor -------------------------------------------------------------------------------

/// Create or edit a trigger, with a preview of its next runs.
class TriggerDialog extends StatefulWidget {
  const TriggerDialog({super.key, required this.controller, this.trigger});

  final SchedulerController controller;
  final TriggerDto? trigger;

  @override
  State<TriggerDialog> createState() => _TriggerDialogState();
}

class _TriggerDialogState extends State<TriggerDialog> {
  late final ScheduleDraft _d = widget.trigger == null
      ? ScheduleDraft(timezone: widget.controller.status?.localTimezone ?? 'UTC')
      : ScheduleDraft.fromJson(widget.trigger!.definitionJson);
  late final TextEditingController _name = TextEditingController(text: widget.trigger?.name ?? '');
  late final TextEditingController _every = TextEditingController(text: '${_d.every}');
  late final TextEditingController _time = TextEditingController(text: '${_two(_d.hour)}:${_two(_d.minute)}');
  late final TextEditingController _cron = TextEditingController(text: _d.cron);
  late final TextEditingController _tz = TextEditingController(text: _d.timezone);
  late final TextEditingController _once = TextEditingController(text: formatLocal(_d.once));
  late final TextEditingController _window = TextEditingController(text: '${_d.windowMinutes}');
  late final TextEditingController _windowStart = TextEditingController(text: formatLocal(_d.windowStart));
  late final TextEditingController _delay = TextEditingController(text: '${_d.windowDelayMinutes}');
  late final TextEditingController _catchUp = TextEditingController(text: '${_d.catchUpMax}');
  late final TextEditingController _from = TextEditingController(text: formatLocal(_d.activeFrom));
  late final TextEditingController _until = TextEditingController(text: formatLocal(_d.activeUntil));
  late final TextEditingController _concurrent = TextEditingController(text: '${widget.trigger?.maxConcurrent ?? 1}');
  late final TextEditingController _commit = TextEditingController(text: widget.trigger?.sourceCommit ?? '');
  late final TextEditingController _folder = TextEditingController(text: _d.folder);
  late final TextEditingController _pattern = TextEditingController(text: _d.pattern);
  late final TextEditingController _settle = TextEditingController(text: '${_d.stableSecs}');
  late final TextEditingController _condDb = TextEditingController(text: _d.conditionDatabase);
  late final TextEditingController _condSql = TextEditingController(text: _d.conditionSql);
  late final TextEditingController _event = TextEditingController(text: _d.eventName);
  late final TextEditingController _condEvery = TextEditingController(text: '${_d.conditionEveryMinutes}');
  late String? _pipeline = widget.trigger?.pipelineId ?? widget.controller.pipelines.firstOrNull?.id;
  late bool _enabled = widget.trigger?.enabled ?? true;

  List<PreviewDto> _preview = <PreviewDto>[];

  /// The project's data-quality rules, for the tables a quality trigger can
  /// watch (null until listed).
  List<QualityRuleDto>? _rules;
  String? _rulesError;
  bool _rulesAsked = false;
  String? _problem;
  String? _saveError;
  bool _saving = false;
  Timer? _debounce;
  int _seq = 0;

  static String _two(int v) => v.toString().padLeft(2, '0');

  List<TextEditingController> get _all => <TextEditingController>[
    _name,
    _every,
    _time,
    _cron,
    _tz,
    _once,
    _window,
    _windowStart,
    _delay,
    _catchUp,
    _from,
    _until,
    _concurrent,
    _commit,
    _folder,
    _pattern,
    _settle,
    _condDb,
    _condSql,
    _condEvery,
    _event,
  ];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _changed();
      }
    });
    if (_d.kind == ScheduleKind.qualityResult) {
      unawaited(_loadRules());
    }
  }

  Future<void> _loadRules() async {
    if (_rulesAsked) {
      return;
    }
    _rulesAsked = true;
    try {
      final list = await widget.controller.engine.qualityRules();
      if (mounted) {
        setState(() => _rules = list);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _rulesError = describeError(e));
      }
    }
  }

  @override
  void dispose() {
    _debounce?.cancel();
    for (final c in _all) {
      c.dispose();
    }
    super.dispose();
  }

  /// Read the fields into the draft; returns what is wrong, if anything.
  String? _read() {
    int? n(TextEditingController c) => int.tryParse(c.text.trim());
    final d = _d;
    if (d.kind == ScheduleKind.minutes || d.kind == ScheduleKind.hours) {
      final v = n(_every);
      if (v == null) {
        return 'Enter how often, as a number.';
      }
      d.every = v;
    }
    if (d.kind == ScheduleKind.daily || d.kind == ScheduleKind.weekdays || d.kind == ScheduleKind.weekly) {
      final m = RegExp(r'^(\d{1,2}):(\d{2})$').firstMatch(_time.text.trim());
      if (m == null) {
        return 'Enter the time as hh:mm.';
      }
      d
        ..hour = int.parse(m.group(1)!)
        ..minute = int.parse(m.group(2)!);
    }
    d
      ..cron = _cron.text
      ..timezone = _tz.text.trim();
    if (d.kind == ScheduleKind.once) {
      d.once = parseLocal(_once.text);
    }
    if (d.kind == ScheduleKind.window) {
      d
        ..windowMinutes = n(_window) ?? 0
        ..windowStart = parseLocal(_windowStart.text)
        ..windowDelayMinutes = n(_delay) ?? 0;
    }
    if (d.kind == ScheduleKind.fileArrival) {
      final settle = n(_settle);
      if (settle == null) {
        return 'Enter how many seconds a file must stay unchanged, as a number.';
      }
      d
        ..folder = _folder.text
        ..pattern = _pattern.text
        ..stableSecs = settle;
    }
    if (d.kind == ScheduleKind.sqlCondition) {
      final every = n(_condEvery);
      if (every == null) {
        return 'Enter how many minutes between checks, as a number.';
      }
      d
        ..conditionDatabase = _condDb.text
        ..conditionSql = _condSql.text
        ..conditionEveryMinutes = every;
    }
    if (d.kind == ScheduleKind.customEvent) {
      d.eventName = _event.text;
    }
    d.catchUpMax = n(_catchUp) ?? 0;
    for (final (field, label) in <(TextEditingController, String)>[(_from, 'start'), (_until, 'end')]) {
      if (field.text.trim().isNotEmpty && parseLocal(field.text) == null) {
        return 'Enter the $label of the active period as yyyy-mm-dd hh:mm.';
      }
    }
    d
      ..activeFrom = parseLocal(_from.text)
      ..activeUntil = parseLocal(_until.text);
    final c = n(_concurrent);
    if (c == null || c < 1 || c > 16) {
      return 'Runs at once must be between 1 and 16.';
    }
    return d.problem;
  }

  void _changed() {
    setState(() {
      _problem = _read();
      _saveError = null;
    });
    _debounce?.cancel();
    if (_problem != null || _d.isEvent) {
      // Event triggers have no times to preview.
      setState(() => _preview = <PreviewDto>[]);
      return;
    }
    final json = _d.toJson();
    final seq = ++_seq;
    _debounce = Timer(const Duration(milliseconds: 250), () async {
      final (list, error) = await widget.controller.preview(json);
      if (!mounted || seq != _seq) {
        return;
      }
      setState(() {
        _preview = list;
        _problem = error;
      });
    });
  }

  Future<void> _save() async {
    final problem = _read();
    final name = _name.text.trim();
    if (problem != null || name.isEmpty || _pipeline == null) {
      setState(() => _problem = problem ?? (name.isEmpty ? 'Give the trigger a name.' : 'Choose a pipeline.'));
      return;
    }
    setState(() => _saving = true);
    final error = await widget.controller.save(
      id: widget.trigger?.id,
      name: name,
      definitionJson: _d.toJson(),
      enabled: _enabled,
      pipelineId: _pipeline!,
      maxConcurrent: int.parse(_concurrent.text.trim()),
      sourceCommit: _commit.text.trim(),
    );
    if (!mounted) {
      return;
    }
    if (error == null) {
      Navigator.pop(context);
    } else {
      setState(() {
        _saving = false;
        _saveError = error;
      });
    }
  }

  Widget _field(String key, String label, TextEditingController c, {String? hint, double width = 160, bool mono = false}) => SizedBox(
    width: width,
    child: TextField(
      key: ValueKey<String>(key),
      controller: c,
      style: mono ? context.mono : null,
      decoration: InputDecoration(labelText: label, hintText: hint, isDense: true, border: const OutlineInputBorder()),
      onChanged: (_) => _changed(),
    ),
  );

  Future<void> _browse() async {
    final picked = await AppScope.of(context).dialogs.folder(confirm: 'Watch This Folder');
    if (!mounted || picked == null) {
      return;
    }
    _folder.text = picked;
    _changed();
  }

  /// What an event trigger does, in place of the preview of times.
  String _eventNote(ScheduleDraft d) => switch (d.kind) {
    ScheduleKind.appStart =>
      'Runs once each time the app starts while the trigger is on (not when you save it). '
          'If another copy of the app is running the schedules, that copy\'s start counts instead. '
          'The background runtime counts starts of the app, not its own.',
    ScheduleKind.pipelineFinished =>
      'Runs each time a run of that pipeline ${switch (d.upstreamOn) {
            UpstreamOn.succeeded => 'succeeds',
            UpstreamOn.failed => 'fails or is interrupted',
            UpstreamOn.completed => 'ends (succeeds, fails or is interrupted; not when cancelled)',
          }}. ${d.includeManual ? 'Runs you start yourself count too.' : 'Only runs started by triggers count.'} '
          'Runs that ended while the trigger was off do not count. Chains that would loop are refused.',
    ScheduleKind.fileArrival =>
      'Runs once for each matching file, when it has not changed for ${d.stableSecs} second${d.stableSecs == 1 ? '' : 's'}. '
          'Files already there when the trigger starts watching (or is turned back on) are noted, not run. '
          'A file replaced with new content runs again. The folder is checked every few seconds; nothing is uploaded.',
    ScheduleKind.qualityResult =>
      'Runs once for each data-quality check of the project in which '
          '${d.qualityOn == QualityOn.failed ? 'a rule of severity failure' : 'any rule'}'
          '${d.qualityAsset.isEmpty ? '' : ' about ${qualityTableLabel(d.qualityAsset)}'} does not hold'
          '${d.qualityOn == QualityOn.warning ? ', warnings included' : ''}: checks run from the Catalogue or by a pipeline\'s '
          'Data quality activity. Checks that ended while the trigger was off do not count. Checks made by runs a data-quality '
          'trigger started (directly, or through pipelines they finish) are noted, not run, so a fix that does not work does not '
          'start itself again. Rules that could not be checked or were skipped do not count.',
    ScheduleKind.sqlCondition =>
      'Runs the query every ${d.conditionEveryMinutes == 1 ? 'minute' : '${d.conditionEveryMinutes} minutes'} and reads the first column '
          'of its first row. ${d.conditionOn == SqlConditionOn.changes ? 'A run starts each time that value changes' : 'A run starts each time that value turns true (anything but empty, NULL, 0, false, no or off) after not being true'}. '
          'The first check only notes the value. The query must be one statement that reads; only a fingerprint of the value is kept. '
          'The app checks on connections it has open; the background runtime only on connections allowed for runs without the app.',
    ScheduleKind.login =>
      'Runs once for each login of yours to this computer while the trigger is on'
          '${d.loginRemote ? ', logins over the network included' : ' (not logins over the network)'}. '
          'Logins are read from the system every few seconds by whichever of the app and the background runtime runs the schedules; '
          'the background runtime only sees them if it runs at the time. Linux only for now (systemd-logind).',
    ScheduleKind.resume =>
      'Runs once each time the computer wakes from sleep (asleep for at least 90 seconds) while the app or the background '
          'runtime runs the schedules. Setting the clock forward by more than that counts as a wake too.',
    ScheduleKind.customEvent =>
      'Runs once each time the event "${d.eventName.trim().isEmpty ? 'name' : d.eventName.trim()}" is raised while the trigger is on: '
          'with Raise event on the Schedules page, or from a terminal or another program with '
          '`hds-runtime raise-event ${d.eventName.trim().isEmpty ? 'name' : d.eventName.trim()}`. '
          'Events raised while the trigger is off, or before it was saved, do not count. Nothing leaves this computer.',
    _ => '',
  };

  /// The connection, query and cadence of a SQL-condition trigger.
  List<Widget> _conditionFields(ScheduleDraft d) {
    final connections = AppScope.of(context).connections;
    final current = d.conditionConnectionId;
    final known = current.isEmpty || connections.connections.any((x) => x.id == current);
    return <Widget>[
      SizedBox(
        width: 260,
        child: DropdownButtonFormField<String>(
          key: const ValueKey<String>('sch-cond-connection'),
          isExpanded: true,
          initialValue: known && current.isNotEmpty ? current : null,
          decoration: InputDecoration(
            labelText: 'Connection',
            isDense: true,
            border: const OutlineInputBorder(),
            errorText: known ? null : 'Unknown connection $current',
          ),
          items: <DropdownMenuItem<String>>[
            for (final x in connections.connections)
              DropdownMenuItem<String>(
                value: x.id,
                child: Text('${x.name}${connections.isConnected(x.id) ? '' : ' (not connected)'}', overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: (String? v) {
            d.conditionConnectionId = v ?? '';
            _changed();
          },
        ),
      ),
      _field('sch-cond-db', 'Database', _condDb, hint: 'Empty: the current one', width: 180),
      _field('sch-cond-every', 'Check every (minutes)', _condEvery, width: 170),
      SizedBox(
        width: 230,
        child: DropdownButtonFormField<SqlConditionOn>(
          key: const ValueKey<String>('sch-cond-on'),
          isExpanded: true,
          initialValue: d.conditionOn,
          decoration: const InputDecoration(labelText: 'Run when', isDense: true, border: OutlineInputBorder()),
          items: const <DropdownMenuItem<SqlConditionOn>>[
            DropdownMenuItem<SqlConditionOn>(value: SqlConditionOn.becomesTrue, child: Text('It becomes true')),
            DropdownMenuItem<SqlConditionOn>(value: SqlConditionOn.changes, child: Text('Its value changes')),
          ],
          onChanged: (SqlConditionOn? v) {
            if (v != null) {
              d.conditionOn = v;
              _changed();
            }
          },
        ),
      ),
      SizedBox(
        width: 640,
        child: TextField(
          key: const ValueKey<String>('sch-cond-sql'),
          controller: _condSql,
          style: context.mono,
          minLines: 3,
          maxLines: 8,
          decoration: const InputDecoration(
            labelText: 'Query (one statement that reads)',
            hintText: "SELECT count(*) > 0 FROM orders WHERE state = 'new'",
            isDense: true,
            border: OutlineInputBorder(),
          ),
          onChanged: (_) => _changed(),
        ),
      ),
    ];
  }

  /// The table and outcome a data-quality trigger watches for.
  List<Widget> _qualityFields(ScheduleDraft d) {
    final assets = <String>{for (final r in _rules ?? const <QualityRuleDto>[]) r.asset}.toList()
      ..sort((String a, String b) => qualityTableLabel(a).compareTo(qualityTableLabel(b)));
    final gone = d.qualityAsset.isNotEmpty && _rules != null && _rulesError == null && !assets.contains(d.qualityAsset);
    if (d.qualityAsset.isNotEmpty && !assets.contains(d.qualityAsset)) {
      assets.insert(0, d.qualityAsset);
    }
    return <Widget>[
      SizedBox(
        width: 300,
        child: DropdownButtonFormField<String>(
          key: const ValueKey<String>('sch-quality-asset'),
          isExpanded: true,
          initialValue: d.qualityAsset,
          decoration: const InputDecoration(labelText: 'Table', isDense: true, border: OutlineInputBorder()),
          items: <DropdownMenuItem<String>>[
            const DropdownMenuItem<String>(value: '', child: Text('Any table')),
            for (final a in assets)
              DropdownMenuItem<String>(
                value: a,
                child: Text(qualityTableLabel(a), overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: (String? v) {
            d.qualityAsset = v ?? '';
            _changed();
          },
        ),
      ),
      SizedBox(
        width: 230,
        child: DropdownButtonFormField<QualityOn>(
          key: const ValueKey<String>('sch-quality-on'),
          isExpanded: true,
          initialValue: d.qualityOn,
          decoration: const InputDecoration(labelText: 'When', isDense: true, border: OutlineInputBorder()),
          items: const <DropdownMenuItem<QualityOn>>[
            DropdownMenuItem<QualityOn>(value: QualityOn.failed, child: Text('A rule fails')),
            DropdownMenuItem<QualityOn>(value: QualityOn.warning, child: Text('A rule fails or warns')),
          ],
          onChanged: (QualityOn? v) {
            if (v != null) {
              d.qualityOn = v;
              _changed();
            }
          },
        ),
      ),
      if (_rulesError != null)
        Text(
          'The rules could not be listed ($_rulesError); a trigger for any table still works.',
          key: const ValueKey<String>('sch-quality-rules-error'),
          style: TextStyle(color: context.hds.textMuted, fontSize: HdsType.small),
        )
      else if (gone)
        Text(
          'The project has no rules about this table now; the trigger runs again once it has.',
          key: const ValueKey<String>('sch-quality-gone'),
          style: TextStyle(color: context.hds.textMuted, fontSize: HdsType.small),
        )
      else if (_rules != null && _rules!.isEmpty)
        Text(
          'This project has no data-quality rules yet; add them in the Catalogue, Quality.',
          key: const ValueKey<String>('sch-quality-none'),
          style: TextStyle(color: context.hds.textMuted, fontSize: HdsType.small),
        ),
    ];
  }

  List<Widget> _maintenance(BuildContext context, ScheduleDraft d, List<String> zones) {
    final c = context.hds;
    Future<void> edit(int? index) async {
      final current = index == null ? MaintenanceDraft(timezone: d.timezone.isEmpty ? 'UTC' : d.timezone) : d.maintenance[index];
      final result = await showDialog<MaintenanceDraft>(
        context: context,
        builder: (BuildContext context) => _WindowDialog(window: current, zones: zones),
      );
      if (result == null || !mounted) {
        return;
      }
      if (index == null) {
        d.maintenance.add(result);
      } else {
        d.maintenance[index] = result;
      }
      _changed();
    }

    return <Widget>[
      const SizedBox(height: HdsSpace.md),
      Row(
        children: <Widget>[
          Expanded(child: Text('Maintenance windows', style: context.text.titleSmall)),
          TextButton.icon(
            key: const ValueKey<String>('sch-window-add'),
            onPressed: d.maintenance.length >= 16 ? null : () => unawaited(edit(null)),
            icon: const Icon(Icons.add, size: 16),
            label: const Text('Add window'),
          ),
        ],
      ),
      if (d.maintenance.isEmpty)
        Text(
          'None: runs start whenever they are due.',
          style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
        )
      else
        for (final (i, w) in d.maintenance.indexed)
          Row(
            key: ValueKey<String>('sch-window-$i'),
            children: <Widget>[
              Icon(Icons.construction_outlined, size: 16, color: c.textMuted),
              const SizedBox(width: HdsSpace.xs),
              Expanded(child: Text(w.describe(), overflow: TextOverflow.ellipsis)),
              IconButton(
                key: ValueKey<String>('sch-window-edit-$i'),
                tooltip: 'Edit window',
                icon: const Icon(Icons.edit_outlined, size: 16),
                onPressed: () => unawaited(edit(i)),
              ),
              IconButton(
                key: ValueKey<String>('sch-window-remove-$i'),
                tooltip: 'Remove window',
                icon: const Icon(Icons.close, size: 16),
                onPressed: () {
                  d.maintenance.removeAt(i);
                  _changed();
                },
              ),
            ],
          ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final d = _d;
    final pipelines = widget.controller.pipelines;
    final usesZone = d.cronExpression != null;
    final zones = widget.controller.timezones;
    return AlertDialog(
      title: Text(widget.trigger == null ? 'New trigger' : 'Edit trigger'),
      content: SizedBox(
        width: 620,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Expanded(child: _field('sch-name', 'Name', _name, width: double.infinity)),
                  const SizedBox(width: HdsSpace.md),
                  Expanded(
                    child: DropdownButtonFormField<String>(
                      key: const ValueKey<String>('sch-pipeline'),
                      initialValue: pipelines.any((PipelineSummaryDto p) => p.id == _pipeline) ? _pipeline : null,
                      isExpanded: true,
                      decoration: const InputDecoration(labelText: 'Pipeline', isDense: true, border: OutlineInputBorder()),
                      items: <DropdownMenuItem<String>>[
                        for (final p in pipelines)
                          DropdownMenuItem<String>(
                            value: p.id,
                            child: Text(p.name, overflow: TextOverflow.ellipsis),
                          ),
                      ],
                      onChanged: (String? v) => setState(() => _pipeline = v),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: HdsSpace.xs),
              Text(
                'Saving publishes the pipeline as it is now; the trigger runs that version until it is saved again.',
                style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
              ),
              const SizedBox(height: HdsSpace.lg),
              Wrap(
                spacing: HdsSpace.md,
                runSpacing: HdsSpace.md,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: <Widget>[
                  SizedBox(
                    width: 230,
                    child: DropdownButtonFormField<ScheduleKind>(
                      key: const ValueKey<String>('sch-kind'),
                      isExpanded: true,
                      initialValue: d.kind,
                      decoration: const InputDecoration(labelText: 'Runs', isDense: true, border: OutlineInputBorder()),
                      items: const <DropdownMenuItem<ScheduleKind>>[
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.minutes, child: Text('Every N minutes')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.hours, child: Text('Every N hours')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.daily, child: Text('Daily')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.weekdays, child: Text('Weekdays')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.weekly, child: Text('Weekly')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.cron, child: Text('Cron expression')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.once, child: Text('Once')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.window, child: Text('Time windows')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.appStart, child: Text('When the app starts')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.pipelineFinished, child: Text('When a pipeline finishes')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.fileArrival, child: Text('When a file arrives')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.qualityResult, child: Text('When data-quality rules fail')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.sqlCondition, child: Text('When a SQL condition holds')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.customEvent, child: Text('When an event is raised')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.login, child: Text('When you log in')),
                        DropdownMenuItem<ScheduleKind>(value: ScheduleKind.resume, child: Text('When the computer wakes')),
                      ],
                      onChanged: (ScheduleKind? v) {
                        if (v != null) {
                          d.kind = v;
                          if (v == ScheduleKind.qualityResult) {
                            unawaited(_loadRules());
                          }
                          _changed();
                        }
                      },
                    ),
                  ),
                  if (d.kind == ScheduleKind.minutes || d.kind == ScheduleKind.hours)
                    _field('sch-every', d.kind == ScheduleKind.hours ? 'Hours' : 'Minutes', _every, width: 110),
                  if (d.kind == ScheduleKind.weekly)
                    SizedBox(
                      width: 150,
                      child: DropdownButtonFormField<int>(
                        key: const ValueKey<String>('sch-weekday'),
                        isExpanded: true,
                        initialValue: d.weekday,
                        decoration: const InputDecoration(labelText: 'Day', isDense: true, border: OutlineInputBorder()),
                        items: <DropdownMenuItem<int>>[
                          for (final (i, n) in weekdayNames.indexed) DropdownMenuItem<int>(value: i, child: Text(n)),
                        ],
                        onChanged: (int? v) {
                          if (v != null) {
                            d.weekday = v;
                            _changed();
                          }
                        },
                      ),
                    ),
                  if (d.kind == ScheduleKind.daily || d.kind == ScheduleKind.weekdays || d.kind == ScheduleKind.weekly)
                    _field('sch-time', 'At (hh:mm)', _time, width: 110),
                  if (d.kind == ScheduleKind.cron) _field('sch-cron', 'Cron (min hour day month weekday)', _cron, width: 280, mono: true),
                  if (usesZone)
                    SizedBox(
                      width: 220,
                      child: Autocomplete<String>(
                        initialValue: TextEditingValue(text: _tz.text),
                        optionsBuilder: (TextEditingValue v) {
                          final q = v.text.toLowerCase();
                          return zones.where((String z) => z.toLowerCase().contains(q)).take(30);
                        },
                        onSelected: (String z) {
                          _tz.text = z;
                          _changed();
                        },
                        fieldViewBuilder: (BuildContext context, TextEditingController text, FocusNode focus, VoidCallback submit) =>
                            TextField(
                              key: const ValueKey<String>('sch-tz'),
                              controller: text,
                              focusNode: focus,
                              decoration: const InputDecoration(labelText: 'Time zone', isDense: true, border: OutlineInputBorder()),
                              onChanged: (String v) {
                                _tz.text = v;
                                _changed();
                              },
                            ),
                      ),
                    ),
                  if (d.kind == ScheduleKind.once) _field('sch-once', 'At (yyyy-mm-dd hh:mm)', _once, width: 200),
                  if (d.kind == ScheduleKind.window) ...<Widget>[
                    _field('sch-window', 'Window (minutes)', _window, width: 140),
                    _field('sch-window-start', 'First window starts', _windowStart, hint: 'yyyy-mm-dd hh:mm', width: 190),
                    _field('sch-window-delay', 'Run after (minutes)', _delay, width: 150),
                  ],
                  if (d.kind == ScheduleKind.pipelineFinished) ...<Widget>[
                    SizedBox(
                      width: 240,
                      child: DropdownButtonFormField<String>(
                        key: const ValueKey<String>('sch-upstream'),
                        isExpanded: true,
                        initialValue: pipelines.any((PipelineSummaryDto p) => p.id == d.upstreamPipelineId) ? d.upstreamPipelineId : null,
                        decoration: const InputDecoration(labelText: 'After pipeline', isDense: true, border: OutlineInputBorder()),
                        items: <DropdownMenuItem<String>>[
                          for (final p in pipelines)
                            DropdownMenuItem<String>(
                              value: p.id,
                              child: Text(p.name, overflow: TextOverflow.ellipsis),
                            ),
                        ],
                        onChanged: (String? v) {
                          d.upstreamPipelineId = v;
                          _changed();
                        },
                      ),
                    ),
                    SizedBox(
                      width: 150,
                      child: DropdownButtonFormField<UpstreamOn>(
                        key: const ValueKey<String>('sch-upstream-on'),
                        isExpanded: true,
                        initialValue: d.upstreamOn,
                        decoration: const InputDecoration(labelText: 'When it', isDense: true, border: OutlineInputBorder()),
                        items: const <DropdownMenuItem<UpstreamOn>>[
                          DropdownMenuItem<UpstreamOn>(value: UpstreamOn.succeeded, child: Text('Succeeds')),
                          DropdownMenuItem<UpstreamOn>(value: UpstreamOn.failed, child: Text('Fails')),
                          DropdownMenuItem<UpstreamOn>(value: UpstreamOn.completed, child: Text('Ends either way')),
                        ],
                        onChanged: (UpstreamOn? v) {
                          if (v != null) {
                            d.upstreamOn = v;
                            _changed();
                          }
                        },
                      ),
                    ),
                    SizedBox(
                      width: 230,
                      child: CheckboxListTile(
                        key: const ValueKey<String>('sch-include-manual'),
                        contentPadding: EdgeInsets.zero,
                        dense: true,
                        controlAffinity: ListTileControlAffinity.leading,
                        value: d.includeManual,
                        onChanged: (bool? v) {
                          d.includeManual = v ?? false;
                          _changed();
                        },
                        title: const Text('Count runs you start too'),
                      ),
                    ),
                  ],
                  if (d.kind == ScheduleKind.fileArrival) ...<Widget>[
                    _field('sch-folder', 'Folder (full path)', _folder, width: 420, mono: true),
                    OutlinedButton.icon(
                      key: const ValueKey<String>('sch-browse'),
                      onPressed: () => unawaited(_browse()),
                      icon: const Icon(Icons.folder_open, size: 18),
                      label: const Text('Browse'),
                    ),
                    _field('sch-pattern', 'Files', _pattern, hint: '*.csv; *.parquet', width: 180, mono: true),
                    _field('sch-settle', 'Unchanged for (seconds)', _settle, width: 180),
                    SizedBox(
                      width: 190,
                      child: CheckboxListTile(
                        key: const ValueKey<String>('sch-recursive'),
                        contentPadding: EdgeInsets.zero,
                        dense: true,
                        controlAffinity: ListTileControlAffinity.leading,
                        value: d.recursive,
                        onChanged: (bool? v) {
                          d.recursive = v ?? false;
                          _changed();
                        },
                        title: const Text('Include subfolders'),
                      ),
                    ),
                  ],
                  if (d.kind == ScheduleKind.qualityResult) ..._qualityFields(d),
                  if (d.kind == ScheduleKind.sqlCondition) ..._conditionFields(d),
                  if (d.kind == ScheduleKind.login)
                    SizedBox(
                      width: 300,
                      child: CheckboxListTile(
                        key: const ValueKey<String>('sch-login-remote'),
                        contentPadding: EdgeInsets.zero,
                        dense: true,
                        controlAffinity: ListTileControlAffinity.leading,
                        value: d.loginRemote,
                        onChanged: (bool? v) {
                          d.loginRemote = v ?? false;
                          _changed();
                        },
                        title: const Text('Count logins over the network (SSH)'),
                      ),
                    ),
                  if (d.kind == ScheduleKind.customEvent)
                    _field('sch-event-name', 'Event name', _event, hint: 'orders_ready', width: 260, mono: true),
                ],
              ),
              const SizedBox(height: HdsSpace.lg),
              Wrap(
                spacing: HdsSpace.md,
                runSpacing: HdsSpace.md,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: <Widget>[
                  if (!d.isEvent)
                    SizedBox(
                      width: 260,
                      child: DropdownButtonFormField<MissedPolicy>(
                        key: const ValueKey<String>('sch-missed'),
                        initialValue: d.missed,
                        isExpanded: true,
                        decoration: const InputDecoration(
                          labelText: 'Runs missed while closed',
                          isDense: true,
                          border: OutlineInputBorder(),
                        ),
                        items: const <DropdownMenuItem<MissedPolicy>>[
                          DropdownMenuItem<MissedPolicy>(value: MissedPolicy.runLatest, child: Text('Run the latest once')),
                          DropdownMenuItem<MissedPolicy>(value: MissedPolicy.skip, child: Text('Skip them')),
                          DropdownMenuItem<MissedPolicy>(value: MissedPolicy.runAll, child: Text('Catch up, oldest first')),
                        ],
                        onChanged: (MissedPolicy? v) {
                          if (v != null) {
                            d.missed = v;
                            _changed();
                          }
                        },
                      ),
                    ),
                  if (!d.isEvent && d.missed == MissedPolicy.runAll) _field('sch-catch-up', 'At most', _catchUp, width: 100),
                  _field('sch-concurrent', 'Runs at once', _concurrent, width: 110),
                  Tooltip(
                    message:
                        'Empty: the pipeline as the project folder holds it now. A commit, branch or tag: '
                        'the pipeline as that commit holds it; a run refuses a recipe, notebook or script '
                        'that no longer matches the commit.',
                    child: _field('sch-commit', 'Git commit', _commit, hint: 'empty: working folder', width: 200, mono: true),
                  ),
                  _field('sch-from', 'Active from', _from, hint: 'yyyy-mm-dd hh:mm', width: 170),
                  _field('sch-until', 'Active until', _until, hint: 'yyyy-mm-dd hh:mm', width: 170),
                ],
              ),
              if (!d.isEvent) ..._maintenance(context, d, zones),
              const SizedBox(height: HdsSpace.sm),
              CheckboxListTile(
                key: const ValueKey<String>('sch-enabled'),
                contentPadding: EdgeInsets.zero,
                dense: true,
                controlAffinity: ListTileControlAffinity.leading,
                value: _enabled,
                onChanged: (bool? v) => setState(() => _enabled = v ?? true),
                title: Text(d.isEvent ? 'On (watches for its event)' : 'On (runs on its schedule)'),
              ),
              const Divider(),
              Text(d.isEvent ? 'What starts it' : 'Next runs', style: context.text.titleSmall),
              const SizedBox(height: HdsSpace.xs),
              if (_problem != null)
                Text(
                  _problem!,
                  key: const ValueKey<String>('sch-problem'),
                  style: TextStyle(color: c.danger),
                )
              else if (d.isEvent)
                Text(
                  _eventNote(d),
                  key: const ValueKey<String>('sch-event-note'),
                  style: TextStyle(color: c.textMuted),
                )
              else if (_preview.isEmpty)
                Text(
                  'None in the next year.',
                  key: const ValueKey<String>('sch-preview-none'),
                  style: TextStyle(color: c.textMuted),
                )
              else
                for (final (i, p) in _preview.indexed)
                  Text(
                    (p.windowStart == null
                            ? describeTime(p.at)
                            : '${describeTime(p.at)}  (window ${describeTime(p.windowStart!)} to ${describeTime(p.windowEnd!)})') +
                        (p.maintenance == null ? '' : '  · ${p.maintenance}'),
                    key: ValueKey<String>('sch-preview-$i'),
                    style: p.maintenance == null ? context.mono : context.mono.copyWith(color: c.warning),
                  ),
              if (usesZone)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.xs),
                  child: Text(
                    'Shown in this computer\'s time.',
                    style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                  ),
                ),
              if (_saveError != null)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.sm),
                  child: Text(
                    _saveError!,
                    key: const ValueKey<String>('sch-save-error'),
                    style: TextStyle(color: c.danger),
                  ),
                ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: _saving ? null : () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('sch-save'),
          onPressed: _saving ? null : () => unawaited(_save()),
          child: Text(widget.trigger == null ? 'Create' : 'Save'),
        ),
      ],
    );
  }
}

/// Edit one maintenance window.
class _WindowDialog extends StatefulWidget {
  const _WindowDialog({required this.window, required this.zones});

  final MaintenanceDraft window;
  final List<String> zones;

  @override
  State<_WindowDialog> createState() => _WindowDialogState();
}

class _WindowDialogState extends State<_WindowDialog> {
  late final TextEditingController _name = TextEditingController(text: widget.window.name);
  late final TextEditingController _start = TextEditingController(text: widget.window.start);
  late final TextEditingController _end = TextEditingController(text: widget.window.end);
  late final Set<String> _days = <String>{...widget.window.days};
  late String _zone = widget.window.timezone;
  late bool _skip = widget.window.skip;
  String? _problem;

  @override
  void dispose() {
    _name.dispose();
    _start.dispose();
    _end.dispose();
    super.dispose();
  }

  MaintenanceDraft get _draft =>
      MaintenanceDraft(name: _name.text, days: _days, start: _start.text.trim(), end: _end.text.trim(), timezone: _zone, skip: _skip);

  void _save() {
    final w = _draft;
    final problem = w.problem;
    if (problem != null) {
      setState(() => _problem = problem);
      return;
    }
    Navigator.pop(context, w);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final zones = <String>{...widget.zones, _zone}.toList()..sort();
    Widget field(String key, String label, TextEditingController ctl, {String? hint, double width = 120}) => SizedBox(
      width: width,
      child: TextField(
        key: ValueKey<String>(key),
        controller: ctl,
        decoration: InputDecoration(labelText: label, hintText: hint, isDense: true, border: const OutlineInputBorder()),
        onChanged: (_) => setState(() => _problem = null),
      ),
    );
    return AlertDialog(
      title: const Text('Maintenance window'),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            field('win-name', 'Name (optional)', _name, hint: 'Backups', width: double.infinity),
            const SizedBox(height: HdsSpace.md),
            Wrap(
              spacing: HdsSpace.md,
              runSpacing: HdsSpace.md,
              children: <Widget>[
                field('win-start', 'From', _start, hint: 'hh:mm'),
                field('win-end', 'To', _end, hint: 'hh:mm'),
                SizedBox(
                  width: 190,
                  child: DropdownButtonFormField<String>(
                    key: const ValueKey<String>('win-zone'),
                    initialValue: _zone,
                    isExpanded: true,
                    decoration: const InputDecoration(labelText: 'Time zone', isDense: true, border: OutlineInputBorder()),
                    items: <DropdownMenuItem<String>>[
                      for (final z in zones)
                        DropdownMenuItem<String>(
                          value: z,
                          child: Text(z, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: (String? v) => setState(() => _zone = v ?? _zone),
                  ),
                ),
              ],
            ),
            const SizedBox(height: HdsSpace.md),
            Text(
              'Starts on (none ticked: every day)',
              style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
            ),
            const SizedBox(height: HdsSpace.xs),
            Wrap(
              spacing: HdsSpace.xs,
              children: <Widget>[
                for (final (day, label) in windowDays)
                  FilterChip(
                    key: ValueKey<String>('win-day-$day'),
                    label: Text(label),
                    selected: _days.contains(day),
                    onSelected: (bool on) => setState(() => on ? _days.add(day) : _days.remove(day)),
                  ),
              ],
            ),
            const SizedBox(height: HdsSpace.md),
            RadioGroup<bool>(
              groupValue: _skip,
              onChanged: (bool? v) => setState(() => _skip = v ?? false),
              child: const Column(
                children: <Widget>[
                  RadioListTile<bool>(
                    key: ValueKey<String>('win-hold'),
                    value: false,
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    title: Text('Hold runs until it ends, then follow the missed-run setting'),
                  ),
                  RadioListTile<bool>(
                    key: ValueKey<String>('win-skip'),
                    value: true,
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    title: Text('Skip runs due inside it'),
                  ),
                ],
              ),
            ),
            Text(
              'A window that ends at or before its start ends the next day.',
              style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
            ),
            if (_problem != null)
              Padding(
                padding: const EdgeInsets.only(top: HdsSpace.sm),
                child: Text(
                  _problem!,
                  key: const ValueKey<String>('win-problem'),
                  style: TextStyle(color: c.danger),
                ),
              ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(key: const ValueKey<String>('win-save'), onPressed: _save, child: const Text('Done')),
      ],
    );
  }
}

const List<String> _weekdayShort = <String>['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const List<String> _monthShort = <String>['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/// The runs turned-on timed triggers are due to start over the next week,
/// by day in this computer's time, with what maintenance windows do to them.
class _CalendarDialog extends StatefulWidget {
  const _CalendarDialog({required this.controller});

  final SchedulerController controller;

  @override
  State<_CalendarDialog> createState() => _CalendarDialogState();
}

class _CalendarDialogState extends State<_CalendarDialog> {
  @override
  void initState() {
    super.initState();
    widget.controller.calendar = null;
    unawaited(widget.controller.loadCalendar());
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = widget.controller;
    return AlertDialog(
      title: const Text('Next 7 days'),
      content: SizedBox(
        width: 560,
        height: 460,
        child: ListenableBuilder(
          listenable: ctl,
          builder: (BuildContext context, _) {
            final list = ctl.calendar;
            if (list == null) {
              return const HdsLoadingView();
            }
            if (ctl.calendarError != null) {
              return Text(
                'The calendar could not be read: ${ctl.calendarError}',
                key: const ValueKey<String>('sch-calendar-error'),
                style: TextStyle(color: c.danger),
              );
            }
            if (list.isEmpty) {
              return Text(
                'No timed trigger that is on is due in the next 7 days. Event triggers run when their event happens.',
                key: const ValueKey<String>('sch-calendar-empty'),
                style: TextStyle(color: c.textMuted),
              );
            }
            final days = <DateTime, List<CalendarEntryDto>>{};
            for (final e in list) {
              final t = DateTime.parse(e.at).toLocal();
              days.putIfAbsent(DateTime(t.year, t.month, t.day), () => <CalendarEntryDto>[]).add(e);
            }
            String two(int v) => v.toString().padLeft(2, '0');
            return ListView(
              children: <Widget>[
                for (final MapEntry(key: day, value: entries) in days.entries) ...<Widget>[
                  Padding(
                    padding: const EdgeInsets.only(top: HdsSpace.sm, bottom: HdsSpace.xs),
                    child: Text(
                      '${_weekdayShort[day.weekday - 1]} ${day.day} ${_monthShort[day.month - 1]} · ${entries.length} run${entries.length == 1 ? '' : 's'}',
                      key: ValueKey<String>('sch-calendar-day-${day.year}-${two(day.month)}-${two(day.day)}'),
                      style: context.text.titleSmall,
                    ),
                  ),
                  for (final e in entries)
                    InkWell(
                      key: ValueKey<String>('sch-calendar-${e.triggerId}-${e.at}'),
                      onTap: () {
                        Navigator.pop(context);
                        unawaited(ctl.select(e.triggerId));
                      },
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 3),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            SizedBox(
                              width: 56,
                              child: Builder(
                                builder: (BuildContext context) {
                                  final t = DateTime.parse(e.at).toLocal();
                                  return Text('${two(t.hour)}:${two(t.minute)}', style: context.mono);
                                },
                              ),
                            ),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Text(e.triggerName, overflow: TextOverflow.ellipsis),
                                  if (e.maintenance != null)
                                    Text(
                                      e.maintenance!,
                                      style: TextStyle(color: c.warning, fontSize: HdsType.small),
                                    ),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                ],
              ],
            );
          },
        ),
      ),
      actions: <Widget>[TextButton(onPressed: () => Navigator.pop(context), child: const Text('Close'))],
    );
  }
}
