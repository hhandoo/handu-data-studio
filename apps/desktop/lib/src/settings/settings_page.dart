import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import '../shell/actions.dart';
import '../updates/update_dialog.dart';

class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key});

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Material(
      color: c.canvas,
      child: ListView(
        padding: const EdgeInsets.all(HdsSpace.xxl),
        children: const <Widget>[
          _Appearance(),
          SizedBox(height: HdsSpace.xl),
          _Network(),
          SizedBox(height: HdsSpace.xl),
          _Updates(),
          SizedBox(height: HdsSpace.xl),
          _About(),
        ],
      ),
    );
  }
}

class _Card extends StatelessWidget {
  const _Card({required this.title, required this.children});

  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Align(
      alignment: Alignment.topLeft,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 820),
        child: Material(
          color: c.panel,
          shape: RoundedRectangleBorder(
            side: BorderSide(color: c.border),
            borderRadius: BorderRadius.circular(HdsSize.radius),
          ),
          clipBehavior: Clip.antiAlias,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              PanelHeader(title: title),
              Padding(
                padding: const EdgeInsets.all(HdsSpace.lg),
                child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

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
      children: <Widget>[
        Row(
          children: <Widget>[
            const Expanded(child: Text('Theme')),
            SegmentedButton<ThemeMode>(
              showSelectedIcon: false,
              segments: const <ButtonSegment<ThemeMode>>[
                ButtonSegment<ThemeMode>(value: ThemeMode.system, label: Text('System')),
                ButtonSegment<ThemeMode>(value: ThemeMode.light, label: Text('Light')),
                ButtonSegment<ThemeMode>(value: ThemeMode.dark, label: Text('Dark')),
              ],
              selected: <ThemeMode>{app.themeMode},
              onSelectionChanged: (Set<ThemeMode> s) => app.setThemeMode(s.first),
            ),
          ],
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
    final c = context.hds;
    NetworkSettingsDto copy({bool? offline, bool? blockDb, bool? updates}) => NetworkSettingsDto(
      offlineMode: offline ?? n.offlineMode,
      blockDatabaseConnections: blockDb ?? n.blockDatabaseConnections,
      updateChecksEnabled: updates ?? n.updateChecksEnabled,
    );
    return _Card(
      title: 'Privacy & network',
      children: <Widget>[
        Text(
          'handu Data Studio has no accounts, no telemetry and no analytics. The only network traffic it can start is: '
          'connections to database servers you configure, and checking/downloading updates from the official GitHub '
          'Releases page.',
          style: context.text.bodySmall?.copyWith(color: c.textMuted),
        ),
        const SizedBox(height: HdsSpace.md),
        SwitchListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          title: const Text('Offline mode'),
          subtitle: const Text('Disable all application-initiated networking (update checks and downloads).'),
          value: n.offlineMode,
          onChanged: (bool v) => app.setNetwork(copy(offline: v)),
        ),
        SwitchListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          title: const Text('Block remote database connections'),
          subtitle: const Text('Also refuse connections to remote database servers. Local files and local databases keep working.'),
          value: n.blockDatabaseConnections,
          onChanged: (bool v) => app.setNetwork(copy(blockDb: v)),
        ),
        SwitchListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          title: const Text('Allow checking GitHub Releases for updates'),
          subtitle: const Text('When off, the app never contacts GitHub, not even for manual checks.'),
          value: n.updateChecksEnabled,
          onChanged: (bool v) => app.setNetwork(copy(updates: v)),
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
      children: <Widget>[
        _row(context, 'Installed version', scope.engine.appInfo().version),
        _row(context, 'Latest known version', s?.latestVersion ?? '—'),
        _row(context, 'Last checked', p?.lastCheckAt?.replaceFirst('T', ' ').split('.').first ?? 'never'),
        _row(context, 'Update source', src.configured ? 'github.com/${src.owner}/${src.repository}' : 'Not configured in this build'),
        _row(
          context,
          'Download verification',
          src.canVerifyDownloads ? 'Ed25519-signed SHA-256 manifest' : 'Unavailable (no public key in this build)',
        ),
        if (src.installTarget != null) _row(context, 'Package type', src.installTarget!),
        const SizedBox(height: HdsSpace.md),
        Wrap(
          spacing: HdsSpace.md,
          runSpacing: HdsSpace.sm,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            FilledButton.icon(
              onPressed: u.checking || offline || !src.configured ? null : a.checkForUpdates,
              icon: u.checking
                  ? const SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2))
                  : const Icon(Icons.refresh, size: 16),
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
        const Divider(height: HdsSpace.xxl),
        if (p != null) ...<Widget>[
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: const Text('Check for updates automatically'),
            subtitle: const Text('Runs in the background at launch; never blocks startup.'),
            value: p.checkOnStartup,
            onChanged: (bool v) => u.setPreferences(checkOnStartup: v, prerelease: p.prereleaseChannel, frequencyHours: p.frequencyHours),
          ),
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: const Text('Include pre-releases'),
            subtitle: const Text('Offer release candidates and betas in addition to stable releases.'),
            value: p.prereleaseChannel,
            onChanged: (bool v) => u.setPreferences(checkOnStartup: p.checkOnStartup, prerelease: v, frequencyHours: p.frequencyHours),
          ),
          Row(
            children: <Widget>[
              const Expanded(child: Text('Automatic check frequency')),
              DropdownButton<int>(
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
            ],
          ),
          if (p.skippedVersions.isNotEmpty)
            Row(
              children: <Widget>[
                Expanded(child: Text('Skipped versions: ${p.skippedVersions.join(', ')}')),
                TextButton(onPressed: u.clearSkipped, child: const Text('Clear')),
              ],
            ),
        ],
        const Divider(height: HdsSpace.xxl),
        Row(
          children: <Widget>[
            Text('Release history', style: context.text.titleSmall),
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
                return const LinearProgressIndicator(minHeight: 2);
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
      ],
    );
  }

  Widget _row(BuildContext context, String k, String v) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 2),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SizedBox(
          width: 200,
          child: Text(k, style: TextStyle(color: context.hds.textMuted)),
        ),
        Expanded(child: SelectableText(v)),
      ],
    ),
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
    Widget row(String k, String v) => Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            width: 200,
            child: Text(k, style: TextStyle(color: c.textMuted)),
          ),
          Expanded(child: SelectableText(v)),
        ],
      ),
    );
    return _Card(
      title: 'About & data locations',
      children: <Widget>[
        row('Product', '${info.name} — ${info.tagline}'),
        row('Version', '${info.version} (${info.os}/${info.arch})'),
        row('Analytical engine', 'DuckDB ${info.duckdbVersion} (Parquet and JSON built in; no runtime extension downloads)'),
        row('Application data', s?.dataDir ?? ''),
        row('Logs (local only)', s?.logDir ?? ''),
        row('Default projects folder', s?.defaultProjectsDir ?? ''),
        const SizedBox(height: HdsSpace.sm),
        Text(
          'Application data is stored outside the installation directory and is preserved across upgrades. '
          'Database migrations take a backup first and never delete the original on failure.',
          style: context.text.bodySmall?.copyWith(color: c.textMuted),
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(onPressed: AppActions(context).showAbout, child: const Text('Licenses and about…')),
        ),
      ],
    );
  }
}
