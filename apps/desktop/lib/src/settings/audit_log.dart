import 'dart:async';
import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../app/app_controller.dart' show describeError;

/// The categories entries are recorded under, with their labels.
const List<(String, String)> auditCategories = <(String, String)>[
  ('connections', 'Connections'),
  ('sql', 'Data-changing SQL'),
  ('git', 'Source control'),
  ('schedules', 'Schedules'),
  ('quality', 'Data quality'),
  ('notebooks', 'Notebooks and Python'),
  ('warehouse', 'Warehouse'),
  ('updates', 'Updates'),
  ('settings', 'Settings'),
];

String auditCategoryLabel(String category) => auditCategories.where(((String, String) c) => c.$1 == category).firstOrNull?.$2 ?? category;

/// Lists audit entries a page at a time, filters them and checks the chain.
class AuditLogController extends ChangeNotifier {
  AuditLogController(this.engine);

  final Engine engine;
  static const int pageSize = 200;

  final List<AuditEntryDto> entries = <AuditEntryDto>[];
  String? category;
  String text = '';
  bool loading = false;
  bool hasMore = false;
  String? error;
  AuditVerificationDto? verification;
  bool _disposed = false;
  int _generation = 0;

  Future<void> refresh() async {
    final gen = ++_generation;
    entries.clear();
    hasMore = false;
    await _load(gen, null);
  }

  Future<void> loadMore() async {
    if (loading || !hasMore || entries.isEmpty) {
      return;
    }
    await _load(_generation, entries.last.id);
  }

  Future<void> _load(int gen, int? beforeId) async {
    loading = true;
    error = null;
    _notify();
    try {
      final page = await engine.auditList(
        category: category,
        text: text.trim().isEmpty ? null : text.trim(),
        beforeId: beforeId,
        limit: pageSize,
      );
      if (_disposed || gen != _generation) {
        return;
      }
      entries.addAll(page);
      hasMore = page.length == pageSize;
    } catch (e) {
      if (_disposed || gen != _generation) {
        return;
      }
      error = describeError(e);
    } finally {
      if (!_disposed && gen == _generation) {
        loading = false;
        _notify();
      }
    }
  }

  void setCategory(String? value) {
    category = value;
    unawaited(refresh());
  }

  void setText(String value) {
    text = value;
    unawaited(refresh());
  }

  Future<void> verify() async {
    try {
      final v = await engine.auditVerify();
      if (_disposed) {
        return;
      }
      verification = v;
      error = null;
    } catch (e) {
      if (_disposed) {
        return;
      }
      error = describeError(e);
    }
    _notify();
  }

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

Future<void> showAuditLog(BuildContext context) => showDialog<void>(
  context: context,
  builder: (BuildContext ctx) => const Dialog(child: AuditLogView()),
);

/// The audit log: newest first, filtered by category and text, with a
/// check of the whole chain and an export.
class AuditLogView extends StatefulWidget {
  const AuditLogView({super.key});

