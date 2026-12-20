import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/platform/safe_image.dart';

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

  test('bytes that are not an image are reported, not thrown', () async {
    final problem = await imageProblem(Uint8List.fromList('not an image'.codeUnits));
    expect(problem, isNotNull);
  });
}
