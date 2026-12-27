// Every icon of the app, the web page and the docs, made from the SVG masters in
// `assets/brand/`. From this directory:
//
//   flutter test tool/brand_icons.dart        writes them
//   flutter test test/brand_icons_test.dart   fails when one no longer matches its master
//
// It runs under `flutter test` because the drawing is the engine's, by `flutter_svg`.
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_svg/flutter_svg.dart';
import 'package:flutter_test/flutter_test.dart';

const _brand = 'assets/brand';
const _export = '$_brand/export';
const _docs = '../../docs/assets';
const _appId = 'Dev.Boriken.OuterOffice';

/// The navy of the masters' light variant, behind the dark variant on an app icon: one
/// picture then reads on a light and on a dark taskbar, tab strip or launcher.
const tile = ui.Color(0xFF10224A);

/// The one colour of the notification icon: at least 3:1 against both a light and a dark
/// notice.
const noticeColour = '#A8843A';

/// The largest picture, in logical pixels as shown, that takes the small drawing.
const smallUpTo = 48;

/// The sizes inside `app_icon.ico`.
const icoSizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// The sizes of the Linux icon theme files.
const hicolorSizes = [16, 24, 32, 48, 64, 128, 256, 512];

/// The `viewBox` of every master.
const _drawing = 1024.0;

/// The path of [mark]'s drawing for a picture shown [shown] logical pixels wide.
String master(String mark, int shown, String variant) =>
    '$_brand/$mark-${shown <= smallUpTo ? 'small' : 'master'}-$variant.svg';

/// [svg] with each `skewX` as the `matrix` it stands for. `vector_graphics_compiler`
/// (1.3.3, under `flutter_svg`) takes a skew's degrees for radians.
String unskewed(String svg) => svg.replaceAllMapped(
  RegExp(r'skewX\(([-0-9.]+)\)'),
  (m) => 'matrix(1 0 ${tan(double.parse(m[1]!) * pi / 180)} 1 0 0)',
);

/// One square picture: a drawing, and what is under it.
class Art {
  const Art(
    this.source, {
    this.scale = 1,
    this.background,
    this.corner = 0,
    this.margin = 0,
    this.recolour,
  });

  /// The SVG file.
  final String source;

  /// The drawing's square as a fraction of the tile.
  final double scale;

  /// The tile's colour; null leaves the picture transparent behind the drawing.
  final ui.Color? background;

  /// The tile's corner radius as a fraction of its side.
  final double corner;

  /// The clear band around the tile as a fraction of the picture's side.
  final double margin;

  /// The colour, as `#RRGGBB`, that takes the place of a one-colour master's black.
  final String? recolour;

  String get svg {
    final text = unskewed(File(source).readAsStringSync());
    return recolour == null ? text : text.replaceAll('#000000', recolour!);
  }

  Future<ui.Image> draw(int size) async {
    final picture = await vg.loadPicture(SvgStringLoader(svg), null);
    final recorder = ui.PictureRecorder();
    final canvas = ui.Canvas(recorder);
    final side = size * (1 - 2 * margin);
    if (background != null) {
      canvas.drawRRect(
        ui.RRect.fromRectAndRadius(
          ui.Rect.fromLTWH(size * margin, size * margin, side, side),
          ui.Radius.circular(side * corner),
        ),
        ui.Paint()..color = background!,
      );
    }
    final drawn = side * scale;
    canvas.translate((size - drawn) / 2, (size - drawn) / 2);
    canvas.scale(drawn / _drawing);
    canvas.drawPicture(picture.picture);
    final image = await recorder.endRecording().toImage(size, size);
    picture.picture.dispose();
    return image;
  }
}

/// A file the script writes.
sealed class Export {
  const Export(this.path);

  final String path;

  Future<Uint8List> bytes();
}

class Png extends Export {
  const Png(super.path, this.art, this.size);

  final Art art;
  final int size;

  @override
  Future<Uint8List> bytes() async => _png(await art.draw(size));
}

/// A Windows icon: every size up to 128 as a 32-bit bitmap, 256 as a PNG, as Windows'
/// own icons are.
class Ico extends Export {
  const Ico(super.path, this.sizes, this.art);

  final List<int> sizes;
  final Art Function(int size) art;

