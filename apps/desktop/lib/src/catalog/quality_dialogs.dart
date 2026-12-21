import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';
import 'catalog_controller.dart';
import 'catalog_page.dart' show catalogKindIcon, catalogTime;
import 'quality_controller.dart';

// ---- choosing a table -----------------------------------------------------------------------

/// Asks for a warehouse or connection table from the catalogue. With
/// [sameSourceAs], only tables of the same warehouse or connection are
/// offered (a references check reads both in one query).
Future<String?> showQualityTablePicker(
  BuildContext context,
  Engine engine, {
  String title = 'Add a rule to',
  String confirm = 'Choose',
  String? sameSourceAs,
  Set<String> exclude = const <String>{},
}) => showDialog<String>(
  context: context,
  builder: (BuildContext ctx) =>
      _TablePickerDialog(engine: engine, title: title, confirm: confirm, sameSourceAs: sameSourceAs, exclude: exclude),
);

/// The warehouse, or the connection and database, of a table key: tables
/// with the same prefix can be read by one query.
String qualitySourceOf(String key) {
  final i = key.lastIndexOf('/');
  if (key.startsWith('warehouse:')) {
    final first = key.indexOf('/');
    return first < 0 ? key : key.substring(0, first);
  }
  if (key.startsWith('connection:')) {
    final parts = key.split('/');
    return parts.length >= 2 ? '${parts[0]}/${parts[1]}' : key;
  }
  return i < 0 ? key : key.substring(0, i);
}

class _TablePickerDialog extends StatefulWidget {
  const _TablePickerDialog({required this.engine, required this.title, required this.confirm, this.sameSourceAs, required this.exclude});

  final Engine engine;
  final String title;
  final String confirm;
  final String? sameSourceAs;
  final Set<String> exclude;

  @override
  State<_TablePickerDialog> createState() => _TablePickerDialogState();
}

