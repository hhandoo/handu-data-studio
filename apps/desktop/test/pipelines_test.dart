import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

Future<AppScope> pumpPipelines(WidgetTester tester, FakeEngine engine, {bool project = true, QueueDialogs? dialogs}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs ?? QueueDialogs()),
  );
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.pipelines);
  await tester.pumpAndSettle();
  return scope;
}

ValueKey<String> key(String k) => ValueKey<String>(k);

Future<void> addActivity(WidgetTester tester, String type) async {
  await tester.tap(find.byKey(key('add-activity')));
  await tester.pumpAndSettle();
  await tester.tap(find.byKey(key('add-$type')));
  await settle(tester);
}

Future<void> enter(WidgetTester tester, String field, String text) async {
  final f = find.descendant(of: find.byKey(key(field)), matching: find.byType(TextField));
  await tester.enterText(f, text);
  await tester.testTextInput.receiveAction(TextInputAction.done);
  await settle(tester);
}

Map<String, Object?> saved(FakeEngine engine, String id) => jsonDecode(engine.pipelineFiles[id]!) as Map<String, Object?>;

List<Map<String, Object?>> activities(FakeEngine engine, String id) =>
    (saved(engine, id)['activities']! as List<Object?>).cast<Map<String, Object?>>();

/// A pipeline with the given activities, opened.
Future<String> openPipeline(WidgetTester tester, AppScope scope, FakeEngine engine, List<Map<String, Object?>> acts) async {
  final json = jsonDecode(await engine.createPipeline('Nightly')) as Map<String, Object?>;
  json['activities'] = acts;
  final id = json['id']! as String;
  engine.pipelineFiles[id] = jsonEncode(json);
  await scope.pipelines.refresh();
  await scope.pipelines.open(id);
  await settle(tester);
  return id;
}

