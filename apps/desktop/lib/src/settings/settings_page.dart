import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../scheduler/background_controller.dart';
import '../shell/actions.dart';
import '../updates/update_dialog.dart';
import 'audit_log.dart';
import 'components.dart';

/// One entry of the settings index (ADR-0058).
class _SettingsSection {
  const _SettingsSection(this.id, this.label, this.icon, this.body);

  final String id;
  final String label;
  final IconData icon;
  final Widget body;
}

const List<_SettingsSection> _sections = <_SettingsSection>[
  _SettingsSection('appearance', 'Appearance', Icons.palette_outlined, _Appearance()),
  _SettingsSection('network', 'Privacy & network', Icons.shield_outlined, _Network()),
  _SettingsSection('runtime', 'Background runtime', Icons.dns_outlined, _BackgroundRuntime()),
  _SettingsSection('updates', 'Updates', Icons.system_update_alt, _Updates()),
  _SettingsSection('audit', 'Audit log', Icons.receipt_long_outlined, _AuditLogCard()),
  _SettingsSection('about', 'About & data locations', Icons.info_outline, _About()),
];

/// Settings: an index of sections at the left, as in desktop IDEs, and the
/// sections in one scrolling column. A narrow window shows the column alone.
class SettingsPage extends StatefulWidget {
  const SettingsPage({super.key});

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  final ScrollController _scroll = ScrollController();
  final Map<String, GlobalKey> _keys = <String, GlobalKey>{for (final s in _sections) s.id: GlobalKey(debugLabel: s.id)};
  String _current = _sections.first.id;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_track);
  }

  @override
  void dispose() {
    _scroll
      ..removeListener(_track)
      ..dispose();
    super.dispose();
  }

  /// The section whose top is nearest above the top of the view is current.
  void _track() {
    final view = context.findRenderObject();
    if (view is! RenderBox || !view.attached) {
      return;
    }
    final top = view.localToGlobal(Offset.zero).dy + 120;
    var current = _sections.first.id;
    for (final s in _sections) {
      final box = _keys[s.id]?.currentContext?.findRenderObject();
      if (box is RenderBox && box.attached && box.localToGlobal(Offset.zero).dy <= top) {
        current = s.id;
      }
    }
    if (_scroll.hasClients && _scroll.position.pixels >= _scroll.position.maxScrollExtent - 1) {
      current = _sections.last.id;
    }
    if (current != _current) {
      setState(() => _current = current);
    }
  }

  Future<void> _jump(String id) async {
    final target = _keys[id]?.currentContext;
    setState(() => _current = id);
    if (target == null) {
      return;
    }
    await Scrollable.ensureVisible(target, duration: HdsMotion.of(context, HdsMotion.medium), curve: HdsMotion.standard);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Material(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          const WorkspaceHeader(
            icon: Icons.settings_outlined,
            title: 'Settings',
            subtitle: 'Stored on this computer only. Nothing here is sent anywhere.',
          ),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                // Every section is built (there are six), so the index can
                // jump to one that is not on screen yet.
                final list = SingleChildScrollView(
                  key: const ValueKey<String>('settings-sections'),
                  controller: _scroll,
                  padding: const EdgeInsets.all(HdsSpace.xl),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      for (final (i, s) in _sections.indexed) ...<Widget>[
                        if (i > 0) const SizedBox(height: HdsSpace.xl),
                        KeyedSubtree(key: _keys[s.id], child: s.body),
                      ],
                    ],
                  ),
                );
                if (box.maxWidth < 880) {
                  return list;
                }
                return Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    _SettingsIndex(current: _current, onSelect: (String id) => unawaited(_jump(id))),
                    Expanded(child: list),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

class _SettingsIndex extends StatelessWidget {
  const _SettingsIndex({required this.current, required this.onSelect});

