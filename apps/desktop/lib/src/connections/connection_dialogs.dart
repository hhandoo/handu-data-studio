import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import 'connections_controller.dart';

/// Preset colours for connection colour coding (hex, ARGB).
const List<String> connectionColors = <String>['#E5484D', '#F76B15', '#FFC53D', '#46A758', '#0090FF', '#8E4EC6', '#6E6E6E'];

Color? parseConnectionColor(String? hex) {
  if (hex == null || !hex.startsWith('#') || hex.length != 7) {
    return null;
  }
  final v = int.tryParse(hex.substring(1), radix: 16);
  return v == null ? null : Color(0xFF000000 | v);
}

/// Ask for a single line of text. Returns null on cancel.
Future<String?> askText(
  BuildContext context, {
  required String title,
  String label = 'Name',
  String initial = '',
  bool obscure = false,
  String confirm = 'OK',
}) {
  return showDialog<String>(context: context, builder: (_) => _TextPromptDialog(title, label, initial, obscure, confirm));
}

/// Ask for a new passphrase twice. Returns null when cancelled, when it is
/// shorter than 8 characters or when the two entries differ; the user is
/// told why.
Future<String?> askNewPassphrase(BuildContext context, ConnectionsController ctl, String title, String confirm) async {
  final pass = await askText(context, title: title, label: 'Passphrase (at least 8 characters)', obscure: true, confirm: confirm);
  if (pass == null || !context.mounted) {
    return null;
  }
  if (pass.characters.length < 8) {
    ctl.app.notify('The passphrase must be at least 8 characters long.', isError: true);
    return null;
  }
  final again = await askText(context, title: 'Repeat the passphrase', label: 'Passphrase', obscure: true, confirm: confirm);
  if (again == null) {
    return null;
  }
  if (again != pass) {
    ctl.app.notify('The passphrases do not match.', isError: true);
    return null;
  }
  return pass;
}

/// Owns the text controller so it is disposed after the closing animation,
/// not while the field is still on screen.
class _TextPromptDialog extends StatefulWidget {
  const _TextPromptDialog(this.title, this.label, this.initial, this.obscure, this.confirm);

  final String title;
  final String label;
  final String initial;
  final bool obscure;
  final String confirm;

  @override
  State<_TextPromptDialog> createState() => _TextPromptDialogState();
}

class _TextPromptDialogState extends State<_TextPromptDialog> {
  late final TextEditingController _ctl = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: SizedBox(
        width: 360,
        child: TextField(
          controller: _ctl,
          autofocus: true,
          obscureText: widget.obscure,
          decoration: InputDecoration(labelText: widget.label),
          onSubmitted: (String v) => Navigator.of(context).pop(v),
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(onPressed: () => Navigator.of(context).pop(_ctl.text), child: Text(widget.confirm)),
      ],
    );
  }
}

/// Destructive-action confirmation.
Future<bool> confirmAction(BuildContext context, {required String title, required String message, String confirm = 'Delete'}) async {
  final ok = await showDialog<bool>(
    context: context,
    builder: (BuildContext context) => AlertDialog(
      title: Text(title),
      content: SizedBox(width: 420, child: Text(message)),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(false), child: const Text('Cancel')),
        FilledButton(onPressed: () => Navigator.of(context).pop(true), child: Text(confirm)),
      ],
    ),
  );
  return ok ?? false;
}

/// Connect, asking for a password or for the credential file passphrase
/// when needed. Returns true when connected.
Future<bool> connectFlow(BuildContext context, ConnectionsController ctl, String id) async {
  var result = await ctl.connect(id);
  for (var attempt = 0; attempt < 3; attempt++) {
    if (!context.mounted) {
      return false;
    }
    switch (result.status) {
      case ConnectStatus.connected:
        return true;
      case ConnectStatus.vaultLocked:
        final pass = await askText(context, title: 'Unlock credential file', label: 'Master passphrase', obscure: true, confirm: 'Unlock');
        if (pass == null) {
          return false;
        }
        final err = await ctl.unlockCredentialFile(pass);
        if (err != null) {
          ctl.app.notify(err, isError: true);
          continue;
        }
        result = await ctl.connect(id);
      case ConnectStatus.passwordRequired:
        final pw = await askText(
          context,
          title: 'Password for ${ctl.profile(id)?.name ?? 'connection'}',
          label: 'Password',
          obscure: true,
          confirm: 'Connect',
        );
        if (pw == null) {
          return false;
        }
        result = await ctl.connect(id, password: pw);
      case ConnectStatus.failed:
        ctl.app.notify('Could not connect: ${result.message ?? 'unknown error'}', isError: true);
        return false;
    }
  }
  return result.status == ConnectStatus.connected;
}

