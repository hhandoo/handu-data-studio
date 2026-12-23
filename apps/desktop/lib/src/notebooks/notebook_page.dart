import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/scope.dart';
import '../connections/connection_dialogs.dart' show confirmAction;
import '../engine/engine.dart';
import '../source_control/source_control_dialogs.dart' show askFields;
import 'notebook_controller.dart';
import 'notebook_outputs.dart';

/// Notebooks workspace: Jupyter notebooks in the project, run by a local
/// Python kernel, with SQL cells run in a warehouse.
class NotebookPage extends StatefulWidget {
  const NotebookPage({super.key});

  @override
  State<NotebookPage> createState() => _NotebookPageState();
}

class _NotebookPageState extends State<NotebookPage> {
  NotebookController? _ctl;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final ctl = AppScope.of(context).notebooks;
    if (!identical(ctl, _ctl)) {
      _ctl = ctl;
      unawaited(ctl.ensureLoaded());
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctl = AppScope.of(context).notebooks;
    return ListenableBuilder(
      listenable: ctl,
      builder: (BuildContext context, _) {
        final c = context.hds;
        if (!ctl.hasProject) {
          return Material(
            color: c.canvas,
            child: const EmptyState(
              icon: Icons.menu_book_outlined,
              title: 'Open a project to use notebooks',
              message: 'Notebooks are kept as .ipynb files in the project\'s "notebooks" folder.',
            ),
          );
        }
        return Material(
          color: c.canvas,
          child: LayoutBuilder(
            builder: (BuildContext context, BoxConstraints box) => ResizableSplit(
              axis: Axis.horizontal,
              initialExtent: box.maxWidth < 900 ? 230 : 280,
              minFirst: 200,
              minSecond: 420,
              first: Material(
                color: c.panel,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border(right: BorderSide(color: c.border)),
                  ),
                  child: _Sidebar(controller: ctl),
                ),
              ),
              second: ctl.path == null ? _NoNotebook(controller: ctl) : _Editor(controller: ctl),
            ),
          ),
        );
      },
    );
  }
}

Future<void> _newNotebook(BuildContext context, NotebookController ctl) async {
  final v = await askFields(
    context,
    title: 'New notebook',
    confirm: 'Create',
    fields: const <String>['Name'],
    message: 'Saved as notebooks/<name>.ipynb in the project.',
  );
  if (v != null && v[0].trim().isNotEmpty) {
    await ctl.create(v[0]);
  }
}

Future<void> _import(BuildContext context, NotebookController ctl) async {
  final dialogs = AppScope.of(context).dialogs;
  final p = await dialogs.openLocation(label: 'Jupyter notebooks', extensions: const <String>['ipynb']);
  if (p != null) {
    await ctl.importFile(p);
  }
}

// ---- sidebar ------------------------------------------------------------------------------

class _Sidebar extends StatelessWidget {
  const _Sidebar({required this.controller});

  final NotebookController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final idle = ctl.busy == null;
    return ListView(
      children: <Widget>[
        PanelHeader(
          title: 'Notebooks',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('nb-new'),
              icon: Icons.add,
              tooltip: 'New notebook',
              onPressed: idle ? () => _newNotebook(context, ctl) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-import'),
              icon: Icons.file_open_outlined,
              tooltip: 'Import a notebook file',
              onPressed: idle ? () => _import(context, ctl) : null,
            ),
          ],
        ),
        if (ctl.notebooks.isEmpty)
          Padding(
            padding: const EdgeInsets.all(HdsSpace.md),
            child: Text('No notebooks in this project yet.', style: TextStyle(color: c.textMuted)),
          ),
        for (final n in ctl.notebooks)
          ListTile(
            key: ValueKey<String>('nb-item-${n.name}'),
            dense: true,
            selected: n.path == ctl.path,
            selectedTileColor: c.selection,
            leading: Icon(n.error == null ? Icons.description_outlined : Icons.error_outline, size: 18),
            title: Text(n.name, maxLines: 1, overflow: TextOverflow.ellipsis),
            subtitle: Text(n.error ?? (n.cells == 1 ? '1 cell' : '${n.cells} cells'), maxLines: 1, overflow: TextOverflow.ellipsis),
            onTap: idle && n.error == null ? () => unawaited(ctl.open(n.path)) : null,
            trailing: ToolbarIconButton(
              key: ValueKey<String>('nb-delete-${n.name}'),
              icon: Icons.delete_outline,
              tooltip: 'Remove notebook',
              onPressed: idle ? () => _delete(context, ctl, n) : null,
            ),
          ),
        const SizedBox(height: HdsSpace.md),
        _PythonPanel(controller: ctl),
      ],
    );
  }

  Future<void> _delete(BuildContext context, NotebookController ctl, NotebookSummaryDto n) async {
    final ok = await confirmAction(
      context,
      title: 'Remove notebook "${n.name}"?',
      message: 'The file is moved to "notebooks/.history" in the project. Nothing is erased.',
      confirm: 'Remove',
    );
    if (ok) {
      await ctl.delete(n.path);
    }
  }
}

