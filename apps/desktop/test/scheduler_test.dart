import 'dart:async';

import 'dart:convert';
import 'dart:ui' show AppExitResponse;

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/app/shutdown.dart';
import 'package:handu_forge/src/engine/engine.dart' show CalendarEntryDto, RunReviewItemDto;
import 'package:handu_forge/src/pipelines/pipeline_doc.dart' show qualityTableLabel;
import 'package:handu_forge/src/scheduler/schedule_draft.dart';
import 'package:handu_forge/src/scheduler/scheduler_page.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'background_runtime_test.dart' show profile;
import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;
import 'quality_test.dart' show rule;

ValueKey<String> key(String k) => ValueKey<String>(k);

/// An engine with a project pipeline "Nightly load" (id p1).
FakeEngine withPipeline() {
  final e = FakeEngine();
  e.pipelineFiles['p1'] = jsonEncode(<String, Object?>{
    'format_version': 1,
    'id': 'p1',
    'name': 'Nightly load',
    'activities': <Object?>[
      <String, Object?>{'id': 'load', 'name': 'Load', 'type': 'sql', 'sql': 'SELECT 1'},
    ],
  });
  return e;
}

Future<AppScope> pumpSchedules(WidgetTester tester, FakeEngine engine, {bool project = true}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.scheduler);
  await settle(tester);
  return scope;
}

/// Leave the page so its refresh timer stops before the test ends.
Future<void> leave(WidgetTester tester, AppScope scope) async {
  scope.app.setWorkspace(Workspace.home);
  await settle(tester);
}

String badge(WidgetTester tester, String k) => tester.widget<StatusBadge>(find.byKey(key(k))).label;

bool enabled(WidgetTester tester, String k) => tester.widget<ToolbarIconButton>(find.byKey(key(k))).onPressed != null;

Future<void> enter(WidgetTester tester, String k, String text) async {
  await tester.enterText(find.byKey(key(k)), text);
  await settle(tester);
}

Future<void> choose<T>(WidgetTester tester, String k, String label) async {
  await tester.tap(find.byKey(key(k)));
  await settle(tester);
  await tester.tap(find.text(label).last);
  await settle(tester);
}

/// Create "Morning load" running on weekdays at 07:30.
Future<void> createWeekdayTrigger(WidgetTester tester) async {
  await tester.tap(find.byKey(key('sch-new')).first);
  await settle(tester);
  await enter(tester, 'sch-name', 'Morning load');
  await choose<ScheduleKind>(tester, 'sch-kind', 'Weekdays');
  await enter(tester, 'sch-time', '07:30');
  await tester.tap(find.byKey(key('sch-save')));
  await settle(tester);
}