/// Create or edit a connection profile.
class ConnectionEditorDialog extends StatefulWidget {
  const ConnectionEditorDialog({super.key, required this.controller, this.existing, this.folderId});

  final ConnectionsController controller;
  final ConnectionProfileDto? existing;
  final String? folderId;

  static Future<ConnectionProfileDto?> show(
    BuildContext context,
    ConnectionsController controller, {
    ConnectionProfileDto? existing,
    String? folderId,
  }) => showDialog<ConnectionProfileDto>(
    context: context,
    builder: (_) => ConnectionEditorDialog(controller: controller, existing: existing, folderId: folderId),
  );

  @override
  State<ConnectionEditorDialog> createState() => _ConnectionEditorDialogState();
}

class _ConnectionEditorDialogState extends State<ConnectionEditorDialog> {
  late final ConnectionsController ctl = widget.controller;
  late String driverToken;
  final name = TextEditingController();
  final host = TextEditingController();
  final port = TextEditingController();
  final database = TextEditingController();
  final username = TextEditingController();
  final password = TextEditingController();
  final filePath = TextEditingController();
  final caPath = TextEditingController();
  final certPath = TextEditingController();
  final keyPath = TextEditingController();
  final connectTimeout = TextEditingController(text: '15');
  final queryTimeout = TextEditingController(text: '0');
  final tags = TextEditingController();
  final description = TextEditingController();
  TlsModeDto tlsMode = TlsModeDto.verifyFull;
  bool readOnly = false;
  bool favorite = false;
  String? color;
  String? folderId;
  bool savePassword = false;
  bool changePassword = false;
  late String passwordStore;
  TestResultDto? testResult;
  bool testing = false;
  bool saving = false;

  DriverInfoDto? get driverInfo => ctl.driver(driverToken);

  @override
  void initState() {
    super.initState();
    passwordStore = ctl.credentials?.recommendedStore ?? 'os';
    final e = widget.existing;
    final s = e?.settings;
    driverToken = s?.driver ?? (ctl.drivers.isNotEmpty ? ctl.drivers.first.token : 'postgres');
    folderId = e?.folderId ?? widget.folderId;
    if (e != null) {
      name.text = e.name;
      favorite = e.favorite;
      color = e.color;
      tags.text = e.tags.join(', ');
      description.text = e.description;
      savePassword = e.passwordStorage != 'none';
      if (savePassword) {
        passwordStore = e.passwordStorage;
      }
    }
    if (s != null) {
      host.text = s.host;
      port.text = '${s.port}';
      database.text = s.database;
      username.text = s.username;
      filePath.text = s.filePath;
      tlsMode = s.tlsMode;
      caPath.text = s.caCertPath;
      certPath.text = s.clientCertPath;
      keyPath.text = s.clientKeyPath;
      readOnly = s.readOnly;
      connectTimeout.text = '${s.connectTimeoutSecs}';
      queryTimeout.text = '${s.queryTimeoutSecs}';
    } else {
      _applyDriverDefaults();
    }
    host.addListener(_hostChanged);
  }

  /// The unverified-server warning depends on the host.
  void _hostChanged() {
    if (mounted) {
      setState(() {});
    }
  }

  @override
  void dispose() {
    host.removeListener(_hostChanged);
    for (final c in _fields) {
      c.dispose();
    }
    super.dispose();
  }

  List<TextEditingController> get _fields => <TextEditingController>[
    name,
    host,
    port,
    database,
    username,
    password,
    filePath,
    caPath,
    certPath,
    keyPath,
    connectTimeout,
    queryTimeout,
    tags,
    description,
  ];

