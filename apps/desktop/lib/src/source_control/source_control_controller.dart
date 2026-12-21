import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../engine/engine.dart';

/// Which list the Source Control workspace shows.
enum ScmView { changes, history, branches, stashes, remotes }

/// Source Control state for the open project: working-tree status, the
/// selected file's diff or conflict, history, branches, stashes and remotes.
/// Every operation refreshes the status afterwards; errors go to the
/// Messages panel. Network use happens only in [fetch], [pull], [push] and
/// [cloneInto], which the person starts.
class SourceControlController extends ChangeNotifier {
  SourceControlController(this.engine, this.app) {
    app.addListener(_onApp);
    _projectPath = app.project?.path;
  }

  final Engine engine;
  final AppController app;

  ScmView view = ScmView.changes;

  GitStatusDto? status;
  bool loading = false;
  bool loaded = false;

  /// The running operation ("Pushing…"), if any.
  String? busy;

  /// The selected working-tree file, and whether its staged side is shown.
  String? selectedPath;
  bool selectedStaged = false;
  GitDiffDto? diff;
  GitConflictDto? conflict;
  bool diffLoading = false;

  /// The commit message being written.
  String message = '';

  List<GitCommitDto> log = <GitCommitDto>[];
  bool logLoaded = false;
  bool logComplete = false;
  String? selectedCommit;
  List<GitChangedFileDto> commitFiles = <GitChangedFileDto>[];
  String? selectedCommitFile;
  GitDiffDto? commitDiff;

  List<GitBranchDto> branches = <GitBranchDto>[];
  List<GitStashDto> stashes = <GitStashDto>[];

  static const int logPage = 100;

  String? _projectPath;
  int _diffSeq = 0;
  bool _disposed = false;

  bool get hasProject => app.project != null;
  bool get isRepository => status?.isRepository ?? false;
  bool get hasIdentity => (status?.identityName ?? '').isNotEmpty && (status?.identityEmail ?? '').isNotEmpty;
  bool get merging => status?.state == 'merge';
  List<GitFileDto> get files => status?.files ?? const <GitFileDto>[];
  List<GitFileDto> get conflicted => files.where((GitFileDto f) => f.conflicted).toList();
  List<GitFileDto> get staged => files.where((GitFileDto f) => !f.conflicted && f.staged != null).toList();
  List<GitFileDto> get unstaged => files.where((GitFileDto f) => !f.conflicted && f.unstaged != null).toList();
  List<GitRemoteDto> get remotes => status?.remotes ?? const <GitRemoteDto>[];

  /// The remote sync uses: `origin` if there is one, else the first.
  GitRemoteDto? get defaultRemote => remotes.where((GitRemoteDto r) => r.name == 'origin').firstOrNull ?? remotes.firstOrNull;

  bool get canCommit => busy == null && hasIdentity && message.trim().isNotEmpty && (staged.isNotEmpty || merging) && conflicted.isEmpty;

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  void _onApp() {
    final path = app.project?.path;
    if (path != _projectPath) {
      _projectPath = path;
      _clear();
      _notify();
      if (path != null) {
        unawaited(refresh());
      }
    }
  }

  void _clear() {
    status = null;
    loaded = false;
    selectedPath = null;
    diff = null;
    conflict = null;
    message = '';
    log = <GitCommitDto>[];
    logLoaded = false;
    logComplete = false;
    selectedCommit = null;
    commitFiles = <GitChangedFileDto>[];
    selectedCommitFile = null;
    commitDiff = null;
    branches = <GitBranchDto>[];
    stashes = <GitStashDto>[];
    _diffSeq++;
  }

  void setView(ScmView v) {
    view = v;
    _notify();
    if (v == ScmView.history && !logLoaded && isRepository) {
      unawaited(loadLog());
    }
  }

  void setMessage(String m) {
    final before = canCommit;
    message = m;
    if (before != canCommit) {
      _notify();
    }
  }

  // ---- status --------------------------------------------------------------------------

  Future<void> refresh() async {
    if (!hasProject) {
      _clear();
      loaded = true;
      _notify();
      return;
    }
    loading = true;
    _notify();
    try {
      status = await engine.gitStatus();
      if (_disposed) {
        return;
      }
      if (status!.isRepository) {
        branches = await engine.gitBranches();
        stashes = await engine.gitStashes();
      }
      // Keep the selection only while the file still has changes.
      final sel = selectedPath;
      if (sel != null && !files.any((GitFileDto f) => f.path == sel)) {
        selectedPath = null;
        diff = null;
        conflict = null;
      } else if (sel != null) {
        unawaited(_loadDiff());
      }
      if (logLoaded) {
        unawaited(loadLog());
      }
    } catch (e) {
      app.notify('Could not read the source control state: ${describeError(e)}', isError: true);
    } finally {
      loading = false;
      loaded = true;
      _notify();
    }
  }

