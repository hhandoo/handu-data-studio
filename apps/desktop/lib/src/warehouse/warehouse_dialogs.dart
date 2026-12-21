import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../engine/engine.dart';

const List<String> _dataExtensions = <String>['parquet', 'csv', 'tsv', 'json', 'jsonl', 'ndjson'];

List<String> _list(String text) => text.split(',').map((String s) => s.trim()).where((String s) => s.isNotEmpty).toList();

/// A row of mutually exclusive choices, each a [TextButton] with key `<prefix>-<value>`.
class _Choice extends StatelessWidget {
  const _Choice({required this.prefix, required this.value, required this.options, required this.onChanged});

  final String prefix;
  final String value;
  final Map<String, String> options;
  final ValueChanged<String> onChanged;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Wrap(
      spacing: HdsSpace.xxs,
      runSpacing: HdsSpace.xxs,
      children: <Widget>[
        for (final e in options.entries)
          TextButton(
            key: ValueKey<String>('$prefix-${e.key}'),
            style: TextButton.styleFrom(
              backgroundColor: value == e.key ? c.accentSoft : null,
              foregroundColor: value == e.key ? c.accent : c.textMuted,
              minimumSize: const Size(0, 30),
              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
            ),
            onPressed: () => onChanged(e.key),
            child: Text(e.value),
          ),
      ],
    );
  }
}

class _Label extends StatelessWidget {
  const _Label(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: HdsSpace.md, bottom: HdsSpace.xs),
    child: Text(
      text,
      style: TextStyle(color: context.hds.textMuted, fontWeight: FontWeight.w600),
    ),
  );
}

class _SchemaPicker extends StatelessWidget {
  const _SchemaPicker({required this.schemas, required this.value, required this.onChanged, required this.keyName});

  final List<String> schemas;
  final String value;
  final ValueChanged<String> onChanged;
  final String keyName;

  @override
  Widget build(BuildContext context) => DropdownButton<String>(
    key: ValueKey<String>(keyName),
    value: schemas.contains(value) ? value : null,
    isDense: true,
    items: <DropdownMenuItem<String>>[for (final s in schemas) DropdownMenuItem<String>(value: s, child: Text(s))],
    onChanged: (String? v) {
      if (v != null) {
        onChanged(v);
      }
    },
  );
}

/// Where rows come from: a local file (with its format) or one query.
class _SourceEditor extends StatefulWidget {
  const _SourceEditor({required this.prefix, required this.state});

  final String prefix;
  final _SourceState state;

  @override
  State<_SourceEditor> createState() => _SourceEditorState();
}

class _SourceState {
  String kind = 'file';
  final TextEditingController path = TextEditingController();
  final TextEditingController sql = TextEditingController();
  String format = 'auto';

  bool get ready => kind == 'file' ? path.text.trim().isNotEmpty : sql.text.trim().isNotEmpty;

  void dispose() {
    path.dispose();
    sql.dispose();
  }
}

class _SourceEditorState extends State<_SourceEditor> {
  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = widget.prefix;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _Choice(
          prefix: '$p-source',
          value: s.kind,
          options: const <String, String>{'file': 'A file on this computer', 'query': 'A query'},
          onChanged: (String v) => setState(() => s.kind = v),
        ),
        const SizedBox(height: HdsSpace.sm),
        if (s.kind == 'file') ...<Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: TextField(
                  key: ValueKey<String>('$p-path'),
                  controller: s.path,
                  decoration: const InputDecoration(labelText: 'File or pattern', hintText: '/data/orders/*.parquet', isDense: true),
                  onChanged: (_) => setState(() {}),
                ),
              ),
              const SizedBox(width: HdsSpace.sm),
              OutlinedButton(
                onPressed: () async {
                  final picked = await AppScope.of(context).dialogs.openLocation(label: 'Data files', extensions: _dataExtensions);
                  if (picked != null && mounted) {
                    setState(() => s.path.text = picked);
                  }
                },
                child: const Text('Browse…'),
              ),
            ],
          ),
          const SizedBox(height: HdsSpace.sm),
          _Choice(
            prefix: '$p-format',
            value: s.format,
            options: const <String, String>{'auto': 'From extension', 'parquet': 'Parquet', 'csv': 'CSV', 'json': 'JSON'},
            onChanged: (String v) => setState(() => s.format = v),
          ),
        ] else
          TextField(
            key: ValueKey<String>('$p-sql'),
            controller: s.sql,
            minLines: 3,
            maxLines: 8,
            style: context.mono,
            decoration: const InputDecoration(hintText: 'SELECT * FROM staging.orders WHERE …', isDense: true),
            onChanged: (_) => setState(() {}),
          ),
      ],
    );
  }
}