  void _applyDriverDefaults() {
    final d = driverInfo;
    if (d == null) {
      return;
    }
    port.text = d.fileBased ? '0' : '${d.defaultPort}';
    if (!d.fileBased && host.text.isEmpty) {
      host.text = 'localhost';
    }
    if (!d.capabilities.tls) {
      tlsMode = TlsModeDto.disable;
    } else if (tlsMode == TlsModeDto.disable || (tlsMode == TlsModeDto.prefer && !d.capabilities.tlsPrefer)) {
      // A server connection starts by checking the server's certificate;
      // weaker modes are a choice the user makes, never a default.
      tlsMode = TlsModeDto.verifyFull;
    }
  }

  ConnectionSettingsDto _settings() => ConnectionSettingsDto(
    driver: driverToken,
    host: host.text.trim(),
    port: int.tryParse(port.text.trim()) ?? 0,
    database: database.text.trim(),
    username: username.text,
    filePath: filePath.text.trim(),
    tlsMode: tlsMode,
    caCertPath: caPath.text.trim(),
    clientCertPath: certPath.text.trim(),
    clientKeyPath: keyPath.text.trim(),
    readOnly: readOnly,
    connectTimeoutSecs: int.tryParse(connectTimeout.text.trim()) ?? 15,
    queryTimeoutSecs: int.tryParse(queryTimeout.text.trim()) ?? 0,
  );

  bool get _hasSavedPassword => widget.existing != null && widget.existing!.passwordStorage != 'none';

  /// Whether the settings still send the password to the server, port and
  /// TLS settings it was saved for. The engine refuses to test the saved
  /// password otherwise, so a changed host must have the password typed.
  bool get _sameEndpoint {
    final s = widget.existing?.settings;
    if (s == null) {
      return false;
    }
    return s.driver == driverToken &&
        s.host.trim().toLowerCase() == host.text.trim().toLowerCase() &&
        '${s.port}' == port.text.trim() &&
        s.tlsMode == tlsMode &&
        s.caCertPath == caPath.text.trim() &&
        s.clientCertPath == certPath.text.trim() &&
        s.clientKeyPath == keyPath.text.trim();
  }

  /// The server's identity is not checked and the host is not this computer.
  bool get _unverifiedServer {
    if (tlsMode == TlsModeDto.verifyFull || (driverInfo?.fileBased ?? true)) {
      return false;
    }
    final h = host.text.trim().toLowerCase();
    return !(h == 'localhost' || h == '::1' || h == '[::1]' || h.startsWith('127.'));
  }

  Future<void> _test() async {
    setState(() {
      testing = true;
      testResult = null;
    });
    final typed = password.text.isNotEmpty || !_hasSavedPassword || changePassword || !_sameEndpoint;
    try {
      final r = await ctl.test(_settings(), password: typed ? password.text : null, profileId: typed ? null : widget.existing?.id);
      if (mounted) {
        setState(() => testResult = r);
      }
    } catch (e) {
      if (mounted) {
        setState(
          () => testResult = TestResultDto(
            ok: false,
            serverVersion: '',
            currentDatabase: '',
            elapsedMs: 0,
            errorKind: 'config',
            message: describeError(e),
          ),
        );
      }
    } finally {
      if (mounted) {
        setState(() => testing = false);
      }
    }
  }

  PasswordAction get _passwordAction {
    if (driverInfo?.fileBased ?? false) {
      return _hasSavedPassword ? PasswordAction.clear : PasswordAction.keep;
    }
    if (!savePassword) {
      return _hasSavedPassword ? PasswordAction.clear : PasswordAction.keep;
    }
    if (_hasSavedPassword && !changePassword && widget.existing!.passwordStorage == passwordStore) {
      return PasswordAction.keep;
    }
    return PasswordAction.save;
  }