  /// Runs [op] as the one operation in progress, then refreshes. Returns its
  /// result, or null if it failed (the error is in the Messages panel).
  Future<T?> _run<T>(String label, Future<T> Function() op, {String? done, bool refreshAfter = true}) async {
    if (busy != null) {
      return null;
    }
    busy = label;
    _notify();
    try {
      final out = await op();
      if (done != null) {
        app.notify(done);
      }
      return out;
    } catch (e) {
      app.notify(describeError(e), isError: true);
      return null;
    } finally {
      busy = null;
      _notify();
      if (refreshAfter && !_disposed) {
        await refresh();
      }
    }
  }

  // ---- setup ---------------------------------------------------------------------------

  Future<bool> init(String branch) async =>
      await _run('Starting version control…', () => engine.gitInit(branch), done: 'Version control started for this project') != null;

  Future<bool> setIdentity(String name, String email) async =>
      await _run('Saving…', () async {
        await engine.gitSetIdentity(name.trim(), email.trim());
        return true;
      }) ??
      false;

  // ---- changes -------------------------------------------------------------------------

  Future<void> stage(List<String> paths) => _run('Staging…', () => engine.gitStage(paths));
  Future<void> stageAll() => _run('Staging…', engine.gitStageAll);
  Future<void> unstage(List<String> paths) => _run('Unstaging…', () => engine.gitUnstage(paths));
  Future<void> unstageAll() => unstage(staged.map((GitFileDto f) => f.path).toList());

  /// The page confirms first: unstaged edits to these tracked files are lost.
  Future<void> discard(List<String> paths) => _run(
    'Discarding…',
    () => engine.gitDiscard(paths),
    done: paths.length == 1 ? 'Changes to ${paths.single} discarded' : 'Changes discarded',
  );

  Future<void> select(String path, {required bool staged}) async {
    selectedPath = path;
    selectedStaged = staged;
    diff = null;
    conflict = null;
    _notify();
    await _loadDiff();
  }

  Future<void> _loadDiff() async {
    final path = selectedPath;
    if (path == null) {
      return;
    }
    final seq = ++_diffSeq;
    diffLoading = true;
    _notify();
    try {
      final file = files.where((GitFileDto f) => f.path == path).firstOrNull;
      if (file != null && file.conflicted) {
        final c = await engine.gitConflict(path);
        if (seq == _diffSeq) {
          conflict = c;
          diff = null;
        }
      } else {
        final d = await engine.gitDiff(path, staged: selectedStaged);
        if (seq == _diffSeq) {
          diff = d;
          conflict = null;
        }
      }
    } catch (e) {
      if (seq == _diffSeq) {
        app.notify('Could not show the changes to $path: ${describeError(e)}', isError: true);
      }
    } finally {
      if (seq == _diffSeq) {
        diffLoading = false;
        _notify();
      }
    }
  }

  /// Commits the staged files. Returns the result so the page can show the
  /// scanner's findings when they stopped the commit.
  Future<GitCommitResultDto?> commit({bool acceptWarnings = false}) async {
    final text = message.trim();
    final r = await _run('Committing…', () => engine.gitCommit(text, acceptWarnings: acceptWarnings));
    if (r?.commit != null) {
      message = '';
      app.notify('Committed ${r!.commit!.shortId}: ${r.commit!.summary}');
      _notify();
    }
    return r;
  }

  // ---- history -------------------------------------------------------------------------

  Future<void> loadLog({bool more = false}) async {
    try {
      final page = await engine.gitLog(skip: more ? log.length : 0, limit: logPage);
      if (_disposed) {
        return;
      }
      log = more ? <GitCommitDto>[...log, ...page] : page;
      logComplete = page.length < logPage;
      logLoaded = true;
      if (selectedCommit != null && !log.any((GitCommitDto c) => c.id == selectedCommit)) {
        selectedCommit = null;
        commitFiles = <GitChangedFileDto>[];
        selectedCommitFile = null;
        commitDiff = null;
      }
    } catch (e) {
      logLoaded = true;
      app.notify('Could not read the history: ${describeError(e)}', isError: true);
    }
    _notify();
  }

  Future<void> selectCommit(String id) async {
    selectedCommit = id;
    selectedCommitFile = null;
    commitDiff = null;
    commitFiles = <GitChangedFileDto>[];
    _notify();
    try {
      final f = await engine.gitCommitFiles(id);
      if (selectedCommit == id) {
        commitFiles = f;
        _notify();
        if (f.isNotEmpty) {
          await selectCommitFile(f.first.path);
        }
      }
    } catch (e) {
      app.notify('Could not read the commit: ${describeError(e)}', isError: true);
    }
  }

  Future<void> selectCommitFile(String path) async {
    final id = selectedCommit;
    if (id == null) {
      return;
    }
    selectedCommitFile = path;
    commitDiff = null;
    _notify();
    try {
      final d = await engine.gitCommitDiff(id, path);
      if (selectedCommit == id && selectedCommitFile == path) {
        commitDiff = d;
        _notify();
      }
    } catch (e) {
      app.notify('Could not show the change: ${describeError(e)}', isError: true);
    }
  }

