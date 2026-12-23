import 'dart:async';

import 'package:data_grid/data_grid.dart';
import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import 'connection_dialogs.dart';
import 'connections_controller.dart';

/// Connection Manager workspace: connection tree with the database navigator
/// on the left, details of the selected item on the right.
class ConnectionsPage extends StatefulWidget {
  const ConnectionsPage({super.key});

  @override
  State<ConnectionsPage> createState() => _ConnectionsPageState();
}

class _ConnectionsPageState extends State<ConnectionsPage> {
  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).connections;
    if (!ctl.loaded && !ctl.loading) {
      // Not during build: loading notifies listeners.
      scheduleMicrotask(() {
        if (!ctl.loaded && !ctl.loading) {
          unawaited(ctl.load());
        }
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = AppScope.of(context).connections;
    return ListenableBuilder(
      listenable: ctl,
      builder: (BuildContext context, _) {
        if (ctl.loadError != null && !ctl.loaded) {
          return EmptyState(
            icon: Icons.error_outline,
            title: 'Connections could not be loaded',
            message: ctl.loadError,
            actions: <Widget>[OutlinedButton(onPressed: ctl.load, child: const Text('Try again'))],
          );
        }
        return ResizableSplit(
          initialFirstExtent: 340,
          minFirst: 220,
          minSecond: 320,
          first: _TreePanel(ctl: ctl),
          second: _DetailsPanel(ctl: ctl),
        );
      },
    );
  }
}

// ---- actions shared by toolbar and context menus ---------------------------------

Future<void> newConnection(BuildContext context, ConnectionsController ctl, {String? folderId}) async {
  if (!ctl.loaded) {
    await ctl.load();
  }
  if (!context.mounted) {
    return;
  }
  final saved = await ConnectionEditorDialog.show(context, ctl, folderId: folderId);
  if (saved != null) {
    ctl.selectKey('c:${saved.id}');
  }
}

Future<void> _newFolder(BuildContext context, ConnectionsController ctl, String? parentId) async {
  final name = await askText(context, title: parentId == null ? 'New Folder' : 'New Sub-folder', confirm: 'Create');
  if (name != null && name.trim().isNotEmpty) {
    await ctl.createFolder(name, parentId);
  }
}

Future<void> _deleteConnection(BuildContext context, ConnectionsController ctl, ConnectionProfileDto p) async {
  final ok = await confirmAction(
    context,
    title: 'Delete connection?',
    message: 'The connection "${p.name}" and its saved password will be removed from this computer. The database itself is not affected.',
  );
  if (ok) {
    await ctl.delete(p.id);
  }
}

Future<void> _deleteFolder(BuildContext context, ConnectionsController ctl, ConnectionFolderDto f) async {
  final ok = await confirmAction(
    context,
    title: 'Delete folder?',
    message: 'The folder "${f.name}" will be removed. Its connections and sub-folders are kept and move up one level.',
  );
  if (ok) {
    await ctl.deleteFolder(f.id);
  }
}

Future<void> _moveTo(BuildContext context, ConnectionsController ctl, {ConnectionProfileDto? profile, ConnectionFolderDto? folder}) async {
  final target = await showDialog<(bool, String?)>(
    context: context,
    builder: (BuildContext context) => SimpleDialog(
      title: const Text('Move to'),
      children: <Widget>[
        SimpleDialogOption(onPressed: () => Navigator.of(context).pop((true, null)), child: const Text('(top level)')),
        for (final f in ctl.folders.where((ConnectionFolderDto f) => f.id != folder?.id))
          SimpleDialogOption(onPressed: () => Navigator.of(context).pop((true, f.id)), child: Text(ctl.folderPath(f.id))),
      ],
    ),
  );
  if (target == null) {
    return;
  }
  if (profile != null) {
    await ctl.moveConnection(profile.id, target.$2);
  } else if (folder != null) {
    await ctl.moveFolder(folder.id, target.$2);
  }
}

Future<void> exportConnections(BuildContext context, ConnectionsController ctl, {List<String> ids = const <String>[]}) async {
  final scope = AppScope.of(context);
  final includePasswords = await showDialog<bool>(
    context: context,
    builder: (BuildContext context) => AlertDialog(
      title: const Text('Export connections'),
      content: const SizedBox(
        width: 440,
        child: Text(
          'The export contains connection settings. Saved passwords are included only if you protect them with an export '
          'passphrase; they are then encrypted (Argon2id + XChaCha20-Poly1305).',
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        TextButton(onPressed: () => Navigator.of(context).pop(true), child: const Text('Include passwords…')),
        FilledButton(onPressed: () => Navigator.of(context).pop(false), child: const Text('Settings only')),
      ],
    ),
  );
  if (includePasswords == null || !context.mounted) {
    return;
  }
  String? passphrase;
  if (includePasswords) {
    passphrase = await askNewPassphrase(context, ctl, 'Export passphrase', 'Continue');
    if (passphrase == null || !context.mounted) {
      return;
    }
  }
  final dest = await scope.dialogs.saveLocation(
    suggestedName: 'connections.json',
    label: 'Connection export',
    extensions: const <String>['json'],
  );
  if (dest == null || !context.mounted) {
    return;
  }
  try {
    var r = await scope.engine.exportConnectionsFile(dest, ids, passphrase: passphrase, overwrite: false);
    if (r.alreadyExists) {
      if (!context.mounted) {
        return;
      }
      final replace = await confirmAction(
        context,
        title: 'Replace file?',
        message: '$dest already exists. Replace it?',
        confirm: 'Replace',
      );
      if (!replace) {
        return;
      }
      r = await scope.engine.exportConnectionsFile(dest, ids, passphrase: passphrase, overwrite: true);
    }
    scope.app.notify('Exported ${r.connections} connection(s)${r.includesPasswords ? ' with encrypted passwords' : ''} to ${r.path}.');
  } catch (e) {
    scope.app.notify('Export failed: ${describeError(e)}', isError: true);
  }
}

Future<void> importConnections(BuildContext context, ConnectionsController ctl) async {
  final scope = AppScope.of(context);
  final path = await scope.dialogs.openLocation(label: 'Connection export', extensions: const <String>['json']);
  if (path == null || !context.mounted) {
    return;
  }
  ConnectionsFileSummaryDto summary;
  try {
    summary = await scope.engine.inspectConnectionsFile(path);
  } catch (e) {
    scope.app.notify('Cannot import: ${describeError(e)}', isError: true);
    return;
  }
  if (!context.mounted) {
    return;
  }
  // Where each connection would send its password, before anything is asked.
  final review = await showDialog<_ImportChoice>(
    context: context,
    builder: (BuildContext ctx) => _ImportReviewDialog(summary: summary),
  );
  if (review == null || !context.mounted) {
    return;
  }
  String? passphrase;
  if (summary.hasPasswords && (summary.passwordsBound || review.acceptUnbound)) {
    passphrase = await askText(
      context,
      title: 'Encrypted passwords',
      label: 'Export passphrase (leave empty to skip passwords)',
      obscure: true,
      confirm: 'Import',
    );
    if (passphrase == null) {
      return;
    }
  }
  final r = await ctl.importFile(path, passphrase: passphrase, acceptUnboundPasswords: review.acceptUnbound);
  if (r != null) {
    scope.app.notify('Imported ${r.connections} connection(s), ${r.folders} folder(s) and ${r.passwords} password(s).');
  }
}

/// What the user chose in [_ImportReviewDialog].
class _ImportChoice {
  const _ImportChoice({required this.acceptUnbound});

  /// Import the passwords of an older file, which are not tied to their
  /// connection settings.
  final bool acceptUnbound;
}

/// A warning for a TLS mode weaker than "verify full", or null.
String? tlsWarning(ConnectionsFileEntryDto e) {
  if (e.host.isEmpty && e.filePath.isNotEmpty) {
    return null;
  }
  return switch (e.tlsMode) {
    TlsModeDto.verifyFull => null,
    TlsModeDto.require => 'encrypted, but the server is not verified',
    TlsModeDto.prefer => 'may fall back to no encryption, server not verified',
    TlsModeDto.disable => 'not encrypted',
  };
}

/// Lists the connections of an export file (host, port, TLS mode) before
/// importing it, and for an older file with passwords asks whether to import
/// them at all.
class _ImportReviewDialog extends StatefulWidget {
  const _ImportReviewDialog({required this.summary});

  final ConnectionsFileSummaryDto summary;

  @override
  State<_ImportReviewDialog> createState() => _ImportReviewDialogState();
}

class _ImportReviewDialogState extends State<_ImportReviewDialog> {
  bool _acceptUnbound = false;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final s = widget.summary;
    final unbound = s.hasPasswords && !s.passwordsBound;
    return AlertDialog(
      title: const Text('Import connections?'),
      content: SizedBox(
        width: 520,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(
              'Import ${s.connections} connection(s) and ${s.folders} folder(s) as new entries. Existing connections are not changed. '
              'Check where each one connects:',
            ),
            const SizedBox(height: HdsSpace.sm),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 220),
              child: ListView(
                shrinkWrap: true,
                children: <Widget>[
                  for (final e in s.entries)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 2),
                      child: Text.rich(
                        key: ValueKey<String>('import.entry.${e.name}'),
                        TextSpan(
                          children: <InlineSpan>[
                            TextSpan(
                              text: e.name,
                              style: const TextStyle(fontWeight: FontWeight.w600),
                            ),
                            TextSpan(
                              text:
                                  '  ${e.driver} · ${e.host.isEmpty ? e.filePath : '${e.host}:${e.port}'}${e.readOnly ? ' · read-only' : ''}',
                            ),
                            if (tlsWarning(e) case final String w)
                              TextSpan(
                                text: '  · TLS ${e.tlsMode.name}: $w',
                                style: TextStyle(color: c.danger),
                              ),
                          ],
                        ),
                      ),
                    ),
                ],
              ),
            ),
            if (unbound) ...<Widget>[
              const SizedBox(height: HdsSpace.md),
              Text(
                'This file was made by an older version, which did not tie its passwords to these settings: anyone who could '
                'change the file could have pointed a connection at another server. Import its passwords only if every host '
                'above is right.',
                key: const Key('import.unboundWarning'),
                style: TextStyle(color: c.danger),
              ),
              CheckboxListTile(
                key: const Key('import.acceptUnbound'),
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                value: _acceptUnbound,
                onChanged: (bool? v) => setState(() => _acceptUnbound = v ?? false),
                title: const Text('Import the passwords of this file'),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
        FilledButton(
          key: const Key('import.confirm'),
          onPressed: () => Navigator.of(context).pop(_ImportChoice(acceptUnbound: unbound && _acceptUnbound)),
          child: Text(unbound && !_acceptUnbound ? 'Import without passwords' : 'Continue'),
        ),
      ],
    );
  }
}