/// Let a run finish and the monitor read it.
Future<void> finishRun(WidgetTester tester) async {
  for (var i = 0; i < 6; i++) {
    await tester.pump(const Duration(milliseconds: 600));
  }
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('pipelines need a project', (WidgetTester tester) async {
    await pumpPipelines(tester, FakeEngine(), project: false);
    expect(find.text('Pipelines are kept in a project'), findsOneWidget);
    expect(find.text('New Project'), findsOneWidget);
  });

  testWidgets('a new pipeline takes activities, reports problems until they are fixed, saves and undoes', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    expect(find.text('No pipelines yet'), findsOneWidget);
    await tester.tap(find.byKey(key('new-pipeline')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(key('pipeline-name-field')), 'Nightly load');
    await tester.tap(find.text('Create'));
    await settle(tester);
    expect(engine.calls, contains('createPipeline:Nightly load'));
    expect(find.text('No activities yet'), findsOneWidget);
    // An empty pipeline cannot run.
    expect(tester.widget<FilledButton>(find.byKey(key('pipeline-run'))).onPressed, isNull);

    await addActivity(tester, 'sql');
    expect(find.byKey(key('node-sql_1')), findsOneWidget);
    expect(find.text('1 problem'), findsOneWidget);
    expect(find.text('the SQL is empty'), findsOneWidget);
    expect(tester.widget<FilledButton>(find.byKey(key('pipeline-run'))).onPressed, isNull);

    await enter(tester, 'field-sql_1-sql', 'CREATE TABLE t AS SELECT 1 AS x');
    expect(find.byKey(key('pipeline-issues')), findsNothing);
    expect(tester.widget<FilledButton>(find.byKey(key('pipeline-run'))).onPressed, isNotNull);
    final id = scope.pipelines.pipeline!.id;
    expect(activities(engine, id).single['sql'], 'CREATE TABLE t AS SELECT 1 AS x');
    expect(find.text('Saved'), findsOneWidget);

    scope.pipelines.undo();
    await settle(tester);
    expect(activities(engine, id).single['sql'], '');
    expect(find.text('1 problem'), findsOneWidget);
    scope.pipelines.redo();
    await settle(tester);
    expect(activities(engine, id).single['sql'], 'CREATE TABLE t AS SELECT 1 AS x');

    // Back to the list, which shows the pipeline.
    await tester.tap(find.byTooltip('All pipelines'));
    await settle(tester);
    expect(find.text('Nightly load'), findsOneWidget);
    expect(find.textContaining('1 activity · '), findsOneWidget);
  });

  testWidgets('dependencies are added, given conditions and removed with the activity', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'sql');
    await enter(tester, 'field-sql_1-sql', 'SELECT 1');
    await addActivity(tester, 'wait');
    expect(scope.pipelines.selected, 'wait_1');
    expect(find.text('Nothing: it starts when the run starts.'), findsOneWidget);

    await tester.tap(find.byKey(key('add-dependency-wait_1')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(key('depend-on-sql_1')));
    await settle(tester);
    expect(activities(engine, id)[1]['depends_on'], <Object?>[
      <String, Object?>{'activity': 'sql_1', 'condition': 'succeeded'},
    ]);

    await tester.tap(find.byKey(key('dep-condition-wait_1-sql_1')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('on failure').last);
    await settle(tester);
    expect(activities(engine, id)[1]['depends_on'], <Object?>[
      <String, Object?>{'activity': 'sql_1', 'condition': 'failed'},
    ]);

    // Removing the first activity drops the dependency on it.
    scope.pipelines.select('sql_1');
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(key('remove-activity')));
    await settle(tester);
    expect(activities(engine, id).map((Map<String, Object?> a) => a['id']), <Object?>['wait_1']);
    expect(activities(engine, id).single.containsKey('depends_on'), isFalse);
    expect(scope.pipelines.selected, isNull);
  });

  testWidgets('dragging a box moves it as one undo step', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'w', 'name': 'Pause', 'type': 'wait', 'seconds': 1},
    ]);
    final before = scope.pipelines.pipeline!.positionOf('w');
    await tester.drag(find.byKey(key('node-w')), const Offset(120, 60));
    await settle(tester);
    final after = scope.pipelines.pipeline!.positionOf('w');
    expect(after.dx, greaterThan(before.dx + 60));
    expect(after.dy, greaterThan(before.dy + 20));
    expect((saved(engine, id)['layout']! as Map<String, Object?>)['w'], isNotNull);
    scope.pipelines.undo();
    await settle(tester);
    expect(scope.pipelines.pipeline!.positionOf('w'), before);
    expect(scope.pipelines.canUndo, isFalse);
  });

  testWidgets('a run is followed to its end, failures show on the boxes, and a failed run resumes', (WidgetTester tester) async {
    final engine = FakeEngine()..pipelineFailures['copy'] = 'the file exists';
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'load', 'name': 'Load', 'type': 'sql', 'connection_id': '', 'database': '', 'sql': 'SELECT 1'},
      <String, Object?>{
        'id': 'copy',
        'name': 'Copy out',
        'type': 'copy',
        'connection_id': '',
        'database': '',
        'sql': 'SELECT 1',
        'dest': '/out/a.csv',
        'format': 'csv',
        'overwrite': false,
        'depends_on': <Object?>[
          <String, Object?>{'activity': 'load'},
        ],
      },
      <String, Object?>{
        'id': 'after',
        'name': 'After',
        'type': 'wait',
        'seconds': 1,
        'depends_on': <Object?>[
          <String, Object?>{'activity': 'copy'},
        ],
      },
    ]);
    expect(find.text('No runs yet'), findsOneWidget);
    await tester.tap(find.byKey(key('pipeline-run')));
    await finishRun(tester);
    expect(engine.calls, contains('startPipelineRun:$id'));
    expect(find.byKey(key('run-1')), findsOneWidget);
    expect(tester.widget<Text>(find.byKey(key('node-status-load'))).data, 'Succeeded');
    expect(tester.widget<Text>(find.byKey(key('node-status-copy'))).data, 'Failed');
    expect(tester.widget<Text>(find.byKey(key('node-status-after'))).data, 'Skipped');
    expect(tester.widget<Text>(find.byKey(key('run-message'))).data, 'copy: the file exists');
    expect(find.byKey(key('attempt-copy-1')), findsOneWidget);

    engine.pipelineFailures.clear();
    await tester.tap(find.byKey(key('pipeline-resume')));
    await finishRun(tester);
    expect(engine.calls, contains('startPipelineRun:$id:resume 1'));
    expect(find.byKey(key('run-2')), findsOneWidget);
    expect(tester.widget<Text>(find.byKey(key('node-status-after'))).data, 'Succeeded');
    expect(find.byKey(key('pipeline-resume')), findsNothing);

    // The earlier run can still be shown.
    await tester.tap(find.byKey(key('run-1')));
    await tester.pumpAndSettle();
    expect(tester.widget<Text>(find.byKey(key('node-status-copy'))).data, 'Failed');
  });

  testWidgets('a running pipeline can be stopped', (WidgetTester tester) async {
    final engine = FakeEngine()..pipelineGate = Completer<void>();
    final scope = await pumpPipelines(tester, engine);
    await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'w', 'name': 'Pause', 'type': 'wait', 'seconds': 600},
    ]);
    await tester.tap(find.byKey(key('pipeline-run')));
    await tester.pump(const Duration(milliseconds: 600));
    expect(find.byKey(key('pipeline-stop')), findsOneWidget);
    expect(tester.widget<FilledButton>(find.byKey(key('pipeline-run'))).onPressed, isNull);
    await tester.tap(find.byKey(key('pipeline-stop')));
    await tester.pump();
    expect(engine.calls, contains('cancelPipelineRun:1'));
    engine.pipelineGate!.complete();
    await finishRun(tester);
    expect(find.byKey(key('pipeline-stop')), findsNothing);
    expect(find.descendant(of: find.byKey(key('run-status')), matching: find.text('Cancelled')), findsOneWidget);
    expect(find.byKey(key('pipeline-resume')), findsOneWidget);
  });

  testWidgets('a run waits for problems to be fixed, and edits are saved first', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 's', 'name': 'Script', 'type': 'sql', 'connection_id': '', 'database': '', 'sql': ''},
    ]);
    await scope.pipelines.startRun();
    await tester.pumpAndSettle();
    expect(engine.calls.where((String c) => c.startsWith('startPipelineRun')), isEmpty);
    expect(scope.app.notifications.records.map((r) => r.notice.message), contains('Fix the problems listed before running the pipeline.'));

    scope.pipelines.setField('s', 'sql', 'SELECT 2');
    engine.calls.clear();
    await scope.pipelines.startRun();
    await finishRun(tester);
    expect(engine.calls.indexOf('savePipeline'), lessThan(engine.calls.indexOf('startPipelineRun:$id')));
  });

  testWidgets('a pipeline is deleted after confirmation', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await scope.pipelines.close();
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Delete pipeline'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.pipelineFiles.containsKey(id), isTrue);
    await tester.tap(find.byTooltip('Delete pipeline'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await settle(tester);
    expect(engine.calls, contains('deletePipeline:$id'));
    expect(find.text('No pipelines yet'), findsOneWidget);
  });

  testWidgets('Go to Pipelines is a command with a shortcut', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    scope.app.setWorkspace(Workspace.home);
    await tester.pumpAndSettle();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit6);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pumpAndSettle();
    expect(scope.app.workspace, Workspace.pipelines);
  });
}
