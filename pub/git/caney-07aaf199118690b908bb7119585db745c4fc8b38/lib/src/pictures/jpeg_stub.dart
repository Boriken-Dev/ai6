import 'dart:typed_data';

/// Whether this platform writes JPEG: `dart:ui` writes PNG alone.
const writesJpeg = false;

Future<Uint8List?> writeJpeg(
  Uint8List rgba,
  int width,
  int height,
  double quality,
) async => null;