class _PythonPanel extends StatelessWidget {
  const _PythonPanel({required this.controller});

  final NotebookController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final py = ctl.python;
    final idle = ctl.busy == null;
    final source = switch (py?.source) {
      'configured' => 'chosen in this app',
      'bundled' => 'bundled with the app',
      'development' => 'from HDS_PYTHON',
      _ => 'not set up',
    };
    String pkg(String name, String? v) => '$name ${v ?? 'not installed'}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        PanelHeader(
          title: 'Python',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('nb-python-limits'),
              icon: Icons.speed,
              tooltip: 'Kernel limits',
              onPressed: idle && py != null ? () => _limits(context, py) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-python-network'),
              icon: py?.networkBlockSetting ?? false ? Icons.public_off : Icons.public,
              tooltip: py?.networkBlockSetting ?? false ? 'Allow network access for Python' : 'Block network access for Python',
              onPressed: idle && py != null ? () => controller.setBlockNetwork(!py.networkBlockSetting) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-python-choose'),
              icon: Icons.tune,
              tooltip: 'Choose the Python interpreter',
              onPressed: idle ? () => _choose(context) : null,
            ),
          ],
        ),
        Padding(
          key: const ValueKey<String>('nb-python-status'),
          padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md, vertical: HdsSpace.xs),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  StatusBadge(
                    label: py == null
                        ? 'Checking'
                        : ctl.pythonReady
                        ? 'Python ${py.version}'
                        : 'Not ready',
                    tone: ctl.pythonReady ? HdsTone.success : HdsTone.warning,
                    dot: true,
                  ),
                  const SizedBox(width: HdsSpace.sm),
                  Flexible(
                    child: Text(
                      source,
                      style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                    ),
                  ),
                ],
              ),
              if (py?.executable != null)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.xs),
                  child: Text(
                    py!.executable!,
                    style: context.mono.copyWith(fontSize: HdsType.caption),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              if (py?.executable != null)
                Text(
                  '${pkg('ipykernel', py!.ipykernel)} · ${pkg('pyarrow', py.pyarrow)} · ${pkg('pandas', py.pandas)}',
                  style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                ),
              if (py?.problem != null)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.xs),
                  child: Text(
                    py!.problem!,
                    style: TextStyle(color: c.warning, fontSize: HdsType.small),
                  ),
                ),
              if (py != null)
                Padding(
                  padding: const EdgeInsets.only(top: HdsSpace.xs),
                  child: Text(
                    limitsLabel(py),
                    key: const ValueKey<String>('nb-python-limits-label'),
                    style: TextStyle(color: py.limitsEnforced ? c.textMuted : c.warning, fontSize: HdsType.small),
                  ),
                ),
              if (py != null)
                Text(
                  networkLabel(py),
                  key: const ValueKey<String>('nb-python-network-label'),
                  style: TextStyle(
                    color: py.networkBlocked && !py.networkBlockAvailable ? c.warning : c.textMuted,
                    fontSize: HdsType.small,
                  ),
                ),
            ],
          ),
        ),
        PanelHeader(
          title: 'Environments',
          actions: <Widget>[
            ToolbarIconButton(
              key: const ValueKey<String>('nb-env-new'),
              icon: Icons.add,
              tooltip: 'New environment',
              onPressed: idle && ctl.pythonReady ? () => _newEnv(context) : null,
            ),
          ],
        ),
        if (ctl.envs.isEmpty)
          Padding(
            padding: const EdgeInsets.all(HdsSpace.md),
            child: Text(
              'Notebooks use the Python above. An environment adds packages from wheel files, offline.',
              style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
            ),
          ),
        for (final e in ctl.envs)
          ListTile(
            key: ValueKey<String>('nb-env-${e.name}'),
            dense: true,
            leading: const Icon(Icons.inventory_2_outlined, size: 18),
            title: Text(e.name),
            subtitle: Text(
              e.problem ?? 'Python ${e.version ?? '?'}${e.ipykernel == null ? ' · no ipykernel' : ''}',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                ToolbarIconButton(
                  key: ValueKey<String>('nb-env-packages-${e.name}'),
                  icon: Icons.list_alt,
                  tooltip: 'Packages',
                  onPressed: idle
                      ? () => showDialog<void>(
                          context: context,
                          builder: (_) => _PackagesDialog(controller: ctl, env: e.name),
                        )
                      : null,
                ),
                ToolbarIconButton(
                  key: ValueKey<String>('nb-env-remove-${e.name}'),
                  icon: Icons.delete_outline,
                  tooltip: 'Remove environment',
                  onPressed: idle ? () => _removeEnv(context, e.name) : null,
                ),
              ],
            ),
          ),
      ],
    );
  }

  Future<void> _limits(BuildContext context, PythonStatusDto py) async {
    final v = await showDialog<List<String>>(
      context: context,
      builder: (_) => _LimitsDialog(python: py),
    );
    if (v == null) {
      return;
    }
    int? parse(String s) => s.trim().isEmpty ? null : int.tryParse(s.trim());
    final memory = parse(v[0]);
    final cpu = parse(v[1]);
    if ((v[0].trim().isNotEmpty && memory == null) || (v[1].trim().isNotEmpty && cpu == null)) {
      controller.app.notify('Limits need whole numbers', isError: true);
      return;
    }
    await controller.setLimits(memoryMb: memory, cpuSecs: cpu);
  }

  Future<void> _choose(BuildContext context) async {
    final dialogs = AppScope.of(context).dialogs;
    final ctl = controller;
    final choice = await showDialog<String>(
      context: context,
      builder: (BuildContext context) => AlertDialog(
        title: const Text('Python for notebooks'),
        content: const SizedBox(
          width: 460,
          child: Text(
            'Choose a Python 3.11+ interpreter (python3, or python.exe on Windows) that has ipykernel installed; '
            'pyarrow and pandas are needed for hds.table and hds.write. The app does not search your computer '
            'for Python and does not download packages.',
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(context, 'clear'), child: const Text('Clear Choice')),
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(
            key: const ValueKey<String>('nb-python-pick'),
            onPressed: () => Navigator.pop(context, 'pick'),
            child: const Text('Choose File…'),
          ),
        ],
      ),
    );
    if (choice == 'clear') {
      await ctl.setInterpreter(null);
    } else if (choice == 'pick') {
      final p = await dialogs.openLocation(label: 'Python interpreter');
      if (p != null) {
        await ctl.setInterpreter(p);
      }
    }
  }

  Future<void> _newEnv(BuildContext context) async {
    final v = await askFields(
      context,
      title: 'New Python environment',
      confirm: 'Create',
      fields: const <String>['Name'],
      message:
          'A virtual environment made from the Python above, in the app\'s data folder. It can use the packages '
          'already installed there (such as ipykernel), and you add more from wheel files.',
    );
    if (v != null && v[0].trim().isNotEmpty) {
      await controller.createEnv(v[0], inherit: true);
    }
  }

  Future<void> _removeEnv(BuildContext context, String name) async {
    final ok = await confirmAction(
      context,
      title: 'Remove environment "$name"?',
      message: 'Its folder is moved to "python-envs/.deleted" in the app\'s data folder. Nothing is erased.',
      confirm: 'Remove',
    );
    if (ok) {
      await controller.retireEnv(name);
    }
  }
}

