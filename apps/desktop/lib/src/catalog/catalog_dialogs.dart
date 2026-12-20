import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import 'catalog_controller.dart';

/// What the person chose to read in "Read a connection".
class ScanRequest {
  const ScanRequest({required this.id, required this.name, required this.database, required this.maxObjects});

  final String id;
  final String name;

  /// Null: the session's current database.
  final String? database;
  final int maxObjects;
}

/// Asks which open connection to read. Lists only connections with an open
/// session: the catalogue never opens one itself.
Future<ScanRequest?> showScanDialog(BuildContext context, ConnectionsController connections, AppController app) => showDialog<ScanRequest>(
  context: context,
  builder: (BuildContext ctx) => _ScanDialog(connections: connections, app: app),
);

class _ScanDialog extends StatefulWidget {
  const _ScanDialog({required this.connections, required this.app});

  final ConnectionsController connections;
  final AppController app;

  @override
  State<_ScanDialog> createState() => _ScanDialogState();
}

class _ScanDialogState extends State<_ScanDialog> {
  String? _id;
  final TextEditingController _database = TextEditingController();
  final TextEditingController _max = TextEditingController(text: '1000');

  List<ConnectionProfileDto> get _open =>
      widget.connections.connections.where((ConnectionProfileDto p) => widget.connections.isConnected(p.id)).toList();

  @override
  void initState() {
    super.initState();
    _id = _open.firstOrNull?.id;
    _database.text = _id == null ? '' : widget.connections.sessions[_id]?.currentDatabase ?? '';
  }

  @override
  void dispose() {
    _database.dispose();
    _max.dispose();
    super.dispose();
  }

  int? get _maxValue {
    final n = int.tryParse(_max.text.trim());
    return n != null && n >= 1 && n <= 10000 ? n : null;
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final open = _open;
    if (open.isEmpty) {
      return AlertDialog(
        title: const Text('Read a connection'),
        content: const SizedBox(
          width: 460,
          child: Text(
            'No connection is open. Connect to a database in Connections first: the catalogue reads only connections you '
            'opened, and reads their table and view names and columns, never their rows.',
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close')),
          FilledButton(
            key: const ValueKey<String>('cat-scan-go-connections'),
            onPressed: () {
              Navigator.of(context).pop();
              widget.app.setWorkspace(Workspace.connections);
            },
            child: const Text('Go to Connections'),
          ),
        ],
      );
    }
    final max = _maxValue;
    return AlertDialog(
      title: const Text('Read a connection'),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'Reads the names, columns and types of the tables and views in one database of an open connection, '
              'never their rows. Assets of that database that are no longer there are marked missing; nothing is deleted.',
              style: TextStyle(color: c.textMuted),
            ),
            const SizedBox(height: HdsSpace.lg),
            DropdownButtonFormField<String>(
              key: const ValueKey<String>('cat-scan-connection'),
              initialValue: _id,
              decoration: const InputDecoration(labelText: 'Connection'),
              items: <DropdownMenuItem<String>>[for (final p in open) DropdownMenuItem<String>(value: p.id, child: Text(p.name))],
              onChanged: (String? v) => setState(() {
                _id = v;
                _database.text = v == null ? '' : widget.connections.sessions[v]?.currentDatabase ?? '';
              }),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-scan-database'),
              controller: _database,
              decoration: const InputDecoration(labelText: 'Database', helperText: 'Empty: the database the session is using'),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-scan-max'),
              controller: _max,
              keyboardType: TextInputType.number,
              inputFormatters: <TextInputFormatter>[FilteringTextInputFormatter.digitsOnly],
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                labelText: 'Read at most this many tables and views',
                errorText: max == null ? 'From 1 to 10,000' : null,
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('cat-scan-run'),
          onPressed: _id == null || max == null
              ? null
              : () {
                  final p = open.firstWhere((ConnectionProfileDto p) => p.id == _id);
                  final db = _database.text.trim();
                  Navigator.of(context).pop(ScanRequest(id: p.id, name: p.name, database: db.isEmpty ? null : db, maxObjects: max));
                },
          child: const Text('Read'),
        ),
      ],
    );
  }
}

List<String> _splitList(String s) => s.split(',').map((String x) => x.trim()).where((String x) => x.isNotEmpty).toList();

/// Adds a glossary term ([term] null) or changes one.
Future<CatalogTermDto?> showTermDialog(BuildContext context, {CatalogTermDto? term}) => showDialog<CatalogTermDto>(
  context: context,
  builder: (BuildContext ctx) => _TermDialog(term: term),
);

class _TermDialog extends StatefulWidget {
  const _TermDialog({this.term});

  final CatalogTermDto? term;

  @override
  State<_TermDialog> createState() => _TermDialogState();
}

