import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/platform/safe_image.dart';

/// A valid PNG of [w] × [h] one-bit pixels, all zero: a few kilobytes on
/// disk that would take w × h × 4 bytes once decoded.
Uint8List compressedPng(int w, int h) {
  Uint8List chunk(String type, List<int> data) {
    final body = <int>[...type.codeUnits, ...data];
    final len = ByteData(4)..setUint32(0, data.length);
    final crc = ByteData(4)..setUint32(0, _crc32(body));
    return Uint8List.fromList(<int>[...len.buffer.asUint8List(), ...body, ...crc.buffer.asUint8List()]);
  }

  final ihdr = ByteData(13)
    ..setUint32(0, w)
    ..setUint32(4, h)
    ..setUint8(8, 1);
  final row = Uint8List(1 + (w + 7) ~/ 8);
  final raw = BytesBuilder(copy: false);
  for (var y = 0; y < h; y++) {
    raw.add(row);
  }
  return (BytesBuilder()
        ..add(<int>[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
        ..add(chunk('IHDR', ihdr.buffer.asUint8List()))
        ..add(chunk('IDAT', ZLibCodec().encode(raw.takeBytes())))
        ..add(chunk('IEND', const <int>[])))
      .toBytes();
}

int _crc32(List<int> bytes) {
  var c = 0xFFFFFFFF;
  for (final b in bytes) {
    c ^= b;
    for (var k = 0; k < 8; k++) {
      c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
    }
  }
  return c ^ 0xFFFFFFFF;
}

void main() {
  test('an image declaring enormous dimensions is refused before it is decoded', () async {
    final problem = await imageProblem(compressedPng(10000, 6000));
    expect(problem, contains('10000 × 6000 pixels'));
    expect(await imageProblem(compressedPng(200, 100)), isNull);
  });

  test('an oversized file is refused without reading its header', () async {
    final problem = await imageProblem(Uint8List(maxImageBytes + 1));
    expect(problem, contains('larger than'));
  });

  // F52: a file named like an image that is a pipe (or a link to a device)
  // from a shared project is refused instead of read without end.
  testWidgets('an image file that is a pipe is refused without blocking', (WidgetTester tester) async {
    if (Platform.isWindows) {
      return;
    }
    final dir = (await tester.runAsync(() => Directory.systemTemp.createTemp('safe_image')))!;
    final fifo = '${dir.path}/logo.png';
    await tester.runAsync(() => Process.run('mkfifo', <String>[fifo]));
    addTearDown(() async {
      await releaseFifo(fifo);
      await dir.delete(recursive: true);
    });
    final problem = await shownProblem(tester, SafeImage.file(fifo));
    expect(problem, contains('not a regular file'));
  });

  test('only regular files are read, and never more than the limit', () async {
    if (Platform.isWindows) {
      return;
    }
    final dir = await Directory.systemTemp.createTemp('safe_image');
    addTearDown(() => dir.delete(recursive: true));
    final zero = Link('${dir.path}/zero.png');
    await zero.create('/dev/zero');
    final viaLink = await readImageFile(zero.path).timeout(const Duration(seconds: 5));
    expect(viaLink.problem, contains('not a regular file'));
    expect(viaLink.bytes, isNull);
    expect((await readImageFile('/dev/zero')).problem, contains('not a regular file'));
    expect((await readImageFile(dir.path)).problem, contains('not a regular file'));
    expect((await readImageFile('${dir.path}/missing.png')).problem, contains('not found'));

    final png = File('${dir.path}/logo.png');
    await png.writeAsBytes(compressedPng(20, 10));
    final ok = await readImageFile(png.path);
    expect(ok.problem, isNull);
    expect(ok.bytes, await png.readAsBytes());
    // A link to a regular file is followed.
    final link = Link('${dir.path}/logo-link.png');
    await link.create(png.path);
    expect((await readImageFile(link.path)).bytes, ok.bytes);
    expect((await readImageFile(png.path, maxBytes: 16)).problem, contains('larger than'));
  });

  test('bytes that are not an image are reported, not thrown', () async {
    final problem = await imageProblem(Uint8List.fromList('not an image'.codeUnits));
    expect(problem, isNotNull);
  });
}

/// Pumps [widget] and waits, with real time, until it shows a problem or
/// [limit] passes; returns the problem text or null.
Future<String?> shownProblem(WidgetTester tester, Widget widget, {Duration limit = const Duration(seconds: 3)}) async {
  await tester.pumpWidget(Directionality(textDirection: TextDirection.ltr, child: widget));
  final end = DateTime.now().add(limit);
  while (DateTime.now().isBefore(end)) {
    await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
    await tester.pump();
    final found = find.byKey(const Key('safeImage.problem'));
    if (found.evaluate().isNotEmpty) {
      return (tester.widget(found) as Text).data;
    }
  }
  return null;
}

/// Opens and closes [fifo] read-write (which never blocks), so a reader
/// blocked on it returns.
Future<void> releaseFifo(String fifo) async {
  await Process.run('sh', <String>['-c', r'exec 3<>"$0"; exec 3>&-', fifo]);
}
