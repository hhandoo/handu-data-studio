import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/layout_prefs.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/platform/file_dialogs.dart';
import 'package:handu_data_studio/src/prep/recipe_doc.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'connections_test.dart' show request;
import 'fake_engine.dart';

/// File dialogs that answer from queues instead of asking.
class QueueDialogs extends FileDialogs {
  final List<String?> opens = <String?>[];
  final List<String?> saves = <String?>[];
  final List<String?> folders = <String?>[];

  @override
  Future<String?> openLocation({required String label, List<String> extensions = const <String>[]}) async =>
      opens.isEmpty ? null : opens.removeAt(0);

  @override
  Future<String?> saveLocation({required String suggestedName, required String label, required List<String> extensions}) async =>
      saves.isEmpty ? null : saves.removeAt(0);

  @override
  Future<String?> folder({required String confirm}) async => folders.isEmpty ? null : folders.removeAt(0);
}

Future<AppScope> pumpPrep(
  WidgetTester tester,
  FakeEngine engine, {
  bool project = true,
  Size size = const Size(1600, 1000),
  FileDialogs? dialogs,
}) async {
  tester.view.physicalSize = size;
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
  scope.app.setWorkspace(Workspace.prep);
  await tester.pumpAndSettle();
  return scope;
}

/// Let pending saves, checks and previews run.
Future<void> settle(WidgetTester tester) async {
  await tester.pump(const Duration(seconds: 1));
  await tester.pumpAndSettle();
}

/// A recipe reading orders.csv with the given steps.
Future<void> openRecipe(WidgetTester tester, AppScope scope, FakeEngine engine, List<Map<String, Object?>> steps) async {
  final json = await engine.createRecipe('Orders', await engine.newRecipeSource('/data/orders.csv'));
  final r = jsonDecode(json) as Map<String, Object?>;
  r['steps'] = steps;
  engine.recipeFiles[r['id']! as String] = jsonEncode(r);
  await scope.prep.refresh();
  await scope.prep.open(r['id']! as String);
  await settle(tester);
}

String summary(WidgetTester tester) => tester.widget<Text>(find.byKey(const ValueKey<String>('preview-summary'))).data!;

