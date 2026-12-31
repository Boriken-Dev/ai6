import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:caney/pictures.dart' show PictureRow;

/// What a picture of the conversation costs in memory when it is drawn as a thumbnail: decoded at
/// the size it is drawn, not at the size it was taken.
Future<Uint8List> _picture(int width, int height) async {
  final recorder = ui.PictureRecorder();
  ui.Canvas(recorder).drawRect(
    ui.Rect.fromLTWH(0, 0, width.toDouble(), height.toDouble()),
    ui.Paint()..color = const ui.Color(0xff336699),
  );
  final image = await recorder.endRecording().toImage(width, height);
  final data = await image.toByteData(format: ui.ImageByteFormat.png);
  image.dispose();
  return data!.buffer.asUint8List();
}

void main() {
  for (final (name, width, height) in [
    ('a wide picture', 4000, 3000),
    ('a tall picture', 3000, 4000),
  ]) {
    testWidgets('$name is kept decoded at the size of its thumbnail', (
      tester,
    ) async {
      tester.view
        ..physicalSize = const Size(800, 600)
        ..devicePixelRatio = 2;
      addTearDown(tester.view.reset);
      imageCache.clear();
      final bytes = await tester.runAsync(() => _picture(width, height));
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: PictureRow(
                pictures: [(name: name, bytes: bytes!)],
                size: 64,
              ),
            ),
          ),
        ),
      );
      final watch = Stopwatch()..start();
      await tester.runAsync(() async {
        await Future<void>.delayed(const Duration(milliseconds: 600));
      });
      await tester.pump();
      watch.stop();
      // ignore: avoid_print
      print(
        '$name: ${imageCache.currentSizeBytes} bytes decoded, '
        '${watch.elapsedMilliseconds} ms',
      );
      // The picture itself is width x height x 4 bytes; the thumbnail is 64 logical pixels, 128
      // at this density, on its shorter side.
      final full = width * height * 4;
      final drawn = 128 * (width > height ? 171 : 128) * 4;
      expect(
        imageCache.currentSizeBytes,
        lessThanOrEqualTo(drawn * 2),
        reason: 'not the $full bytes of the whole picture',
      );
    });
  }
}
