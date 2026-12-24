import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../engine/engine.dart';
import 'explorer_tabs.dart' show ExportCancelled;

/// Performs one export attempt. With `overwrite: false` the engine writes
/// nothing when the destination exists and reports `alreadyExists`. With
/// `neutraliseFormulas`, CSV text cells that start like a spreadsheet formula
/// get a leading `'`.
typedef ExportAttempt = Future<ExportResultDto> Function(
  String dest,
  ExportFormatDto format, {
  required bool overwrite,
  required bool neutraliseFormulas,
});

/// Label of the export option that protects CSV files from formulas.
const String neutraliseFormulasLabel = 'Mark text that starts like a formula (CSV)';

/// Explains [neutraliseFormulasLabel].
const String neutraliseFormulasHint =
    'Puts \' before CSV text that starts with = + - @, a tab or a carriage return, so Excel or LibreOffice show it as text '
    'instead of running it as a formula. Numbers are not changed. Turn it off only for files read by programs.';

/// Turn the CSV formula protection on or off for every export (remembered).
void setNeutraliseCsvFormulas(AppController app, bool on) {
  unawaited(app.updateLayout(app.layout.copyWith(neutraliseCsvFormulas: on)));
}

extension ExportFormatLabels on ExportFormatDto {
  String get label => switch (this) {
    ExportFormatDto.csv => 'CSV',
    ExportFormatDto.parquet => 'Parquet',
    ExportFormatDto.jsonLines => 'JSON Lines',
  };

  String get extension => switch (this) {
    ExportFormatDto.csv => 'csv',
    ExportFormatDto.parquet => 'parquet',
    ExportFormatDto.jsonLines => 'jsonl',
  };
}

/// Ask for a destination, export, and ask before replacing an existing file.
/// Existing files are never replaced without an explicit "Replace".
Future<void> runExport(
  BuildContext context, {
  required String baseName,
  required ExportFormatDto format,
  required ExportAttempt attempt,
}) async {
  final scope = AppScope.of(context);
  final picked = await scope.dialogs.saveLocation(
    suggestedName: '$baseName.${format.extension}',
    label: format.label,
    extensions: <String>[format.extension],
  );
  if (picked == null) {
    return;
  }
  final dest = _withExtension(picked, format.extension);
  final neutralise = scope.app.layout.neutraliseCsvFormulas;
  try {
    var result = await attempt(dest, format, overwrite: false, neutraliseFormulas: neutralise);
    if (result.alreadyExists) {
      if (!context.mounted) {
        return;
      }
      final replace = await confirmReplace(context, dest);
      if (!replace) {
        scope.app.notify('Export cancelled. $dest was left unchanged.');
        return;
      }
      result = await attempt(dest, format, overwrite: true, neutraliseFormulas: neutralise);
    }
    if (result.written) {
      scope.app.notify('Exported ${result.rows} rows to ${result.path}');
    }
  } on ExportCancelled {
    scope.app.notify('Export cancelled. Nothing was written to $dest.');
  } catch (e) {
    scope.app.notify('Export failed: ${describeError(e)}', isError: true);
  }
}

String _withExtension(String path, String ext) {
  final name = path.split(RegExp(r'[\\/]')).last;
  return name.contains('.') ? path : '$path.$ext';
}

/// Explicit confirmation before an existing file is replaced.
Future<bool> confirmReplace(BuildContext context, String path) async {
  final ok = await showDialog<bool>(
    context: context,
    builder: (BuildContext ctx) => AlertDialog(
      title: const Text('Replace existing file?'),
      content: SizedBox(
        width: 440,
        child: Text('"$path" already exists. Replacing it overwrites its current contents and cannot be undone.'),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
        FilledButton(
          style: FilledButton.styleFrom(backgroundColor: ctx.hds.danger),
          onPressed: () => Navigator.pop(ctx, true),
          child: const Text('Replace'),
        ),
      ],
    ),
  );
  return ok ?? false;
}

/// Toolbar button listing the formats an export supports.
class ExportMenuButton extends StatelessWidget {
  const ExportMenuButton({
    super.key,
    required this.formats,
    required this.onSelected,
    this.enabled = true,
    this.busy = false,
    this.onCancel,
    this.tooltip,
  });

  final List<ExportFormatDto> formats;
  final ValueChanged<ExportFormatDto> onSelected;
  final bool enabled;
  final bool busy;

  /// Shown as a Cancel button while [busy].
  final VoidCallback? onCancel;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    if (busy) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: HdsSpace.sm),
            child: HdsSpinner(size: 14, strokeWidth: 2, semanticsLabel: null),
          ),
          if (onCancel != null)
            ToolbarIconButton(icon: Icons.stop_circle_outlined, tooltip: 'Cancel export', color: context.hds.danger, onPressed: onCancel),
        ],
      );
    }
    final app = AppScope.of(context).app;
    return MenuAnchor(
      menuChildren: <Widget>[
        for (final f in formats) MenuItemButton(onPressed: () => onSelected(f), child: Text('Export as ${f.label}…')),
        if (formats.contains(ExportFormatDto.csv)) ...<Widget>[
          const Divider(height: 1),
          Tooltip(
            message: neutraliseFormulasHint,
            child: CheckboxMenuButton(
              key: const Key('export.neutraliseFormulas'),
              value: app.layout.neutraliseCsvFormulas,
              onChanged: (bool? v) => setNeutraliseCsvFormulas(app, v ?? true),
              child: const Text(neutraliseFormulasLabel),
            ),
          ),
        ],
      ],
      builder: (BuildContext context, MenuController m, _) => ToolbarIconButton(
        icon: Icons.file_download_outlined,
        tooltip: tooltip ?? 'Export',
        onPressed: enabled && formats.isNotEmpty ? () => m.isOpen ? m.close() : m.open() : null,
      ),
    );
  }
}
