import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import 'model_doc.dart';
import 'modeler_controller.dart';

/// Properties of the selection: the model itself, one table, several
/// tables, or a relationship.
class ModelInspector extends StatelessWidget {
  const ModelInspector({super.key, required this.controller});

  final ModelerController controller;

  @override
  Widget build(BuildContext context) {
    final m = controller.model;
    if (m == null) {
      return const SizedBox.shrink();
    }
    final rel = controller.selectedRelationship == null ? null : m.relationship(controller.selectedRelationship!);
    final Widget body;
    final String title;
    if (rel != null) {
      title = 'Relationship';
      body = _RelationshipEditor(controller: controller, model: m, rel: rel);
    } else if (controller.selectedEntities.length > 1) {
      title = '${controller.selectedEntities.length} tables';
      body = _MultiSelection(controller: controller);
    } else if (controller.selectedEntity != null) {
      title = 'Table';
      body = _EntityEditor(controller: controller, entity: controller.selectedEntity!);
    } else {
      title = 'Model';
      body = _ModelEditor(controller: controller, model: m);
    }
    final c = context.hds;
    return Material(
      color: c.panel,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(title: title),
          Expanded(
            child: ListView(padding: const EdgeInsets.all(HdsSpace.lg), children: <Widget>[body]),
          ),
        ],
      ),
    );
  }
}

/// A text field that applies its value when the user presses Enter or
/// leaves the field, so typing does not create one undo step per key.
class CommitField extends StatefulWidget {
  const CommitField({
    super.key,
    required this.value,
    required this.onCommit,
    this.label,
    this.hint,
    this.mono = false,
    this.maxLines = 1,
    this.suffix,
  });

  final String value;
  final ValueChanged<String> onCommit;
  final String? label;
  final String? hint;
  final bool mono;
  final int maxLines;
  final Widget? suffix;

  @override
  State<CommitField> createState() => _CommitFieldState();
}

class _CommitFieldState extends State<CommitField> {
  late final TextEditingController _text = TextEditingController(text: widget.value);
  final FocusNode _focus = FocusNode();

  @override
  void initState() {
    super.initState();
    _focus.addListener(_onFocus);
  }

  @override
  void didUpdateWidget(CommitField old) {
    super.didUpdateWidget(old);
    if (!_focus.hasFocus && widget.value != _text.text) {
      _text.text = widget.value;
    }
  }

  void _onFocus() {
    if (!_focus.hasFocus) {
      _commit();
    }
  }

  void _commit() {
    if (_text.text != widget.value) {
      widget.onCommit(_text.text);
    }
  }

  @override
  void dispose() {
    _focus
      ..removeListener(_onFocus)
      ..dispose();
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _text,
    focusNode: _focus,
    maxLines: widget.maxLines,
    style: widget.mono ? context.mono : null,
    decoration: InputDecoration(labelText: widget.label, hintText: widget.hint, isDense: true, suffixIcon: widget.suffix),
    onSubmitted: (_) => _commit(),
  );
}

class _Labeled extends StatelessWidget {
  const _Labeled(this.label, this.child);

  final String label;
  final Widget child;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: HdsSpace.md),
    child: Row(
      children: <Widget>[
        SizedBox(
          width: 96,
          child: Text(label, style: context.text.bodySmall?.copyWith(color: context.hds.textMuted)),
        ),
        Expanded(child: child),
      ],
    ),
  );
}

Widget _dropdown<T>({
  required Key key,
  required T value,
  required List<T> values,
  required String Function(T) label,
  required ValueChanged<T> onChanged,
}) => Builder(
  // Outlined like the text fields beside it; the value stays controlled
  // by the model, so undo and redo show through.
  builder: (BuildContext context) => InputDecorator(
    decoration: const InputDecoration(isDense: true, contentPadding: EdgeInsets.symmetric(horizontal: 10, vertical: 7)),
    child: DropdownButtonHideUnderline(
      child: DropdownButton<T>(
        key: key,
        value: values.contains(value) ? value : null,
        isExpanded: true,
        isDense: true,
        style: context.text.bodyMedium,
        items: <DropdownMenuItem<T>>[for (final v in values) DropdownMenuItem<T>(value: v, child: Text(label(v)))],
        onChanged: (T? v) {
          if (v != null && v != value) {
            onChanged(v);
          }
        },
      ),
    ),
  ),
);

const SizedBox _gap = SizedBox(height: HdsSpace.md);

