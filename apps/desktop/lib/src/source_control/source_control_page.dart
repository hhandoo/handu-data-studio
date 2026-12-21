import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../shell/actions.dart';
import 'diff_view.dart';
import 'source_control_controller.dart';
import 'source_control_dialogs.dart';

/// Source Control workspace: the open project's changes, commits, history,
/// branches, stashes and remotes, with a review before anything is pushed.
class SourceControlPage extends StatefulWidget {
  const SourceControlPage({super.key});

  @override
  State<SourceControlPage> createState() => _SourceControlPageState();
}

class _SourceControlPageState extends State<SourceControlPage> {
  SourceControlController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).sourceControl;
    if (!identical(ctl, _ctl)) {
      _ctl = ctl;
      // Files may have changed in other workspaces since the last look.
      if (!ctl.loading) {
        unawaited(ctl.refresh());
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.sourceControl]),
      builder: (BuildContext context, _) {
        final ctl = scope.sourceControl;
        final c = context.hds;
        if (scope.app.project == null) {
          final a = AppActions(context);
          return Material(
            color: c.canvas,
            child: EmptyState(
              icon: Icons.commit,
              title: 'Source control works on a project',
              message: 'Open a project to version its models, queries, recipes, pipelines and notebooks with Git, or clone a shared one.',
              actions: <Widget>[
                FilledButton(onPressed: a.openProject, child: const Text('Open Project')),
                OutlinedButton(
                  key: const ValueKey<String>('scm-clone'),
                  onPressed: ctl.busy == null ? () => cloneFlow(context, ctl) : null,
                  child: const Text('Clone Repository'),
                ),
              ],
            ),
          );
        }
        if (!ctl.loaded) {
          return Material(
            color: c.canvas,
            child: const Center(child: CircularProgressIndicator()),
          );
        }
        if (!ctl.isRepository) {
          return Material(
            color: c.canvas,
            child: EmptyState(
              icon: Icons.commit,
              title: 'This project is not under version control',
              message:
                  'Start a Git repository in the project folder. A .gitignore keeps the local history, backups, '
                  'the project database and secret files out of commits. Nothing is sent anywhere until you push.',
              actions: <Widget>[
                FilledButton(
                  key: const ValueKey<String>('scm-init'),
                  onPressed: ctl.busy == null ? () => ctl.init('main') : null,
                  child: const Text('Start Version Control'),
                ),
              ],
            ),
          );
        }
        return _Workspace(controller: ctl);
      },
    );
  }
}

/// Clone a repository into a new folder and open it if it is a project.
Future<void> cloneFlow(BuildContext context, SourceControlController ctl) async {
  final scope = AppScope.of(context);
  final base = scope.app.status?.defaultProjectsDir ?? '';
  final v = await askFields(
    context,
    title: 'Clone repository',
    confirm: 'Clone',
    fields: const <String>['Address', 'Folder'],
    initial: <String>['', base],
    message:
        'An https:// address or a folder on this computer. The copy goes into a new folder inside the one given. '
        'Add a token for the host in Source Control → Remotes afterwards if pushing needs one.',
  );
  if (v == null) {
    return;
  }
  final name = v[0].split('/').where((String s) => s.isNotEmpty).lastOrNull?.replaceAll(RegExp(r'\.git$'), '') ?? 'repository';
  final sep = v[1].contains('\\') && !v[1].contains('/') ? '\\' : '/';
  final dest = '${v[1].replaceAll(RegExp(r'[\\/]+$'), '')}$sep$name';
  final path = await ctl.cloneInto(v[0], dest);
  if (path != null) {
    await scope.app.openProject(path);
  }
}

Future<void> _commitFlow(BuildContext context, SourceControlController ctl) async {
  final r = await ctl.commit();
  if (r != null && r.commit == null && r.findings.isNotEmpty && context.mounted) {
    if (await showCommitFindings(context, r.findings)) {
      await ctl.commit(acceptWarnings: true);
    }
  }
}

Future<void> _identityFlow(BuildContext context, SourceControlController ctl) async {
  final v = await askIdentity(context, name: ctl.status?.identityName ?? '', email: ctl.status?.identityEmail ?? '');
  if (v != null) {
    await ctl.setIdentity(v.$1, v.$2);
  }
}

