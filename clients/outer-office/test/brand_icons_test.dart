// The committed icons against the SVG masters they are made from. After a change to a
// master or to the recipe: `flutter test tool/brand_icons.dart`.
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/theme/oo_decor.dart';
import 'package:outer_office/theme/oo_theme.dart';

import '../tool/brand_icons.dart';

/// A picture's side and its pixels, premultiplied RGBA.
typedef Frame = ({int side, Uint8List rgba});

Future<Frame> _decode(Uint8List png) async {
  final codec = await ui.instantiateImageCodec(png);
  final image = (await codec.getNextFrame()).image;
  expect(image.width, image.height);
  final data = await image.toByteData();
  return (side: image.width, rgba: data!.buffer.asUint8List());
}

/// The pictures in a `.png` or an `.ico`.
Future<List<Frame>> _frames(String path, Uint8List bytes) async {
  if (!path.endsWith('.ico')) return [await _decode(bytes)];
  final data = ByteData.sublistView(bytes);
  final frames = <Frame>[];
  for (var i = 0; i < data.getUint16(4, Endian.little); i++) {
    final entry = 6 + 16 * i;
    final side = bytes[entry] == 0 ? 256 : bytes[entry];
    final length = data.getUint32(entry + 8, Endian.little);
    final offset = data.getUint32(entry + 12, Endian.little);
    final held = Uint8List.sublistView(bytes, offset, offset + length);
    if (held[0] == 0x89) {
      frames.add(await _decode(held));
      continue;
    }
    final rgba = Uint8List(side * side * 4);
    for (var y = 0; y < side; y++) {
      for (var x = 0; x < side; x++) {
        final from = 40 + ((side - 1 - y) * side + x) * 4;
        final to = (y * side + x) * 4;
        final alpha = held[from + 3];
        for (var c = 0; c < 3; c++) {
          rgba[to + c] = (held[from + 2 - c] * alpha / 255).round();
        }
        rgba[to + 3] = alpha;
      }
    }
    frames.add((side: side, rgba: rgba));
  }
  return frames;
}

