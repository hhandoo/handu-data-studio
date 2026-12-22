import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../shell/actions.dart';
import 'catalog_controller.dart';
import 'catalog_dialogs.dart';
import 'lineage_view.dart';
import 'quality_controller.dart' show qualityTableKinds;
import 'quality_view.dart';

/// "2026-12-20T09:05:00.000Z" as local "2026-12-20 10:05".
String catalogTime(String? iso) {
  final t = iso == null ? null : DateTime.tryParse(iso)?.toLocal();
  if (t == null) {
    return iso ?? '';
  }
  String two(int n) => n.toString().padLeft(2, '0');
  return '${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}:${two(t.minute)}';
}

IconData catalogKindIcon(String? kind) => switch (kind) {
  'warehouse_table' || 'db_table' || 'model_table' => Icons.table_chart_outlined,
  'warehouse_view' || 'db_view' => Icons.visibility_outlined,
  'warehouse_external' => Icons.link,
  'file' => Icons.description_outlined,
  'pipeline' => Icons.account_tree_outlined,
  'notebook' => Icons.menu_book_outlined,
  'recipe' => Icons.auto_fix_high_outlined,
  _ => Icons.sticky_note_2_outlined,
};

HdsTone _classTone(String? c) => switch (c) {
  'restricted' => HdsTone.danger,
  'confidential' => HdsTone.warning,
  'internal' => HdsTone.info,
  _ => HdsTone.neutral,
};

/// Catalogue workspace: search the open project's data assets, describe,
/// classify and tag them, follow schema changes, and keep a glossary.
class CatalogPage extends StatefulWidget {
  const CatalogPage({super.key});

  @override
  State<CatalogPage> createState() => _CatalogPageState();
}

class _CatalogPageState extends State<CatalogPage> {
  CatalogController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).catalog;
    if (!identical(ctl, _ctl)) {
      _ctl?.removeListener(_maybeLoad);
      _ctl = ctl;
      ctl.addListener(_maybeLoad);
      _maybeLoad();
    }
  }

  /// Loads the catalogue of a project opened while the workspace is shown.
  void _maybeLoad() {
    final ctl = _ctl;
    if (ctl != null && ctl.hasProject && !ctl.loaded && !ctl.searching) {
      unawaited(ctl.ensureLoaded());
    }
  }

  @override
  void dispose() {
    _ctl?.removeListener(_maybeLoad);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.catalog]),
      builder: (BuildContext context, _) {
        final ctl = scope.catalog;
        final c = context.hds;
        if (scope.app.project == null) {
          final a = AppActions(context);
          return Material(
            color: c.canvas,
            child: EmptyState(
              icon: Icons.manage_search,
              title: 'The catalogue belongs to a project',
              message:
                  'Open a project to find, describe, classify and tag its files, tables, models, recipes, pipelines and '
                  'notebooks, keep a glossary, and follow schema changes. What you write is kept in the project folder, '
                  'so it travels with the project and with Git.',
              actions: <Widget>[FilledButton(onPressed: a.openProject, child: const Text('Open Project'))],
            ),
          );
        }
        return _Workspace(controller: ctl);
      },
    );
  }
}

Future<void> _scanFlow(BuildContext context, CatalogController ctl) async {
  final scope = AppScope.of(context);
  final req = await showScanDialog(context, scope.connections, scope.app);
  if (req != null) {
    await ctl.scanConnection(req.id, req.name, database: req.database, maxObjects: req.maxObjects);
  }
}

/// Asks before unsaved edits to the selected asset are dropped. True when
/// it is fine to go on.
Future<bool> _leaveEdit(BuildContext context, CatalogController ctl) async {
  if (!ctl.dirty) {
    return true;
  }
  return confirmAction(
    context,
    title: 'Discard your changes to ${ctl.asset?.name ?? 'this asset'}?',
    message: 'What you changed in its description, classification, tags or column notes is not saved yet.',
    confirm: 'Discard',
  );
}

/// Shows [key] in the Assets view (asking first if edits would be dropped).
Future<void> _openAsset(BuildContext context, CatalogController ctl, String key) async {
  if (key != ctl.selectedKey && !await _leaveEdit(context, ctl)) {
    return;
  }
  ctl.setView(CatalogView.assets);
  await ctl.select(key);
}

class _Workspace extends StatelessWidget {
  const _Workspace({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final idle = ctl.busy == null;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          HdsToolbar(
            children: <Widget>[
              HdsViewTabs(
                key: const ValueKey<String>('cat-views'),
                labels: const <String>['Assets', 'Lineage', 'Quality', 'Glossary'],
                counts: <int?>[ctl.result?.total, null, null, ctl.glossary.length],
                selected: ctl.view.index,
                onChanged: (int i) => ctl.setView(CatalogView.values[i]),
              ),
              const ToolbarSeparator(),
              TextButton.icon(
                key: const ValueKey<String>('cat-refresh'),
                onPressed: idle ? ctl.refresh : null,
                icon: const Icon(Icons.refresh, size: 16),
                label: const Text('Refresh'),
              ),
              Tooltip(
                message: 'Reads the tables and views of an open connection',
                child: TextButton.icon(
                  key: const ValueKey<String>('cat-scan'),
                  onPressed: idle ? () => _scanFlow(context, ctl) : null,
                  icon: const Icon(Icons.storage_outlined, size: 16),
                  label: const Text('Read a Connection…'),
                ),
              ),
              if (ctl.view == CatalogView.glossary) ...<Widget>[
                const ToolbarSeparator(),
                TextButton.icon(
                  key: const ValueKey<String>('cat-new-term'),
                  onPressed: idle ? () => _editTerm(context, ctl, null) : null,
                  icon: const Icon(Icons.add, size: 16),
                  label: const Text('New Term'),
                ),
              ],
              const Spacer(),
              if (ctl.busy != null) Text(ctl.busy!, style: TextStyle(color: c.textMuted)),
            ],
          ),
          if (ctl.busy != null || ctl.searching) const HdsActivityBar() else const SizedBox(height: 2),
          Expanded(
            child: switch (ctl.view) {
              CatalogView.assets => _AssetsView(controller: ctl),
              CatalogView.lineage => LineageView(controller: ctl, onOpenAsset: (String key) => unawaited(_openAsset(context, ctl, key))),
              CatalogView.quality => QualityView(controller: ctl, onOpenAsset: (String key) => unawaited(_openAsset(context, ctl, key))),
              CatalogView.glossary => _GlossaryView(controller: ctl),
            },
          ),
        ],
      ),
    );
  }
}