/// Review, then push the current branch to [remote].
Future<void> pushFlow(BuildContext context, SourceControlController ctl, String remote) async {
  final p = await ctl.pushPreview(remote);
  if (p == null || !context.mounted) {
    return;
  }
  final accept = await showDialog<bool>(
    context: context,
    builder: (BuildContext ctx) => PushReviewDialog(preview: p),
  );
  if (accept == null) {
    return;
  }
  final r = await ctl.push(remote, p.branch, acceptWarnings: accept);
  if (r != null && !r.pushed && context.mounted) {
    await showCommitFindings(context, r.findings);
  }
}

Future<void> _discard(BuildContext context, SourceControlController ctl, String path) async {
  final ok = await confirmAction(
    context,
    title: 'Discard changes to $path?',
    message: 'The file goes back to its last staged or committed version. Your unstaged edits to it are lost.',
    confirm: 'Discard',
  );
  if (ok) {
    await ctl.discard(<String>[path]);
  }
}

class _Workspace extends StatelessWidget {
  const _Workspace({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final st = ctl.status!;
    final idle = ctl.busy == null;
    final remote = ctl.defaultRemote;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          HdsToolbar(
            children: <Widget>[
              TextButton.icon(
                key: const ValueKey<String>('scm-branch-button'),
                onPressed: () => ctl.setView(ScmView.branches),
                icon: const Icon(Icons.call_split, size: 16),
                label: Text(st.branch ?? 'detached HEAD'),
              ),
              if (st.upstream != null) ...<Widget>[
                const SizedBox(width: HdsSpace.sm),
                StatusBadge(
                  key: const ValueKey<String>('scm-ahead-behind'),
                  label: '↑${st.ahead} ↓${st.behind}',
                  tone: st.behind > 0 ? HdsTone.warning : HdsTone.neutral,
                ),
              ],
              const ToolbarSeparator(),
              ToolbarIconButton(
                key: const ValueKey<String>('scm-fetch'),
                icon: Icons.cloud_sync_outlined,
                tooltip: remote == null ? 'Add a remote to fetch' : 'Fetch from ${remote.name}',
                onPressed: idle && remote != null ? () => ctl.fetch(remote.name) : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('scm-pull'),
                icon: Icons.download_outlined,
                tooltip: remote == null ? 'Add a remote to pull' : 'Pull from ${remote.name}',
                onPressed: idle && remote != null && !ctl.merging ? () => ctl.pull(remote.name) : null,
              ),
              ToolbarIconButton(
                key: const ValueKey<String>('scm-push'),
                icon: Icons.upload_outlined,
                tooltip: remote == null ? 'Add a remote to push' : 'Review and push to ${remote.name}',
                onPressed: idle && remote != null && st.branch != null ? () => pushFlow(context, ctl, remote.name) : null,
              ),
              const ToolbarSeparator(),
              ToolbarIconButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: ctl.loading ? null : ctl.refresh),
              const Spacer(),
              if (ctl.busy != null) Text(ctl.busy!, style: TextStyle(color: c.textMuted)),
            ],
          ),
          if (ctl.busy != null || ctl.loading) const LinearProgressIndicator(minHeight: 2) else const SizedBox(height: 2),
          if (ctl.merging)
            _Banner(
              key: const ValueKey<String>('scm-merge-banner'),
              tone: HdsTone.warning,
              text: ctl.conflicted.isEmpty
                  ? 'Merge in progress: all conflicts are resolved. Commit to finish it.'
                  : 'Merge in progress: resolve ${ctl.conflicted.length} conflicted file(s), then commit.',
              action: TextButton(
                key: const ValueKey<String>('scm-abort-merge'),
                onPressed: idle
                    ? () async {
                        final ok = await confirmAction(
                          context,
                          title: 'Abort the merge?',
                          message: 'Files go back to how they were before the merge. Conflict resolutions made so far are lost.',
                          confirm: 'Abort Merge',
                        );
                        if (ok) {
                          await ctl.abortMerge();
                        }
                      }
                    : null,
                child: const Text('Abort Merge'),
              ),
            ),
          if (!ctl.hasIdentity)
            _Banner(
              key: const ValueKey<String>('scm-identity-banner'),
              tone: HdsTone.info,
              text: 'Set the name and email written into your commits.',
              action: TextButton(
                key: const ValueKey<String>('scm-set-identity'),
                onPressed: idle ? () => _identityFlow(context, ctl) : null,
                child: const Text('Set Name and Email'),
              ),
            ),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
                axis: Axis.horizontal,
                initialExtent: box.maxWidth < 900 ? 300 : 380,
                minFirst: 260,
                minSecond: 320,
                first: Material(
                  color: c.panel,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      border: Border(right: BorderSide(color: c.border)),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        _ViewTabs(controller: ctl),
                        Expanded(
                          child: switch (ctl.view) {
                            ScmView.changes => _ChangesList(controller: ctl),
                            ScmView.history => _HistoryList(controller: ctl),
                            ScmView.branches => _BranchesList(controller: ctl),
                            ScmView.stashes => _StashList(controller: ctl),
                            ScmView.remotes => _RemotesList(controller: ctl),
                          },
                        ),
                      ],
                    ),
                  ),
                ),
                second: ctl.view == ScmView.history ? _CommitDetail(controller: ctl) : _ChangeDetail(controller: ctl),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _Banner extends StatelessWidget {
  const _Banner({super.key, required this.tone, required this.text, required this.action});

  final HdsTone tone;
  final String text;
  final Widget action;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final color = switch (tone) {
      HdsTone.warning => c.warning,
      HdsTone.danger => c.danger,
      _ => c.info,
    };
    return Container(
      color: color.withValues(alpha: 0.12),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.xs),
      child: Row(
        children: <Widget>[
          Icon(Icons.info_outline, size: 16, color: color),
          const SizedBox(width: HdsSpace.sm),
          Expanded(child: Text(text)),
          action,
        ],
      ),
    );
  }
}