class _PackagesDialog extends StatefulWidget {
  const _PackagesDialog({required this.controller, required this.env});

  final NotebookController controller;
  final String env;

  @override
  State<_PackagesDialog> createState() => _PackagesDialogState();
}

class _PackagesDialogState extends State<_PackagesDialog> {
  List<PythonPackageDto>? _packages;

  @override
  void initState() {
    super.initState();
    // After the first frame: listing marks the controller busy, which rebuilds the page.
    WidgetsBinding.instance.addPostFrameCallback((_) => unawaited(_reload()));
  }

  Future<void> _reload() async {
    final p = await widget.controller.packages(widget.env);
    if (mounted) {
      setState(() => _packages = p ?? <PythonPackageDto>[]);
    }
  }

  Future<void> _installWheel() async {
    final dialogs = AppScope.of(context).dialogs;
    final p = await dialogs.openLocation(label: 'Wheel files', extensions: const <String>['whl']);
    if (p != null && await widget.controller.install(widget.env, wheels: <String>[p])) {
      await _reload();
    }
  }

  Future<void> _installRequirements() async {
    final dialogs = AppScope.of(context).dialogs;
    final req = await dialogs.openLocation(label: 'Requirements file', extensions: const <String>['txt']);
    if (req == null || !mounted) {
      return;
    }
    final folder = await dialogs.folder(confirm: 'Use This Folder of Wheels');
    if (folder != null && await widget.controller.install(widget.env, requirements: req, findLinks: <String>[folder])) {
      await _reload();
    }
  }