  Future<void> _save() async {
    if (name.text.trim().isEmpty) {
      name.text = driverInfo?.fileBased ?? false
          ? filePath.text.split(RegExp(r'[\\/]')).last
          : '${host.text.trim()}/${database.text.trim()}';
    }
    setState(() => saving = true);
    final saved = await ctl.save(
      SaveConnectionRequest(
        id: widget.existing?.id,
        name: name.text.trim(),
        folderId: folderId,
        settings: _settings(),
        color: color,
        favorite: favorite,
        tags: tags.text.split(',').map((String t) => t.trim()).where((String t) => t.isNotEmpty).toList(),
        description: description.text,
        passwordAction: _passwordAction,
        password: _passwordAction == PasswordAction.save ? password.text : null,
        passwordStore: passwordStore,
      ),
    );
    if (!mounted) {
      return;
    }
    setState(() => saving = false);
    if (saved != null) {
      Navigator.of(context).pop(saved);
    }
  }

  Future<void> _browse(TextEditingController target, String label, List<String> ext) async {
    final p = await AppScope.of(context).dialogs.openLocation(label: label, extensions: ext);
    if (p != null && mounted) {
      setState(() => target.text = p);
    }
  }

  Widget _field(TextEditingController c, String label, {bool obscure = false, Widget? suffix, String? hint, Key? key}) => Padding(
    padding: const EdgeInsets.only(bottom: HdsSpace.sm),
    child: TextField(
      key: key,
      controller: c,
      obscureText: obscure,
      decoration: InputDecoration(labelText: label, hintText: hint, isDense: true, suffixIcon: suffix),
    ),
  );

  Widget _section(String title) => Padding(
    padding: const EdgeInsets.only(top: HdsSpace.md, bottom: HdsSpace.sm),
    child: Text(title, style: context.text.titleSmall),
  );

