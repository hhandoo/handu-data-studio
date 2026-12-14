/// A grid column.
class GridColumn {
  const GridColumn({required this.name, this.dataType = ''});

  final String name;

  /// Database type name, e.g. BIGINT, VARCHAR, DECIMAL(18,2).
  final String dataType;

  static const Set<String> _numericPrefixes = <String>{
    'TINYINT',
    'SMALLINT',
    'INTEGER',
    'INT',
    'BIGINT',
    'HUGEINT',
    'UTINYINT',
    'USMALLINT',
    'UINTEGER',
    'UBIGINT',
    'UHUGEINT',
    'FLOAT',
    'REAL',
    'DOUBLE',
    'DECIMAL',
    'NUMERIC',
  };

  bool get isNumeric {
    final t = dataType.toUpperCase();
    return _numericPrefixes.any((String p) => t == p || t.startsWith('$p('));
  }
}

/// One page returned by a [PageLoader].
class GridPage {
  const GridPage({required this.offset, required this.rows, required this.totalRows});

  final int offset;

  /// Row-major cells; `null` represents SQL NULL.
  final List<List<String?>> rows;

  /// Total rows available for the current query/filter.
  final int totalRows;
}

typedef PageLoader = Future<GridPage> Function(int offset, int limit);

enum SortDirection { ascending, descending }

class GridSort {
  const GridSort(this.column, this.direction);

  final String column;
  final SortDirection direction;
}

/// Cell coordinate in data space (row index, column index).
class CellRef {
  const CellRef(this.row, this.column);

  final int row;
  final int column;

  @override
  bool operator ==(Object other) => other is CellRef && other.row == row && other.column == column;

  @override
  int get hashCode => Object.hash(row, column);
}

/// Formats rows as tab-separated text for the clipboard. Tabs/newlines inside
/// values are replaced with spaces; NULL becomes an empty field.
String rowsToTsv(List<GridColumn> columns, Iterable<List<String?>> rows, {bool header = true}) {
  String clean(String? v) => (v ?? '').replaceAll(RegExp(r'[\t\r\n]'), ' ');
  final b = StringBuffer();
  if (header) {
    b.writeln(columns.map((GridColumn c) => clean(c.name)).join('\t'));
  }
  for (final r in rows) {
    b.writeln(r.map(clean).join('\t'));
  }
  return b.toString();
}
