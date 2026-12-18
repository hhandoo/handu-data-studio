import 'package:flutter_test/flutter_test.dart';
import 'package:sql_editor/sql_editor.dart';

SqlCatalog _catalog() => SqlCatalog(
  schemas: <String>['sales', 'public'],
  relations: const <SqlCatalogRelation>[
    SqlCatalogRelation(name: 'orders', schema: 'sales'),
    SqlCatalogRelation(name: 'order_lines', schema: 'sales'),
    SqlCatalogRelation(name: 'Customers', schema: 'public'),
    SqlCatalogRelation(name: 'recent', schema: 'public', kind: 'view'),
  ],
  columns: <String, List<SqlCatalogColumn>>{
    SqlCatalog.columnsKey('sales', 'orders'): const <SqlCatalogColumn>[SqlCatalogColumn('id', 'int'), SqlCatalogColumn('total', 'numeric')],
    SqlCatalog.columnsKey('public', 'Customers'): const <SqlCatalogColumn>[SqlCatalogColumn('id'), SqlCatalogColumn('Full Name')],
  },
);

List<String> _labels(SqlCompletionResult r) => r.items.map((SqlCompletionItem i) => i.label).toList();

/// Completion with the cursor at `|`.
SqlCompletionResult _at(String withCursor, {bool explicit = false, SqlIdentifierQuote quote = SqlIdentifierQuote.doubleQuote}) {
  final offset = withCursor.indexOf('|');
  final text = withCursor.replaceFirst('|', '');
  return completeSql(text, offset, _catalog(), explicit: explicit, quote: quote);
}

void main() {
  test('finds relations, aliases and comma lists in a statement', () {
    final refs = referencedRelations('SELECT * FROM sales.orders o JOIN "Customers" AS c ON 1=1, x; ');
    expect(refs.map((SqlRelationRef r) => r.toString()), <String>['sales.orders o', 'Customers c']);
    expect(referencedRelations('select * from a, b bb where 1').map((SqlRelationRef r) => r.toString()), <String>['a', 'b bb']);
    expect(referencedRelations("select * from read_csv('x.csv')"), isEmpty);
    expect(referencedRelations('insert into t (a) values (1)').single.name, 't');
  });

  test('after FROM offers relations and schemas, not keywords', () {
    final r = _at('SELECT * FROM ord|');
    expect(_labels(r), <String>['order_lines', 'orders']);
    expect(r.replaceStart, 'SELECT * FROM '.length);
    expect(r.replaceEnd, 'SELECT * FROM ord'.length);
    expect(_labels(_at('select * from |', explicit: true)), containsAll(<String>['orders', 'recent', 'sales', 'public']));
    expect(_labels(_at('select * from |', explicit: true)), isNot(contains('SELECT')));
  });

  test('alias and schema qualifiers', () {
    expect(_labels(_at('SELECT o.| FROM sales.orders o')), <String>['id', 'total']);
    expect(_labels(_at('SELECT o.t| FROM sales.orders o')), <String>['total']);
    expect(_labels(_at('SELECT * FROM sales.|')), <String>['order_lines', 'orders']);
    final quoted = _at('SELECT c.F| FROM "Customers" c');
    expect(_labels(quoted), <String>['Full Name']);
    expect(quoted.items.single.insertText, '"Full Name"');
    expect(_at('SELECT c.F| FROM "Customers" c', quote: SqlIdentifierQuote.backtick).items.single.insertText, '`Full Name`');
  });

  test('columns of the statement come before relations and keywords', () {
    final r = _at('SELECT t| FROM sales.orders; SELECT 1');
    expect(_labels(r).first, 'total');
    expect(_labels(_at('SELECT 1; SELECT t| FROM x')), isNot(contains('total')), reason: 'other statements do not count');
    expect(_labels(_at('SEL|')), contains('SELECT'));
  });

  test('quotes names that need it', () {
    expect(quoteIdentifierIfNeeded('orders'), 'orders');
    expect(quoteIdentifierIfNeeded('Customers'), '"Customers"');
    expect(quoteIdentifierIfNeeded('select'), '"select"');
    expect(quoteIdentifierIfNeeded('a"b'), '"a""b"');
    expect(_at('SELECT * FROM Cu|').items.single.insertText, '"Customers"');
  });

  test('stays quiet in strings, comments, with nothing typed, or on an exact match', () {
    expect(_at("SELECT 'or|'").isEmpty, isTrue);
    expect(_at('SELECT 1 -- or|').isEmpty, isTrue);
    expect(_at('SELECT 1 /* or| */').isEmpty, isTrue);
    expect(_at('SELECT |').isEmpty, isTrue);
    expect(_at('SELECT * FROM orders|').isEmpty, isTrue);
  });

  test('catalog lookups and lazy columns', () {
    final c = _catalog();
    expect(c.resolve(null, 'ORDERS')?.schema, 'sales');
    expect(c.resolve('public', 'orders'), isNull);
    final r = c.resolve(null, 'recent')!;
    expect(c.columnsOf(r), isNull);
    final c2 = c.withColumns('public', 'recent', const <SqlCatalogColumn>[SqlCatalogColumn('day')]);
    expect(c2.columnsOf(r)!.single.name, 'day');
  });
}
