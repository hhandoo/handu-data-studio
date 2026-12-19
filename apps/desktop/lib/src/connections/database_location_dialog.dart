import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'connections_controller.dart';

/// A place in a connected database: a database, and optionally a schema
/// and a table or view.
class DatabaseLocation {
  const DatabaseLocation({required this.connectionId, required this.database, this.schema, this.table});

  final String connectionId;
  final String database;
  final String? schema;
  final String? table;
}

/// Chooses an open connection and a database, and optionally a schema
/// ([askSchema]) and a table or view ([askTable]).
class DatabaseLocationDialog extends StatefulWidget {
  const DatabaseLocationDialog({
    super.key,
    required this.connections,
    required this.engine,
    required this.title,
    required this.confirm,
    required this.writable,
    this.askSchema = false,
    this.askTable = false,
  });

  final ConnectionsController connections;
  final Engine engine;
  final String title;
  final String confirm;
  final bool writable;
  final bool askSchema;
  final bool askTable;

  @override
  State<DatabaseLocationDialog> createState() => _DatabaseLocationDialogState();
}

class _DatabaseLocationDialogState extends State<DatabaseLocationDialog> {
  String? _id;
  List<String> _databases = const <String>[];
  String? _database;
  List<String> _schemas = const <String>[];
  String? _schema;
  List<String> _tables = const <String>[];
  String? _table;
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
      _tables = const <String>[];
      _table = null;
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
      await _loadTables();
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
    await _loadTables();
  }

  Future<void> _loadTables() async {
    final id = _id;
    final db = _database;
    if (!widget.askTable || id == null || db == null) {
      return;
    }
    final objects = await widget.engine.listDbObjects(id, db, _schemas.isEmpty ? null : _schema);
    if (!mounted) {
      return;
    }
    setState(() {
      _tables = <String>[
        for (final o in objects)
          if (o.isRelation) o.name,
      ];
      _table = _tables.firstOrNull;
    });
  }

  void _guard(Future<void> f) {
    unawaited(
      f.catchError((Object e) {
        if (mounted) {
          setState(() => _error = describeError(e));
        }
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    final sessions = widget.connections.sessions;
    final ready = _id != null && _database != null && !_loading && (!widget.askTable || _table != null);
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
                      _guard(_loadSchemas());
                    },
                  ),
                  if (_schemas.isNotEmpty) ...<Widget>[
                    const SizedBox(height: HdsSpace.lg),
                    DropdownButtonFormField<String>(
                      key: ValueKey<String>('target-schema-${_database ?? ''}'),
                      initialValue: _schema,
                      decoration: const InputDecoration(labelText: 'Schema'),
                      items: <DropdownMenuItem<String>>[for (final s in _schemas) DropdownMenuItem<String>(value: s, child: Text(s))],
                      onChanged: (String? v) {
                        setState(() => _schema = v);
                        _guard(_loadTables());
                      },
                    ),
                  ],
                  if (widget.askTable) ...<Widget>[
                    const SizedBox(height: HdsSpace.lg),
                    DropdownButtonFormField<String>(
                      key: ValueKey<String>('target-table-${_database ?? ''}-${_schema ?? ''}-${_tables.length}'),
                      initialValue: _table,
                      decoration: InputDecoration(
                        labelText: 'Table or view',
                        helperText: _id != null && _database != null && !_loading && _tables.isEmpty ? 'There are no tables here' : null,
                      ),
                      items: <DropdownMenuItem<String>>[for (final t in _tables) DropdownMenuItem<String>(value: t, child: Text(t))],
                      onChanged: (String? v) => setState(() => _table = v),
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
          onPressed: ready
              ? () => Navigator.of(context).pop(
                  DatabaseLocation(
                    connectionId: _id!,
                    database: _database!,
                    schema: widget.askSchema && _schemas.isNotEmpty ? _schema : null,
                    table: widget.askTable ? _table : null,
                  ),
                )
              : null,
          child: Text(widget.confirm),
        ),
      ],
    );
  }
}