void main() {
  group('schedule drafts', () {
    test('every kind round-trips through the engine JSON', () {
      for (final d in <ScheduleDraft>[
        ScheduleDraft(kind: ScheduleKind.minutes, every: 15, anchor: DateTime.utc(2026, 1, 1)),
        ScheduleDraft(kind: ScheduleKind.hours, every: 6, anchor: DateTime.utc(2026, 1, 1)),
        ScheduleDraft(kind: ScheduleKind.daily, hour: 9, minute: 5, timezone: 'Europe/Berlin'),
        ScheduleDraft(kind: ScheduleKind.weekdays, hour: 7, minute: 30),
        ScheduleDraft(kind: ScheduleKind.weekly, weekday: 5, hour: 18, minute: 0, timezone: 'America/New_York'),
        ScheduleDraft(kind: ScheduleKind.cron, cron: '*/10 8-18 * * 1-5'),
        ScheduleDraft(kind: ScheduleKind.once, once: DateTime.utc(2027, 1, 2, 3, 4)),
        ScheduleDraft(kind: ScheduleKind.window, windowMinutes: 60, windowStart: DateTime.utc(2026, 12, 1), windowDelayMinutes: 5),
      ]) {
        d
          ..missed = MissedPolicy.runAll
          ..catchUpMax = 7
          ..activeUntil = DateTime.utc(2027, 6, 1);
        final json = d.toJson();
        final back = ScheduleDraft.fromJson(json);
        expect(back.kind, d.kind, reason: json);
        expect(back.toJson(), json);
        expect(back.missed, MissedPolicy.runAll);
        expect(back.catchUpMax, 7);
        expect(back.activeUntil, DateTime.utc(2027, 6, 1));
      }
      final weekly = jsonDecode(ScheduleDraft(kind: ScheduleKind.weekly, weekday: 5, hour: 18, minute: 0).toJson()) as Map<String, Object?>;
      expect((weekly['schedule']! as Map<String, Object?>)['expression'], '0 18 * * 5');
    });

    test('event kinds round-trip, describe themselves and say what is missing', () {
      for (final d in <ScheduleDraft>[
        ScheduleDraft(kind: ScheduleKind.appStart),
        ScheduleDraft(kind: ScheduleKind.pipelineFinished, upstreamPipelineId: 'p2', upstreamOn: UpstreamOn.failed, includeManual: true),
        ScheduleDraft(kind: ScheduleKind.fileArrival, folder: '/data/in', pattern: '*.csv; *.txt', stableSecs: 30, recursive: true),
        ScheduleDraft(kind: ScheduleKind.qualityResult),
        ScheduleDraft(kind: ScheduleKind.qualityResult, qualityAsset: 'warehouse:sales/main/orders', qualityOn: QualityOn.warning),
        ScheduleDraft(
          kind: ScheduleKind.sqlCondition,
          conditionConnectionId: 'c1',
          conditionDatabase: 'shop',
          conditionSql: 'SELECT count(*) > 0 FROM orders',
          conditionEveryMinutes: 10,
          conditionOn: SqlConditionOn.changes,
        ),
        ScheduleDraft(kind: ScheduleKind.login, loginRemote: true),
        ScheduleDraft(kind: ScheduleKind.resume),
      ]) {
        final json = d.toJson();
        final back = ScheduleDraft.fromJson(json);
        expect(back.kind, d.kind, reason: json);
        expect(back.isEvent, isTrue);
        expect(back.toJson(), json);
      }
      final file =
          jsonDecode(ScheduleDraft(kind: ScheduleKind.fileArrival, folder: ' /in ', pattern: '*.csv').toJson()) as Map<String, Object?>;
      expect(file['schedule'], <String, Object?>{
        'type': 'file_arrival',
        'folder': '/in',
        'pattern': '*.csv',
        'stable_secs': 10,
        'recursive': false,
      });
      expect(ScheduleDraft(kind: ScheduleKind.daily).isEvent, isFalse);
      expect((jsonDecode(ScheduleDraft(kind: ScheduleKind.qualityResult).toJson()) as Map<String, Object?>)['schedule'], <String, Object?>{
        'type': 'quality_result',
        'asset': '',
        'on': 'failed',
      });
      // A definition written without the defaults reads as any table, failures only.
      final bare = ScheduleDraft.fromJson('{"schedule":{"type":"quality_result"}}');
      expect((bare.kind, bare.qualityAsset, bare.qualityOn), (ScheduleKind.qualityResult, '', QualityOn.failed));

      String describe(ScheduleDraft d) => describeSchedule(d.toJson(), pipelineName: (String id) => id == 'p2' ? 'Extract' : id);
      expect(describe(ScheduleDraft(kind: ScheduleKind.appStart)), 'When the app starts');
      expect(describe(ScheduleDraft(kind: ScheduleKind.pipelineFinished, upstreamPipelineId: 'p2')), 'When "Extract" succeeds');
      expect(
        describe(ScheduleDraft(kind: ScheduleKind.pipelineFinished, upstreamPipelineId: 'p9', upstreamOn: UpstreamOn.completed)),
        'When "p9" finishes',
      );
      expect(
        describe(ScheduleDraft(kind: ScheduleKind.fileArrival, folder: '/in', pattern: '*.csv', recursive: true)),
        'When *.csv arrives in /in or its subfolders',
      );
      expect(describe(ScheduleDraft(kind: ScheduleKind.qualityResult)), 'When data-quality rules fail');
      expect(
        describeSchedule(
          ScheduleDraft(
            kind: ScheduleKind.qualityResult,
            qualityAsset: 'warehouse:sales/main/orders',
            qualityOn: QualityOn.warning,
          ).toJson(),
          tableName: qualityTableLabel,
        ),
        'When data-quality rules fail or warn on orders · warehouse sales',
      );
      expect(ScheduleDraft(kind: ScheduleKind.qualityResult).problem, isNull);

      expect(ScheduleDraft(kind: ScheduleKind.appStart).problem, isNull);
      expect(ScheduleDraft(kind: ScheduleKind.pipelineFinished).problem, contains('pipeline to wait for'));
      expect(ScheduleDraft(kind: ScheduleKind.fileArrival).problem, contains('folder'));
      expect(ScheduleDraft(kind: ScheduleKind.fileArrival, folder: '/in', pattern: ' ').problem, contains('pattern'));
      expect(ScheduleDraft(kind: ScheduleKind.fileArrival, folder: '/in', stableSecs: 90000).problem, contains('86400'));
    });

    test('descriptions, local times and problems', () {
      String describe(ScheduleDraft d) => describeSchedule(d.toJson());
      expect(describe(ScheduleDraft(kind: ScheduleKind.minutes, every: 1)), 'Every minute');
      expect(describe(ScheduleDraft(kind: ScheduleKind.hours, every: 6)), 'Every 6 hours');
      expect(
        describe(ScheduleDraft(kind: ScheduleKind.daily, hour: 9, minute: 5, timezone: 'Europe/Berlin')),
        'Daily at 09:05, Europe/Berlin',
      );
      expect(describe(ScheduleDraft(kind: ScheduleKind.weekly, weekday: 1, hour: 6, minute: 0)), 'Mondays at 06:00, UTC');
      expect(describe(ScheduleDraft(kind: ScheduleKind.cron, cron: '0 */2 * * *')), 'Cron "0 */2 * * *", UTC');
      expect(describeSchedule('not json'), 'Schedule not readable');

      expect(parseLocal('2026-03-29 02:30'), DateTime(2026, 3, 29, 2, 30));
      expect(parseLocal('2026-03-29'), DateTime(2026, 3, 29));
      expect(parseLocal('2026-02-31 10:00'), isNull);
      expect(parseLocal('2026-02-01 24:00'), isNull);
      expect(parseLocal('tomorrow'), isNull);

      expect(ScheduleDraft(kind: ScheduleKind.daily, hour: 24).problem, contains('00:00'));
      expect(ScheduleDraft(kind: ScheduleKind.once).problem, contains('when to run'));
      expect(ScheduleDraft(kind: ScheduleKind.cron, cron: ' ').problem, contains('cron'));
      expect(ScheduleDraft(activeFrom: DateTime(2026, 2), activeUntil: DateTime(2026, 1)).problem, contains('after its start'));
      expect(ScheduleDraft(missed: MissedPolicy.runAll, catchUpMax: 0).problem, contains('Catch up'));
      expect(ScheduleDraft().problem, isNull);
    });
  });

  testWidgets('the app starts the scheduler, Ctrl+0 opens Schedules, and exit stops it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpSchedules(tester, engine, project: false);
    expect(engine.calls, contains('schedulerStart'));
    expect(badge(tester, 'sch-mode'), 'Running');
    expect(find.text('No schedules yet'), findsOneWidget);
    expect(find.textContaining('Open a project and make a pipeline'), findsOneWidget);
    expect(find.byKey(key('sch-new')), findsNothing);

    scope.app.setWorkspace(Workspace.home);
    await settle(tester);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit0);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
    await settle(tester);
    expect(scope.app.workspace, Workspace.scheduler);

    // Stop and start from the banner.
    await tester.tap(find.byKey(key('sch-stop')));
    await settle(tester);
    expect(badge(tester, 'sch-mode'), 'Stopped');
    await tester.tap(find.byKey(key('sch-start')));
    await settle(tester);
    expect(badge(tester, 'sch-mode'), 'Running');

    await leave(tester, scope);
    // Closing the window stops the scheduler, so the next launch leads at once.
    // The exit handler stops animations and waits for the last frame, as a
    // real window draws it.
    AppExitResponse? response;
    unawaited(tester.binding.handleRequestAppExit().then((AppExitResponse r) => response = r));
    for (var i = 0; i < 40 && response == null; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(response, AppExitResponse.exit);
    expect(engine.schedulerRunning, isFalse);
    await scope.scheduler.start();
    expect(engine.schedulerRunning, isTrue);
    await prepareForExit(scope);
    expect(engine.calls.last == 'schedulerStop' || engine.calls.contains('schedulerStop'), isTrue);
    expect(engine.schedulerRunning, isFalse);
  });

  testWidgets('a scheduler that cannot start says why and the app still works', (WidgetTester tester) async {
    final engine = FakeEngine()..schedulerStartError = 'runtime.sqlite is read-only';
    final scope = await pumpSchedules(tester, engine, project: false);
    expect(find.textContaining('The scheduler could not start: runtime.sqlite is read-only'), findsOneWidget);
    expect(badge(tester, 'sch-mode'), 'Stopped');
    await leave(tester, scope);
    expect(find.byType(Shell), findsOneWidget);
  });

  testWidgets('a project without pipelines points to Pipelines', (WidgetTester tester) async {
    final scope = await pumpSchedules(tester, FakeEngine());
    expect(find.textContaining('This project has no pipelines yet'), findsOneWidget);
    await leave(tester, scope);
  });

  testWidgets('creating a trigger previews its runs and pins the pipeline', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    // The pipeline is chosen, the zone is the computer's, and runs are previewed.
    expect(find.text('Nightly load'), findsOneWidget);
    expect(tester.widget<TextField>(find.byKey(key('sch-tz'))).controller!.text, 'Europe/Berlin');
    await settle(tester);
    expect(find.byKey(key('sch-preview-0')), findsOneWidget);

    // A wrong time is caught before anything is sent.
    await enter(tester, 'sch-time', '7.30');
    expect(find.text('Enter the time as hh:mm.'), findsOneWidget);
    expect(find.byKey(key('sch-preview-0')), findsNothing);
    // An invalid cron expression is refused by the engine, with its reason.
    await choose<ScheduleKind>(tester, 'sch-kind', 'Cron expression');
    await enter(tester, 'sch-cron', '0 9 * *');
    expect(find.textContaining('cron expression "0 9 * *" is not valid'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('schedulerSaveTrigger')), isEmpty);
    await tester.tap(find.text('Cancel'));
    await settle(tester);

    await createWeekdayTrigger(tester);
    expect(engine.calls, contains('schedulerSaveTrigger:t1:Morning load:p1:1:true'));
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{'type': 'cron', 'expression': '30 7 * * 1-5', 'timezone': 'Europe/Berlin'});
    expect((def['missed']! as Map<String, Object?>)['policy'], 'run_latest');
    expect(find.byKey(key('sch-item-Morning load')), findsOneWidget);
    expect(find.text('Weekdays at 07:30, Europe/Berlin'), findsOneWidget);
    expect(find.text('Nightly load · version 1'), findsOneWidget);
    expect(find.byKey(key('sch-history-empty')), findsOneWidget);
    expect(scope.app.notifications.records.any((r) => r.notice.message.contains('Trigger "Morning load" created')), isTrue);
    await leave(tester, scope);
  });

  testWidgets('maintenance windows are added, previewed, saved and kept for timed triggers only', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Morning load');
    expect(find.text('None: runs start whenever they are due.'), findsOneWidget);

    // A window with the same start and end is refused in its own dialog.
    await tester.tap(find.byKey(key('sch-window-add')));
    await settle(tester);
    await enter(tester, 'win-start', '07:00');
    await enter(tester, 'win-end', '07:00');
    await tester.tap(find.byKey(key('win-save')));
    await settle(tester);
    expect(find.text('A maintenance window needs different start and end times.'), findsOneWidget);

    await enter(tester, 'win-name', 'Backups');
    await enter(tester, 'win-end', '09:00');
    await choose<String>(tester, 'win-zone', 'UTC');
    await tester.tap(find.byKey(key('win-day-sat')));
    await tester.tap(find.byKey(key('win-day-sun')));
    await tester.tap(find.byKey(key('win-skip')));
    await settle(tester);
    await tester.tap(find.byKey(key('win-save')));
    await settle(tester);
    expect(find.text('Backups: Sat, Sun 07:00–09:00, UTC; runs skipped'), findsOneWidget);
    await settle(tester);
    expect(find.textContaining('skipped: due in the maintenance window "Backups"'), findsWidgets);

    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['maintenance'], <Object?>[
      <String, Object?>{
        'name': 'Backups',
        'days': <Object?>['sat', 'sun'],
        'start': '07:00',
        'end': '09:00',
        'time_zone': 'UTC',
        'action': 'skip',
      },
    ]);

    // Reopened, the window is there; an event trigger does not keep it.
    final draft = ScheduleDraft.fromJson(engine.triggerRows['t1']!['definition']! as String);
    expect(draft.maintenance.single.describe(), 'Backups: Sat, Sun 07:00–09:00, UTC; runs skipped');
    draft.kind = ScheduleKind.appStart;
    expect((jsonDecode(draft.toJson()) as Map<String, Object?>).containsKey('maintenance'), isFalse);
    final overnight = MaintenanceDraft(start: '22:00', end: '02:00');
    expect(overnight.describe(), 'Every day 22:00–02:00 (next day), UTC; runs held until it ends');
    expect(overnight.toJson(), <String, Object?>{'start': '22:00', 'end': '02:00', 'time_zone': 'UTC'});
    expect(MaintenanceDraft(start: '7:00', end: '09:00').problem, "Enter the window's start and end as hh:mm.");
    await leave(tester, scope);
  });

  testWidgets('the calendar lists the week\'s runs by day and opens a trigger', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);
    final local = DateTime(2027, 1, 4, 7, 30);
    final later = DateTime(2027, 1, 5, 7, 30);
    engine.calendarEntries = <CalendarEntryDto>[
      CalendarEntryDto(triggerId: 't1', triggerName: 'Morning load', at: local.toUtc().toIso8601String()),
      CalendarEntryDto(
        triggerId: 't1',
        triggerName: 'Morning load',
        at: later.toUtc().toIso8601String(),
        maintenance: 'skipped: due in the maintenance window "Backups"',
      ),
    ];
    await tester.tap(find.byKey(key('sch-calendar')));
    await settle(tester);
    expect(engine.calls, contains('schedulerCalendar:7'));
    expect(find.byKey(key('sch-calendar-day-2027-01-04')), findsOneWidget);
    expect(find.text('Mon 4 Jan · 1 run'), findsOneWidget);
    expect(find.text('Tue 5 Jan · 1 run'), findsOneWidget);
    expect(find.text('07:30'), findsNWidgets(2));
    expect(find.text('skipped: due in the maintenance window "Backups"'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-calendar-t1-${local.toUtc().toIso8601String()}')));
    await settle(tester);
    expect(find.text('Next 7 days'), findsNothing);
    expect(scope.scheduler.selected, 't1');

    // Nothing due, and a calendar that cannot be read, say so.
    engine.calendarEntries = <CalendarEntryDto>[];
    await tester.tap(find.byKey(key('sch-calendar')));
    await settle(tester);
    expect(find.byKey(key('sch-calendar-empty')), findsOneWidget);
    await tester.tap(find.text('Close'));
    await settle(tester);
    engine.calendarEntries = null;
    await tester.tap(find.byKey(key('sch-calendar')));
    await settle(tester);
    expect(find.text('The calendar could not be read: the scheduler is not running'), findsOneWidget);
    await tester.tap(find.text('Close'));
    await settle(tester);
    await leave(tester, scope);
  });

  testWidgets('a file-arrival trigger watches a chosen folder and says when it cannot', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    (scope.dialogs as QueueDialogs).folders.add('/data/inbox');
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Inbox');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When a file arrives');
    // No times to preview and no missed-run policy: it explains what starts it.
    expect(find.byKey(key('sch-missed')), findsNothing);
    expect(find.text('Choose the folder to watch.'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-browse')));
    await settle(tester);
    expect(tester.widget<TextField>(find.byKey(key('sch-folder'))).controller!.text, '/data/inbox');
    await enter(tester, 'sch-pattern', '*.csv; *.parquet');
    await enter(tester, 'sch-settle', '30');
    await tester.tap(find.byKey(key('sch-recursive')));
    await settle(tester);
    expect(find.byKey(key('sch-event-note')), findsOneWidget);
    expect(find.textContaining('when it has not changed for 30 seconds'), findsOneWidget);
    expect(find.byKey(key('sch-preview-none')), findsNothing);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{
      'type': 'file_arrival',
      'folder': '/data/inbox',
      'pattern': '*.csv; *.parquet',
      'stable_secs': 30,
      'recursive': true,
    });
    const described = 'When *.csv; *.parquet arrives in /data/inbox or its subfolders';
    expect(find.text(described), findsNWidgets(2), reason: 'in the list and the facts');
    expect(find.text('Next run'), findsNothing);
    expect(find.text('30 seconds'), findsOneWidget);

    // A folder it cannot watch is shown in the list and the detail.
    engine.triggerProblems['t1'] = 'the folder does not exist yet';
    await scope.scheduler.refresh();
    await settle(tester);
    expect(find.byKey(key('sch-watch-problem')), findsOneWidget);
    expect(find.text('the folder does not exist yet'), findsOneWidget);

    // A relative folder is refused by the engine, with its reason.
    await tester.tap(find.byKey(key('sch-edit')));
    await settle(tester);
    await enter(tester, 'sch-folder', 'inbox');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(tester.widget<Text>(find.byKey(key('sch-save-error'))).data, contains('by its full path'));
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    await leave(tester, scope);
  });

  testWidgets('a data-quality trigger watches a table with rules and says when results cannot be read', (WidgetTester tester) async {
    const orders = 'warehouse:sales/main/orders';
    const customers = 'connection:Prod%2FEU/shop/public/customers';
    final engine = withPipeline();
    engine.qualityRuleMap['email'] = rule('email', orders, 'Every order has an email', 'not_null', column: 'email');
    engine.qualityRuleMap['ids'] = rule('ids', orders, 'Order ids are unique', 'unique');
    engine.qualityRuleMap['names'] = rule('names', customers, 'Customers have names', 'not_null', column: 'name');
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Fix orders');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When data-quality rules fail');
    expect(engine.calls, contains('qualityRules:*'));
    // An event: no times to preview and no missed-run policy.
    expect(find.byKey(key('sch-missed')), findsNothing);
    expect(find.byKey(key('sch-problem')), findsNothing);
    expect(find.textContaining('a rule of severity failure does not hold:'), findsOneWidget);
    expect(find.textContaining('are noted, not run, so a fix that does not work does not start itself again'), findsOneWidget);

    // The tables offered are those with rules, each named once.
    await tester.tap(find.byKey(key('sch-quality-asset')));
    await settle(tester);
    expect(find.text('Any table').hitTestable(), findsWidgets);
    expect(find.text('orders · warehouse sales').hitTestable(), findsOneWidget);
    expect(find.text('customers · Prod/EU').hitTestable(), findsOneWidget);
    await tester.tap(find.text('orders · warehouse sales').last);
    await settle(tester);
    await choose<QualityOn>(tester, 'sch-quality-on', 'A rule fails or warns');
    expect(find.textContaining('any rule about orders · warehouse sales does not hold, warnings included:'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{'type': 'quality_result', 'asset': orders, 'on': 'warning'});
    const described = 'When data-quality rules fail or warn on orders · warehouse sales';
    expect(find.text(described), findsNWidgets(2), reason: 'in the list and the facts');
    expect(find.text('Next run'), findsNothing);
    expect(find.text('checks from the Catalogue and from pipelines, not those of the runs it starts'), findsOneWidget);

    // Results it cannot read are shown in the list and the detail.
    engine.triggerProblems['t1'] = 'the project database cannot be opened';
    await scope.scheduler.refresh();
    await settle(tester);
    expect(
      tester.widget<Text>(find.descendant(of: find.byKey(key('sch-watch-problem')), matching: find.byType(Text))).data,
      'Data-quality results cannot be read: the project database cannot be opened. They are read again every few seconds.',
    );

    // Editing keeps the table even when no rule is about it any more.
    engine.qualityRuleMap.remove('email');
    engine.qualityRuleMap.remove('ids');
    await tester.tap(find.byKey(key('sch-edit')));
    await settle(tester);
    expect(find.byKey(key('sch-quality-gone')), findsOneWidget);
    expect(tester.widget<DropdownButtonFormField<String>>(find.byKey(key('sch-quality-asset'))).initialValue, orders);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    await leave(tester, scope);
  });

  test('a SQL condition stores its query, cadence and when it runs, and says what is missing', () {
    final d = ScheduleDraft(kind: ScheduleKind.sqlCondition, conditionConnectionId: 'c1', conditionSql: ' SELECT 1 ');
    expect(d.isEvent, isTrue);
    expect((jsonDecode(d.toJson()) as Map<String, Object?>)['schedule'], <String, Object?>{
      'type': 'sql_condition',
      'connection_id': 'c1',
      'sql': 'SELECT 1',
      'every_secs': 300,
      'on': 'becomes_true',
    });
    final back = ScheduleDraft.fromJson(d.toJson());
    expect((back.kind, back.conditionEveryMinutes, back.conditionOn), (ScheduleKind.sqlCondition, 5, SqlConditionOn.becomesTrue));
    expect(
      describeSchedule(d.toJson(), connectionName: (String id) => id == 'c1' ? 'Shop' : id),
      'When a query on Shop becomes true, checked every 5 minutes',
    );
    expect(ScheduleDraft(kind: ScheduleKind.sqlCondition).problem, contains('connection'));
    expect(ScheduleDraft(kind: ScheduleKind.sqlCondition, conditionConnectionId: 'c1').problem, contains('query'));
    expect(
      ScheduleDraft(
        kind: ScheduleKind.sqlCondition,
        conditionConnectionId: 'c1',
        conditionSql: 'SELECT 1',
        conditionEveryMinutes: 0,
      ).problem,
      contains('1 to 1440'),
    );
    expect(
      ScheduleDraft(kind: ScheduleKind.sqlCondition, conditionConnectionId: 'c1', conditionSql: 'x' * (16 * 1024 + 1)).problem,
      contains('16 KiB'),
    );
  });

  testWidgets('a SQL-condition trigger checks a query on a connection and the engine refuses writes', (WidgetTester tester) async {
    final engine = withPipeline();
    final shop = await engine.saveConnection(profile('Shop'));
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'New orders');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When a SQL condition holds');
    expect(find.byKey(key('sch-missed')), findsNothing);
    expect(find.byKey(key('sch-problem')), findsOneWidget, reason: 'no connection yet');
    await tester.tap(find.byKey(key('sch-cond-connection')));
    await settle(tester);
    await tester.tap(find.textContaining('Shop').last);
    await settle(tester);
    await enter(tester, 'sch-cond-sql', 'DELETE FROM orders');
    await enter(tester, 'sch-cond-every', '2');
    await choose<SqlConditionOn>(tester, 'sch-cond-on', 'Its value changes');
    expect(find.textContaining('Runs the query every 2 minutes'), findsOneWidget);
    expect(find.textContaining('A run starts each time that value changes'), findsOneWidget);
    expect(find.textContaining('only a fingerprint of the value is kept'), findsOneWidget);

    // A query that writes is refused when saved, with the engine's reason.
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(tester.widget<Text>(find.byKey(key('sch-save-error'))).data, contains("the condition's query is refused"));
    expect(engine.triggerRows, isEmpty);

    await enter(tester, 'sch-cond-sql', "SELECT count(*) FROM orders WHERE state = 'new'");
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{
      'type': 'sql_condition',
      'connection_id': shop.id,
      'sql': "SELECT count(*) FROM orders WHERE state = 'new'",
      'every_secs': 120,
      'on': 'changes',
    });
    expect(find.text('When a query on Shop changes its value, checked every 2 minutes'), findsNWidgets(2));
    expect(find.text('Next run'), findsNothing);
    expect(find.byKey(key('sch-fact-query')), findsOneWidget);

    // A connection that cannot be reached is shown with the reason.
    engine.triggerProblems['t1'] = 'connection Shop is not open';
    await scope.scheduler.refresh();
    await settle(tester);
    expect(
      tester.widget<Text>(find.descendant(of: find.byKey(key('sch-watch-problem')), matching: find.byType(Text))).data,
      'The condition cannot be checked: connection Shop is not open. It is checked again at its next time.',
    );
    await leave(tester, scope);
  });

  test('a custom-event trigger stores its name and refuses names the engine would', () {
    final d = ScheduleDraft(kind: ScheduleKind.customEvent, eventName: ' orders_ready ');
    expect(d.isEvent, isTrue);
    expect((jsonDecode(d.toJson()) as Map<String, Object?>)['schedule'], <String, Object?>{'type': 'custom_event', 'name': 'orders_ready'});
    expect(ScheduleDraft.fromJson(d.toJson()).eventName, 'orders_ready');
    expect(describeSchedule(d.toJson()), 'When the event "orders_ready" is raised');
    for (final bad in <String>['', 'two words', '-lead', 'a;b', 'x' * 65]) {
      expect(
        ScheduleDraft(kind: ScheduleKind.customEvent, eventName: bad).problem,
        contains('Name the event'),
        reason: bad,
      );
    }
    expect(ScheduleDraft(kind: ScheduleKind.customEvent, eventName: 'v2.load-done_1').problem, isNull);
  });

  testWidgets('a custom-event trigger waits for an event raised from the page or the command line', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Orders arrived');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When an event is raised');
    expect(find.byKey(key('sch-missed')), findsNothing);
    await enter(tester, 'sch-event-name', 'orders ready');
    expect(tester.widget<Text>(find.byKey(key('sch-problem'))).data, contains('Name the event'));
    await enter(tester, 'sch-event-name', 'orders_ready');
    expect(find.byKey(key('sch-problem')), findsNothing);
    expect(find.textContaining('`hds-runtime raise-event orders_ready`'), findsOneWidget);
    expect(find.textContaining('Nothing leaves this computer'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{'type': 'custom_event', 'name': 'orders_ready'});
    expect(find.text('When the event "orders_ready" is raised'), findsNWidgets(2));

    // Raising it from the page goes to the engine, with a notice.
    await tester.tap(find.byKey(key('sch-raise')));
    await settle(tester);
    expect(engine.raisedEvents, <String>['orders_ready']);
    expect(scope.app.notifications.records.first.notice.message, 'Event "orders_ready" raised');

    // A trigger that is off cannot raise it from its page.
    await tester.tap(find.byKey(key('sch-toggle')));
    await settle(tester);
    expect(tester.widget<ToolbarIconButton>(find.byKey(key('sch-raise'))).onPressed, isNull);
    await leave(tester, scope);
  });

  testWidgets('login and wake triggers save and say what they count', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Morning sync');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When you log in');
    expect(find.byKey(key('sch-missed')), findsNothing);
    expect(find.textContaining('(not logins over the network)'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-login-remote')));
    await settle(tester);
    expect(find.textContaining('logins over the network included'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect((jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>)['schedule'], <String, Object?>{
      'type': 'login',
      'remote': true,
    });
    expect(find.text('When you log in, remote sessions included'), findsNWidgets(2));
    engine.triggerProblems['t1'] = 'logins cannot be seen on this system yet';
    await scope.scheduler.refresh();
    await settle(tester);
    expect(
      tester.widget<Text>(find.descendant(of: find.byKey(key('sch-watch-problem')), matching: find.byType(Text))).data,
      'Logins cannot be seen: logins cannot be seen on this system yet. They are looked for again every few seconds.',
    );

    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'After sleep');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When the computer wakes');
    expect(find.textContaining('asleep for at least 90 seconds'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect((jsonDecode(engine.triggerRows['t2']!['definition']! as String) as Map<String, Object?>)['schedule'], <String, Object?>{
      'type': 'resume',
    });
    expect(find.text('When the computer wakes from sleep'), findsNWidgets(2));
    await leave(tester, scope);
  });

  testWidgets('a data-quality trigger without rules to list still saves for any table', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Any failure');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When data-quality rules fail');
    expect(find.byKey(key('sch-quality-none')), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{'type': 'quality_result', 'asset': '', 'on': 'failed'});
    expect(find.text('When data-quality rules fail'), findsNWidgets(2));
    await leave(tester, scope);
  });

  testWidgets('a trigger follows another pipeline, not itself', (WidgetTester tester) async {
    final engine = withPipeline();
    engine.pipelineFiles['p2'] = jsonEncode(<String, Object?>{
      'format_version': 1,
      'id': 'p2',
      'name': 'Publish report',
      'activities': <Object?>[
        <String, Object?>{'id': 'load', 'name': 'Load', 'type': 'sql', 'sql': 'SELECT 2'},
      ],
    });
    final scope = await pumpSchedules(tester, engine);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'After the load');
    await choose<ScheduleKind>(tester, 'sch-kind', 'When a pipeline finishes');
    expect(find.text('Choose the pipeline to wait for.'), findsOneWidget);
    // The trigger runs Nightly load (the first pipeline); waiting for it too is refused.
    await choose<String>(tester, 'sch-upstream', 'Nightly load');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(tester.widget<Text>(find.byKey(key('sch-save-error'))).data, contains('cannot be started by its own runs finishing'));
    // Run "Publish report" when Nightly load fails, counting runs started by hand.
    await choose<String>(tester, 'sch-pipeline', 'Publish report');
    await choose<UpstreamOn>(tester, 'sch-upstream-on', 'Fails');
    await tester.tap(find.byKey(key('sch-include-manual')));
    await settle(tester);
    expect(find.textContaining('fails or is interrupted. Runs you start yourself count too.'), findsOneWidget);
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(engine.calls, contains('schedulerSaveTrigger:t1:After the load:p2:1:true'));
    final def = jsonDecode(engine.triggerRows['t1']!['definition']! as String) as Map<String, Object?>;
    expect(def['schedule'], <String, Object?>{'type': 'pipeline_finished', 'pipeline_id': 'p1', 'on': 'failed', 'include_manual': true});
    expect(find.text('When "Nightly load" fails'), findsNWidgets(2));
    expect(find.text('all its runs'), findsOneWidget);
    await leave(tester, scope);
  });

  testWidgets('editing keeps the schedule and saving pins the edited pipeline', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);

    final doc = jsonDecode(engine.pipelineFiles['p1']!) as Map<String, Object?>;
    doc['description'] = 'changed';
    engine.pipelineFiles['p1'] = jsonEncode(doc);

    await tester.tap(find.byKey(key('sch-edit')));
    await settle(tester);
    expect(tester.widget<TextField>(find.byKey(key('sch-name'))).controller!.text, 'Morning load');
    expect(tester.widget<TextField>(find.byKey(key('sch-time'))).controller!.text, '07:30');
    await choose<MissedPolicy>(tester, 'sch-missed', 'Catch up, oldest first');
    await enter(tester, 'sch-catch-up', '5');
    await enter(tester, 'sch-concurrent', '2');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(engine.calls, contains('schedulerSaveTrigger:t1:Morning load:p1:2:true'));
    expect(find.text('Nightly load · version 2'), findsOneWidget);
    expect(find.text('run up to 5, oldest first'), findsOneWidget);
    await leave(tester, scope);
  });

  testWidgets('a schedule is saved only once what it would run unasked is approved', (WidgetTester tester) async {
    // Security scan F37 / C3: scheduled runs carry out the pinned pipeline
    // without asking, so saving the schedule asks first.
    final engine = withPipeline();
    final fp = 'a' * 64;
    engine.pipelineReviewItems['p1'] = <RunReviewItemDto>[
      RunReviewItemDto(
        pipelineId: 'p1',
        activityId: 'load',
        activityName: 'Load',
        target: 'Sales',
        message: 'changes the database (DELETE)',
        fingerprint: fp,
      ),
    ];
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);
    expect(find.text('Schedule these activities?'), findsOneWidget);
    expect(find.textContaining('Load (p1, Sales): changes the database (DELETE)'), findsOneWidget);
    // The approval dialog sits over the trigger editor; cancel it.
    await tester.tap(find.text('Cancel').last);
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('schedulerSaveTrigger')), isEmpty);
    expect(find.text('The schedule was not saved: what the pipeline does was not approved.'), findsOneWidget);

    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Approve and save'));
    await settle(tester);
    expect(engine.approvedActivities, <String>{fp});
    expect(
      engine.calls.indexOf('approvePipelineActivities:$fp'),
      lessThan(engine.calls.indexOf('schedulerSaveTrigger:t1:Morning load:p1:1:true')),
    );
    await leave(tester, scope);
  });

  testWidgets('a trigger pinned to a Git commit says which commit it runs', (WidgetTester tester) async {
    final engine = withPipeline();
    engine.gitCommitIds['v1.0'] = '0123456789abcdef0123456789abcdef01234567';
    final scope = await pumpSchedules(tester, engine);
    expect(find.byKey(key('sch-new')), findsWidgets);
    await tester.tap(find.byKey(key('sch-new')).first);
    await settle(tester);
    await enter(tester, 'sch-name', 'Release load');
    await choose<ScheduleKind>(tester, 'sch-kind', 'Weekdays');
    await enter(tester, 'sch-time', '07:30');

    // A commit the project does not have is refused, with the reason.
    await enter(tester, 'sch-commit', 'v9');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(tester.widget<Text>(find.byKey(key('sch-save-error'))).data, 'no commit v9 in this project');
    expect(engine.triggerRows, isEmpty);

    await enter(tester, 'sch-commit', 'v1.0');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(engine.triggerRows['t1']!['commit'], '0123456789abcdef0123456789abcdef01234567');
    expect(find.text('Git commit 0123456789ab'), findsOneWidget);

    // Editing shows the pinned commit; clearing it runs the working folder.
    await tester.tap(find.byKey(key('sch-edit')));
    await settle(tester);
    expect(tester.widget<TextField>(find.byKey(key('sch-commit'))).controller!.text, '0123456789abcdef0123456789abcdef01234567');
    await enter(tester, 'sch-commit', '');
    await tester.tap(find.byKey(key('sch-save')));
    await settle(tester);
    expect(engine.triggerRows['t1']!['commit'], '');
    expect(find.text('the project folder as it was when saved'), findsOneWidget);
    await leave(tester, scope);
  });

  testWidgets('run now, its history, turning off and removing', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);

    await tester.tap(find.byKey(key('sch-run-now')));
    await settle(tester);
    expect(engine.calls, contains('schedulerRunNow:t1'));
    final row = find.byKey(key('sch-history-0'));
    expect(find.descendant(of: row, matching: find.text('run now, by you')), findsOneWidget);
    expect(find.descendant(of: row, matching: find.text('succeeded')), findsOneWidget);
    expect(find.descendant(of: row, matching: find.textContaining('Run 1, ended')), findsOneWidget);

    engine.schedulerRunFailure = 'load: the table is missing';
    await tester.tap(find.byKey(key('sch-run-now')));
    await settle(tester);
    final failed = find.byKey(key('sch-history-0'));
    expect(find.descendant(of: failed, matching: find.text('failed')), findsOneWidget);
    expect(find.descendant(of: failed, matching: find.textContaining('the table is missing')), findsOneWidget);

    await tester.tap(find.byKey(key('sch-toggle')));
    await settle(tester);
    expect(engine.calls, contains('schedulerSetEnabled:t1:false'));
    expect(find.text('Off'), findsWidgets);

    await tester.tap(find.byKey(key('sch-delete')));
    await settle(tester);
    expect(find.textContaining('Its history and the pipeline are kept'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(engine.calls, contains('schedulerDeleteTrigger:t1'));
    expect(find.text('No schedules yet'), findsOneWidget);
    await leave(tester, scope);
  });

  testWidgets('a trigger from another project is shown but edited only there', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);
    expect(enabled(tester, 'sch-edit'), isTrue);
    await scope.app.createProject('/home/projects', 'Other');
    await settle(tester);
    expect(find.byKey(key('sch-item-Morning load')), findsOneWidget);
    expect(enabled(tester, 'sch-edit'), isFalse);
    expect(enabled(tester, 'sch-run-now'), isTrue, reason: 'it still runs its pinned version');
    await leave(tester, scope);
  });

  testWidgets('the page fits the smallest supported window', (WidgetTester tester) async {
    final engine = withPipeline();
    final scope = await pumpSchedules(tester, engine);
    await createWeekdayTrigger(tester);
    tester.view.physicalSize = const Size(1280, 720);
    await settle(tester);
    expect(tester.takeException(), isNull);
    expect(find.byType(SchedulerPage), findsOneWidget);
    await leave(tester, scope);
  });
}