class _TablePickerDialogState extends State<_TablePickerDialog> {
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
      final r = await widget.engine.catalogSearch(
        '',
        copyFilter(noCatalogFilter, kinds: qualityTableKinds, hideMissing: true),
        limit: 10000,
      );
      if (mounted) {
        setState(() => _hits = r.hits);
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
    final f = _filter.trim().toLowerCase();
    final source = widget.sameSourceAs == null ? null : qualitySourceOf(widget.sameSourceAs!);
    final shown = (_hits ?? const <CatalogHitDto>[])
        .where((CatalogHitDto h) => !widget.exclude.contains(h.key))
        .where((CatalogHitDto h) => source == null || qualitySourceOf(h.key) == source)
        .where((CatalogHitDto h) => f.isEmpty || h.name.toLowerCase().contains(f) || h.location.toLowerCase().contains(f))
        .toList();
    return AlertDialog(
      title: Text(widget.title),
      content: SizedBox(
        width: 520,
        height: 400,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            TextField(
              key: const ValueKey<String>('q-pick-filter'),
              autofocus: true,
              onChanged: (String v) => setState(() => _filter = v),
              decoration: const InputDecoration(
                isDense: true,
                hintText: 'Filter by name or place',
                prefixIcon: Icon(Icons.search, size: 16),
              ),
            ),
            const SizedBox(height: HdsSpace.sm),
            Expanded(
              child: _error != null
                  ? Text(_error!, style: TextStyle(color: c.danger))
                  : _hits == null
                  ? const Center(child: CircularProgressIndicator())
                  : shown.isEmpty
                  ? Padding(
                      padding: const EdgeInsets.all(HdsSpace.lg),
                      child: Text(
                        source == null
                            ? 'No warehouse or connection table is in the catalogue. Refresh the catalogue, or read a '
                                  'connection, to add its tables.'
                            : 'No other table of the same warehouse or database is in the catalogue.',
                        style: TextStyle(color: c.textMuted),
                      ),
                    )
                  : ListView(
                      children: <Widget>[
                        for (final h in shown)
                          ListTile(
                            key: ValueKey<String>('q-pick-${h.key}'),
                            dense: true,
                            selected: _selected == h.key,
                            selectedTileColor: c.selection,
                            leading: Icon(catalogKindIcon(h.kind), size: 18),
                            title: Text(h.name),
                            subtitle: Text(
                              <String>[catalogKindLabel(h.kind), if (h.location.isNotEmpty) h.location].join(' · '),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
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
          key: const ValueKey<String>('q-pick-confirm'),
          onPressed: _selected == null ? null : () => Navigator.of(context).pop(_selected),
          child: Text(widget.confirm),
        ),
      ],
    );
  }
}

// ---- the rule editor ------------------------------------------------------------------------

/// Edits [rule] (a new one when its id is empty) and saves it through
/// [quality]. Returns the rule as saved, or null when cancelled. What is
/// wrong with it is shown in the dialog.
Future<QualityRuleDto?> showQualityRuleDialog(BuildContext context, QualityController quality, QualityRuleDto rule) =>
    showDialog<QualityRuleDto>(
      context: context,
      builder: (BuildContext ctx) => _RuleDialog(quality: quality, rule: rule),
    );

class _RuleDialog extends StatefulWidget {
  const _RuleDialog({required this.quality, required this.rule});

  final QualityController quality;
  final QualityRuleDto rule;

  @override
  State<_RuleDialog> createState() => _RuleDialogState();
}

String _num(double v) => v == v.roundToDouble() ? v.toInt().toString() : v.toString();

class _RuleDialogState extends State<_RuleDialog> {
  late String _kind = widget.rule.kind;
  late String _severity = widget.rule.severity;
  late String _valueType = widget.rule.valueType.isEmpty ? 'integer' : widget.rule.valueType;
  late bool _enabled = widget.rule.enabled;
  late bool _allowExtra = widget.rule.allowExtra;
  late String _refAsset = widget.rule.refAsset;
  late final TextEditingController _name = TextEditingController(text: widget.rule.name);
  late final TextEditingController _description = TextEditingController(text: widget.rule.description);
  late final TextEditingController _column = TextEditingController(text: widget.rule.column);
  late final TextEditingController _columns = TextEditingController(text: widget.rule.columns.join(', '));
  late final TextEditingController _min = TextEditingController(text: widget.rule.min ?? '');
  late final TextEditingController _max = TextEditingController(text: widget.rule.max ?? '');
  late final TextEditingController _values = TextEditingController(text: widget.rule.values.join('\n'));
  late final TextEditingController _pattern = TextEditingController(text: widget.rule.pattern);
  late final TextEditingController _refColumns = TextEditingController(text: widget.rule.refColumns.join(', '));
  late final TextEditingController _hours = TextEditingController(text: _num(widget.rule.maxAgeHours));
  late final TextEditingController _schema = TextEditingController(
    text: widget.rule.expectedColumns
        .map((QualityExpectedColumnDto c) => c.dataType.isEmpty ? c.name : '${c.name} ${c.dataType}')
        .join('\n'),
  );
  late final TextEditingController _tolerance = TextEditingController(text: _num(widget.rule.tolerancePercent));
  late final TextEditingController _sql = TextEditingController(text: widget.rule.sql);
  late final TextEditingController _code = TextEditingController(text: widget.rule.code.isEmpty ? customPythonTemplate : widget.rule.code);
  late final TextEditingController _maxFailed = TextEditingController(text: widget.rule.maxFailed?.toString() ?? '');
  late final TextEditingController _maxPercent = TextEditingController(
    text: widget.rule.maxFailedPercent == null ? '' : _num(widget.rule.maxFailedPercent!),
  );

  /// The table's columns (name, type) as the catalogue knows them.
  List<CatalogAssetColumnDto> _known = const <CatalogAssetColumnDto>[];
  String _refName = '';
  String? _error;
  bool _saving = false;

  bool get _isNew => widget.rule.id.isEmpty;

  @override
  void initState() {
    super.initState();
    unawaited(_loadColumns());
    if (_refAsset.isNotEmpty) {
      _refName = qualityTableName(_refAsset);
    }
  }

  Future<void> _loadColumns() async {
    try {
      final a = await widget.quality.engine.catalogAsset(widget.rule.asset);
      if (mounted) {
        setState(() => _known = a.columns);
      }
    } catch (_) {
      // Not in the catalogue on this computer: columns are typed by hand.
    }
  }

  @override
  void dispose() {
    for (final t in <TextEditingController>[
      _name,
      _description,
      _column,
      _columns,
      _min,
      _max,
      _values,
      _pattern,
      _refColumns,
      _hours,
      _schema,
      _tolerance,
      _sql,
      _code,
      _maxFailed,
      _maxPercent,
    ]) {
      t.dispose();
    }
    super.dispose();
  }

  List<String> _list(TextEditingController t) => t.text.split(',').map((String s) => s.trim()).where((String s) => s.isNotEmpty).toList();

  String? _opt(TextEditingController t) => t.text.trim().isEmpty ? null : t.text.trim();

  /// The rule as the form says, or throws with what is wrong.
  QualityRuleDto _build() {
    double number(TextEditingController t, String what) {
      final v = double.tryParse(t.text.trim());
      if (v == null || !v.isFinite) {
        throw FormatException('give $what as a number');
      }
      return v;
    }

    final counts = qualityCountsRows(_kind);
    int? maxFailed;
    double? maxPercent;
    if (counts && _maxFailed.text.trim().isNotEmpty) {
      maxFailed = int.tryParse(_maxFailed.text.trim());
      if (maxFailed == null || maxFailed < 0) {
        throw const FormatException('give the allowed number of failing rows as a whole number, 0 or more');
      }
    }
    if (counts && _kind != 'custom_sql' && _maxPercent.text.trim().isNotEmpty) {
      maxPercent = number(_maxPercent, 'the allowed share of failing rows');
    }
    return QualityRuleDto(
      id: widget.rule.id,
      asset: widget.rule.asset,
      name: _name.text.trim(),
      description: _description.text.trim(),
      kind: _kind,
      column: _column.text.trim(),
      columns: _list(_columns),
      valueType: _valueType,
      min: _opt(_min),
      max: _opt(_max),
      values: _values.text.split('\n').map((String s) => s.trimRight()).where((String s) => s.isNotEmpty).toList(),
      pattern: _pattern.text,
      refAsset: _refAsset,
      refColumns: _list(_refColumns),
      maxAgeHours: _kind == 'freshness' ? number(_hours, 'the age limit in hours') : widget.rule.maxAgeHours,
      expectedColumns: _schema.text.split('\n').map((String l) => l.trim()).where((String l) => l.isNotEmpty).map((String l) {
        final i = l.indexOf(RegExp(r'\s'));
        return i < 0
            ? QualityExpectedColumnDto(name: l, dataType: '')
            : QualityExpectedColumnDto(name: l.substring(0, i), dataType: l.substring(i).trim());
      }).toList(),
      allowExtra: _allowExtra,
      tolerancePercent: _kind == 'reconcile' ? number(_tolerance, 'the tolerance in percent') : widget.rule.tolerancePercent,
      sql: _sql.text,
      code: _code.text,
      severity: _severity,
      maxFailed: maxFailed,
      maxFailedPercent: maxPercent,
      enabled: _enabled,
      updatedAt: widget.rule.updatedAt,
      approved: widget.rule.approved,
    );
  }

  Future<void> _save() async {
    final QualityRuleDto dto;
    try {
      dto = _build();
    } on FormatException catch (e) {
      setState(() => _error = e.message);
      return;
    }
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      final saved = await widget.quality.saveOrThrow(dto);
      if (mounted) {
        Navigator.of(context).pop(saved);
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _saving = false;
          _error = describeError(e);
        });
      }
    }
  }

  Future<void> _pickRef() async {
    final key = await showQualityTablePicker(
      context,
      widget.quality.engine,
      title: _kind == 'references' ? 'The table it refers to' : 'Compare the row count with',
      sameSourceAs: _kind == 'references' ? widget.rule.asset : null,
      exclude: <String>{widget.rule.asset},
    );
    if (key != null && mounted) {
      setState(() {
        _refAsset = key;
        _refName = qualityTableName(key);
      });
    }
  }

  void _fillSchema() {
    setState(() {
      _schema.text = _known.map((CatalogAssetColumnDto c) => '${c.name} ${c.dataType}'.trim()).join('\n');
    });
  }

  Widget _columnMenu(void Function(String name) onPick, String keyName) => PopupMenuButton<String>(
    key: ValueKey<String>(keyName),
    tooltip: 'Choose a column',
    enabled: _known.isNotEmpty,
    icon: const Icon(Icons.view_column_outlined, size: 18),
    onSelected: onPick,
    itemBuilder: (BuildContext ctx) => <PopupMenuEntry<String>>[
      for (final c in _known)
        PopupMenuItem<String>(value: c.name, child: Text(c.dataType.isEmpty ? c.name : '${c.name}  ·  ${c.dataType}')),
    ],
  );

  Widget _field(
    TextEditingController t,
    String key,
    String label, {
    String? hint,
    String? helper,
    int maxLines = 1,
    bool mono = false,
    Widget? suffix,
  }) => Padding(
    padding: const EdgeInsets.only(bottom: HdsSpace.md),
    child: TextField(
      key: ValueKey<String>(key),
      controller: t,
      maxLines: maxLines,
      minLines: maxLines > 1 ? (maxLines > 6 ? 6 : maxLines) : null,
      style: mono ? const TextStyle(fontFamily: 'monospace', fontSize: 13) : null,
      decoration: InputDecoration(
        isDense: true,
        labelText: label,
        hintText: hint,
        helperText: helper,
        helperMaxLines: 3,
        suffixIcon: suffix,
      ),
    ),
  );

  Widget _columnField() =>
      _field(_column, 'q-rule-column', 'Column', suffix: _columnMenu((String n) => setState(() => _column.text = n), 'q-rule-column-menu'));

  Widget _columnsField(String label, String helper) => _field(
    _columns,
    'q-rule-columns',
    label,
    helper: helper,
    suffix: _columnMenu((String n) {
      final now = _list(_columns);
      if (!now.contains(n)) {
        setState(() => _columns.text = <String>[...now, n].join(', '));
      }
    }, 'q-rule-columns-menu'),
  );

  Widget _refField(String label) {
    final c = context.hds;
    return Padding(
      padding: const EdgeInsets.only(bottom: HdsSpace.md),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  label,
                  style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                ),
                const SizedBox(height: 2),
                Text(
                  _refAsset.isEmpty ? 'None chosen' : '$_refName  ·  ${qualityTableLocation(_refAsset)}',
                  key: const ValueKey<String>('q-rule-ref'),
                  style: TextStyle(color: _refAsset.isEmpty ? c.textSubtle : null),
                ),
              ],
            ),
          ),
          TextButton(key: const ValueKey<String>('q-rule-ref-pick'), onPressed: _pickRef, child: const Text('Choose…')),
        ],
      ),
    );
  }

  List<Widget> _kindFields() {
    final c = context.hds;
    switch (_kind) {
      case 'not_null':
        return <Widget>[_columnField()];
      case 'unique':
        return <Widget>[
          _columnsField('Key columns', 'Rows whose values in these columns (none of them empty) appear in another row fail.'),
        ];
      case 'duplicates':
        return <Widget>[
          _columnsField('Compare columns', 'Leave empty to compare whole rows. Each extra copy of a row counts as one failing row.'),
        ];
      case 'type':
        return <Widget>[
          _columnField(),
          Padding(
            padding: const EdgeInsets.only(bottom: HdsSpace.md),
            child: DropdownButtonFormField<String>(
              key: const ValueKey<String>('q-rule-type'),
              initialValue: _valueType,
              isDense: true,
              decoration: const InputDecoration(isDense: true, labelText: 'Values should be'),
              items: <DropdownMenuItem<String>>[
                for (final (t, label) in qualityValueTypes) DropdownMenuItem<String>(value: t, child: Text(label)),
              ],
              onChanged: (String? v) => setState(() => _valueType = v ?? _valueType),
            ),
          ),
          Text(
            'Values are read as text, the same way on every database: "12" is a whole number, "2026-01-31" a date. '
            'Empty values are left to a "No missing values" rule.',
            style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
          ),
        ];
      case 'range':
        return <Widget>[
          _columnField(),
          Row(
            children: <Widget>[
              Expanded(child: _field(_min, 'q-rule-min', 'Lowest', hint: 'e.g. 0 or 2026-01-01')),
              const SizedBox(width: HdsSpace.md),
              Expanded(child: _field(_max, 'q-rule-max', 'Highest', hint: 'e.g. 100 or 2026-12-31 23:59')),
            ],
          ),
          Text(
            'Numbers, or dates and times. Leave one empty for no bound on that side.',
            style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
          ),
        ];
      case 'allowed_values':
        return <Widget>[
          _columnField(),
          _field(_values, 'q-rule-values', 'Allowed values', helper: 'One per line, written exactly as stored.', maxLines: 8),
        ];
      case 'pattern':
        return <Widget>[
          _columnField(),
          _field(
            _pattern,
            'q-rule-pattern',
            'Pattern',
            hint: r'e.g. [A-Z]{2}-\d{3}',
            helper: 'A regular expression the whole value must match.',
            mono: true,
          ),
        ];
      case 'references':
        return <Widget>[
          _columnsField('Columns', 'The columns that point at the other table.'),
          _refField('The table it refers to (same warehouse or database)'),
          _field(_refColumns, 'q-rule-ref-columns', 'Its columns', helper: 'In the same order, comma separated.'),
        ];
      case 'freshness':
        return <Widget>[
          _columnField(),
          _field(
            _hours,
            'q-rule-hours',
            'Newest value at most (hours old)',
            helper: 'Dates and times without a time zone are read in this computer\'s time zone.',
          ),
        ];
      case 'schema':
        return <Widget>[
          _field(
            _schema,
            'q-rule-schema',
            'Expected columns',
            helper: 'One per line: a name, then optionally its type as the database names it.',
            maxLines: 8,
            mono: true,
          ),
          Row(
            children: <Widget>[
              TextButton.icon(
                key: const ValueKey<String>('q-rule-schema-fill'),
                onPressed: _known.isEmpty ? null : _fillSchema,
                icon: const Icon(Icons.download_outlined, size: 16),
                label: const Text('Use the Columns the Catalogue Knows'),
              ),
              const Spacer(),
              Text('Other columns allowed', style: TextStyle(color: c.textMuted)),
              const SizedBox(width: HdsSpace.sm),
              HdsSwitch(
                key: const ValueKey<String>('q-rule-allow-extra'),
                value: _allowExtra,
                semanticLabel: 'Other columns allowed',
                onChanged: (bool v) => setState(() => _allowExtra = v),
              ),
            ],
          ),
        ];
      case 'row_count':
        return <Widget>[
          Row(
            children: <Widget>[
              Expanded(child: _field(_min, 'q-rule-min', 'At least (rows)')),
              const SizedBox(width: HdsSpace.md),
              Expanded(child: _field(_max, 'q-rule-max', 'At most (rows)')),
            ],
          ),
        ];
      case 'reconcile':
        return <Widget>[
          _refField('Compare with'),
          _field(
            _tolerance,
            'q-rule-tolerance',
            'Tolerance (percent)',
            helper: 'How far the two counts may be apart, as a share of the larger.',
          ),
        ];
      case 'custom_sql':
        return <Widget>[
          _field(
            _sql,
            'q-rule-sql',
            'Query',
            hint: 'SELECT * FROM orders WHERE amount < 0',
            helper:
                'One SELECT that returns the rows breaking the rule; the rule fails when it returns any (or more than allowed '
                'below). Saving it here approves it on this computer; a query changed elsewhere, such as by a pull, runs only '
                'once approved again.',
            maxLines: 10,
            mono: true,
          ),
        ];
      case 'custom_python':
        return <Widget>[
          if (!widget.rule.asset.startsWith('warehouse:'))
            Text('Python rules check warehouse tables only.', style: TextStyle(color: c.warning)),
          _field(
            _code,
            'q-rule-code',
            'Python',
            helper:
                'Define check(df): df is the whole table as a pandas DataFrame. Return the rows that break the rule, a '
                'True/False Series (True where a row breaks it), or a count. It runs in a fresh kernel of the Python set up in '
                'Notebooks, with its limits and network block. Saving it here approves it on this computer; code changed '
                'elsewhere, such as by a pull, runs only once approved again.',
            maxLines: 14,
            mono: true,
          ),
        ];
      default:
        return <Widget>[Text(widget.rule.unreadable ?? 'This version cannot read this check.', style: TextStyle(color: c.warning))];
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final unknown = _kind == 'unknown';
    return AlertDialog(
      title: Text(_isNew ? 'New rule for ${qualityTableName(widget.rule.asset)}' : 'Edit "${widget.rule.name}"'),
      content: SizedBox(
        width: 600,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                '${qualityTableLocation(widget.rule.asset)} · ${qualityTableName(widget.rule.asset)}',
                style: TextStyle(color: c.textMuted),
              ),
              const SizedBox(height: HdsSpace.md),
              _field(_name, 'q-rule-name', 'Name', hint: 'e.g. Every order has a customer'),
              Padding(
                padding: const EdgeInsets.only(bottom: HdsSpace.md),
                child: DropdownButtonFormField<String>(
                  key: const ValueKey<String>('q-rule-kind'),
                  initialValue: _kind,
                  isDense: true,
                  decoration: const InputDecoration(isDense: true, labelText: 'Check'),
                  items: <DropdownMenuItem<String>>[
                    for (final (k, label) in qualityKinds) DropdownMenuItem<String>(value: k, child: Text(label)),
                    if (unknown) const DropdownMenuItem<String>(value: 'unknown', child: Text('Needs a newer version')),
                  ],
                  onChanged: unknown ? null : (String? v) => setState(() => _kind = v ?? _kind),
                ),
              ),
              ..._kindFields(),
              if (qualityCountsRows(_kind)) ...<Widget>[
                const SizedBox(height: HdsSpace.sm),
                Text('Threshold', style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.xs),
                Text(
                  'Leave both empty to allow no failing rows. With both, both must hold.',
                  style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                ),
                const SizedBox(height: HdsSpace.sm),
                Row(
                  children: <Widget>[
                    Expanded(child: _field(_maxFailed, 'q-rule-max-failed', 'Failing rows allowed')),
                    const SizedBox(width: HdsSpace.md),
                    Expanded(
                      child: _kind == 'custom_sql'
                          ? const SizedBox.shrink()
                          : _field(_maxPercent, 'q-rule-max-percent', 'Share of rows allowed (%)'),
                    ),
                  ],
                ),
              ],
              const SizedBox(height: HdsSpace.sm),
              Row(
                children: <Widget>[
                  Text('When it fails', style: TextStyle(color: c.textMuted)),
                  const SizedBox(width: HdsSpace.md),
                  SegmentedButton<String>(
                    key: const ValueKey<String>('q-rule-severity'),
                    showSelectedIcon: false,
                    segments: const <ButtonSegment<String>>[
                      ButtonSegment<String>(value: 'warning', label: Text('Warn'), icon: Icon(Icons.warning_amber, size: 16)),
                      ButtonSegment<String>(value: 'failure', label: Text('Fail'), icon: Icon(Icons.error_outline, size: 16)),
                    ],
                    selected: <String>{_severity},
                    onSelectionChanged: (Set<String> s) => setState(() => _severity = s.first),
                  ),
                  const Spacer(),
                  Text('On', style: TextStyle(color: c.textMuted)),
                  const SizedBox(width: HdsSpace.sm),
                  HdsSwitch(
                    key: const ValueKey<String>('q-rule-enabled'),
                    value: _enabled,
                    semanticLabel: 'Rule is on',
                    onChanged: (bool v) => setState(() => _enabled = v),
                  ),
                ],
              ),
              const SizedBox(height: HdsSpace.md),
              _field(_description, 'q-rule-description', 'Description (optional)', maxLines: 3),
              if (_error != null)
                Container(
                  key: const ValueKey<String>('q-rule-error'),
                  padding: const EdgeInsets.all(HdsSpace.md),
                  decoration: BoxDecoration(
                    color: c.danger.withValues(alpha: 0.08),
                    borderRadius: BorderRadius.circular(HdsRadius.sm),
                    border: Border.all(color: c.danger.withValues(alpha: 0.3)),
                  ),
                  child: Row(
                    children: <Widget>[
                      Icon(Icons.error_outline, size: 16, color: c.danger),
                      const SizedBox(width: HdsSpace.sm),
                      Expanded(child: Text(_error!)),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: _saving ? null : () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('q-rule-save'),
          onPressed: _saving || unknown ? null : _save,
          child: Text(_isNew ? 'Add Rule' : 'Save'),
        ),
      ],
    );
  }
}

// ---- a rule's history -----------------------------------------------------------------------

Future<void> showQualityHistoryDialog(BuildContext context, QualityController quality, QualityRuleDto rule) => showDialog<void>(
  context: context,
  builder: (BuildContext ctx) => _HistoryDialog(quality: quality, rule: rule),
);

class _HistoryDialog extends StatefulWidget {
  const _HistoryDialog({required this.quality, required this.rule});

  final QualityController quality;
  final QualityRuleDto rule;

  @override
  State<_HistoryDialog> createState() => _HistoryDialogState();
}

class _HistoryDialogState extends State<_HistoryDialog> {
  List<QualityResultDto>? _results;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    final r = await widget.quality.history(widget.rule.id);
    if (mounted) {
      setState(() => _results = r);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final results = _results;
    return AlertDialog(
      title: Text('History of "${widget.rule.name}"'),
      content: SizedBox(
        width: 640,
        height: 420,
        child: results == null
            ? const Center(child: CircularProgressIndicator())
            : results.isEmpty
            ? Center(
                child: Text('This rule has not been checked on this computer yet.', style: TextStyle(color: c.textMuted)),
              )
            : ListView.separated(
                key: const ValueKey<String>('q-history'),
                itemCount: results.length,
                separatorBuilder: (BuildContext ctx, int i) => Divider(height: 1, color: c.border),
                itemBuilder: (BuildContext ctx, int i) {
                  final r = results[i];
                  return Padding(
                    padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        SizedBox(width: 92, child: QualityStatusBadge(status: r.status)),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Text(r.observed.isNotEmpty ? r.observed : r.message),
                              if (r.observed.isNotEmpty && r.message.isNotEmpty)
                                Text(
                                  r.message,
                                  style: TextStyle(color: c.danger, fontSize: HdsType.caption),
                                ),
                            ],
                          ),
                        ),
                        const SizedBox(width: HdsSpace.md),
                        Text(
                          catalogTime(r.at),
                          style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                        ),
                      ],
                    ),
                  );
                },
              ),
      ),
      actions: <Widget>[TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close'))],
    );
  }
}

// ---- shared pieces --------------------------------------------------------------------------

HdsTone qualityStatusTone(String? status) => switch (status) {
  'passed' => HdsTone.success,
  'warning' => HdsTone.warning,
  'failed' => HdsTone.danger,
  'error' => HdsTone.danger,
  _ => HdsTone.neutral,
};

IconData qualityStatusIcon(String? status) => switch (status) {
  'passed' => Icons.check_circle_outline,
  'warning' => Icons.warning_amber,
  'failed' => Icons.cancel_outlined,
  'error' => Icons.report_gmailerrorred,
  'skipped' => Icons.do_not_disturb_on_outlined,
  _ => Icons.radio_button_unchecked,
};

/// A result's status, with an icon and a word (never colour alone).
class QualityStatusBadge extends StatelessWidget {
  const QualityStatusBadge({super.key, required this.status});

  final String? status;

  @override
  Widget build(BuildContext context) =>
      StatusBadge(label: qualityStatusLabel(status), tone: qualityStatusTone(status), icon: qualityStatusIcon(status));
}
