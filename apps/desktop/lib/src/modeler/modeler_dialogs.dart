import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart';
import '../connections/connections_controller.dart';
import '../engine/engine.dart';
import 'model_doc.dart';
import 'modeler_controller.dart';

/// Ask for a new model's name and target database. Returns (name, dialect).
Future<(String, String)?> askNewModel(BuildContext context) =>
    showDialog<(String, String)>(context: context, builder: (BuildContext context) => const _NewModelDialog());

class _NewModelDialog extends StatefulWidget {
  const _NewModelDialog();

  @override
  State<_NewModelDialog> createState() => _NewModelDialogState();
}

class _NewModelDialogState extends State<_NewModelDialog> {
  final TextEditingController _name = TextEditingController(text: 'New model');
  String _dialect = 'sqlite';

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _ok() {
    if (_name.text.trim().isNotEmpty) {
      Navigator.of(context).pop((_name.text.trim(), _dialect));
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('New data model'),
    content: SizedBox(
      width: 380,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          TextField(
            key: const ValueKey<String>('new-model-name'),
            controller: _name,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Name'),
            onSubmitted: (_) => _ok(),
          ),
          const SizedBox(height: HdsSpace.lg),
          DropdownButtonFormField<String>(
            key: const ValueKey<String>('new-model-dialect'),
            initialValue: _dialect,
            decoration: const InputDecoration(labelText: 'Target database'),
            items: <DropdownMenuItem<String>>[
              for (final d in ModelDoc.dialects) DropdownMenuItem<String>(value: d, child: Text(ModelDoc.dialectLabel(d))),
            ],
            onChanged: (String? v) => setState(() => _dialect = v ?? _dialect),
          ),
        ],
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
      FilledButton(onPressed: _ok, child: const Text('Create')),
    ],
  );
}

/// Ask for a relationship's ends. Returns (parent id, child id, cardinality).
Future<(String, String, String)?> askRelationship(BuildContext context, ModelDoc model, {String? parent, String? child}) =>
    showDialog<(String, String, String)>(
      context: context,
      builder: (BuildContext context) => _RelationshipDialog(model: model, parent: parent, child: child),
    );

class _RelationshipDialog extends StatefulWidget {
  const _RelationshipDialog({required this.model, this.parent, this.child});

  final ModelDoc model;
  final String? parent;
  final String? child;

  @override
  State<_RelationshipDialog> createState() => _RelationshipDialogState();
}

class _RelationshipDialogState extends State<_RelationshipDialog> {
  late String? _parent = widget.parent ?? widget.model.entities.firstOrNull?.id;
  late String? _child = widget.child ?? (widget.model.entities.length > 1 ? widget.model.entities[1].id : _parent);
  String _cardinality = 'one_to_many';

  @override
  Widget build(BuildContext context) {
    final items = <DropdownMenuItem<String>>[
      for (final e in widget.model.entities) DropdownMenuItem<String>(value: e.id, child: Text(e.qualifiedName)),
    ];
    final parent = _parent == null ? null : widget.model.entity(_parent!);
    final noKey = parent != null && parent.primaryKey.isEmpty && _cardinality != 'many_to_many';
    return AlertDialog(
      title: const Text('Add relationship'),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            DropdownButtonFormField<String>(
              key: const ValueKey<String>('rel-parent'),
              initialValue: _parent,
              decoration: const InputDecoration(labelText: 'Parent (referenced, "one" side)'),
              items: items,
              onChanged: (String? v) => setState(() => _parent = v),
            ),
            const SizedBox(height: HdsSpace.lg),
            DropdownButtonFormField<String>(
              key: const ValueKey<String>('rel-child'),
              initialValue: _child,
              decoration: const InputDecoration(labelText: 'Child (holds the foreign key)'),
              items: items,
              onChanged: (String? v) => setState(() => _child = v),
            ),
            const SizedBox(height: HdsSpace.lg),
            DropdownButtonFormField<String>(
              key: const ValueKey<String>('rel-kind'),
              initialValue: _cardinality,
              decoration: const InputDecoration(labelText: 'Cardinality'),
              items: <DropdownMenuItem<String>>[
                for (final c in RelationshipDoc.cardinalities)
                  DropdownMenuItem<String>(value: c, child: Text(RelationshipDoc.cardinalityLabel(c))),
              ],
              onChanged: (String? v) => setState(() => _cardinality = v ?? _cardinality),
            ),
            const SizedBox(height: HdsSpace.lg),
            Text(
              noKey
                  ? 'The parent has no primary key, so no foreign key column can be added. Add a key first or pair columns by hand.'
                  : _cardinality == 'many_to_many'
                  ? 'A many-to-many relationship has no columns until it is resolved into a bridge table.'
                  : 'A foreign key column for each parent key column is added to the child unless one with that name exists.',
              style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          onPressed: _parent == null || _child == null ? null : () => Navigator.of(context).pop((_parent!, _child!, _cardinality)),
          child: const Text('Add'),
        ),
      ],
    );
  }
}

