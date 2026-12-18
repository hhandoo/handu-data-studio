import 'dart:convert';

/// Dart view of the `hds_modeler::DataModel` JSON document. The engine owns
/// the format (validation, DDL, storage); the app edits this mirror and
/// sends it back as JSON. Field names match the Rust serde names.
class ModelDoc {
  ModelDoc({
    this.formatVersion = 1,
    required this.id,
    required this.name,
    this.description = '',
    this.kind = 'physical',
    this.dialect = 'sqlite',
    List<EntityDoc>? entities,
    List<RelationshipDoc>? relationships,
  }) : entities = entities ?? <EntityDoc>[],
       relationships = relationships ?? <RelationshipDoc>[];

  int formatVersion;
  String id;
  String name;
  String description;

  /// `logical` or `physical`.
  String kind;

  /// `sqlite`, `postgres`, `mysql` or `duckdb`.
  String dialect;
  final List<EntityDoc> entities;
  final List<RelationshipDoc> relationships;

  static const List<String> dialects = <String>['sqlite', 'postgres', 'mysql', 'duckdb'];

  static String dialectLabel(String d) => switch (d) {
    'sqlite' => 'SQLite',
    'postgres' => 'PostgreSQL',
    'mysql' => 'MySQL / MariaDB',
    'duckdb' => 'DuckDB',
    _ => d,
  };

  /// Portable type names the engine maps to each dialect. Any other
  /// syntactically valid type is passed through unchanged.
  static const List<String> portableTypes = <String>[
    'integer',
    'bigint',
    'smallint',
    'decimal(18,2)',
    'real',
    'double',
    'varchar(255)',
    'char(1)',
    'text',
    'boolean',
    'date',
    'time',
    'timestamp',
    'timestamptz',
    'uuid',
    'json',
    'blob',
  ];

  factory ModelDoc.fromJson(String json) {
    final decoded = jsonDecode(json);
    if (decoded is! Map<String, Object?>) {
      throw const FormatException('A data model must be a JSON object');
    }
    return ModelDoc.fromMap(decoded);
  }

  factory ModelDoc.fromMap(Map<String, Object?> m) => ModelDoc(
    formatVersion: _int(m['format_version'], 1),
    id: _str(m['id']),
    name: _str(m['name']),
    description: _str(m['description']),
    kind: _str(m['kind'], 'physical'),
    dialect: _str(m['dialect'], 'sqlite'),
    entities: _list(m['entities']).map(EntityDoc.fromMap).toList(),
    relationships: _list(m['relationships']).map(RelationshipDoc.fromMap).toList(),
  );

  Map<String, Object?> toMap() => <String, Object?>{
    'format_version': formatVersion,
    'id': id,
    'name': name,
    'description': description,
    'kind': kind,
    'dialect': dialect,
    'entities': <Object?>[for (final e in entities) e.toMap()],
    'relationships': <Object?>[for (final r in relationships) r.toMap()],
  };

  String toJson() => jsonEncode(toMap());

  ModelDoc copy() => ModelDoc.fromMap(jsonDecode(toJson()) as Map<String, Object?>);

  EntityDoc? entity(String id) {
    for (final e in entities) {
      if (e.id == id) {
        return e;
      }
    }
    return null;
  }

  RelationshipDoc? relationship(String id) {
    for (final r in relationships) {
      if (r.id == id) {
        return r;
      }
    }
    return null;
  }

  /// An id with [prefix] not used by any entity, column or relationship.
  String freshId(String prefix) {
    final taken = <String>{
      for (final e in entities) ...<String>[e.id, for (final c in e.columns) c.id],
      for (final r in relationships) r.id,
    };
    var n = taken.length + 1;
    while (taken.contains('$prefix$n')) {
      n++;
    }
    return '$prefix$n';
  }

  /// A table name not used by another entity, based on [base].
  String freshEntityName(String base) {
    final names = <String>{for (final e in entities) e.name.toLowerCase()};
    if (!names.contains(base.toLowerCase())) {
      return base;
    }
    var n = 2;
    while (names.contains('${base}_$n'.toLowerCase())) {
      n++;
    }
    return '${base}_$n';
  }

  /// Remove an entity and every relationship that touches it.
  void removeEntity(String id) {
    entities.removeWhere((EntityDoc e) => e.id == id);
    relationships.removeWhere((RelationshipDoc r) => r.parent == id || r.child == id);
  }

  /// Remove a column and the relationship column pairs that use it.
  /// Relationships left without pairs are kept (they show up as issues).
  void removeColumn(String entityId, String columnId) {
    entity(entityId)?.columns.removeWhere((ColumnDoc c) => c.id == columnId);
    for (final r in relationships) {
      r.columns.removeWhere((ColumnPairDoc p) => p.parent == columnId || p.child == columnId);
    }
  }
}

class EntityDoc {
  EntityDoc({
    required this.id,
    required this.name,
    this.schema,
    this.role = 'table',
    this.description = '',
    List<ColumnDoc>? columns,
    this.x = 0,
    this.y = 0,
  }) : columns = columns ?? <ColumnDoc>[];

  String id;
  String name;
  String? schema;

  /// `table`, `fact`, `dimension` or `bridge`.
  String role;
  String description;
  final List<ColumnDoc> columns;
  double x;
  double y;

  static const List<String> roles = <String>['table', 'fact', 'dimension', 'bridge'];