  // ---- branches and merges -------------------------------------------------------------

  Future<bool> createBranch(String name, {String? from, bool checkout = true}) async =>
      await _run('Creating the branch…', () async {
        await engine.gitCreateBranch(name.trim(), from: from, checkout: checkout);
        return true;
      }, done: checkout ? 'Switched to the new branch ${name.trim()}' : 'Branch ${name.trim()} created') ??
      false;

  Future<void> checkout(String name) => _run('Switching branch…', () => engine.gitCheckout(name), done: 'Switched to $name');

  /// The page confirms first; [force] deletes a branch that is not merged.
  Future<void> deleteBranch(String name, {bool force = false}) =>
      _run('Deleting the branch…', () => engine.gitDeleteBranch(name, force: force), done: 'Branch $name deleted');

  Future<GitMergeDto?> merge(String branch) async {
    final r = await _run('Merging…', () => engine.gitMerge(branch));
    if (r != null) {
      _reportMerge(r, 'Merge of $branch');
    }
    return r;
  }

  void _reportMerge(GitMergeDto r, String what) {
    switch (r.outcome) {
      case 'up_to_date':
        app.notify('$what: already up to date');
      case 'fast_forward':
        app.notify('$what: fast-forwarded');
      case 'merged':
        app.notify('$what: merged');
      case 'conflicts':
        view = ScmView.changes;
        app.notify('$what stopped with ${r.conflicts.length} conflict(s); resolve them, then commit', isError: true);
    }
  }

  Future<void> resolve(String path, String how) =>
      _run('Resolving…', () => engine.gitResolve(path, how), done: 'Conflict in $path resolved');

  /// The page confirms first: the merged changes are lost.
  Future<void> abortMerge() => _run('Aborting the merge…', engine.gitAbortMerge, done: 'Merge aborted');

  // ---- stashes -------------------------------------------------------------------------

  Future<void> stashSave(String message, {bool includeUntracked = true}) =>
      _run('Stashing…', () => engine.gitStashSave(message, includeUntracked: includeUntracked), done: 'Changes stashed');

  Future<void> stashApply(int index, {required bool pop}) => _run(
    pop ? 'Popping the stash…' : 'Applying the stash…',
    () => engine.gitStashApply(index, pop: pop),
    done: pop ? 'Stash popped' : 'Stash applied',
  );

  /// The page confirms first.
  Future<void> stashDrop(int index) => _run('Dropping the stash…', () => engine.gitStashDrop(index), done: 'Stash dropped');

  // ---- remotes -------------------------------------------------------------------------

  Future<bool> addRemote(String name, String url) async =>
      await _run('Adding the remote…', () async {
        await engine.gitAddRemote(name.trim(), url.trim());
        return true;
      }, done: 'Remote ${name.trim()} added') ??
      false;

  Future<void> removeRemote(String name) => _run('Removing the remote…', () => engine.gitRemoveRemote(name), done: 'Remote $name removed');

  Future<bool> setToken(String url, String token, String store) async =>
      await _run('Saving the token…', () async {
        await engine.gitSetToken(url, token, store);
        return true;
      }, done: 'Token saved') ??
      false;

  /// After GitHub sign-in saved a token: say so and show it on the remotes.
  Future<void> signedInToGithub() =>
      _run('Signed in to GitHub…', () async {}, done: 'Signed in to GitHub; the token is saved for github.com');

  Future<void> forgetToken(String url) => _run('Forgetting the token…', () => engine.gitForgetToken(url), done: 'Token forgotten');

  // ---- sync ----------------------------------------------------------------------------

  Future<void> fetch(String remote) => _run('Fetching from $remote…', () => engine.gitFetch(remote), done: 'Fetched from $remote');

  Future<GitMergeDto?> pull(String remote) async {
    final r = await _run('Pulling from $remote…', () => engine.gitPull(remote));
    if (r != null) {
      _reportMerge(r, 'Pull from $remote');
    }
    return r;
  }

  /// What a push of the current branch would send; null if it failed.
  Future<GitPushPreviewDto?> pushPreview(String remote) async {
    final branch = status?.branch;
    if (branch == null) {
      app.notify('Switch to a branch before pushing', isError: true);
      return null;
    }
    return _run('Preparing the review…', () => engine.gitPushPreview(remote, branch), refreshAfter: false);
  }

  Future<GitPushResultDto?> push(String remote, String branch, {required bool acceptWarnings}) async {
    final r = await _run('Pushing to $remote…', () => engine.gitPush(remote, branch, acceptWarnings: acceptWarnings));
    if (r != null && r.pushed) {
      app.notify('Pushed $branch to $remote');
    }
    return r;
  }

  /// Clones [url] into [dest] and opens it as a project if it is one.
  Future<String?> cloneInto(String url, String dest) =>
      _run('Cloning…', () => engine.gitClone(url.trim(), dest), done: 'Repository cloned', refreshAfter: false);

  @override
  void dispose() {
    _disposed = true;
    app.removeListener(_onApp);
    super.dispose();
  }
}