class _TermDialogState extends State<_TermDialog> {
  late final TextEditingController _name = TextEditingController(text: widget.term?.name ?? '');
  late final TextEditingController _definition = TextEditingController(text: widget.term?.definition ?? '');
  late final TextEditingController _synonyms = TextEditingController(text: widget.term?.synonyms.join(', ') ?? '');
  late final TextEditingController _owner = TextEditingController(text: widget.term?.owner ?? '');

  @override
  void dispose() {
    _name.dispose();
    _definition.dispose();
    _synonyms.dispose();
    _owner.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = widget.term;
    return AlertDialog(
      title: Text(t == null ? 'New glossary term' : 'Edit "${t.name}"'),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            TextField(
              key: const ValueKey<String>('cat-term-name'),
              controller: _name,
              autofocus: true,
              onChanged: (_) => setState(() {}),
              decoration: const InputDecoration(labelText: 'Name'),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-term-definition'),
              controller: _definition,
              minLines: 3,
              maxLines: 8,
              decoration: const InputDecoration(labelText: 'Definition', alignLabelWithHint: true),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-term-synonyms'),
              controller: _synonyms,
              decoration: const InputDecoration(labelText: 'Synonyms', helperText: 'Separated by commas; search finds the term by them'),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-term-owner'),
              controller: _owner,
              decoration: const InputDecoration(labelText: 'Owner'),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('cat-term-save'),
          onPressed: _name.text.trim().isEmpty
              ? null
              : () => Navigator.of(context).pop(
                  CatalogTermDto(
                    id: t?.id ?? '',
                    name: _name.text.trim(),
                    definition: _definition.text,
                    synonyms: _splitList(_synonyms.text),
                    owner: _owner.text.trim(),
                    updatedAt: t?.updatedAt ?? '',
                    usedBy: t?.usedBy ?? 0,
                  ),
                ),
          child: Text(t == null ? 'Add' : 'Save'),
        ),
      ],
    );
  }
}

/// Edits the note on one column: its description, sensitivity, tags and
/// glossary terms. The change goes into the asset's unsaved edit.
Future<CatalogColumnNoteDto?> showColumnNoteDialog(
  BuildContext context, {
  required CatalogColumnNoteDto note,
  required String dataType,
  required List<CatalogTermDto> glossary,
}) => showDialog<CatalogColumnNoteDto>(
  context: context,
  builder: (BuildContext ctx) => _ColumnNoteDialog(note: note, dataType: dataType, glossary: glossary),
);

class _ColumnNoteDialog extends StatefulWidget {
  const _ColumnNoteDialog({required this.note, required this.dataType, required this.glossary});

  final CatalogColumnNoteDto note;
  final String dataType;
  final List<CatalogTermDto> glossary;

  @override
  State<_ColumnNoteDialog> createState() => _ColumnNoteDialogState();
}

class _ColumnNoteDialogState extends State<_ColumnNoteDialog> {
  late final TextEditingController _description = TextEditingController(text: widget.note.description);
  late final TextEditingController _tags = TextEditingController(text: widget.note.tags.join(', '));
  late final Set<String> _sensitivity = <String>{...widget.note.sensitivity};
  late final Set<String> _terms = <String>{...widget.note.terms};

  @override
  void dispose() {
    _description.dispose();
    _tags.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final n = widget.note;
    return AlertDialog(
      title: Text('Column ${n.column}'),
      content: SizedBox(
        width: 520,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              if (widget.dataType.isNotEmpty) Text(widget.dataType, style: context.mono.copyWith(color: c.textMuted)),
              const SizedBox(height: HdsSpace.md),
              TextField(
                key: const ValueKey<String>('cat-colnote-description'),
                controller: _description,
                autofocus: true,
                minLines: 2,
                maxLines: 6,
                decoration: const InputDecoration(labelText: 'Description', alignLabelWithHint: true),
              ),
              const SizedBox(height: HdsSpace.lg),
              Text('Sensitive data', style: context.text.labelLarge),
              const SizedBox(height: HdsSpace.xs),
              Wrap(
                spacing: HdsSpace.xs,
                runSpacing: HdsSpace.xs,
                children: <Widget>[
                  for (final s in catalogSensitivities)
                    FilterChip(
                      key: ValueKey<String>('cat-colnote-sens-${s.$1}'),
                      label: Text(s.$2),
                      selected: _sensitivity.contains(s.$1),
                      visualDensity: VisualDensity.compact,
                      onSelected: (bool v) => setState(() => v ? _sensitivity.add(s.$1) : _sensitivity.remove(s.$1)),
                    ),
                ],
              ),
              const SizedBox(height: HdsSpace.lg),
              TextField(
                key: const ValueKey<String>('cat-colnote-tags'),
                controller: _tags,
                decoration: const InputDecoration(labelText: 'Tags', helperText: 'Separated by commas'),
              ),
              if (widget.glossary.isNotEmpty) ...<Widget>[
                const SizedBox(height: HdsSpace.lg),
                Text('Glossary terms', style: context.text.labelLarge),
                const SizedBox(height: HdsSpace.xs),
                Wrap(
                  spacing: HdsSpace.xs,
                  runSpacing: HdsSpace.xs,
                  children: <Widget>[
                    for (final t in widget.glossary)
                      FilterChip(
                        key: ValueKey<String>('cat-colnote-term-${t.id}'),
                        label: Text(t.name),
                        selected: _terms.contains(t.id),
                        visualDensity: VisualDensity.compact,
                        onSelected: (bool v) => setState(() => v ? _terms.add(t.id) : _terms.remove(t.id)),
                      ),
                  ],
                ),
              ],
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('cat-colnote-apply'),
          onPressed: () => Navigator.of(context).pop(
            CatalogColumnNoteDto(
              column: n.column,
              description: _description.text,
              sensitivity: <String>[
                for (final s in catalogSensitivities)
                  if (_sensitivity.contains(s.$1)) s.$1,
              ],
              tags: _splitList(_tags.text),
              terms: <String>[
                ..._terms.where((String id) => widget.glossary.any((CatalogTermDto t) => t.id == id)),
                // Terms not in this glossary (removed by someone else) stay as they were.
                ...n.terms.where((String id) => !widget.glossary.any((CatalogTermDto t) => t.id == id)),
              ],
            ),
          ),
          child: const Text('Apply'),
        ),
      ],
    );
  }
}

