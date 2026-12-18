import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../app/scope.dart';
import '../app/shutdown.dart';
import '../engine/engine.dart';
import 'update_controller.dart';

String formatBytes(int bytes) {
  const units = <String>['B', 'KB', 'MB', 'GB'];
  var v = bytes.toDouble();
  var u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return '${v.toStringAsFixed(u == 0 ? 0 : 1)} ${units[u]}';
}

/// "A new version is available" notification with Download / Release notes /
/// Remind me later / Skip this version. Nothing is installed without the
/// user confirming the verified install plan.
Future<void> showUpdateDialog(BuildContext context) {
  final updates = AppScope.of(context).updates;
  return showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (BuildContext ctx) => _UpdateDialog(updates: updates),
  );
}

class _UpdateDialog extends StatelessWidget {
  const _UpdateDialog({required this.updates});

  final UpdateController updates;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: updates,
      builder: (BuildContext context, _) {
        final s = updates.status;
        final c = context.hds;
        if (s == null || s.state != UpdateState.available) {
          return AlertDialog(
            title: const Text('Updates'),
            content: Text(s?.message ?? 'No update information.'),
            actions: <Widget>[TextButton(onPressed: () => Navigator.pop(context), child: const Text('Close'))],
          );
        }
        final d = updates.download;
        final verified = d != null && d.done && d.error == null;
        return AlertDialog(
          title: Text(
            s.prerelease ? 'A new pre-release of handu Data Studio is available' : 'A new version of handu Data Studio is available',
          ),
          content: SizedBox(
            width: 560,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                _kv(context, 'Installed version', s.currentVersion),
                _kv(context, 'Available version', s.latestVersion ?? '?'),
                if (s.publishedAt != null) _kv(context, 'Released', s.publishedAt!.split('T').first),
                if (s.artifactName != null) _kv(context, 'Package', '${s.artifactName} (${formatBytes(s.artifactSize ?? 0)})'),
                const SizedBox(height: HdsSpace.md),
                Text("What's new", style: context.text.titleSmall),
                const SizedBox(height: HdsSpace.xs),
                Container(
                  constraints: const BoxConstraints(maxHeight: 220),
                  width: double.infinity,
                  padding: const EdgeInsets.all(HdsSpace.md),
                  decoration: BoxDecoration(
                    color: c.panelAlt,
                    border: Border.all(color: c.border),
                    borderRadius: BorderRadius.circular(HdsSize.radius),
                  ),
                  child: SingleChildScrollView(
                    child: SelectableText(
                      (s.releaseNotes ?? '').trim().isEmpty ? 'No release notes were published.' : s.releaseNotes!.trim(),
                    ),
                  ),
                ),
                if (updates.downloading || d != null) ...<Widget>[const SizedBox(height: HdsSpace.lg), _DownloadStatus(updates: updates)],
              ],
            ),
          ),
          actions: verified
              ? <Widget>[
                  TextButton(onPressed: () => Navigator.pop(context), child: const Text('Not now')),
                  if (d.platformInstallerPath == null)
                    FilledButton(
                      onPressed: () async {
                        final scope = AppScope.of(context);
                        final ok = await updates.install();
                        if (ok && d.requiresExit) {
                          await prepareForExit(scope);
                          exit(0); // the installer upgrades in place; user data lives elsewhere
                        }
                        if (ok && context.mounted) {
                          Navigator.pop(context);
                        }
                      },
                      child: Text(d.requiresExit ? 'Install and restart' : 'Install'),
                    ),
                ]
              : <Widget>[
                  TextButton(
                    onPressed: s.releaseUrl == null
                        ? null
                        : () => launchUrl(Uri.parse(s.releaseUrl!), mode: LaunchMode.externalApplication),
                    child: const Text('View Release Notes'),
                  ),
                  TextButton(
                    onPressed: updates.downloading
                        ? null
                        : () async {
                            await updates.skip(s.latestVersion ?? '');
                            if (context.mounted) {
                              Navigator.pop(context);
                            }
                          },
                    child: const Text('Skip This Version'),
                  ),
                  TextButton(
                    onPressed: () async {
                      if (updates.downloading) {
                        await updates.cancelDownload();
                      }
                      await updates.remindLater();
                      if (context.mounted) {
                        Navigator.pop(context);
                      }
                    },
                    child: const Text('Remind Me Later'),
                  ),
                  FilledButton(
                    onPressed: updates.downloading || !updates.source.canVerifyDownloads ? null : updates.startDownload,
                    child: Text(updates.source.canVerifyDownloads ? 'Download Update' : 'Download unavailable (no verification key)'),
                  ),
                ],
        );
      },
    );
  }

  Widget _kv(BuildContext context, String k, String v) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 1),
    child: Row(
      children: <Widget>[
        SizedBox(
          width: 140,
          child: Text(k, style: TextStyle(color: context.hds.textMuted)),
        ),
        Expanded(child: Text(v)),
      ],
    ),
  );
}

class _DownloadStatus extends StatelessWidget {
  const _DownloadStatus({required this.updates});

  final UpdateController updates;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final d = updates.download;
    if (updates.error != null) {
      return Row(
        children: <Widget>[
          Icon(Icons.error_outline, size: 16, color: c.danger),
          const SizedBox(width: HdsSpace.sm),
          Expanded(
            child: Text(updates.error!, style: TextStyle(color: c.danger)),
          ),
        ],
      );
    }
    if (d == null || !d.done) {
      final total = d?.total;
      final value = total == null || total == 0 ? null : (d!.downloaded / total);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          LinearProgressIndicator(value: value, minHeight: 3),
          const SizedBox(height: HdsSpace.xs),
          Row(
            children: <Widget>[
              Text(
                d == null
                    ? 'Starting download…'
                    : 'Downloaded ${formatBytes(d.downloaded)}${total == null ? '' : ' of ${formatBytes(total)}'}',
              ),
              const Spacer(),
              TextButton(onPressed: updates.cancelDownload, child: const Text('Cancel')),
            ],
          ),
        ],
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            Icon(Icons.verified_outlined, size: 16, color: c.success),
            const SizedBox(width: HdsSpace.sm),
            const Text('Download verified: signature and SHA-256 checksum match.'),
          ],
        ),
        const SizedBox(height: HdsSpace.sm),
        Text(d.installSummary ?? ''),
        if (d.manualCommand != null) ...<Widget>[
          const SizedBox(height: HdsSpace.sm),
          Row(
            children: <Widget>[
              Expanded(child: SelectableText(d.manualCommand!, style: context.mono)),
              IconButton(
                tooltip: 'Copy command',
                icon: const Icon(Icons.copy, size: 16),
                onPressed: () => Clipboard.setData(ClipboardData(text: d.manualCommand!)),
              ),
            ],
          ),
        ],
        if (d.platformInstallerPath != null) ...<Widget>[
          const SizedBox(height: HdsSpace.sm),
          Text(
            'Verified package saved at ${d.platformInstallerPath}. Open it to let the system installer ask for confirmation.',
            style: TextStyle(color: c.textMuted),
          ),
        ],
      ],
    );
  }
}
