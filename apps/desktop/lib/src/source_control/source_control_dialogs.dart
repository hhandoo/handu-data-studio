import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../engine/engine.dart';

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
                      padding: const EdgeInsets.symmetric(vertical: 2),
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

/// Ask for a token for [url]'s host and where to keep it. Returns
/// (token, store) or null.
Future<(String, String)?> askToken(BuildContext context, Engine engine, String url) async {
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