/// Show suggested relationships; returns the ones the user ticked.
Future<List<RelationshipSuggestionDto>?> chooseSuggestions(
  BuildContext context,
  ModelDoc model,
  List<RelationshipSuggestionDto> suggestions,
) => showDialog<List<RelationshipSuggestionDto>>(
  context: context,
  builder: (BuildContext context) => _SuggestionsDialog(model: model, suggestions: suggestions),
);

class _SuggestionsDialog extends StatefulWidget {
  const _SuggestionsDialog({required this.model, required this.suggestions});

  final ModelDoc model;
  final List<RelationshipSuggestionDto> suggestions;

  @override
  State<_SuggestionsDialog> createState() => _SuggestionsDialogState();
}

class _SuggestionsDialogState extends State<_SuggestionsDialog> {
  final Set<int> _chosen = <int>{};

  String _describe(RelationshipSuggestionDto s) {
    final p = widget.model.entity(s.parentId);
    final c = widget.model.entity(s.childId);
    final pc = p?.column(s.parentColumnId)?.name ?? '?';
    final cc = c?.column(s.childColumnId)?.name ?? '?';
    return '${p?.name ?? '?'}.$pc  →  ${c?.name ?? '?'}.$cc  (${RelationshipDoc.cardinalityLabel(s.cardinality).toLowerCase()})';
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Suggested relationships'),
    content: SizedBox(
      width: 560,
      child: widget.suggestions.isEmpty
          ? const Text('No likely relationships were found from column names and types.')
          : Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Text(
                  'Suggestions are guesses from column names and types. Nothing is added until you choose.',
                  style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
                ),
                const SizedBox(height: HdsSpace.md),
                Flexible(
                  child: ListView(
                    shrinkWrap: true,
                    children: <Widget>[
                      for (var i = 0; i < widget.suggestions.length; i++)
                        CheckboxListTile(
                          key: ValueKey<String>('suggestion-$i'),
                          dense: true,
                          value: _chosen.contains(i),
                          title: Text(_describe(widget.suggestions[i])),
                          subtitle: Text(widget.suggestions[i].reason),
                          onChanged: (bool? v) => setState(() => v == true ? _chosen.add(i) : _chosen.remove(i)),
                        ),
                    ],
                  ),
                ),
              ],
            ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
      if (widget.suggestions.isNotEmpty)
        FilledButton(
          onPressed: _chosen.isEmpty
              ? null
              : () =>
                    Navigator.of(context).pop(<RelationshipSuggestionDto>[for (final i in _chosen.toList()..sort()) widget.suggestions[i]]),
          child: Text(_chosen.isEmpty ? 'Add' : 'Add ${_chosen.length}'),
        ),
    ],
  );
}

/// Show generated DDL with its warnings, or the errors that block it.
Future<void> showDdl(BuildContext context, ModelerController ctl, DdlResultDto result) => showDialog<void>(
  context: context,
  builder: (BuildContext context) => _DdlDialog(controller: ctl, result: result),
);

class _DdlDialog extends StatelessWidget {
  const _DdlDialog({required this.controller, required this.result});

