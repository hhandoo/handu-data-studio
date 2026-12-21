import 'dart:convert';

/// The kinds of schedule the editor offers. Daily, weekdays and weekly
/// schedules are stored as cron expressions in a time zone. The last four
/// are event triggers: they run when something happens, not on the clock.
enum ScheduleKind {
  minutes,
  hours,
  daily,
  weekdays,
  weekly,
  cron,
  once,
  window,
  appStart,
  pipelineFinished,
  fileArrival,
  qualityResult,
  sqlCondition,
  customEvent,
  login,
  resume,
}

/// Which finished runs of the upstream pipeline start a
/// [ScheduleKind.pipelineFinished] trigger.
enum UpstreamOn { succeeded, failed, completed }

/// Which data-quality runs start a [ScheduleKind.qualityResult] trigger:
/// those with a failed rule, or those with a failed or warning rule.
enum QualityOn { failed, warning }

const List<String> weekdayNames = <String>['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];

/// When a [ScheduleKind.sqlCondition] trigger starts a run: when its
/// query's value turns true, or whenever the value changes.
enum SqlConditionOn { becomesTrue, changes }

/// What to do with occurrences missed while the app was closed or asleep.
enum MissedPolicy { skip, runLatest, runAll }

String _two(int v) => v.toString().padLeft(2, '0');

/// Weekday tokens of maintenance windows, Monday first, with short names.
const List<(String, String)> windowDays = <(String, String)>[
  ('mon', 'Mon'),
  ('tue', 'Tue'),
  ('wed', 'Wed'),
  ('thu', 'Thu'),
  ('fri', 'Fri'),
  ('sat', 'Sat'),
  ('sun', 'Sun'),
];

/// A time of the week when a timed trigger's runs do not start (ADR-0042).
class MaintenanceDraft {
  MaintenanceDraft({this.name = '', Set<String>? days, this.start = '22:00', this.end = '02:00', this.timezone = 'UTC', this.skip = false})
    : days = days ?? <String>{};

  String name;

  /// Days the window starts on (`mon` … `sun`); empty for every day.
  Set<String> days;
  String start;
  String end;
  String timezone;

  /// Skip runs due inside instead of holding them until the window ends.
  bool skip;

  static final RegExp _time = RegExp(r'^([01]\d|2[0-3]):[0-5]\d$');

  static MaintenanceDraft fromJson(Map<String, dynamic> m) => MaintenanceDraft(
    name: (m['name'] as String?) ?? '',
    days: <String>{for (final d in (m['days'] as List<dynamic>?) ?? const <dynamic>[]) '$d'},
    start: (m['start'] as String?) ?? '',
    end: (m['end'] as String?) ?? '',
    timezone: (m['time_zone'] as String?) ?? 'UTC',
    skip: m['action'] == 'skip',
  );

  Map<String, Object?> toJson() => <String, Object?>{
    if (name.trim().isNotEmpty) 'name': name.trim(),
    if (days.isNotEmpty)
      'days': <String>[
        for (final (d, _) in windowDays)
          if (days.contains(d)) d,
      ],
    'start': start.trim(),
    'end': end.trim(),
    'time_zone': timezone.trim(),
    if (skip) 'action': 'skip',
  };

  /// What the editor can tell without the engine.
  String? get problem {
    if (!_time.hasMatch(start.trim()) || !_time.hasMatch(end.trim())) {
      return 'Enter the window\'s start and end as hh:mm.';
    }
    if (start.trim() == end.trim()) {
      return 'A maintenance window needs different start and end times.';
    }
    return null;
  }

  /// "Sun 22:00–02:00 (next day), Europe/Berlin: runs held".
  String describe() {
    final when = days.isEmpty || days.length == 7
        ? 'Every day'
        : <String>[
            for (final (d, label) in windowDays)
              if (days.contains(d)) label,
          ].join(', ');
    final nextDay = end.trim().compareTo(start.trim()) <= 0 ? ' (next day)' : '';
    final title = name.trim().isEmpty ? '' : '${name.trim()}: ';
    return '$title$when ${start.trim()}–${end.trim()}$nextDay, $timezone; ${skip ? 'runs skipped' : 'runs held until it ends'}';
  }
}

/// An editable trigger definition, converted to and from the engine's JSON
/// (`hds_scheduler::TriggerDefinition`).
class ScheduleDraft {
  ScheduleDraft({
    this.kind = ScheduleKind.daily,
    this.every = 15,
    this.hour = 9,
    this.minute = 0,
    this.weekday = 1,
    this.cron = '0 9 * * *',
    this.timezone = 'UTC',
    this.once,
    this.windowMinutes = 60,
    this.windowStart,
    this.windowDelayMinutes = 0,
    this.missed = MissedPolicy.runLatest,
    this.catchUpMax = 10,
    this.graceSecs = 60,
    this.activeFrom,
    this.activeUntil,
    this.backfillFrom,
    this.anchor,
    this.upstreamPipelineId,
    this.upstreamOn = UpstreamOn.succeeded,
    this.includeManual = false,
    this.folder = '',
    this.pattern = '*.csv',
    this.stableSecs = 10,
    this.recursive = false,
    this.qualityAsset = '',
    this.qualityOn = QualityOn.failed,
    this.conditionConnectionId = '',
    this.conditionDatabase = '',
    this.conditionSql = '',
    this.conditionEveryMinutes = 5,
    this.conditionOn = SqlConditionOn.becomesTrue,
    this.eventName = '',
    this.loginRemote = false,
  });

  ScheduleKind kind;

  /// Maintenance windows (timed schedules only).
  List<MaintenanceDraft> maintenance = <MaintenanceDraft>[];

  /// Minutes or hours between runs.
  int every;
  int hour;
  int minute;

  /// 0 = Sunday … 6 = Saturday (cron numbering).
  int weekday;
  String cron;
  String timezone;
  DateTime? once;
  int windowMinutes;
  DateTime? windowStart;
  int windowDelayMinutes;
  MissedPolicy missed;
  int catchUpMax;
  int graceSecs;
  DateTime? activeFrom;
  DateTime? activeUntil;
  DateTime? backfillFrom;

  /// Where an interval counts from (kept when an interval trigger is edited).
  DateTime? anchor;

  /// The pipeline whose finished runs start this one.
  String? upstreamPipelineId;
  UpstreamOn upstreamOn;

  /// Count runs started by hand too, not only runs other triggers started.
  bool includeManual;

  /// The watched folder (full path) and file name pattern(s), `;`-separated.
  String folder;
  String pattern;

  /// How long a file must stay unchanged before it counts as arrived.
  int stableSecs;
  bool recursive;

  /// The catalogue key of the table whose results count (empty: any table).
  String qualityAsset;
  QualityOn qualityOn;

  /// The connection, database and query of a SQL condition, checked every
  /// [conditionEveryMinutes] minutes.
  String conditionConnectionId;
  String conditionDatabase;
  String conditionSql;
  int conditionEveryMinutes;
  SqlConditionOn conditionOn;

  /// The custom event a [ScheduleKind.customEvent] trigger waits for.
  String eventName;

  /// Whether logins over the network (SSH) start a [ScheduleKind.login] trigger.
  bool loginRemote;

  /// What custom event names may be: as the engine checks them.
  static final RegExp eventNamePattern = RegExp(r'^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$');

  bool get isEvent =>
      kind == ScheduleKind.appStart ||
      kind == ScheduleKind.pipelineFinished ||
      kind == ScheduleKind.fileArrival ||
      kind == ScheduleKind.qualityResult ||
      kind == ScheduleKind.sqlCondition ||
      kind == ScheduleKind.customEvent ||
      kind == ScheduleKind.login ||
      kind == ScheduleKind.resume;

  static final RegExp _daily = RegExp(r'^(\d{1,2}) (\d{1,2}) \* \* \*$');
  static final RegExp _weekdays = RegExp(r'^(\d{1,2}) (\d{1,2}) \* \* 1-5$');
  static final RegExp _weekly = RegExp(r'^(\d{1,2}) (\d{1,2}) \* \* ([0-6])$');

  /// Read a stored definition. Unknown shapes are kept as cron or interval.
  static ScheduleDraft fromJson(String json) {
    final d = ScheduleDraft();
    final m = jsonDecode(json) as Map<String, dynamic>;
    final s = m['schedule'] as Map<String, dynamic>;
    DateTime? time(Object? v) => v is String ? DateTime.tryParse(v) : null;
    switch (s['type']) {
      case 'cron':
        final expr = (s['expression'] as String).trim();
        d
          ..cron = expr
          ..timezone = s['timezone'] as String;
        RegExpMatch? hit;
        if ((hit = _daily.firstMatch(expr)) != null) {
          d.kind = ScheduleKind.daily;
        } else if ((hit = _weekdays.firstMatch(expr)) != null) {
          d.kind = ScheduleKind.weekdays;
        } else if ((hit = _weekly.firstMatch(expr)) != null) {
          d
            ..kind = ScheduleKind.weekly
            ..weekday = int.parse(hit!.group(3)!);
        } else {
          d.kind = ScheduleKind.cron;
        }
        if (hit != null) {
          d
            ..minute = int.parse(hit.group(1)!)
            ..hour = int.parse(hit.group(2)!);
        }
      case 'interval':
        final secs = (s['every_secs'] as num).toInt();
        d.anchor = time(s['anchor']);
        if (secs % 3600 == 0) {
          d
            ..kind = ScheduleKind.hours
            ..every = secs ~/ 3600;
        } else {
          d
            ..kind = ScheduleKind.minutes
            ..every = (secs / 60).ceil();
        }
      case 'one_time':
        d
          ..kind = ScheduleKind.once
          ..once = time(s['at']);
      case 'tumbling_window':
        d
          ..kind = ScheduleKind.window
          ..windowMinutes = ((s['size_secs'] as num).toInt() / 60).ceil()
          ..windowStart = time(s['start'])
          ..windowDelayMinutes = (((s['delay_secs'] as num?) ?? 0).toInt() / 60).ceil();
      case 'app_start':
        d.kind = ScheduleKind.appStart;
      case 'pipeline_finished':
        d
          ..kind = ScheduleKind.pipelineFinished
          ..upstreamPipelineId = s['pipeline_id'] as String?
          ..upstreamOn = switch (s['on']) {
            'failed' => UpstreamOn.failed,
            'completed' => UpstreamOn.completed,
            _ => UpstreamOn.succeeded,
          }
          ..includeManual = s['include_manual'] == true;
      case 'file_arrival':
        d
          ..kind = ScheduleKind.fileArrival
          ..folder = (s['folder'] as String?) ?? ''
          ..pattern = (s['pattern'] as String?) ?? ''
          ..stableSecs = ((s['stable_secs'] as num?) ?? 10).toInt()
          ..recursive = s['recursive'] == true;
      case 'quality_result':
        d
          ..kind = ScheduleKind.qualityResult
          ..qualityAsset = (s['asset'] as String?) ?? ''
          ..qualityOn = s['on'] == 'warning' ? QualityOn.warning : QualityOn.failed;
      case 'sql_condition':
        d
          ..kind = ScheduleKind.sqlCondition
          ..conditionConnectionId = (s['connection_id'] as String?) ?? ''
          ..conditionDatabase = (s['database'] as String?) ?? ''
          ..conditionSql = (s['sql'] as String?) ?? ''
          ..conditionEveryMinutes = ((((s['every_secs'] as num?) ?? 300).toInt()) / 60).ceil()
          ..conditionOn = s['on'] == 'changes' ? SqlConditionOn.changes : SqlConditionOn.becomesTrue;
      case 'login':
        d
          ..kind = ScheduleKind.login
          ..loginRemote = s['remote'] == true;
      case 'resume':
        d.kind = ScheduleKind.resume;
      case 'custom_event':
        d
          ..kind = ScheduleKind.customEvent
          ..eventName = (s['name'] as String?) ?? '';
    }
    final missed = m['missed'] as Map<String, dynamic>?;
    switch (missed?['policy']) {
      case 'skip':
        d.missed = MissedPolicy.skip;
      case 'run_all':
        d
          ..missed = MissedPolicy.runAll
          ..catchUpMax = (missed!['max'] as num).toInt();
      default:
        d.missed = MissedPolicy.runLatest;
    }
    d
      ..graceSecs = ((m['grace_secs'] as num?) ?? 60).toInt()
      ..activeFrom = time(m['active_from'])
      ..activeUntil = time(m['active_until'])
      ..backfillFrom = time(m['backfill_from'])
      ..maintenance = <MaintenanceDraft>[
        for (final w in (m['maintenance'] as List<dynamic>?) ?? const <dynamic>[]) MaintenanceDraft.fromJson(w as Map<String, dynamic>),
      ];
    return d;
  }

  /// The cron expression the draft stands for, if it is a cron kind.
  String? get cronExpression => switch (kind) {
    ScheduleKind.daily => '$minute $hour * * *',
    ScheduleKind.weekdays => '$minute $hour * * 1-5',
    ScheduleKind.weekly => '$minute $hour * * $weekday',
    ScheduleKind.cron => cron.trim(),
    _ => null,
  };

  /// What the editor can tell without the engine; the engine checks the rest.
  String? get problem {
    switch (kind) {
      case ScheduleKind.minutes:
      case ScheduleKind.hours:
        if (every < 1) {
          return 'The interval must be at least 1.';
        }
      case ScheduleKind.daily:
      case ScheduleKind.weekdays:
      case ScheduleKind.weekly:
        if (hour < 0 || hour > 23 || minute < 0 || minute > 59) {
          return 'Give a time between 00:00 and 23:59.';
        }
      case ScheduleKind.cron:
        if (cron.trim().isEmpty) {
          return 'Enter a cron expression.';
        }
      case ScheduleKind.once:
        if (once == null) {
          return 'Enter when to run (yyyy-mm-dd hh:mm).';
        }
      case ScheduleKind.window:
        if (windowMinutes < 1) {
          return 'The window must be at least 1 minute.';
        }
        if (windowStart == null) {
          return 'Enter when the first window starts.';
        }
      case ScheduleKind.appStart:
        break;
      case ScheduleKind.pipelineFinished:
        if (upstreamPipelineId == null || upstreamPipelineId!.isEmpty) {
          return 'Choose the pipeline to wait for.';
        }
      case ScheduleKind.fileArrival:
        if (folder.trim().isEmpty) {
          return 'Choose the folder to watch.';
        }
        if (pattern.trim().isEmpty) {
          return 'Give a file name pattern, such as *.csv.';
        }
        if (stableSecs < 0 || stableSecs > 86400) {
          return 'Wait between 0 and 86400 seconds for a file to settle.';
        }
      case ScheduleKind.qualityResult:
        break;
      case ScheduleKind.sqlCondition:
        if (conditionConnectionId.isEmpty) {
          return 'Choose the connection to check.';
        }
        if (conditionSql.trim().isEmpty) {
          return 'Write the query to check.';
        }
        if (utf8.encode(conditionSql).length > 16 * 1024) {
          return 'The query of a condition is at most 16 KiB.';
        }
        if (conditionEveryMinutes < 1 || conditionEveryMinutes > 1440) {
          return 'Check the condition every 1 to 1440 minutes.';
        }
      case ScheduleKind.login:
      case ScheduleKind.resume:
        break;
      case ScheduleKind.customEvent:
        if (!eventNamePattern.hasMatch(eventName.trim())) {
          return 'Name the event with 1 to 64 letters, digits, _, . or -, starting with a letter or digit.';
        }
    }
    if (missed == MissedPolicy.runAll && (catchUpMax < 1 || catchUpMax > 1000)) {
      return 'Catch up between 1 and 1000 runs.';
    }
    if (activeFrom != null && activeUntil != null && !activeUntil!.isAfter(activeFrom!)) {
      return 'The end of the active period must be after its start.';
    }
    if (!isEvent) {
      if (maintenance.length > 16) {
        return 'A trigger has at most 16 maintenance windows.';
      }
      for (final w in maintenance) {
        final p = w.problem;
        if (p != null) {
          return p;
        }
      }
    }
    return null;
  }

  String toJson({DateTime? now}) {
    String utc(DateTime t) => t.toUtc().toIso8601String();
    final clock = now ?? DateTime.now();
    final Map<String, Object?> schedule = switch (kind) {
      ScheduleKind.minutes || ScheduleKind.hours => <String, Object?>{
        'type': 'interval',
        'every_secs': every * (kind == ScheduleKind.hours ? 3600 : 60),
        // Count from the whole minute the trigger was made, unless kept.
        'anchor': utc(anchor ?? DateTime(clock.year, clock.month, clock.day, clock.hour, clock.minute)),
      },
      ScheduleKind.once => <String, Object?>{'type': 'one_time', 'at': utc(once!)},
      ScheduleKind.window => <String, Object?>{
        'type': 'tumbling_window',
        'size_secs': windowMinutes * 60,
        'start': utc(windowStart!),
        'delay_secs': windowDelayMinutes * 60,
      },
      ScheduleKind.appStart => <String, Object?>{'type': 'app_start'},
      ScheduleKind.pipelineFinished => <String, Object?>{
        'type': 'pipeline_finished',
        'pipeline_id': upstreamPipelineId ?? '',
        'on': upstreamOn.name,
        'include_manual': includeManual,
      },
      ScheduleKind.fileArrival => <String, Object?>{
        'type': 'file_arrival',
        'folder': folder.trim(),
        'pattern': pattern.trim(),
        'stable_secs': stableSecs,
        'recursive': recursive,
      },
      ScheduleKind.qualityResult => <String, Object?>{'type': 'quality_result', 'asset': qualityAsset, 'on': qualityOn.name},
      ScheduleKind.sqlCondition => <String, Object?>{
        'type': 'sql_condition',
        'connection_id': conditionConnectionId,
        if (conditionDatabase.trim().isNotEmpty) 'database': conditionDatabase.trim(),
        'sql': conditionSql.trim(),
        'every_secs': conditionEveryMinutes * 60,
        'on': conditionOn == SqlConditionOn.changes ? 'changes' : 'becomes_true',
      },
      ScheduleKind.customEvent => <String, Object?>{'type': 'custom_event', 'name': eventName.trim()},
      ScheduleKind.login => <String, Object?>{'type': 'login', 'remote': loginRemote},
      ScheduleKind.resume => <String, Object?>{'type': 'resume'},
      _ => <String, Object?>{'type': 'cron', 'expression': cronExpression, 'timezone': timezone},
    };
    return jsonEncode(<String, Object?>{
      'schedule': schedule,
      'missed': switch (missed) {
        MissedPolicy.skip => <String, Object?>{'policy': 'skip'},
        MissedPolicy.runLatest => <String, Object?>{'policy': 'run_latest'},
        MissedPolicy.runAll => <String, Object?>{'policy': 'run_all', 'max': catchUpMax},
      },
      'grace_secs': graceSecs,
      'active_from': activeFrom == null ? null : utc(activeFrom!),
      'active_until': activeUntil == null ? null : utc(activeUntil!),
      'backfill_from': backfillFrom == null ? null : utc(backfillFrom!),
      if (!isEvent && maintenance.isNotEmpty) 'maintenance': <Map<String, Object?>>[for (final w in maintenance) w.toJson()],
    });
  }
}

String _plural(int n, String unit) => n == 1 ? 'every $unit' : 'every $n ${unit}s';

String _local(DateTime t) {
  final l = t.toLocal();
  return '${l.year}-${_two(l.month)}-${_two(l.day)} ${_two(l.hour)}:${_two(l.minute)}';
}

/// A short description of a stored definition ("Daily at 09:00, Europe/Berlin").
/// [pipelineName] names the pipeline an upstream trigger waits for, and
/// [tableName] the table a data-quality trigger watches, and
/// [connectionName] the connection a SQL condition is checked on.
String describeSchedule(
  String definitionJson, {
  String Function(String id)? pipelineName,
  String Function(String key)? tableName,
  String Function(String id)? connectionName,
}) {
  final ScheduleDraft d;
  try {
    d = ScheduleDraft.fromJson(definitionJson);
  } on Object {
    return 'Schedule not readable';
  }
  final at = '${_two(d.hour)}:${_two(d.minute)}';
  final text = switch (d.kind) {
    ScheduleKind.minutes => _plural(d.every, 'minute'),
    ScheduleKind.hours => _plural(d.every, 'hour'),
    ScheduleKind.daily => 'daily at $at, ${d.timezone}',
    ScheduleKind.weekdays => 'weekdays at $at, ${d.timezone}',
    ScheduleKind.weekly => '${weekdayNames[d.weekday]}s at $at, ${d.timezone}',
    ScheduleKind.cron => 'cron "${d.cron}", ${d.timezone}',
    ScheduleKind.once => d.once == null ? 'once' : 'once at ${_local(d.once!)}',
    ScheduleKind.window => 'windows of ${d.windowMinutes} min${d.windowDelayMinutes > 0 ? ', ${d.windowDelayMinutes} min after each' : ''}',
    ScheduleKind.appStart => 'when the app starts',
    ScheduleKind.pipelineFinished => _describeUpstream(d, pipelineName),
    ScheduleKind.fileArrival => 'when ${d.pattern} arrives in ${d.folder}${d.recursive ? ' or its subfolders' : ''}',
    ScheduleKind.qualityResult =>
      'when data-quality rules ${d.qualityOn == QualityOn.failed ? 'fail' : 'fail or warn'}'
          '${d.qualityAsset.isEmpty ? '' : ' on ${tableName?.call(d.qualityAsset) ?? d.qualityAsset}'}',
    ScheduleKind.sqlCondition =>
      'when a query on ${connectionName?.call(d.conditionConnectionId) ?? d.conditionConnectionId} '
          '${d.conditionOn == SqlConditionOn.changes ? 'changes its value' : 'becomes true'}, '
          '${_plural(d.conditionEveryMinutes, 'minute').replaceFirst('every', 'checked every')}',
    ScheduleKind.customEvent => 'when the event "${d.eventName}" is raised',
    ScheduleKind.login => d.loginRemote ? 'when you log in, remote sessions included' : 'when you log in',
    ScheduleKind.resume => 'when the computer wakes from sleep',
  };
  return text[0].toUpperCase() + text.substring(1);
}

String _describeUpstream(ScheduleDraft d, String Function(String id)? pipelineName) {
  final id = d.upstreamPipelineId ?? '';
  final name = pipelineName?.call(id) ?? id;
  final how = switch (d.upstreamOn) {
    UpstreamOn.succeeded => 'succeeds',
    UpstreamOn.failed => 'fails',
    UpstreamOn.completed => 'finishes',
  };
  return 'when "$name" $how';
}

/// Parse `yyyy-mm-dd hh:mm` (or `yyyy-mm-dd`) as local time.
DateTime? parseLocal(String text) {
  final t = text.trim();
  if (t.isEmpty) {
    return null;
  }
  final m = RegExp(r'^(\d{4})-(\d{1,2})-(\d{1,2})(?:[ T](\d{1,2}):(\d{2}))?$').firstMatch(t);
  if (m == null) {
    return null;
  }
  if (int.parse(m.group(4) ?? '0') > 23 || int.parse(m.group(5) ?? '0') > 59) {
    return null;
  }
  final v = DateTime(
    int.parse(m.group(1)!),
    int.parse(m.group(2)!),
    int.parse(m.group(3)!),
    int.parse(m.group(4) ?? '0'),
    int.parse(m.group(5) ?? '0'),
  );
  // DateTime normalises 2026-02-31 to March; refuse it instead.
  if (v.month != int.parse(m.group(2)!) || v.day != int.parse(m.group(3)!)) {
    return null;
  }
  return v;
}

/// A local `yyyy-mm-dd hh:mm`, for editing.
String formatLocal(DateTime? t) => t == null ? '' : _local(t);
