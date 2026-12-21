import 'dart:io';

import 'package:flutter/services.dart';

/// Loads the bundled Inter and JetBrains Mono fonts, and the Material icon
/// font from the Flutter SDK, so golden images show real text and icons
/// instead of the test font's boxes.
///
/// [fontsDir] is the design system's `fonts` folder, relative to the
/// directory the tests run in.
Future<void> loadGoldenFonts(String fontsDir) async {
  Future<ByteData> read(String path) async => ByteData.sublistView(await File(path).readAsBytes());

  Future<void> family(List<String> names, List<String> files) async {
    for (final name in names) {
      final loader = FontLoader(name);
      for (final f in files) {
        loader.addFont(read('$fontsDir/$f.ttf'));
      }
      await loader.load();
    }
  }

  await family(
    <String>['Inter', 'packages/design_system/Inter'],
    <String>['Inter-Regular', 'Inter-Medium', 'Inter-SemiBold', 'Inter-Bold'],
  );
  await family(
    <String>['JetBrains Mono', 'packages/design_system/JetBrains Mono'],
    <String>['JetBrainsMono-Regular', 'JetBrainsMono-Medium', 'JetBrainsMono-Bold'],
  );

  // flutter_tester lives in <sdk>/bin/cache/artifacts/engine/<platform>/.
  final artifacts = File(Platform.resolvedExecutable).parent.parent.parent.path;
  final icons = File('$artifacts/material_fonts/MaterialIcons-Regular.otf');
  if (!icons.existsSync()) {
    throw StateError('Material icon font not found at ${icons.path}');
  }
  await (FontLoader('MaterialIcons')..addFont(read(icons.path))).load();
}
