import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/app/app.dart';
import 'package:handu_data_studio/src/app/app_controller.dart';
import 'package:handu_data_studio/src/app/scope.dart';
import 'package:handu_data_studio/src/engine/engine.dart';
import 'package:handu_data_studio/src/shell/shell.dart';
import 'package:handu_data_studio/src/source_control/source_control_controller.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';
import 'prep_test.dart' show QueueDialogs, settle;

Future<AppScope> pumpScm(WidgetTester tester, FakeEngine engine, {bool project = true}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduDataStudio(engine: engine, checkUpdatesOnLaunch: false, healthCheckInterval: null, dialogs: QueueDialogs()));
  await tester.pumpAndSettle();
  final scope = AppScope.of(tester.element(find.byType(Shell)));
  if (project) {
    await scope.app.createProject('/home/projects', 'Demo');
  }
  scope.app.setWorkspace(Workspace.sourceControl);
  await settle(tester);
  return scope;
}

ValueKey<String> key(String k) => ValueKey<String>(k);

/// A versioned project with a name and email set and one commit.
FakeEngine versioned() {
  final e = FakeEngine()
    ..gitRepo = true
    ..gitName = 'Ada'
    ..gitEmail = 'ada@example.com';
  e.gitHead['project.json'] = '{"name": "Demo"}';
  e.gitCommits.add(
    GitCommitDto(
      id: 'a' * 40,
      shortId: 'aaaaaaa',
      summary: 'Start',
      message: 'Start',
      author: 'Ada',
      email: 'ada@example.com',
      time: '2026-12-19T09:00:00Z',
      parents: const <String>[],
    ),
  );
  return e;
}

Future<void> fill(WidgetTester tester, String field, String text) async {
  await tester.enterText(find.byKey(key('field-$field')), text);
  await tester.pump();
}

bool noticed(AppScope scope, String part) => scope.app.notifications.records.any((r) => r.notice.message.contains(part));

