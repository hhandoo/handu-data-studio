/// Virtualized, paged data grid.
///
/// The grid never holds a full result set: [PagedGridSource] requests fixed
/// size pages from a loader on demand (as rows scroll into view) and keeps a
/// bounded LRU cache of pages. [DataGrid] renders only the visible cells in
/// both directions, so a million rows by thousands of columns stays cheap.
library;

export 'src/data_grid.dart';
export 'src/model.dart';
export 'src/paged_source.dart';