  @override
  State<AuditLogView> createState() => _AuditLogViewState();
}

class _AuditLogViewState extends State<AuditLogView> {
  AuditLogController? _ctl;
  final TextEditingController _search = TextEditingController();
  final ScrollController _scroll = ScrollController();
  Timer? _debounce;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_ctl == null) {
      final ctl = AuditLogController(AppScope.of(context).engine);
      _ctl = ctl;
      unawaited(ctl.refresh());
    }
  }

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_maybeLoadMore);
  }

  void _maybeLoadMore() {
    if (_scroll.position.pixels > _scroll.position.maxScrollExtent - 200) {
      unawaited(_ctl?.loadMore());
    }
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _scroll
      ..removeListener(_maybeLoadMore)
      ..dispose();
    _search.dispose();
    _ctl?.dispose();
    super.dispose();
  }

  Future<void> _export() async {
    final scope = AppScope.of(context);
    final path = await scope.dialogs.saveLocation(suggestedName: 'audit-log.jsonl', label: 'JSON Lines', extensions: <String>['jsonl']);
    if (path == null || !mounted) {
      return;
    }
    var overwrite = false;
    if (File(path).existsSync()) {
      overwrite = await confirmAction(
        context,
        title: 'Replace the file?',
        message: '"$path" already exists. It is replaced with the audit log.',
        confirm: 'Replace',
      );
      if (!overwrite || !mounted) {
        return;
      }
    }
    try {
      final n = await scope.engine.auditExport(path, overwrite: overwrite);
      scope.app.notify('Exported $n audit entries to $path.');
      if (mounted) {
        await _ctl?.refresh();
      }
    } catch (e) {
      scope.app.notify('Could not export the audit log: ${describeError(e)}', isError: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = _ctl!;
    return SizedBox(
      width: 900,
      height: 620,
      child: ListenableBuilder(listenable: ctl, builder: (BuildContext context, _) => _build(context, ctl)),
    );
  }

  Widget _build(BuildContext context, AuditLogController ctl) {
    final c = context.hds;
    final v = ctl.verification;
    return Padding(
      padding: const EdgeInsets.all(HdsSpace.xl),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              Icon(Icons.fact_check_outlined, color: c.textMuted),
              const SizedBox(width: HdsSpace.sm),
              Expanded(child: Text('Audit log', style: context.text.titleMedium)),
              IconButton(tooltip: 'Close', onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.close)),
            ],
          ),
          Text(
            'What was done in the app on this computer: changes to connections, data-changing SQL, source control, schedules, '
            'approvals and trust, the warehouse, updates and settings. Entries name what was done and to what; they never hold SQL text, '
            'data, passwords or tokens. Entries cannot be changed or removed in the app.',
            style: context.text.bodySmall?.copyWith(color: c.textMuted),
          ),
          const SizedBox(height: HdsSpace.md),
          Row(
            children: <Widget>[
              SizedBox(
                width: 220,
                child: DropdownButtonFormField<String?>(
                  key: const Key('audit.category'),
                  initialValue: ctl.category,
                  isDense: true,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Category', isDense: true),
                  items: <DropdownMenuItem<String?>>[
                    const DropdownMenuItem<String?>(child: Text('All')),
                    for (final (String id, String label) in auditCategories)
                      DropdownMenuItem<String?>(
                        value: id,
                        child: Text(label, overflow: TextOverflow.ellipsis),
                      ),
                  ],
                  onChanged: ctl.setCategory,
                ),
              ),
              const SizedBox(width: HdsSpace.md),
              Expanded(
                child: TextField(
                  key: const Key('audit.search'),
                  controller: _search,
                  decoration: const InputDecoration(
                    labelText: 'Search actions, names and notes',
                    isDense: true,
                    prefixIcon: Icon(Icons.search),
                  ),
                  onChanged: (String t) {
                    _debounce?.cancel();
                    _debounce = Timer(const Duration(milliseconds: 250), () => ctl.setText(t));
                  },
                ),
              ),
              const SizedBox(width: HdsSpace.md),
              OutlinedButton.icon(
                key: const Key('audit.verify'),
                onPressed: ctl.verify,
                icon: const Icon(Icons.verified_outlined, size: 18),
                label: const Text('Check integrity'),
              ),
              const SizedBox(width: HdsSpace.sm),
              OutlinedButton.icon(
                key: const Key('audit.export'),
                onPressed: _export,
                icon: const Icon(Icons.download_outlined, size: 18),
                label: const Text('Export…'),
              ),
            ],
          ),
          if (v != null) ...<Widget>[
            const SizedBox(height: HdsSpace.sm),
            Align(
              alignment: Alignment.centerLeft,
              child: StatusBadge(
                key: const Key('audit.verification'),
                tone: v.firstBrokenId == null ? HdsTone.success : HdsTone.danger,
                icon: v.firstBrokenId == null ? Icons.check_circle_outline : Icons.error_outline,
                label: v.firstBrokenId == null
                    ? 'All ${v.entries} entries are intact'
                    : 'Entry ${v.firstBrokenId} was changed, inserted or removed outside the app',
              ),
            ),
          ],
          if (ctl.error != null) ...<Widget>[const SizedBox(height: HdsSpace.sm), Text(ctl.error!, style: TextStyle(color: c.danger))],
          const SizedBox(height: HdsSpace.md),
          Expanded(
            child: ctl.entries.isEmpty && !ctl.loading
                ? const EmptyState(
                    icon: Icons.fact_check_outlined,
                    title: 'No entries',
                    message: 'Nothing recorded matches. Entries appear as consequential things are done.',
                  )
                : DecoratedBox(
                    decoration: BoxDecoration(
                      border: Border.all(color: c.border),
                      borderRadius: BorderRadius.circular(HdsRadius.md),
                    ),
                    child: ListView.builder(
                      controller: _scroll,
                      itemCount: ctl.entries.length + (ctl.loading ? 1 : 0),
                      itemBuilder: (BuildContext context, int i) {
                        if (i >= ctl.entries.length) {
                          return const Padding(
                            padding: EdgeInsets.all(HdsSpace.md),
                            child: Center(child: SizedBox.square(dimension: 20, child: CircularProgressIndicator(strokeWidth: 2))),
                          );
                        }
                        return _EntryRow(entry: ctl.entries[i]);
                      },
                    ),
                  ),
          ),
        ],
      ),
    );
  }
}

class _EntryRow extends StatelessWidget {
  const _EntryRow({required this.entry});

  final AuditEntryDto entry;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final e = entry;
    final when = DateTime.tryParse(e.occurredAt)?.toLocal();
    final stamp = when == null
        ? e.occurredAt
        : '${when.year}-${_two(when.month)}-${_two(when.day)} ${_two(when.hour)}:${_two(when.minute)}:${_two(when.second)}';
    final tone = switch (e.outcome) {
      'ok' => HdsTone.success,
      'refused' => HdsTone.warning,
      _ => HdsTone.danger,
    };
    return Container(
      key: ValueKey<String>('audit.entry.${e.id}'),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.sm),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            width: 150,
            child: Text(
              stamp,
              style: context.mono.copyWith(fontSize: HdsType.caption, color: c.textMuted),
            ),
          ),
          SizedBox(
            width: 150,
            child: Text(auditCategoryLabel(e.category), style: context.text.bodySmall?.copyWith(color: c.textMuted)),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text.rich(
                  TextSpan(
                    children: <InlineSpan>[
                      TextSpan(text: e.action),
                      if (e.target.isNotEmpty)
                        TextSpan(
                          text: '  ${e.target}',
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                    ],
                  ),
                ),
                if (e.detail.isNotEmpty) Text(e.detail, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
              ],
            ),
          ),
          const SizedBox(width: HdsSpace.sm),
          StatusBadge(label: e.outcome, tone: tone),
        ],
      ),
    );
  }
}

String _two(int n) => n.toString().padLeft(2, '0');