/// Collect a load request: target, source and mode.
Future<WarehouseLoadRequestDto?> showLoadDialog(BuildContext context, {required List<String> schemas, String? schema, String? table}) =>
    showDialog<WarehouseLoadRequestDto>(
      context: context,
      builder: (BuildContext ctx) => _LoadDialog(schemas: schemas, schema: schema ?? 'main', table: table ?? ''),
    );

class _LoadDialog extends StatefulWidget {
  const _LoadDialog({required this.schemas, required this.schema, required this.table});

  final List<String> schemas;
  final String schema;
  final String table;

  @override
  State<_LoadDialog> createState() => _LoadDialogState();
}

class _LoadDialogState extends State<_LoadDialog> {
  late String _schema = widget.schema;
  late final TextEditingController _table = TextEditingController(text: widget.table);
  final _SourceState _source = _SourceState();
  final TextEditingController _watermark = TextEditingController();
  final TextEditingController _keys = TextEditingController();
  String _mode = 'append';
  bool _deleteMissing = false;
  bool _create = true;

  static const Map<String, String> _modes = <String, String>{
    'append': 'Append',
    'incremental': 'Incremental',
    'merge': 'Merge',
    'replace': 'Replace',
  };

  String get _help => switch (_mode) {
    'append' => 'Adds every source row.',
    'incremental' => 'Adds only rows whose watermark is newer than the table\'s latest. Rows without a watermark are skipped.',
    'merge' => 'Updates rows whose key matches and inserts the rest. Keys must be unique and not empty in the source.',
    _ => 'Replaces the table\'s rows and columns with the source.',
  };

  bool get _ready =>
      _table.text.trim().isNotEmpty &&
      _source.ready &&
      (_mode != 'incremental' || _watermark.text.trim().isNotEmpty) &&
      (_mode != 'merge' || _list(_keys.text).isNotEmpty);

  @override
  void dispose() {
    _table.dispose();
    _source.dispose();
    _watermark.dispose();
    _keys.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Load data'),
      content: SizedBox(
        width: 560,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              const _Label('Into table'),
              Row(
                children: <Widget>[
                  _SchemaPicker(
                    keyName: 'wh-load-schema',
                    schemas: widget.schemas,
                    value: _schema,
                    onChanged: (String v) => setState(() => _schema = v),
                  ),
                  const SizedBox(width: HdsSpace.sm),
                  Expanded(
                    child: TextField(
                      key: const ValueKey<String>('wh-load-table'),
                      controller: _table,
                      decoration: const InputDecoration(labelText: 'Table', isDense: true),
                      onChanged: (_) => setState(() {}),
                    ),
                  ),
                ],
              ),
              CheckboxListTile(
                key: const ValueKey<String>('wh-load-create'),
                contentPadding: EdgeInsets.zero,
                dense: true,
                controlAffinity: ListTileControlAffinity.leading,
                value: _create,
                title: const Text('Create the table from the source if it does not exist'),
                onChanged: (bool? v) => setState(() => _create = v ?? true),
              ),
              const _Label('From'),
              _SourceEditor(prefix: 'wh-load', state: _source),
              const _Label('How'),
              _Choice(prefix: 'wh-load-mode', value: _mode, options: _modes, onChanged: (String v) => setState(() => _mode = v)),
              Padding(
                padding: const EdgeInsets.only(top: HdsSpace.xs),
                child: Text(_help, style: TextStyle(color: context.hds.textMuted)),
              ),
              if (_mode == 'incremental')
                TextField(
                  key: const ValueKey<String>('wh-load-watermark'),
                  controller: _watermark,
                  decoration: const InputDecoration(labelText: 'Watermark column', hintText: 'updated_at', isDense: true),
                  onChanged: (_) => setState(() {}),
                ),
              if (_mode == 'merge') ...<Widget>[
                TextField(
                  key: const ValueKey<String>('wh-load-keys'),
                  controller: _keys,
                  decoration: const InputDecoration(labelText: 'Key columns (comma separated)', hintText: 'order_id', isDense: true),
                  onChanged: (_) => setState(() {}),
                ),
                CheckboxListTile(
                  key: const ValueKey<String>('wh-load-delete-missing'),
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  controlAffinity: ListTileControlAffinity.leading,
                  value: _deleteMissing,
                  title: const Text('Delete table rows whose key is not in the source (full sync)'),
                  onChanged: (bool? v) => setState(() => _deleteMissing = v ?? false),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('wh-load-confirm'),
          onPressed: _ready
              ? () => Navigator.of(context).pop(
                  WarehouseLoadRequestDto(
                    schema: _schema,
                    table: _table.text.trim(),
                    sourceKind: _source.kind,
                    sourcePath: _source.path.text.trim(),
                    sourceFormat: _source.format,
                    sourceSql: _source.sql.text,
                    mode: _mode,
                    watermark: _watermark.text.trim(),
                    keys: _list(_keys.text),
                    deleteMissing: _deleteMissing,
                    createIfMissing: _create,
                  ),
                )
              : null,
          child: const Text('Load'),
        ),
      ],
    );
  }
}