  @override
  Future<Uint8List> bytes() async {
    final frames = <Uint8List>[];
    for (final size in sizes) {
      final image = await art(size).draw(size);
      frames.add(size >= 256 ? await _png(image) : await _bitmap(image));
    }
    final header = ByteData(6 + 16 * sizes.length)
      ..setUint16(2, 1, Endian.little)
      ..setUint16(4, sizes.length, Endian.little);
    var offset = header.lengthInBytes;
    for (var i = 0; i < sizes.length; i++) {
      final entry = 6 + 16 * i;
      header
        ..setUint8(entry, sizes[i] % 256)
        ..setUint8(entry + 1, sizes[i] % 256)
        ..setUint16(entry + 4, 1, Endian.little)
        ..setUint16(entry + 6, 32, Endian.little)
        ..setUint32(entry + 8, frames[i].length, Endian.little)
        ..setUint32(entry + 12, offset, Endian.little);
      offset += frames[i].length;
    }
    return (BytesBuilder()
          ..add(header.buffer.asUint8List())
          ..add([for (final frame in frames) ...frame]))
        .takeBytes();
  }
}

class TextFile extends Export {
  const TextFile(super.path, this.text);

  final String Function() text;

  @override
  Future<Uint8List> bytes() async => utf8.encode(text());
}

Future<Uint8List> _png(ui.Image image) async {
  final data = await image.toByteData(format: ui.ImageByteFormat.png);
  return data!.buffer.asUint8List();
}

/// The bitmap of an icon: a header whose height counts the picture and its mask, the
/// pixels as BGRA from the bottom row up, then one mask bit a pixel, set where clear.
Future<Uint8List> _bitmap(ui.Image image) async {
  final size = image.width;
  final rgba = (await image.toByteData(
    format: ui.ImageByteFormat.rawStraightRgba,
  ))!.buffer.asUint8List();
  final maskRow = (size + 31) ~/ 32 * 4;
  final out = Uint8List(40 + size * size * 4 + maskRow * size);
  ByteData.sublistView(out)
    ..setUint32(0, 40, Endian.little)
    ..setInt32(4, size, Endian.little)
    ..setInt32(8, size * 2, Endian.little)
    ..setUint16(12, 1, Endian.little)
    ..setUint16(14, 32, Endian.little)
    ..setUint32(20, size * size * 4 + maskRow * size, Endian.little);
  final mask = 40 + size * size * 4;
  for (var y = 0; y < size; y++) {
    final row = size - 1 - y;
    for (var x = 0; x < size; x++) {
      final from = (y * size + x) * 4;
      final to = 40 + (row * size + x) * 4;
      out[to] = rgba[from + 2];
      out[to + 1] = rgba[from + 1];
      out[to + 2] = rgba[from];
      out[to + 3] = rgba[from + 3];
      if (rgba[from + 3] == 0) {
        out[mask + row * maskRow + x ~/ 8] |= 0x80 >> (x % 8);
      }
    }
  }
  return out;
}

/// Outer Office's icon on its tile: the taskbar, the browser tab, the launcher.
Art _icon(int shown, {double scale = 0.9, double corner = 0.18}) => Art(
  master('outer-office', shown, 'dark'),
  scale: scale,
  background: tile,
  corner: corner,
);

/// The same, the whole square filled and the mark inside the middle 80% circle that a
/// maskable icon keeps.
Art _maskable(int size) =>
    Art(master('outer-office', size, 'dark'), scale: 0.84, background: tile);

/// macOS's grid: a tile of 824 in 1024, its corner 185.
Art _mac(int size) => Art(
  master('outer-office', size, 'dark'),
  scale: 0.9,
  background: tile,
  corner: 185 / 824,
  margin: 100 / 1024,
);

/// The web page's splash, before the app draws: the mark inline, in the splash's own
/// mark colour.
String splashMark() {
  final svg = File(master('outer-office', smallUpTo, 'mono'))
      .readAsStringSync();
  final drawing = svg
      .substring(svg.indexOf('</desc>') + 7, svg.indexOf('</svg>'))
      .replaceAll(' fill="#000000"', '')
      .replaceAll('stroke="#000000"', 'stroke="currentColor"')
      .trim()
      .split('\n');
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">',
    for (final line in drawing) '  $line',
    '</svg>',
  ].map((line) => '        $line\n').join();
}

/// [html] with [splashMark] in the splash's mark slot.
String withSplashMark(String html) {
  const open = '<div class="caney-splash-mark" aria-hidden="true">\n';
  final from = html.indexOf(open) + open.length;
  final to = html.indexOf('      </div>', from);
  return html.replaceRange(from, to, splashMark());
}

String _macContents() {
  final images = [
    for (final points in [16, 32, 128, 256, 512])
      for (final scale in [1, 2])
        '    {"size": "${points}x$points", "idiom": "mac", '
            '"filename": "app_icon_${points * scale}.png", "scale": "${scale}x"}',
  ];
  return '{\n  "images": [\n${images.join(',\n')}\n  ],\n'
      '  "info": {"version": 1, "author": "xcode"}\n}\n';
}

