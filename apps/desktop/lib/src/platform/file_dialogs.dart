import 'package:file_selector/file_selector.dart' as fs;

/// Native file dialogs. Widgets reach them through `AppScope` so tests can
/// substitute a fake; the default implementation uses `file_selector`.
class FileDialogs {
  const FileDialogs();

  /// Ask where to save a file. Returns null when the user cancels.
  /// The dialog does not write anything; callers decide what to do with an
  /// existing file (see `confirmReplace` in the explorer export flow).
  Future<String?> saveLocation({required String suggestedName, required String label, required List<String> extensions}) async {
    final loc = await fs.getSaveLocation(
      suggestedName: suggestedName,
      confirmButtonText: 'Export',
      acceptedTypeGroups: <fs.XTypeGroup>[fs.XTypeGroup(label: label, extensions: extensions)],
    );
    return loc?.path;
  }

  /// Ask for an existing file. An empty [extensions] list accepts any file.
  /// Returns null when the user cancels.
  Future<String?> openLocation({required String label, List<String> extensions = const <String>[]}) async {
    final file = await fs.openFile(
      acceptedTypeGroups: <fs.XTypeGroup>[fs.XTypeGroup(label: label, extensions: extensions.isEmpty ? null : extensions)],
    );
    return file?.path;
  }

  /// Ask for a folder. Returns null when the user cancels.
  Future<String?> folder({required String confirm}) => fs.getDirectoryPath(confirmButtonText: confirm);
}