/// Collect an SCD2 run.
Future<WarehouseScd2RequestDto?> showScd2Dialog(BuildContext context, {required List<String> schemas, String? schema, String? table}) =>
    showDialog<WarehouseScd2RequestDto>(
      context: context,
      builder: (BuildContext ctx) => _Scd2Dialog(schemas: schemas, schema: schema ?? 'main', table: table ?? ''),
    );

class _Scd2Dialog extends StatefulWidget {
  const _Scd2Dialog({required this.schemas, required this.schema, required this.table});

  final List<String> schemas;
  final String schema;
  final String table;

  @override
  State<_Scd2Dialog> createState() => _Scd2DialogState();
}

class _Scd2DialogState extends State<_Scd2Dialog> {
  late String _schema = widget.schema;
  late final TextEditingController _table = TextEditingController(text: widget.table);
  final _SourceState _source = _SourceState()..kind = 'query';
  final TextEditingController _keys = TextEditingController();
  final TextEditingController _tracked = TextEditingController();
  final TextEditingController _asOf = TextEditingController();
  bool _closeMissing = false;

  bool get _ready => _table.text.trim().isNotEmpty && _source.ready && _list(_keys.text).isNotEmpty;

  @override
  void dispose() {
    _table.dispose();
    _source.dispose();
    _keys.dispose();
    _tracked.dispose();
    _asOf.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final muted = TextStyle(color: context.hds.textMuted);
    return AlertDialog(
      title: const Text('Slowly changing dimension (type 2)'),
      content: SizedBox(
        width: 560,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                'Keeps every version of each row. When a tracked column changes, the current version is closed '
                '(valid_to, is_current = false) and a new one opens. The table is created on the first run.',
                style: muted,
              ),
              const _Label('Dimension table'),
              Row(
                children: <Widget>[
                  _SchemaPicker(
                    keyName: 'wh-scd-schema',
                    schemas: widget.schemas,
                    value: _schema,
                    onChanged: (String v) => setState(() => _schema = v),
                  ),
                  const SizedBox(width: HdsSpace.sm),
                  Expanded(
                    child: TextField(
                      key: const ValueKey<String>('wh-scd-table'),
                      controller: _table,
                      decoration: const InputDecoration(labelText: 'Table', isDense: true),
                      onChanged: (_) => setState(() {}),
                    ),
                  ),
                ],
              ),
              const _Label('Current snapshot'),
              _SourceEditor(prefix: 'wh-scd', state: _source),
              const _Label('Columns'),
              TextField(
                key: const ValueKey<String>('wh-scd-keys'),
                controller: _keys,
                decoration: const InputDecoration(labelText: 'Business key (comma separated)', hintText: 'customer_id', isDense: true),
                onChanged: (_) => setState(() {}),
              ),
              TextField(
                key: const ValueKey<String>('wh-scd-tracked'),
                controller: _tracked,
                decoration: const InputDecoration(
                  labelText: 'Tracked columns (comma separated)',
                  hintText: 'Empty: every column except the key',
                  isDense: true,
                ),
              ),
              TextField(
                key: const ValueKey<String>('wh-scd-as-of'),
                controller: _asOf,
                decoration: const InputDecoration(labelText: 'Effective from', hintText: 'Empty: now. Or 2026-12-01 00:00', isDense: true),
              ),
              CheckboxListTile(
                key: const ValueKey<String>('wh-scd-close-missing'),
                contentPadding: EdgeInsets.zero,
                dense: true,
                controlAffinity: ListTileControlAffinity.leading,
                value: _closeMissing,
                title: const Text('Close the current version of keys missing from the snapshot'),
                onChanged: (bool? v) => setState(() => _closeMissing = v ?? false),
              ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('wh-scd-confirm'),
          onPressed: _ready
              ? () => Navigator.of(context).pop(
                  WarehouseScd2RequestDto(
                    schema: _schema,
                    table: _table.text.trim(),
                    sourceKind: _source.kind,
                    sourcePath: _source.path.text.trim(),
                    sourceFormat: _source.format,
                    sourceSql: _source.sql.text,
                    keys: _list(_keys.text),
                    tracked: _list(_tracked.text),
                    closeMissing: _closeMissing,
                    asOf: _asOf.text.trim(),
                  ),
                )
              : null,
          child: const Text('Run'),
        ),
      ],
    );
  }
}

