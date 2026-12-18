import 'package:material_ui/material_ui.dart';

import 'app_controller.dart';

/// A notice together with when it was raised.
class NoticeRecord {
  const NoticeRecord(this.notice, this.at);

  final Notice notice;
  final DateTime at;
}

/// In-memory history of this session's notices, shown in the Messages panel.
/// Nothing is persisted: notices can mention file paths and object names.
class NotificationCentre extends ChangeNotifier {
  NotificationCentre({this.capacity = 200, DateTime Function()? clock}) : _clock = clock ?? DateTime.now;

  final int capacity;
  final DateTime Function() _clock;
  final List<NoticeRecord> _records = <NoticeRecord>[];
  int _unread = 0;
  bool _disposed = false;

  /// Newest first.
  List<NoticeRecord> get records => List<NoticeRecord>.unmodifiable(_records.reversed);
  int get unread => _unread;
  bool get hasUnreadErrors => _records.reversed.take(_unread).any((NoticeRecord r) => r.notice.isError);

  /// Records [notice]; [read] is true when the user is already looking at
  /// the Messages panel.
  void add(Notice notice, {bool read = false}) {
    if (_disposed) {
      return;
    }
    _records.add(NoticeRecord(notice, _clock()));
    if (_records.length > capacity) {
      _records.removeRange(0, _records.length - capacity);
    }
    if (!read) {
      _unread = (_unread + 1).clamp(0, capacity);
    }
    notifyListeners();
  }

  void markAllRead() {
    if (_unread != 0 && !_disposed) {
      _unread = 0;
      notifyListeners();
    }
  }

  void clear() {
    if (_disposed) {
      return;
    }
    _records.clear();
    _unread = 0;
    notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
