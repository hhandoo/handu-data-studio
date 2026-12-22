import 'dart:async';
import 'dart:math' as math;

import 'package:design_system/design_system.dart';
import 'package:flutter/gestures.dart' show PointerHoverEvent;
import 'package:material_ui/material_ui.dart';

import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import 'catalog_controller.dart';
import 'catalog_page.dart' show catalogTime;
import 'quality_controller.dart';
import 'quality_dialogs.dart';

/// The Quality view of the Catalogue: a scorecard per table, the rules of
/// the selected table with their latest results and examples of failing
/// rows from the last run, and the pass rate of past runs.
class QualityView extends StatelessWidget {
  const QualityView({super.key, required this.controller, required this.onOpenAsset});

  final CatalogController controller;

  /// Shows an asset in the Assets view.
  final void Function(String key) onOpenAsset;

  @override
  Widget build(BuildContext context) {
    final q = controller.quality;
    return ListenableBuilder(
      listenable: q,
      builder: (BuildContext context, _) {
        final c = context.hds;
        final Widget body;
        if (!q.loaded) {
          body = Center(child: q.loading ? const HdsSpinner(size: 28) : const SizedBox.shrink());
        } else if (q.rules.isEmpty) {
          body = EmptyState(
            key: const ValueKey<String>('q-empty'),
            icon: Icons.fact_check_outlined,
            title: 'No data-quality rules yet',
            message:
                'Rules check warehouse and connection tables: missing values, uniqueness and duplicates, types, ranges, '
                'allowed values and patterns, references to other tables, freshness, schema, row counts, and your own SQL. '
                'They are kept in the project; their results stay on this computer.',
            actions: <Widget>[
              FilledButton(
                key: const ValueKey<String>('q-add-empty'),
                onPressed: () => _addRule(context, controller, q.selected),
                child: const Text('Add Rule…'),
              ),
            ],
          );
        } else {
          body = LayoutBuilder(
            builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
              axis: Axis.horizontal,
              initialExtent: box.maxWidth < 1000 ? 280 : 320,
              minFirst: 240,
              minSecond: 420,
              first: Material(
                color: c.panel,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border(right: BorderSide(color: c.border)),
                  ),
                  child: _Scorecards(controller: controller),
                ),
              ),
              second: _RulesPane(controller: controller, onOpenAsset: onOpenAsset),
            ),
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _QualityBar(controller: controller),
            if (q.loading || q.running) const HdsActivityBar() else const SizedBox(height: 2),
            Expanded(child: body),
          ],
        );
      },
    );
  }
}

Future<void> _addRule(BuildContext context, CatalogController ctl, String? asset) async {
  final key = asset ?? await showQualityTablePicker(context, ctl.engine);
  if (key == null || !context.mounted) {
    return;
  }
  final saved = await showQualityRuleDialog(context, ctl.quality, blankQualityRule(key));
  if (saved != null && ctl.quality.selected != null && ctl.quality.selected != saved.asset) {
    await ctl.quality.select(saved.asset);
  }
}

Future<void> _approveFlow(BuildContext context, QualityController q, QualityRuleDto rule) async {
  final c = context.hds;
  final ok = await showDialog<bool>(
    context: context,
    builder: (BuildContext ctx) => AlertDialog(
      title: Text('Approve the ${rule.kind == 'custom_python' ? 'Python' : 'query'} of "${rule.name}"?'),
      content: SizedBox(
        width: 560,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              rule.kind == 'custom_python'
                  ? 'This Python was written or changed somewhere else, such as in a pull. It runs in a Python kernel on this '
                        'computer, with your permissions, only once you approve it here. Read all of it first.'
                  : 'This query was written or changed somewhere else, such as in a pull. It runs against the table\'s database '
                        'on this computer only once you approve it here. Read it first; only a single query that reads is accepted.',
            ),
            const SizedBox(height: HdsSpace.md),
            Container(
              key: const ValueKey<String>('q-approve-sql'),
              constraints: const BoxConstraints(maxHeight: 260),
              padding: const EdgeInsets.all(HdsSpace.md),
              decoration: BoxDecoration(
                color: c.panelAlt,
                borderRadius: BorderRadius.circular(HdsRadius.sm),
                border: Border.all(color: c.border),
              ),
              child: SingleChildScrollView(
                child: SelectableText(
                  rule.kind == 'custom_python' ? rule.code : rule.sql,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: HdsType.body),
                ),
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('q-approve-confirm'),
          onPressed: () => Navigator.of(ctx).pop(true),
          child: const Text('Approve'),
        ),
      ],
    ),
  );
  if (ok == true) {
    await q.approve(rule);
  }
}