// ---- tree panel ----------------------------------------------------------------------------

class _TreePanel extends StatelessWidget {
  const _TreePanel({required this.ctl});

  final ConnectionsController ctl;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final rows = ctl.rows();
    return Container(
      decoration: BoxDecoration(
        color: c.panel,
        border: Border(right: BorderSide(color: c.border)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          HdsToolbar(
            children: <Widget>[
              ToolbarIconButton(icon: Icons.add_link, tooltip: 'New connection', onPressed: () => newConnection(context, ctl)),
              ToolbarIconButton(
                icon: Icons.create_new_folder_outlined,
                tooltip: 'New folder',
                onPressed: () => _newFolder(context, ctl, null),
              ),
              const ToolbarSeparator(),
              ToolbarIconButton(
                icon: Icons.file_download_outlined,
                tooltip: 'Import connections',
                onPressed: () => importConnections(context, ctl),
              ),
              ToolbarIconButton(
                icon: Icons.file_upload_outlined,
                tooltip: 'Export connections',
                onPressed: ctl.connections.isEmpty ? null : () => exportConnections(context, ctl),
              ),
              const ToolbarSeparator(),
              ToolbarIconButton(
                icon: ctl.favoritesOnly ? Icons.star : Icons.star_border,
                tooltip: 'Show favorites only',
                active: ctl.favoritesOnly,
                onPressed: () => ctl.setFavoritesOnly(!ctl.favoritesOnly),
              ),
              ToolbarIconButton(icon: Icons.refresh, tooltip: 'Reload', onPressed: ctl.load),
            ],
          ),
          Padding(
            padding: const EdgeInsets.all(HdsSpace.sm),
            child: SizedBox(
              height: 28,
              child: TextField(
                onChanged: ctl.setFilter,
                style: const TextStyle(fontSize: HdsType.body),
                decoration: const InputDecoration(
                  isDense: true,
                  hintText: 'Filter by name, host, tag',
                  prefixIcon: Icon(Icons.search, size: 16),
                  prefixIconConstraints: BoxConstraints(minWidth: 28),
                  contentPadding: EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  border: OutlineInputBorder(),
                ),
              ),
            ),
          ),
          Expanded(
            child: rows.isEmpty
                ? EmptyState(
                    icon: Icons.storage_outlined,
                    title: ctl.filtering ? 'No matching connections' : 'No connections yet',
                    message: ctl.filtering ? null : 'Add a PostgreSQL, MySQL, MariaDB, SQLite or DuckDB connection.',
                    actions: <Widget>[
                      if (!ctl.filtering) FilledButton(onPressed: () => newConnection(context, ctl), child: const Text('New Connection')),
                    ],
                  )
                : ListView.builder(
                    key: const Key('conn.tree'),
                    itemCount: rows.length,
                    itemExtent: 28,
                    itemBuilder: (BuildContext context, int i) => _TreeRowView(ctl: ctl, row: rows[i]),
                  ),
          ),
          _CredentialFooter(ctl: ctl),
        ],
      ),
    );
  }
}