  final String current;
  final ValueChanged<String> onSelect;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      key: const ValueKey<String>('settings-index'),
      width: 216,
      decoration: BoxDecoration(
        color: c.panelAlt,
        border: Border(right: BorderSide(color: c.border)),
      ),
      child: ListView(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.lg),
        children: <Widget>[
          for (final s in _sections)
            Padding(
              padding: const EdgeInsets.only(bottom: HdsSpace.xxs),
              child: Semantics(
                selected: s.id == current,
                button: true,
                child: Material(
                  color: s.id == current ? c.selection : Colors.transparent,
                  borderRadius: BorderRadius.circular(HdsRadius.sm),
                  child: InkWell(
                    key: ValueKey<String>('settings-index-${s.id}'),
                    borderRadius: BorderRadius.circular(HdsRadius.sm),
                    hoverColor: c.hover,
                    onTap: () => onSelect(s.id),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.sm),
                      child: Row(
                        children: <Widget>[
                          Icon(s.icon, size: HdsSize.iconSm, color: s.id == current ? c.accent : c.textMuted),
                          const SizedBox(width: HdsSpace.md),
                          Expanded(
                            child: Text(
                              s.label,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: context.text.bodyMedium?.copyWith(fontWeight: s.id == current ? FontWeight.w600 : FontWeight.w400),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _Card extends StatelessWidget {
  const _Card({required this.title, required this.icon, this.description, this.trailing = const <Widget>[], required this.children});

  final String title;
  final IconData icon;
  final String? description;
  final List<Widget> trailing;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topLeft,
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 900),
      child: SectionCard(
        title: title,
        icon: icon,
        description: description,
        trailing: trailing,
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl, vertical: HdsSpace.sm),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children),
      ),
    ),
  );
}

/// A setting with a switch; the whole row toggles it.
Widget _toggle(String title, String description, bool value, ValueChanged<bool>? onChanged, {bool divider = true}) => SettingRow(
  title: title,
  description: description,
  divider: divider,
  onTap: onChanged == null ? null : () => onChanged(!value),
  control: HdsSwitch(value: value, onChanged: onChanged, semanticLabel: title),
);

class _Appearance extends StatelessWidget {
  const _Appearance();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: scope.app, builder: (BuildContext context, _) => _build(context));
  }

  Widget _build(BuildContext context) {
    final app = AppScope.of(context).app;
    return _Card(
      title: 'Appearance',
      icon: Icons.palette_outlined,
      children: <Widget>[
        SettingRow(
          title: 'Theme',
          description: 'Applies to the whole workbench. System follows your desktop setting.',
          divider: false,
          control: SegmentedButton<ThemeMode>(
            showSelectedIcon: false,
            segments: const <ButtonSegment<ThemeMode>>[
              ButtonSegment<ThemeMode>(value: ThemeMode.system, label: Text('System'), icon: Icon(Icons.computer, size: 16)),
              ButtonSegment<ThemeMode>(value: ThemeMode.light, label: Text('Light'), icon: Icon(Icons.light_mode_outlined, size: 16)),
              ButtonSegment<ThemeMode>(value: ThemeMode.dark, label: Text('Dark'), icon: Icon(Icons.dark_mode_outlined, size: 16)),
            ],
            selected: <ThemeMode>{app.themeMode},
            onSelectionChanged: (Set<ThemeMode> s) => app.setThemeMode(s.first),
          ),
        ),
      ],
    );
  }
}

class _Network extends StatelessWidget {
  const _Network();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: scope.app, builder: (BuildContext context, _) => _build(context));
  }

  Widget _build(BuildContext context) {
    final app = AppScope.of(context).app;
    final n = app.network;
    NetworkSettingsDto copy({bool? offline, bool? blockDb, bool? updates}) => NetworkSettingsDto(
      offlineMode: offline ?? n.offlineMode,
      blockDatabaseConnections: blockDb ?? n.blockDatabaseConnections,
      updateChecksEnabled: updates ?? n.updateChecksEnabled,
    );
    return _Card(
      title: 'Privacy & network',
      icon: Icons.shield_outlined,
      description:
          'No accounts, no telemetry and no analytics. The only network traffic the app can start is connections to database '
          'servers you configure, and checking or downloading updates from the official GitHub Releases page.',
      trailing: <Widget>[
        if (n.offlineMode)
          const StatusBadge(label: 'Offline', tone: HdsTone.warning, icon: Icons.cloud_off_outlined)
        else
          const StatusBadge(label: 'Local-first', tone: HdsTone.success, icon: Icons.verified_user_outlined),
      ],
      children: <Widget>[
        _toggle(
          'Offline mode',
          'Disable all application-initiated networking (update checks and downloads).',
          n.offlineMode,
          (bool v) => app.setNetwork(copy(offline: v)),
        ),
        _toggle(
          'Block remote database connections',
          'Also refuse connections to remote database servers. Local files and local databases keep working.',
          n.blockDatabaseConnections,
          (bool v) => app.setNetwork(copy(blockDb: v)),
        ),
        _toggle(
          'Allow checking GitHub Releases for updates',
          'When off, the app never contacts GitHub, not even for manual checks.',
          n.updateChecksEnabled,
          (bool v) => app.setNetwork(copy(updates: v)),
          divider: false,
        ),
      ],
    );
  }
}