class _ModelEditor extends StatelessWidget {
  const _ModelEditor({required this.controller, required this.model});

  final ModelerController controller;
  final ModelDoc model;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: <Widget>[
      CommitField(
        key: const ValueKey<String>('model-name'),
        label: 'Name',
        value: model.name,
        onCommit: (String v) {
          if (v.trim().isNotEmpty) {
            controller.edit((ModelDoc m) => m.name = v.trim());
          }
        },
      ),
      _gap,
      _Labeled(
        'Database',
        _dropdown<String>(
          key: const ValueKey<String>('model-dialect'),
          value: model.dialect,
          values: ModelDoc.dialects,
          label: ModelDoc.dialectLabel,
          onChanged: (String v) => controller.edit((ModelDoc m) => m.dialect = v),
        ),
      ),
      _Labeled(
        'Kind',
        _dropdown<String>(
          key: const ValueKey<String>('model-kind'),
          value: model.kind,
          values: const <String>['logical', 'physical'],
          label: (String v) => v == 'logical' ? 'Logical' : 'Physical',
          onChanged: (String v) => controller.edit((ModelDoc m) => m.kind = v),
        ),
      ),
      CommitField(
        label: 'Description',
        value: model.description,
        maxLines: 3,
        onCommit: (String v) => controller.edit((ModelDoc m) => m.description = v),
      ),
      _gap,
      Text(
        '${model.entities.length} tables, ${model.relationships.length} relationships',
        style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
      ),
      _gap,
      Text(
        'Double-click the canvas to add a table. Shift-click to select several. '
        'A logical model may keep many-to-many relationships; a physical model needs them resolved into bridge tables.',
        style: context.text.bodySmall?.copyWith(color: context.hds.textMuted),
      ),
    ],
  );
}

class _MultiSelection extends StatelessWidget {
  const _MultiSelection({required this.controller});

  final ModelerController controller;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: <Widget>[
      Text('Drag any selected table to move them together.', style: context.text.bodySmall),
      _gap,
      OutlinedButton.icon(
        onPressed: controller.deleteSelection,
        icon: const Icon(Icons.delete_outline, size: 16),
        label: const Text('Remove from model'),
      ),
    ],
  );
}

class _EntityEditor extends StatelessWidget {
  const _EntityEditor({required this.controller, required this.entity});

  final ModelerController controller;
  final EntityDoc entity;

  void _entity(void Function(EntityDoc e) change) => controller.edit((ModelDoc m) {
    final e = m.entity(entity.id);
    if (e != null) {
      change(e);
    }
  });

  @override
  Widget build(BuildContext context) {
    final id = entity.id;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        CommitField(
          key: ValueKey<String>('entity-name-$id'),
          label: 'Table name',
          value: entity.name,
          onCommit: (String v) => _entity((EntityDoc e) => e.name = v.trim()),
        ),
        _gap,
        CommitField(
          key: ValueKey<String>('entity-schema-$id'),
          label: 'Schema',
          hint: 'default',
          value: entity.schema ?? '',
          onCommit: (String v) => _entity((EntityDoc e) => e.schema = v.trim().isEmpty ? null : v.trim()),
        ),
        _gap,
        _Labeled(
          'Role',
          _dropdown<String>(
            key: ValueKey<String>('entity-role-$id'),
            value: entity.role,
            values: EntityDoc.roles,
            label: (String r) => '${r[0].toUpperCase()}${r.substring(1)}',
            onChanged: (String v) => _entity((EntityDoc e) => e.role = v),
          ),
        ),
        CommitField(
          key: ValueKey<String>('entity-description-$id'),
          label: 'Description',
          value: entity.description,
          maxLines: 2,
          onCommit: (String v) => _entity((EntityDoc e) => e.description = v),
        ),
        const SizedBox(height: HdsSpace.lg),
        Row(
          children: <Widget>[
            Expanded(child: Text('Columns', style: context.text.titleSmall)),
            TextButton.icon(
              key: const ValueKey<String>('add-column'),
              onPressed: () => controller.addColumn(id),
              icon: const Icon(Icons.add, size: 16),
              label: const Text('Column'),
            ),
          ],
        ),
        for (var i = 0; i < entity.columns.length; i++)
          _ColumnEditor(controller: controller, entity: entity, column: entity.columns[i], index: i),
        const SizedBox(height: HdsSpace.lg),
        OutlinedButton.icon(
          onPressed: controller.deleteSelection,
          icon: const Icon(Icons.delete_outline, size: 16),
          label: const Text('Remove table from model'),
        ),
      ],
    );
  }
}

