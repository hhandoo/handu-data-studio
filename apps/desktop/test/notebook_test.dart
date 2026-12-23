import 'dart:async';
import 'dart:convert';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/app/app_controller.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/notebooks/notebook_controller.dart';
import 'package:handu_forge/src/notebooks/notebook_page.dart' show networkLabel;
import 'package:handu_forge/src/notebooks/notebook_outputs.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

/// File dialogs that also answer folder requests ([QueueDialogs.folders]).
class NbDialogs extends QueueDialogs {}

Future<AppScope> pumpNotebooks(
  WidgetTester tester,
  FakeEngine engine, {
  bool project = true,
  NbDialogs? dialogs,
  Size size = const Size(1600, 1000),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: dialogs ?? NbDialogs()),
  );
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.notebooks);
  await settle(tester);
  return scope;
}

ValueKey<String> key(String k) => ValueKey<String>(k);

bool noticed(AppScope scope, String part) => scope.app.notifications.records.any((r) => r.notice.message.contains(part));

NotebookCellDto code(String id, String source, {String type = 'code'}) => NotebookCellDto(
  id: id,
  cellType: type,
  source: source,
  outputsJson: '[]',
  metadataJson: type == 'sql' ? '{"hds":{"language":"sql"}}' : '{}',
);

/// An engine whose project holds notebook "analysis" with the given cells.
FakeEngine withNotebook(List<NotebookCellDto> cells, {bool trusted = true}) {
  final e = FakeEngine();
  e.addNotebook('analysis', cells, trusted: trusted);
  return e;
}

Future<void> openAnalysis(WidgetTester tester) async {
  await tester.tap(find.byKey(key('nb-item-analysis')));
  await settle(tester);
}

String badge(WidgetTester tester, String k) => tester.widget<StatusBadge>(find.byKey(key(k))).label;

String countOf(WidgetTester tester, String id) => tester.widget<Text>(find.byKey(key('nb-count-$id'))).data!;

bool enabled(WidgetTester tester, String k) => tester.widget<ToolbarIconButton>(find.byKey(key(k))).onPressed != null;

