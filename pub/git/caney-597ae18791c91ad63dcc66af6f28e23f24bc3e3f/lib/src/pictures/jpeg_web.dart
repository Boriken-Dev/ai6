import 'dart:async';
import 'dart:js_interop';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

/// A browser's canvas writes JPEG.
const writesJpeg = true;

/// The opaque pixels [rgba] as a JPEG of [quality] (0 to 1), or null where the canvas does not give one.
Future<Uint8List?> writeJpeg(
  Uint8List rgba,
  int width,
  int height,
  double quality,
) async {
  final canvas = web.document.createElement('canvas') as web.HTMLCanvasElement
    ..width = width
    ..height = height;
  try {
    final context = canvas.getContext('2d') as web.CanvasRenderingContext2D?;
    if (context == null) return null;
    final image = context.createImageData(width.toJS, height)
      ..data.toDart.setAll(0, rgba);
    context.putImageData(image, 0, 0);
    final written = Completer<web.Blob?>();
    canvas.toBlob(
      ((web.Blob? blob) => written.complete(blob)).toJS,
      'image/jpeg',
      quality.toJS,
    );
    final blob = await written.future;
    // A browser that cannot write the type asked for writes a PNG.
    if (blob == null || blob.type != 'image/jpeg') return null;
    return (await blob.arrayBuffer().toDart).toDart.asUint8List();
  } on Object {
    return null;
  } finally {
    // Its pixels go now, not when it is collected.
    canvas
      ..width = 0
      ..height = 0;
  }
}
