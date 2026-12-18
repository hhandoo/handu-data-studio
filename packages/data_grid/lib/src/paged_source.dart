import 'dart:collection';

import 'package:flutter/foundation.dart';

import 'model.dart';

/// Loads pages lazily and caches a bounded number of them (LRU).
///
/// [rowAt] never blocks: it returns `null` for rows that are not loaded yet
/// and schedules the page load; listeners are notified when it arrives.
/// [reset] invalidates everything (after a sort/filter change); responses from
/// earlier generations are discarded so stale pages never appear.
///
/// A page whose load fails is not requested again until [retry] or [reset];
/// otherwise every rebuild would re-request it and fail in a loop.
class PagedGridSource extends ChangeNotifier {
  PagedGridSource({required this.columns, required int rowCount, required this.loader, this.pageSize = 200, this.maxCachedPages = 50})
    : assert(pageSize > 0),
      assert(maxCachedPages > 0),
      // A private field cannot be a named initializing formal.
      // ignore: prefer_initializing_formals
      _rowCount = rowCount;

  final List<GridColumn> columns;
  final PageLoader loader;
  final int pageSize;
  final int maxCachedPages;

  int _rowCount;
  int _generation = 0;
  bool _disposed = false;
  Object? _error;
  final LinkedHashMap<int, List<List<String?>>> _pages = LinkedHashMap<int, List<List<String?>>>();
  final Set<int> _inFlight = <int>{};
  final Set<int> _failed = <int>{};

  int get rowCount => _rowCount;
  Object? get error => _error;
  bool get isLoading => _inFlight.isNotEmpty;
  int get cachedPageCount => _pages.length;

  /// Row data, or `null` while loading.
  List<String?>? rowAt(int index) {
    if (index < 0 || index >= _rowCount) {
      return null;
    }
    final p = index ~/ pageSize;
    final page = _pages.remove(p);
    if (page == null) {
      _request(p);
      return null;
    }
    _pages[p] = page; // mark most recently used
    final i = index - p * pageSize;
    return i < page.length ? page[i] : null;
  }

  /// Rows that are currently cached in `[start, end)`; missing rows are skipped.
  List<List<String?>> cachedRows(int start, int end) {
    final out = <List<String?>>[];
    for (var i = start; i < end && i < _rowCount; i++) {
      final p = _pages[i ~/ pageSize];
      final j = i - (i ~/ pageSize) * pageSize;
      if (p != null && j < p.length) {
        out.add(p[j]);
      }
    }
    return out;
  }

  void _request(int page) {
    if (_inFlight.contains(page) || _failed.contains(page)) {
      return;
    }
    _inFlight.add(page);
    final gen = _generation;
    loader(page * pageSize, pageSize).then(
      (GridPage result) {
        if (_disposed || gen != _generation) {
          return;
        }
        _inFlight.remove(page);
        _error = null;
        _pages[page] = result.rows;
        _rowCount = result.totalRows;
        while (_pages.length > maxCachedPages) {
          _pages.remove(_pages.keys.first);
        }
        notifyListeners();
      },
      onError: (Object e) {
        if (_disposed || gen != _generation) {
          return;
        }
        _inFlight.remove(page);
        _failed.add(page);
        _error = e;
        notifyListeners();
      },
    );
  }

  /// Request the pages that failed to load again.
  void retry() {
    if (_failed.isEmpty && _error == null) {
      return;
    }
    _failed.clear();
    _error = null;
    notifyListeners();
  }

  /// Drop all cached pages, e.g. after sort or filter changes.
  void reset({int? rowCount}) {
    _generation++;
    _pages.clear();
    _inFlight.clear();
    _failed.clear();
    _error = null;
    if (rowCount != null) {
      _rowCount = rowCount;
    }
    notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
