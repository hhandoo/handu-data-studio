import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';
import '../app/app_controller.dart' show describeError;
import '../platform/links.dart';

/// A small form: labelled text fields, returned in order, or null on cancel.
class FieldsDialog extends StatefulWidget {
  const FieldsDialog({
    super.key,
    required this.title,
    required this.confirm,
    required this.fields,
    this.message,
    this.obscure = const <int>{},
    this.initial = const <String>[],
  });

  final String title;
  final String confirm;
  final List<String> fields;
  final String? message;
  final Set<int> obscure;
  final List<String> initial;

  @override
  State<FieldsDialog> createState() => _FieldsDialogState();
}

class _FieldsDialogState extends State<FieldsDialog> {
  late final List<TextEditingController> _text = <TextEditingController>[
    for (var i = 0; i < widget.fields.length; i++) TextEditingController(text: i < widget.initial.length ? widget.initial[i] : ''),
  ];

  @override
  void dispose() {
    for (final t in _text) {
      t.dispose();
    }
    super.dispose();
  }

  void _submit() {
    final values = _text.map((TextEditingController t) => t.text.trim()).toList();
    if (values.any((String v) => v.isEmpty)) {
      return;
    }
    Navigator.pop(context, values);
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: SizedBox(
      width: 440,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (widget.message != null) ...<Widget>[
            Text(widget.message!, style: TextStyle(color: context.hds.textMuted)),
            const SizedBox(height: HdsSpace.lg),
          ],
          for (var i = 0; i < widget.fields.length; i++)
            Padding(
              padding: const EdgeInsets.only(bottom: HdsSpace.md),
              child: TextField(
                key: ValueKey<String>('field-${widget.fields[i]}'),
                controller: _text[i],
                autofocus: i == 0,
                obscureText: widget.obscure.contains(i),
                decoration: InputDecoration(labelText: widget.fields[i]),
                onSubmitted: (_) => _submit(),
              ),
            ),
        ],
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(key: const ValueKey<String>('fields-confirm'), onPressed: _submit, child: Text(widget.confirm)),
    ],
  );
}

Future<List<String>?> askFields(
  BuildContext context, {
  required String title,
  required String confirm,
  required List<String> fields,
  String? message,
  Set<int> obscure = const <int>{},
  List<String> initial = const <String>[],
}) => showDialog<List<String>>(
  context: context,
  builder: (BuildContext ctx) =>
      FieldsDialog(title: title, confirm: confirm, fields: fields, message: message, obscure: obscure, initial: initial),
);

/// A list of scanner findings, blocking ones first.
class FindingsList extends StatelessWidget {
  const FindingsList({super.key, required this.findings});

  final List<GitFindingDto> findings;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final sorted = <GitFindingDto>[...findings.where((GitFindingDto f) => f.blocking), ...findings.where((GitFindingDto f) => !f.blocking)];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        for (final f in sorted)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: HdsSpace.xs),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Icon(f.blocking ? Icons.block : Icons.warning_amber_rounded, size: 18, color: f.blocking ? c.danger : c.warning),
                const SizedBox(width: HdsSpace.sm),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(f.line == null ? f.path : '${f.path}:${f.line}', style: context.mono),
                      Text(f.message, style: TextStyle(color: c.textMuted)),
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

/// Shows what stopped a commit. Returns true when the person accepts the
/// warnings (only offered when nothing blocks).
Future<bool> showCommitFindings(BuildContext context, List<GitFindingDto> findings) async {
  final blocking = findings.any((GitFindingDto f) => f.blocking);
  final ok = await showDialog<bool>(
    context: context,
    builder: (BuildContext ctx) => AlertDialog(
      title: Text(blocking ? 'The commit was stopped' : 'Check these before committing'),
      content: SizedBox(
        width: 520,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Text(
                blocking
                    ? 'These files look like secrets or credentials. Unstage them (and add them to .gitignore) before committing.'
                    : 'These lines may contain secrets. Commit only if you are sure they are safe to share.',
              ),
              const SizedBox(height: HdsSpace.md),
              FindingsList(findings: findings),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(blocking ? 'Close' : 'Cancel')),
        if (!blocking)
          FilledButton(
            key: const ValueKey<String>('commit-anyway'),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Commit Anyway'),
          ),
      ],
    ),
  );
  return ok ?? false;
}

/// The transmission review before a push: where it goes, the commits and
/// files it sends, and what the scanner found. Returns `accept_warnings`
/// when the person confirms, null when they cancel.
class PushReviewDialog extends StatefulWidget {
  const PushReviewDialog({super.key, required this.preview});

  final GitPushPreviewDto preview;

  @override
  State<PushReviewDialog> createState() => _PushReviewDialogState();
}