// ---- assets -------------------------------------------------------------------------------

class _AssetsView extends StatelessWidget {
  const _AssetsView({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
        axis: Axis.horizontal,
        initialExtent: box.maxWidth < 1000 ? 340 : 420,
        minFirst: 280,
        minSecond: 360,
        first: Material(
          color: c.panel,
          child: DecoratedBox(
            decoration: BoxDecoration(
              border: Border(right: BorderSide(color: c.border)),
            ),
            child: _ResultsPanel(controller: controller),
          ),
        ),
        second: _AssetDetail(controller: controller),
      ),
    );
  }
}

class _ResultsPanel extends StatefulWidget {
  const _ResultsPanel({required this.controller});

  final CatalogController controller;

  @override
  State<_ResultsPanel> createState() => _ResultsPanelState();
}

class _ResultsPanelState extends State<_ResultsPanel> {
  late final TextEditingController _query = TextEditingController(text: widget.controller.query);

  @override
  void didUpdateWidget(covariant _ResultsPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_query.text != widget.controller.query) {
      _query.text = widget.controller.query;
    }
  }

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = widget.controller;
    final r = ctl.result;
    final hits = ctl.hits;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(HdsSpace.md, HdsSpace.md, HdsSpace.md, HdsSpace.xs),
          child: TextField(
            key: const ValueKey<String>('cat-search'),
            controller: _query,
            onChanged: ctl.setQuery,
            onSubmitted: (_) => unawaited(ctl.search()),
            style: const TextStyle(fontSize: HdsType.body),
            decoration: const InputDecoration(
              isDense: true,
              hintText: 'Search names, columns, descriptions, tags, terms',
              prefixIcon: Icon(Icons.search, size: 16),
              prefixIconConstraints: BoxConstraints(minWidth: 28),
              // The theme's padding keeps the field at least 24 px tall (WCAG
              // target size; checked by accessibility_test.dart).
              border: OutlineInputBorder(),
            ),
          ),
        ),
        _FilterBar(controller: ctl),
        Padding(
          padding: const EdgeInsets.fromLTRB(HdsSpace.lg, HdsSpace.xs, HdsSpace.lg, HdsSpace.xs),
          child: Text(
            r == null
                ? ''
                : r.total > hits.length
                ? 'Showing the best ${hits.length} of ${r.total}'
                : '${r.total} ${r.total == 1 ? 'asset' : 'assets'}',
            key: const ValueKey<String>('cat-count'),
            style: context.text.bodySmall?.copyWith(color: c.textMuted),
          ),
        ),
        Divider(height: 1, color: c.border),
        Expanded(
          child: !ctl.loaded
              ? const HdsSkeletonList()
              : hits.isEmpty
              ? EmptyState(
                  icon: Icons.manage_search,
                  title: ctl.query.isNotEmpty || catalogFilterActive(ctl.filter) ? 'Nothing matches' : 'Nothing found yet',
                  message: ctl.query.isNotEmpty || catalogFilterActive(ctl.filter)
                      ? 'Try fewer words or clear the filters.'
                      : 'Add datasets, recipes, pipelines, notebooks or models to the project, create warehouse tables, '
                            'or read an open connection.',
                )
              : ListView.builder(
                  key: const ValueKey<String>('cat-results'),
                  itemCount: hits.length,
                  itemExtent: 52,
                  itemBuilder: (BuildContext context, int i) => _HitRow(controller: ctl, hit: hits[i]),
                ),
        ),
      ],
    );
  }
}