  final ModelerController controller;
  final DdlResultDto result;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ddl = result.ddl;
    return AlertDialog(
      title: Text(ddl == null ? 'DDL cannot be generated yet' : 'DDL (${ModelDoc.dialectLabel(controller.model?.dialect ?? '')})'),
      content: SizedBox(
        width: 720,
        height: 480,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (result.issues.isNotEmpty)
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 140),
                child: ListView(shrinkWrap: true, children: <Widget>[for (final i in result.issues) IssueTile(issue: i)]),
              ),
            if (ddl != null)
              Expanded(
                child: Container(
                  decoration: BoxDecoration(
                    color: c.canvas,
                    border: Border.all(color: c.border),
                  ),
                  padding: const EdgeInsets.all(HdsSpace.md),
                  child: SingleChildScrollView(
                    child: SelectableText(ddl, key: const ValueKey<String>('ddl-text'), style: context.mono),
                  ),
                ),
              ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close')),
        if (ddl != null) ...<Widget>[
          OutlinedButton.icon(
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: ddl));
              if (context.mounted) {
                AppScope.of(context).app.notify('DDL copied');
              }
            },
            icon: const Icon(Icons.copy, size: 16),
            label: const Text('Copy'),
          ),
          FilledButton.icon(
            key: const ValueKey<String>('apply-ddl'),
            onPressed: () async {
              final applied = await applyDdlFlow(context, ddl);
              if (applied && context.mounted) {
                Navigator.of(context).pop();
              }
            },
            icon: const Icon(Icons.play_arrow, size: 16),
            label: const Text('Apply to connection…'),
          ),
        ],
      ],
    );
  }
}

class IssueTile extends StatelessWidget {
  const IssueTile({super.key, required this.issue, this.onTap});

  final ModelIssueDto issue;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final error = issue.severity == 'error';
    return ListTile(
      dense: true,
      visualDensity: VisualDensity.compact,
      onTap: onTap,
      leading: Icon(error ? Icons.error_outline : Icons.warning_amber_outlined, size: 16, color: error ? c.danger : c.warning),
      title: Text(issue.message),
      trailing: Text(issue.code, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
    );
  }
}

/// Run [ddl] on an open connection the user picks, after confirmation.
/// Read-only connections cannot be chosen (the engine also refuses).
Future<bool> applyDdlFlow(BuildContext context, String ddl) async {
  final scope = AppScope.of(context);
  final target = await showDialog<(String, String?, String?)>(
    context: context,
    builder: (BuildContext context) => _ConnectionTargetDialog(
      connections: scope.connections,
      engine: scope.engine,
      title: 'Apply DDL to a connection',
      confirm: 'Continue',
      writable: true,
    ),
  );
  if (target == null || !context.mounted) {
    return false;
  }
  final name = scope.connections.profile(target.$1)?.name ?? 'the connection';
  final ok = await confirmAction(
    context,
    title: 'Run DDL on $name?',
    message:
        'This runs the CREATE statements on ${target.$2 ?? 'the current database'} of $name. '
        'Tables that already exist make the script stop with an error; nothing is dropped. '
        'Statements already run are not undone automatically.',
    confirm: 'Run DDL',
  );
  if (!ok || !context.mounted) {
    return false;
  }
  try {
    final r = await scope.engine.executeOnConnection(target.$1, target.$2, ddl, 1);
    scope.app.notify('DDL applied to $name: ${r.statementsExecuted} statement${r.statementsExecuted == 1 ? '' : 's'} in ${r.elapsedMs} ms');
    return true;
  } catch (e) {
    scope.app.notify('DDL failed on $name: ${describeError(e)}', isError: true);
    return false;
  }
}

/// Compare the model with a connection's tables and, after confirmation,
/// run the statements that make the database match it.
Future<void> compareWithDatabaseFlow(BuildContext context, ModelerController ctl) async {
  final scope = AppScope.of(context);
  final target = await showDialog<(String, String?, String?)>(
    context: context,
    builder: (BuildContext context) => _ConnectionTargetDialog(
      connections: scope.connections,
      engine: scope.engine,
      title: 'Compare the model with a database',
      confirm: 'Compare',
      writable: true,
      askSchema: true,
    ),
  );
  if (target == null || !context.mounted) {
    return;
  }
  final (id, db, schema) = target;
  final plan = await ctl.compareWithDatabase(id, db ?? '', schema);
  if (plan == null || !context.mounted) {
    return;
  }
  await showDialog<void>(
    context: context,
    builder: (BuildContext context) =>
        MigrationDialog(controller: ctl, connectionId: id, database: db ?? '', schema: schema, initial: plan),
  );
}

/// Shows a migration plan; runs it after confirmation.
class MigrationDialog extends StatefulWidget {
  const MigrationDialog({
    super.key,
    required this.controller,
    required this.connectionId,
    required this.database,
    required this.schema,
    required this.initial,
  });