class _Updates extends StatefulWidget {
  const _Updates();

  @override
  State<_Updates> createState() => _UpdatesState();
}

class _UpdatesState extends State<_Updates> {
  Future<List<ReleaseHistoryEntry>>? _history;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final u = AppScope.of(context).updates;
    if (u.preferences == null) {
      u.loadPreferences();
    }
  }

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[scope.app, scope.updates]),
      builder: (BuildContext context, _) => _build(context),
    );
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final u = scope.updates;
    final app = scope.app;
    final c = context.hds;
    final a = AppActions(context);
    final src = u.source;
    final p = u.preferences;
    final s = u.status;
    final offline = app.network.offlineMode;
    return _Card(
      title: 'Updates',
      icon: Icons.system_update_alt,
      description: 'Updates are never installed without your approval, and downloads are verified before they run.',
      trailing: <Widget>[
        if (u.updateAvailable) StatusBadge(label: 'Version ${s?.latestVersion} available', tone: HdsTone.accent, dot: true),
      ],
      children: <Widget>[
        const SizedBox(height: HdsSpace.sm),
        KeyValueTable(
          selectable: true,
          rows: <(String, String)>[
            ('Installed version', scope.engine.appInfo().version),
            ('Latest known version', s?.latestVersion ?? '—'),
            ('Last checked', p?.lastCheckAt?.replaceFirst('T', ' ').split('.').first ?? 'never'),
            ('Update source', src.configured ? 'github.com/${src.owner}/${src.repository}' : 'Not configured in this build'),
            (
              'Download verification',
              src.canVerifyDownloads ? 'Ed25519-signed SHA-256 manifest' : 'Unavailable (no public key in this build)',
            ),
            if (src.installTarget != null) ('Package type', src.installTarget!),
          ],
        ),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.md,
          runSpacing: HdsSpace.sm,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            FilledButton.icon(
              onPressed: u.checking || offline || !src.configured ? null : a.checkForUpdates,
              icon: u.checking ? const HdsSpinner(size: 14, strokeWidth: 2, semanticsLabel: null) : const Icon(Icons.refresh, size: 16),
              label: const Text('Check for updates'),
            ),
            if (u.updateAvailable)
              OutlinedButton.icon(
                onPressed: () => showUpdateDialog(context),
                icon: Icon(Icons.system_update_alt, size: 16, color: c.accent),
                label: Text('Version ${s?.latestVersion} available'),
              ),
            if (src.releasesPage != null)
              TextButton(onPressed: () => a.openUrl(src.releasesPage!), child: const Text('Open GitHub Releases page')),
            if (offline) Text('Offline mode is on.', style: TextStyle(color: c.warning)),
          ],
        ),
        if (s != null && s.state != UpdateState.available && s.message.isNotEmpty) ...<Widget>[
          const SizedBox(height: HdsSpace.sm),
          Text(s.message, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
        ],
        if (u.error != null) Text(u.error!, style: TextStyle(color: c.danger)),
        const SizedBox(height: HdsSpace.md),
        const Divider(height: 1),
        if (p != null) ...<Widget>[
          _toggle(
            'Check for updates automatically',
            'Runs in the background at launch; never blocks startup.',
            p.checkOnStartup,
            (bool v) => u.setPreferences(checkOnStartup: v, prerelease: p.prereleaseChannel, frequencyHours: p.frequencyHours),
          ),
          _toggle(
            'Include pre-releases',
            'Offer release candidates and betas in addition to stable releases.',
            p.prereleaseChannel,
            (bool v) => u.setPreferences(checkOnStartup: p.checkOnStartup, prerelease: v, frequencyHours: p.frequencyHours),
          ),
          SettingRow(
            title: 'Automatic check frequency',
            description: 'How often the background check runs, when automatic checks are on.',
            control: DropdownButton<int>(
              value: <int>[6, 24, 72, 168].contains(p.frequencyHours) ? p.frequencyHours : 24,
              items: const <DropdownMenuItem<int>>[
                DropdownMenuItem<int>(value: 6, child: Text('Every 6 hours')),
                DropdownMenuItem<int>(value: 24, child: Text('Daily')),
                DropdownMenuItem<int>(value: 72, child: Text('Every 3 days')),
                DropdownMenuItem<int>(value: 168, child: Text('Weekly')),
              ],
              onChanged: (int? v) =>
                  u.setPreferences(checkOnStartup: p.checkOnStartup, prerelease: p.prereleaseChannel, frequencyHours: v ?? 24),
            ),
          ),
          if (p.skippedVersions.isNotEmpty)
            Row(
              children: <Widget>[
                Expanded(child: Text('Skipped versions: ${p.skippedVersions.join(', ')}')),
                TextButton(onPressed: u.clearSkipped, child: const Text('Clear')),
              ],
            ),
        ],
        const SizedBox(height: HdsSpace.md),
        Row(
          children: <Widget>[
            Text('Release history', style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.w600)),
            const Spacer(),
            TextButton(
              onPressed: offline || !src.configured ? null : () => setState(() => _history = scope.engine.releaseHistory()),
              child: Text(_history == null ? 'Load' : 'Reload'),
            ),
          ],
        ),
        if (_history != null)
          FutureBuilder<List<ReleaseHistoryEntry>>(
            future: _history,
            builder: (BuildContext context, AsyncSnapshot<List<ReleaseHistoryEntry>> snap) {
              if (snap.hasError) {
                return Text(describeError(snap.error!), style: TextStyle(color: c.danger));
              }
              if (!snap.hasData) {
                return const HdsActivityBar();
              }
              if (snap.data!.isEmpty) {
                return const Text('No releases published yet.');
              }
              return Column(
                children: <Widget>[
                  for (final r in snap.data!)
                    ExpansionTile(
                      dense: true,
                      tilePadding: EdgeInsets.zero,
                      title: Text('${r.version}${r.prerelease ? '  (pre-release)' : ''}'),
                      subtitle: Text(r.publishedAt?.split('T').first ?? ''),
                      children: <Widget>[
                        Align(alignment: Alignment.centerLeft, child: SelectableText(r.notes.isEmpty ? 'No notes.' : r.notes)),
                        Align(
                          alignment: Alignment.centerRight,
                          child: TextButton(onPressed: () => a.openUrl(r.url), child: const Text('Open on GitHub')),
                        ),
                      ],
                    ),
                ],
              );
            },
          ),
        const SizedBox(height: HdsSpace.md),
      ],
    );
  }
}