class _CredentialFooter extends StatelessWidget {
  const _CredentialFooter({required this.ctl});

  final ConnectionsController ctl;

  @override
  Widget build(BuildContext context) {
    final cred = ctl.credentials;
    if (cred == null) {
      return const SizedBox.shrink();
    }
    final c = context.hds;
    final text = cred.osVaultAvailable
        ? 'Passwords: ${cred.osVaultName}'
        : cred.fileVaultUnlocked
        ? 'Passwords: encrypted file (unlocked)'
        : cred.fileVaultExists
        ? 'Passwords: encrypted file (locked)'
        : 'No OS credential vault found';
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: c.border)),
      ),
      child: Row(
        children: <Widget>[
          Icon(Icons.key_outlined, size: 14, color: c.textMuted),
          const SizedBox(width: HdsSpace.xs),
          Expanded(
            child: Tooltip(
              message: cred.osVaultProblem ?? cred.fileVaultPath,
              child: Text(
                text,
                style: TextStyle(fontSize: HdsType.small, color: c.textMuted),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
          PopupMenuButton<String>(
            tooltip: 'Credential storage',
            iconSize: 16,
            icon: const Icon(Icons.more_horiz, size: 16),
            onSelected: (String v) async {
              switch (v) {
                case 'open':
                  await credentialFileFlow(context, ctl);
                case 'lock':
                  await ctl.lockCredentialFile();
                case 'change':
                  final p = await askNewPassphrase(context, ctl, 'New master passphrase', 'Change');
                  if (p != null) {
                    await ctl.changeCredentialPassphrase(p);
                  }
              }
            },
            itemBuilder: (_) => <PopupMenuEntry<String>>[
              if (!cred.fileVaultExists) const PopupMenuItem<String>(value: 'open', child: Text('Create encrypted credential file…')),
              if (cred.fileVaultExists && !cred.fileVaultUnlocked)
                const PopupMenuItem<String>(value: 'open', child: Text('Unlock credential file…')),
              if (cred.fileVaultUnlocked) const PopupMenuItem<String>(value: 'lock', child: Text('Lock credential file')),
              if (cred.fileVaultUnlocked) const PopupMenuItem<String>(value: 'change', child: Text('Change passphrase…')),
            ],
          ),
        ],
      ),
    );
  }
}

IconData _iconFor(TreeRow r) => switch (r.kind) {
  NodeKind.folder => r.expanded ? Icons.folder_open_outlined : Icons.folder_outlined,
  NodeKind.connection => Icons.storage_outlined,
  NodeKind.database => Icons.dns_outlined,
  NodeKind.schema => Icons.schema_outlined,
  NodeKind.group => Icons.folder_special_outlined,
  NodeKind.message => r.isError ? Icons.error_outline : Icons.info_outline,
  NodeKind.object => switch (r.object?.kind) {
    'table' => Icons.table_rows_outlined,
    'view' || 'materialized_view' => Icons.visibility_outlined,
    'function' || 'procedure' => Icons.functions,
    'sequence' => Icons.format_list_numbered,
    _ => Icons.data_object,
  },
};