class _FilterBar extends StatelessWidget {
  const _FilterBar({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final f = ctl.filter;
    final r = ctl.result;
    final term = f.term == null ? null : ctl.termById(f.term!);
    List<String> toggle(List<String> l, String v) => l.contains(v) ? (List<String>.of(l)..remove(v)) : <String>[...l, v];
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
      child: Wrap(
        spacing: HdsSpace.xs,
        runSpacing: HdsSpace.xs,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: <Widget>[
          _MultiMenu(
            key: const ValueKey<String>('cat-filter-kind'),
            label: 'Kind',
            options: catalogKinds,
            selected: f.kinds,
            onToggle: (String v) => ctl.setFilter(copyFilter(f, kinds: toggle(f.kinds, v))),
          ),
          _MultiMenu(
            key: const ValueKey<String>('cat-filter-class'),
            label: 'Classification',
            options: catalogClassifications,
            selected: f.classifications,
            onToggle: (String v) => ctl.setFilter(copyFilter(f, classifications: toggle(f.classifications, v))),
          ),
          _MultiMenu(
            key: const ValueKey<String>('cat-filter-sens'),
            label: 'Sensitivity',
            options: catalogSensitivities,
            selected: f.sensitivities,
            onToggle: (String v) => ctl.setFilter(copyFilter(f, sensitivities: toggle(f.sensitivities, v))),
          ),
          if ((r?.tags ?? const <CatalogFacetDto>[]).isNotEmpty || f.tags.isNotEmpty)
            _MultiMenu(
              key: const ValueKey<String>('cat-filter-tag'),
              label: 'Tag',
              options: <(String, String)>[
                for (final t in r?.tags ?? const <CatalogFacetDto>[]) (t.value, '${t.value}  (${t.count})'),
                for (final t in f.tags)
                  if (!(r?.tags ?? const <CatalogFacetDto>[]).any((CatalogFacetDto x) => x.value.toLowerCase() == t.toLowerCase())) (t, t),
              ],
              selected: f.tags,
              onToggle: (String v) => ctl.setFilter(copyFilter(f, tags: toggle(f.tags, v))),
            ),
          if ((r?.owners ?? const <CatalogFacetDto>[]).isNotEmpty || (f.owner ?? '').isNotEmpty)
            _MultiMenu(
              key: const ValueKey<String>('cat-filter-owner'),
              label: 'Owner',
              options: <(String, String)>[
                for (final o in r?.owners ?? const <CatalogFacetDto>[]) (o.value, '${o.value}  (${o.count})'),
                if (f.owner != null && !(r?.owners ?? const <CatalogFacetDto>[]).any((CatalogFacetDto x) => x.value == f.owner))
                  (f.owner!, f.owner!),
              ],
              selected: <String>[?f.owner],
              onToggle: (String v) => ctl.setFilter(copyFilter(f, owner: f.owner == v ? '' : v)),
            ),
          FilterChip(
            key: const ValueKey<String>('cat-filter-sensitive'),
            label: const Text('Sensitive'),
            selected: f.sensitiveOnly,
            visualDensity: VisualDensity.compact,
            onSelected: (bool v) => ctl.setFilter(copyFilter(f, sensitiveOnly: v)),
          ),
          FilterChip(
            key: const ValueKey<String>('cat-filter-drift'),
            label: const Text('Schema changes'),
            selected: f.driftOnly,
            visualDensity: VisualDensity.compact,
            onSelected: (bool v) => ctl.setFilter(copyFilter(f, driftOnly: v)),
          ),
          FilterChip(
            key: const ValueKey<String>('cat-filter-hide-missing'),
            label: const Text('Hide missing'),
            selected: f.hideMissing,
            visualDensity: VisualDensity.compact,
            onSelected: (bool v) => ctl.setFilter(copyFilter(f, hideMissing: v)),
          ),
          if (f.term != null)
            InputChip(
              key: const ValueKey<String>('cat-filter-term'),
              label: Text('Term: ${term?.name ?? f.term}'),
              visualDensity: VisualDensity.compact,
              onDeleted: () => ctl.setFilter(copyFilter(f, term: '')),
            ),
          if (catalogFilterActive(f))
            TextButton(key: const ValueKey<String>('cat-filter-clear'), onPressed: ctl.clearFilter, child: const Text('Clear')),
        ],
      ),
    );
  }
}

/// A filter button listing [options] to tick; its label counts the ticked ones.
class _MultiMenu extends StatelessWidget {
  const _MultiMenu({super.key, required this.label, required this.options, required this.selected, required this.onToggle});

  final String label;
  final List<(String, String)> options;
  final List<String> selected;
  final ValueChanged<String> onToggle;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final on = selected.isNotEmpty;
    bool ticked(String v) => selected.any((String s) => s.toLowerCase() == v.toLowerCase());
    return PopupMenuButton<String>(
      tooltip: 'Filter by ${label.toLowerCase()}',
      onSelected: onToggle,
      itemBuilder: (BuildContext context) => <PopupMenuEntry<String>>[
        for (final o in options) CheckedPopupMenuItem<String>(value: o.$1, checked: ticked(o.$1), height: 36, child: Text(o.$2)),
      ],
      child: Container(
        height: 32,
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
        decoration: BoxDecoration(
          color: on ? c.accentSoft : null,
          border: Border.all(color: on ? c.accent : c.border),
          borderRadius: BorderRadius.circular(HdsRadius.md),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              on ? '$label · ${selected.length}' : label,
              style: TextStyle(color: on ? c.accent : null, fontSize: HdsType.body),
            ),
            const SizedBox(width: HdsSpace.xxs),
            Icon(Icons.arrow_drop_down, size: 18, color: on ? c.accent : c.textMuted),
          ],
        ),
      ),
    );
  }
}

class _HitRow extends StatelessWidget {
  const _HitRow({required this.controller, required this.hit});