/// The share of pixels that differ by more than an edge's antialiasing does.
double _differing(Uint8List one, Uint8List other) {
  var differing = 0;
  for (var i = 0; i < one.length; i += 4) {
    for (var c = 0; c < 4; c++) {
      if ((one[i + c] - other[i + c]).abs() > 24) {
        differing++;
        break;
      }
    }
  }
  return differing / (one.length / 4);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('every committed icon is what its master draws', () async {
    final stale = <String>[];
    for (final export in exports()) {
      final file = File(export.path);
      if (!file.existsSync()) {
        stale.add('${export.path}: missing');
        continue;
      }
      final drawn = await export.bytes();
      if (export is TextFile) {
        if (file.readAsStringSync() != utf8.decode(drawn)) {
          stale.add('${export.path}: differs');
        }
        continue;
      }
      final mine = await _frames(export.path, file.readAsBytesSync());
      final fresh = await _frames(export.path, drawn);
      if (mine.map((f) => f.side).join(',') !=
          fresh.map((f) => f.side).join(',')) {
        stale.add('${export.path}: sizes ${mine.map((f) => f.side).toList()}');
        continue;
      }
      for (var i = 0; i < mine.length; i++) {
        final share = _differing(mine[i].rgba, fresh[i].rgba);
        if (share > 0.01) {
          stale.add(
            '${export.path} at ${mine[i].side}: '
            '${(share * 100).toStringAsFixed(1)}% of pixels differ',
          );
        }
      }
    }
    expect(stale, isEmpty, reason: 'run `flutter test tool/brand_icons.dart`');
  });

  // What a comparison with a fresh drawing cannot see: a renderer that draws the master
  // wrong draws both the same way.
  test('the mark has its two O letters, slanted', () async {
    final frame = await _decode(
      File('assets/brand/outer-office-mark.png').readAsBytesSync(),
    );
    int alpha(int x, int y) =>
        frame.rgba[((y * frame.side ~/ 1024) * frame.side +
                    x * frame.side ~/ 1024) *
                4 +
            3];
    // In the master's 1024: each letter's middle is clear, and its top, which the slant
    // moves 20 to the right, is inked. Between the letters is clear.
    for (final middle in [403, 621]) {
      expect(alpha(middle, 512), 0, reason: 'inside the O at $middle');
      expect(
        alpha(middle + 20, 408),
        greaterThan(200),
        reason: 'top of $middle',
      );
      expect(
        alpha(middle - 20, 616),
        greaterThan(200),
        reason: 'foot of $middle',
      );
    }
    expect(alpha(512, 420), 0, reason: 'between the letters');
  });

  test('the Windows icon holds every size', () async {
    const path = 'windows/runner/resources/app_icon.ico';
    final frames = await _frames(path, File(path).readAsBytesSync());
    expect(frames.map((f) => f.side), icoSizes);
  });

  test('a maskable icon keeps its mark inside the middle 80%', () async {
    for (final size in [192, 512]) {
      final frame = await _decode(
        File('web/icons/Icon-maskable-$size.png').readAsBytesSync(),
      );
      final back = [
        (tile.r * 255).round(),
        (tile.g * 255).round(),
        (tile.b * 255).round(),
        255,
      ];
      var outside = 0;
      var inside = 0;
      for (var y = 0; y < size; y++) {
        for (var x = 0; x < size; x++) {
          final at = (y * size + x) * 4;
          final marked = [
            for (var c = 0; c < 4; c++) (frame.rgba[at + c] - back[c]).abs(),
          ].any((d) => d > 3);
          if (!marked) continue;
          final from = Point(x + 0.5, y + 0.5);
          if (from.distanceTo(Point(size / 2, size / 2)) > size * 0.4) {
            outside++;
          } else {
            inside++;
          }
        }
      }
      expect(outside, 0, reason: '$size: pixels a mask may cut away');
      expect(inside, greaterThan(size * size ~/ 10), reason: '$size: no mark');
    }
  });

  test('the notification picture is one colour', () async {
    final frame = await _decode(
      File('assets/brand/outer-office-notice.png').readAsBytesSync(),
    );
    final colours = <String>{};
    for (var at = 0; at < frame.rgba.length; at += 4) {
      if (frame.rgba[at + 3] == 255) {
        colours.add(
          '#${frame.rgba.sublist(at, at + 3).map((v) => v.toRadixString(16).padLeft(2, '0')).join()}'
              .toUpperCase(),
        );
      }
    }
    expect(colours, {noticeColour});
  });

  test(
    'the page and the manifest name pictures of the sizes they say',
    () async {
      final html = File('web/index.html').readAsStringSync();
      final named = <String, String?>{
        for (final link in RegExp(
          r'<link rel="(?:icon|apple-touch-icon)"[^>]*>',
        ).allMatches(html))
          RegExp(r'href="([^"]*)"')
              .firstMatch(link[0]!)![1]!: RegExp(r'sizes="([^"]*)"')
              .firstMatch(link[0]!)?[1],
      };
      expect(named, isNotEmpty);
      final manifest = jsonDecode(
        File('web/manifest.json').readAsStringSync(),
      ) as Map<String, dynamic>;
      final icons = (manifest['icons'] as List<dynamic>)
          .cast<Map<String, dynamic>>();
      expect(icons.where((i) => i['purpose'] == 'maskable'), hasLength(2));
      for (final icon in icons) {
        named[icon['src'] as String] = icon['sizes'] as String;
      }
      for (final MapEntry(key: path, value: sizes) in named.entries) {
        final frame = await _decode(File('web/$path').readAsBytesSync());
        if (sizes != null) {
          expect(sizes, '${frame.side}x${frame.side}', reason: path);
        }
      }
    },
  );

  test('the app bundles the pictures it names', () async {
    for (final name in ['outer-office-mark', 'outer-office-notice']) {
      final held = await rootBundle.load('assets/brand/$name.png');
      expect(held.lengthInBytes, greaterThan(0), reason: name);
    }
  });

  for (final id in [OoThemeId.nightOps, OoThemeId.light]) {
    testWidgets('the wordmark draws the mark in the ${id.id} accent', (
      tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ooTheme(id),
          home: const Center(child: OoWordmark()),
        ),
      );
      final mark = tester.widget<Image>(find.byType(Image));
      expect(
        (mark.image as AssetImage).assetName,
        'assets/brand/outer-office-mark.png',
      );
      expect(
        find.ancestor(
          of: find.byType(Image),
          matching: find.byType(ShaderMask),
        ),
        findsOneWidget,
      );
      expect(find.text('OO'), findsNothing);
      expect(find.text('OUTER OFFICE'), findsOneWidget);
      expect(find.bySemanticsLabel('Outer Office'), findsOneWidget);
    });
  }
}