class _AuditLogCard extends StatelessWidget {
  const _AuditLogCard();

  @override
  Widget build(BuildContext context) => _Card(
    title: 'Audit log',
    icon: Icons.fact_check_outlined,
    description:
        'A record, kept on this computer, of consequential actions: connection changes, data-changing SQL, Git, schedules, '
        'approvals, trust, warehouse changes, updates and settings. It holds no SQL text, data or secrets.',
    children: <Widget>[
      Align(
        alignment: Alignment.centerLeft,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
          child: OutlinedButton.icon(
            key: const Key('settings.auditLog'),
            onPressed: () => showAuditLog(context),
            icon: const Icon(Icons.open_in_new, size: 18),
            label: const Text('Open the audit log…'),
          ),
        ),
      ),
    ],
  );
}

class _About extends StatelessWidget {
  const _About();

  @override
  Widget build(BuildContext context) {
    final scope = AppScope.of(context);
    return ListenableBuilder(listenable: scope.app, builder: (BuildContext context, _) => _build(context));
  }

  Widget _build(BuildContext context) {
    final scope = AppScope.of(context);
    final s = scope.app.status;
    final info = scope.engine.appInfo();
    final c = context.hds;
    return _Card(
      title: 'About & data locations',
      icon: Icons.info_outline,
      children: <Widget>[
        const SizedBox(height: HdsSpace.sm),
        KeyValueTable(
          selectable: true,
          rows: <(String, String)>[
            ('Product', '${info.name} — ${info.tagline}'),
            ('Version', '${info.version} (${info.os}/${info.arch})'),
            ('Analytical engine', 'DuckDB ${info.duckdbVersion} (Parquet and JSON built in; no runtime extension downloads)'),
            ('Application data', s?.dataDir ?? ''),
            ('Logs (local only)', s?.logDir ?? ''),
            ('Default projects folder', s?.defaultProjectsDir ?? ''),
          ],
        ),
        const SizedBox(height: HdsSpace.sm),
        Text(
          'Application data is stored outside the installation directory and is preserved across upgrades. '
          'Database migrations take a backup first and never delete the original on failure.',
          style: context.text.bodySmall?.copyWith(color: c.textMuted),
        ),
        const SizedBox(height: HdsSpace.md),
        const Divider(height: 1),
        const SizedBox(height: HdsSpace.md),
        const ComponentsSection(),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(onPressed: AppActions(context).showAbout, child: const Text('Licenses and about…')),
        ),
      ],
    );
  }
}