class _TreeRowView extends StatelessWidget {
  const _TreeRowView({required this.ctl, required this.row});

  final ConnectionsController ctl;
  final TreeRow row;

  Future<void> _activate(BuildContext context) async {
    if (row.kind == NodeKind.connection && !ctl.isConnected(row.profileId!)) {
      await ctl.select(row);
      if (context.mounted) {
        await connectFlow(context, ctl, row.profileId!);
      }
      return;
    }
    await ctl.toggle(row);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final selected = ctl.selectedKey == row.key;
    final p = row.profile;
    final connected = p != null && ctl.isConnected(p.id);
    final unhealthy = p != null && (ctl.health[p.id]?.healthy == false);
    final stripe = parseConnectionColor(p?.color);
    return GestureDetector(
      onSecondaryTapDown: (TapDownDetails d) => _contextMenu(context, d.globalPosition),
      child: Material(
        color: selected ? c.accent.withValues(alpha: 0.14) : Colors.transparent,
        child: InkWell(
          onTap: row.kind == NodeKind.message ? null : () => ctl.select(row),
          onDoubleTap: row.expandable ? () => _activate(context) : null,
          child: Row(
            children: <Widget>[
              Container(width: 3, color: stripe ?? Colors.transparent),
              SizedBox(width: 4.0 + row.depth * 14),
              SizedBox(
                width: 18,
                child: row.expandable
                    ? InkWell(
                        onTap: () => _activate(context),
                        child: Icon(row.expanded ? Icons.expand_more : Icons.chevron_right, size: 16, color: c.textMuted),
                      )
                    : null,
              ),
              if (row.loading)
                const HdsSpinner(size: 14, strokeWidth: 1.5, semanticsLabel: null)
              else
                Icon(_iconFor(row), size: 15, color: row.isError ? c.danger : (connected ? c.accent : c.textMuted)),
              const SizedBox(width: HdsSpace.sm),
              Flexible(
                child: Text(
                  row.label,
                  style: TextStyle(fontSize: HdsType.body, color: row.isError ? c.danger : null),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (row.detail.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(left: HdsSpace.sm),
                  child: Text(
                    row.detail,
                    style: TextStyle(color: c.textMuted, fontSize: HdsType.caption),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              const Spacer(),
              if (p != null && p.settings?.readOnly == true)
                Tooltip(
                  message: 'Read-only',
                  child: Icon(Icons.lock_outline, size: 13, color: c.textMuted),
                ),
              if (p != null && p.favorite) Icon(Icons.star, size: 13, color: c.warning),
              if (connected)
                Tooltip(
                  message: unhealthy ? 'Connection problem: ${ctl.health[p.id]?.lastError ?? ''}' : 'Connected',
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xs),
                    child: Icon(Icons.circle, size: 8, color: unhealthy ? c.danger : c.accent),
                  ),
                ),
              const SizedBox(width: HdsSpace.xs),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _contextMenu(BuildContext context, Offset at) async {
    await ctl.select(row);
    if (!context.mounted) {
      return;
    }
    final p = row.profile;
    final f = row.folder;
    final items = <PopupMenuEntry<String>>[
      if (p != null) ...<PopupMenuEntry<String>>[
        if (!ctl.isConnected(p.id)) const PopupMenuItem<String>(value: 'connect', child: Text('Connect')),
        if (ctl.isConnected(p.id)) const PopupMenuItem<String>(value: 'disconnect', child: Text('Disconnect')),
        if (ctl.isConnected(p.id)) const PopupMenuItem<String>(value: 'reconnect', child: Text('Reconnect')),
        const PopupMenuItem<String>(value: 'edit', child: Text('Edit…')),
        const PopupMenuItem<String>(value: 'duplicate', child: Text('Duplicate')),
        PopupMenuItem<String>(value: 'favorite', child: Text(p.favorite ? 'Remove from favorites' : 'Add to favorites')),
        const PopupMenuItem<String>(value: 'move', child: Text('Move to…')),
        const PopupMenuItem<String>(value: 'export', child: Text('Export…')),
        const PopupMenuDivider(),
        const PopupMenuItem<String>(value: 'delete', child: Text('Delete…')),
      ],
      if (f != null) ...<PopupMenuEntry<String>>[
        const PopupMenuItem<String>(value: 'newconn', child: Text('New connection here…')),
        const PopupMenuItem<String>(value: 'subfolder', child: Text('New sub-folder…')),
        const PopupMenuItem<String>(value: 'rename', child: Text('Rename…')),
        const PopupMenuItem<String>(value: 'move', child: Text('Move to…')),
        const PopupMenuDivider(),
        const PopupMenuItem<String>(value: 'delete', child: Text('Delete folder…')),
      ],
      if (row.profileId != null && p == null) const PopupMenuItem<String>(value: 'refresh', child: Text('Refresh')),
    ];
    if (items.isEmpty) {
      return;
    }
    final choice = await showMenu<String>(context: context, position: RelativeRect.fromLTRB(at.dx, at.dy, at.dx, at.dy), items: items);
    if (choice == null || !context.mounted) {
      return;
    }
    switch (choice) {
      case 'connect':
        await connectFlow(context, ctl, p!.id);
      case 'disconnect':
        await ctl.disconnect(p!.id);
      case 'reconnect':
        await ctl.reconnect(p!.id);
      case 'edit':
        await ConnectionEditorDialog.show(context, ctl, existing: p);
      case 'duplicate':
        await ctl.duplicate(p!.id);
      case 'favorite':
        await ctl.toggleFavorite(p!);
      case 'move':
        await _moveTo(context, ctl, profile: p, folder: f);
      case 'export':
        await exportConnections(context, ctl, ids: <String>[p!.id]);
      case 'delete':
        if (p != null) {
          await _deleteConnection(context, ctl, p);
        } else if (f != null) {
          await _deleteFolder(context, ctl, f);
        }
      case 'newconn':
        await newConnection(context, ctl, folderId: f!.id);
      case 'subfolder':
        await _newFolder(context, ctl, f!.id);
      case 'rename':
        final name = await askText(context, title: 'Rename folder', initial: f!.name, confirm: 'Rename');
        if (name != null) {
          await ctl.renameFolder(f.id, name);
        }
      case 'refresh':
        await ctl.refresh(row);
    }
  }
}

// ---- details panel ----------------------------------------------------------------------------

class _DetailsPanel extends StatelessWidget {
  const _DetailsPanel({required this.ctl});

  final ConnectionsController ctl;

  @override
  Widget build(BuildContext context) {
    final key = ctl.selectedKey;
    final d = ctl.details;
    if (d != null) {
      return _ObjectView(ctl: ctl, details: d);
    }
    if (key != null && key.startsWith('c:')) {
      final id = key.substring(2).split('/').first;
      final p = ctl.profile(id);
      if (p != null) {
        return _ConnectionView(ctl: ctl, profile: p);
      }
    }
    if (key != null && key.startsWith('f:')) {
      final f = ctl.folder(key.substring(2));
      if (f != null) {
        final count = ctl.connections.where((ConnectionProfileDto c) => c.folderId == f.id).length;
        return EmptyState(
          icon: Icons.folder_outlined,
          title: ctl.folderPath(f.id),
          message: '$count connection(s) in this folder.',
          actions: <Widget>[
            OutlinedButton(
              onPressed: () => newConnection(context, ctl, folderId: f.id),
              child: const Text('New Connection Here'),
            ),
          ],
        );
      }
    }
    return _Overview(ctl: ctl);
  }
}

/// Where a connection points, for lists: the file, or host:port/database.
String connectionTarget(ConnectionProfileDto p, ConnectionsController ctl) {
  final s = p.settings;
  if (s == null) {
    return '';
  }
  if (ctl.driver(s.driver)?.fileBased ?? false) {
    return s.filePath;
  }
  return '${s.host}:${s.port}${s.database.isEmpty ? '' : '/${s.database}'}';
}

/// The connection's state as a badge: connecting, connected, problem or idle.
Widget connectionStateBadge(ConnectionsController ctl, String id) {
  if (ctl.connecting.contains(id)) {
    return const StatusBadge(label: 'Connecting', tone: HdsTone.info, dot: true);
  }
  if (ctl.sessions[id] == null) {
    return const StatusBadge(label: 'Not connected', dot: true);
  }
  if (ctl.health[id]?.healthy == false) {
    return const StatusBadge(label: 'Problem', tone: HdsTone.danger, dot: true);
  }
  return const StatusBadge(label: 'Connected', tone: HdsTone.success, dot: true);
}

/// Shown when nothing is selected: a summary of every saved connection.
class _Overview extends StatelessWidget {
  const _Overview({required this.ctl});

  final ConnectionsController ctl;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final all = ctl.connections;
    bool isOpen(ConnectionProfileDto p) => ctl.sessions.containsKey(p.id);
    final open = all.where(isOpen).length;
    final readOnly = all.where((ConnectionProfileDto p) => p.settings?.readOnly ?? false).length;
    final favorites = all.where((ConnectionProfileDto p) => p.favorite).length;
    final sorted = <ConnectionProfileDto>[...all]
      ..sort((ConnectionProfileDto a, ConnectionProfileDto b) {
        final byOpen = (isOpen(b) ? 1 : 0) - (isOpen(a) ? 1 : 0);
        return byOpen != 0 ? byOpen : a.name.toLowerCase().compareTo(b.name.toLowerCase());
      });
    final types = <String, int>{};
    for (final p in all) {
      types[p.driverLabel] = (types[p.driverLabel] ?? 0) + 1;
    }
    return ColoredBox(
      color: c.canvas,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          WorkspaceHeader(
            icon: Icons.hub_outlined,
            title: 'Connections',
            subtitle: 'Saved database connections. Passwords stay in the OS vault or the encrypted credential file.',
            actions: <Widget>[
              ToolbarButton(icon: Icons.add_link, label: 'New connection', primary: true, onPressed: () => newConnection(context, ctl)),
            ],
          ),
          Expanded(
            child: ListView(
              padding: const EdgeInsets.all(HdsSpace.xl),
              children: <Widget>[
                LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints box) {
                    final tiles = <Widget>[
                      StatTile(label: 'Saved', value: '${all.length}', icon: Icons.storage_outlined),
                      StatTile(
                        label: 'Open now',
                        value: '$open',
                        icon: Icons.power_outlined,
                        tone: open > 0 ? HdsTone.success : HdsTone.neutral,
                      ),
                      StatTile(label: 'Read-only', value: '$readOnly', icon: Icons.lock_outline),
                      StatTile(label: 'Favorites', value: '$favorites', icon: Icons.star_border),
                    ];
                    final perRow = box.maxWidth >= 720 ? 4 : 2;
                    final w = (box.maxWidth - HdsSpace.md * (perRow - 1)) / perRow;
                    return Wrap(
                      spacing: HdsSpace.md,
                      runSpacing: HdsSpace.md,
                      children: <Widget>[for (final t in tiles) SizedBox(width: w, child: t)],
                    );
                  },
                ),
                const SizedBox(height: HdsSpace.xl),
                SectionCard(
                  title: 'All connections',
                  description: all.isEmpty ? null : 'Select a row to see its properties. Double-click a connection in the tree to connect.',
                  icon: Icons.list_alt,
                  trailing: <Widget>[for (final e in types.entries) StatusBadge(label: '${e.key} · ${e.value}')],
                  padding: EdgeInsets.zero,
                  child: all.isEmpty
                      ? Padding(
                          padding: const EdgeInsets.all(HdsSpace.xl),
                          child: Text(
                            'No saved connections. Add a PostgreSQL, MySQL, MariaDB, SQLite or DuckDB connection to query it in SQL Studio, '
                            'reverse-engineer it into a data model or use it as a preparation source.',
                            style: context.text.bodyMedium?.copyWith(color: c.textMuted),
                          ),
                        )
                      : Column(
                          children: <Widget>[
                            const _OverviewRow.header(),
                            for (final p in sorted) _OverviewRow(ctl: ctl, profile: p),
                          ],
                        ),
                ),
                if (ctl.drivers.isNotEmpty) ...<Widget>[
                  const SizedBox(height: HdsSpace.xl),
                  SectionCard(
                    title: 'Database types in this build',
                    icon: Icons.extension_outlined,
                    child: Wrap(
                      spacing: HdsSpace.sm,
                      runSpacing: HdsSpace.sm,
                      children: <Widget>[
                        for (final d in ctl.drivers)
                          StatusBadge(label: d.label, icon: d.fileBased ? Icons.insert_drive_file_outlined : Icons.dns_outlined),
                      ],
                    ),
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _OverviewRow extends StatelessWidget {
  const _OverviewRow({required ConnectionsController this.ctl, required ConnectionProfileDto this.profile}) : header = false;

  const _OverviewRow.header() : ctl = null, profile = null, header = true;

  final ConnectionsController? ctl;
  final ConnectionProfileDto? profile;
  final bool header;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    Widget cell(int flex, Widget child) => Expanded(
      flex: flex,
      child: Padding(
        padding: const EdgeInsets.only(right: HdsSpace.md),
        child: child,
      ),
    );
    if (header) {
      final style = context.text.labelSmall?.copyWith(color: c.textMuted, letterSpacing: 0.6, fontWeight: FontWeight.w600);
      return Container(
        height: 30,
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl),
        decoration: BoxDecoration(
          color: c.panelAlt,
          border: Border(
            top: BorderSide(color: c.border),
            bottom: BorderSide(color: c.border),
          ),
        ),
        child: Row(
          children: <Widget>[
            cell(4, Text('NAME', style: style)),
            cell(2, Text('TYPE', style: style)),
            cell(5, Text('TARGET', style: style)),
            cell(2, Text('ACCESS', style: style)),
            cell(2, Text('STATUS', style: style)),
          ],
        ),
      );
    }
    final p = profile!;
    final ctl = this.ctl!;
    final readOnly = p.settings?.readOnly ?? false;
    return InkWell(
      onTap: () => ctl.selectKey('c:${p.id}'),
      hoverColor: c.hover,
      child: Container(
        height: 38,
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.xl),
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: c.border)),
        ),
        child: Row(
          children: <Widget>[
            cell(
              4,
              Row(
                children: <Widget>[
                  Icon(p.favorite ? Icons.star : Icons.storage_outlined, size: 15, color: p.favorite ? c.warning : c.textMuted),
                  const SizedBox(width: HdsSpace.sm),
                  Flexible(
                    child: Text(
                      p.name,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ),
                ],
              ),
            ),
            cell(2, Text(p.driverLabel, overflow: TextOverflow.ellipsis, style: context.text.bodySmall)),
            cell(
              5,
              Text(
                connectionTarget(p, ctl),
                overflow: TextOverflow.ellipsis,
                style: context.mono.copyWith(fontSize: HdsType.small, color: c.textMuted),
              ),
            ),
            cell(
              2,
              Align(
                alignment: Alignment.centerLeft,
                child: readOnly
                    ? const StatusBadge(label: 'Read-only', tone: HdsTone.warning, icon: Icons.lock_outline)
                    : const StatusBadge(label: 'Read/write'),
              ),
            ),
            cell(2, Align(alignment: Alignment.centerLeft, child: connectionStateBadge(ctl, p.id))),
          ],
        ),
      ),
    );
  }
}

class _ConnectionView extends StatelessWidget {
  const _ConnectionView({required this.ctl, required this.profile});

  final ConnectionsController ctl;
  final ConnectionProfileDto profile;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final s = profile.settings;
    final session = ctl.sessions[profile.id];
    final h = ctl.health[profile.id];
    final busy = ctl.connecting.contains(profile.id);
    final drv = s == null ? null : ctl.driver(s.driver);
    final props = <(String, String)>[
      ('Type', profile.driverLabel),
      if (drv?.fileBased ?? false)
        ('File', s?.filePath ?? '')
      else ...<(String, String)>[
        ('Host', '${s?.host ?? ''}:${s?.port ?? ''}'),
        ('Database', s?.database.isEmpty ?? true ? '(default)' : s!.database),
        ('User', s?.username ?? ''),
        ('TLS', s?.tlsMode.name ?? ''),
        (
          'Password',
          switch (profile.passwordStorage) {
            'os' => 'Saved in ${ctl.credentials?.osVaultName ?? 'OS vault'}',
            'file' => 'Saved in the encrypted credential file',
            _ => 'Asked on connect',
          },
        ),
        ('Connect timeout', '${s?.connectTimeoutSecs ?? 0} s'),
      ],
      ('Read-only', (s?.readOnly ?? false) ? 'Yes' : 'No'),
      ('Query timeout', (s?.queryTimeoutSecs ?? 0) == 0 ? 'None' : '${s!.queryTimeoutSecs} s'),
      if (profile.folderId != null) ('Folder', ctl.folderPath(profile.folderId)),
      if (profile.tags.isNotEmpty) ('Tags', profile.tags.join(', ')),
      if (profile.description.isNotEmpty) ('Description', profile.description),
      ('Last connected', profile.lastConnectedAt ?? 'Never'),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            if (session == null)
              FilledButton.icon(
                key: const Key('conn.connect'),
                onPressed: busy ? null : () => connectFlow(context, ctl, profile.id),
                icon: const Icon(Icons.power_outlined, size: 16),
                label: const Text('Connect'),
              )
            else ...<Widget>[
              OutlinedButton.icon(
                key: const Key('conn.disconnect'),
                onPressed: () => ctl.disconnect(profile.id),
                icon: const Icon(Icons.power_off_outlined, size: 16),
                label: const Text('Disconnect'),
              ),
              ToolbarIconButton(icon: Icons.sync, tooltip: 'Reconnect', onPressed: () => ctl.reconnect(profile.id)),
              ToolbarIconButton(icon: Icons.monitor_heart_outlined, tooltip: 'Check health', onPressed: () => ctl.checkHealth(profile.id)),
            ],
            const ToolbarSeparator(),
            ToolbarIconButton(
              icon: Icons.edit_outlined,
              tooltip: 'Edit',
              onPressed: () => ConnectionEditorDialog.show(context, ctl, existing: profile),
            ),
            ToolbarIconButton(icon: Icons.copy_outlined, tooltip: 'Duplicate', onPressed: () => ctl.duplicate(profile.id)),
            ToolbarIconButton(
              icon: profile.favorite ? Icons.star : Icons.star_border,
              tooltip: profile.favorite ? 'Remove from favorites' : 'Add to favorites',
              onPressed: () => ctl.toggleFavorite(profile),
            ),
            ToolbarIconButton(icon: Icons.delete_outline, tooltip: 'Delete', onPressed: () => _deleteConnection(context, ctl, profile)),
          ],
        ),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.all(HdsSpace.xl),
            children: <Widget>[
              Row(
                children: <Widget>[
                  IconTile(icon: drv?.fileBased ?? false ? Icons.insert_drive_file_outlined : Icons.dns_outlined),
                  const SizedBox(width: HdsSpace.md),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(profile.name, style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.w700)),
                        const SizedBox(height: HdsSpace.xxs),
                        Text(
                          '${profile.driverLabel} · ${connectionTarget(profile, ctl)}',
                          overflow: TextOverflow.ellipsis,
                          style: context.text.bodySmall?.copyWith(color: c.textMuted),
                        ),
                      ],
                    ),
                  ),
                  if (s?.readOnly ?? false) ...<Widget>[
                    const StatusBadge(label: 'Read-only', tone: HdsTone.warning, icon: Icons.lock_outline),
                    const SizedBox(width: HdsSpace.sm),
                  ],
                  connectionStateBadge(ctl, profile.id),
                ],
              ),
              const SizedBox(height: HdsSpace.lg),
              if (profile.settingsError != null) Text(profile.settingsError!, style: TextStyle(color: c.danger)),
              Row(
                children: <Widget>[
                  Icon(Icons.circle, size: 10, color: session == null ? c.textMuted : (h?.healthy == false ? c.danger : c.success)),
                  const SizedBox(width: HdsSpace.sm),
                  Expanded(
                    child: Text(
                      session == null
                          ? (busy ? 'Connecting…' : 'Not connected')
                          : h?.healthy == false
                          ? 'Connection problem: ${h?.lastError ?? ''}'
                          : 'Connected · ${session.serverVersion}${h?.latencyMs != null ? ' · ${h!.latencyMs} ms' : ''}',
                      key: const Key('conn.status'),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: HdsSpace.lg),
              SectionCard(
                title: 'Properties',
                icon: Icons.tune,
                child: KeyValueTable(rows: props, selectable: true),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _ObjectView extends StatelessWidget {
  const _ObjectView({required this.ctl, required this.details});

  final ConnectionsController ctl;
  final ObjectDetails details;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final o = details.object;
    final header = PanelHeader(
      title: '${details.qualifiedName}  ·  ${o.kind.replaceAll('_', ' ')}',
      actions: <Widget>[
        if (o.isRelation) ToolbarIconButton(icon: Icons.refresh, tooltip: 'Reload data', onPressed: ctl.loadPreview),
        if (details.previewLoading)
          ToolbarIconButton(icon: Icons.stop_circle_outlined, tooltip: 'Cancel', onPressed: () => ctl.cancelWork(details.profileId)),
      ],
    );
    if (!o.isRelation) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          header,
          Padding(padding: const EdgeInsets.all(HdsSpace.lg), child: SelectableText(o.detail.isEmpty ? o.name : '${o.name}${o.detail}')),
        ],
      );
    }
    if (details.loading) {
      return Column(
        children: <Widget>[
          header,
          const Expanded(child: HdsLoadingView()),
        ],
      );
    }
    if (details.error != null) {
      return Column(
        children: <Widget>[
          header,
          Expanded(
            child: EmptyState(icon: Icons.error_outline, title: 'Could not read this object', message: details.error),
          ),
        ],
      );
    }
    final st = details.structure!;
    final tabs = <(String, Widget)>[
      ('Data', _PreviewView(ctl: ctl, details: details)),
      ('Columns (${st.columns.length})', _ColumnsView(columns: st.columns)),
      if (st.indexes.isNotEmpty || (ctl.capabilitiesOf(details.profileId)?.indexes ?? false))
        ('Indexes (${st.indexes.length})', _IndexesView(indexes: st.indexes)),
      ('Constraints (${st.constraints.length})', _ConstraintsView(constraints: st.constraints)),
      if (st.ddl != null)
        (
          'DDL',
          SingleChildScrollView(
            padding: const EdgeInsets.all(HdsSpace.lg),
            child: SelectableText(st.ddl!, style: context.mono),
          ),
        ),
    ];
    return DefaultTabController(
      length: tabs.length,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          header,
          Container(
            decoration: BoxDecoration(
              border: Border(bottom: BorderSide(color: c.border)),
            ),
            child: TabBar(
              isScrollable: true,
              tabAlignment: TabAlignment.start,
              tabs: <Widget>[for (final t in tabs) Tab(height: 32, text: t.$1)],
            ),
          ),
          Expanded(child: TabBarView(children: <Widget>[for (final t in tabs) t.$2])),
        ],
      ),
    );
  }
}

class _PreviewView extends StatefulWidget {
  const _PreviewView({required this.ctl, required this.details});

  final ConnectionsController ctl;
  final ObjectDetails details;

  @override
  State<_PreviewView> createState() => _PreviewViewState();
}

class _PreviewViewState extends State<_PreviewView> {
  PagedGridSource? _source;
  RowSetDto? _for;

  PagedGridSource? _sourceFor(RowSetDto? rs) {
    if (rs == null) {
      return null;
    }
    if (!identical(rs, _for)) {
      _source?.dispose();
      final rows = rs.rows;
      _for = rs;
      _source = PagedGridSource(
        columns: <GridColumn>[for (final col in rs.columns) GridColumn(name: col.name, dataType: col.dataType)],
        rowCount: rows.length,
        loader: (int offset, int limit) async => GridPage(
          offset: offset,
          rows: rows.sublist(offset.clamp(0, rows.length), (offset + limit).clamp(0, rows.length)),
          totalRows: rows.length,
        ),
      );
    }
    return _source;
  }

  @override
  void dispose() {
    _source?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final d = widget.details;
    if (d.previewLoading && d.preview == null) {
      return const HdsLoadingView();
    }
    if (d.previewError != null) {
      return EmptyState(
        icon: Icons.error_outline,
        title: 'Could not load rows',
        message: d.previewError,
        actions: <Widget>[OutlinedButton(onPressed: widget.ctl.loadPreview, child: const Text('Try again'))],
      );
    }
    final src = _sourceFor(d.preview);
    if (src == null) {
      return const SizedBox.shrink();
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Expanded(child: DataGrid(source: src)),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: HdsSpace.xs),
          child: Text(
            src.rowCount >= ConnectionsController.previewLimit
                ? 'First ${ConnectionsController.previewLimit} rows'
                : '${src.rowCount} row(s)',
            style: TextStyle(fontSize: HdsType.small, color: context.hds.textMuted),
          ),
        ),
      ],
    );
  }
}

