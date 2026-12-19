import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';
import '../modeler/model_inspector.dart' show CommitField;
import 'prep_controller.dart';
import 'recipe_doc.dart';
import 'source_pickers.dart';

/// Data files Data Preparation reads.

/// The parameters of step [index], as a form. Every change is one undoable
/// edit of the recipe.
class StepEditor extends StatelessWidget {
  const StepEditor({super.key, required this.controller, required this.index});

  final PrepController controller;
  final int index;

  @override
  Widget build(BuildContext context) {
    final r = controller.recipe!;
    final step = r.steps[index];
    final spec = specFor(step['op'] as String?);
    final c = context.hds;
    if (spec == null) {
      return Padding(
        padding: const EdgeInsets.all(HdsSpace.lg),
        child: Text('This step ("${step['op']}") is not known to this version of the app.', style: TextStyle(color: c.danger)),
      );
    }
    final state = controller.stateOf(index);
    return ListView(
      padding: const EdgeInsets.all(HdsSpace.lg),
      children: <Widget>[
        Row(
          children: <Widget>[
            Icon(spec.icon, size: HdsSize.iconMd, color: c.accent),
            const SizedBox(width: HdsSpace.sm),
            Text('Step ${index + 1}: ${spec.label}', style: context.text.titleSmall),
            if (step['enabled'] == false) ...<Widget>[
              const SizedBox(width: HdsSpace.sm),
              Text('(disabled)', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
            ],
          ],
        ),
        const SizedBox(height: HdsSpace.xs),
        Text(spec.help, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
        if (state?.error != null && !state!.blocked) ...<Widget>[const SizedBox(height: HdsSpace.md), _Problem(message: state.error!)],
        const SizedBox(height: HdsSpace.md),
        for (final f in spec.fields)
          if (f.shows(step))
            Padding(
              padding: const EdgeInsets.only(bottom: HdsSpace.md),
              child: _Field(controller: controller, index: index, field: f, obj: step),
            ),
      ],
    );
  }
}

class _Problem extends StatelessWidget {
  const _Problem({required this.message});

  final String message;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      key: const ValueKey<String>('step-problem'),
      padding: const EdgeInsets.all(HdsSpace.md),
      decoration: BoxDecoration(
        color: c.danger.withValues(alpha: 0.08),
        border: Border.all(color: c.danger.withValues(alpha: 0.4)),
        borderRadius: BorderRadius.circular(HdsRadius.md),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Icon(Icons.error_outline, size: HdsSize.iconSm, color: c.danger),
          const SizedBox(width: HdsSpace.sm),
          Expanded(child: SelectableText(message, style: context.text.bodySmall)),
        ],
      ),
    );
  }
}

/// One parameter: [obj] is the step, or an entry of one of its lists when
/// [list] and [item] are set.
class _Field extends StatelessWidget {
  const _Field({required this.controller, required this.index, required this.field, required this.obj, this.list, this.item});

  final PrepController controller;
  final int index;
  final FieldSpec field;
  final Map<String, Object?> obj;
  final String? list;
  final int? item;

  void _set(Object? value) => controller.setParam(index, field.key, value, list: list, item: item);

  String get _text => obj[field.key]?.toString() ?? '';

  List<String> get _columnNames => <String>[for (final c in controller.inputColumns(index)) c.name];