  Future<void> _export() async {
    final dialogs = AppScope.of(context).dialogs;
    final dest = await dialogs.saveLocation(suggestedName: 'requirements.txt', label: 'Requirements', extensions: const <String>['txt']);
    if (dest != null) {
      await widget.controller.exportEnv(widget.env, dest);
    }
  }

  Future<void> _uninstall(PythonPackageDto p) async {
    final ok = await confirmAction(
      context,
      title: 'Remove ${p.name}?',
      message: 'It is uninstalled from "${widget.env}". You can install it again from its wheel file.',
      confirm: 'Remove',
    );
    if (ok && await widget.controller.uninstall(widget.env, p.name)) {
      await _reload();
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final pkgs = _packages;
    return AlertDialog(
      title: Text('Packages in "${widget.env}"'),
      content: SizedBox(
        width: 520,
        height: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'Packages are installed offline, from wheel files or a requirements file with a folder of wheels. Nothing is downloaded.',
              style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
            ),
            const SizedBox(height: HdsSpace.md),
            Expanded(
              child: pkgs == null
                  ? const HdsLoadingView()
                  : ListView(
                      children: <Widget>[
                        for (final p in pkgs)
                          ListTile(
                            key: ValueKey<String>('nb-pkg-${p.name}'),
                            dense: true,
                            title: Text(p.name),
                            subtitle: Text(p.local ? p.version : '${p.version} · from the base Python'),
                            trailing: p.local && p.name != 'pip'
                                ? ToolbarIconButton(
                                    key: ValueKey<String>('nb-pkg-remove-${p.name}'),
                                    icon: Icons.delete_outline,
                                    tooltip: 'Uninstall',
                                    onPressed: () => _uninstall(p),
                                  )
                                : null,
                          ),
                      ],
                    ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(key: const ValueKey<String>('nb-pkg-export'), onPressed: _export, child: const Text('Export Requirements…')),
        TextButton(
          key: const ValueKey<String>('nb-pkg-requirements'),
          onPressed: _installRequirements,
          child: const Text('Install Requirements…'),
        ),
        TextButton(key: const ValueKey<String>('nb-pkg-wheel'), onPressed: _installWheel, child: const Text('Install Wheel…')),
        FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Close')),
      ],
    );
  }
}

// ---- editor -------------------------------------------------------------------------------

class _NoNotebook extends StatelessWidget {
  const _NoNotebook({required this.controller});

  final NotebookController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    return EmptyState(
      icon: Icons.menu_book_outlined,
      title: ctl.notebooks.isEmpty ? 'No notebooks yet' : 'Open a notebook',
      message:
          'Notebooks mix Python, SQL and notes. Python runs in a local Jupyter kernel; SQL cells run in a warehouse. '
          'Files are standard .ipynb, so Jupyter can open them too.',
      actions: <Widget>[
        FilledButton(
          key: const ValueKey<String>('nb-new-empty'),
          onPressed: ctl.busy == null ? () => _newNotebook(context, ctl) : null,
          child: const Text('New Notebook'),
        ),
        OutlinedButton(onPressed: ctl.busy == null ? () => _import(context, ctl) : null, child: const Text('Import…')),
      ],
    );
  }
}

class _Editor extends StatelessWidget {
  const _Editor({required this.controller});

  final NotebookController controller;