class _ViewTabs extends StatelessWidget {
  const _ViewTabs({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    String label(ScmView v) => switch (v) {
      ScmView.changes => ctl.files.isEmpty ? 'Changes' : 'Changes ${ctl.files.length}',
      ScmView.history => 'History',
      ScmView.branches => 'Branches',
      ScmView.stashes => ctl.stashes.isEmpty ? 'Stashes' : 'Stashes ${ctl.stashes.length}',
      ScmView.remotes => 'Remotes',
    };
    return Container(
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xs, vertical: HdsSpace.xs),
      child: Wrap(
        spacing: HdsSpace.xxs,
        runSpacing: HdsSpace.xxs,
        children: <Widget>[
          for (final v in ScmView.values)
            TextButton(
              key: ValueKey<String>('scm-view-${v.name}'),
              style: TextButton.styleFrom(
                backgroundColor: ctl.view == v ? c.accentSoft : null,
                foregroundColor: ctl.view == v ? c.accent : c.textMuted,
                padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
                minimumSize: const Size(0, 28),
              ),
              onPressed: () => ctl.setView(v),
              child: Text(label(v)),
            ),
        ],
      ),
    );
  }
}

// ---- changes ------------------------------------------------------------------------------

class _ChangesList extends StatelessWidget {
  const _ChangesList({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final idle = ctl.busy == null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _CommitBox(controller: ctl),
        Expanded(
          child: ctl.files.isEmpty
              ? const EmptyState(icon: Icons.check_circle_outline, title: 'No changes', message: 'Everything in the project is committed.')
              : ListView(
                  children: <Widget>[
                    if (ctl.conflicted.isNotEmpty) ...<Widget>[
                      _SectionHeader(title: 'Conflicts', count: ctl.conflicted.length),
                      for (final f in ctl.conflicted) _FileRow(controller: ctl, file: f, staged: false),
                    ],
                    if (ctl.staged.isNotEmpty) ...<Widget>[
                      _SectionHeader(
                        title: 'Staged',
                        count: ctl.staged.length,
                        action: ToolbarIconButton(
                          key: const ValueKey<String>('scm-unstage-all'),
                          icon: Icons.remove,
                          tooltip: 'Unstage all',
                          onPressed: idle ? ctl.unstageAll : null,
                        ),
                      ),
                      for (final f in ctl.staged) _FileRow(controller: ctl, file: f, staged: true),
                    ],
                    if (ctl.unstaged.isNotEmpty) ...<Widget>[
                      _SectionHeader(
                        title: 'Changes',
                        count: ctl.unstaged.length,
                        action: ToolbarIconButton(
                          key: const ValueKey<String>('scm-stage-all'),
                          icon: Icons.add,
                          tooltip: 'Stage all',
                          onPressed: idle ? ctl.stageAll : null,
                        ),
                      ),
                      for (final f in ctl.unstaged) _FileRow(controller: ctl, file: f, staged: false),
                    ],
                  ],
                ),
        ),
      ],
    );
  }
}