  final ModelerController controller;
  final String connectionId;
  final String database;
  final String? schema;
  final MigrationPlanDto initial;

  @override
  State<MigrationDialog> createState() => _MigrationDialogState();
}

class _MigrationDialogState extends State<MigrationDialog> {
  late MigrationPlanDto _plan = widget.initial;
  bool _dropTables = false;
  bool _working = false;

  Future<void> _toggleDrops(bool value) async {
    setState(() {
      _dropTables = value;
      _working = true;
    });
    final plan = await widget.controller.compareWithDatabase(widget.connectionId, widget.database, widget.schema, dropMissingTables: value);
    if (!mounted) {
      return;
    }
    setState(() {
      _working = false;
      if (plan != null) {
        _plan = plan;
      }
    });
  }

  Future<void> _apply() async {
    final scope = AppScope.of(context);
    final name = scope.connections.profile(widget.connectionId)?.name ?? 'the connection';
    final steps = _plan.steps;
    final risky = steps.where((MigrationStepDto s) => s.destructive).length;
    final ok = await confirmAction(
      context,
      title: 'Change ${widget.database.isEmpty ? name : '${widget.database} on $name'}?',
      message:
          'This runs ${steps.length} statement${steps.length == 1 ? '' : 's'} in order. '
          '${risky == 0 ? '' : '$risky of them may lose data (dropped columns or tables, narrower types); back up the database first. '}'
          'If a statement fails, the ones before it stay applied.',
      confirm: risky == 0 ? 'Run ${steps.length} statement${steps.length == 1 ? '' : 's'}' : 'Run, including $risky that may lose data',
    );
    if (!ok || !mounted) {
      return;
    }
    setState(() => _working = true);
    try {
      final script = steps.map((MigrationStepDto s) => s.sql).join('\n');
      final r = await scope.engine.executeOnConnection(widget.connectionId, widget.database.isEmpty ? null : widget.database, script, 1);
      scope.app.notify('Database updated on $name: ${r.statementsExecuted} statement${r.statementsExecuted == 1 ? '' : 's'}');
      if (mounted) {
        Navigator.of(context).pop();
      }
    } catch (e) {
      scope.app.notify('Changing the database failed on $name: ${describeError(e)}', isError: true);
      if (mounted) {
        setState(() => _working = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final plan = _plan;
    final blocked = plan.issues.isNotEmpty;
    final same = !blocked && plan.steps.isEmpty && plan.manual.isEmpty;
    return AlertDialog(
      title: Text(blocked ? 'Fix the model first' : (same ? 'The database matches the model' : 'Changes to the database')),
      content: SizedBox(
        width: 760,
        height: 500,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (_working) const LinearProgressIndicator(minHeight: 2),
            if (!blocked)
              CheckboxListTile(
                key: const ValueKey<String>('migration-drop-tables'),
                dense: true,
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                value: _dropTables,
                onChanged: _working ? null : (bool? v) => unawaited(_toggleDrops(v ?? false)),
                title: const Text('Also drop tables that are not in the model'),
              ),
            Expanded(
              child: ListView(
                key: const ValueKey<String>('migration-plan'),
                children: <Widget>[
                  for (final i in plan.issues) IssueTile(issue: i),
                  if (same) const Padding(padding: EdgeInsets.all(HdsSpace.lg), child: Text('Nothing to change.')),
                  for (final s in plan.steps)
                    ListTile(
                      dense: true,
                      leading: Icon(
                        s.destructive ? Icons.warning_amber_outlined : Icons.check_circle_outline,
                        size: 16,
                        color: s.destructive ? c.danger : c.success,
                      ),
                      title: Row(
                        children: <Widget>[
                          Flexible(child: Text(s.summary)),
                          if (s.destructive) ...<Widget>[
                            const SizedBox(width: HdsSpace.sm),
                            const StatusBadge(label: 'May lose data', tone: HdsTone.danger),
                          ],
                        ],
                      ),
                      subtitle: SelectableText(s.sql, style: context.mono.copyWith(fontSize: HdsType.small)),
                    ),
                  if (plan.manual.isNotEmpty) ...<Widget>[
                    Padding(
                      padding: const EdgeInsets.fromLTRB(HdsSpace.lg, HdsSpace.lg, HdsSpace.lg, HdsSpace.xs),
                      child: Text('Not changed automatically', style: context.text.titleSmall),
                    ),
                    for (final m in plan.manual)
                      ListTile(
                        dense: true,
                        leading: Icon(Icons.info_outline, size: 16, color: c.info),
                        title: Text(m),
                      ),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close')),
        if (plan.steps.isNotEmpty) ...<Widget>[
          OutlinedButton.icon(
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: plan.script));
              if (context.mounted) {
                AppScope.of(context).app.notify('Migration script copied');
              }
            },
            icon: const Icon(Icons.copy, size: 16),
            label: const Text('Copy script'),
          ),
          FilledButton.icon(
            key: const ValueKey<String>('apply-migration'),
            onPressed: _working ? null : _apply,
            icon: const Icon(Icons.play_arrow, size: 16),
            label: Text('Apply ${plan.steps.length} change${plan.steps.length == 1 ? '' : 's'}…'),
          ),
        ],
      ],
    );
  }
}

/// Pick an open connection and database, then import its schema.
Future<void> reverseEngineerFlow(BuildContext context, ModelerController ctl) async {
  final scope = AppScope.of(context);
  final target = await showDialog<(String, String?, String?)>(
    context: context,
    builder: (BuildContext context) => _ConnectionTargetDialog(
      connections: scope.connections,
      engine: scope.engine,
      title: 'Import a model from a database',
      confirm: 'Import',
      writable: false,
      askSchema: true,
    ),
  );
  if (target == null || !context.mounted) {
    return;
  }
  final (id, db, schema) = target;
  final database = db ?? '';
  final name = scope.connections.profile(id)?.name ?? database;
  final r = await ctl.reverseEngineer(id, database, schema, schema == null ? '$name $database' : '$name $database.$schema');
  if (r == null) {
    return;
  }
  final notes = <String>[
    if (r.truncated > 0) '${r.truncated} tables were left out (import limit)',
    if (r.unresolvedForeignKeys.isNotEmpty) '${r.unresolvedForeignKeys.length} foreign keys point outside the import',
  ];
  scope.app.notify('Imported "${ctl.model?.name}"${notes.isEmpty ? '' : '. ${notes.join('; ')}.'}');
}

/// Chooses an open connection and a database (and for imports, a schema).
/// Returns (connection id, database, schema).
class _ConnectionTargetDialog extends StatefulWidget {
  const _ConnectionTargetDialog({
    required this.connections,
    required this.engine,
    required this.title,
    required this.confirm,
    required this.writable,
    this.askSchema = false,
  });

  final ConnectionsController connections;
  final Engine engine;
  final String title;
  final String confirm;
  final bool writable;
  final bool askSchema;

  @override
  State<_ConnectionTargetDialog> createState() => _ConnectionTargetDialogState();
}

class _ConnectionTargetDialogState extends State<_ConnectionTargetDialog> {
  String? _id;
  List<String> _databases = const <String>[];
  String? _database;
  List<String> _schemas = const <String>[];
  String? _schema;
  bool _loading = false;
  String? _error;

  Future<void> _pick(String id) async {
    setState(() {
      _id = id;
      _loading = true;
      _error = null;
      _databases = const <String>[];
      _database = null;
      _schemas = const <String>[];
      _schema = null;
    });
    try {
      final dbs = await widget.engine.listDatabases(id);
      if (!mounted) {
        return;
      }
      final current = widget.connections.sessions[id]?.currentDatabase;
      setState(() {
        _databases = dbs;
        _database = dbs.contains(current) ? current : dbs.firstOrNull;
      });
      await _loadSchemas();
    } catch (e) {
      if (mounted) {
        setState(() => _error = describeError(e));
      }
    } finally {
      if (mounted) {
        setState(() => _loading = false);
      }
    }
  }

  Future<void> _loadSchemas() async {
    final id = _id;
    final db = _database;
    if (!widget.askSchema || id == null || db == null || widget.connections.capabilitiesOf(id)?.schemas != true) {
      return;
    }
    final schemas = await widget.engine.listSchemas(id, db);
    if (!mounted) {
      return;
    }
    setState(() {
      _schemas = schemas;
      _schema = schemas.contains('public') ? 'public' : schemas.firstOrNull;
    });
  }

  @override
  Widget build(BuildContext context) {
    final sessions = widget.connections.sessions;
    final ready = _id != null && _database != null && !_loading;
    return AlertDialog(
      title: Text(widget.title),
      content: SizedBox(
        width: 440,
        child: sessions.isEmpty
            ? const Text('No database is connected. Connect one in Connections first.')
            : Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  DropdownButtonFormField<String>(
                    key: const ValueKey<String>('target-connection'),
                    initialValue: _id,
                    decoration: const InputDecoration(labelText: 'Connection'),
                    items: <DropdownMenuItem<String>>[
                      for (final s in sessions.values)
                        DropdownMenuItem<String>(
                          value: s.profileId,
                          enabled: !(widget.writable && s.readOnly),
                          child: Text(
                            '${widget.connections.profile(s.profileId)?.name ?? s.profileId}'
                            '${widget.writable && s.readOnly ? ' (read-only)' : ''}',
                          ),
                        ),
                    ],
                    onChanged: (String? v) {
                      if (v != null) {
                        _pick(v);
                      }
                    },
                  ),
                  const SizedBox(height: HdsSpace.lg),
                  DropdownButtonFormField<String>(
                    key: ValueKey<String>('target-database-${_id ?? ''}-${_databases.length}'),
                    initialValue: _database,
                    decoration: const InputDecoration(labelText: 'Database'),
                    items: <DropdownMenuItem<String>>[for (final d in _databases) DropdownMenuItem<String>(value: d, child: Text(d))],
                    onChanged: (String? v) {
                      setState(() => _database = v);
                      _loadSchemas().catchError((Object e) {
                        if (mounted) {
                          setState(() => _error = describeError(e));
                        }
                      });
                    },
                  ),
                  if (_schemas.isNotEmpty) ...<Widget>[
                    const SizedBox(height: HdsSpace.lg),
                    DropdownButtonFormField<String>(
                      key: ValueKey<String>('target-schema-${_database ?? ''}'),
                      initialValue: _schema,
                      decoration: const InputDecoration(labelText: 'Schema'),
                      items: <DropdownMenuItem<String>>[for (final s in _schemas) DropdownMenuItem<String>(value: s, child: Text(s))],
                      onChanged: (String? v) => setState(() => _schema = v),
                    ),
                  ],
                  if (_loading)
                    const Padding(
                      padding: EdgeInsets.only(top: HdsSpace.lg),
                      child: LinearProgressIndicator(minHeight: 2),
                    ),
                  if (_error != null)
                    Padding(
                      padding: const EdgeInsets.only(top: HdsSpace.lg),
                      child: Text(_error!, style: TextStyle(color: context.hds.danger)),
                    ),
                ],
              ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          onPressed: ready ? () => Navigator.of(context).pop((_id!, _database, widget.askSchema ? _schema : null)) : null,
          child: Text(widget.confirm),
        ),
      ],
    );
  }
}

/// Save a named version or restore an earlier one.
Future<void> showVersions(BuildContext context, ModelerController ctl) async {
  final versions = await ctl.versions();
  if (!context.mounted) {
    return;
  }
  await showDialog<void>(
    context: context,
    builder: (BuildContext context) => AlertDialog(
      title: const Text('Model versions'),
      content: SizedBox(
        width: 480,
        child: versions.isEmpty
            ? const Text('No versions saved yet. Save one to keep a snapshot you can return to.')
            : ListView(
                shrinkWrap: true,
                children: <Widget>[
                  for (final v in versions)
                    ListTile(
                      dense: true,
                      title: Text(v.label.isEmpty ? '(no label)' : v.label),
                      subtitle: Text(v.savedAt),
                      trailing: TextButton(
                        onPressed: () async {
                          final ok = await ctl.restoreVersion(v.path);
                          if (ok && context.mounted) {
                            Navigator.of(context).pop();
                            AppScope.of(context).app.notify('Restored "${v.label}". Undo returns to the previous state.');
                          }
                        },
                        child: const Text('Restore'),
                      ),
                    ),
                ],
              ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close')),
        FilledButton(
          onPressed: () async {
            final label = await askText(context, title: 'Save version', label: 'Label', confirm: 'Save');
            if (label != null && label.trim().isNotEmpty) {
              await ctl.saveVersion(label.trim());
              if (context.mounted) {
                Navigator.of(context).pop();
              }
            }
          },
          child: const Text('Save version…'),
        ),
      ],
    ),
  );
}