  @override
  Widget build(BuildContext context) {
    final ctl = controller;
    final c = context.hds;
    final canRun = ctl.trusted && ctl.busy == null;
    final kernelLive = ctl.kernel != null;
    final (String kLabel, HdsTone kTone) = switch (ctl.kernelState) {
      KernelState.none => ('No kernel', HdsTone.neutral),
      KernelState.starting => ('Starting', HdsTone.info),
      KernelState.idle => ('Idle', HdsTone.success),
      KernelState.busy => ('Busy', HdsTone.accent),
      KernelState.dead => ('Stopped', HdsTone.danger),
    };
    final name = ctl.path!.split('/').last.replaceAll(RegExp(r'\.ipynb$'), '');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        HdsToolbar(
          children: <Widget>[
            const Icon(Icons.menu_book_outlined, size: 16),
            const SizedBox(width: HdsSpace.sm),
            Flexible(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 220),
                child: Text(name, key: const ValueKey<String>('nb-title'), maxLines: 1, overflow: TextOverflow.ellipsis),
              ),
            ),
            const ToolbarSeparator(),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-run'),
              icon: Icons.play_arrow,
              tooltip: 'Run cell and select the next (Shift+Enter)',
              onPressed: canRun && ctl.selectedId != null ? () => unawaited(ctl.runSelectedAndAdvance()) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-run-all'),
              icon: Icons.fast_forward,
              tooltip: 'Run all cells',
              onPressed: canRun ? () => unawaited(ctl.runAll()) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-interrupt'),
              icon: Icons.stop,
              tooltip: 'Interrupt',
              onPressed: ctl.running && kernelLive ? () => unawaited(ctl.interrupt()) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-restart'),
              icon: Icons.restart_alt,
              tooltip: 'Restart kernel',
              onPressed: kernelLive && ctl.kernelState != KernelState.starting ? () => _restart(context) : null,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-stop'),
              icon: Icons.power_settings_new,
              tooltip: 'Shut down kernel',
              onPressed: kernelLive && !ctl.running ? () => unawaited(ctl.stopKernel()) : null,
            ),
            const ToolbarSeparator(),
            Flexible(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 180),
                child: Tooltip(
                  message: 'Python environment',
                  child: DropdownButton<String?>(
                    key: const ValueKey<String>('nb-environment'),
                    value: ctl.environment,
                    isDense: true,
                    isExpanded: true,
                    underline: const SizedBox.shrink(),
                    items: <DropdownMenuItem<String?>>[
                      const DropdownMenuItem<String?>(child: Text('Base Python', overflow: TextOverflow.ellipsis)),
                      for (final e in ctl.envs)
                        DropdownMenuItem<String?>(
                          value: e.name,
                          child: Text(e.name, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: ctl.running ? null : (String? v) => unawaited(ctl.setEnvironment(v)),
                  ),
                ),
              ),
            ),
            const SizedBox(width: HdsSpace.md),
            Flexible(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 180),
                child: Tooltip(
                  message: 'Warehouse for SQL cells and hds calls',
                  child: DropdownButton<String?>(
                    key: const ValueKey<String>('nb-warehouse'),
                    value: ctl.warehouses.contains(ctl.warehouse) ? ctl.warehouse : null,
                    isDense: true,
                    isExpanded: true,
                    underline: const SizedBox.shrink(),
                    items: <DropdownMenuItem<String?>>[
                      const DropdownMenuItem<String?>(child: Text('No warehouse', overflow: TextOverflow.ellipsis)),
                      for (final w in ctl.warehouses)
                        DropdownMenuItem<String?>(
                          value: w,
                          child: Text(w, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: ctl.setWarehouse,
                  ),
                ),
              ),
            ),
            const Spacer(),
            StatusBadge(key: const ValueKey<String>('nb-kernel-state'), label: kLabel, tone: kTone, dot: true),
            const SizedBox(width: HdsSpace.md),
            Text(
              ctl.saving
                  ? 'Saving…'
                  : ctl.dirty
                  ? 'Unsaved'
                  : 'Saved',
              key: const ValueKey<String>('nb-save-state'),
              style: TextStyle(color: ctl.saveError != null ? c.danger : c.textMuted, fontSize: HdsType.small),
            ),
          ],
        ),
        HdsToolbar(
          children: <Widget>[
            Text(
              'Add',
              style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
            ),
            const SizedBox(width: HdsSpace.xs),
            TextButton.icon(
              key: const ValueKey<String>('nb-add-code'),
              onPressed: () => ctl.addCell('code'),
              icon: const Icon(Icons.add, size: 16),
              label: const Text('Python'),
            ),
            TextButton.icon(
              key: const ValueKey<String>('nb-add-sql'),
              onPressed: () => ctl.addCell('sql'),
              icon: const Icon(Icons.add, size: 16),
              label: const Text('SQL'),
            ),
            TextButton.icon(
              key: const ValueKey<String>('nb-add-markdown'),
              onPressed: () => ctl.addCell('markdown'),
              icon: const Icon(Icons.add, size: 16),
              label: const Text('Text'),
            ),
            const ToolbarSeparator(),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-clear'),
              icon: Icons.clear_all,
              tooltip: 'Clear all outputs',
              onPressed: ctl.running ? null : ctl.clearOutputs,
            ),
            ToolbarIconButton(
              key: const ValueKey<String>('nb-params'),
              icon: Icons.data_object,
              tooltip: 'Parameters (hds.params())',
              onPressed: () => _params(context),
            ),
          ],
        ),
        if (ctl.busy != null || ctl.kernelState == KernelState.starting) const HdsActivityBar() else const SizedBox(height: 2),
        if (!ctl.trusted) _TrustBanner(controller: ctl),
        if (ctl.runOutputs.isNotEmpty)
          Container(
            key: const ValueKey<String>('nb-run-outputs'),
            padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.xs),
            color: c.panelAlt,
            child: Text(
              'hds.output: ${ctl.runOutputs.entries.map((MapEntry<String, Object?> e) => '${e.key}=${e.value}').join(', ')}',
              style: context.mono,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        Expanded(
          child: ListView.builder(
            key: const ValueKey<String>('nb-cells'),
            padding: const EdgeInsets.all(HdsSpace.lg),
            itemCount: ctl.cells.length,
            itemBuilder: (BuildContext context, int i) {
              final cell = ctl.cells[i];
              return _CellView(key: ValueKey<String>('nb-cell-${cell.id}'), controller: ctl, cell: cell, index: i);
            },
          ),
        ),
      ],
    );
  }

  Future<void> _restart(BuildContext context) async {
    final ok = await confirmAction(
      context,
      title: 'Restart the kernel?',
      message: 'Every variable and import is lost. Outputs stay in the notebook.',
      confirm: 'Restart',
    );
    if (ok) {
      await controller.restart();
    }
  }

  Future<void> _params(BuildContext context) => showDialog<void>(
    context: context,
    builder: (_) => _ParamsDialog(controller: controller),
  );
}