Future<void> _deleteFlow(BuildContext context, QualityController q, QualityRuleDto rule) async {
  final ok = await confirmAction(
    context,
    title: 'Remove the rule "${rule.name}"?',
    message: 'It is removed from the project, and its results from this computer.',
    confirm: 'Remove',
  );
  if (ok) {
    await q.delete(rule);
  }
}

class _QualityBar extends StatelessWidget {
  const _QualityBar({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final q = controller.quality;
    final asset = q.selected;
    final enabled = q.shownRules.where((QualityRuleDto r) => r.enabled).length;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm),
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          if (q.running) ...<Widget>[
            OutlinedButton.icon(
              key: const ValueKey<String>('q-stop'),
              onPressed: q.stopping ? null : q.stop,
              icon: const Icon(Icons.stop, size: 16),
              label: Text(q.stopping ? 'Stopping…' : 'Stop'),
            ),
            const SizedBox(width: HdsSpace.md),
            Flexible(
              child: Text(
                q.stopping ? 'Stopping after the rule being checked…' : 'Checking ${q.runningWhat ?? ''}…',
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: c.textMuted),
              ),
            ),
          ] else
            FilledButton.icon(
              key: const ValueKey<String>('q-run'),
              onPressed: enabled == 0 || q.saving ? null : () => unawaited(q.run(asset: asset)),
              icon: const Icon(Icons.play_arrow, size: 16),
              label: Text(asset == null ? 'Run All Checks' : 'Run Checks of ${qualityTableName(asset)}'),
            ),
          const SizedBox(width: HdsSpace.sm),
          TextButton.icon(
            key: const ValueKey<String>('q-add'),
            onPressed: q.saving ? null : () => _addRule(context, controller, asset),
            icon: const Icon(Icons.add, size: 16),
            label: const Text('Add Rule…'),
          ),
          const Spacer(),
          if (q.lastRun != null && !q.running)
            Text(
              'Last run here ${catalogTime(q.lastRun!.finishedAt)}${q.lastRun!.cancelled ? ' (stopped)' : ''}',
              key: const ValueKey<String>('q-last-run'),
              style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
            ),
        ],
      ),
    );
  }
}

// ---- scorecards -----------------------------------------------------------------------------

String _score(double? s) => s == null ? '–' : '${s.round()}%';

class _Scorecards extends StatelessWidget {
  const _Scorecards({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final q = controller.quality;
    int sum(int Function(QualityScorecardDto) f) => q.scorecards.fold(0, (int a, QualityScorecardDto x) => a + f(x));
    final passed = sum((QualityScorecardDto x) => x.passed);
    final checked = passed + sum((QualityScorecardDto x) => x.warnings) + sum((QualityScorecardDto x) => x.failed);
    final cards = <String, QualityScorecardDto>{for (final s in q.scorecards) s.asset: s};
    return ListView(
      key: const ValueKey<String>('q-cards'),
      padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
      children: <Widget>[
        _CardRow(
          key: const ValueKey<String>('q-card-all'),
          selected: q.selected == null,
          title: 'All tables',
          subtitle: '${q.rules.length} rule(s) on ${q.assets.length} table(s)',
          score: checked == 0 ? null : passed * 100 / checked,
          counts: (
            passed: passed,
            warnings: sum((QualityScorecardDto x) => x.warnings),
            failed: sum((QualityScorecardDto x) => x.failed),
            errors: sum((QualityScorecardDto x) => x.errors),
            notRun: sum((QualityScorecardDto x) => x.notRun),
          ),
          onTap: () => unawaited(q.select(null)),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(HdsSpace.lg, HdsSpace.md, HdsSpace.lg, HdsSpace.xs),
          child: Text('TABLES', style: context.text.labelSmall?.copyWith(color: c.textSubtle)),
        ),
        for (final asset in q.assets)
          _CardRow(
            key: ValueKey<String>('q-card-$asset'),
            selected: q.selected == asset,
            title: cards[asset]?.name ?? qualityTableName(asset),
            subtitle: qualityTableLocation(asset),
            score: cards[asset]?.score,
            counts: cards[asset] == null
                ? null
                : (
                    passed: cards[asset]!.passed,
                    warnings: cards[asset]!.warnings,
                    failed: cards[asset]!.failed,
                    errors: cards[asset]!.errors,
                    notRun: cards[asset]!.notRun,
                  ),
            onTap: () => unawaited(q.select(asset)),
          ),
      ],
    );
  }
}

typedef _Counts = ({int passed, int warnings, int failed, int errors, int notRun});

class _CardRow extends StatelessWidget {
  const _CardRow({
    super.key,
    required this.selected,
    required this.title,
    required this.subtitle,
    required this.score,
    required this.counts,
    required this.onTap,
  });

