import 'package:flutter_test/flutter_test.dart';
import 'package:sql_editor/sql_editor.dart';

SqlSignatureHelp? at(String marked, {String? driver = 'postgres', List<SqlFunctionSignature> extra = const <SqlFunctionSignature>[]}) {
  final offset = marked.indexOf('|');
  final text = marked.replaceFirst('|', '');
  return signatureHelpAt(text, offset, <SqlFunctionSignature>[...builtinSqlFunctions(driver), ...extra]);
}

void main() {
  test('finds the call and the argument under the cursor', () {
    final h = at('SELECT replace(name, |')!;
    expect(h.name, 'replace');
    expect(h.argumentIndex, 1);
    expect(h.activeParameter, 1);
    expect(h.best.label, 'replace(text, from, to) → text');
    expect(at('SELECT replace(|name')!.activeParameter, 0);
  });

  test('nested calls use the innermost; closed calls and plain parentheses give nothing', () {
    final h = at('SELECT coalesce(lower(a|), b)')!;
    expect(h.name, 'lower');
    expect(at('SELECT coalesce(lower(a), |b)')!.name, 'coalesce');
    expect(at('SELECT lower(a)|'), isNull);
    expect(at('SELECT * FROM t WHERE id IN (1, |2)'), isNull);
    expect(at('SELECT (1 + |2)'), isNull);
    expect(at('SELECT unknown_fn(|'), isNull);
  });

  test('commas and parentheses in strings and comments do not count', () {
    expect(at("SELECT replace('a,b)', |")!.argumentIndex, 1);
    expect(at('SELECT replace(a /* x, y) */, |')!.argumentIndex, 1);
    expect(at("SELECT replace(a, 'one, two|")!.argumentIndex, 1, reason: 'typing inside a string argument');
  });

  test('a new statement starts fresh', () {
    expect(at('SELECT lower(a; SELECT |'), isNull);
  });

  test('overloads: the one that fits the argument count comes first; variadic parameters repeat', () {
    expect(at('SELECT round(x|')!.best.parameters, <String>['number']);
    expect(at('SELECT round(x, |')!.best.parameters, <String>['number', 'digits']);
    final c = at('SELECT coalesce(a, b, c, |')!;
    expect(c.argumentIndex, 3);
    expect(c.activeParameter, 1, reason: 'value... takes every later argument');
    expect(at('SELECT lower(a, |')!.activeParameter, -1, reason: 'too many arguments');
  });

  test('dialects differ, and database functions from the catalog are included', () {
    expect(at('SELECT date_trunc(|', driver: 'postgres'), isNotNull);
    expect(at('SELECT date_trunc(|', driver: 'mysql'), isNull);
    expect(at("SELECT strftime('%Y', |", driver: 'sqlite')!.best.parameters.first, 'format');
    expect(at('SELECT strftime(ts, |', driver: 'duckdb')!.best.parameters.first, 'timestamp');
    final own = SqlFunctionSignature.fromDetail('Add_Tax', 'amount numeric, rate numeric DEFAULT 0.2');
    expect(own.parameters, <String>['amount numeric', 'rate numeric DEFAULT 0.2']);
    final h = at('SELECT add_tax(price, |', extra: <SqlFunctionSignature>[own])!;
    expect(h.best.name, 'Add_Tax');
    expect(h.activeParameter, 1);
    expect(SqlFunctionSignature.fromDetail('f', '').parameters, isEmpty);
  });

  test('splitTopLevel respects nesting and quotes', () {
    expect(splitTopLevel("a numeric(10, 2), b text DEFAULT 'x,y'"), <String>['a numeric(10, 2)', "b text DEFAULT 'x,y'"]);
    expect(splitTopLevel(''), isEmpty);
  });
}