  @override
  Widget build(BuildContext context) {
    final d = driverInfo;
    final fileBased = d?.fileBased ?? false;
    final caps = d?.capabilities;
    final cred = ctl.credentials;
    final fileVaultReady = cred?.fileVaultUnlocked ?? false;
    return AlertDialog(
      title: Text(widget.existing == null ? 'New Connection' : 'Edit Connection'),
      content: SizedBox(
        width: 560,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              DropdownButtonFormField<String>(
                key: const Key('editor.driver'),
                isExpanded: true,
                initialValue: driverToken,
                decoration: const InputDecoration(labelText: 'Database type', isDense: true),
                items: <DropdownMenuItem<String>>[
                  for (final x in ctl.drivers) DropdownMenuItem<String>(value: x.token, child: Text(x.label)),
                ],
                onChanged: (String? v) => setState(() {
                  driverToken = v ?? driverToken;
                  _applyDriverDefaults();
                  testResult = null;
                }),
              ),
              const SizedBox(height: HdsSpace.sm),
              _field(name, 'Connection name', key: const Key('editor.name')),
              _section(fileBased ? 'Database file' : 'Server'),
              if (fileBased)
                _field(
                  filePath,
                  'File path',
                  key: const Key('editor.file'),
                  suffix: IconButton(
                    tooltip: 'Browse',
                    icon: const Icon(Icons.folder_open, size: 18),
                    onPressed: () => _browse(filePath, 'Database files', const <String>[]),
                  ),
                )
              else ...<Widget>[
                Row(
                  children: <Widget>[
                    Expanded(flex: 3, child: _field(host, 'Host', key: const Key('editor.host'))),
                    const SizedBox(width: HdsSpace.sm),
                    Expanded(child: _field(port, 'Port', key: const Key('editor.port'))),
                  ],
                ),
                _field(database, 'Database', key: const Key('editor.database')),
                _field(username, 'User', key: const Key('editor.user')),
                if (_hasSavedPassword && !changePassword)
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: Text(
                          'Password saved in ${widget.existing!.passwordStorage == 'os' ? cred?.osVaultName ?? 'the OS vault' : 'the encrypted credential file'}.',
                        ),
                      ),
                      TextButton(onPressed: () => setState(() => changePassword = true), child: const Text('Change')),
                    ],
                  )
                else
                  _field(password, 'Password', obscure: true, key: const Key('editor.password')),
                CheckboxListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  value: savePassword,
                  onChanged: (bool? v) => setState(() => savePassword = v ?? false),
                  title: const Text('Save password'),
                  subtitle: const Text('Stored in a credential vault, never in plain text. Otherwise you are asked on connect.'),
                ),
                if (savePassword)
                  SegmentedButton<String>(
                    segments: <ButtonSegment<String>>[
                      ButtonSegment<String>(
                        value: 'os',
                        enabled: cred?.osVaultAvailable ?? false,
                        label: Text(cred?.osVaultName ?? 'OS vault'),
                      ),
                      const ButtonSegment<String>(value: 'file', label: Text('Encrypted file')),
                    ],
                    selected: <String>{passwordStore},
                    onSelectionChanged: (Set<String> v) => setState(() => passwordStore = v.first),
                  ),
                if (savePassword && passwordStore == 'file' && !fileVaultReady)
                  Padding(
                    padding: const EdgeInsets.only(top: HdsSpace.sm),
                    child: Row(
                      children: <Widget>[
                        Expanded(
                          child: Text(
                            (cred?.fileVaultExists ?? false)
                                ? 'The credential file is locked.'
                                : 'No encrypted credential file exists yet.',
                            style: TextStyle(color: context.hds.warning),
                          ),
                        ),
                        TextButton(
                          onPressed: () async {
                            await credentialFileFlow(context, ctl);
                            if (mounted) {
                              setState(() {});
                            }
                          },
                          child: Text((cred?.fileVaultExists ?? false) ? 'Unlock…' : 'Create…'),
                        ),
                      ],
                    ),
                  ),
                if (caps?.tls ?? false) ...<Widget>[
                  _section('SSL / TLS'),
                  DropdownButtonFormField<TlsModeDto>(
                    isExpanded: true,
                    initialValue: tlsMode,
                    decoration: const InputDecoration(labelText: 'Mode', isDense: true),
                    items: <DropdownMenuItem<TlsModeDto>>[
                      const DropdownMenuItem<TlsModeDto>(value: TlsModeDto.disable, child: Text('Disable')),
                      if (caps!.tlsPrefer)
                        const DropdownMenuItem<TlsModeDto>(value: TlsModeDto.prefer, child: Text('Prefer (use when offered)')),
                      const DropdownMenuItem<TlsModeDto>(value: TlsModeDto.require, child: Text('Require (encrypt, no verification)')),
                      const DropdownMenuItem<TlsModeDto>(
                        value: TlsModeDto.verifyFull,
                        child: Text('Verify full (certificate and host name)'),
                      ),
                    ],
                    onChanged: (TlsModeDto? v) => setState(() => tlsMode = v ?? tlsMode),
                  ),
                  if (_unverifiedServer)
                    Padding(
                      key: const Key('editor.tlsWarning'),
                      padding: const EdgeInsets.only(top: HdsSpace.xs),
                      child: Text(
                        tlsMode == TlsModeDto.disable
                            ? 'The password and data travel unencrypted, and the server\'s identity is not checked.'
                            : 'The server\'s identity is not checked: anyone on the network path can pose as it and receive the password.',
                        style: TextStyle(color: Theme.of(context).colorScheme.error, fontSize: 12),
                      ),
                    ),
                  const SizedBox(height: HdsSpace.sm),
                  if (tlsMode != TlsModeDto.disable) ...<Widget>[
                    _field(
                      caPath,
                      'CA certificate (PEM)',
                      hint: driverToken == 'postgres'
                          ? 'Empty: operating system trust store'
                          : 'Empty: the Mozilla roots built into the driver (a file adds to them)',
                      suffix: IconButton(
                        icon: const Icon(Icons.folder_open, size: 18),
                        onPressed: () => _browse(caPath, 'Certificates', const <String>[]),
                      ),
                    ),
                    _field(
                      certPath,
                      'Client certificate (PEM)',
                      suffix: IconButton(
                        icon: const Icon(Icons.folder_open, size: 18),
                        onPressed: () => _browse(certPath, 'Certificates', const <String>[]),
                      ),
                    ),
                    _field(
                      keyPath,
                      'Client key (PEM)',
                      suffix: IconButton(
                        icon: const Icon(Icons.folder_open, size: 18),
                        onPressed: () => _browse(keyPath, 'Keys', const <String>[]),
                      ),
                    ),
                  ],
                ],
              ],
              _section('Options'),
              SwitchListTile(
                key: const Key('editor.readOnly'),
                dense: true,
                contentPadding: EdgeInsets.zero,
                value: readOnly,
                onChanged: (bool v) => setState(() => readOnly = v),
                title: const Text('Read-only'),
                subtitle: const Text('Only statements that read data are allowed.'),
              ),
              Row(
                children: <Widget>[
                  if (!fileBased) ...<Widget>[
                    Expanded(child: _field(connectTimeout, 'Connect timeout (s)')),
                    const SizedBox(width: HdsSpace.sm),
                  ],
                  Expanded(child: _field(queryTimeout, 'Query timeout (s, 0 = none)')),
                ],
              ),
              _section('Organization'),
              DropdownButtonFormField<String?>(
                isExpanded: true,
                initialValue: folderId,
                decoration: const InputDecoration(labelText: 'Folder', isDense: true),
                items: <DropdownMenuItem<String?>>[
                  const DropdownMenuItem<String?>(child: Text('(none)')),
                  for (final f in ctl.folders) DropdownMenuItem<String?>(value: f.id, child: Text(ctl.folderPath(f.id))),
                ],
                onChanged: (String? v) => setState(() => folderId = v),
              ),
              const SizedBox(height: HdsSpace.sm),
              Row(
                children: <Widget>[
                  const Text('Color '),
                  for (final hex in <String?>[null, ...connectionColors])
                    InkWell(
                      onTap: () => setState(() => color = hex),
                      child: Container(
                        margin: const EdgeInsets.all(3),
                        width: 20,
                        height: 20,
                        decoration: BoxDecoration(
                          color: parseConnectionColor(hex) ?? Colors.transparent,
                          shape: BoxShape.circle,
                          border: Border.all(color: color == hex ? context.hds.accent : context.hds.border, width: color == hex ? 2 : 1),
                        ),
                      ),
                    ),
                  const Spacer(),
                  const Text('Favorite'),
                  Checkbox(value: favorite, onChanged: (bool? v) => setState(() => favorite = v ?? false)),
                ],
              ),
              _field(tags, 'Tags (comma separated)'),
              _field(description, 'Description'),
              if (testing) const LinearProgressIndicator(minHeight: 2),
              if (testResult != null) _TestResultView(result: testResult!),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(key: const Key('editor.test'), onPressed: testing ? null : _test, child: const Text('Test Connection')),
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(key: const Key('editor.save'), onPressed: saving ? null : _save, child: const Text('Save')),
      ],
    );
  }
}