  @override
  Widget build(BuildContext context) {
    final key = ValueKey<String>('field-${controller.recipe!.steps[index]['id']}-${list ?? ''}-${item ?? ''}-${field.key}');
    return switch (field.kind) {
      FieldKind.column =>
        field.ofJoined
            ? _JoinedColumnPicker(key: key, controller: controller, index: index, label: field.label, value: _text, onChanged: _set)
            : _ColumnPicker(key: key, label: field.label, value: _text, columns: _columnNames, onChanged: _set),
      FieldKind.columns => _ColumnsField(
        key: key,
        label: field.label,
        value: _strings(obj[field.key]),
        columns: _columnNames,
        onChanged: _set,
      ),
      FieldKind.text || FieldKind.optionalText => CommitField(
        key: key,
        label: field.label,
        hint: field.hint,
        value: _text,
        onCommit: (String v) => _set(field.kind == FieldKind.optionalText && v.isEmpty ? null : v),
      ),
      FieldKind.integer => CommitField(
        key: key,
        label: field.label,
        hint: field.hint,
        value: _text,
        onCommit: (String v) {
          final n = int.tryParse(v.trim());
          if (n != null && n >= 0) {
            _set(n);
          } else {
            controller.app.notify('${field.label} needs a whole number of 0 or more', isError: true);
          }
        },
      ),
      FieldKind.toggle => CheckboxListTile(
        key: key,
        dense: true,
        contentPadding: EdgeInsets.zero,
        controlAffinity: ListTileControlAffinity.leading,
        title: Text(field.label),
        value: obj[field.key] == true,
        onChanged: (bool? v) => _set(v ?? false),
      ),
      FieldKind.choice => _Choice(key: key, label: field.label, value: _text, options: field.options, onChanged: _set),
      FieldKind.type => CommitField(
        key: key,
        label: field.label,
        hint: field.hint,
        value: _text,
        mono: true,
        onCommit: _set,
        suffix: PopupMenuButton<String>(
          tooltip: 'Common types',
          icon: const Icon(Icons.arrow_drop_down, size: 18),
          onSelected: _set,
          itemBuilder: (_) => <PopupMenuEntry<String>>[for (final t in commonTypes) PopupMenuItem<String>(value: t, child: Text(t))],
        ),
      ),
      FieldKind.code => CommitField(key: key, label: field.label, hint: field.hint, value: _text, mono: true, maxLines: 8, onCommit: _set),
      FieldKind.source => _SourcePicker(key: key, controller: controller, label: field.label, value: _text, onChanged: _set),
      FieldKind.sources => _SourcesField(
        key: key,
        controller: controller,
        label: field.label,
        value: _strings(obj[field.key]),
        onChanged: _set,
      ),
      FieldKind.list => _ListField(controller: controller, index: index, field: field, step: obj),
    };
  }
}

List<String> _strings(Object? v) => <String>[for (final s in v as List<Object?>? ?? const <Object?>[]) '$s'];

InputDecoration _decoration(String label) => InputDecoration(labelText: label, isDense: true);

class _Choice extends StatelessWidget {
  const _Choice({super.key, required this.label, required this.value, required this.options, required this.onChanged});

  final String label;
  final String value;
  final List<(String, String)> options;
  final ValueChanged<String> onChanged;