  factory EntityDoc.fromMap(Map<String, Object?> m) {
    final pos = m['position'];
    final p = pos is Map<String, Object?> ? pos : const <String, Object?>{};
    return EntityDoc(
      id: _str(m['id']),
      name: _str(m['name']),
      schema: m['schema'] is String ? m['schema']! as String : null,
      role: _str(m['role'], 'table'),
      description: _str(m['description']),
      columns: _list(m['columns']).map(ColumnDoc.fromMap).toList(),
      x: _double(p['x']),
      y: _double(p['y']),
    );
  }

  Map<String, Object?> toMap() => <String, Object?>{
    'id': id,
    'name': name,
    'schema': schema,
    'role': role,
    'description': description,
    'columns': <Object?>[for (final c in columns) c.toMap()],
    'position': <String, Object?>{'x': x, 'y': y},
  };

  ColumnDoc? column(String id) {
    for (final c in columns) {
      if (c.id == id) {
        return c;
      }
    }
    return null;
  }

  List<ColumnDoc> get primaryKey => columns.where((ColumnDoc c) => c.primaryKey).toList();

  String get qualifiedName => schema == null || schema!.isEmpty ? name : '$schema.$name';
}

class ColumnDoc {
  ColumnDoc({
    required this.id,
    required this.name,
    required this.dataType,
    this.nullable = true,
    this.primaryKey = false,
    this.unique = false,
    this.defaultValue,
    this.expression,
    this.description = '',
  });

  String id;
  String name;
  String dataType;
  bool nullable;
  bool primaryKey;
  bool unique;
  String? defaultValue;

  /// Set for a calculated (generated) column.
  String? expression;
  String description;

  factory ColumnDoc.fromMap(Map<String, Object?> m) => ColumnDoc(
    id: _str(m['id']),
    name: _str(m['name']),
    dataType: _str(m['data_type']),
    nullable: m['nullable'] is bool ? m['nullable']! as bool : true,
    primaryKey: m['primary_key'] == true,
    unique: m['unique'] == true,
    defaultValue: m['default_value'] is String ? m['default_value']! as String : null,
    expression: m['expression'] is String ? m['expression']! as String : null,
    description: _str(m['description']),
  );

  Map<String, Object?> toMap() => <String, Object?>{
    'id': id,
    'name': name,
    'data_type': dataType,
    'nullable': nullable,
    'primary_key': primaryKey,
    'unique': unique,
    'default_value': defaultValue,
    'expression': expression,
    'description': description,
  };
}

class ColumnPairDoc {
  ColumnPairDoc({required this.parent, required this.child});

  /// Column id on the parent (referenced) entity.
  String parent;

  /// Column id on the child (referencing) entity.
  String child;

  factory ColumnPairDoc.fromMap(Map<String, Object?> m) => ColumnPairDoc(parent: _str(m['parent']), child: _str(m['child']));

  Map<String, Object?> toMap() => <String, Object?>{'parent': parent, 'child': child};
}

/// Points from the parent (the "one" side, whose key is referenced) to the
/// child (the side holding the foreign key).
class RelationshipDoc {
  RelationshipDoc({
    required this.id,
    this.name = '',
    required this.parent,
    required this.child,
    this.cardinality = 'one_to_many',
    List<ColumnPairDoc>? columns,
    this.onDelete = 'no_action',
  }) : columns = columns ?? <ColumnPairDoc>[];

  String id;
  String name;
  String parent;
  String child;

  /// `one_to_one`, `one_to_many` or `many_to_many`.
  String cardinality;
  final List<ColumnPairDoc> columns;

  /// `no_action`, `restrict`, `cascade` or `set_null`.
  String onDelete;

  static const List<String> cardinalities = <String>['one_to_one', 'one_to_many', 'many_to_many'];
  static const List<String> actions = <String>['no_action', 'restrict', 'cascade', 'set_null'];

  static String cardinalityLabel(String c) => switch (c) {
    'one_to_one' => 'One to one',
    'one_to_many' => 'One to many',
    'many_to_many' => 'Many to many',
    _ => c,
  };

  static String actionLabel(String a) => switch (a) {
    'no_action' => 'No action',
    'restrict' => 'Restrict',
    'cascade' => 'Cascade',
    'set_null' => 'Set null',
    _ => a,
  };

  factory RelationshipDoc.fromMap(Map<String, Object?> m) => RelationshipDoc(
    id: _str(m['id']),
    name: _str(m['name']),
    parent: _str(m['parent']),
    child: _str(m['child']),
    cardinality: _str(m['cardinality'], 'one_to_many'),
    columns: _list(m['columns']).map(ColumnPairDoc.fromMap).toList(),
    onDelete: _str(m['on_delete'], 'no_action'),
  );

  Map<String, Object?> toMap() => <String, Object?>{
    'id': id,
    'name': name,
    'parent': parent,
    'child': child,
    'cardinality': cardinality,
    'columns': <Object?>[for (final p in columns) p.toMap()],
    'on_delete': onDelete,
  };
}

String _str(Object? v, [String fallback = '']) => v is String ? v : fallback;

int _int(Object? v, int fallback) => v is int ? v : fallback;

double _double(Object? v) => v is num && v.isFinite ? v.toDouble() : 0;

Iterable<Map<String, Object?>> _list(Object? v) =>
    v is List<Object?> ? v.whereType<Map<String, Object?>>() : const <Map<String, Object?>>[];