/// The background runtime: what runs the schedules, how the system starts
/// it (as the system reports it), and the connections runs may open
/// without the app.
class _BackgroundRuntime extends StatefulWidget {
  const _BackgroundRuntime();

  @override
  State<_BackgroundRuntime> createState() => _BackgroundRuntimeState();
}

class _BackgroundRuntimeState extends State<_BackgroundRuntime> {
  BackgroundRuntimeController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_ctl == null) {
      final ctl = BackgroundRuntimeController(AppScope.of(context).engine);
      _ctl = ctl;
      unawaited(ctl.refresh());
    }
  }

  @override
  void dispose() {
    _ctl?.dispose();
    super.dispose();
  }

  Future<void> _install() async {
    final ok = await confirmAction(
      context,
      title: 'Start the background runtime with the system?',
      message:
          'A start-up entry (a systemd user unit) is added for your account, and the runtime starts now. It runs '
          'schedules and triggers while the app is closed, and opens only the connections you allow below. '
          'You can remove it here at any time.',
      confirm: 'Start with the system',
    );
    if (!ok || !mounted) {
      return;
    }
    await _ctl?.install();
    if (mounted) {
      unawaited(AppScope.of(context).scheduler.refresh());
    }
  }

  Future<void> _remove() async {
    final ok = await confirmAction(
      context,
      title: 'Remove the background runtime?',
      message:
          'The runtime stops (runs in progress there are cancelled) and its start-up entry is removed. Schedules then '
          'run only while the app is open.',
      confirm: 'Remove',
    );
    if (!ok || !mounted) {
      return;
    }
    await _ctl?.remove();
    if (mounted) {
      unawaited(AppScope.of(context).scheduler.refresh());
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = _ctl!;
    return ListenableBuilder(listenable: ctl, builder: (BuildContext context, _) => _build(context, ctl));
  }

  Widget _build(BuildContext context, BackgroundRuntimeController ctl) {
    final c = context.hds;
    final s = ctl.status;
    final muted = context.text.bodySmall?.copyWith(color: c.textMuted);
    final running = s?.running ?? false;
    final (label, tone) = switch (s) {
      null => ('Checking', HdsTone.neutral),
      BackgroundRuntimeDto(running: true, leader: true) => ('Running the schedules', HdsTone.success),
      BackgroundRuntimeDto(running: true) => ('Running, standing by', HdsTone.accent),
      _ => ('Not running', HdsTone.neutral),
    };
    final canInstall =
        s != null &&
        s.supported &&
        s.binaryPath != null &&
        s.serviceManager != null &&
        (!s.serviceInstalled || (s.serviceOurs && s.startMode == 'manual'));
    return _Card(
      title: 'Background runtime',
      icon: Icons.dns_outlined,
      description:
          'Runs schedules and triggers while the app is closed. Without it, schedules run only while the app is open. '
          'It runs on this computer under your account and adds no network access.',
      trailing: <Widget>[StatusBadge(key: const ValueKey<String>('bg-state'), label: label, tone: tone, dot: true)],
      children: <Widget>[
        const SizedBox(height: HdsSpace.sm),
        if (s != null)
          KeyValueTable(
            key: const ValueKey<String>('bg-facts'),
            selectable: true,
            rows: <(String, String)>[
              ('Starts', describeStartMode(s.startMode)),
              if (s.serviceManager != null) ('Start-up entry', s.serviceInstalled ? '${s.servicePath}' : 'none'),
              if (running) ('Process', 'pid ${s.pid}, version ${s.version}, since ${s.startedAt?.replaceFirst('T', ' ').split('.').first}'),
              if (running) ('Runs in progress', '${s.runsInProgress}'),
              ('Program', s.binaryPath ?? 'Not included in this build'),
            ],
          ),
        if (s != null && !s.supported)
          Padding(
            padding: const EdgeInsets.only(top: HdsSpace.sm),
            child: Text(
              key: const ValueKey<String>('bg-unsupported'),
              'The background runtime is planned for this system. Until then, schedules run only while the app is open.',
              style: TextStyle(color: c.warning),
            ),
          ),
        if (s?.serviceProblem != null)
          Padding(
            padding: const EdgeInsets.only(top: HdsSpace.sm),
            child: Text(
              s!.serviceProblem!,
              key: const ValueKey<String>('bg-service-problem'),
              style: TextStyle(color: c.warning),
            ),
          ),
        if (s?.problem != null)
          Padding(
            padding: const EdgeInsets.only(top: HdsSpace.sm),
            child: Text(s!.problem!, style: TextStyle(color: c.warning)),
          ),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.md,
          runSpacing: HdsSpace.sm,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            if (s == null || !s.serviceInstalled || !s.serviceOurs)
              FilledButton.icon(
                key: const ValueKey<String>('bg-install'),
                onPressed: canInstall && !ctl.busy ? _install : null,
                icon: const Icon(Icons.play_arrow, size: 16),
                label: const Text('Start with the system'),
              ),
            if (s != null && s.serviceInstalled && s.serviceOurs)
              OutlinedButton.icon(
                key: const ValueKey<String>('bg-remove'),
                onPressed: ctl.busy ? null : _remove,
                icon: const Icon(Icons.delete_outline, size: 16),
                label: const Text('Remove'),
              ),
            if (running)
              TextButton(key: const ValueKey<String>('bg-stop'), onPressed: ctl.busy ? null : ctl.stop, child: const Text('Stop now')),
            TextButton(key: const ValueKey<String>('bg-refresh'), onPressed: ctl.busy ? null : ctl.refresh, child: const Text('Refresh')),
            if (ctl.busy) const HdsSpinner(size: 14, strokeWidth: 2, semanticsLabel: null),
          ],
        ),
        if (ctl.error != null)
          Padding(
            padding: const EdgeInsets.only(top: HdsSpace.sm),
            child: Text(
              ctl.error!,
              key: const ValueKey<String>('bg-error'),
              style: TextStyle(color: c.danger),
            ),
          ),
        const SizedBox(height: HdsSpace.lg),
        Text('Connections that runs may open without the app', style: context.text.titleSmall),
        const SizedBox(height: HdsSpace.xs),
        Text(
          'The runtime opens only the connections allowed here, with their saved settings. Their password must be saved in '
          'the system vault: a password in the encrypted credential file needs its passphrase, which only the app asks for. '
          'Read-only connections stay read-only.',
          style: muted,
        ),
        if (ctl.connections.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: HdsSpace.sm),
            child: Text('No saved connections.', style: muted),
          ),
        for (final (int i, ConnectionProfileDto p) in ctl.connections.indexed)
          SettingRow(
            key: ValueKey<String>('bg-conn-${p.id}'),
            title: p.name,
            description: switch (p.passwordStorage) {
              'file' => '${p.driverLabel}. Its password is in the encrypted credential file, so runs without the app cannot use it.',
              'os' => '${p.driverLabel}. Password in the system vault.',
              _ => '${p.driverLabel}. No saved password.',
            },
            divider: i > 0,
            onTap: () => ctl.setAllowed(p.id, !ctl.allowed.contains(p.id)),
            control: HdsSwitch(
              key: ValueKey<String>('bg-allow-${p.id}'),
              value: ctl.allowed.contains(p.id),
              onChanged: (bool v) => ctl.setAllowed(p.id, v),
              semanticLabel: 'Allow ${p.name} without the app',
            ),
          ),
      ],
    );
  }
}