void main() {
  testWidgets('without a project the workspace asks for one, and Ctrl+9 opens it', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpNotebooks(tester, engine, project: false);
    expect(find.text('Open a project to use notebooks'), findsOneWidget);
    scope.app.setWorkspace(Workspace.home);
    await settle(tester);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit9);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
    await settle(tester);
    expect(scope.app.workspace, Workspace.notebooks);
  });

  testWidgets('a new notebook runs Python, keeps the count, and saves itself', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpNotebooks(tester, engine);
    expect(find.text('No notebooks yet'), findsOneWidget);
    expect(find.text('Python 3.12.3'), findsOneWidget);

    await tester.tap(find.byKey(key('nb-new-empty')));
    await settle(tester);
    await tester.enterText(find.byKey(key('field-Name')), '../escape');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(noticed(scope, 'not a valid notebook name'), isTrue);
    expect(engine.notebookFiles, isEmpty);

    await tester.tap(find.byKey(key('nb-new-empty')));
    await settle(tester);
    await tester.enterText(find.byKey(key('field-Name')), 'first');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(find.byKey(key('nb-item-first')), findsOneWidget);
    expect(tester.widget<Text>(find.byKey(key('nb-title'))).data, 'first');
    expect(find.byKey(key('nb-trust-banner')), findsNothing);
    expect(badge(tester, 'nb-kernel-state'), 'No kernel');

    await tester.enterText(find.byKey(key('nb-editor-first-cell')), 'print("hello")');
    await tester.pump();
    expect(tester.widget<Text>(find.byKey(key('nb-save-state'))).data, 'Unsaved');
    await tester.tap(find.byKey(key('nb-run-first-cell')));
    await settle(tester);
    expect(find.text('hello'), findsOneWidget);
    expect(countOf(tester, 'first-cell'), '[1]');
    expect(badge(tester, 'nb-kernel-state'), 'Idle');
    expect(engine.calls.where((String c) => c.startsWith('kernelStart')), hasLength(1));

    // Shift+Enter in the editor runs the cell and adds focus to the next one.
    scope.notebooks.addCell('code');
    await settle(tester);
    final second = scope.notebooks.cells[1].id;
    await tester.enterText(find.byKey(key('nb-editor-$second')), '40 + 2');
    await tester.sendKeyDownEvent(LogicalKeyboardKey.shift);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.shift);
    await settle(tester);
    expect(countOf(tester, second), '[2]');
    expect(find.text('40 + 2'), findsNWidgets(2)); // the editor and the result
    expect(find.byKey(key('nb-elapsed-$second')), findsOneWidget);

    // The run was saved with its outputs; one kernel served both cells.
    final saved = engine.notebookFiles['notebooks/first.ipynb']!;
    expect(saved.cells.map((NotebookCellDto c) => c.executionCount), <int?>[1, 2]);
    expect(jsonDecode(saved.cells.first.outputsJson), isNotEmpty);
    expect(tester.widget<Text>(find.byKey(key('nb-save-state'))).data, 'Saved');
    expect(engine.calls.where((String c) => c.startsWith('kernelStart')), hasLength(1));

    // Leaving the project shuts the kernel down.
    await scope.app.closeProject();
    await settle(tester);
    expect(engine.kernels, isEmpty);
  });

  testWidgets('an imported notebook is read-only until it is trusted', (WidgetTester tester) async {
    final engine = FakeEngine();
    engine.importable['/downloads/shared.ipynb'] = <NotebookCellDto>[code('a', 'print("from elsewhere")')];
    final dialogs = NbDialogs()..opens.add('/downloads/shared.ipynb');
    final scope = await pumpNotebooks(tester, engine, dialogs: dialogs);

    await tester.tap(find.byKey(key('nb-import')));
    await settle(tester);
    expect(noticed(scope, 'Imported as notebooks/shared.ipynb'), isTrue);
    expect(find.byKey(key('nb-trust-banner')), findsOneWidget);
    expect(enabled(tester, 'nb-run-a'), isFalse);
    expect(enabled(tester, 'nb-run-all'), isFalse);

    // Running anyway (Ctrl+Enter) is refused without starting a kernel.
    await tester.tap(find.byKey(key('nb-editor-a')));
    await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
    await settle(tester);
    expect(noticed(scope, 'choose Trust before running it'), isTrue);
    expect(engine.kernels, isEmpty);

    // Editing and saving never trusts it.
    await tester.enterText(find.byKey(key('nb-editor-a')), 'print("edited")');
    await settle(tester);
    expect(engine.calls, contains('notebookSave:notebooks/shared.ipynb'));
    expect(scope.notebooks.trusted, isFalse);

    // Trust asks first; cancelling changes nothing.
    await tester.tap(find.byKey(key('nb-trust')));
    await settle(tester);
    expect(find.text('Trust this notebook?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(scope.notebooks.trusted, isFalse);

    await tester.tap(find.byKey(key('nb-trust')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Trust'));
    await settle(tester);
    expect(find.byKey(key('nb-trust-banner')), findsNothing);
    await tester.tap(find.byKey(key('nb-run-a')));
    await settle(tester);
    expect(find.text('edited'), findsOneWidget);

    // A second import of the same file gets a new name and is untrusted again.
    dialogs.opens.add('/downloads/shared.ipynb');
    await tester.tap(find.byKey(key('nb-import')));
    await settle(tester);
    expect(scope.notebooks.path, 'notebooks/shared 2.ipynb');
    expect(scope.notebooks.trusted, isFalse);
  });

  testWidgets('saving keeps trust for edits of trusted content only (F16)', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', 'print(1)')]);
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);
    expect(scope.notebooks.trusted, isTrue);

    // Edits of the trusted notebook stay trusted, save after save.
    await tester.enterText(find.byKey(key('nb-editor-a')), 'print(2)');
    await settle(tester);
    await tester.enterText(find.byKey(key('nb-editor-a')), 'print(3)');
    await settle(tester);
    expect(engine.calls.where((String c) => c == 'notebookSave:notebooks/analysis.ipynb'), hasLength(2));
    expect(scope.notebooks.trusted, isTrue);
    expect(engine.notebookFiles['notebooks/analysis.ipynb']!.trusted, isTrue);

    // The file is replaced by a trusted version the editor never showed (a
    // branch switch): the content the editor holds is not trusted by saving.
    final other = <NotebookCellDto>[code('a', 'print("other branch")')];
    engine.notebookFiles['notebooks/analysis.ipynb'] = NotebookDocDto(
      path: 'notebooks/analysis.ipynb',
      cells: other,
      metadataJson: '{}',
      trusted: true,
      fingerprint: FakeEngine.notebookFingerprint(other, null, null),
    );
    await tester.enterText(find.byKey(key('nb-editor-a')), 'print(4)');
    await settle(tester);
    expect(scope.notebooks.trusted, isFalse);
    expect(engine.notebookFiles['notebooks/analysis.ipynb']!.trusted, isFalse);
    expect(find.byKey(key('nb-trust-banner')), findsOneWidget);
  });

  testWidgets('SQL cells need a warehouse and show their result as a table', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('q', 'SELECT * FROM orders', type: 'sql')]);
    engine.warehouses['sales'] = FakeWarehouse();
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);

    await tester.tap(find.byKey(key('nb-run-q')));
    await settle(tester);
    expect(find.textContaining('Choose a warehouse for SQL cells'), findsOneWidget);
    expect(scope.notebooks.cell('q')!.status, 'error');
    expect(engine.kernels, isEmpty, reason: 'SQL cells do not need a kernel');

    await tester.tap(find.byKey(key('nb-warehouse')));
    await settle(tester);
    await tester.tap(find.text('sales').last);
    await settle(tester);
    expect(engine.notebookFiles['notebooks/analysis.ipynb']!.warehouse, 'sales');

    await tester.tap(find.byKey(key('nb-run-q')));
    await settle(tester);
    expect(engine.calls, contains('notebookRunSql:notebooks/analysis.ipynb:sales'));
    expect(find.text('ada'), findsOneWidget);
    expect(find.text('NULL'), findsOneWidget);
    expect(scope.notebooks.cell('q')!.status, 'ok');
  });

  testWidgets('input() is answered in the cell, and Run All stops at the first error', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[
      code('ask', 'name = input("Your name: ")'),
      code('bad', 'raise ValueError("bad value")'),
      code('after', 'print("never")'),
      code('note', '# Notes', type: 'markdown'),
    ]);
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);

    await tester.tap(find.byKey(key('nb-run-all')));
    await settle(tester);
    expect(find.text('Your name: '), findsOneWidget);
    expect(countOf(tester, 'ask'), '[*]');
    expect(countOf(tester, 'bad'), '[…]');
    expect(badge(tester, 'nb-kernel-state'), 'Busy');

    await tester.enterText(find.byKey(key('nb-input-field')), 'Ada');
    await tester.tap(find.byKey(key('nb-input-send')));
    await settle(tester);
    expect(find.text('got Ada'), findsOneWidget);
    expect(find.byKey(key('nb-input-field')), findsNothing);

    // The error is shown without terminal colour codes, and the queue stopped.
    expect(find.textContaining('ValueError: bad value'), findsOneWidget);
    expect(find.textContaining('\u001b'), findsNothing);
    expect(scope.notebooks.cell('bad')!.status, 'error');
    expect(countOf(tester, 'after'), '[ ]');
    expect(engine.calls.where((String c) => c.startsWith('kernelExecute')), hasLength(2));
    expect(badge(tester, 'nb-kernel-state'), 'Idle');
    // Markdown cells do not run and are shown rendered when not selected.
    expect(find.byKey(key('nb-run-note')), findsNothing);
  });

  testWidgets('a long cell is interrupted, a crashed kernel is reported, and restart asks first', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('slow', 'time.sleep(60)'), code('exit', 'os._exit(3)')]);
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);

    engine.kernelGate = Completer<void>();
    await tester.tap(find.byKey(key('nb-run-slow')));
    await settle(tester);
    expect(enabled(tester, 'nb-interrupt'), isTrue);
    expect(enabled(tester, 'nb-stop'), isFalse, reason: 'shut down waits for the run');
    await tester.tap(find.byKey(key('nb-interrupt')));
    await settle(tester);
    expect(find.textContaining('KeyboardInterrupt'), findsWidgets);
    expect(scope.notebooks.cell('slow')!.status, 'error');
    engine.kernelGate = null;

    // Restart is confirmed: cancelling keeps the kernel.
    final before = scope.notebooks.kernel!.id;
    await tester.tap(find.byKey(key('nb-restart')));
    await settle(tester);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(scope.notebooks.kernel!.id, before);
    await tester.tap(find.byKey(key('nb-restart')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Restart'));
    await settle(tester);
    expect(scope.notebooks.kernel!.id, isNot(before));
    expect(noticed(scope, 'Kernel restarted'), isTrue);

    // The process exits: the kernel is shown stopped and the next run starts a new one.
    await tester.tap(find.byKey(key('nb-run-exit')));
    await settle(tester);
    expect(badge(tester, 'nb-kernel-state'), 'Stopped');
    expect(noticed(scope, 'The kernel stopped (exit code 3)'), isTrue);
    final starts = engine.calls.where((String c) => c.startsWith('kernelStart')).length;
    await tester.tap(find.byKey(key('nb-run-slow')));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('kernelStart')).length, starts + 1);
    expect(badge(tester, 'nb-kernel-state'), 'Idle');

    await tester.tap(find.byKey(key('nb-stop')));
    await settle(tester);
    expect(engine.kernels, isEmpty);
    expect(badge(tester, 'nb-kernel-state'), 'No kernel');
  });

  testWidgets('a kernel that cannot start is reported, and nothing runs without Python', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', '1')]);
    engine.kernelStartError = 'ipykernel is not installed in this Python';
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);
    await tester.tap(find.byKey(key('nb-run-a')));
    await settle(tester);
    expect(noticed(scope, 'ipykernel is not installed'), isTrue);
    expect(badge(tester, 'nb-kernel-state'), 'No kernel');
    expect(countOf(tester, 'a'), '[ ]');
  });

  testWidgets('the Python interpreter is chosen by file, and cleared', (WidgetTester tester) async {
    final engine = FakeEngine();
    final dialogs = NbDialogs()..opens.addAll(<String>['/home/me/notes.txt', '/opt/py311/bin/python3']);
    final scope = await pumpNotebooks(tester, engine, dialogs: dialogs);

    await tester.tap(find.byKey(key('nb-python-choose')));
    await settle(tester);
    await tester.tap(find.byKey(key('nb-python-pick')));
    await settle(tester);
    expect(noticed(scope, 'is not a Python interpreter'), isTrue);

    await tester.tap(find.byKey(key('nb-python-choose')));
    await settle(tester);
    await tester.tap(find.byKey(key('nb-python-pick')));
    await settle(tester);
    expect(find.text('/opt/py311/bin/python3'), findsOneWidget);
    expect(find.text('chosen in this app'), findsOneWidget);

    await tester.tap(find.byKey(key('nb-python-choose')));
    await settle(tester);
    await tester.tap(find.text('Clear Choice'));
    await settle(tester);
    expect(find.text('Not ready'), findsOneWidget);
    expect(find.textContaining('No Python is set up'), findsOneWidget);
    expect(enabled(tester, 'nb-env-new'), isFalse);
    expect(engine.calls, contains('pythonSetInterpreter:null'));
  });

  testWidgets('network access for Python is blocked and allowed, and offline mode keeps it blocked', (WidgetTester tester) async {
    final engine = FakeEngine();
    await pumpNotebooks(tester, engine);
    expect(find.text('Network: kernels may reach the network'), findsOneWidget);

    await tester.tap(find.byKey(key('nb-python-network')));
    await settle(tester);
    expect(engine.calls, contains('pythonSetBlockNetwork:true'));
    expect(find.text('Network: blocked for kernels and the programs they start'), findsOneWidget);

    // Offline mode blocks it whatever the switch says.
    engine.pythonOffline = true;
    await tester.tap(find.byKey(key('nb-python-network')));
    await settle(tester);
    expect(engine.calls, contains('pythonSetBlockNetwork:false'));
    expect(find.text('Network: blocked for kernels and the programs they start (offline mode)'), findsOneWidget);
  });

  test('the network label says when the block cannot be enforced', () {
    const py = PythonStatusDto(
      source: 'configured',
      limitsEnforced: true,
      networkBlocked: true,
      networkBlockSetting: false,
      networkBlockAvailable: false,
    );
    expect(
      networkLabel(py),
      'Network: must be blocked (offline mode), which this operating system cannot enforce yet, so kernels will not start',
    );
  });

  testWidgets('kernel memory and processor time limits are set, checked and cleared', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpNotebooks(tester, engine);
    expect(find.text('Kernels have no memory or processor time limit'), findsOneWidget);

    Future<void> setLimits(String memory, String cpu) async {
      await tester.tap(find.byKey(key('nb-python-limits')));
      await settle(tester);
      await tester.enterText(find.byKey(key('nb-limit-memory')), memory);
      await tester.enterText(find.byKey(key('nb-limit-cpu')), cpu);
      await tester.tap(find.byKey(key('nb-limit-save')));
      await settle(tester);
    }

    await setLimits('2048', '600');
    expect(engine.calls, contains('pythonSetLimits:2048:600'));
    expect(find.text('Kernel limits: memory 2048 MiB · processor time 600 s'), findsOneWidget);

    await setLimits('lots', '');
    expect(noticed(scope, 'Limits need whole numbers'), isTrue);
    await setLimits('100', '');
    expect(noticed(scope, 'between 512 MiB and 4 TiB'), isTrue);
    expect(find.text('Kernel limits: memory 2048 MiB · processor time 600 s'), findsOneWidget);

    await setLimits('', '');
    expect(engine.calls, contains('pythonSetLimits:null:null'));
    expect(find.text('Kernels have no memory or processor time limit'), findsOneWidget);
  });

  testWidgets('environments are created, get offline packages, export and are moved aside', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', '1')]);
    final dialogs = NbDialogs();
    final scope = await pumpNotebooks(tester, engine, dialogs: dialogs);

    await tester.tap(find.byKey(key('nb-env-new')));
    await settle(tester);
    await tester.enterText(find.byKey(key('field-Name')), 'etl');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(find.byKey(key('nb-env-etl')), findsOneWidget);
    expect(engine.calls, contains('pythonEnvCreate:etl:true'));

    // Packages: a wheel, then a requirements file with a folder of wheels.
    await tester.tap(find.byKey(key('nb-env-packages-etl')));
    await settle(tester);
    expect(find.text('7.4.0 · from the base Python'), findsOneWidget);
    expect(find.byKey(key('nb-pkg-remove-pip')), findsNothing);
    dialogs.opens.add('/wheels/polars-1.20.0-py3-none-any.whl');
    await tester.tap(find.byKey(key('nb-pkg-wheel')));
    await settle(tester);
    expect(find.byKey(key('nb-pkg-polars')), findsOneWidget);
    dialogs.opens.add('/wheels/requirements.txt');
    dialogs.folders.add('/wheels');
    await tester.tap(find.byKey(key('nb-pkg-requirements')));
    await settle(tester);
    expect(engine.calls, contains('pythonEnvInstall:etl::/wheels/requirements.txt:/wheels'));
    dialogs.saves.add('/exports/requirements.txt');
    await tester.tap(find.byKey(key('nb-pkg-export')));
    await settle(tester);
    expect(engine.calls, contains('pythonEnvExport:etl:/exports/requirements.txt'));

    await tester.tap(find.byKey(key('nb-pkg-remove-polars')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(find.byKey(key('nb-pkg-polars')), findsNothing);
    await tester.tap(find.text('Close'));
    await settle(tester);

    // The notebook uses the environment; its kernel starts in it.
    await openAnalysis(tester);
    await tester.tap(find.byKey(key('nb-environment')));
    await settle(tester);
    await tester.tap(find.text('etl').last);
    await settle(tester);
    await tester.tap(find.byKey(key('nb-run-a')));
    await settle(tester);
    expect(engine.calls, contains('kernelStart:notebooks/analysis.ipynb:etl'));

    // Removing it confirms, stops the kernel and returns the notebook to the base Python.
    await tester.tap(find.byKey(key('nb-env-remove-etl')));
    await settle(tester);
    expect(find.textContaining('Nothing is erased'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(engine.pythonEnvsByName, isEmpty);
    expect(scope.notebooks.environment, isNull);
    expect(engine.kernels, isEmpty);
    expect(noticed(scope, 'python-envs/.deleted/etl'), isTrue);
  });

  testWidgets('parameters are a JSON object kept in the notebook metadata', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', 'hds.output(rows=3)')]);
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);

    await tester.tap(find.byKey(key('nb-params')));
    await settle(tester);
    await tester.enterText(find.byKey(key('nb-params-json')), '[1, 2]');
    await tester.tap(find.byKey(key('nb-params-save')));
    await settle(tester);
    expect(find.textContaining('must be a JSON object'), findsOneWidget);
    await tester.enterText(find.byKey(key('nb-params-json')), '{"day": "2026-12-19"');
    await tester.tap(find.byKey(key('nb-params-save')));
    await settle(tester);
    expect(find.textContaining('Not valid JSON'), findsOneWidget);
    await tester.enterText(find.byKey(key('nb-params-json')), '{"day": "2026-12-19"}');
    await tester.tap(find.byKey(key('nb-params-save')));
    await settle(tester);
    expect(find.byKey(key('nb-params-json')), findsNothing);
    final meta = jsonDecode(engine.notebookFiles['notebooks/analysis.ipynb']!.metadataJson) as Map<String, Object?>;
    expect((meta['hds']! as Map<String, Object?>)['parameters'], <String, Object?>{'day': '2026-12-19'});

    // The run passes them to the kernel, and values from hds.output are shown.
    await tester.tap(find.byKey(key('nb-run-a')));
    await settle(tester);
    expect(find.byKey(key('nb-run-outputs')), findsOneWidget);
    expect(find.text('hds.output: rows=3'), findsOneWidget);
    expect(scope.notebooks.parametersJson, contains('2026-12-19'));
  });

  testWidgets('cells are added, retyped, moved and deleted; removing a notebook asks first', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', '1'), code('b', '2')]);
    final scope = await pumpNotebooks(tester, engine);
    await openAnalysis(tester);
    final nb = scope.notebooks;

    await tester.tap(find.byKey(key('nb-down-a')));
    await settle(tester);
    expect(nb.cells.map((NbCell c) => c.id), <String>['b', 'a']);
    expect(enabled(tester, 'nb-up-b'), isFalse);

    await tester.tap(find.byKey(key('nb-add-sql')));
    await settle(tester);
    expect(nb.cells, hasLength(3));
    final added = nb.selectedId!;
    expect(nb.cell(added)!.type, 'sql');

    await tester.tap(find.byKey(key('nb-type-a')));
    await settle(tester);
    await tester.tap(find.text('Text').last);
    await settle(tester);
    expect(nb.cell('a')!.type, 'markdown');
    expect(find.byKey(key('nb-run-a')), findsNothing);

    expect(find.text('3 cells'), findsOneWidget, reason: 'the list follows saves');
    await tester.tap(find.byKey(key('nb-delete-cell-$added')));
    await settle(tester);
    expect(nb.cells, hasLength(2));
    expect(find.text('2 cells'), findsOneWidget);
    final saved = engine.notebookFiles['notebooks/analysis.ipynb']!;
    expect(saved.cells.map((NotebookCellDto c) => '${c.id}:${c.cellType}'), <String>['b:code', 'a:markdown']);

    await tester.tap(find.byKey(key('nb-delete-analysis')));
    await settle(tester);
    expect(find.textContaining('notebooks/.history'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.notebookFiles, hasLength(1));
    await tester.tap(find.byKey(key('nb-delete-analysis')));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(engine.notebookFiles, isEmpty);
    expect(nb.path, isNull);
    expect(find.text('No notebooks yet'), findsOneWidget);
  });

  testWidgets('HTML outputs are never rendered', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[
      NotebookCellDto(
        id: 'h',
        cellType: 'code',
        source: 'display(HTML(...))',
        executionCount: 4,
        outputsJson: jsonEncode(<Map<String, Object?>>[
          <String, Object?>{
            'output_type': 'display_data',
            'data': <String, Object?>{'text/html': '<script>alert(1)</script>'},
            'metadata': <String, Object?>{},
          },
        ]),
        metadataJson: '{}',
      ),
    ], trusted: false);
    await pumpNotebooks(tester, engine);
    await openAnalysis(tester);
    expect(countOf(tester, 'h'), '[4]');
    expect(find.textContaining('<script>'), findsNothing);
    expect(find.textContaining('HTML output is not shown'), findsOneWidget);
  });

  testWidgets('the editor fits a small window with long names', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', '1')]);
    engine.addNotebook('a notebook with a rather long name for the toolbar', <NotebookCellDto>[code('b', '2')]);
    engine.warehouses['a-warehouse-with-a-long-name'] = FakeWarehouse();
    await engine.pythonEnvCreate('an-environment-with-a-long-name', inherit: true);
    final scope = await pumpNotebooks(tester, engine, size: const Size(1280, 720));
    await scope.notebooks.open('notebooks/a notebook with a rather long name for the toolbar.ipynb');
    await settle(tester);
    await scope.notebooks.setEnvironment('an-environment-with-a-long-name');
    scope.notebooks.setWarehouse('a-warehouse-with-a-long-name');
    await settle(tester);
    expect(tester.takeException(), isNull);
    expect(find.byKey(key('nb-kernel-state')), findsOneWidget);
  });

  test('inline Markdown: bold, italic, code and inert links; underscores stay', () {
    const mono = TextStyle(fontFamily: 'mono');
    final span = markdownInline(
      'Read **orders** from *sales* with `hds.table` in snake_case_names, see [docs](https://example.org).',
      null,
      mono,
      Colors.grey,
    );
    final parts = <(String, TextStyle?)>[for (final c in span.children!) ((c as TextSpan).text!, c.style)];
    expect(
      parts.map(((String, TextStyle?) p) => p.$1).join(),
      'Read orders from sales with hds.table in snake_case_names, see docs (https://example.org).',
    );
    expect(parts.firstWhere(((String, TextStyle?) p) => p.$1 == 'orders').$2!.fontWeight, FontWeight.w600);
    expect(parts.firstWhere(((String, TextStyle?) p) => p.$1 == 'sales').$2!.fontStyle, FontStyle.italic);
    expect(parts.firstWhere(((String, TextStyle?) p) => p.$1 == 'hds.table').$2!.fontFamily, 'mono');
    expect(parts.firstWhere(((String, TextStyle?) p) => p.$1 == 'docs').$2!.decoration, TextDecoration.underline);
    expect(
      markdownInline('2 * 3 * 4', null, mono, Colors.grey).children!.single,
      isA<TextSpan>().having((TextSpan t) => t.text, 'text', '2 * 3 * 4'),
    );
  });

  testWidgets('a Markdown cell is rendered when not selected', (WidgetTester tester) async {
    final engine = withNotebook(<NotebookCellDto>[code('a', '1'), code('m', '# Title\nSome **bold** words', type: 'markdown')]);
    await pumpNotebooks(tester, engine);
    await openAnalysis(tester);
    expect(find.byKey(key('nb-editor-m')), findsNothing);
    expect(find.text('Title'), findsOneWidget);
    expect(find.text('Some bold words', findRichText: true), findsOneWidget);
    await tester.tap(find.text('Title'));
    await settle(tester);
    expect(find.byKey(key('nb-editor-m')), findsOneWidget);
  });
}