Widget _table(BuildContext context, List<String> headers, List<List<String>> rows) {
  final c = context.hds;
  if (rows.isEmpty) {
    return const Center(child: Text('None'));
  }
  return SingleChildScrollView(
    padding: const EdgeInsets.all(HdsSpace.md),
    child: SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: DataTable(
        headingRowHeight: 30,
        dataRowMinHeight: 26,
        dataRowMaxHeight: 40,
        border: TableBorder(horizontalInside: BorderSide(color: c.border)),
        columns: <DataColumn>[for (final h in headers) DataColumn(label: Text(h))],
        rows: <DataRow>[
          for (final r in rows) DataRow(cells: <DataCell>[for (final v in r) DataCell(SelectableText(v))]),
        ],
      ),
    ),
  );
}

class _ColumnsView extends StatelessWidget {
  const _ColumnsView({required this.columns});

  final List<ColumnInfoDto> columns;

  @override
  Widget build(BuildContext context) => _table(
    context,
    const <String>['Name', 'Type', 'Nullable', 'Default', 'Key'],
    <List<String>>[
      for (final c in columns) <String>[c.name, c.dataType, c.nullable ? 'yes' : 'no', c.defaultValue ?? '', c.primaryKey ? 'PK' : ''],
    ],
  );
}

class _IndexesView extends StatelessWidget {
  const _IndexesView({required this.indexes});

  final List<IndexInfoDto> indexes;

  @override
  Widget build(BuildContext context) => _table(
    context,
    const <String>['Name', 'Columns', 'Unique', 'Primary', 'Definition'],
    <List<String>>[
      for (final i in indexes) <String>[i.name, i.columns.join(', '), i.unique ? 'yes' : '', i.primary ? 'yes' : '', i.definition],
    ],
  );
}

class _ConstraintsView extends StatelessWidget {
  const _ConstraintsView({required this.constraints});

  final List<ConstraintInfoDto> constraints;

  @override
  Widget build(BuildContext context) => _table(
    context,
    const <String>['Name', 'Kind', 'Columns', 'References', 'Definition'],
    <List<String>>[
      for (final c in constraints)
        <String>[
          c.name,
          c.kind.replaceAll('_', ' '),
          c.columns.join(', '),
          c.referencedTable == null ? '' : '${c.referencedTable}(${c.referencedColumns.join(', ')})',
          c.definition,
        ],
    ],
  );
}
