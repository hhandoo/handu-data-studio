import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

/// Largest image file the app reads into memory.
const int maxImageBytes = 64 * 1024 * 1024;

/// Largest image the app decodes, in pixels (width × height). A small file
/// can declare enormous dimensions and exhaust memory when decoded, so the
/// size is read from the header first (HDS-090).
const int maxImagePixels = 50 * 1000 * 1000;

/// Why [bytes] will not be shown, or null when they are safe to decode. Only
/// the header is read.
Future<String?> imageProblem(Uint8List bytes) async {
  if (bytes.length > maxImageBytes) {
    return 'The image is larger than ${maxImageBytes ~/ (1024 * 1024)} MB, so it is not shown.';
  }
  final ui.ImmutableBuffer buffer;
  try {
    buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
  } catch (e) {
    return 'This image could not be read: $e';
  }
  try {
    final descriptor = await ui.ImageDescriptor.encoded(buffer);
    try {
      if (descriptor.width <= 0 || descriptor.height <= 0) {
        return 'This image has no size, so it is not shown.';
      }
      if (descriptor.width * descriptor.height > maxImagePixels) {
        return 'The image is ${descriptor.width} × ${descriptor.height} pixels, more than the viewer decodes, so it is not shown.';
      }
    } finally {
      descriptor.dispose();
    }
  } catch (e) {
    return 'This image could not be decoded: $e';
  } finally {
    buffer.dispose();
  }
  return null;
}

/// An image from a file or from bytes, decoded only after [imageProblem]
/// found nothing wrong with it.
class SafeImage extends StatefulWidget {
  const SafeImage.file(String this.path, {super.key, this.fit}) : bytes = null;
  const SafeImage.memory(Uint8List this.bytes, {super.key, this.fit}) : path = null;

  final String? path;
  final Uint8List? bytes;
  final BoxFit? fit;

  @override
  State<SafeImage> createState() => _SafeImageState();
}

class _SafeImageState extends State<SafeImage> {
  Uint8List? _bytes;
  String? _problem;

  @override
  void initState() {
    super.initState();
    _check();
  }

  @override
  void didUpdateWidget(SafeImage old) {
    super.didUpdateWidget(old);
    if (old.path != widget.path || !identical(old.bytes, widget.bytes)) {
      _bytes = null;
      _problem = null;
      _check();
    }
  }

  Future<void> _check() async {
    Uint8List? bytes = widget.bytes;
    String? problem;
    try {
      if (bytes == null) {
        final file = File(widget.path!);
        if (await file.length() > maxImageBytes) {
          problem = 'The image is larger than ${maxImageBytes ~/ (1024 * 1024)} MB, so it is not shown.';
        } else {
          bytes = await file.readAsBytes();
        }
      }
      if (problem == null && bytes != null) {
        problem = await imageProblem(bytes);
      }
    } on FileSystemException catch (e) {
      problem = 'This image could not be read: ${e.osError?.message ?? e.message}';
    }
    if (!mounted) {
      return;
    }
    setState(() {
      _problem = problem;
      _bytes = problem == null ? bytes : null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final problem = _problem;
    if (problem != null) {
      return Text(
        problem,
        key: const Key('safeImage.problem'),
        style: TextStyle(color: context.hds.danger),
      );
    }
    final bytes = _bytes;
    if (bytes == null) {
      return const SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2));
    }
    return Image.memory(
      bytes,
      fit: widget.fit,
      filterQuality: FilterQuality.medium,
      gaplessPlayback: true,
      errorBuilder: (BuildContext context, Object e, StackTrace? _) =>
          Text('This image could not be decoded: $e', style: TextStyle(color: context.hds.danger)),
    );
  }
}