class _ParamsDialog extends StatefulWidget {
  const _ParamsDialog({required this.controller});

  final NotebookController controller;

  @override
  State<_ParamsDialog> createState() => _ParamsDialogState();
}

class _ParamsDialogState extends State<_ParamsDialog> {
  late final TextEditingController _text = TextEditingController(text: widget.controller.parametersJson);
  String? _error;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Notebook parameters'),
    content: SizedBox(
      width: 460,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          const Text('A JSON object that hds.params() returns. Pipelines will be able to pass their own values.'),
          const SizedBox(height: HdsSpace.md),
          TextField(
            key: const ValueKey<String>('nb-params-json'),
            controller: _text,
            maxLines: 8,
            style: context.mono,
            decoration: InputDecoration(errorText: _error, border: const OutlineInputBorder()),
          ),
        ],
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(
        key: const ValueKey<String>('nb-params-save'),
        onPressed: () {
          final e = widget.controller.setParameters(_text.text);
          if (e == null) {
            Navigator.pop(context);
          } else {
            setState(() => _error = e);
          }
        },
        child: const Text('Save'),
      ),
    ],
  );
}

class _TrustBanner extends StatelessWidget {
  const _TrustBanner({required this.controller});

  final NotebookController controller;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Container(
      key: const ValueKey<String>('nb-trust-banner'),
      color: c.warning.withValues(alpha: 0.12),
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg, vertical: HdsSpace.sm),
      child: Row(
        children: <Widget>[
          Icon(Icons.shield_outlined, color: c.warning, size: 18),
          const SizedBox(width: HdsSpace.md),
          const Expanded(
            child: Text(
              'This notebook was not made in this app, or was changed outside it. Its code cannot run until you have read it '
              'and trust it. Outputs are shown, but HTML and scripts in them never run.',
            ),
          ),
          const SizedBox(width: HdsSpace.md),
          FilledButton(
            key: const ValueKey<String>('nb-trust'),
            onPressed: controller.busy == null ? () => _trust(context) : null,
            child: const Text('Trust…'),
          ),
        ],
      ),
    );
  }

  Future<void> _trust(BuildContext context) async {
    final code = controller.cells.where((NbCell c) => c.runs).length;
    final wh = controller.warehouse;
    final env = controller.environment;
    // Where the code reads and writes by default, and what runs it, are part
    // of what is trusted.
    final uses = <String>[if (wh != null) 'the warehouse "$wh" by default', if (env != null) 'the Python environment "$env"'];
    final ok = await confirmAction(
      context,
      title: 'Trust this notebook?',
      message:
          'Its $code code and SQL cells will be able to run with your permissions: read and change files, use the warehouse, '
          'and open network connections.${uses.isEmpty ? '' : ' It uses ${uses.join(' and ')}.'} '
          'Trust it only if you have read the code and know where it came from.',
      confirm: 'Trust',
    );
    if (ok) {
      await controller.trust();
    }
  }
}

const Map<String, String> _typeLabels = <String, String>{'code': 'Python', 'sql': 'SQL', 'markdown': 'Text', 'raw': 'Raw'};

class _CellView extends StatefulWidget {
  const _CellView({super.key, required this.controller, required this.cell, required this.index});

  final NotebookController controller;
  final NbCell cell;
  final int index;

  @override
  State<_CellView> createState() => _CellViewState();
}

class _CellViewState extends State<_CellView> {
  late final TextEditingController _text = TextEditingController(text: widget.cell.source);
  final FocusNode _focus = FocusNode();
  final TextEditingController _input = TextEditingController();