class _PushReviewDialogState extends State<PushReviewDialog> {
  bool _accepted = false;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final p = widget.preview;
    final blocking = p.findings.any((GitFindingDto f) => f.blocking);
    final warnings = p.findings.isNotEmpty && !blocking;
    final reason = p.blockedOffline
        ? 'Offline mode is on. Turn it off in Settings to push to this remote.'
        : blocking
        ? 'Files that look like secrets would be sent. Remove them from these commits first.'
        : p.behind > 0
        ? 'The remote has ${p.behind} commit(s) you do not have. Pull first.'
        : p.commits.isEmpty
        ? 'Nothing to push: the remote already has these commits.'
        : null;
    final canPush = reason == null && (!warnings || _accepted);
    return AlertDialog(
      title: const Text('Review push'),
      content: SizedBox(
        width: 600,
        height: 460,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text('${p.branch} → ${p.remote}${p.newBranch ? ' (new branch)' : ''}', style: context.text.titleSmall),
            SelectableText(p.url, style: context.mono.copyWith(color: c.textMuted)),
            const SizedBox(height: HdsSpace.md),
            if (reason != null)
              Padding(
                padding: const EdgeInsets.only(bottom: HdsSpace.md),
                child: Text(
                  reason,
                  key: const ValueKey<String>('push-blocked'),
                  style: TextStyle(color: c.danger),
                ),
              ),
            Expanded(
              child: ListView(
                children: <Widget>[
                  Text('${p.commits.length} commit(s)', style: context.text.labelLarge),
                  for (final cm in p.commits)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: HdsSpace.xxs),
                      child: Text('${cm.shortId}  ${cm.summary}  — ${cm.author}', style: context.mono),
                    ),
                  const SizedBox(height: HdsSpace.md),
                  Text('${p.files.length} file(s) change', style: context.text.labelLarge),
                  for (final f in p.files)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 1),
                      child: Text('${changeLetter(f.change)}  ${f.path}', style: context.mono),
                    ),
                  if (p.findings.isNotEmpty) ...<Widget>[
                    const SizedBox(height: HdsSpace.md),
                    Text('Scanner findings', style: context.text.labelLarge),
                    FindingsList(findings: p.findings),
                  ],
                ],
              ),
            ),
            if (warnings && reason == null)
              CheckboxListTile(
                key: const ValueKey<String>('push-accept-warnings'),
                contentPadding: EdgeInsets.zero,
                value: _accepted,
                onChanged: (bool? v) => setState(() => _accepted = v ?? false),
                title: const Text('I have checked the findings and they are safe to share'),
              ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          key: const ValueKey<String>('push-confirm'),
          onPressed: canPush ? () => Navigator.pop(context, warnings) : null,
          child: const Text('Push'),
        ),
      ],
    );
  }
}

/// One letter for a change kind, as in `git status --short`.
String changeLetter(String? change) => switch (change) {
  'added' => 'A',
  'modified' => 'M',
  'deleted' => 'D',
  'renamed' => 'R',
  'type_changed' => 'T',
  'untracked' => 'U',
  _ => ' ',
};

/// Where a token can be kept (`os` or `file`), or null after telling the
/// person that there is no such place.
Future<String?> tokenStore(BuildContext context, Engine engine) async {
  final r = await _tokenStore(context, engine);
  return r?.$1;
}

Future<(String, String)?> _tokenStore(BuildContext context, Engine engine) async {
  CredentialStatusDto? cs;
  try {
    cs = await engine.credentialStatus();
  } catch (e) {
    cs = null;
  }
  if (!context.mounted) {
    return null;
  }
  final store = cs == null
      ? null
      : cs.osVaultAvailable
      ? 'os'
      : cs.fileVaultExists && cs.fileVaultUnlocked
      ? 'file'
      : null;
  if (store == null) {
    await showDialog<void>(
      context: context,
      builder: (BuildContext ctx) => AlertDialog(
        title: const Text('No place to keep the token'),
        content: const SizedBox(
          width: 420,
          child: Text(
            'Tokens are kept only in the system credential vault or the encrypted credential file. '
            'The system vault is not available, so create or unlock the encrypted credential file in the Connection Manager first.',
          ),
        ),
        actions: <Widget>[TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Close'))],
      ),
    );
    return null;
  }
  final where = store == 'os'
      ? (cs!.osVaultName.isEmpty ? 'the system credential vault' : cs.osVaultName)
      : 'the encrypted credential file';
  return (store, where);
}

/// Ask for a token for [url]'s host and where to keep it. Returns
/// (token, store) or null.
Future<(String, String)?> askToken(BuildContext context, Engine engine, String url) async {
  final place = await _tokenStore(context, engine);
  if (place == null || !context.mounted) {
    return null;
  }
  final (store, where) = place;
  final v = await askFields(
    context,
    title: 'Token for this remote',
    confirm: 'Save Token',
    fields: const <String>['Token'],
    obscure: const <int>{0},
    message:
        'A personal access token for $url. It is kept in $where, sent only to this host when you fetch, pull or push, and never shown again.',
  );
  return v == null ? null : (v.single, store);
}

/// Ask for the name and email written into commits. Returns (name, email).
Future<(String, String)?> askIdentity(BuildContext context, {String name = '', String email = ''}) async {
  final v = await askFields(
    context,
    title: 'Name and email for commits',
    confirm: 'Save',
    fields: const <String>['Name', 'Email'],
    initial: <String>[name, email],
    message: 'Stored in this repository’s settings and written into each commit you make. Nothing is sent anywhere.',
  );
  return v == null ? null : (v[0], v[1]);
}

/// Whether [url] is a remote on github.com, where GitHub sign-in applies.
bool isGithubRemote(String url) {
  final u = Uri.tryParse(url.trim());
  return u != null && u.scheme == 'https' && u.host.toLowerCase() == 'github.com';
}

/// Sign in to GitHub with the device flow (ADR-0050). Returns true once a
/// token for github.com is saved.
Future<bool> signInWithGithub(BuildContext context, Engine engine) async {
  final store = await tokenStore(context, engine);
  if (store == null || !context.mounted) {
    return false;
  }
  final ok = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (BuildContext ctx) => _GithubSignInDialog(engine: engine, store: store),
  );
  return ok ?? false;
}