class _SectionHeader extends StatelessWidget {
  const _SectionHeader({required this.title, required this.count, this.action});

  final String title;
  final int count;
  final Widget? action;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(left: HdsSpace.md, right: HdsSpace.xs, top: HdsSpace.sm),
    child: Row(
      children: <Widget>[
        Text(title.toUpperCase(), style: context.text.labelSmall?.copyWith(color: context.hds.textMuted, letterSpacing: 0.6)),
        const SizedBox(width: HdsSpace.sm),
        Text('$count', style: context.text.labelSmall?.copyWith(color: context.hds.textSubtle)),
        const Spacer(),
        ?action,
      ],
    ),
  );
}

class _FileRow extends StatelessWidget {
  const _FileRow({required this.controller, required this.file, required this.staged});

  final SourceControlController controller;
  final GitFileDto file;
  final bool staged;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final ctl = controller;
    final idle = ctl.busy == null;
    final change = file.conflicted ? 'conflict' : (staged ? file.staged : file.unstaged);
    final selected = ctl.selectedPath == file.path && (file.conflicted || ctl.selectedStaged == staged);
    final color = switch (change) {
      'added' || 'untracked' => c.success,
      'deleted' => c.danger,
      'conflict' => c.danger,
      _ => c.warning,
    };
    final slash = file.path.lastIndexOf('/');
    final name = slash < 0 ? file.path : file.path.substring(slash + 1);
    final dir = slash < 0 ? '' : file.path.substring(0, slash);
    return Material(
      color: selected ? c.selection : Colors.transparent,
      child: InkWell(
        key: ValueKey<String>('scm-file-${staged ? 'staged' : 'work'}-${file.path}'),
        onTap: () => ctl.select(file.path, staged: staged),
        child: Padding(
          padding: const EdgeInsets.only(left: HdsSpace.md, right: HdsSpace.xs),
          child: SizedBox(
            height: 28,
            child: Row(
              children: <Widget>[
                Expanded(
                  child: Text.rich(
                    TextSpan(
                      children: <InlineSpan>[
                        TextSpan(text: name),
                        if (dir.isNotEmpty)
                          TextSpan(
                            text: '  $dir',
                            style: TextStyle(color: c.textSubtle),
                          ),
                      ],
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (!file.conflicted && staged)
                  ToolbarIconButton(
                    key: ValueKey<String>('scm-unstage-${file.path}'),
                    icon: Icons.remove,
                    tooltip: 'Unstage',
                    onPressed: idle ? () => ctl.unstage(<String>[file.path]) : null,
                  ),
                if (!file.conflicted && !staged && file.unstaged != 'untracked')
                  ToolbarIconButton(
                    key: ValueKey<String>('scm-discard-${file.path}'),
                    icon: Icons.undo,
                    tooltip: 'Discard changes',
                    onPressed: idle ? () => _discard(context, ctl, file.path) : null,
                  ),
                if (!file.conflicted && !staged)
                  ToolbarIconButton(
                    key: ValueKey<String>('scm-stage-${file.path}'),
                    icon: Icons.add,
                    tooltip: 'Stage',
                    onPressed: idle ? () => ctl.stage(<String>[file.path]) : null,
                  ),
                SizedBox(
                  width: 18,
                  child: Text(
                    file.conflicted ? '!' : changeLetter(change),
                    textAlign: TextAlign.center,
                    style: context.mono.copyWith(color: color, fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _CommitBox extends StatefulWidget {
  const _CommitBox({required this.controller});

  final SourceControlController controller;

  @override
  State<_CommitBox> createState() => _CommitBoxState();
}

class _CommitBoxState extends State<_CommitBox> {
  late final TextEditingController _text = TextEditingController(text: widget.controller.message);

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_sync);
  }

  @override
  void didUpdateWidget(_CommitBox old) {
    super.didUpdateWidget(old);
    if (!identical(old.controller, widget.controller)) {
      old.controller.removeListener(_sync);
      widget.controller.addListener(_sync);
    }
  }

  void _sync() {
    if (widget.controller.message != _text.text) {
      _text.text = widget.controller.message;
    }
  }

  @override
  void dispose() {
    widget.controller.removeListener(_sync);
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctl = widget.controller;
    final c = context.hds;
    final hint = ctl.merging
        ? 'Message for the merge commit'
        : ctl.staged.isEmpty
        ? 'Stage changes, then write a message'
        : 'Message (Ctrl+Enter to commit)';
    return Container(
      padding: const EdgeInsets.all(HdsSpace.md),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: c.border)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.enter, control: true): () {
                if (ctl.canCommit) {
                  unawaited(_commitFlow(context, ctl));
                }
              },
              const SingleActivator(LogicalKeyboardKey.enter, meta: true): () {
                if (ctl.canCommit) {
                  unawaited(_commitFlow(context, ctl));
                }
              },
            },
            child: TextField(
              key: const ValueKey<String>('scm-commit-message'),
              controller: _text,
              minLines: 2,
              maxLines: 6,
              onChanged: ctl.setMessage,
              decoration: InputDecoration(hintText: hint, isDense: true),
            ),
          ),
          const SizedBox(height: HdsSpace.sm),
          FilledButton.icon(
            key: const ValueKey<String>('scm-commit'),
            onPressed: ctl.canCommit ? () => _commitFlow(context, ctl) : null,
            icon: const Icon(Icons.check, size: 16),
            label: Text(ctl.merging ? 'Commit Merge' : 'Commit ${ctl.staged.length} file(s) to ${ctl.status?.branch ?? 'HEAD'}'),
          ),
        ],
      ),
    );
  }
}

class _ChangeDetail extends StatelessWidget {
  const _ChangeDetail({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final path = ctl.selectedPath;
    if (path == null) {
      return ColoredBox(
        color: c.panel,
        child: const EmptyState(icon: Icons.difference_outlined, title: 'Select a changed file to see its changes'),
      );
    }
    final idle = ctl.busy == null;
    final conflict = ctl.conflict;
    return ColoredBox(
      color: c.panel,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          PanelHeader(
            title: conflict != null ? '$path — conflict' : '$path — ${ctl.selectedStaged ? 'staged' : 'working copy'}',
            actions: <Widget>[
              if (conflict != null) ...<Widget>[
                TextButton(
                  key: const ValueKey<String>('scm-resolve-ours'),
                  onPressed: idle ? () => _confirmResolve(context, ctl, path, 'ours') : null,
                  child: const Text('Keep Ours'),
                ),
                TextButton(
                  key: const ValueKey<String>('scm-resolve-theirs'),
                  onPressed: idle ? () => _confirmResolve(context, ctl, path, 'theirs') : null,
                  child: const Text('Take Theirs'),
                ),
                Tooltip(
                  message: 'Edit the file to remove the conflict markers, then mark it resolved',
                  child: TextButton(
                    key: const ValueKey<String>('scm-resolve-working'),
                    onPressed: idle ? () => ctl.resolve(path, 'working') : null,
                    child: const Text('Mark Resolved'),
                  ),
                ),
              ],
            ],
          ),
          if (ctl.diffLoading) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: conflict != null
                ? ConflictView(conflict: conflict)
                : ctl.diff == null
                ? const SizedBox.shrink()
                : DiffView(diff: ctl.diff!),
          ),
        ],
      ),
    );
  }
}

// ---- history ------------------------------------------------------------------------------

class _HistoryList extends StatelessWidget {
  const _HistoryList({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    if (!ctl.logLoaded) {
      return const Center(child: CircularProgressIndicator());
    }
    if (ctl.log.isEmpty) {
      return const EmptyState(icon: Icons.history, title: 'No commits yet');
    }
    return ListView.builder(
      itemCount: ctl.log.length + (ctl.logComplete ? 0 : 1),
      itemBuilder: (BuildContext context, int i) {
        if (i == ctl.log.length) {
          return TextButton(onPressed: () => ctl.loadLog(more: true), child: const Text('Load More'));
        }
        final cm = ctl.log[i];
        final selected = ctl.selectedCommit == cm.id;
        return Material(
          color: selected ? c.selection : Colors.transparent,
          child: InkWell(
            key: ValueKey<String>('scm-commit-${cm.shortId}'),
            onTap: () => ctl.selectCommit(cm.id),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(cm.summary, maxLines: 1, overflow: TextOverflow.ellipsis),
                  Text(
                    '${cm.shortId} · ${cm.author} · ${describeTime(cm.time)}${cm.parents.length > 1 ? ' · merge' : ''}',
                    style: context.text.bodySmall?.copyWith(color: c.textMuted),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

class _CommitDetail extends StatelessWidget {
  const _CommitDetail({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final cm = ctl.log.where((GitCommitDto x) => x.id == ctl.selectedCommit).firstOrNull;
    if (cm == null) {
      return ColoredBox(
        color: c.panel,
        child: const EmptyState(icon: Icons.history, title: 'Select a commit to see what it changed'),
      );
    }
    return ColoredBox(
      color: c.panel,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Padding(
            padding: const EdgeInsets.all(HdsSpace.lg),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                SelectableText(cm.message.trim(), style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.xs),
                SelectableText(
                  '${cm.author} <${cm.email}> · ${describeTime(cm.time)} · ${cm.id}',
                  style: context.text.bodySmall?.copyWith(color: c.textMuted),
                ),
              ],
            ),
          ),
          Divider(height: 1, color: c.border),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                SizedBox(
                  width: 240,
                  child: ListView(
                    children: <Widget>[
                      for (final f in ctl.commitFiles)
                        Material(
                          color: ctl.selectedCommitFile == f.path ? c.selection : Colors.transparent,
                          child: InkWell(
                            onTap: () => ctl.selectCommitFile(f.path),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
                              child: Text('${changeLetter(f.change)}  ${f.path}', style: context.mono, overflow: TextOverflow.ellipsis),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
                VerticalDivider(width: 1, color: c.border),
                Expanded(child: ctl.commitDiff == null ? const SizedBox.shrink() : DiffView(diff: ctl.commitDiff!)),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

// ---- branches -----------------------------------------------------------------------------

class _BranchesList extends StatelessWidget {
  const _BranchesList({required this.controller});

  final SourceControlController controller;

  Future<void> _new(BuildContext context) async {
    final v = await askFields(
      context,
      title: 'New branch',
      confirm: 'Create and Switch',
      fields: const <String>['Name'],
      message: 'The branch starts from the current commit. Uncommitted changes come along.',
    );
    if (v != null) {
      await controller.createBranch(v.single);
    }
  }

  Future<void> _delete(BuildContext context, GitBranchDto b) async {
    final ok = await confirmAction(
      context,
      title: 'Delete branch ${b.name}?',
      message: 'The branch name is removed. If its commits are not on another branch, they are only kept until Git cleans up.',
    );
    if (!ok) {
      return;
    }
    await controller.deleteBranch(b.name);
  }

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final idle = ctl.busy == null;
    final local = ctl.branches.where((GitBranchDto b) => !b.remote).toList();
    final remote = ctl.branches.where((GitBranchDto b) => b.remote).toList();
    Widget row(GitBranchDto b) => ListTile(
      key: ValueKey<String>('scm-branch-${b.name}'),
      dense: true,
      selected: b.current,
      leading: Icon(b.current ? Icons.check : (b.remote ? Icons.cloud_outlined : Icons.call_split), size: 18),
      title: Text(b.name),
      subtitle: Text('${b.summary} · ${describeTime(b.time)}', maxLines: 1, overflow: TextOverflow.ellipsis),
      trailing: b.current
          ? null
          : PopupMenuButton<String>(
              key: ValueKey<String>('scm-branch-menu-${b.name}'),
              tooltip: 'Branch actions',
              enabled: idle,
              onSelected: (String a) async {
                switch (a) {
                  case 'checkout':
                    await ctl.checkout(b.name);
                  case 'merge':
                    await ctl.merge(b.name);
                  case 'delete':
                    if (context.mounted) {
                      await _delete(context, b);
                    }
                }
              },
              itemBuilder: (BuildContext context) => <PopupMenuEntry<String>>[
                PopupMenuItem<String>(value: 'checkout', child: Text(b.remote ? 'Check Out as Local Branch' : 'Switch To')),
                PopupMenuItem<String>(value: 'merge', child: Text('Merge into ${ctl.status?.branch ?? 'current'}')),
                if (!b.remote) const PopupMenuItem<String>(value: 'delete', child: Text('Delete…')),
              ],
            ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Branches',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('scm-new-branch'),
              icon: Icons.add,
              tooltip: 'New branch',
              onPressed: idle && ctl.status?.headCommit != null ? () => _new(context) : null,
            ),
          ],
        ),
        Expanded(
          child: ListView(
            children: <Widget>[
              if (local.isEmpty)
                Padding(
                  padding: const EdgeInsets.all(HdsSpace.lg),
                  child: Text(
                    'Make the first commit to create ${ctl.status?.branch ?? 'the branch'}.',
                    style: TextStyle(color: c.textMuted),
                  ),
                ),
              for (final b in local) row(b),
              if (remote.isNotEmpty) ...<Widget>[const _SectionHeader(title: 'Remote branches', count: 0), for (final b in remote) row(b)],
            ],
          ),
        ),
      ],
    );
  }
}

// ---- stashes ------------------------------------------------------------------------------

class _StashList extends StatelessWidget {
  const _StashList({required this.controller});

  final SourceControlController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final idle = ctl.busy == null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Stashes',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('scm-stash-save'),
              icon: Icons.archive_outlined,
              tooltip: 'Stash all changes, including new files',
              onPressed: idle && ctl.files.isNotEmpty && !ctl.merging
                  ? () async {
                      final v = await askFields(
                        context,
                        title: 'Stash changes',
                        confirm: 'Stash',
                        fields: const <String>['Description'],
                        initial: const <String>['Work in progress'],
                        message: 'Your changes, including new files, are put aside and the project goes back to the last commit.',
                      );
                      if (v != null) {
                        await ctl.stashSave(v.single);
                      }
                    }
                  : null,
            ),
          ],
        ),
        Expanded(
          child: ctl.stashes.isEmpty
              ? const EmptyState(
                  icon: Icons.archive_outlined,
                  title: 'No stashes',
                  message: 'Stash changes to put them aside and come back to them later.',
                )
              : ListView(
                  children: <Widget>[
                    for (final s in ctl.stashes)
                      ListTile(
                        key: ValueKey<String>('scm-stash-${s.index}'),
                        dense: true,
                        leading: const Icon(Icons.archive_outlined, size: 18),
                        title: Text(s.message, maxLines: 1, overflow: TextOverflow.ellipsis),
                        subtitle: Text('stash@{${s.index}}'),
                        trailing: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            ToolbarIconButton(
                              key: ValueKey<String>('scm-stash-pop-${s.index}'),
                              icon: Icons.unarchive_outlined,
                              tooltip: 'Apply and remove',
                              onPressed: idle ? () => ctl.stashApply(s.index, pop: true) : null,
                            ),
                            ToolbarIconButton(
                              icon: Icons.content_paste_go,
                              tooltip: 'Apply and keep',
                              onPressed: idle ? () => ctl.stashApply(s.index, pop: false) : null,
                            ),
                            ToolbarIconButton(
                              key: ValueKey<String>('scm-stash-drop-${s.index}'),
                              icon: Icons.delete_outline,
                              tooltip: 'Drop',
                              onPressed: idle
                                  ? () async {
                                      final ok = await confirmAction(
                                        context,
                                        title: 'Drop this stash?',
                                        message: 'The stashed changes are deleted and cannot be applied again.',
                                        confirm: 'Drop',
                                      );
                                      if (ok) {
                                        await ctl.stashDrop(s.index);
                                      }
                                    }
                                  : null,
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
        ),
      ],
    );
  }
}

// ---- remotes ------------------------------------------------------------------------------

class _RemotesList extends StatelessWidget {
  const _RemotesList({required this.controller});

  final SourceControlController controller;

  Future<void> _add(BuildContext context) async {
    final v = await askFields(
      context,
      title: 'Add remote',
      confirm: 'Add',
      fields: const <String>['Name', 'Address'],
      initial: <String>[if (controller.remotes.isEmpty) 'origin' else ''],
      message:
          'An https:// address or a folder on this computer. SSH and plain http:// addresses are not supported. '
          'Do not put a password in the address: add a token after.',
    );
    if (v != null) {
      await controller.addRemote(v[0], v[1]);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final idle = ctl.busy == null;
    final engine = AppScope.of(context).engine;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Remotes',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('scm-add-remote'),
              icon: Icons.add,
              tooltip: 'Add remote',
              onPressed: idle ? () => _add(context) : null,
            ),
          ],
        ),
        Expanded(
          child: ctl.remotes.isEmpty
              ? const EmptyState(
                  icon: Icons.cloud_outlined,
                  title: 'No remotes',
                  message: 'Add a shared repository (on a Git host or in a folder) to fetch, pull and push.',
                )
              : ListView(
                  children: <Widget>[
                    for (final r in ctl.remotes)
                      Padding(
                        key: ValueKey<String>('scm-remote-${r.name}'),
                        padding: const EdgeInsets.all(HdsSpace.md),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Row(
                              children: <Widget>[
                                Text(r.name, style: context.text.titleSmall),
                                const SizedBox(width: HdsSpace.sm),
                                StatusBadge(label: r.local ? 'Folder' : 'HTTPS', tone: HdsTone.neutral),
                                if (!r.local) ...<Widget>[
                                  const SizedBox(width: HdsSpace.xs),
                                  StatusBadge(
                                    label: r.hasToken ? 'Token saved' : 'No token',
                                    tone: r.hasToken ? HdsTone.success : HdsTone.neutral,
                                  ),
                                ],
                              ],
                            ),
                            SelectableText(r.url, style: context.mono.copyWith(color: c.textMuted)),
                            Wrap(
                              spacing: HdsSpace.xs,
                              children: <Widget>[
                                TextButton(onPressed: idle ? () => ctl.fetch(r.name) : null, child: const Text('Fetch')),
                                TextButton(onPressed: idle && !ctl.merging ? () => ctl.pull(r.name) : null, child: const Text('Pull')),
                                TextButton(
                                  key: ValueKey<String>('scm-remote-push-${r.name}'),
                                  onPressed: idle && ctl.status?.branch != null ? () => pushFlow(context, ctl, r.name) : null,
                                  child: const Text('Push…'),
                                ),
                                if (!r.local)
                                  TextButton(
                                    key: ValueKey<String>('scm-token-${r.name}'),
                                    onPressed: idle
                                        ? () async {
                                            final t = await askToken(context, engine, r.url);
                                            if (t != null) {
                                              await ctl.setToken(r.url, t.$1, t.$2);
                                            }
                                          }
                                        : null,
                                    child: Text(r.hasToken ? 'Replace Token' : 'Add Token'),
                                  ),
                                if (isGithubRemote(r.url))
                                  Tooltip(
                                    message: engine.gitGithubSignInAvailable()
                                        ? 'Sign in on GitHub in your browser; the token is saved for github.com'
                                        : 'GitHub sign-in is not set up in this build; add a token instead',
                                    child: TextButton(
                                      key: ValueKey<String>('scm-gh-sign-in-${r.name}'),
                                      onPressed: idle && engine.gitGithubSignInAvailable()
                                          ? () async {
                                              if (await signInWithGithub(context, engine)) {
                                                await ctl.signedInToGithub();
                                              }
                                            }
                                          : null,
                                      child: const Text('Sign In with GitHub'),
                                    ),
                                  ),
                                if (r.hasToken)
                                  TextButton(onPressed: idle ? () => ctl.forgetToken(r.url) : null, child: const Text('Forget Token')),
                                TextButton(
                                  onPressed: idle
                                      ? () async {
                                          final ok = await confirmAction(
                                            context,
                                            title: 'Remove remote ${r.name}?',
                                            message: 'Only the link is removed; nothing on the remote changes.',
                                            confirm: 'Remove',
                                          );
                                          if (ok) {
                                            await ctl.removeRemote(r.name);
                                          }
                                        }
                                      : null,
                                  child: const Text('Remove'),
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
        ),
      ],
    );
  }
}

/// Keep Ours and Take Theirs replace the file in the working folder,
/// discarding the other side's changes and any edits made to the file.
Future<void> _confirmResolve(BuildContext context, SourceControlController ctl, String path, String side) async {
  final ours = side == 'ours';
  final ok = await confirmAction(
    context,
    title: ours ? 'Keep your version?' : 'Take their version?',
    message: ours
        ? '"$path" is replaced with your version. Their changes to it, and any edits you made while resolving, are discarded.'
        : '"$path" is replaced with their version. Your changes to it, and any edits you made while resolving, are discarded.',
    confirm: ours ? 'Keep Ours' : 'Take Theirs',
  );
  if (ok && context.mounted) {
    await ctl.resolve(path, side);
  }
}