  final bool selected;
  final String title;
  final String subtitle;
  final double? score;

  /// Null: every rule of the table is turned off.
  final _Counts? counts;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final n = counts;
    final scoreColor = score == null
        ? c.textSubtle
        : score! >= 100
        ? c.success
        : n != null && n.failed > 0
        ? c.danger
        : c.warning;
    final parts = <String>[
      if (n == null) 'every rule is off',
      if (n != null && n.failed > 0) '${n.failed} failed',
      if (n != null && n.warnings > 0) '${n.warnings} warning(s)',
      if (n != null && n.errors > 0) '${n.errors} error(s)',
      if (n != null && n.notRun > 0) '${n.notRun} not run',
      if (n != null && n.failed + n.warnings + n.errors + n.notRun == 0 && n.passed > 0) 'all ${n.passed} passed',
    ];
    return Material(
      color: selected ? c.selection : Colors.transparent,
      child: InkWell(
        onTap: onTap,
        hoverColor: c.hover,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm + 2),
          child: Row(
            children: <Widget>[
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                    Text(
                      subtitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                    ),
                    if (parts.isNotEmpty)
                      Text(
                        parts.join(' · '),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: c.textSubtle, fontSize: HdsType.caption),
                      ),
                  ],
                ),
              ),
              const SizedBox(width: HdsSpace.md),
              Tooltip(
                message: score == null ? 'No rule checked yet' : 'Share of checked rules that passed',
                child: Text(
                  _score(score),
                  style: TextStyle(fontSize: HdsType.headline, fontWeight: FontWeight.w600, color: scoreColor),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// ---- rules ----------------------------------------------------------------------------------

String qualityRuleSummary(QualityRuleDto r) {
  String cols(List<String> l) => l.join(', ');
  final check = switch (r.kind) {
    'not_null' => '${r.column} is never empty',
    'unique' => '${cols(r.columns)} unique',
    'duplicates' => r.columns.isEmpty ? 'no two rows are the same' : 'no two rows share ${cols(r.columns)}',
    'type' =>
      '${r.column}: ${(qualityValueTypes.where(((String, String) t) => t.$1 == r.valueType).firstOrNull?.$2 ?? r.valueType).toLowerCase()}',
    'range' => '${r.column} from ${r.min ?? '…'} to ${r.max ?? '…'}',
    'allowed_values' => '${r.column} is one of ${r.values.length} value(s)',
    'pattern' => '${r.column} matches ${r.pattern}',
    'references' => '${cols(r.columns)} → ${qualityTableName(r.refAsset)} (${cols(r.refColumns)})',
    'freshness' =>
      'newest ${r.column} at most ${r.maxAgeHours == r.maxAgeHours.roundToDouble() ? r.maxAgeHours.toInt() : r.maxAgeHours} h old',
    'schema' => '${r.expectedColumns.length} expected column(s)${r.allowExtra ? ', others allowed' : ''}',
    'row_count' => '${r.min ?? '0'} to ${r.max ?? 'any number of'} rows',
    'reconcile' => 'as many rows as ${qualityTableName(r.refAsset)} (±${r.tolerancePercent}%)',
    'custom_sql' => 'rows returned by a query',
    'custom_python' => 'rows found by check(df) in Python',
    _ => r.unreadable ?? 'a check this version cannot read',
  };
  final limits = <String>[
    if (r.maxFailed != null) 'up to ${r.maxFailed} failing row(s)',
    if (r.maxFailedPercent != null) 'up to ${r.maxFailedPercent}% failing',
  ];
  return limits.isEmpty ? check : '$check · ${limits.join(' and ')}';
}

class _RulesPane extends StatelessWidget {
  const _RulesPane({required this.controller, required this.onOpenAsset});

  final CatalogController controller;
  final void Function(String key) onOpenAsset;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final q = controller.quality;
    final asset = q.selected;
    final rules = q.shownRules;
    final card = q.selectedCard;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          WorkspaceHeader(
            key: const ValueKey<String>('q-header'),
            title: asset == null ? 'All tables' : qualityTableName(asset),
            subtitle: asset == null
                ? '${q.rules.length} rule(s) on ${q.assets.length} table(s)'
                : '${qualityTableLocation(asset)} · ${rules.length} rule(s)',
            leading: const IconTile(icon: Icons.fact_check_outlined, size: 34),
            actions: <Widget>[
              if (asset != null)
                TextButton.icon(
                  key: const ValueKey<String>('q-open-asset'),
                  onPressed: () => onOpenAsset(asset),
                  icon: const Icon(Icons.info_outline, size: 16),
                  label: const Text('Show in Assets'),
                ),
              if (card != null)
                Tooltip(
                  message: 'Share of checked rules that passed',
                  child: Text('Score ${_score(card.score)}', key: const ValueKey<String>('q-score'), style: context.text.titleSmall),
                ),
            ],
          ),
          Expanded(
            child: ListView(
              key: const ValueKey<String>('q-rules'),
              padding: const EdgeInsets.all(HdsSpace.xl),
              children: <Widget>[
                SectionCard(
                  title: 'Pass rate by run',
                  icon: Icons.show_chart,
                  description: 'The share of checked rules that passed, in the last runs here (errors and skipped rules left out).',
                  child: q.trend.isEmpty
                      ? Text('No run yet.', style: TextStyle(color: c.textMuted))
                      : QualityTrendChart(key: const ValueKey<String>('q-trend'), points: q.trend),
                ),
                const SizedBox(height: HdsSpace.lg),
                SectionCard(
                  title: 'Rules',
                  icon: Icons.rule,
                  description: 'Kept in the project\'s catalog folder. Results and approvals stay on this computer.',
                  padding: EdgeInsets.zero,
                  child: rules.isEmpty
                      ? Padding(
                          padding: const EdgeInsets.all(HdsSpace.xl),
                          child: Text('No rule for this table.', style: TextStyle(color: c.textMuted)),
                        )
                      : Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            for (final (i, r) in rules.indexed) ...<Widget>[
                              if (i > 0) Divider(height: 1, color: c.border),
                              _RuleRow(controller: controller, rule: r, showTable: asset == null),
                            ],
                          ],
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

class _RuleRow extends StatelessWidget {
  const _RuleRow({required this.controller, required this.rule, required this.showTable});

  final CatalogController controller;
  final QualityRuleDto rule;
  final bool showTable;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final q = controller.quality;
    final r = rule;
    final last = r.last;
    final run = q.lastResult(r.id);
    // The last run's examples, when its result is still the rule's latest.
    final sample = run != null && last != null && run.result.runId == last.runId ? run.sample : null;
    final needsApproval = (r.kind == 'custom_sql' || r.kind == 'custom_python') && !r.approved;
    final idle = !q.running && !q.saving;
    return Padding(
      key: ValueKey<String>('q-rule-${r.id}'),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl, vertical: HdsSpace.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              SizedBox(
                width: 96,
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: r.enabled
                      ? QualityStatusBadge(status: last?.status)
                      : const StatusBadge(label: 'Off', icon: Icons.toggle_off_outlined),
                ),
              ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Flexible(
                          child: Text(
                            r.name,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(fontWeight: FontWeight.w600, color: r.enabled ? null : c.textMuted),
                          ),
                        ),
                        const SizedBox(width: HdsSpace.sm),
                        Text(
                          qualityKindLabel(r.kind),
                          style: TextStyle(color: c.textSubtle, fontSize: HdsType.caption),
                        ),
                        if (r.severity == 'warning') ...<Widget>[
                          const SizedBox(width: HdsSpace.sm),
                          Tooltip(
                            message: 'Warns instead of failing',
                            child: Text(
                              '· warns only',
                              style: TextStyle(color: c.textSubtle, fontSize: HdsType.caption),
                            ),
                          ),
                        ],
                      ],
                    ),
                    Text(
                      <String>[if (showTable) qualityTableName(r.asset), qualityRuleSummary(r)].join(' · '),
                      style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                    ),
                    if (last != null && (last.observed.isNotEmpty || last.message.isNotEmpty)) ...<Widget>[
                      const SizedBox(height: 2),
                      SelectableText(
                        last.observed.isNotEmpty ? last.observed : last.message,
                        key: ValueKey<String>('q-observed-${r.id}'),
                        style: TextStyle(color: last.status == 'error' ? c.danger : null),
                      ),
                    ],
                    if (needsApproval)
                      Padding(
                        padding: const EdgeInsets.only(top: HdsSpace.xs),
                        child: Row(
                          children: <Widget>[
                            Icon(Icons.gpp_maybe_outlined, size: 16, color: c.warning),
                            const SizedBox(width: HdsSpace.xs),
                            Flexible(
                              child: Text(
                                'Its ${r.kind == 'custom_python' ? 'Python' : 'query'} has not been approved on this computer, so it is skipped.',
                                style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                              ),
                            ),
                            TextButton(
                              key: ValueKey<String>('q-approve-${r.id}'),
                              onPressed: idle ? () => _approveFlow(context, q, r) : null,
                              child: const Text('Review and Approve…'),
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
              ),
              const SizedBox(width: HdsSpace.md),
              if (last != null)
                Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text(
                    catalogTime(last.at),
                    style: TextStyle(color: c.textSubtle, fontSize: HdsType.caption),
                  ),
                ),
              PopupMenuButton<String>(
                key: ValueKey<String>('q-rule-menu-${r.id}'),
                tooltip: 'Rule actions',
                icon: const Icon(Icons.more_horiz, size: 18),
                enabled: idle,
                onSelected: (String v) {
                  switch (v) {
                    case 'run':
                      unawaited(q.run(ruleIds: <String>[r.id]));
                    case 'edit':
                      unawaited(showQualityRuleDialog(context, q, r));
                    case 'history':
                      unawaited(showQualityHistoryDialog(context, q, r));
                    case 'toggle':
                      unawaited(q.setEnabled(r, !r.enabled));
                    case 'delete':
                      unawaited(_deleteFlow(context, q, r));
                  }
                },
                itemBuilder: (BuildContext ctx) => <PopupMenuEntry<String>>[
                  PopupMenuItem<String>(
                    key: ValueKey<String>('q-rule-run-${r.id}'),
                    value: 'run',
                    enabled: r.enabled,
                    child: const Text('Run This Rule'),
                  ),
                  PopupMenuItem<String>(
                    key: ValueKey<String>('q-rule-edit-${r.id}'),
                    value: 'edit',
                    enabled: r.kind != 'unknown',
                    child: const Text('Edit…'),
                  ),
                  PopupMenuItem<String>(key: ValueKey<String>('q-rule-history-${r.id}'), value: 'history', child: const Text('History…')),
                  PopupMenuItem<String>(
                    key: ValueKey<String>('q-rule-toggle-${r.id}'),
                    value: 'toggle',
                    enabled: r.kind != 'unknown',
                    child: Text(r.enabled ? 'Turn Off' : 'Turn On'),
                  ),
                  const PopupMenuDivider(),
                  PopupMenuItem<String>(key: ValueKey<String>('q-rule-delete-${r.id}'), value: 'delete', child: const Text('Remove…')),
                ],
              ),
            ],
          ),
          if (sample != null) ...<Widget>[
            const SizedBox(height: HdsSpace.sm),
            Padding(
              padding: const EdgeInsets.only(left: 96),
              child: QualitySampleTable(key: ValueKey<String>('q-sample-${r.id}'), sample: sample),
            ),
          ],
        ],
      ),
    );
  }
}

/// Examples of failing rows or values from the last run. Hidden columns are
/// marked; values are shown as the database returned them, cut for display.
class QualitySampleTable extends StatelessWidget {
  const QualitySampleTable({super.key, required this.sample});

  final QualitySampleDto sample;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final masked = sample.masked.toSet();
    const cellPad = EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          sample.rows.length >= 20
              ? 'The first 20 failing rows from the last run (not saved)'
              : '${sample.rows.length} failing row${sample.rows.length == 1 ? '' : 's'} from the last run (not saved)',
          style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
        ),
        const SizedBox(height: HdsSpace.xs),
        Container(
          decoration: BoxDecoration(
            border: Border.all(color: c.border),
            borderRadius: BorderRadius.circular(HdsRadius.sm),
          ),
          clipBehavior: Clip.antiAlias,
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Table(
              defaultColumnWidth: const IntrinsicColumnWidth(),
              border: TableBorder(horizontalInside: BorderSide(color: c.border)),
              children: <TableRow>[
                TableRow(
                  decoration: BoxDecoration(color: c.gridHeader),
                  children: <Widget>[
                    for (final col in sample.columns)
                      Padding(
                        padding: cellPad,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Text(
                              col,
                              style: const TextStyle(fontWeight: FontWeight.w600, fontSize: HdsType.small),
                            ),
                            if (masked.contains(col)) ...<Widget>[
                              const SizedBox(width: HdsSpace.xs),
                              Tooltip(
                                message: 'Hidden: the catalogue flags this as sensitive',
                                child: Icon(Icons.lock_outline, size: 12, color: c.textMuted),
                              ),
                            ],
                          ],
                        ),
                      ),
                  ],
                ),
                for (final row in sample.rows)
                  TableRow(
                    children: <Widget>[
                      for (final v in row)
                        Padding(
                          padding: cellPad,
                          child: ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 320),
                            child: v == null
                                ? Text(
                                    'NULL',
                                    style: TextStyle(color: c.nullValue, fontStyle: FontStyle.italic, fontSize: HdsType.small),
                                  )
                                : Text(
                                    v,
                                    maxLines: 2,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(fontSize: HdsType.small),
                                  ),
                          ),
                        ),
                    ],
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

// ---- the trend ------------------------------------------------------------------------------

double? qualityPassRate(QualityTrendPointDto p) {
  final checked = p.passed + p.warnings + p.failed;
  return checked == 0 ? null : p.passed * 100 / checked;
}

/// The pass rate of each run, oldest first: one line on one axis (0 to
/// 100%), a dot per run, and a crosshair with the run's counts on hover.
/// Runs that checked nothing leave a gap.
class QualityTrendChart extends StatefulWidget {
  const QualityTrendChart({super.key, required this.points});

  final List<QualityTrendPointDto> points;

  @override
  State<QualityTrendChart> createState() => _QualityTrendChartState();
}

class _QualityTrendChartState extends State<QualityTrendChart> {
  int? _hover;

  static const double _height = 150;
  static const double _left = 40;
  static const double _right = 12;
  static const double _top = 10;
  static const double _bottom = 22;

  double _x(int i, double width) {
    final n = widget.points.length;
    final plot = width - _left - _right;
    return n == 1 ? _left + plot / 2 : _left + plot * i / (n - 1);
  }

  int _nearest(double dx, double width) {
    var best = 0;
    var bestD = double.infinity;
    for (var i = 0; i < widget.points.length; i++) {
      final d = (dx - _x(i, width)).abs();
      if (d < bestD) {
        bestD = d;
        best = i;
      }
    }
    return best;
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final pts = widget.points;
    final rates = pts.map(qualityPassRate).toList();
    final latest = rates.lastWhere((double? r) => r != null, orElse: () => null);
    return Semantics(
      label:
          'Pass rate of the last ${pts.length} run(s)'
          '${latest == null ? '' : '; the latest ${latest.round()} percent'}',
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints box) {
          final width = box.maxWidth;
          final h = _hover;
          return MouseRegion(
            onHover: (PointerHoverEvent e) => setState(() => _hover = _nearest(e.localPosition.dx, width)),
            onExit: (_) => setState(() => _hover = null),
            child: SizedBox(
              height: _height,
              child: Stack(
                clipBehavior: Clip.none,
                children: <Widget>[
                  Positioned.fill(
                    child: CustomPaint(
                      painter: _TrendPainter(
                        rates: rates,
                        x: (int i) => _x(i, width),
                        top: _top,
                        bottom: _height - _bottom,
                        left: _left,
                        right: width - _right,
                        hover: h,
                        line: c.accent,
                        grid: c.border,
                        cross: c.borderStrong,
                        surface: c.panel,
                        label: c.textSubtle,
                        firstLabel: catalogTime(pts.first.at),
                        lastLabel: pts.length > 1 ? catalogTime(pts.last.at) : '',
                      ),
                    ),
                  ),
                  if (h != null) _tooltip(context, h, width),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Widget _tooltip(BuildContext context, int i, double width) {
    final c = context.hds;
    final p = widget.points[i];
    final rate = qualityPassRate(p);
    const tipWidth = 220.0;
    final x = _x(i, width);
    final left = (x + 12 + tipWidth > width) ? x - 12 - tipWidth : x + 12;
    return Positioned(
      left: math.max(0, left),
      top: 0,
      child: IgnorePointer(
        child: Container(
          key: const ValueKey<String>('q-trend-tip'),
          width: tipWidth,
          padding: const EdgeInsets.all(HdsSpace.sm),
          decoration: BoxDecoration(
            color: c.panel,
            borderRadius: BorderRadius.circular(HdsRadius.sm),
            border: Border.all(color: c.borderStrong),
            boxShadow: HdsElevation.raised(Theme.of(context).brightness),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                catalogTime(p.at),
                style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
              ),
              Text(rate == null ? 'Nothing checked' : '${rate.round()}% passed', style: const TextStyle(fontWeight: FontWeight.w600)),
              Text(
                '${p.passed} passed · ${p.warnings} warning(s) · ${p.failed} failed · ${p.errors} error(s)',
                style: const TextStyle(fontSize: HdsType.small),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TrendPainter extends CustomPainter {
  _TrendPainter({
    required this.rates,
    required this.x,
    required this.top,
    required this.bottom,
    required this.left,
    required this.right,
    required this.hover,
    required this.line,
    required this.grid,
    required this.cross,
    required this.surface,
    required this.label,
    required this.firstLabel,
    required this.lastLabel,
  });

  final List<double?> rates;
  final double Function(int) x;
  final double top;
  final double bottom;
  final double left;
  final double right;
  final int? hover;
  final Color line;
  final Color grid;
  final Color cross;
  final Color surface;
  final Color label;
  final String firstLabel;
  final String lastLabel;

  double _y(double rate) => bottom - (bottom - top) * rate / 100;

  void _text(Canvas canvas, String s, Offset at, {TextAlign align = TextAlign.left}) {
    final tp = TextPainter(
      text: TextSpan(
        text: s,
        style: TextStyle(color: label, fontSize: HdsType.caption),
      ),
      textDirection: TextDirection.ltr,
      textAlign: align,
    )..layout();
    final dx = switch (align) {
      TextAlign.right => at.dx - tp.width,
      TextAlign.center => at.dx - tp.width / 2,
      _ => at.dx,
    };
    tp.paint(canvas, Offset(dx, at.dy - tp.height / 2));
  }

  @override
  void paint(Canvas canvas, Size size) {
    final gridPaint = Paint()
      ..color = grid
      ..strokeWidth = 1;
    for (final v in <double>[0, 50, 100]) {
      final y = _y(v);
      canvas.drawLine(Offset(left, y), Offset(right, y), gridPaint);
      _text(canvas, '${v.toInt()}%', Offset(left - 6, y), align: TextAlign.right);
    }
    _text(canvas, firstLabel, Offset(left, bottom + 12));
    if (lastLabel.isNotEmpty) {
      _text(canvas, lastLabel, Offset(right, bottom + 12), align: TextAlign.right);
    }
    final h = hover;
    if (h != null) {
      canvas.drawLine(
        Offset(x(h), top),
        Offset(x(h), bottom),
        Paint()
          ..color = cross
          ..strokeWidth = 1,
      );
    }
    final stroke = Paint()
      ..color = line
      ..strokeWidth = 2
      ..style = PaintingStyle.stroke
      ..strokeJoin = StrokeJoin.round
      ..strokeCap = StrokeCap.round;
    Path? path;
    for (var i = 0; i < rates.length; i++) {
      final r = rates[i];
      if (r == null) {
        if (path != null) {
          canvas.drawPath(path, stroke);
        }
        path = null;
        continue;
      }
      final p = Offset(x(i), _y(r));
      if (path == null) {
        path = Path()..moveTo(p.dx, p.dy);
      } else {
        path.lineTo(p.dx, p.dy);
      }
    }
    if (path != null) {
      canvas.drawPath(path, stroke);
    }
    final ring = Paint()..color = surface;
    final dot = Paint()..color = line;
    for (var i = 0; i < rates.length; i++) {
      final r = rates[i];
      if (r == null) {
        continue;
      }
      final p = Offset(x(i), _y(r));
      final radius = i == h ? 6.0 : 4.0;
      canvas.drawCircle(p, radius + 2, ring);
      canvas.drawCircle(p, radius, dot);
    }
  }

  @override
  bool shouldRepaint(_TrendPainter old) =>
      old.rates != rates || old.hover != hover || old.line != line || old.surface != surface || old.firstLabel != firstLabel;
}