class _ColumnEditor extends StatelessWidget {
  const _ColumnEditor({required this.controller, required this.entity, required this.column, required this.index});

  final ModelerController controller;
  final EntityDoc entity;
  final ColumnDoc column;
  final int index;

  void _col(void Function(ColumnDoc c) change) => controller.edit((ModelDoc m) {
    final c = m.entity(entity.id)?.column(column.id);
    if (c != null) {
      change(c);
    }
  });

  String? _opt(String v) => v.trim().isEmpty ? null : v.trim();

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final id = column.id;
    Widget flag(String label, String tooltip, bool value, ValueChanged<bool> set) => Tooltip(
      message: tooltip,
      child: FilterChip(
        key: ValueKey<String>('col-$label-$id'),
        label: Text(label),
        selected: value,
        visualDensity: VisualDensity.compact,
        onSelected: set,
      ),
    );
    return Container(
      margin: const EdgeInsets.only(top: HdsSpace.md),
      padding: const EdgeInsets.all(HdsSpace.md),
      decoration: BoxDecoration(
        border: Border.all(color: c.border),
        borderRadius: BorderRadius.circular(HdsRadius.sm),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: CommitField(
                  key: ValueKey<String>('col-name-$id'),
                  label: 'Name',
                  value: column.name,
                  onCommit: (String v) => _col((ColumnDoc c) => c.name = v.trim()),
                ),
              ),
              const SizedBox(width: HdsSpace.md),
              Expanded(
                child: CommitField(
                  key: ValueKey<String>('col-type-$id'),
                  label: 'Type',
                  mono: true,
                  value: column.dataType,
                  onCommit: (String v) => _col((ColumnDoc c) => c.dataType = v.trim()),
                  suffix: PopupMenuButton<String>(
                    tooltip: 'Common types',
                    icon: const Icon(Icons.arrow_drop_down, size: 18),
                    itemBuilder: (_) => <PopupMenuEntry<String>>[
                      for (final t in ModelDoc.portableTypes) PopupMenuItem<String>(value: t, child: Text(t)),
                    ],
                    onSelected: (String t) => _col((ColumnDoc c) => c.dataType = t),
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: HdsSpace.sm),
          Row(
            children: <Widget>[
              // Ticked chips are wider; the buttons stay on this row.
              Expanded(
                child: Wrap(
                  spacing: HdsSpace.xs,
                  runSpacing: HdsSpace.xs,
                  children: <Widget>[
                    flag(
                      'PK',
                      'Primary key',
                      column.primaryKey,
                      (bool v) => _col((ColumnDoc c) {
                        c.primaryKey = v;
                        if (v) {
                          c.nullable = false;
                        }
                      }),
                    ),
                    flag('NN', 'Not null', !column.nullable, (bool v) => _col((ColumnDoc c) => c.nullable = !v)),
                    flag('UQ', 'Unique', column.unique, (bool v) => _col((ColumnDoc c) => c.unique = v)),
                  ],
                ),
              ),
              IconButton(
                tooltip: 'Move up',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                onPressed: index == 0 ? null : () => controller.moveColumn(entity.id, id, -1),
                icon: const Icon(Icons.arrow_upward),
              ),
              IconButton(
                tooltip: 'Move down',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                onPressed: index == entity.columns.length - 1 ? null : () => controller.moveColumn(entity.id, id, 1),
                icon: const Icon(Icons.arrow_downward),
              ),
              IconButton(
                key: ValueKey<String>('col-remove-$id'),
                tooltip: 'Remove column',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                onPressed: () => controller.edit((ModelDoc m) => m.removeColumn(entity.id, id)),
                icon: const Icon(Icons.close),
              ),
            ],
          ),
          const SizedBox(height: HdsSpace.sm),
          CommitField(
            key: ValueKey<String>('col-default-$id'),
            label: 'Default (SQL)',
            mono: true,
            value: column.defaultValue ?? '',
            onCommit: (String v) => _col((ColumnDoc c) => c.defaultValue = _opt(v)),
          ),
          const SizedBox(height: HdsSpace.sm),
          CommitField(
            key: ValueKey<String>('col-expression-$id'),
            label: 'Calculated as (SQL)',
            mono: true,
            value: column.expression ?? '',
            onCommit: (String v) => _col((ColumnDoc c) => c.expression = _opt(v)),
          ),
        ],
      ),
    );
  }
}