class _GithubSignInDialog extends StatefulWidget {
  const _GithubSignInDialog({required this.engine, required this.store});

  final Engine engine;
  final String store;

  @override
  State<_GithubSignInDialog> createState() => _GithubSignInDialogState();
}

class _GithubSignInDialogState extends State<_GithubSignInDialog> {
  GithubSignInDto? _code;
  String? _error;
  bool _done = false;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    unawaited(_start());
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (!_done) {
      unawaited(widget.engine.gitGithubCancelSignIn());
    }
    super.dispose();
  }

  Future<void> _start() async {
    try {
      final code = await widget.engine.gitGithubStartSignIn();
      if (!mounted) {
        return;
      }
      setState(() => _code = code);
      _schedule(code.intervalSecs);
    } on Object catch (e) {
      if (mounted) {
        setState(() {
          _done = true;
          _error = describeError(e);
        });
      }
    }
  }

  void _schedule(int seconds) {
    _timer?.cancel();
    _timer = Timer(Duration(seconds: seconds.clamp(1, 120)), () => unawaited(_poll()));
  }

  Future<void> _poll() async {
    try {
      final r = await widget.engine.gitGithubPollSignIn(widget.store);
      if (!mounted) {
        return;
      }
      switch (r.state) {
        case 'pending':
          _schedule(r.intervalSecs);
        case 'signed_in':
          _done = true;
          Navigator.pop(context, true);
        case 'denied':
          setState(() {
            _done = true;
            _error = 'Sign-in was declined on GitHub. Nothing was saved.';
          });
        default:
          setState(() {
            _done = true;
            _error = 'The code expired before it was entered. Start again to get a new one.';
          });
      }
    } on Object catch (e) {
      if (mounted) {
        setState(() {
          _done = true;
          _error = describeError(e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final code = _code;
    return AlertDialog(
      title: const Text('Sign in to GitHub'),
      content: SizedBox(
        width: 440,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (_error != null)
              Text(
                _error!,
                key: const ValueKey<String>('scm-gh-error'),
                style: TextStyle(color: context.hds.danger),
              )
            else if (code == null)
              const Row(
                children: <Widget>[
                  HdsSpinner(size: 16, strokeWidth: 2),
                  SizedBox(width: HdsSpace.sm),
                  Text('Asking GitHub for a code…'),
                ],
              )
            else ...<Widget>[
              const Text('Open GitHub\'s sign-in page in your browser and enter this code:'),
              const SizedBox(height: HdsSpace.sm),
              Row(
                children: <Widget>[
                  SelectableText(
                    code.userCode,
                    key: const ValueKey<String>('scm-gh-code'),
                    style: context.mono.copyWith(fontSize: HdsType.display),
                  ),
                  const SizedBox(width: HdsSpace.sm),
                  IconButton(
                    tooltip: 'Copy the code',
                    icon: const Icon(Icons.copy, size: 16),
                    onPressed: () => unawaited(Clipboard.setData(ClipboardData(text: code.userCode))),
                  ),
                ],
              ),
              SelectableText(code.verificationUri, style: context.mono),
              const SizedBox(height: HdsSpace.sm),
              Text(
                'The app waits for GitHub to confirm. It asks for access to your repositories (push and pull) only, '
                'and keeps the token in ${widget.store == 'os' ? 'the system credential vault' : 'the encrypted credential file'}.',
                style: context.text.bodySmall,
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        if (code != null && _error == null)
          TextButton(
            key: const ValueKey<String>('scm-gh-open'),
            onPressed: () => unawaited(openGithubPage(code.verificationUri)),
            child: const Text('Open GitHub'),
          ),
        TextButton(
          key: const ValueKey<String>('scm-gh-cancel'),
          onPressed: () => Navigator.pop(context, false),
          child: Text(_error == null ? 'Cancel' : 'Close'),
        ),
      ],
    );
  }
}