/// The answers of the external-table dialog.
typedef ExternalTableRequest = ({String schema, String name, String location, String format, bool hive});

/// Collect an external table registration.
Future<ExternalTableRequest?> showExternalDialog(BuildContext context, {required List<String> schemas, String? schema}) =>
    showDialog<ExternalTableRequest>(
      context: context,
      builder: (BuildContext ctx) => _ExternalDialog(schemas: schemas, schema: schema ?? 'main'),
    );

class _ExternalDialog extends StatefulWidget {
  const _ExternalDialog({required this.schemas, required this.schema});

  final List<String> schemas;
  final String schema;

  @override
  State<_ExternalDialog> createState() => _ExternalDialogState();
}

class _ExternalDialogState extends State<_ExternalDialog> {
  late String _schema = widget.schema;
  final TextEditingController _name = TextEditingController();
  final TextEditingController _location = TextEditingController();
  String _format = 'parquet';
  bool _hive = false;

  bool get _ready => _name.text.trim().isNotEmpty && _location.text.trim().isNotEmpty;

  @override
  void dispose() {
    _name.dispose();
    _location.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final dialogs = AppScope.of(context).dialogs;
    return AlertDialog(
      title: const Text('External table'),
      content: SizedBox(
        width: 560,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              'Query files where they are, without copying them into the warehouse. Removing the external table '
              'later never touches the files. Only files on this computer can be used.',
              style: TextStyle(color: context.hds.textMuted),
            ),
            const _Label('Name'),
            Row(
              children: <Widget>[
                _SchemaPicker(
                  keyName: 'wh-ext-schema',
                  schemas: widget.schemas,
                  value: _schema,
                  onChanged: (String v) => setState(() => _schema = v),
                ),
                const SizedBox(width: HdsSpace.sm),
                Expanded(
                  child: TextField(
                    key: const ValueKey<String>('wh-ext-name'),
                    controller: _name,
                    decoration: const InputDecoration(labelText: 'Table', isDense: true),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
              ],
            ),
            const _Label('Files'),
            Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    key: const ValueKey<String>('wh-ext-location'),
                    controller: _location,
                    decoration: const InputDecoration(labelText: 'File or pattern', hintText: '/data/events/*/*.parquet', isDense: true),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                const SizedBox(width: HdsSpace.sm),
                OutlinedButton(
                  onPressed: () async {
                    final picked = await dialogs.openLocation(label: 'Data files', extensions: _dataExtensions);
                    if (picked != null && mounted) {
                      setState(() => _location.text = picked);
                    }
                  },
                  child: const Text('File…'),
                ),
                const SizedBox(width: HdsSpace.xs),
                OutlinedButton(
                  onPressed: () async {
                    final picked = await dialogs.folder(confirm: 'Use Folder');
                    if (picked != null && mounted) {
                      final sep = picked.contains('\\') && !picked.contains('/') ? '\\' : '/';
                      setState(() => _location.text = '$picked$sep**$sep*.$_format');
                    }
                  },
                  child: const Text('Folder…'),
                ),
              ],
            ),
            const SizedBox(height: HdsSpace.sm),
            _Choice(
              prefix: 'wh-ext-format',
              value: _format,
              options: const <String, String>{'parquet': 'Parquet', 'csv': 'CSV', 'json': 'JSON'},
              onChanged: (String v) => setState(() => _format = v),
            ),
            CheckboxListTile(
              key: const ValueKey<String>('wh-ext-hive'),
              contentPadding: EdgeInsets.zero,
              dense: true,
              controlAffinity: ListTileControlAffinity.leading,
              value: _hive,
              title: const Text('Folder names like year=2026 become columns (Hive partitioning)'),
              onChanged: (bool? v) => setState(() => _hive = v ?? false),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('wh-ext-confirm'),
          onPressed: _ready
              ? () =>
                    Navigator.of(context)
                        .pop((schema: _schema, name: _name.text.trim(), location: _location.text.trim(), format: _format, hive: _hive))
              : null,
          child: const Text('Register'),
        ),
      ],
    );
  }
}