  @override
  void didUpdateWidget(_CellView old) {
    super.didUpdateWidget(old);
    if (_text.text != widget.cell.source) {
      _text.text = widget.cell.source;
    }
  }

  @override
  void dispose() {
    _text.dispose();
    _focus.dispose();
    _input.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctl = widget.controller;
    final cell = widget.cell;
    final c = context.hds;
    final selected = ctl.selectedId == cell.id;
    final id = cell.id;
    final waiting = ctl.pendingInput?.cellId == id ? ctl.pendingInput : null;
    final count = cell.running
        ? '*'
        : cell.queued
        ? '…'
        : cell.executionCount?.toString() ?? ' ';
    final showEditor = cell.type != 'markdown' || selected || cell.source.isEmpty;
    final borderColor = cell.status == 'error'
        ? c.danger
        : selected
        ? c.accent
        : c.border;
    return Padding(
      padding: const EdgeInsets.only(bottom: HdsSpace.md),
      child: GestureDetector(
        behavior: HitTestBehavior.translucent,
        onTap: () => ctl.select(id),
        child: Container(
          decoration: BoxDecoration(
            color: c.panel,
            border: Border.all(color: borderColor, width: selected ? 1.5 : 1),
            borderRadius: BorderRadius.circular(HdsRadius.md),
          ),
          padding: const EdgeInsets.all(HdsSpace.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                children: <Widget>[
                  SizedBox(
                    width: 44,
                    child: Text(
                      cell.runs ? '[$count]' : '',
                      key: ValueKey<String>('nb-count-$id'),
                      style: context.mono.copyWith(color: c.textMuted),
                    ),
                  ),
                  if (cell.runs)
                    ToolbarIconButton(
                      key: ValueKey<String>('nb-run-$id'),
                      icon: Icons.play_arrow,
                      tooltip: 'Run (Ctrl+Enter)',
                      onPressed: ctl.trusted && !cell.running && !cell.queued ? () => unawaited(ctl.runCell(id)) : null,
                    ),
                  DropdownButton<String>(
                    key: ValueKey<String>('nb-type-$id'),
                    value: cell.type,
                    isDense: true,
                    underline: const SizedBox.shrink(),
                    style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                    items: <DropdownMenuItem<String>>[
                      for (final e in _typeLabels.entries) DropdownMenuItem<String>(value: e.key, child: Text(e.value)),
                    ],
                    onChanged: cell.running ? null : (String? v) => ctl.setCellType(id, v!),
                  ),
                  const Spacer(),
                  if (cell.elapsedMs != null)
                    Text(
                      '${cell.elapsedMs} ms',
                      key: ValueKey<String>('nb-elapsed-$id'),
                      style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
                    ),
                  ToolbarIconButton(
                    key: ValueKey<String>('nb-up-$id'),
                    icon: Icons.arrow_upward,
                    tooltip: 'Move up',
                    onPressed: widget.index > 0 ? () => ctl.moveCell(id, -1) : null,
                  ),
                  ToolbarIconButton(
                    key: ValueKey<String>('nb-down-$id'),
                    icon: Icons.arrow_downward,
                    tooltip: 'Move down',
                    onPressed: widget.index < ctl.cells.length - 1 ? () => ctl.moveCell(id, 1) : null,
                  ),
                  ToolbarIconButton(
                    key: ValueKey<String>('nb-delete-cell-$id'),
                    icon: Icons.delete_outline,
                    tooltip: 'Delete cell',
                    onPressed: cell.running ? null : () => ctl.deleteCell(id),
                  ),
                ],
              ),
              if (showEditor)
                CallbackShortcuts(
                  bindings: <ShortcutActivator, VoidCallback>{
                    const SingleActivator(LogicalKeyboardKey.enter, shift: true): () {
                      ctl.select(id);
                      unawaited(ctl.runSelectedAndAdvance());
                    },
                    const SingleActivator(LogicalKeyboardKey.enter, control: true): () => unawaited(ctl.runCell(id)),
                  },
                  child: TextField(
                    key: ValueKey<String>('nb-editor-$id'),
                    controller: _text,
                    focusNode: _focus,
                    minLines: 1,
                    maxLines: null,
                    style: cell.type == 'markdown' ? null : context.mono,
                    decoration: InputDecoration(
                      isDense: true,
                      filled: true,
                      fillColor: c.canvas,
                      border: InputBorder.none,
                      hintText: switch (cell.type) {
                        'sql' => 'SELECT … (runs in the notebook\'s warehouse)',
                        'markdown' => 'Notes in Markdown',
                        'raw' => 'Raw text (not run)',
                        _ => 'Python',
                      },
                    ),
                    onTap: () => ctl.select(id),
                    onChanged: (String v) => ctl.setSource(id, v),
                  ),
                )
              else
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm),
                  child: SimpleMarkdown(text: cell.source),
                ),
              if (cell.outputs.isNotEmpty)
                Padding(
                  key: ValueKey<String>('nb-output-$id'),
                  padding: const EdgeInsets.only(left: 44, top: HdsSpace.xs),
                  child: CellOutputs(outputs: cell.outputs),
                ),
              if (waiting != null)
                Padding(
                  padding: const EdgeInsets.only(left: 44, top: HdsSpace.sm),
                  child: Row(
                    children: <Widget>[
                      Text(waiting.prompt.isEmpty ? 'Input:' : waiting.prompt, style: context.mono),
                      const SizedBox(width: HdsSpace.sm),
                      Expanded(
                        child: TextField(
                          key: const ValueKey<String>('nb-input-field'),
                          controller: _input,
                          autofocus: true,
                          obscureText: waiting.password,
                          style: context.mono,
                          decoration: const InputDecoration(isDense: true, border: OutlineInputBorder()),
                          onSubmitted: (_) => _send(),
                        ),
                      ),
                      const SizedBox(width: HdsSpace.sm),
                      FilledButton(key: const ValueKey<String>('nb-input-send'), onPressed: _send, child: const Text('Send')),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  void _send() {
    final v = _input.text;
    _input.clear();
    unawaited(widget.controller.replyInput(v));
  }
}

/// How the kernel limits read under the Python status.
String limitsLabel(PythonStatusDto py) {
  final parts = <String>[
    if (py.memoryLimitMb != null) 'memory ${py.memoryLimitMb} MiB',
    if (py.cpuLimitSecs != null) 'processor time ${py.cpuLimitSecs} s',
  ];
  if (parts.isEmpty) {
    return 'Kernels have no memory or processor time limit';
  }
  return 'Kernel limits: ${parts.join(' · ')}${py.limitsEnforced ? '' : ' (not enforced on this operating system)'}';
}

/// Whether kernels may reach the network, and why not (D14, ADR-0047).
String networkLabel(PythonStatusDto py) {
  if (!py.networkBlocked) {
    return 'Network: kernels may reach the network';
  }
  final why = py.networkBlockSetting ? '' : ' (offline mode)';
  if (!py.networkBlockAvailable) {
    return 'Network: must be blocked$why, which this operating system cannot enforce yet, so kernels will not start';
  }
  return 'Network: blocked for kernels and the programs they start$why';
}

class _LimitsDialog extends StatefulWidget {
  const _LimitsDialog({required this.python});

  final PythonStatusDto python;

  @override
  State<_LimitsDialog> createState() => _LimitsDialogState();
}

class _LimitsDialogState extends State<_LimitsDialog> {
  late final TextEditingController _memory = TextEditingController(text: widget.python.memoryLimitMb?.toString() ?? '');
  late final TextEditingController _cpu = TextEditingController(text: widget.python.cpuLimitSecs?.toString() ?? '');

  @override
  void dispose() {
    _memory.dispose();
    _cpu.dispose();
    super.dispose();
  }

  void _save() => Navigator.pop(context, <String>[_memory.text, _cpu.text]);

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Kernel limits'),
    content: SizedBox(
      width: 460,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Text(
            'The operating system holds a kernel to these limits: memory beyond the limit cannot be allocated, and a kernel '
            'that has used up its processor time is stopped. They apply to notebooks and to Notebook and Python script '
            'activities, for kernels started from now on. Leave a field empty for no limit.'
            '${widget.python.limitsEnforced ? '' : ' This operating system does not enforce them yet.'}',
            style: TextStyle(color: context.hds.textMuted),
          ),
          const SizedBox(height: HdsSpace.lg),
          TextField(
            key: const ValueKey<String>('nb-limit-memory'),
            controller: _memory,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Memory (MiB)', hintText: 'At least 512'),
            onSubmitted: (_) => _save(),
          ),
          const SizedBox(height: HdsSpace.md),
          TextField(
            key: const ValueKey<String>('nb-limit-cpu'),
            controller: _cpu,
            decoration: const InputDecoration(labelText: 'Processor time (seconds)', hintText: 'At least 10'),
            onSubmitted: (_) => _save(),
          ),
        ],
      ),
    ),
    actions: <Widget>[
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(key: const ValueKey<String>('nb-limit-save'), onPressed: _save, child: const Text('Save')),
    ],
  );
}
