import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_controller.dart';
import '../app/scope.dart';
import '../connections/database_location_dialog.dart';
import 'recipe_doc.dart';

/// The files a recipe can read.
const List<String> prepFileExtensions = <String>[
  'csv',
  'tsv',
  'txt',
  'parquet',
  'json',
  'jsonl',
  'ndjson',
  'xlsx',
  'xlsm',
  'xlsb',
  'xls',
  'ods',
];

/// Asks for a data file, and for the sheet of a workbook with several, and
/// returns its source entry (JSON), or null when the user cancelled.
Future<String?> chooseFileSource(BuildContext context) async {
  final scope = AppScope.of(context);
  final path = await scope.dialogs.openLocation(label: 'Data file', extensions: prepFileExtensions);
  if (path == null || !context.mounted) {
    return null;
  }
  try {
    final sheets = await scope.engine.recipeSourceSheets(path);
    if (!context.mounted) {
      return null;
    }
    var sheet = sheets.firstOrNull;
    if (sheets.length > 1) {
      sheet = await showDialog<String>(
        context: context,
        builder: (BuildContext ctx) => _SheetDialog(file: path.split(RegExp(r'[\\/]')).last, sheets: sheets),
      );
      if (sheet == null || !context.mounted) {
        return null;
      }
    }
    return await scope.engine.newRecipeSource(path, sheet: sheet);
  } catch (e) {
    scope.app.notify(describeError(e), isError: true);
    return null;
  }
}

/// Asks for a table or view of a connected database and returns its source
/// entry (JSON), or null when the user cancelled.
Future<String?> chooseTableSource(BuildContext context) async {
  final scope = AppScope.of(context);
  final target = await showDialog<DatabaseLocation>(
    context: context,
    builder: (BuildContext ctx) => DatabaseLocationDialog(
      connections: scope.connections,
      engine: scope.engine,
      title: 'Read a database table',
      confirm: 'Choose',
      writable: false,
      askSchema: true,
      askTable: true,
    ),
  );
  final table = target?.table;
  if (target == null || table == null || !context.mounted) {
    return null;
  }
  try {
    return await scope.engine.newRecipeTableSource(target.connectionId, target.database, target.schema, table);
  } catch (e) {
    scope.app.notify(describeError(e), isError: true);
    return null;
  }
}

/// Where [source]'s rows come from, naming connections by their profile.
String describeSource(BuildContext context, Map<String, Object?> source) {
  final connections = AppScope.of(context).connections;
  return sourceOrigin(source, connectionName: (String id) => connections.profile(id)?.name);
}

/// The icon of a source: a table or a file.
IconData sourceIcon(Map<String, Object?> source) => isTableSource(source) ? Icons.table_chart_outlined : Icons.description_outlined;

class _SheetDialog extends StatelessWidget {
  const _SheetDialog({required this.file, required this.sheets});

  final String file;
  final List<String> sheets;

  @override
  Widget build(BuildContext context) {
    return SimpleDialog(
      title: Text('Which sheet of $file?'),
      children: <Widget>[
        for (final s in sheets)
          SimpleDialogOption(
            key: ValueKey<String>('sheet-$s'),
            onPressed: () => Navigator.pop(context, s),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: HdsSpace.xs),
              child: Text(s),
            ),
          ),
      ],
    );
  }
}