void main() {
  testWidgets('recipes need a project', (WidgetTester tester) async {
    await pumpPrep(tester, FakeEngine(), project: false);
    expect(find.text('Recipes are kept in a project'), findsOneWidget);
    expect(find.text('New Project'), findsOneWidget);
  });

  testWidgets('a new recipe reads a file, takes steps from the menu, previews each, and undoes', (WidgetTester tester) async {
    final engine = FakeEngine();
    final dialogs = QueueDialogs()..opens.add('/data/orders.csv');
    final scope = await pumpPrep(tester, engine, dialogs: dialogs);
    expect(find.text('No recipes yet'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey<String>('new-recipe')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-choose')));
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(find.byKey(const ValueKey<String>('new-recipe-name'))).controller!.text, 'Prepare orders');
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-create')));
    await settle(tester);
    expect(engine.calls, contains('createRecipe:Prepare orders:/data/orders.csv'));

    // The source is selected and previewed.
    expect(find.text('Source: orders'), findsOneWidget);
    expect(summary(tester), '3 rows · 3 columns');
    expect(find.text('amount0'), findsOneWidget);

    // Add "Remove columns" from the toolbar menu and pick a column.
    await tester.tap(find.byKey(const ValueKey<String>('add-step')).first);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('add-step-remove')));
    await settle(tester);
    expect(find.text('Step 1: Remove columns'), findsOneWidget);
    await tester.tap(find.byTooltip('Add a column'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('amount').last);
    await settle(tester);
    expect(scope.prep.recipe!.steps.single['columns'], <Object?>['amount']);
    expect(summary(tester), '3 rows · 2 columns');
    expect(find.text('amount0'), findsNothing);

    // Each edit is one undo step; previews follow.
    await tester.tap(find.byTooltip('Undo'));
    await settle(tester);
    expect(scope.prep.recipe!.steps.single['columns'], isEmpty);
    expect(summary(tester), '3 rows · 3 columns');
    await tester.tap(find.byTooltip('Redo'));
    await settle(tester);
    expect(summary(tester), '3 rows · 2 columns');

    // Saved into the project without being asked.
    expect(find.text('Saved'), findsOneWidget);
    expect(engine.recipeFiles.values.single, contains('"op":"remove"'));

    // Selecting the source shows its rows again, with the same session.
    await tester.tap(find.byKey(const ValueKey<String>('step-source')));
    await settle(tester);
    expect(summary(tester), '3 rows · 3 columns');
    expect(engine.calls.where((String c) => c.startsWith('prepPreview:-1')), isNotEmpty);

    // Back to the list: the session is released.
    await tester.tap(find.byTooltip('All recipes'));
    await settle(tester);
    expect(find.text('Prepare orders'), findsOneWidget);
    expect(engine.calls.where((String c) => c.startsWith('closeSqlSession:')), hasLength(1));
    expect(engine.sqlSessions, isEmpty);
  });

  testWidgets('a failing step is shown with its reason and blocks the steps after it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[
      newStep('remove', 's1')..['columns'] = <Object?>['nope'],
      newStep('sort', 's2'),
    ]);
    final ctl = scope.prep;
    expect(ctl.firstError, 0);
    expect(ctl.stateOf(1)!.blocked, isTrue);
    expect(find.byTooltip('Step 1: there is no column "nope"'), findsOneWidget);
    expect(find.byTooltip('Not checked: an earlier step has a problem'), findsOneWidget);

    // The open recipe selects its last step; its preview says why it is empty.
    expect(ctl.selected, 1);
    expect(find.byKey(const ValueKey<String>('preview-error')), findsOneWidget);
    expect(find.textContaining('An earlier step has a problem'), findsOneWidget);
    expect(tester.widget<PopupMenuButton<Object?>>(find.byKey(const ValueKey<String>('prep-run'))).enabled, isFalse);

    // The failing step shows the engine's message and the missing column.
    ctl.select(0);
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('step-problem')), findsOneWidget);
    expect(find.textContaining('there is no column "nope"'), findsWidgets);

    // Disabling the step lets the recipe run again.
    await tester.tap(find.byTooltip('Disable step').first);
    await settle(tester);
    expect(ctl.firstError, isNull);
    expect(tester.widget<PopupMenuButton<Object?>>(find.byKey(const ValueKey<String>('prep-run'))).enabled, isTrue);
    expect(find.byTooltip('Enable step'), findsOneWidget);
  });

  testWidgets('the step list is resizable and its width is remembered', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[
      newStep('remove', 's1')..['columns'] = <Object?>['name'],
    ]);
    final handle = find.byWidgetPredicate((Widget w) => w is MouseRegion && w.cursor == SystemMouseCursors.resizeColumn).first;
    // (Later resize handles belong to the preview grid's columns.)
    final x0 = tester.getCenter(handle).dx;
    await tester.drag(handle, const Offset(70, 0));
    await settle(tester);
    final saved = LayoutPrefs.fromJson(engine.layout).prepStepsWidth;
    expect(saved, greaterThan(LayoutPrefs.defaultPrepStepsWidth + 30));
    expect(tester.getCenter(handle).dx - x0, moreOrLessEquals(saved - LayoutPrefs.defaultPrepStepsWidth));
  });

  testWidgets('steps move, duplicate and delete, with the selection following', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[
      newStep('calculated', 's1')
        ..['name'] = 'total'
        ..['expression'] = 'amount * 2',
      newStep('remove', 's2')..['columns'] = <Object?>['name'],
    ]);
    final ctl = scope.prep;
    List<Object?> ops() => <Object?>[for (final s in ctl.recipe!.steps) s['op']];

    ctl.moveStep(1, -1);
    expect(ops(), <Object?>['remove', 'calculated']);
    expect(ctl.selected, 0);
    ctl.duplicateStep(0);
    expect(ops(), <Object?>['remove', 'remove', 'calculated']);
    expect(ctl.selected, 1);
    expect(<Object?>{for (final s in ctl.recipe!.steps) s['id']}, hasLength(3));
    ctl.removeStep(1);
    expect(ops(), <Object?>['remove', 'calculated']);
    await settle(tester);
    expect(find.text('total = amount * 2'), findsOneWidget);

    // Through the step menu.
    await tester.tap(find.byTooltip('Step actions').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete step'));
    await settle(tester);
    expect(ops(), <Object?>['calculated']);
    ctl.undo();
    expect(ops(), <Object?>['remove', 'calculated']);
  });

  testWidgets('every step kind opens its editor without layout errors', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine, size: const Size(1280, 720));
    await openRecipe(tester, scope, engine, const <Map<String, Object?>>[]);
    final ctl = scope.prep;
    for (final spec in stepSpecs) {
      ctl.addStep(spec.op);
      await settle(tester);
      expect(find.text('Step ${ctl.selected + 1}: ${spec.label}'), findsOneWidget, reason: spec.op);
      expect(tester.takeException(), isNull, reason: spec.op);
    }
    expect(ctl.recipe!.steps, hasLength(stepSpecs.length));

    // Planned kinds are listed, disabled.
    await tester.tap(find.byKey(const ValueKey<String>('add-step')).first);
    await tester.pumpAndSettle();
    final planned = find.ancestor(of: find.text('Python transform (planned)'), matching: find.byType(PopupMenuItem<String>));
    expect(tester.widget<PopupMenuItem<String>>(planned).enabled, isFalse);
    expect(find.text('Spark transform (planned)'), findsOneWidget);
  });

  testWidgets('choosing a text operation keeps only its parameters', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[newStep('text', 's1')..['column'] = 'name']);
    final ctl = scope.prep;
    ctl.setParam(0, 'text_op', 'pad_left');
    expect(ctl.recipe!.steps.single, containsPair('length', 2));
    expect(ctl.recipe!.steps.single, containsPair('fill', '0'));
    ctl.setParam(0, 'text_op', 'replace');
    final s = ctl.recipe!.steps.single;
    expect(s.containsKey('length'), isFalse);
    expect(s.containsKey('fill'), isFalse);
    expect(s, containsPair('find', ''));
    await settle(tester);
    expect(find.text('Find'), findsOneWidget);
    expect(find.text('Pad with'), findsNothing);
  });

  testWidgets('a recipe can read one sheet of a workbook', (WidgetTester tester) async {
    final engine = FakeEngine()..recipeSheets['/data/book.xlsx'] = <String>['Q1', 'Q2'];
    final dialogs = QueueDialogs()..opens.add('/data/book.xlsx');
    final scope = await pumpPrep(tester, engine, dialogs: dialogs);

    await tester.tap(find.byKey(const ValueKey<String>('new-recipe')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-choose')));
    await tester.pumpAndSettle();
    expect(find.text('Which sheet of book.xlsx?'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('sheet-Q2')));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('newRecipeSource:/data/book.xlsx:Q2'));
    expect(tester.widget<TextField>(find.byKey(const ValueKey<String>('new-recipe-name'))).controller!.text, 'Prepare book · Q2');
    expect(find.text('/data/book.xlsx  ·  Q2'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-create')));
    await settle(tester);

    expect(scope.prep.recipe!.input, containsPair('sheet', 'Q2'));
    expect(scope.prep.readsTables, isFalse);
    expect(find.byKey(const ValueKey<String>('prep-reload-sources')), findsNothing);
    expect(find.text('/data/book.xlsx  ·  Q2'), findsWidgets);
  });

  testWidgets('a cancelled sheet choice creates nothing', (WidgetTester tester) async {
    final engine = FakeEngine()..recipeSheets['/data/book.xlsx'] = <String>['Q1', 'Q2'];
    final dialogs = QueueDialogs()..opens.add('/data/book.xlsx');
    await pumpPrep(tester, engine, dialogs: dialogs);
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-choose')));
    await tester.pumpAndSettle();
    await tester.tapAt(const Offset(5, 5));
    await tester.pumpAndSettle();
    expect(engine.calls.where((String c) => c.startsWith('newRecipeSource')), isEmpty);
    expect(find.text('No source chosen'), findsOneWidget);
    expect(tester.widget<FilledButton>(find.byKey(const ValueKey<String>('new-recipe-create'))).onPressed, isNull);
  });

  testWidgets('a recipe can read a database table, read it again, and stop reading it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey<String>('new-recipe')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-table')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Warehouse').last);
    await tester.pumpAndSettle();
    expect(find.text('Table or view'), findsOneWidget);
    await tester.tap(find.text('Choose'));
    await tester.pumpAndSettle();
    expect(engine.calls, contains('newRecipeTableSource:${profile.id}:app:public:users'));
    expect(find.text('Warehouse  ·  app.public.users'), findsOneWidget);
    expect(tester.widget<TextField>(find.byKey(const ValueKey<String>('new-recipe-name'))).controller!.text, 'Prepare users');
    await tester.tap(find.byKey(const ValueKey<String>('new-recipe-create')));
    await settle(tester);

    expect(engine.calls, contains('createRecipe:Prepare users:table users'));
    expect(scope.prep.readsTables, isTrue);
    expect(find.textContaining('reads a copy of this table'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey<String>('prep-reload-sources')));
    await settle(tester);
    expect(engine.calls, contains('prepReloadSources:${scope.prep.session}'));
    expect(find.text('Read 1 source again (42 rows).'), findsOneWidget);

    await scope.prep.stop();
    expect(engine.calls, contains('cancelConnectionWork:${profile.id}'));
  });

  testWidgets('a join can add a database table, and the same table is added once', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    final profile = await scope.connections.save(request('Warehouse', password: 'secret'));
    await scope.connections.connect(profile!.id);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[newStep('join', 's1'), newStep('union', 's2')]);

    scope.prep.select(0);
    await settle(tester);
    Future<void> addTable(String key) async {
      await tester.tap(find.byKey(ValueKey<String>(key)));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey<String>('target-connection')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Warehouse').last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Choose'));
      await settle(tester);
    }

    await addTable('add-source-table');
    final r = scope.prep.recipe!;
    expect(r.sources.single['table'], containsPair('name', 'users'));
    expect(r.steps.first['source'], r.sources.single['id']);

    scope.prep.select(1);
    await settle(tester);
    await addTable('add-union-table');
    expect(scope.prep.recipe!.sources, hasLength(1), reason: 'the same table is reused');
    expect(scope.prep.recipe!.steps[1]['sources'], <Object?>[r.sources.single['id']]);
  });

  testWidgets('joins add a source file and pick keys from its columns', (WidgetTester tester) async {
    final engine = FakeEngine();
    final dialogs = QueueDialogs()..opens.add('/data/customers.csv');
    final scope = await pumpPrep(tester, engine, dialogs: dialogs);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[newStep('join', 's1')]);
    await tester.tap(find.byKey(const ValueKey<String>('add-source-file')));
    await settle(tester);
    final r = scope.prep.recipe!;
    expect(engine.calls, contains('newRecipeSource:/data/customers.csv'));
    expect(r.sources.single['path'], '/data/customers.csv');
    expect(r.steps.single['source'], r.sources.single['id']);
    expect(await scope.prep.sourceColumns(r.sources.single['id']! as String), hasLength(3));

    // A source no step uses any more is dropped with the step.
    scope.prep.removeStep(0);
    expect(scope.prep.recipe!.sources, isEmpty);
  });

  testWidgets('a run writes the whole recipe and never replaces a file unasked', (WidgetTester tester) async {
    final engine = FakeEngine()..existingFiles.add('/out/clean.csv');
    final dialogs = QueueDialogs()..saves.addAll(<String>['/out/clean.csv', '/out/clean.csv']);
    final scope = await pumpPrep(tester, engine, dialogs: dialogs);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[newStep('distinct', 's1')]);

    Future<void> run() async {
      await tester.tap(find.byKey(const ValueKey<String>('prep-run')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Run to CSV file…'));
      await tester.pumpAndSettle();
    }

    await run();
    expect(find.text('Replace existing file?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.calls.where((String c) => c.startsWith('prepRunToFile')), <String>['prepRunToFile:/out/clean.csv:csv:false']);
    expect(engine.written, isEmpty);

    await run();
    await tester.tap(find.text('Replace'));
    await settle(tester);
    expect(engine.calls.last, 'prepRunToFile:/out/clean.csv:csv:true');
    expect(engine.written['/out/clean.csv'], 1234);
    expect(scope.app.notifications.records.first.notice.message, 'Exported 1234 rows to /out/clean.csv');
  });

  testWidgets('the query opens in SQL Studio; rows can be counted and the preview limit changed', (WidgetTester tester) async {
    final engine = FakeEngine()..prepRows = 5000;
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[newStep('distinct', 's1')]);
    expect(summary(tester), 'first 1,000 rows · 3 columns');

    await tester.tap(find.byKey(const ValueKey<String>('count-rows')));
    await settle(tester);
    expect(find.text('1,234 rows in all'), findsOneWidget);
    expect(engine.calls, contains('prepCount:0'));

    scope.prep.select(-1);
    await settle(tester);
    expect(find.byKey(const ValueKey<String>('row-count')), findsNothing, reason: 'a count belongs to one step');
    await scope.prep.setPreviewLimit(100);
    await settle(tester);
    expect(engine.calls.last, 'prepPreview:-1:100');
    expect(summary(tester), 'first 100 rows · 3 columns');

    await tester.tap(find.byTooltip('Show the query'));
    await tester.pumpAndSettle();
    expect(find.text('Query up to the source'), findsOneWidget);
    await tester.tap(find.text('Open in SQL Studio'));
    await tester.pumpAndSettle();
    expect(scope.app.workspace, Workspace.sqlStudio);
    expect(scope.sqlStudio.active!.editor.text, contains('-- step -1'));
    expect(scope.sqlStudio.active!.title, 'Orders');
  });

  testWidgets('a late preview never replaces a newer one', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, <Map<String, Object?>>[
      newStep('remove', 's1')..['columns'] = <Object?>['amount'],
    ]);
    final ctl = scope.prep;
    expect(summary(tester), '3 rows · 2 columns');

    engine.prepGate = Completer<void>();
    ctl.select(-1);
    await tester.pump();
    expect(ctl.previewLoading, isTrue);
    expect(find.byKey(const ValueKey<String>('prep-stop')), findsOneWidget);
    // Back to step 1 while the source preview is still running.
    ctl.select(0);
    engine.prepGate!.complete();
    engine.prepGate = null;
    await settle(tester);
    expect(ctl.selected, 0);
    expect(summary(tester), '3 rows · 2 columns');
  });

  testWidgets('edits are saved before the project closes', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await openRecipe(tester, scope, engine, const <Map<String, Object?>>[]);
    scope.prep.addStep('distinct');
    expect(scope.prep.dirty, isTrue);
    await scope.app.closeProject();
    await tester.pumpAndSettle();
    expect(engine.recipeFiles.values.single, contains('"op":"distinct"'));
    expect(scope.prep.recipe, isNull);
    expect(engine.sqlSessions, isEmpty);
  });

  testWidgets('a recipe is deleted only after confirmation', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpPrep(tester, engine);
    await engine.createRecipe('Orders', await engine.newRecipeSource('/data/orders.csv'));
    await scope.prep.refresh();
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Delete recipe'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Data files are not touched'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(engine.recipeFiles, hasLength(1));
    await tester.tap(find.byTooltip('Delete recipe'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect(engine.recipeFiles, isEmpty);
    expect(find.text('No recipes yet'), findsOneWidget);
  });

  test('step descriptions read as sentences', () {
    final r = RecipeDoc.fromJson(
      jsonEncode(<String, Object?>{
        'format': 1,
        'id': 'r',
        'name': 'R',
        'input': <String, Object?>{'id': 'input', 'name': 'orders', 'path': '/o.csv'},
        'sources': <Object?>[
          <String, Object?>{'id': 'c', 'name': 'customers', 'path': '/c.csv'},
        ],
      }),
    );
    expect(
      describeStep(<String, Object?>{
        'op': 'filter',
        'match': 'any',
        'conditions': <Object?>[
          <String, Object?>{'column': 'amount', 'op': 'gt', 'value': '10'},
          <String, Object?>{'column': 'name', 'op': 'is_null'},
        ],
      }, r),
      'amount > 10 or name is missing',
    );
    expect(describeStep(<String, Object?>{'op': 'join', 'kind': 'left', 'source': 'c'}, r), 'Left with customers');
    expect(
      describeStep(<String, Object?>{
        'op': 'select',
        'columns': <Object?>['a', 'b', 'c', 'd', 'e'],
      }, r),
      'a, b, c +2',
    );
    expect(r.steps, isEmpty);
    expect(r.freshStepId(), 's1');
  });
}