class _RelationshipEditor extends StatelessWidget {
  const _RelationshipEditor({required this.controller, required this.model, required this.rel});

  final ModelerController controller;
  final ModelDoc model;
  final RelationshipDoc rel;

  void _rel(void Function(RelationshipDoc r) change) => controller.edit((ModelDoc m) {
    final r = m.relationship(rel.id);
    if (r != null) {
      change(r);
    }
  });

  @override
  Widget build(BuildContext context) {
    final parent = model.entity(rel.parent);
    final child = model.entity(rel.child);
    final id = rel.id;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text('${parent?.qualifiedName ?? '?'}  →  ${child?.qualifiedName ?? '?'}', style: context.text.bodyMedium),
        Text('Parent (referenced) → child (holds the foreign key)', style: context.text.bodySmall?.copyWith(color: context.hds.textMuted)),
        _gap,
        CommitField(
          key: ValueKey<String>('rel-name-$id'),
          label: 'Constraint name',
          hint: 'generated',
          value: rel.name,
          onCommit: (String v) => _rel((RelationshipDoc r) => r.name = v.trim()),
        ),
        _gap,
        _Labeled(
          'Cardinality',
          _dropdown<String>(
            key: ValueKey<String>('rel-cardinality-$id'),
            value: rel.cardinality,
            values: RelationshipDoc.cardinalities,
            label: RelationshipDoc.cardinalityLabel,
            onChanged: (String v) => _rel((RelationshipDoc r) => r.cardinality = v),
          ),
        ),
        _Labeled(
          'On delete',
          _dropdown<String>(
            key: ValueKey<String>('rel-on-delete-$id'),
            value: rel.onDelete,
            values: RelationshipDoc.actions,
            label: RelationshipDoc.actionLabel,
            onChanged: (String v) => _rel((RelationshipDoc r) => r.onDelete = v),
          ),
        ),
        if (rel.cardinality == 'many_to_many') ...<Widget>[
          Text(
            'Many-to-many relationships have no columns. Resolve this one into a bridge table before generating DDL.',
            style: context.text.bodySmall,
          ),
          _gap,
          FilledButton.icon(
            key: const ValueKey<String>('resolve-m2m'),
            onPressed: controller.busy ? null : () => controller.resolveManyToMany(id),
            icon: const Icon(Icons.call_split, size: 16),
            label: const Text('Resolve into bridge table'),
          ),
        ] else if (parent != null && child != null) ...<Widget>[
          Text('Columns', style: context.text.titleSmall),
          for (var i = 0; i < rel.columns.length; i++)
            Padding(
              padding: const EdgeInsets.only(top: HdsSpace.sm),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: _dropdown<String>(
                      key: ValueKey<String>('rel-$id-parent-$i'),
                      value: rel.columns[i].parent,
                      values: <String>[for (final c in parent.columns) c.id],
                      label: (String c) => parent.column(c)?.name ?? c,
                      onChanged: (String v) => _rel((RelationshipDoc r) => r.columns[i].parent = v),
                    ),
                  ),
                  const Padding(
                    padding: EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                    child: Text('→'),
                  ),
                  Expanded(
                    child: _dropdown<String>(
                      key: ValueKey<String>('rel-$id-child-$i'),
                      value: rel.columns[i].child,
                      values: <String>[for (final c in child.columns) c.id],
                      label: (String c) => child.column(c)?.name ?? c,
                      onChanged: (String v) => _rel((RelationshipDoc r) => r.columns[i].child = v),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Remove column pair',
                    iconSize: 16,
                    visualDensity: VisualDensity.compact,
                    onPressed: () => _rel((RelationshipDoc r) => r.columns.removeAt(i)),
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
            ),
          if (parent.columns.isNotEmpty && child.columns.isNotEmpty)
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton.icon(
                onPressed: () => _rel(
                  (RelationshipDoc r) => r.columns.add(ColumnPairDoc(parent: parent.columns.first.id, child: child.columns.first.id)),
                ),
                icon: const Icon(Icons.add, size: 16),
                label: const Text('Column pair'),
              ),
            ),
        ],
        const SizedBox(height: HdsSpace.lg),
        OutlinedButton.icon(
          onPressed: controller.deleteSelection,
          icon: const Icon(Icons.delete_outline, size: 16),
          label: const Text('Remove relationship'),
        ),
      ],
    );
  }
}
