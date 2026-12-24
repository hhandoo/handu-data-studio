import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/scope.dart';
import 'package:handu_forge/src/catalog/catalog_controller.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:material_ui/material_ui.dart';

import 'catalog_test.dart' show customersKey, key, noticed, ordersKey, pumpCatalog, select, withCatalog;
import 'fake_engine.dart';
import 'prep_test.dart' show settle;

Future<AppScope> pumpQuality(WidgetTester tester, FakeEngine engine) async {
  final scope = await pumpCatalog(tester, engine);
  await tester.tap(find.text('Quality'));
  await settle(tester);
  expect(scope.catalog.view, CatalogView.quality);
  return scope;
}

QualityRuleDto rule(
  String id,
  String asset,
  String name,
  String kind, {
  String column = '',
  String sql = '',
  String code = '',
  String severity = 'failure',
}) => QualityRuleDto(
  id: id,
  asset: asset,
  name: name,
  description: '',
  kind: kind,
  column: column,
  columns: const <String>[],
  valueType: 'integer',
  values: const <String>[],
  pattern: '',
  refAsset: '',
  refColumns: const <String>[],
  maxAgeHours: 24,
  expectedColumns: const <QualityExpectedColumnDto>[],
  allowExtra: false,
  tolerancePercent: 0,
  sql: sql,
  code: code,
  severity: severity,
  enabled: true,
  updatedAt: '2026-12-20T09:00:00.000Z',
  approved: false,
);

Finder inRule(String id, Finder f) => find.descendant(of: find.byKey(key('q-rule-$id')), matching: f);

Future<void> ruleAction(WidgetTester tester, String id, String action) async {
  await tester.tap(find.byKey(key('q-rule-menu-$id')));
  await settle(tester);
  await tester.tap(find.byKey(key('q-rule-$action-$id')));
  await settle(tester);
}