const _androidAdaptive = '''
<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_background"/>
    <foreground android:drawable="@mipmap/ic_launcher_foreground"/>
</adaptive-icon>
''';

String _androidColour() =>
    '<?xml version="1.0" encoding="utf-8"?>\n<resources>\n'
    '    <color name="ic_launcher_background">'
    '#${(tile.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toUpperCase()}'
    '</color>\n</resources>\n';

/// Android's densities, in pixels a dp.
const _densities = {
  'mdpi': 1.0,
  'hdpi': 1.5,
  'xhdpi': 2.0,
  'xxhdpi': 3.0,
  'xxxhdpi': 4.0,
};

/// Every file, by its path from the app's directory.
List<Export> exports() {
  const res = '$_export/android/res';
  return [
    // In the app: the wordmark's mark, which the theme tints, and the notices' picture.
    Png(
      '$_brand/outer-office-mark.png',
      Art(master('outer-office', smallUpTo, 'mono')),
      144,
    ),
    Png(
      '$_brand/outer-office-notice.png',
      Art(master('outer-office', smallUpTo, 'mono'), recolour: noticeColour),
      96,
    ),

    // The web page and the installed web app.
    Png('web/favicon-16.png', _icon(16), 16),
    Png('web/favicon-32.png', _icon(32), 32),
    Png('web/favicon.png', _icon(48), 48),
    Png('web/icons/Icon-192.png', _icon(192), 192),
    Png('web/icons/Icon-512.png', _icon(512), 512),
    Png('web/icons/Icon-maskable-192.png', _maskable(192), 192),
    Png('web/icons/Icon-maskable-512.png', _maskable(512), 512),
    TextFile(
      'web/index.html',
      () => withSplashMark(File('web/index.html').readAsStringSync()),
    ),

    // Windows and Linux.
    const Ico('windows/runner/resources/app_icon.ico', icoSizes, _icon),
    for (final size in hicolorSizes)
      Png(
        'linux/icons/hicolor/${size}x$size/apps/$_appId.png',
        _icon(size),
        size,
      ),

    // macOS and Android, for the platform folders the app does not have yet.
    for (final size in [16, 32, 64, 128, 256, 512, 1024])
      Png(
        '$_export/macos/AppIcon.appiconset/app_icon_$size.png',
        _mac(size),
        size,
      ),
    TextFile('$_export/macos/AppIcon.appiconset/Contents.json', _macContents),
    for (final MapEntry(key: name, value: dp) in _densities.entries) ...[
      Png('$res/mipmap-$name/ic_launcher.png', _icon(48), (48 * dp).round()),
      // 108 dp, of which a launcher's mask keeps the middle 66.
      Png(
        '$res/mipmap-$name/ic_launcher_foreground.png',
        Art(master('outer-office', 48, 'dark'), scale: 0.62),
        (108 * dp).round(),
      ),
      // A status bar icon is white and clear; the system colours it.
      Png(
        '$res/drawable-$name/ic_stat_outer_office.png',
        Art(
          master('outer-office', 24, 'mono'),
          scale: 0.87,
          recolour: '#FFFFFF',
        ),
        (24 * dp).round(),
      ),
    ],
    TextFile('$res/mipmap-anydpi-v26/ic_launcher.xml', () => _androidAdaptive),
    TextFile('$res/values/ic_launcher_background.xml', _androidColour),

    // The docs: AI6's shield as their logo and favicon; the seal and Universal Exports'
    // globe as large art, which the browser draws from the SVG itself at the size set here.
    Png('$_docs/ai6-128.png', Art(master('ai6', 48, 'dark')), 128),
    Png(
      '$_docs/favicon.png',
      Art(
        master('ai6', 48, 'dark'),
        scale: 0.94,
        background: tile,
        corner: 0.18,
      ),
      48,
    ),
    for (final variant in ['dark', 'light']) ...[
      for (final (from, to, shown) in [
        ('ai6-seal-master', 'ai6-seal', 240),
        ('universal-exports-master', 'universal-exports', 200),
      ])
        TextFile(
          '$_docs/$to-$variant.svg',
          () => File('$_brand/$from-$variant.svg')
              .readAsStringSync()
              .replaceFirst(
                'width="1024" height="1024"',
                'width="$shown" height="$shown"',
              ),
        ),
    ],
  ];
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test('writes every icon from its master', () async {
    for (final export in exports()) {
      final bytes = await export.bytes();
      File(export.path)
        ..createSync(recursive: true)
        ..writeAsBytesSync(bytes);
    }
  });
}
