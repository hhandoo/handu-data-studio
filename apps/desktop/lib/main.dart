import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import 'src/app/app.dart';
import 'src/engine/engine.dart';
import 'src/rust/frb_generated.dart';
import 'src/shell/window_frame.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  HdsFonts.registerLicenses();
  await RustLib.init();

  // Desktop: the engine resolves platform data directories itself.
  // Mobile: use the app's private support directory (sandboxed, preserved
  // across updates). HDS_DATA_DIR still overrides for portable installs.
  String? dataDir;
  if (Platform.isAndroid || Platform.isIOS) {
    dataDir = (await getApplicationSupportDirectory()).path;
  }
  // The app draws its own title bar and window buttons (ADR-0033).
  final window = await NativeWindowFrame.start();
  runApp(HanduDataStudio(engine: const BridgeEngine(), dataDirOverride: dataDir, window: window));
}