/// Picks the asset a missing one became (a renamed table), to move the
/// project's notes there. Lists assets of the same kind found on this computer.
Future<String?> showMoveNotesDialog(BuildContext context, {required Engine engine, required CatalogAssetDto from}) => showDialog<String>(
  context: context,
  builder: (BuildContext ctx) => _MoveNotesDialog(engine: engine, from: from),
);

class _MoveNotesDialog extends StatefulWidget {
  const _MoveNotesDialog({required this.engine, required this.from});

  final Engine engine;
  final CatalogAssetDto from;

  @override
  State<_MoveNotesDialog> createState() => _MoveNotesDialogState();
}

class _MoveNotesDialogState extends State<_MoveNotesDialog> {
  List<CatalogHitDto>? _hits;
  String? _error;
  String _filter = '';
  String? _selected;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final kind = widget.from.kind;
      final r = await widget.engine.catalogSearch(
        '',
        copyFilter(noCatalogFilter, kinds: kind == null ? const <String>[] : <String>[kind], hideMissing: true),
        limit: 10000,
      );
      if (mounted) {
        setState(() => _hits = r.hits.where((CatalogHitDto h) => h.key != widget.from.key && h.seenHere).toList());
      }
    } catch (e) {
      if (mounted) {
        setState(() => _error = describeError(e));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final f = _filter.toLowerCase();
    final shown = (_hits ?? const <CatalogHitDto>[])
        .where((CatalogHitDto h) => f.isEmpty || h.name.toLowerCase().contains(f) || h.location.toLowerCase().contains(f))
        .toList();
    return AlertDialog(
      title: Text('Move the notes on ${widget.from.name}'),
      content: SizedBox(
        width: 520,
        height: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'If ${widget.from.name} was renamed or moved, pick what it is now. Its description, owner, tags, terms and '
              'column notes move there. The asset you pick must have no notes of its own.',
              style: TextStyle(color: c.textMuted),
            ),
            const SizedBox(height: HdsSpace.md),
            TextField(
              key: const ValueKey<String>('cat-move-filter'),
              autofocus: true,
              onChanged: (String v) => setState(() => _filter = v),
              decoration: const InputDecoration(isDense: true, hintText: 'Filter', prefixIcon: Icon(Icons.search, size: 16)),
            ),
            const SizedBox(height: HdsSpace.sm),
            Expanded(
              child: _error != null
                  ? Text(_error!, style: TextStyle(color: c.danger))
                  : _hits == null
                  ? const Center(child: CircularProgressIndicator())
                  : shown.isEmpty
                  ? Center(
                      child: Text(
                        'No other ${catalogKindLabel(widget.from.kind).toLowerCase()} found',
                        style: TextStyle(color: c.textMuted),
                      ),
                    )
                  : ListView(
                      children: <Widget>[
                        for (final h in shown)
                          ListTile(
                            key: ValueKey<String>('cat-move-${h.key}'),
                            dense: true,
                            selected: _selected == h.key,
                            selectedTileColor: c.selection,
                            title: Text(h.name),
                            subtitle: Text(h.location, maxLines: 1, overflow: TextOverflow.ellipsis),
                            trailing: h.described ? Text('has notes', style: TextStyle(color: c.textMuted)) : null,
                            onTap: () => setState(() => _selected = h.key),
                          ),
                      ],
                    ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('cat-move-confirm'),
          onPressed: _selected == null ? null : () => Navigator.of(context).pop(_selected),
          child: const Text('Move Notes'),
        ),
      ],
    );
  }
}
