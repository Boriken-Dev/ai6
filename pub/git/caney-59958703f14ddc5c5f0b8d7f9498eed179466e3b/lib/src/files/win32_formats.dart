import 'dart:convert';
import 'dart:typed_data';
import 'dart:ui' as ui;

// The bytes of the clipboard's formats on Windows, made and read.

/// The names of the registered formats.
const htmlFormat = 'HTML Format', pngFormatName = 'PNG';

/// A program that puts one of these there asks that nothing watches the contents.
const excludeFromMonitors = 'ExcludeClipboardContentFromMonitorProcessing',
    viewerIgnore = 'Clipboard Viewer Ignore';

/// A program that puts one of these there, holding a zero, asks that the contents be neither kept nor sent to another computer.
const mayBeInHistory = 'CanIncludeInClipboardHistory',
    mayBeUploaded = 'CanUploadToCloudClipboard';

/// A `CF_UNICODETEXT` block of [text]: its lines end with CR-LF there.
Uint8List textBlockOf(String text) =>
    wideText(text.replaceAll(RegExp(r'(?<!\r)\n'), '\r\n'));

/// [text] in UTF-16 with a zero at the end.
Uint8List wideText(String text) {
  final out = Uint8List((text.length + 1) * 2);
  final data = ByteData.sublistView(out);
  for (var at = 0; at < text.length; at++) {
    data.setUint16(at * 2, text.codeUnitAt(at), Endian.little);
  }
  return out;
}

/// The text of a `CF_UNICODETEXT` block, up to its zero.
String textOfWide(Uint8List block) {
  final data = ByteData.sublistView(block);
  final units = Uint16List(block.length ~/ 2);
  var length = 0;
  while (length < units.length) {
    final unit = data.getUint16(length * 2, Endian.little);
    if (unit == 0) break;
    units[length++] = unit;
  }
  return String.fromCharCodes(units, 0, length);
}

/// A `CF_HDROP` block of [paths], none of them empty: an empty one ends the list.
Uint8List hdropOf(List<String> paths) {
  final names = wideText(paths.map((path) => '$path\u0000').join());
  return Uint8List(20 + names.length)
    ..[0] = 20
    // fWide: the names are UTF-16.
    ..[16] = 1
    ..setAll(20, names);
}

const _start = '<!--StartFragment-->', _end = '<!--EndFragment-->';

/// A `HTML Format` block of [html]: the header, whose numbers count bytes, then a page with the piece to paste between two marks. HTML
/// that has the marks is put there as it is.
Uint8List htmlBlockOf(String html) {
  final start = html.indexOf(_start);
  final marked = start >= 0 && html.lastIndexOf(_end) > start;
  final page = marked ? html : '<html><body>$_start$html$_end</body></html>';
  final before = page.indexOf(_start) + _start.length;
  final after = page.lastIndexOf(_end);
  String header(int startHtml, int endHtml, int startPiece, int endPiece) {
    String number(int value) => value.toString().padLeft(10, '0');
    return 'Version:0.9\r\nStartHTML:${number(startHtml)}\r\nEndHTML:${number(endHtml)}\r\n'
        'StartFragment:${number(startPiece)}\r\nEndFragment:${number(endPiece)}\r\n';
  }

  final length = header(0, 0, 0, 0).length;
  final head = utf8.encode(page.substring(0, before)).length;
  final bytes = utf8.encode(page);
  final tail = utf8.encode(page.substring(after)).length;
  return (BytesBuilder(copy: false)
        ..add(
          ascii.encode(
            header(
              length,
              length + bytes.length,
              length + head,
              length + bytes.length - tail,
            ),
          ),
        )
        ..add(bytes)
        ..addByte(0))
      .toBytes();
}

/// The HTML of a `HTML Format` block: the page its header names, else the piece, else null. The header is another program's: a number
/// that is outside the block counts as none.
String? htmlOfBlock(Uint8List block) {
  final header = latin1.decode(
    Uint8List.sublistView(block, 0, block.length < 512 ? block.length : 512),
  );
  int? number(String name) {
    final found = RegExp('$name:(\\d{1,10})').firstMatch(header);
    final value = found == null ? null : int.parse(found.group(1)!);
    return value == null || value > block.length ? null : value;
  }

  for (final part in const ['HTML', 'Fragment']) {
    final from = number('Start$part');
    var to = number('End$part');
    if (from == null || to == null || from >= to) continue;
    while (to! > from && block[to - 1] == 0) {
      to--;
    }
    return utf8.decode(
      Uint8List.sublistView(block, from, to),
      allowMalformed: true,
    );
  }
  return null;
}

/// The most pixels of a picture made into a bitmap, or of a bitmap made into a picture: 256 MB of them.
const mostPixels = 64 * 1024 * 1024;

/// A `CF_DIBV5` block of the picture in [png], for the programs that paste no PNG; null for one that is not read, or too large.
Future<Uint8List?> dibOfPng(Uint8List png) async {
  ui.ImageDescriptor? picture;
  ui.Codec? codec;
  ui.Image? image;
  try {
    picture = await ui.ImageDescriptor.encoded(
      await ui.ImmutableBuffer.fromUint8List(png),
    );
    if (picture.width * picture.height > mostPixels) return null;
    codec = await picture.instantiateCodec();
    image = (await codec.getNextFrame()).image;
    final pixels = await image.toByteData(
      format: ui.ImageByteFormat.rawStraightRgba,
    );
    return pixels == null
        ? null
        : dibV5Of(image.width, image.height, pixels.buffer.asUint8List());
  } on Exception {
    return null;
  } finally {
    image?.dispose();
    codec?.dispose();
    picture?.dispose();
  }
}

/// A `CF_DIBV5` block of [rgba], straight alpha, rows from the top.
Uint8List dibV5Of(int width, int height, Uint8List rgba) {
  const size = 124;
  final out = Uint8List(size + rgba.length);
  final data = ByteData.sublistView(out);
  void put(int at, int value) => data.setUint32(at, value, Endian.little);
  put(0, size);
  put(4, width);
  put(8, height);
  data.setUint16(12, 1, Endian.little);
  data.setUint16(14, 32, Endian.little);
  // BI_BITFIELDS, and the masks of BGRA.
  put(16, 3);
  put(20, rgba.length);
  put(40, 0x00FF0000);
  put(44, 0x0000FF00);
  put(48, 0x000000FF);
  put(52, 0xFF000000);
  // LCS_sRGB, and LCS_GM_IMAGES.
  put(56, 0x73524742);
  put(108, 4);
  // The rows go from the bottom up: several programs read no other order.
  for (var row = 0; row < height; row++) {
    var from = (height - 1 - row) * width * 4;
    var to = size + row * width * 4;
    for (var x = 0; x < width; x++, from += 4, to += 4) {
      out[to] = rgba[from + 2];
      out[to + 1] = rgba[from + 1];
      out[to + 2] = rgba[from];
      out[to + 3] = rgba[from + 3];
    }
  }
  return out;
}
