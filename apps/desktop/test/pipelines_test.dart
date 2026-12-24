import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/pipelines/pipeline_doc.dart' show PipelineDoc;

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;
import 'quality_test.dart' show rule;

Future<AppScope> pumpPipelines(WidgetTester tester, FakeEngine engine, {bool project = true, QueueDialogs? dialogs}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs ?? QueueDialogs()),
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

  testWidgets('a data-quality activity checks the rules of a table and says when to fail', (WidgetTester tester) async {
    const orders = 'warehouse:sales/main/orders';
    const customers = 'connection:Prod/shop/public/customers';
    final engine = FakeEngine();
    engine.qualityRuleMap['email'] = rule('email', orders, 'Every order has an email', 'not_null', column: 'email');
    engine.qualityRuleMap['ids'] = rule('ids', orders, 'Order ids are unique', 'unique', severity: 'warning');
    engine.qualityRuleMap['names'] = rule('names', customers, 'Customers have names', 'not_null', column: 'name');
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'data_quality');
    expect(scope.pipelines.selected, 'data_quality_1');
    expect(engine.calls, contains('qualityRules:*'));
    // Nothing chosen: every rule of every table, failing on failures only.
    expect(activities(engine, id).single['type'], 'data_quality');
    for (final field in <String>['asset', 'rule_ids', 'fail_on']) {
      expect(activities(engine, id).single.containsKey(field), isFalse, reason: field);
    }
    expect(find.text('Check rules of every table'), findsWidgets);
    expect(find.text('None ticked: every rule that is turned on is checked.'), findsOneWidget);
    for (final r in <String>['email', 'ids', 'names']) {
      expect(find.byKey(key('field-data_quality_1-rule-$r')), findsOneWidget);
    }

    // A table narrows the rules offered; ticking one checks only it.
    await tester.tap(find.byKey(key('field-data_quality_1-asset')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('orders · warehouse sales').last);
    await settle(tester);
    expect(find.byKey(key('field-data_quality_1-rule-names')), findsNothing);
    await tester.tap(find.byKey(key('field-data_quality_1-rule-ids')));
    await settle(tester);
    expect(activities(engine, id).single['asset'], orders);
    expect(activities(engine, id).single['rule_ids'], <Object?>['ids']);
    expect(find.text('Only the ticked rules are checked.'), findsOneWidget);

    await tester.tap(find.byKey(key('field-data_quality_1-fail-on')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Any rule does not hold, warnings included').last);
    await settle(tester);
    expect(activities(engine, id).single['fail_on'], 'warning');
    expect(find.text('Check 1 rule of orders; warnings fail'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);

    // Back to every table keeps the ticked rule; failures only clears the field.
    await tester.tap(find.byKey(key('field-data_quality_1-fail-on')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('A rule of severity failure does not hold').last);
    await settle(tester);
    expect(activities(engine, id).single.containsKey('fail_on'), isFalse);
  });

  testWidgets('a Load to warehouse activity loads a file into a table, merge keys included', (WidgetTester tester) async {
    final engine = FakeEngine();
    engine.warehouses['sales'] = FakeWarehouse();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'warehouse_load');
    expect(scope.pipelines.selected, 'warehouse_load_1');
    expect(activities(engine, id).single, containsPair('mode', 'replace'));
    expect(find.text('Load a file into a warehouse'), findsWidgets);
    for (final m in <String>['choose a warehouse', 'name the table to load', 'choose a file to load']) {
      expect(find.text(m), findsWidgets, reason: m);
    }

    await tester.tap(find.byKey(key('field-warehouse_load_1-warehouse')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('sales').last);
    await settle(tester);
    await enter(tester, 'field-warehouse_load_1-table', 'orders');
    await enter(tester, 'field-warehouse_load_1-source', ' /data/orders.csv ');
    expect(activities(engine, id).single['source'], '/data/orders.csv');
    expect(find.text('orders.csv → replace sales.orders'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);

    // A merge needs its keys; the delete option only shows for merges.
    expect(find.byKey(key('field-warehouse_load_1-keys')), findsNothing);
    await tester.tap(find.byKey(key('field-warehouse_load_1-mode')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Merge on key columns').last);
    await settle(tester);
    expect(find.text('a merge load needs its key columns'), findsWidgets);
    await enter(tester, 'field-warehouse_load_1-keys', 'id, region ,');
    expect(activities(engine, id).single['keys'], <Object?>['id', 'region']);
    await tester.tap(find.byKey(key('field-warehouse_load_1-delete_missing')));
    await settle(tester);
    expect(activities(engine, id).single['delete_missing'], isTrue);
    expect(find.text('orders.csv → merge into sales.orders'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);
  });

  testWidgets('a Python script activity shows the script for review and trusts exactly what was shown', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    engine.scriptFiles['scripts/clean.py'] = ('import hds\nhds.output(ok=True)\n', false);
    engine.scriptFiles['scripts/jobs/load.py'] = ('print("load")\n', true);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'python');
    expect(scope.pipelines.selected, 'python_1');
    expect(find.text('Run a Python script'), findsWidgets);
    expect(find.text('choose a Python script of the project (scripts/….py)'), findsWidgets);

    await tester.tap(find.byKey(key('field-python_1-script')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('scripts/clean.py').last);
    await settle(tester);
    expect(activities(engine, id).single['script'], 'scripts/clean.py');
    expect(find.text('Run clean.py'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);
    // The code is shown before it can be trusted.
    expect(find.text('import hds\nhds.output(ok=True)\n'), findsOneWidget);
    expect(find.textContaining('Not trusted'), findsOneWidget);

    // A change on disk after it was shown is not trusted unseen.
    engine.scriptFiles['scripts/clean.py'] = ('import os\n', false);
    await tester.tap(find.byKey(key('field-python_1-script-trust')));
    await settle(tester);
    expect(find.textContaining('changed on disk'), findsOneWidget);
    expect(engine.scriptFiles['scripts/clean.py']!.$2, isFalse);
    expect(find.text('import os\n'), findsOneWidget);
    await tester.tap(find.byKey(key('field-python_1-script-trust')));
    await settle(tester);
    expect(engine.scriptFiles['scripts/clean.py']!.$2, isTrue);
    expect(find.text('Trusted on this computer'), findsOneWidget);
    expect(find.byKey(key('field-python_1-script-trust')), findsNothing);

    await enter(tester, 'field-python_1-parameters', '{"day": "2026-12-20"}');
    expect(activities(engine, id).single['parameters'], <String, Object?>{'day': '2026-12-20'});
    expect(find.text('Run clean.py with 1 parameter'), findsWidgets);
  });

  testWidgets('Spark scripts are shown as planned on Windows and macOS', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await tester.tap(find.byKey(key('add-activity')));
    await tester.pumpAndSettle();
    final item = tester.widget<PopupMenuItem<String>>(find.byKey(key('add-spark')));
    expect(item.enabled, isFalse);
    expect(find.text('Spark script (planned)'), findsOneWidget);
    expect(tester.widget<PopupMenuItem<String>>(find.byKey(key('add-python'))).enabled, isTrue);
  }, variant: const TargetPlatformVariant(<TargetPlatform>{TargetPlatform.windows, TargetPlatform.macOS}));

  testWidgets('a Spark script activity picks a script and Spark\'s threads', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    engine.scriptFiles['scripts/big.py'] = ('import hds\nhds.spark()\n', true);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'spark');
    expect(scope.pipelines.selected, 'spark_1');
    expect(find.text('Run a script with Spark'), findsWidgets);
    expect(find.text('choose a Python script of the project (scripts/….py)'), findsWidgets);
    expect(find.textContaining('local mode on this computer only'), findsOneWidget);

    await tester.tap(find.byKey(key('field-spark_1-script')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('scripts/big.py').last);
    await settle(tester);
    expect(activities(engine, id).single, containsPair('script', 'scripts/big.py'));
    expect(activities(engine, id).single.containsKey('cores'), isFalse);
    expect(find.text('Run big.py on Spark (all processors)'), findsWidgets);
    expect(find.text('Trusted on this computer'), findsOneWidget);

    await enter(tester, 'field-spark_1-cores', '4');
    expect(activities(engine, id).single['cores'], 4);
    expect(find.text('Run big.py on Spark (4 threads)'), findsWidgets);
    await enter(tester, 'field-spark_1-cores', '0');
    expect(activities(engine, id).single.containsKey('cores'), isFalse);
    expect(find.byKey(key('pipeline-issues')), findsNothing);
  });

  testWidgets('a notebook activity runs a project notebook with parameters', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    engine.addNotebook('daily', const <NotebookCellDto>[]);
    engine.addNotebook('weekly', const <NotebookCellDto>[]);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'notebook');
    expect(scope.pipelines.selected, 'notebook_1');
    expect(activities(engine, id).single, containsPair('notebook', ''));
    expect(find.text('Run a notebook'), findsWidgets);
    expect(find.text('choose a notebook of the project (notebooks/….ipynb)'), findsWidgets);

    await tester.tap(find.byKey(key('field-notebook_1-notebook')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('notebooks/weekly.ipynb').last);
    await settle(tester);
    expect(activities(engine, id).single['notebook'], 'notebooks/weekly.ipynb');
    expect(find.text('Run weekly'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);

    // Parameters must be a JSON object; anything else is refused and kept out.
    await enter(tester, 'field-notebook_1-parameters', '[1, 2]');
    expect(find.textContaining('Parameters need a JSON object'), findsOneWidget);
    expect(activities(engine, id).single.containsKey('parameters'), isFalse);
    await enter(tester, 'field-notebook_1-parameters', '{"day": "2026-12-20", "limit": 5}');
    expect(activities(engine, id).single['parameters'], <String, Object?>{'day': '2026-12-20', 'limit': 5});
    expect(find.text('Run weekly with 2 parameters'), findsWidgets);
    await enter(tester, 'field-notebook_1-parameters', '');
    expect(activities(engine, id).single.containsKey('parameters'), isFalse);

    // A notebook that left the project is pointed out.
    engine.notebookFiles.remove('notebooks/weekly.ipynb');
    scope.pipelines.select(null);
    await settle(tester);
    scope.pipelines.select('notebook_1');
    await settle(tester);
    expect(find.text('The notebook "notebooks/weekly.ipynb" is not in this project'), findsOneWidget);
  });

  testWidgets('an If activity tests a value and later activities run when it is true or false', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'load', 'name': 'load', 'type': 'sql', 'sql': 'SELECT 1'},
      <String, Object?>{'id': 'publish', 'name': 'publish', 'type': 'wait', 'seconds': 1},
    ]);
    await addActivity(tester, 'if');
    expect(scope.pipelines.selected, 'if_1');
    expect(activities(engine, id).last, containsPair('op', 'eq'));
    expect(find.text('If …'), findsWidgets);

    await enter(tester, 'field-if_1-reference', ' activities.load.output.rows ');
    await enter(tester, 'field-if_1-value', '100');
    await tester.tap(find.byKey(key('field-if_1-op')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('is at least').last);
    await settle(tester);
    var a = activities(engine, id).last;
    expect(a['reference'], 'activities.load.output.rows');
    expect(a['op'], 'ge');
    expect(a['value'], 100);
    expect(find.text('If activities.load.output.rows is at least 100'), findsWidgets);

    // A plain word is kept as text; "is empty" takes no value.
    await enter(tester, 'field-if_1-value', 'full');
    expect(activities(engine, id).last['value'], 'full');
    await tester.tap(find.byKey(key('field-if_1-op')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('is empty').last);
    await settle(tester);
    a = activities(engine, id).last;
    expect(a['op'], 'empty');
    expect(a.containsKey('value'), isFalse);
    expect(find.byKey(key('field-if_1-value')), findsNothing);

    // "when true" is offered only on a dependency to an If activity.
    scope.pipelines.select('publish');
    await settle(tester);
    await tester.tap(find.byKey(key('add-dependency-publish')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(key('depend-on-load')));
    await settle(tester);
    await tester.tap(find.byKey(key('dep-condition-publish-load')));
    await tester.pumpAndSettle();
    expect(find.text('when true'), findsNothing);
    await tester.tap(find.text('on success').last);
    await settle(tester);
    await tester.tap(find.byKey(key('add-dependency-publish')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(key('depend-on-if_1')));
    await settle(tester);
    await tester.tap(find.byKey(key('dep-condition-publish-if_1')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('when true').last);
    await settle(tester);
    final deps = (activities(engine, id)[1]['depends_on']! as List<Object?>).cast<Map<String, Object?>>();
    expect(deps.last, <String, Object?>{'activity': 'if_1', 'condition': 'true'});
  });

  testWidgets('a Run pipeline activity runs another pipeline of the project with variables', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final load = jsonDecode(await engine.createPipeline('Load sales')) as Map<String, Object?>;
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'execute_pipeline');
    expect(scope.pipelines.selected, 'execute_pipeline_1');
    expect(find.text('Run a pipeline'), findsWidgets);
    expect(find.text('choose a pipeline to run'), findsWidgets);

    // The pipeline being edited is not offered.
    await tester.tap(find.byKey(key('field-execute_pipeline_1-pipeline')));
    await tester.pumpAndSettle();
    expect(find.text('Nightly'), findsWidgets);
    expect(find.descendant(of: find.byType(DropdownMenuItem<String>), matching: find.text('Nightly')), findsNothing);
    await tester.tap(find.text('Load sales').last);
    await settle(tester);
    expect(activities(engine, id).single['pipeline_id'], load['id']);
    expect(find.text('Run Load sales'), findsWidgets);
    expect(find.byKey(key('pipeline-issues')), findsNothing);

    await enter(tester, 'field-execute_pipeline_1-parameters', 'day');
    expect(find.textContaining('Variables need a JSON object'), findsOneWidget);
    expect(activities(engine, id).single.containsKey('parameters'), isFalse);
    await enter(tester, 'field-execute_pipeline_1-parameters', '{"day": "2026-12-20"}');
    expect(activities(engine, id).single['parameters'], <String, Object?>{'day': '2026-12-20'});
    expect(find.text('Run Load sales with 1 parameter'), findsWidgets);
  });

  testWidgets('For each and Until activities run another pipeline over a list and until a test holds', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final copy = jsonDecode(await engine.createPipeline('Copy table')) as Map<String, Object?>;
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[]);
    await addActivity(tester, 'for_each');
    expect(scope.pipelines.selected, 'for_each_1');
    expect(find.text('For each item, run a pipeline'), findsWidgets);
    expect(find.text('choose the list to go through'), findsWidgets);
    expect(find.text('choose the variable that holds each item'), findsWidgets);

    await enter(tester, 'field-for_each_1-items', 'variables.tables');
    await tester.tap(find.byKey(key('field-for_each_1-pipeline')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Copy table').last);
    await settle(tester);
    await enter(tester, 'field-for_each_1-item_variable', 'table');
    expect(find.byKey(key('pipeline-issues')), findsNothing);
    await tester.scrollUntilVisible(find.byKey(key('field-for_each_1-parallel')), 100, scrollable: find.byType(Scrollable).last);
    await enter(tester, 'field-for_each_1-parallel', '3');
    final each = activities(engine, id).single;
    expect(each['items'], 'variables.tables');
    expect(each['pipeline_id'], copy['id']);
    expect(each['item_variable'], 'table');
    expect(each['parallel'], 3);
    expect(find.text('For each of variables.tables, run Copy table, 3 at once'), findsWidgets);

    await addActivity(tester, 'until');
    expect(scope.pipelines.selected, 'until_1');
    expect(find.text('Run a pipeline until …'), findsWidgets);
    await tester.tap(find.byKey(key('field-until_1-pipeline')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Copy table').last);
    await settle(tester);
    await enter(tester, 'field-until_1-reference', 'variables.done');
    await enter(tester, 'field-until_1-value', 'true');
    final until = activities(engine, id).last;
    expect(until['type'], 'until');
    expect(until['reference'], 'variables.done');
    expect(until['value'], true);
    expect(until['max_iterations'], 10);
    expect(find.text('Run Copy table until variables.done equals true (at most 10)'), findsWidgets);
  });

  testWidgets('rules a data-quality activity chose that no longer exist are pointed out and unticked', (WidgetTester tester) async {
    final engine = FakeEngine();
    engine.qualityRuleMap['email'] = rule('email', 'warehouse:sales/main/orders', 'Every order has an email', 'not_null', column: 'email');
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{
        'id': 'dq',
        'name': 'Check',
        'type': 'data_quality',
        'rule_ids': <Object?>['email', 'gone'],
        'x': 40,
        'y': 40,
      },
    ]);
    scope.pipelines.select('dq');
    await settle(tester);
    expect(find.text('1 chosen rule no longer exists; the run will fail until they are unticked.'), findsOneWidget);
    await tester.tap(find.byKey(key('field-dq-forget-rules')));
    await settle(tester);
    expect(activities(engine, id).single['rule_ids'], <Object?>['email']);
    expect(find.byKey(key('field-dq-forget-rules')), findsNothing);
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

  testWidgets('the canvas zooms, pans, fits the boxes and shows a minimap', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'a', 'name': 'First', 'type': 'wait', 'seconds': 1},
      <String, Object?>{'id': 'b', 'name': 'Second', 'type': 'wait', 'seconds': 1},
    ]);
    expect(find.byKey(key('pipe-minimap')), findsOneWidget);
    final node = find.byKey(key('node-a'));
    final width = tester.getSize(node).width;
    double shown() => tester.getRect(node).width;
    expect(shown(), closeTo(width, 0.01));

    await tester.tap(find.byKey(key('pipe-zoom-in')));
    await settle(tester);
    expect(shown(), closeTo(width * 1.25, 0.5));
    await tester.tap(find.byKey(key('pipe-zoom-out')));
    await tester.tap(find.byKey(key('pipe-zoom-out')));
    await settle(tester);
    expect(shown(), closeTo(width / 1.25, 0.5));

    // A drag on empty canvas pans the view and leaves the boxes where they are.
    final before = scope.pipelines.pipeline!.positionOf('a');
    final onScreen = tester.getTopLeft(node);
    final canvas = tester.getRect(find.byKey(key('pipe-canvas')));
    await tester.dragFrom(canvas.bottomRight - const Offset(150, 150), const Offset(-200, -100));
    await settle(tester);
    expect(tester.getTopLeft(node).dx, lessThan(onScreen.dx - 100));
    expect(scope.pipelines.pipeline!.positionOf('a'), before);

    // A box far away is brought back into view by Fit.
    scope.pipelines.moveTo('b', before + const Offset(1800, 900));
    await settle(tester);
    await tester.tap(find.byKey(key('pipe-fit')));
    await settle(tester);
    for (final id in <String>['a', 'b']) {
      final r = tester.getRect(find.byKey(key('node-$id')));
      expect(canvas.contains(r.topLeft) && canvas.contains(r.bottomRight), isTrue, reason: '$id is in view after Fit');
    }
  });

  testWidgets('dragging from a box\'s handle onto another box links them, and loops are refused', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 'a', 'name': 'First', 'type': 'wait', 'seconds': 1},
      <String, Object?>{'id': 'b', 'name': 'Second', 'type': 'wait', 'seconds': 1},
    ]);
    scope.pipelines.moveTo('b', scope.pipelines.pipeline!.positionOf('a') + const Offset(320, 0));
    await settle(tester);
    Offset centre(String node) => tester.getCenter(find.byKey(key('node-$node')));

    Future<void> link(String from, String to) async {
      final start = tester.getCenter(find.byKey(key('node-link-$from')));
      final gesture = await tester.startGesture(start);
      await gesture.moveBy(const Offset(20, 0));
      await tester.pump();
      await gesture.moveTo(centre(to));
      await tester.pump();
      await gesture.up();
      await settle(tester);
    }

    // First → Second: Second waits for First, as one undo step.
    await link('a', 'b');
    expect(PipelineDoc.dependencies(activities(engine, id)[1]), <Map<String, Object?>>[
      <String, Object?>{'activity': 'a', 'condition': 'succeeded'},
    ]);
    expect(scope.pipelines.selected, 'b');
    expect(scope.pipelines.pipeline!.positionOf('a'), isNot(scope.pipelines.pipeline!.positionOf('b')));

    // The same link again, and the way back, are refused with a reason.
    String lastNotice() => scope.app.notifications.records.first.notice.message;
    await link('a', 'b');
    expect(lastNotice(), 'Second already depends on First');
    await link('b', 'a');
    expect(lastNotice(), 'That link would make a loop: Second already waits for First');
    expect(scope.app.notifications.records.first.notice.isError, isTrue);
    expect(PipelineDoc.dependencies(activities(engine, id)[0]), isEmpty);

    // Let go on empty canvas: nothing changes.
    final start = tester.getCenter(find.byKey(key('node-link-b')));
    await tester.dragFrom(start, const Offset(0, 200));
    await settle(tester);
    expect(PipelineDoc.dependencies(activities(engine, id)[0]), isEmpty);

    scope.pipelines.undo();
    await settle(tester);
    expect(PipelineDoc.dependencies(scope.pipelines.pipeline!.activity('b')!), isEmpty);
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

  testWidgets('activities that need approval run only once approved, and approval is asked once', (WidgetTester tester) async {
    // Security scan F37 / C3: a pulled pipeline's data changes or Local
    // DuckDB SQL run only after the person approved them.
    final engine = FakeEngine();
    final scope = await pumpPipelines(tester, engine);
    final id = await openPipeline(tester, scope, engine, <Map<String, Object?>>[
      <String, Object?>{'id': 's', 'name': 'Tidy', 'type': 'sql', 'connection_id': '', 'database': '', 'sql': 'DROP TABLE users'},
    ]);
    final fp = 'f' * 64;
    engine.pipelineReviewItems[id] = <RunReviewItemDto>[
      RunReviewItemDto(
        pipelineId: id,
        activityId: 's',
        activityName: 'Tidy',
        target: 'Local DuckDB',
        message: 'runs SQL on Local DuckDB, which can read and write your files',
        fingerprint: fp,
      ),
    ];
    // While the dialog is open the run button shows progress, so pump
    // rather than settle.
    Future<void> pumpDialog() async {
      for (var i = 0; i < 5; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    unawaited(scope.pipelines.startRun());
    await pumpDialog();
    expect(find.text('Run these activities?'), findsOneWidget);
    expect(find.textContaining('Tidy ($id, Local DuckDB): runs SQL on Local DuckDB'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('startPipelineRun')), isEmpty);
    expect(engine.approvedActivities, isEmpty);

    unawaited(scope.pipelines.startRun());
    await pumpDialog();
    await tester.tap(find.widgetWithText(FilledButton, 'Approve and run'));
    await finishRun(tester);
    expect(engine.approvedActivities, <String>{fp});
    expect(engine.calls.indexOf('approvePipelineActivities:$fp'), lessThan(engine.calls.indexOf('startPipelineRun:$id')));

    engine.calls.clear();
    await scope.pipelines.startRun();
    await finishRun(tester);
    expect(find.text('Run these activities?'), findsNothing);
    expect(engine.calls, contains('startPipelineRun:$id'));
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