  @override
  Widget build(BuildContext context) {
    final known = options.any(((String, String) o) => o.$1 == value);
    return DropdownButtonFormField<String>(
      initialValue: known ? value : null,
      isExpanded: true,
      isDense: true,
      decoration: _decoration(label),
      items: <DropdownMenuItem<String>>[
        for (final o in options)
          DropdownMenuItem<String>(
            value: o.$1,
            child: Text(o.$2, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (String? v) {
        if (v != null) {
          onChanged(v);
        }
      },
    );
  }
}

/// A column of the step's input. A name that is no longer there stays
/// shown, marked as missing, so the problem is visible.
class _ColumnPicker extends StatelessWidget {
  const _ColumnPicker({super.key, required this.label, required this.value, required this.columns, required this.onChanged});

  final String label;
  final String value;
  final List<String> columns;
  final ValueChanged<String> onChanged;

  @override
  Widget build(BuildContext context) {
    final missing = value.isNotEmpty && !columns.contains(value);
    return DropdownButtonFormField<String>(
      initialValue: value.isEmpty ? null : value,
      isExpanded: true,
      isDense: true,
      decoration: _decoration(label).copyWith(
        hintText: columns.isEmpty ? 'No columns (check the steps above)' : 'Choose a column',
        errorText: missing ? '"$value" is not a column here' : null,
      ),
      items: <DropdownMenuItem<String>>[
        if (missing) DropdownMenuItem<String>(value: value, child: Text('$value (missing)')),
        for (final c in columns)
          DropdownMenuItem<String>(
            value: c,
            child: Text(c, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (String? v) {
        if (v != null) {
          onChanged(v);
        }
      },
    );
  }
}

class _JoinedColumnPicker extends StatefulWidget {
  const _JoinedColumnPicker({
    super.key,
    required this.controller,
    required this.index,
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final PrepController controller;
  final int index;
  final String label;
  final String value;
  final ValueChanged<String> onChanged;

  @override
  State<_JoinedColumnPicker> createState() => _JoinedColumnPickerState();
}

class _JoinedColumnPickerState extends State<_JoinedColumnPicker> {
  Future<List<PrepColumnDto>>? _columns;
  String? _for;

  @override
  Widget build(BuildContext context) {
    final source = widget.controller.recipe!.steps[widget.index]['source'] as String? ?? '';
    if (_for != source) {
      _for = source;
      _columns = source.isEmpty ? null : widget.controller.sourceColumns(source);
    }
    return FutureBuilder<List<PrepColumnDto>>(
      future: _columns,
      builder: (BuildContext context, AsyncSnapshot<List<PrepColumnDto>> snap) => _ColumnPicker(
        label: widget.label,
        value: widget.value,
        columns: <String>[for (final c in snap.data ?? const <PrepColumnDto>[]) c.name],
        onChanged: widget.onChanged,
      ),
    );
  }
}

/// Several columns, in order, as chips.
class _ColumnsField extends StatelessWidget {
  const _ColumnsField({super.key, required this.label, required this.value, required this.columns, required this.onChanged});

  final String label;
  final List<String> value;
  final List<String> columns;
  final ValueChanged<List<String>> onChanged;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final rest = columns.where((String n) => !value.contains(n)).toList();
    return InputDecorator(
      decoration: _decoration(label),
      child: Wrap(
        spacing: HdsSpace.xs,
        runSpacing: HdsSpace.xs,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: <Widget>[
          for (final n in value)
            InputChip(
              label: Text(n),
              visualDensity: VisualDensity.compact,
              backgroundColor: columns.contains(n) ? null : c.danger.withValues(alpha: 0.12),
              tooltip: columns.contains(n) ? null : '"$n" is not a column here',
              onDeleted: () => onChanged(<String>[...value]..remove(n)),
            ),
          PopupMenuButton<String>(
            tooltip: 'Add a column',
            enabled: rest.isNotEmpty,
            onSelected: (String n) => onChanged(n == '\u0000all' ? <String>[...value, ...rest] : <String>[...value, n]),
            itemBuilder: (_) => <PopupMenuEntry<String>>[
              if (rest.length > 1) const PopupMenuItem<String>(value: '\u0000all', child: Text('All columns')),
              for (final n in rest) PopupMenuItem<String>(value: n, child: Text(n)),
            ],
            child: Padding(
              padding: const EdgeInsets.all(HdsSpace.xs),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Icon(Icons.add, size: 16, color: rest.isEmpty ? c.textMuted : c.accent),
                  Text('Column', style: TextStyle(color: rest.isEmpty ? c.textMuted : c.accent)),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _SourcePicker extends StatelessWidget {
  const _SourcePicker({super.key, required this.controller, required this.label, required this.value, required this.onChanged});

  final PrepController controller;
  final String label;
  final String value;
  final ValueChanged<String> onChanged;

  Future<void> _add(Future<String?> chosen) async {
    final json = await chosen;
    final id = json == null ? null : controller.addSource(json);
    if (id != null) {
      onChanged(id);
    }
  }

  @override
  Widget build(BuildContext context) {
    final sources = controller.recipe!.sources;
    return Row(
      children: <Widget>[
        Expanded(
          child: _Choice(
            label: label,
            value: value,
            options: <(String, String)>[for (final s in sources) (s['id']! as String, '${s['name']}  ·  ${describeSource(context, s)}')],
            onChanged: onChanged,
          ),
        ),
        const SizedBox(width: HdsSpace.sm),
        OutlinedButton.icon(
          key: const ValueKey<String>('add-source-file'),
          onPressed: () => _add(chooseFileSource(context)),
          icon: const Icon(Icons.attach_file, size: 16),
          label: const Text('Add file…'),
        ),
        const SizedBox(width: HdsSpace.xs),
        OutlinedButton.icon(
          key: const ValueKey<String>('add-source-table'),
          onPressed: () => _add(chooseTableSource(context)),
          icon: const Icon(Icons.table_chart_outlined, size: 16),
          label: const Text('Add table…'),
        ),
      ],
    );
  }
}

class _SourcesField extends StatelessWidget {
  const _SourcesField({super.key, required this.controller, required this.label, required this.value, required this.onChanged});

  final PrepController controller;
  final String label;
  final List<String> value;
  final ValueChanged<List<String>> onChanged;

  Future<void> _add(Future<String?> chosen) async {
    final json = await chosen;
    final id = json == null ? null : controller.addSource(json);
    if (id != null && !value.contains(id)) {
      onChanged(<String>[...value, id]);
    }
  }

  @override
  Widget build(BuildContext context) {
    final r = controller.recipe!;
    final others = r.sources.where((Map<String, Object?> s) => !value.contains(s['id'])).toList();
    return InputDecorator(
      decoration: _decoration(label),
      child: Wrap(
        spacing: HdsSpace.xs,
        runSpacing: HdsSpace.xs,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: <Widget>[
          for (final id in value)
            InputChip(
              label: Text(r.source(id)?['name'] as String? ?? id),
              tooltip: switch (r.source(id)) {
                final Map<String, Object?> s => describeSource(context, s),
                null => null,
              },
              visualDensity: VisualDensity.compact,
              onDeleted: () => onChanged(<String>[...value]..remove(id)),
            ),
          for (final s in others)
            ActionChip(
              avatar: const Icon(Icons.add, size: 14),
              label: Text(s['name']! as String),
              visualDensity: VisualDensity.compact,
              onPressed: () => onChanged(<String>[...value, s['id']! as String]),
            ),
          TextButton.icon(
            key: const ValueKey<String>('add-union-file'),
            onPressed: () => _add(chooseFileSource(context)),
            icon: const Icon(Icons.attach_file, size: 16),
            label: const Text('Add file…'),
          ),
          TextButton.icon(
            key: const ValueKey<String>('add-union-table'),
            onPressed: () => _add(chooseTableSource(context)),
            icon: const Icon(Icons.table_chart_outlined, size: 16),
            label: const Text('Add table…'),
          ),
        ],
      ),
    );
  }
}

/// A list of entries (conditions, renames, sort keys…), each a row of fields.
class _ListField extends StatelessWidget {
  const _ListField({required this.controller, required this.index, required this.field, required this.step});

  final PrepController controller;
  final int index;
  final FieldSpec field;
  final Map<String, Object?> step;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final entries = (step[field.key] as List<Object?>? ?? const <Object?>[]).cast<Map<String, Object?>>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(field.label, style: context.text.labelMedium?.copyWith(color: c.textMuted)),
        const SizedBox(height: HdsSpace.xs),
        for (final (i, e) in entries.indexed)
          Padding(
            padding: const EdgeInsets.only(bottom: HdsSpace.sm),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                for (final f in field.item)
                  if (f.shows(e))
                    Expanded(
                      flex: f.kind == FieldKind.toggle ? 2 : 3,
                      child: Padding(
                        padding: const EdgeInsets.only(right: HdsSpace.sm),
                        child: _Field(controller: controller, index: index, field: f, obj: e, list: field.key, item: i),
                      ),
                    ),
                IconButton(
                  tooltip: 'Remove',
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.close, size: 16),
                  onPressed: () => controller.removeItem(index, field.key, i),
                ),
              ],
            ),
          ),
        TextButton.icon(
          onPressed: () => controller.addItem(index, field.key),
          icon: const Icon(Icons.add, size: 16),
          label: Text(field.addLabel ?? 'Add'),
        ),
      ],
    );
  }
}

/// The recipe's input: the file and the columns it has.
class SourcePanel extends StatelessWidget {
  const SourcePanel({super.key, required this.controller});

  final PrepController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final input = controller.recipe!.input;
    final state = controller.stateOf(-1);
    return ListView(
      padding: const EdgeInsets.all(HdsSpace.lg),
      children: <Widget>[
        Row(
          children: <Widget>[
            Icon(sourceIcon(input), size: HdsSize.iconMd, color: c.accent),
            const SizedBox(width: HdsSpace.sm),
            Text('Source: ${input['name']}', style: context.text.titleSmall),
          ],
        ),
        const SizedBox(height: HdsSpace.sm),
        SelectableText(describeSource(context, input), style: context.mono.copyWith(color: c.textMuted)),
        if (state?.error != null) ...<Widget>[const SizedBox(height: HdsSpace.md), _Problem(message: state!.error!)],
        const SizedBox(height: HdsSpace.md),
        Text(
          isTableSource(input)
              ? 'The recipe reads a copy of this table, taken the first time it runs while the connection is open, '
                    'and never changes the table. "Read database tables again" refreshes the copy. Add steps to shape the data; '
                    'each step reads the output of the one before.'
              : 'The recipe reads this file and never changes it. Add steps to shape the data; '
                    'each step reads the output of the one before.',
          style: context.text.bodySmall?.copyWith(color: c.textMuted),
        ),
      ],
    );
  }
}

/// The columns and types after a step.
class SchemaList extends StatelessWidget {
  const SchemaList({super.key, required this.columns});

  final List<PrepColumnDto> columns;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    if (columns.isEmpty) {
      return Center(
        child: Text('No columns', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
      );
    }
    return ListView.builder(
      itemCount: columns.length,
      itemExtent: 26,
      itemBuilder: (BuildContext context, int i) => Padding(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg),
        child: Row(
          children: <Widget>[
            SizedBox(
              width: 36,
              child: Text('${i + 1}', style: context.text.bodySmall?.copyWith(color: c.textMuted)),
            ),
            Expanded(child: Text(columns[i].name, overflow: TextOverflow.ellipsis)),
            Text(columns[i].dataType, style: context.mono.copyWith(color: c.textMuted)),
          ],
        ),
      ),
    );
  }
}
