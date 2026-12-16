import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

List<List<String?>> _rows(int offset, int limit, int total) => <List<String?>>[
  for (var i = offset; i < offset + limit && i < total; i++) <String?>['$i', i.isEven ? null : 'v$i'],
];

void main() {
  const cols = <GridColumn>[GridColumn(name: 'id', dataType: 'BIGINT'), GridColumn(name: 'v', dataType: 'VARCHAR')];

  test('loads pages lazily and deduplicates requests', () async {
    final calls = <int>[];
    final src = PagedGridSource(
      columns: cols,
      rowCount: 1000,
      pageSize: 100,
      loader: (int offset, int limit) async {
        calls.add(offset);
        return GridPage(offset: offset, rows: _rows(offset, limit, 1000), totalRows: 1000);
      },
    );
    expect(src.rowAt(5), isNull);
    expect(src.rowAt(6), isNull); // same page: no second request
    await Future<void>.delayed(Duration.zero);
    expect(calls, <int>[0]);
    expect(src.rowAt(5), <String?>['5', 'v5']);
    expect(src.rowAt(4)![1], isNull, reason: 'NULL preserved');
    src.rowAt(950);
    await Future<void>.delayed(Duration.zero);
    expect(calls, <int>[0, 900]);
  });

  test('cache is bounded (LRU)', () async {
    final src = PagedGridSource(
      columns: cols,
      rowCount: 100000,
      pageSize: 10,
      maxCachedPages: 3,
      loader: (int o, int l) async => GridPage(offset: o, rows: _rows(o, l, 100000), totalRows: 100000),
    );
    for (var p = 0; p < 10; p++) {
      src.rowAt(p * 10);
      await Future<void>.delayed(Duration.zero);
    }
    expect(src.cachedPageCount, 3);
  });

  test('reset discards stale responses', () async {
    final pending = Completer<GridPage>();
    var first = true;
    final src = PagedGridSource(
      columns: cols,
      rowCount: 100,
      pageSize: 50,
      loader: (int o, int l) {
        if (first) {
          first = false;
          return pending.future;
        }
        return Future<GridPage>.value(
          GridPage(
            offset: o,
            rows: <List<String?>>[
              <String?>['new', 'x'],
            ],
            totalRows: 1,
          ),
        );
      },
    );
    src.rowAt(0);
    src.reset(rowCount: 1);
    src.rowAt(0);
    await Future<void>.delayed(Duration.zero);
    pending.complete(
      const GridPage(
        offset: 0,
        rows: <List<String?>>[
          <String?>['stale', 'x'],
        ],
        totalRows: 100,
      ),
    );
    await Future<void>.delayed(Duration.zero);
    expect(src.rowAt(0)![0], 'new');
    expect(src.rowCount, 1);
  });

  test('loader errors are surfaced', () async {
    final src = PagedGridSource(columns: cols, rowCount: 10, loader: (int o, int l) async => throw StateError('boom'));
    src.rowAt(0);
    await Future<void>.delayed(Duration.zero);
    expect(src.error, isA<StateError>());
  });

  test('a failed page is not re-requested until retry', () async {
    var calls = 0;
    var fail = true;
    final src = PagedGridSource(
      columns: cols,
      rowCount: 10,
      loader: (int o, int l) async {
        calls++;
        if (fail) {
          throw StateError('boom');
        }
        return GridPage(offset: o, rows: _rows(o, l, 10), totalRows: 10);
      },
    );
    src.rowAt(0);
    await Future<void>.delayed(Duration.zero);
    for (var i = 0; i < 5; i++) {
      expect(src.rowAt(0), isNull);
      await Future<void>.delayed(Duration.zero);
    }
    expect(calls, 1);
    fail = false;
    src.retry();
    expect(src.error, isNull);
    src.rowAt(0);
    await Future<void>.delayed(Duration.zero);
    expect(calls, 2);
    expect(src.rowAt(0), <String?>['0', null]);
  });

  test('TSV export escapes separators and NULLs', () {
    final tsv = rowsToTsv(cols, <List<String?>>[
      <String?>['1', 'a\tb\nc'],
      <String?>['2', null],
    ]);
    expect(tsv, 'id\tv\n1\ta b c\n2\t\n');
  });

  testWidgets('grid renders a huge source without building every row', (WidgetTester tester) async {
    var loads = 0;
    final src = PagedGridSource(
      columns: cols,
      rowCount: 5000000,
      pageSize: 200,
      loader: (int o, int l) async {
        loads++;
        return GridPage(offset: o, rows: _rows(o, l, 5000000), totalRows: 5000000);
      },
    );
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.dark),
        home: Scaffold(body: DataGrid(source: src)),
      ),
    );
    await tester.pump();
    await tester.pump();
    expect(find.text('v1'), findsOneWidget);
    expect(find.text('NULL'), findsWidgets);
    expect(loads, 1, reason: 'only the visible page is requested');
    expect(find.text('id'), findsOneWidget);
  });

  testWidgets('load errors are shown with a working Retry', (WidgetTester tester) async {
    var fail = true;
    final src = PagedGridSource(
      columns: cols,
      rowCount: 3,
      loader: (int o, int l) async {
        if (fail) {
          throw StateError('disk unavailable');
        }
        return GridPage(offset: o, rows: _rows(o, l, 3), totalRows: 3);
      },
    );
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.dark),
        home: Scaffold(body: DataGrid(source: src)),
      ),
    );
    await tester.pump();
    await tester.pump();
    expect(find.textContaining('disk unavailable'), findsOneWidget);
    fail = false;
    await tester.tap(find.text('Retry'));
    await tester.pump();
    await tester.pump();
    expect(find.textContaining('disk unavailable'), findsNothing);
    expect(find.text('v1'), findsOneWidget);
  });

  testWidgets('header click requests sort', (WidgetTester tester) async {
    String? sorted;
    final src = PagedGridSource(
      columns: cols,
      rowCount: 3,
      loader: (int o, int l) async => GridPage(offset: o, rows: _rows(o, l, 3), totalRows: 3),
    );
    await tester.pumpWidget(
      MaterialApp(
        theme: buildHdsTheme(Brightness.light),
        home: Scaffold(
          body: DataGrid(source: src, onSortRequested: (String c) => sorted = c),
        ),
      ),
    );
    await tester.pump();
    await tester.tap(find.text('VARCHAR'));
    expect(sorted, 'v');
  });
}