void main() {
  testWidgets('a rule is added to a table, checked, and its failing rows shown with sensitive values hidden', (WidgetTester tester) async {
    final engine = withCatalog();
    final scope = await pumpQuality(tester, engine);
    expect(find.byKey(key('q-empty')), findsOneWidget);
    expect(engine.calls, contains('qualityRules:*'));

    // Choose the table, then fill in the rule; what is wrong shows in the dialog.
    await tester.tap(find.byKey(key('q-add-empty')));
    await settle(tester);
    expect(find.byKey(key('q-pick-$ordersKey')), findsOneWidget);
    expect(find.byKey(key('q-pick-$customersKey')), findsOneWidget);
    await tester.tap(find.byKey(key('q-pick-$ordersKey')));
    await tester.pump();
    await tester.tap(find.byKey(key('q-pick-confirm')));
    await settle(tester);
    expect(find.text('New rule for orders'), findsOneWidget);
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    expect(find.descendant(of: find.byKey(key('q-rule-error')), matching: find.text('give the rule a name')), findsOneWidget);
    await tester.enterText(find.byKey(key('q-rule-name')), 'Every order has an email');
    // The catalogue's columns are offered.
    await tester.tap(find.byKey(key('q-rule-column-menu')));
    await settle(tester);
    await tester.tap(find.text('email  ·  VARCHAR').last);
    await settle(tester);
    expect(find.widgetWithText(TextField, 'email'), findsOneWidget);
    await tester.enterText(find.byKey(key('q-rule-max-failed')), 'x');
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    expect(find.textContaining('whole number'), findsOneWidget);
    await tester.enterText(find.byKey(key('q-rule-max-failed')), '');
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    expect(find.byKey(key('q-rule-save')), findsNothing);
    expect(noticed(scope, 'Saved the rule "Every order has an email"'), isTrue);
    expect(engine.qualityRuleMap['every-order-has-an-email']!.column, 'email');
    expect(inRule('every-order-has-an-email', find.text('Not run')), findsOneWidget);
    expect(find.byKey(key('q-card-$ordersKey')), findsOneWidget);
    expect(find.text('No run yet.'), findsOneWidget);

    // Run: the failing row is shown, its email hidden.
    engine.qualityOutcomes['every-order-has-an-email'] = const FakeQualityOutcome(
      status: 'failed',
      checked: 4,
      failed: 1,
      observed: '1 of 4 rows have no email',
      sample: QualitySampleDto(
        columns: <String>['id', 'email', 'amount'],
        rows: <List<String?>>[
          <String?>['3', null, '12.5'],
        ],
        masked: <String>['email'],
      ),
    );
    await tester.tap(find.byKey(key('q-run')));
    await settle(tester);
    expect(engine.calls, contains('qualityRun:*:'));
    expect(noticed(scope, 'Checked 1 rule(s): 0 passed, 1 failed'), isTrue);
    expect(inRule('every-order-has-an-email', find.text('Failed')), findsOneWidget);
    expect(find.byKey(key('q-observed-every-order-has-an-email')), findsOneWidget);
    expect(find.byKey(key('q-sample-every-order-has-an-email')), findsOneWidget);
    expect(find.byIcon(Icons.lock_outline), findsOneWidget);
    expect(find.text('NULL'), findsOneWidget);
    expect(find.byKey(key('q-trend')), findsOneWidget);
    expect(find.byKey(key('q-last-run')), findsOneWidget);

    // The table's own page: its score and a run of its rules only.
    await tester.tap(find.byKey(key('q-card-$ordersKey')));
    await settle(tester);
    expect(find.byKey(key('q-score')), findsOneWidget);
    expect(find.text('Score 0%'), findsOneWidget);
    expect(find.text('Run Checks of orders'), findsOneWidget);

    // Warning instead of failing: the next run warns.
    await ruleAction(tester, 'every-order-has-an-email', 'edit');
    await tester.tap(find.text('Warn'));
    await tester.pump();
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    expect(engine.qualityRuleMap['every-order-has-an-email']!.severity, 'warning');
    // Changed since its last run: not run.
    expect(inRule('every-order-has-an-email', find.text('Not run')), findsOneWidget);
    await ruleAction(tester, 'every-order-has-an-email', 'run');
    expect(engine.calls, contains('qualityRun:*:every-order-has-an-email'));
    expect(inRule('every-order-has-an-email', find.text('Warning')), findsOneWidget);

    // Its history, newest first.
    await ruleAction(tester, 'every-order-has-an-email', 'history');
    expect(find.byKey(key('q-history')), findsOneWidget);
    expect(find.descendant(of: find.byKey(key('q-history')), matching: find.text('1 of 4 rows have no email')), findsNWidgets(2));
    await tester.tap(find.text('Close'));
    await settle(tester);

    // Removing asks first.
    await ruleAction(tester, 'every-order-has-an-email', 'delete');
    expect(find.text('Remove the rule "Every order has an email"?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await settle(tester);
    expect(engine.qualityRuleMap, isEmpty);
    expect(find.byKey(key('q-empty')), findsOneWidget);
  });

  testWidgets('custom SQL changed elsewhere runs only once its query is read and approved', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.qualityRuleMap['no-negatives'] = rule(
      'no-negatives',
      ordersKey,
      'No negative amounts',
      'custom_sql',
      sql: 'SELECT * FROM main.orders WHERE amount < 0',
    );
    await pumpQuality(tester, engine);
    expect(find.byKey(key('q-approve-no-negatives')), findsOneWidget);

    await tester.tap(find.byKey(key('q-run')));
    await settle(tester);
    expect(inRule('no-negatives', find.text('Skipped')), findsOneWidget);

    await tester.tap(find.byKey(key('q-approve-no-negatives')));
    await settle(tester);
    expect(
      find.descendant(of: find.byKey(key('q-approve-sql')), matching: find.text('SELECT * FROM main.orders WHERE amount < 0')),
      findsOneWidget,
    );
    await tester.tap(find.byKey(key('q-approve-confirm')));
    await settle(tester);
    expect(engine.calls, contains('qualityApprove:no-negatives'));
    expect(find.byKey(key('q-approve-no-negatives')), findsNothing);
    await tester.tap(find.byKey(key('q-run')));
    await settle(tester);
    expect(inRule('no-negatives', find.text('Passed')), findsOneWidget);
  });

  testWidgets('turning a shared rule off and on approves none of its code (C8)', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.qualityRuleMap['shared'] = rule(
      'shared',
      ordersKey,
      'Shared check',
      'custom_python',
      code: 'def check(df):\n    import os\n    return 0\n',
    );
    await pumpQuality(tester, engine);
    expect(find.byKey(key('q-approve-shared')), findsOneWidget);
    for (final _ in <int>[0, 1]) {
      await ruleAction(tester, 'shared', 'toggle');
    }
    expect(engine.qualityRuleMap['shared']!.enabled, isTrue);
    expect(engine.qualityApprovedSql, isNot(contains('shared')), reason: 'toggling is not a review');
    expect(engine.calls.where((String c) => c.startsWith('qualitySaveRule:')), isEmpty);
    expect(find.byKey(key('q-approve-shared')), findsOneWidget);
  });

  testWidgets('Approve approves the code that was shown, not a change that arrived since (F38)', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.qualityRuleMap['shared'] = rule(
      'shared',
      ordersKey,
      'Shared check',
      'custom_sql',
      sql: 'SELECT * FROM main.orders WHERE amount < 0',
    );
    final scope = await pumpQuality(tester, engine);
    await tester.tap(find.byKey(key('q-approve-shared')));
    await settle(tester);
    expect(find.descendant(of: find.byKey(key('q-approve-sql')), matching: find.textContaining('amount < 0')), findsOneWidget);
    // A synced change lands while the dialog is open.
    engine.qualityRuleMap['shared'] = rule('shared', ordersKey, 'Shared check', 'custom_sql', sql: 'SELECT * FROM main.orders');
    await tester.tap(find.byKey(key('q-approve-confirm')));
    await settle(tester);
    expect(engine.qualityApprovedSql, isNot(contains('shared')));
    expect(noticed(scope, 'changed in the project since it was shown'), isTrue);
    expect(find.byKey(key('q-approve-shared')), findsOneWidget);
  });

  testWidgets('a Python rule is written, saved as approved, and re-approved after a change elsewhere', (WidgetTester tester) async {
    final engine = withCatalog();
    await pumpQuality(tester, engine);
    await tester.tap(find.byKey(key('q-add-empty')));
    await settle(tester);
    await tester.tap(find.byKey(key('q-pick-$ordersKey')));
    await tester.pump();
    await tester.tap(find.byKey(key('q-pick-confirm')));
    await settle(tester);
    await tester.enterText(find.byKey(key('q-rule-name')), 'No negative amounts');
    await tester.tap(find.byKey(key('q-rule-kind')));
    await settle(tester);
    expect(find.text('Custom Python (planned)'), findsNothing);
    await tester.tap(find.text('Custom Python').last);
    await settle(tester);
    // It starts from a template that defines check(df), and a share threshold applies.
    expect(find.textContaining('def check(df):'), findsOneWidget);
    expect(find.byKey(key('q-rule-max-percent')), findsOneWidget);
    await tester.enterText(find.byKey(key('q-rule-code')), 'print(1)');
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    expect(find.textContaining('must define check(df)'), findsOneWidget);
    await tester.enterText(find.byKey(key('q-rule-code')), 'def check(df):\n    return df[df.amount < 0]\n');
    await tester.tap(find.byKey(key('q-rule-save')));
    await settle(tester);
    final saved = engine.qualityRuleMap['no-negative-amounts']!;
    expect((saved.kind, saved.code), ('custom_python', 'def check(df):\n    return df[df.amount < 0]\n'));
    expect(find.byKey(key('q-approve-no-negative-amounts')), findsNothing, reason: 'saving it here approves it');

    // Changed elsewhere (a pull): skipped until the new code is read and approved.
    engine.qualityRuleMap['no-negative-amounts'] = rule(
      'no-negative-amounts',
      ordersKey,
      'No negative amounts',
      'custom_python',
      code: 'def check(df):\n    import os\n    return 0\n',
    );
    await tester.tap(find.byKey(key('q-run')));
    await settle(tester);
    expect(inRule('no-negative-amounts', find.text('Skipped')), findsOneWidget);
    await tester.tap(find.byKey(key('q-approve-no-negative-amounts')));
    await settle(tester);
    expect(find.text('Approve the Python of "No negative amounts"?'), findsOneWidget);
    expect(find.descendant(of: find.byKey(key('q-approve-sql')), matching: find.textContaining('import os')), findsOneWidget);
    await tester.tap(find.byKey(key('q-approve-confirm')));
    await settle(tester);
    expect(engine.calls, contains('qualityApprove:no-negative-amounts'));
    await tester.tap(find.byKey(key('q-run')));
    await settle(tester);
    expect(inRule('no-negative-amounts', find.text('Passed')), findsOneWidget);
  });

  testWidgets('a running check can be stopped, and the Assets view opens a table\'s rules', (WidgetTester tester) async {
    final engine = withCatalog();
    engine.qualityRuleMap['ids'] = rule('ids', ordersKey, 'Ids present', 'not_null', column: 'id');
    engine.qualityRuleMap['emails'] = rule('emails', customersKey, 'Emails present', 'not_null', column: 'email');
    final scope = await pumpCatalog(tester, engine);

    // From an asset's page.
    await select(tester, customersKey);
    await tester.tap(find.byKey(key('cat-show-quality')));
    await settle(tester);
    expect(scope.catalog.view, CatalogView.quality);
    expect(scope.catalog.quality.selected, customersKey);
    expect(find.byKey(key('q-rule-emails')), findsOneWidget);
    expect(find.byKey(key('q-rule-ids')), findsNothing);
    await tester.tap(find.byKey(key('q-card-all')));
    await settle(tester);
    expect(find.byKey(key('q-rule-ids')), findsOneWidget);

    // Stop.
    final gate = Completer<void>();
    engine.qualityGate = gate;
    await tester.tap(find.byKey(key('q-run')));
    await tester.pump();
    expect(find.byKey(key('q-stop')), findsOneWidget);
    expect(find.text('Checking every table…'), findsOneWidget);
    await tester.tap(find.byKey(key('q-stop')));
    await tester.pump();
    expect(engine.calls, contains('qualityCancel'));
    expect(find.text('Stopping after the rule being checked…'), findsOneWidget);
    gate.complete();
    await settle(tester);
    expect(noticed(scope, 'Stopped 0 rule(s)'), isTrue);
    expect(find.byKey(key('q-run')), findsOneWidget);

    // Back to the asset.
    await tester.tap(find.byKey(key('q-card-$ordersKey')));
    await settle(tester);
    await tester.tap(find.byKey(key('q-open-asset')));
    await settle(tester);
    expect(scope.catalog.view, CatalogView.assets);
    expect(scope.catalog.selectedKey, ordersKey);

    // Another project starts from nothing.
    await scope.app.closeProject();
    await settle(tester);
    expect(scope.catalog.quality.rules, isEmpty);
    expect(scope.catalog.quality.selected, isNull);
  });
}