void main() {
  testWidgets('source control needs a project, then offers to start version control', (WidgetTester tester) async {
    final engine = FakeEngine();
    final scope = await pumpScm(tester, engine, project: false);
    expect(find.text('Source control works on a project'), findsOneWidget);
    expect(find.byKey(key('scm-clone')), findsOneWidget);

    await scope.app.createProject('/home/projects', 'Demo');
    await settle(tester);
    expect(find.text('This project is not under version control'), findsOneWidget);
    await tester.tap(find.byKey(key('scm-init')));
    await settle(tester);
    expect(engine.calls, contains('gitInit:main'));
    expect(find.byKey(key('scm-branch-button')), findsOneWidget);
    // No identity yet: the banner asks for one, and commit is unavailable.
    expect(find.byKey(key('scm-identity-banner')), findsOneWidget);
    await tester.tap(find.byKey(key('scm-set-identity')));
    await settle(tester);
    await fill(tester, 'Name', 'Ada');
    await fill(tester, 'Email', 'ada@example.com');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(engine.calls, contains('gitSetIdentity:Ada:ada@example.com'));
    expect(find.byKey(key('scm-identity-banner')), findsNothing);
    // The new .gitignore shows as an untracked change.
    expect(find.byKey(key('scm-file-work-.gitignore')), findsOneWidget);
  });

  testWidgets('changes are staged, diffed, discarded with confirmation and committed', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitWork['project.json'] = '{"name": "Sales"}';
    engine.gitWork['queries/top.sql'] = 'select 1;';
    final scope = await pumpScm(tester, engine);
    expect(find.text('Changes 2'), findsOneWidget);

    // Select a file: its working-copy diff shows.
    await tester.tap(find.byKey(key('scm-file-work-project.json')));
    await settle(tester);
    expect(find.byKey(key('text-diff')), findsOneWidget);
    expect(find.text('{"name": "Sales"}'), findsOneWidget);

    // Discard asks first; cancelling keeps the change.
    await tester.tap(find.byKey(key('scm-discard-project.json')));
    await settle(tester);
    expect(find.text('Discard changes to project.json?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('gitDiscard')), isEmpty);
    // New files cannot be discarded from here.
    expect(find.byKey(key('scm-discard-queries/top.sql')), findsNothing);

    await tester.tap(find.byKey(key('scm-stage-queries/top.sql')));
    await settle(tester);
    expect(find.byKey(key('scm-file-staged-queries/top.sql')), findsOneWidget);
    // Commit needs a message.
    expect(tester.widget<FilledButton>(find.byKey(key('scm-commit'))).onPressed, isNull);
    await tester.enterText(find.byKey(key('scm-commit-message')), 'Add the top query');
    await tester.pump();
    await tester.tap(find.byKey(key('scm-commit')));
    await settle(tester);
    expect(engine.calls, contains('gitCommit:Add the top query:false'));
    expect(engine.gitCommits.first.summary, 'Add the top query');
    expect(noticed(scope, 'Add the top query'), isTrue);
    // The message box is cleared, and the other change remains.
    expect(tester.widget<TextField>(find.byKey(key('scm-commit-message'))).controller!.text, isEmpty);
    expect(find.byKey(key('scm-file-work-project.json')), findsOneWidget);

    await tester.tap(find.byKey(key('scm-discard-project.json')));
    await settle(tester);
    await tester.tap(find.text('Discard'));
    await settle(tester);
    expect(engine.calls, contains('gitDiscard:project.json'));
    expect(find.text('No changes'), findsOneWidget);
  });

  testWidgets('the scanner stops secret files and asks about warnings', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitWork['deploy.key'] = 'secret';
    engine.gitWork['conn.txt'] = 'password=hunter2';
    final scope = await pumpScm(tester, engine);

    await tester.tap(find.byKey(key('scm-stage-all')));
    await settle(tester);
    await tester.enterText(find.byKey(key('scm-commit-message')), 'Config');
    await tester.pump();
    await tester.tap(find.byKey(key('scm-commit')));
    await settle(tester);
    expect(find.text('The commit was stopped'), findsOneWidget);
    expect(find.byKey(key('commit-anyway')), findsNothing, reason: 'blocking findings cannot be overridden');
    expect(find.textContaining('hunter2'), findsNothing, reason: 'findings never show the secret');
    await tester.tap(find.text('Close'));
    await settle(tester);
    expect(engine.gitCommits.length, 1);

    // Without the key file only a warning remains, which can be accepted.
    await tester.tap(find.byKey(key('scm-unstage-deploy.key')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-commit')));
    await settle(tester);
    expect(find.text('Check these before committing'), findsOneWidget);
    await tester.tap(find.byKey(key('commit-anyway')));
    await settle(tester);
    expect(engine.calls, contains('gitCommit:Config:true'));
    expect(engine.gitCommits.first.summary, 'Config');
    expect(scope.sourceControl.message, isEmpty);
  });

  testWidgets('a push is reviewed first, warnings need a tick, and offline mode blocks it', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitHead['conn.txt'] = 'password=x';
    engine.gitRemoteRows.add(
      const GitRemoteDto(name: 'origin', url: 'https://git.example.com/team/demo.git', local: false, hasToken: false),
    );
    engine.gitAhead = 1;
    final scope = await pumpScm(tester, engine);

    await tester.tap(find.byKey(key('scm-push')));
    await settle(tester);
    expect(find.text('Review push'), findsOneWidget);
    expect(find.text('https://git.example.com/team/demo.git'), findsOneWidget);
    expect(find.textContaining('aaaaaaa  Start'), findsOneWidget);
    expect(tester.widget<FilledButton>(find.byKey(key('push-confirm'))).onPressed, isNull);
    await tester.tap(find.byKey(key('push-accept-warnings')));
    await tester.pump();
    await tester.tap(find.byKey(key('push-confirm')));
    await settle(tester);
    expect(engine.calls, contains('gitPush:origin:main:true'));
    expect(noticed(scope, 'Pushed main to origin'), isTrue);

    // Offline: the review says why and the push button stays off.
    engine.network = const NetworkSettingsDto(offlineMode: true, blockDatabaseConnections: false, updateChecksEnabled: false);
    engine.gitAhead = 1;
    await tester.tap(find.byKey(key('scm-push')));
    await settle(tester);
    expect(find.byKey(key('push-blocked')), findsOneWidget);
    expect(find.textContaining('Offline mode is on'), findsOneWidget);
    expect(tester.widget<FilledButton>(find.byKey(key('push-confirm'))).onPressed, isNull);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.calls.where((String c) => c.startsWith('gitPush:')).length, 1);

    // Fetch offline reports the policy's refusal.
    await tester.tap(find.byKey(key('scm-fetch')));
    await settle(tester);
    expect(noticed(scope, 'offline mode'), isTrue);
  });

  testWidgets('a merge conflict is shown side by side and resolved, or the merge is aborted', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitLocalBranches.add('conflicting');
    final scope = await pumpScm(tester, engine);

    await tester.tap(find.byKey(key('scm-view-branches')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-branch-menu-conflicting')));
    await settle(tester);
    await tester.tap(find.text('Merge into main'));
    await settle(tester);
    expect(scope.sourceControl.view, ScmView.changes);
    expect(find.byKey(key('scm-merge-banner')), findsOneWidget);
    expect(noticed(scope, 'conflict'), isTrue);

    await tester.tap(find.byKey(key('scm-file-work-models/sales.json')));
    await settle(tester);
    expect(find.byKey(key('conflict-view')), findsOneWidget);
    expect(find.text('{"tables": ["customers"]}'), findsOneWidget);
    expect(find.text('{"tables": ["orders"]}'), findsOneWidget);
    // Commit waits for the conflict.
    await tester.enterText(find.byKey(key('scm-commit-message')), 'Merge conflicting');
    await tester.pump();
    expect(tester.widget<FilledButton>(find.byKey(key('scm-commit'))).onPressed, isNull);

    // Taking a side discards the other one: it is confirmed first.
    await tester.tap(find.byKey(key('scm-resolve-theirs')));
    await settle(tester);
    expect(find.text('Take their version?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(engine.calls, isNot(contains('gitResolve:models/sales.json:theirs')));
    await tester.tap(find.byKey(key('scm-resolve-theirs')));
    await settle(tester);
    await tester.tap(find.text('Take Theirs').last);
    await settle(tester);
    expect(engine.calls, contains('gitResolve:models/sales.json:theirs'));
    expect(find.textContaining('all conflicts are resolved'), findsOneWidget);
    await tester.tap(find.byKey(key('scm-commit')));
    await settle(tester);
    expect(engine.gitCommits.first.parents.length, 2);
    expect(find.byKey(key('scm-merge-banner')), findsNothing);

    // A second conflicting merge, aborted after confirmation.
    await scope.sourceControl.merge('conflicting');
    await settle(tester);
    await tester.tap(find.byKey(key('scm-abort-merge')));
    await settle(tester);
    expect(find.text('Abort the merge?'), findsOneWidget);
    await tester.tap(find.text('Abort Merge').last);
    await settle(tester);
    expect(engine.calls, contains('gitAbortMerge'));
    expect(find.byKey(key('scm-merge-banner')), findsNothing);
  });

  testWidgets('history shows commits with their changes, including notebook cells', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitHead['notebooks/explore.ipynb'] = 'df.tail()';
    final scope = await pumpScm(tester, engine);
    await tester.tap(find.byKey(key('scm-view-history')));
    await settle(tester);
    expect(find.byKey(key('scm-commit-aaaaaaa')), findsOneWidget);
    await tester.tap(find.byKey(key('scm-commit-aaaaaaa')));
    await settle(tester);
    expect(scope.sourceControl.commitFiles.length, 2);
    await tester.tap(find.textContaining('notebooks/explore.ipynb'));
    await settle(tester);
    expect(find.byKey(key('notebook-diff')), findsOneWidget);
    expect(find.text('1 of 2 cells changed'), findsOneWidget);
    expect(find.text('Outputs changed'), findsOneWidget);
  });

  testWidgets('branches, stashes and remotes with tokens', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitWork['a.sql'] = 'select 2;';
    final scope = await pumpScm(tester, engine);

    // New branch.
    await tester.tap(find.byKey(key('scm-view-branches')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-new-branch')));
    await settle(tester);
    await fill(tester, 'Name', 'feature/cleanup');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(engine.calls, contains('gitCreateBranch:feature/cleanup:true'));
    expect(find.widgetWithText(TextButton, 'feature/cleanup'), findsOneWidget);
    // Delete main from the menu, after confirmation.
    await tester.tap(find.byKey(key('scm-branch-menu-main')));
    await settle(tester);
    await tester.tap(find.text('Delete…'));
    await settle(tester);
    await tester.tap(find.text('Delete'));
    await settle(tester);
    expect(engine.calls, contains('gitDeleteBranch:main:false'));

    // Stash and drop.
    await tester.tap(find.byKey(key('scm-view-stashes')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-stash-save')));
    await settle(tester);
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(engine.calls, contains('gitStashSave:Work in progress'));
    expect(find.byKey(key('scm-stash-0')), findsOneWidget);
    await tester.tap(find.byKey(key('scm-stash-drop-0')));
    await settle(tester);
    await tester.tap(find.text('Drop'));
    await settle(tester);
    expect(find.byKey(key('scm-stash-0')), findsNothing);

    // Remotes: http:// is refused; a token goes to the vault and is not shown.
    await tester.tap(find.byKey(key('scm-view-remotes')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-add-remote')));
    await settle(tester);
    await fill(tester, 'Address', 'http://example.com/r.git');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(noticed(scope, 'plain HTTP'), isTrue);
    await tester.tap(find.byKey(key('scm-add-remote')));
    await settle(tester);
    await fill(tester, 'Name', 'origin');
    await fill(tester, 'Address', 'https://git.example.com/demo.git');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(find.text('No token'), findsOneWidget);
    await tester.tap(find.byKey(key('scm-token-origin')));
    await settle(tester);
    await fill(tester, 'Token', 'ghp_secretvalue');
    await tester.tap(find.byKey(key('fields-confirm')));
    await settle(tester);
    expect(engine.calls.any((String c) => c.startsWith('gitSetToken:')), isTrue);
    expect(engine.calls.any((String c) => c.contains('ghp_secretvalue')), isFalse);
    expect(find.text('Token saved'), findsOneWidget);
    expect(find.textContaining('ghp_secretvalue'), findsNothing);
  });

  testWidgets('signing in with GitHub saves a token for github.com remotes', (WidgetTester tester) async {
    final engine = versioned();
    engine.gitRemoteRows.addAll(const <GitRemoteDto>[
      GitRemoteDto(name: 'origin', url: 'https://github.com/example/demo.git', local: false, hasToken: false),
      GitRemoteDto(name: 'mirror', url: 'https://git.example.com/demo.git', local: false, hasToken: false),
    ]);
    final scope = await pumpScm(tester, engine);
    await tester.tap(find.byKey(key('scm-view-remotes')));
    await settle(tester);
    // Only the GitHub remote offers it.
    expect(find.byKey(key('scm-gh-sign-in-origin')), findsOneWidget);
    expect(find.byKey(key('scm-gh-sign-in-mirror')), findsNothing);

    await tester.tap(find.byKey(key('scm-gh-sign-in-origin')));
    await settle(tester);
    expect(tester.widget<SelectableText>(find.byKey(key('scm-gh-code'))).data, 'WDJB-MJHT');
    expect(find.text('https://github.com/login/device'), findsOneWidget);
    // GitHub says "not yet", then the person has entered the code.
    await tester.pump(const Duration(seconds: 30));
    await settle(tester);
    expect(find.byKey(key('scm-gh-code')), findsOneWidget);
    await tester.pump(const Duration(seconds: 30));
    await settle(tester);
    expect(find.byKey(key('scm-gh-code')), findsNothing);
    expect(
      engine.calls,
      containsAllInOrder(<String>['gitGithubStartSignIn', 'gitGithubPollSignIn:os:pending', 'gitGithubPollSignIn:os:signed_in']),
    );
    expect(find.text('Token saved'), findsOneWidget);
    expect(noticed(scope, 'Signed in to GitHub'), isTrue);

    // Declined on GitHub: said so, nothing saved.
    engine
      ..githubPolls = <String>['denied']
      ..gitRemoteRows[0] = const GitRemoteDto(name: 'origin', url: 'https://github.com/example/demo.git', local: false, hasToken: false);
    await scope.sourceControl.refresh();
    await settle(tester);
    await tester.tap(find.byKey(key('scm-gh-sign-in-origin')));
    await settle(tester);
    await tester.pump(const Duration(seconds: 30));
    await settle(tester);
    expect(find.byKey(key('scm-gh-error')), findsOneWidget);
    expect(find.textContaining('declined'), findsOneWidget);
    await tester.tap(find.byKey(key('scm-gh-cancel')));
    await settle(tester);
    expect(find.text('Token saved'), findsNothing);

    // Closing while it waits cancels the sign-in.
    engine.githubPolls = <String>['pending'];
    await tester.tap(find.byKey(key('scm-gh-sign-in-origin')));
    await settle(tester);
    await tester.tap(find.byKey(key('scm-gh-cancel')));
    await settle(tester);
    expect(engine.calls.last, 'gitGithubCancelSignIn');
    await tester.pump(const Duration(seconds: 60));
    expect(engine.calls.last, 'gitGithubCancelSignIn', reason: 'no poll after closing');

    // Offline mode: the request is refused and the reason shown.
    engine.network = const NetworkSettingsDto(offlineMode: true, blockDatabaseConnections: false, updateChecksEnabled: true);
    await tester.tap(find.byKey(key('scm-gh-sign-in-origin')));
    await settle(tester);
    expect(find.textContaining('offline mode'), findsOneWidget);
    await tester.tap(find.byKey(key('scm-gh-cancel')));
    await settle(tester);

    // A build without a GitHub client id offers it disabled.
    engine.githubSignIn = false;
    await scope.sourceControl.refresh();
    await settle(tester);
    expect(tester.widget<TextButton>(find.byKey(key('scm-gh-sign-in-origin'))).onPressed, isNull);
  });

  testWidgets('Ctrl+7 opens Source Control', (WidgetTester tester) async {
    final engine = versioned();
    final scope = await pumpScm(tester, engine);
    scope.app.setWorkspace(Workspace.home);
    await settle(tester);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit7);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await settle(tester);
    expect(scope.app.workspace, Workspace.sourceControl);
  });
}