class _TestResultView extends StatelessWidget {
  const _TestResultView({required this.result});

  final TestResultDto result;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      margin: const EdgeInsets.only(top: HdsSpace.sm),
      padding: const EdgeInsets.all(HdsSpace.sm),
      decoration: BoxDecoration(
        border: Border.all(color: result.ok ? c.accent : c.danger),
        borderRadius: BorderRadius.circular(4),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Icon(result.ok ? Icons.check_circle_outline : Icons.error_outline, size: 18, color: result.ok ? c.accent : c.danger),
          const SizedBox(width: HdsSpace.sm),
          Expanded(
            child: SelectableText(
              result.ok
                  ? 'Connected in ${result.elapsedMs} ms\n${result.serverVersion}\nDatabase: ${result.currentDatabase}'
                  : 'Connection failed (${result.errorKind ?? 'error'}): ${result.message ?? ''}',
            ),
          ),
        ],
      ),
    );
  }
}

/// Create or unlock the encrypted credential file.
Future<void> credentialFileFlow(BuildContext context, ConnectionsController ctl) async {
  final exists = ctl.credentials?.fileVaultExists ?? false;
  if (exists) {
    final pass = await askText(context, title: 'Unlock credential file', label: 'Master passphrase', obscure: true, confirm: 'Unlock');
    if (pass != null) {
      final err = await ctl.unlockCredentialFile(pass);
      if (err != null) {
        ctl.app.notify(err, isError: true);
      }
    }
    return;
  }
  final pass = await askNewPassphrase(context, ctl, 'Create encrypted credential file', 'Create');
  if (pass != null) {
    await ctl.createCredentialFile(pass);
  }
}