  final CatalogController controller;
  final CatalogHitDto hit;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final h = hit;
    final selected = ctl.selectedKey == h.key;
    final second = <String>[catalogKindLabel(h.kind), if (h.location.isNotEmpty) h.location].join(' · ');
    return Material(
      color: selected ? c.selection : Colors.transparent,
      child: InkWell(
        key: ValueKey<String>('cat-hit-${h.key}'),
        onTap: () async {
          if (selected || !await _leaveEdit(context, ctl)) {
            return;
          }
          await ctl.select(h.key);
        },
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg),
          child: Row(
            children: <Widget>[
              Icon(catalogKindIcon(h.kind), size: 18, color: h.missing ? c.textSubtle : c.accent),
              const SizedBox(width: HdsSpace.md),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      h.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontWeight: FontWeight.w600,
                        decoration: h.missing ? TextDecoration.lineThrough : null,
                        color: h.missing ? c.textMuted : null,
                      ),
                    ),
                    Text(
                      h.tags.isEmpty ? second : '$second · ${h.tags.map((String t) => '#$t').join(' ')}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodySmall?.copyWith(color: c.textMuted),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: HdsSpace.sm),
              if (h.missing)
                const StatusBadge(label: 'Missing', tone: HdsTone.danger)
              else if (!h.seenHere)
                const Tooltip(
                  message: 'Not found on this computer; the project has notes about it',
                  child: StatusBadge(label: 'Notes only'),
                ),
              if (h.openDrift > 0) ...<Widget>[
                const SizedBox(width: HdsSpace.xs),
                Tooltip(
                  message: '${h.openDrift} schema change(s) to review',
                  child: StatusBadge(label: '${h.openDrift}', icon: Icons.difference_outlined, tone: HdsTone.warning),
                ),
              ],
              if (h.sensitive) ...<Widget>[
                const SizedBox(width: HdsSpace.xs),
                Tooltip(
                  message: 'Holds sensitive data',
                  child: Icon(Icons.shield_outlined, size: 16, color: c.danger),
                ),
              ],
              if (h.classification != null) ...<Widget>[
                const SizedBox(width: HdsSpace.xs),
                StatusBadge(label: catalogLabel(catalogClassifications, h.classification!), tone: _classTone(h.classification)),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

// ---- asset detail -------------------------------------------------------------------------

class _AssetDetail extends StatelessWidget {
  const _AssetDetail({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final a = ctl.asset;
    if (ctl.selectedKey == null) {
      return Material(
        color: c.canvas,
        child: _Overview(controller: ctl),
      );
    }
    if (a == null) {
      return Material(
        color: c.canvas,
        child: Center(child: ctl.assetLoading ? const HdsSpinner(size: 28) : const Text('This asset could not be read.')),
      );
    }
    final idle = ctl.busy == null;
    final draft = ctl.draft ?? a.annotation;
    return CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.keyS, control: true): () {
          if (ctl.dirty && idle) {
            unawaited(ctl.save());
          }
        },
        const SingleActivator(LogicalKeyboardKey.keyS, meta: true): () {
          if (ctl.dirty && idle) {
            unawaited(ctl.save());
          }
        },
      },
      child: Material(
        color: c.canvas,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            WorkspaceHeader(
              key: const ValueKey<String>('cat-detail-header'),
              title: a.name,
              subtitle: <String>[
                catalogKindLabel(a.kind),
                if (a.location.isNotEmpty) a.location,
                // "table" and "view" only repeat the kind.
                if (a.detail.isNotEmpty && a.detail != 'table' && a.detail != 'view') a.detail,
              ].join(' · '),
              leading: IconTile(icon: catalogKindIcon(a.kind), size: 34),
              actions: <Widget>[
                Tooltip(
                  message: 'What it comes from and what it feeds',
                  child: TextButton.icon(
                    key: const ValueKey<String>('cat-show-lineage'),
                    onPressed: () => unawaited(ctl.showLineage(a.key)),
                    icon: const Icon(Icons.account_tree_outlined, size: 16),
                    label: const Text('Lineage'),
                  ),
                ),
                if (qualityTableKinds.contains(a.kind))
                  Tooltip(
                    message: 'Data-quality rules and results of this table',
                    child: TextButton.icon(
                      key: const ValueKey<String>('cat-show-quality'),
                      onPressed: () => unawaited(ctl.showQuality(a.key)),
                      icon: const Icon(Icons.fact_check_outlined, size: 16),
                      label: const Text('Quality'),
                    ),
                  ),
                if (ctl.dirty) ...<Widget>[
                  TextButton(
                    key: const ValueKey<String>('cat-discard'),
                    onPressed: idle ? ctl.discard : null,
                    child: const Text('Discard'),
                  ),
                  FilledButton(key: const ValueKey<String>('cat-save'), onPressed: idle ? ctl.save : null, child: const Text('Save')),
                ] else if (a.annotation.updatedAt.isNotEmpty)
                  Text('Saved ${catalogTime(a.annotation.updatedAt)}', style: TextStyle(color: c.textMuted)),
              ],
            ),
            if (a.missingSince != null)
              _Banner(
                key: const ValueKey<String>('cat-missing-banner'),
                tone: HdsTone.danger,
                text:
                    'Not found when ${_sourceLabel(a.source)} was last read (missing since ${catalogTime(a.missingSince)}). '
                    'The project keeps its notes.',
                actions: <Widget>[
                  if (!_isEmpty(a.annotation))
                    TextButton(
                      key: const ValueKey<String>('cat-move'),
                      onPressed: idle && !ctl.dirty ? () => _moveFlow(context, ctl, a) : null,
                      child: const Text('Move Notes…'),
                    ),
                  TextButton(
                    key: const ValueKey<String>('cat-forget'),
                    onPressed: idle ? () => _forgetFlow(context, ctl, a) : null,
                    child: const Text('Forget'),
                  ),
                ],
              )
            else if (!a.seenHere)
              _Banner(
                key: const ValueKey<String>('cat-notes-only-banner'),
                tone: HdsTone.info,
                text:
                    'Not found on this computer: only what the project says about it is known. '
                    '${a.key.startsWith('connection:') ? 'Read the connection to see its columns.' : 'Refresh to look again.'}',
                actions: const <Widget>[],
              ),
            if (a.openDrift > 0)
              _Banner(
                key: const ValueKey<String>('cat-drift-banner'),
                tone: HdsTone.warning,
                text: '${a.openDrift} schema change(s) since it was last reviewed. See "Schema changes" below.',
                actions: <Widget>[
                  TextButton(
                    key: const ValueKey<String>('cat-review'),
                    onPressed: idle ? ctl.reviewDrift : null,
                    child: const Text('Mark Reviewed'),
                  ),
                ],
              ),
            Expanded(
              child: ListView(
                key: const ValueKey<String>('cat-detail'),
                padding: const EdgeInsets.all(HdsSpace.xl),
                children: <Widget>[
                  SectionCard(
                    title: 'About',
                    icon: Icons.edit_note,
                    description: 'Kept in the project\'s catalog folder, so it is shared with the project.',
                    child: _AnnotationEditor(
                      key: ValueKey<String>('cat-editor-${a.key}-${ctl.draftGeneration}'),
                      controller: ctl,
                      asset: a,
                      draft: draft,
                    ),
                  ),
                  if (a.columns.isNotEmpty || draft.columns.isNotEmpty) ...<Widget>[
                    const SizedBox(height: HdsSpace.lg),
                    _ColumnsCard(controller: ctl, asset: a, draft: draft),
                  ],
                  if (a.drift.isNotEmpty) ...<Widget>[const SizedBox(height: HdsSpace.lg), _DriftCard(asset: a)],
                  const SizedBox(height: HdsSpace.lg),
                  SectionCard(
                    title: 'Where it was found',
                    icon: Icons.place_outlined,
                    child: KeyValueTable(
                      selectable: true,
                      rows: <(String, String)>[
                        ('Key', a.key),
                        ('Source', _sourceLabel(a.source)),
                        if (a.sourceDescription.isNotEmpty) ('The source says', a.sourceDescription),
                        if (a.rowEstimate != null) ('Rows (estimate)', '${a.rowEstimate}'),
                        if (a.firstSeen != null) ('First found', catalogTime(a.firstSeen)),
                        if (a.lastSeen != null) ('Last found', catalogTime(a.lastSeen)),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

bool _isEmpty(CatalogAnnotationDto a) =>
    a.description.isEmpty &&
    a.owner.isEmpty &&
    a.classification == null &&
    a.tags.isEmpty &&
    a.sensitivity.isEmpty &&
    a.terms.isEmpty &&
    a.retentionDays == null &&
    a.retentionNote.isEmpty &&
    a.columns.isEmpty;

String _sourceLabel(String source) {
  if (source == 'project') {
    return 'the project';
  }
  if (source.startsWith('warehouse:')) {
    return 'warehouse ${source.substring('warehouse:'.length)}';
  }
  if (source.startsWith('connection:')) {
    final parts = source.substring('connection:'.length).split('/').map(Uri.decodeComponent).toList();
    return parts.length == 2 ? 'connection ${parts[0]}, database ${parts[1]}' : 'connection ${parts.join(' ')}';
  }
  return source;
}

Future<void> _forgetFlow(BuildContext context, CatalogController ctl, CatalogAssetDto a) async {
  final ok = await confirmAction(
    context,
    title: 'Forget ${a.name} on this computer?',
    message:
        'It is removed from this computer\'s list of assets, with its schema history. What the project says about it '
        '(description, tags, column notes) is kept, and it comes back if it is found again.',
    confirm: 'Forget',
  );
  if (ok) {
    await ctl.forget();
  }
}

Future<void> _moveFlow(BuildContext context, CatalogController ctl, CatalogAssetDto a) async {
  final to = await showMoveNotesDialog(context, engine: ctl.engine, from: a);
  if (to != null) {
    await ctl.moveNotes(to);
  }
}

class _Banner extends StatelessWidget {
  const _Banner({super.key, required this.tone, required this.text, required this.actions});

  final HdsTone tone;
  final String text;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = switch (tone) {
      HdsTone.warning => c.warning,
      HdsTone.danger => c.danger,
      _ => c.info,
    };
    return Container(
      color: color.withValues(alpha: 0.12),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl, vertical: HdsSpace.xs),
      constraints: const BoxConstraints(minHeight: 36),
      child: Row(
        children: <Widget>[
          Icon(tone == HdsTone.danger ? Icons.error_outline : Icons.info_outline, size: 16, color: color),
          const SizedBox(width: HdsSpace.sm),
          Expanded(child: Text(text)),
          ...actions,
        ],
      ),
    );
  }
}

/// What has been read on this computer, shown when nothing is selected.
class _Overview extends StatelessWidget {
  const _Overview({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    return ListView(
      key: const ValueKey<String>('cat-overview'),
      padding: const EdgeInsets.all(HdsSpace.xl),
      children: <Widget>[
        Text('Select an asset to see and edit what the project says about it.', style: TextStyle(color: c.textMuted)),
        const SizedBox(height: HdsSpace.lg),
        SectionCard(
          title: 'Read on this computer',
          icon: Icons.history,
          description:
              'Refresh reads the project\'s files and the local warehouses. Connections are read only when you choose '
              'Read a Connection, and only their table and view definitions.',
          child: ctl.sources.isEmpty
              ? Text('Nothing has been read yet.', style: TextStyle(color: c.textMuted))
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    for (final s in ctl.sources)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: HdsSpace.xs),
                        child: Row(
                          children: <Widget>[
                            Icon(
                              s.error != null ? Icons.error_outline : Icons.check_circle_outline,
                              size: 16,
                              color: s.error != null ? c.danger : c.success,
                            ),
                            const SizedBox(width: HdsSpace.sm),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Text(_sourceLabel(s.source)),
                                  if (s.error != null)
                                    Text(s.error!, style: context.text.bodySmall?.copyWith(color: c.danger))
                                  else if (s.truncated)
                                    Text('Read only up to the limit', style: context.text.bodySmall?.copyWith(color: c.warning)),
                                ],
                              ),
                            ),
                            Text('${s.assets} · ${catalogTime(s.scannedAt)}', style: TextStyle(color: c.textMuted)),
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

/// The description, owner, classification, sensitivity, tags, terms and
/// retention of one asset. Rebuilt (new key) whenever the draft is replaced
/// from outside, so its text fields start from the draft.
class _AnnotationEditor extends StatefulWidget {
  const _AnnotationEditor({super.key, required this.controller, required this.asset, required this.draft});

  final CatalogController controller;
  final CatalogAssetDto asset;
  final CatalogAnnotationDto draft;

  @override
  State<_AnnotationEditor> createState() => _AnnotationEditorState();
}

class _AnnotationEditorState extends State<_AnnotationEditor> {
  late final TextEditingController _description = TextEditingController(text: widget.draft.description);
  late final TextEditingController _owner = TextEditingController(text: widget.draft.owner);
  late final TextEditingController _days = TextEditingController(text: widget.draft.retentionDays?.toString() ?? '');
  late final TextEditingController _retentionNote = TextEditingController(text: widget.draft.retentionNote);
  final TextEditingController _tag = TextEditingController();

  CatalogController get ctl => widget.controller;
  CatalogAnnotationDto get _d => ctl.draft ?? widget.draft;

  @override
  void dispose() {
    _description.dispose();
    _owner.dispose();
    _days.dispose();
    _retentionNote.dispose();
    _tag.dispose();
    super.dispose();
  }

  void _addTag() {
    final t = _tag.text.trim();
    if (t.isEmpty) {
      return;
    }
    _tag.clear();
    if (_d.tags.any((String x) => x.toLowerCase() == t.toLowerCase())) {
      return;
    }
    ctl.edit(copyAnnotation(_d, tags: <String>[..._d.tags, t]));
    setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final d = _d;
    final unusedTerms = ctl.glossary.where((CatalogTermDto t) => !d.terms.contains(t.id)).toList();
    Widget label(String s) => Padding(
      padding: const EdgeInsets.only(top: HdsSpace.lg, bottom: HdsSpace.xs),
      child: Text(s, style: context.text.labelLarge),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        TextField(
          key: const ValueKey<String>('cat-description'),
          controller: _description,
          minLines: 2,
          maxLines: 8,
          onChanged: (String v) => ctl.edit(copyAnnotation(_d, description: v)),
          decoration: InputDecoration(
            labelText: 'Description',
            alignLabelWithHint: true,
            helperText: widget.asset.sourceDescription.isEmpty ? null : 'The source says: ${widget.asset.sourceDescription}',
            helperMaxLines: 3,
          ),
        ),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.lg,
          runSpacing: HdsSpace.md,
          crossAxisAlignment: WrapCrossAlignment.end,
          children: <Widget>[
            SizedBox(
              width: 260,
              child: TextField(
                key: const ValueKey<String>('cat-owner'),
                controller: _owner,
                onChanged: (String v) => ctl.edit(copyAnnotation(_d, owner: v)),
                decoration: const InputDecoration(labelText: 'Owner', hintText: 'A person or team'),
              ),
            ),
            SizedBox(
              width: 220,
              child: DropdownButtonFormField<String>(
                key: const ValueKey<String>('cat-classification'),
                isExpanded: true,
                initialValue: d.classification ?? '',
                decoration: const InputDecoration(labelText: 'Classification'),
                items: <DropdownMenuItem<String>>[
                  const DropdownMenuItem<String>(value: '', child: Text('Not classified')),
                  for (final k in catalogClassifications) DropdownMenuItem<String>(value: k.$1, child: Text(k.$2)),
                ],
                onChanged: (String? v) {
                  ctl.edit(copyAnnotation(_d, classification: v ?? ''));
                  setState(() {});
                },
              ),
            ),
          ],
        ),
        label('Sensitive data in the whole asset'),
        Wrap(
          spacing: HdsSpace.xs,
          runSpacing: HdsSpace.xs,
          children: <Widget>[
            for (final s in catalogSensitivities)
              FilterChip(
                key: ValueKey<String>('cat-sens-${s.$1}'),
                label: Text(s.$2),
                selected: d.sensitivity.contains(s.$1),
                visualDensity: VisualDensity.compact,
                onSelected: (bool v) {
                  final next = <String>[
                    for (final x in catalogSensitivities)
                      if (x.$1 == s.$1 ? v : d.sensitivity.contains(x.$1)) x.$1,
                  ];
                  ctl.edit(copyAnnotation(_d, sensitivity: next));
                  setState(() {});
                },
              ),
          ],
        ),
        label('Tags'),
        Wrap(
          spacing: HdsSpace.xs,
          runSpacing: HdsSpace.xs,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            for (final t in d.tags)
              InputChip(
                key: ValueKey<String>('cat-tag-$t'),
                label: Text(t),
                visualDensity: VisualDensity.compact,
                onDeleted: () {
                  ctl.edit(copyAnnotation(_d, tags: _d.tags.where((String x) => x != t).toList()));
                  setState(() {});
                },
              ),
            SizedBox(
              width: 180,
              child: TextField(
                key: const ValueKey<String>('cat-tag-input'),
                controller: _tag,
                onSubmitted: (_) => _addTag(),
                style: const TextStyle(fontSize: HdsType.body),
                decoration: InputDecoration(
                  isDense: true,
                  hintText: 'Add a tag',
                  suffixIcon: IconButton(
                    key: const ValueKey<String>('cat-tag-add'),
                    icon: const Icon(Icons.add, size: 16),
                    tooltip: 'Add tag',
                    onPressed: _addTag,
                  ),
                ),
              ),
            ),
          ],
        ),
        label('Glossary terms'),
        Wrap(
          spacing: HdsSpace.xs,
          runSpacing: HdsSpace.xs,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            for (final id in d.terms)
              InputChip(
                key: ValueKey<String>('cat-term-$id'),
                avatar: const Icon(Icons.bookmark_outline, size: 14),
                label: Text(ctl.termById(id)?.name ?? id),
                tooltip: ctl.termById(id)?.definition,
                visualDensity: VisualDensity.compact,
                onDeleted: () {
                  ctl.edit(copyAnnotation(_d, terms: _d.terms.where((String x) => x != id).toList()));
                  setState(() {});
                },
              ),
            if (ctl.glossary.isEmpty)
              Text('Add terms in the Glossary tab.', style: TextStyle(color: c.textMuted))
            else if (unusedTerms.isNotEmpty)
              PopupMenuButton<String>(
                key: const ValueKey<String>('cat-add-term'),
                tooltip: 'Add a glossary term',
                onSelected: (String id) {
                  ctl.edit(copyAnnotation(_d, terms: <String>[..._d.terms, id]));
                  setState(() {});
                },
                itemBuilder: (BuildContext context) => <PopupMenuEntry<String>>[
                  for (final t in unusedTerms) PopupMenuItem<String>(value: t.id, height: 36, child: Text(t.name)),
                ],
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(Icons.add, size: 16, color: c.accent),
                      const SizedBox(width: HdsSpace.xxs),
                      Text('Add Term', style: TextStyle(color: c.accent)),
                    ],
                  ),
                ),
              ),
          ],
        ),
        label('Retention'),
        Wrap(
          spacing: HdsSpace.lg,
          runSpacing: HdsSpace.md,
          children: <Widget>[
            SizedBox(
              width: 160,
              child: TextField(
                key: const ValueKey<String>('cat-retention-days'),
                controller: _days,
                keyboardType: TextInputType.number,
                inputFormatters: <TextInputFormatter>[FilteringTextInputFormatter.digitsOnly, LengthLimitingTextInputFormatter(5)],
                onChanged: (String v) => ctl.edit(copyAnnotation(_d, retentionDays: int.tryParse(v) ?? 0)),
                decoration: const InputDecoration(labelText: 'Keep for (days)'),
              ),
            ),
            SizedBox(
              width: 360,
              child: TextField(
                key: const ValueKey<String>('cat-retention-note'),
                controller: _retentionNote,
                onChanged: (String v) => ctl.edit(copyAnnotation(_d, retentionNote: v)),
                decoration: const InputDecoration(labelText: 'Retention note', hintText: 'Why, or what happens after'),
              ),
            ),
          ],
        ),
        Padding(
          padding: const EdgeInsets.only(top: HdsSpace.xs),
          child: Text(
            'Declared for people and policies to read. The app never deletes data because of it.',
            style: context.text.bodySmall?.copyWith(color: c.textMuted),
          ),
        ),
      ],
    );
  }
}

class _ColumnsCard extends StatelessWidget {
  const _ColumnsCard({required this.controller, required this.asset, required this.draft});

  final CatalogController controller;
  final CatalogAssetDto asset;
  final CatalogAnnotationDto draft;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final known = asset.columns.map((CatalogAssetColumnDto x) => x.name).toSet();
    final gone = draft.columns.where((CatalogColumnNoteDto n) => !known.contains(n.column)).toList();
    final suggested = asset.columns.fold<int>(0, (int n, CatalogAssetColumnDto x) => n + _pending(x, columnNote(draft, x.name)).length);
    return SectionCard(
      title: 'Columns (${asset.columns.length})',
      icon: Icons.view_column_outlined,
      description: suggested == 0
          ? null
          : 'Some column names look like sensitive data. These are only suggestions from the names, never from the data; '
                'mark the ones that are right, then save.',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          for (final col in asset.columns) _ColumnRow(controller: ctl, column: col, note: columnNote(draft, col.name), found: true),
          for (final n in gone)
            _ColumnRow(
              controller: ctl,
              column: CatalogAssetColumnDto(
                name: n.column,
                dataType: '',
                sourceDescription: '',
                suggestions: const <CatalogSuggestionDto>[],
              ),
              note: n,
              found: false,
            ),
          if (asset.columns.isEmpty && gone.isEmpty) Text('No columns are known.', style: TextStyle(color: c.textMuted)),
        ],
      ),
    );
  }
}

/// Suggestions for [col] that its note in the draft does not settle yet.
List<CatalogSuggestionDto> _pending(CatalogAssetColumnDto col, CatalogColumnNoteDto note) =>
    col.suggestions.where((CatalogSuggestionDto s) => !note.sensitivity.contains(s.sensitivity)).toList();

class _ColumnRow extends StatelessWidget {
  const _ColumnRow({required this.controller, required this.column, required this.note, required this.found});

  final CatalogController controller;
  final CatalogAssetColumnDto column;
  final CatalogColumnNoteDto note;
  final bool found;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final col = column;
    final pending = _pending(col, note);
    final description = note.description.isNotEmpty ? note.description : col.sourceDescription;
    return Container(
      key: ValueKey<String>('cat-col-${col.name}'),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              SizedBox(
                width: 200,
                child: Text(
                  col.name,
                  style: context.mono.copyWith(fontWeight: FontWeight.w600, color: found ? null : c.textMuted),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              SizedBox(
                width: 150,
                child: Text(
                  found ? '${col.dataType}${col.nullable == false ? ' NOT NULL' : ''}' : 'not found any more',
                  style: context.mono.copyWith(color: c.textMuted),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              Expanded(
                child: Wrap(
                  spacing: HdsSpace.xs,
                  runSpacing: HdsSpace.xxs,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: <Widget>[
                    if (description.isNotEmpty) Text(description, style: TextStyle(color: note.description.isEmpty ? c.textMuted : null)),
                    for (final s in note.sensitivity)
                      StatusBadge(label: catalogLabel(catalogSensitivities, s), icon: Icons.shield_outlined, tone: HdsTone.danger),
                    for (final t in note.tags) StatusBadge(label: '#$t'),
                    for (final id in note.terms)
                      StatusBadge(label: ctl.termById(id)?.name ?? id, icon: Icons.bookmark_outline, tone: HdsTone.info),
                  ],
                ),
              ),
              ToolbarIconButton(
                key: ValueKey<String>('cat-col-edit-${col.name}'),
                icon: Icons.edit_outlined,
                tooltip: 'Describe ${col.name}',
                onPressed: ctl.busy == null
                    ? () async {
                        final next = await showColumnNoteDialog(context, note: note, dataType: col.dataType, glossary: ctl.glossary);
                        if (next != null && ctl.draft != null) {
                          ctl.editAndRebuild(withColumnNote(ctl.draft!, next));
                        }
                      }
                    : null,
              ),
            ],
          ),
          if (pending.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(left: 200, top: HdsSpace.xs),
              child: Wrap(
                spacing: HdsSpace.xs,
                runSpacing: HdsSpace.xxs,
                children: <Widget>[
                  for (final s in pending)
                    ActionChip(
                      key: ValueKey<String>('cat-suggest-${col.name}-${s.sensitivity}'),
                      avatar: Icon(Icons.lightbulb_outline, size: 14, color: c.warning),
                      label: Text(
                        'Looks like ${catalogLabel(catalogSensitivities, s.sensitivity).toLowerCase()} data ("${s.matched}") · Mark',
                      ),
                      visualDensity: VisualDensity.compact,
                      onPressed: () => ctl.acceptSuggestion(col.name, s.sensitivity),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _DriftCard extends StatelessWidget {
  const _DriftCard({required this.asset});

  final CatalogAssetDto asset;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return SectionCard(
      key: const ValueKey<String>('cat-drift'),
      title: 'Schema changes',
      icon: Icons.difference_outlined,
      description: 'Found by comparing the columns each time the source was read.',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          for (final d in asset.drift)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: HdsSpace.xs),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Icon(
                    d.reviewedAt == null ? Icons.warning_amber_rounded : Icons.check_circle_outline,
                    size: 16,
                    color: d.reviewedAt == null ? c.warning : c.success,
                  ),
                  const SizedBox(width: HdsSpace.sm),
                  SizedBox(
                    width: 130,
                    child: Text(catalogTime(d.detectedAt), style: TextStyle(color: c.textMuted)),
                  ),
                  Expanded(
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: <Widget>[for (final ch in d.changes) Text(ch)]),
                  ),
                  if (d.reviewedAt != null) Text('Reviewed ${catalogTime(d.reviewedAt)}', style: TextStyle(color: c.textMuted)),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

// ---- glossary -----------------------------------------------------------------------------

Future<void> _editTerm(BuildContext context, CatalogController ctl, CatalogTermDto? term) async {
  final t = await showTermDialog(context, term: term);
  if (t != null) {
    await ctl.saveTerm(t);
  }
}

class _GlossaryView extends StatelessWidget {
  const _GlossaryView({required this.controller});

  final CatalogController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final idle = ctl.busy == null;
    if (ctl.glossary.isEmpty) {
      return EmptyState(
        icon: Icons.bookmark_outline,
        title: 'No glossary terms yet',
        message:
            'A glossary names the business ideas your data stands for, such as "Customer" or "Net revenue", with one '
            'definition everyone uses. Attach terms to assets and columns; search finds them by name and synonym.',
        actions: <Widget>[
          FilledButton(
            key: const ValueKey<String>('cat-first-term'),
            onPressed: idle ? () => _editTerm(context, ctl, null) : null,
            child: const Text('New Term'),
          ),
        ],
      );
    }
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 960),
        child: ListView(
          key: const ValueKey<String>('cat-glossary'),
          padding: const EdgeInsets.all(HdsSpace.xl),
          children: <Widget>[
            for (final t in ctl.glossary)
              Container(
                key: ValueKey<String>('cat-glossary-${t.id}'),
                decoration: BoxDecoration(
                  border: Border(bottom: BorderSide(color: c.border)),
                ),
                padding: const EdgeInsets.symmetric(vertical: HdsSpace.md),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text(t.name, style: context.text.titleSmall),
                          if (t.definition.isNotEmpty)
                            Padding(
                              padding: const EdgeInsets.only(top: HdsSpace.xxs),
                              child: Text(t.definition),
                            ),
                          if (t.synonyms.isNotEmpty || t.owner.isNotEmpty)
                            Padding(
                              padding: const EdgeInsets.only(top: HdsSpace.xxs),
                              child: Text(
                                <String>[
                                  if (t.synonyms.isNotEmpty) 'Also called ${t.synonyms.join(', ')}',
                                  if (t.owner.isNotEmpty) 'Owner: ${t.owner}',
                                ].join(' · '),
                                style: context.text.bodySmall?.copyWith(color: c.textMuted),
                              ),
                            ),
                        ],
                      ),
                    ),
                    TextButton(
                      key: ValueKey<String>('cat-term-used-${t.id}'),
                      onPressed: t.usedBy > 0 ? () => ctl.showTerm(t.id) : null,
                      child: Text(t.usedBy == 0 ? 'Not used' : 'Used by ${t.usedBy}'),
                    ),
                    ToolbarIconButton(
                      key: ValueKey<String>('cat-term-edit-${t.id}'),
                      icon: Icons.edit_outlined,
                      tooltip: 'Edit ${t.name}',
                      onPressed: idle ? () => _editTerm(context, ctl, t) : null,
                    ),
                    ToolbarIconButton(
                      key: ValueKey<String>('cat-term-delete-${t.id}'),
                      icon: Icons.delete_outline,
                      tooltip: t.usedBy > 0 ? 'Used by ${t.usedBy} asset(s); take it off them first' : 'Remove ${t.name}',
                      onPressed: idle && t.usedBy == 0
                          ? () async {
                              final ok = await confirmAction(
                                context,
                                title: 'Remove "${t.name}" from the glossary?',
                                message: 'No asset uses it. Its definition is removed from the project\'s glossary.',
                                confirm: 'Remove',
                              );
                              if (ok) {
                                await ctl.deleteTerm(t);
                              }
                            }
                          : null,
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}
