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

/// The bytes of the image file at [path], or why it is not read. Only a
/// regular file is opened (a link is followed to what it names): a pipe or a
/// device such as `/dev/zero`, for example a link committed to a shared
/// project, reports no size and would be read without end. At most
/// [maxBytes] + 1 bytes are ever read, whatever size the file claims.
Future<({Uint8List? bytes, String? problem})> readImageFile(String path, {int maxBytes = maxImageBytes}) async {
  String tooLarge() => 'The image is larger than ${maxBytes ~/ (1024 * 1024)} MB, so it is not shown.';
  try {
    final type = await FileSystemEntity.type(path);
    if (type != FileSystemEntityType.file) {
      // A device is reported as "not found" too; its size can still be read
      // without opening it, which tells the two apart.
      var missing = type == FileSystemEntityType.notFound;
      if (missing) {
        try {
          await File(path).length();
          missing = false;
        } on FileSystemException {
          // Not there at all.
        }
      }
      return (
        bytes: null,
        problem: missing ? 'This image could not be read: the file was not found.' : 'This is not a regular file, so it is not shown.',
      );
    }
    final file = await File(path).open();
    try {
      // Checked again on the opened file, which is what is read.
      if (await file.length() > maxBytes) {
        return (bytes: null, problem: tooLarge());
      }
      final out = BytesBuilder(copy: false);
      while (out.length <= maxBytes) {
        final chunk = await file.read(1024 * 1024);
        if (chunk.isEmpty) {
          break;
        }
        out.add(chunk);
      }
      if (out.length > maxBytes) {
        return (bytes: null, problem: tooLarge());
      }
      return (bytes: out.takeBytes(), problem: null);
    } finally {
      await file.close();
    }
  } on FileSystemException catch (e) {
    return (bytes: null, problem: 'This image could not be read: ${e.osError?.message ?? e.message}');
  }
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
    if (bytes == null) {
      final read = await readImageFile(widget.path!);
      bytes = read.bytes;
      problem = read.problem;
    }
    if (problem == null && bytes != null) {
      problem = await imageProblem(bytes);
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
      return const HdsSpinner(size: 24, strokeWidth: 2);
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
