import 'dart:io' show ZLibEncoder;
import 'dart:typed_data';

// A device-independent bitmap (`CF_DIB`, `CF_DIBV5`) as the clipboard gives it: a BITMAPINFOHEADER (40 bytes) or a later version of
// it (108, 124), the colour masks or palette, then the rows, bottom-up unless the height is negative.

const _rgb = 0;
const _bitFields = 3;
const _png = 5;
const _alphaBitFields = 6;

final class _Dib {
  _Dib({
    required this.width,
    required this.height,
    required this.topDown,
    required this.bits,
    required this.masks,
    required this.alphaMask,
    required this.palette,
    required this.pixels,
  });

  final int width;
  final int height;
  final bool topDown;
  final int bits;
  final List<int> masks;
  final int alphaMask;
  final List<int> palette;
  final int pixels;
}

// The layout of [dib], or null for a bitmap this file does not read (run-length, JPEG, a block shorter than its rows).
_Dib? _layout(Uint8List dib) {
  if (dib.length < 40) return null;
  final data = ByteData.sublistView(dib);
  final header = data.getUint32(0, Endian.little);
  if (header < 40 || header > dib.length) return null;
  final width = data.getInt32(4, Endian.little);
  final rawHeight = data.getInt32(8, Endian.little);
  final bits = data.getUint16(14, Endian.little);
  final compression = data.getUint32(16, Endian.little);
  final used = data.getUint32(32, Endian.little);
  final height = rawHeight.abs();
  if (width <= 0 || height == 0 || width > 1 << 15 || height > 1 << 15) {
    return null;
  }
  var at = header;
  List<int> masks;
  var alphaMask = 0;
  if (compression == _bitFields || compression == _alphaBitFields) {
    if (bits != 16 && bits != 32) return null;
    final count = compression == _alphaBitFields ? 4 : 3;
    if (header >= 52) {
      masks = [
        for (var i = 0; i < 3; i++) data.getUint32(40 + i * 4, Endian.little),
      ];
      if (header >= 56) alphaMask = data.getUint32(52, Endian.little);
    } else {
      // A BITMAPINFOHEADER is followed by the masks themselves.
      if (dib.length < at + count * 4) return null;
      masks = [
        for (var i = 0; i < 3; i++) data.getUint32(at + i * 4, Endian.little),
      ];
      if (count == 4) alphaMask = data.getUint32(at + 12, Endian.little);
      at += count * 4;
    }
  } else if (compression == _rgb) {
    masks = switch (bits) {
      16 => const [0x7C00, 0x03E0, 0x001F],
      24 || 32 => const [0xFF0000, 0x00FF00, 0x0000FF],
      _ => const [],
    };
    if (bits == 32) alphaMask = 0xFF000000;
  } else {
    return null;
  }
  final palette = <int>[];
  if (bits <= 8) {
    if (bits != 1 && bits != 4 && bits != 8) return null;
    final count = used == 0 || used > 1 << bits ? 1 << bits : used;
    if (dib.length < at + count * 4) return null;
    for (var i = 0; i < count; i++) {
      palette.add(data.getUint32(at + i * 4, Endian.little));
    }
    at += count * 4;
  } else if (bits != 16 && bits != 24 && bits != 32) {
    return null;
  } else if (compression == _rgb && used > 0 && used <= 256) {
    // A colour table nobody needs may still sit between the header and the rows.
    at += used * 4;
  }
  final stride = ((width * bits + 31) ~/ 32) * 4;
  if (dib.length < at + stride * height) return null;
  return _Dib(
    width: width,
    height: height,
    topDown: rawHeight < 0,
    bits: bits,
    masks: masks,
    alphaMask: alphaMask,
    palette: palette,
    pixels: at,
  );
}

// The PNG a DIB of compression BI_PNG holds after its header.
Uint8List? _innerPng(Uint8List dib) {
  if (dib.length < 40) return null;
  final data = ByteData.sublistView(dib);
  final header = data.getUint32(0, Endian.little);
  if (data.getUint32(16, Endian.little) != _png || header >= dib.length) {
    return null;
  }
  return Uint8List.sublistView(dib, header);
}

/// Whether [pngOfDib] can make a PNG of [dib]; reads the header alone.
bool dibReadable(Uint8List dib) =>
    _innerPng(dib) != null || _layout(dib) != null;

/// How many pixels the picture of [pngOfDib] is worked out in: 0 for a DIB that holds a PNG, which is given as it is.
int dibPixels(Uint8List dib) => switch (_innerPng(dib) ?? _layout(dib)) {
  final _Dib layout => layout.width * layout.height,
  _ => 0,
};

int _shift(int mask) {
  var shift = 0;
  while (mask != 0 && mask & 1 == 0) {
    mask >>= 1;
    shift++;
  }
  return shift;
}

// The channel [mask] picks out of [value], scaled to 0..255.
int Function(int value) _channel(int mask) {
  if (mask == 0) return (_) => 0;
  final shift = _shift(mask);
  final top = mask >> shift;
  return (value) => (((value & mask) >> shift) * 255 + top ~/ 2) ~/ top;
}

/// A PNG of the bitmap [dib], or null when it is not one this reads: 1, 4 and 8 bits through a palette, 16 and 32 bits by their masks
/// (5-5-5 and 8-8-8 when none), 24 bits, and a DIB that holds a PNG. A 32-bit bitmap whose every alpha is 0 is opaque: many programs
/// leave that byte unset.
Uint8List? pngOfDib(Uint8List dib) {
  final inner = _innerPng(dib);
  if (inner != null) return Uint8List.fromList(inner);
  final layout = _layout(dib);
  if (layout == null) return null;
  final width = layout.width;
  final height = layout.height;
  final bits = layout.bits;
  final stride = ((width * bits + 31) ~/ 32) * 4;
  final rgba = Uint8List(width * height * 4);
  final red = _channel(layout.masks.isEmpty ? 0 : layout.masks[0]);
  final green = _channel(layout.masks.isEmpty ? 0 : layout.masks[1]);
  final blue = _channel(layout.masks.isEmpty ? 0 : layout.masks[2]);
  final alpha = _channel(layout.alphaMask);
  var anyAlpha = false;
  var allOpaque = true;
  for (var row = 0; row < height; row++) {
    final from =
        layout.pixels + (layout.topDown ? row : height - 1 - row) * stride;
    var to = row * width * 4;
    for (var x = 0; x < width; x++, to += 4) {
      int r, g, b, a = 255;
      if (bits <= 8) {
        final bit = x * bits;
        final byte = dib[from + (bit >> 3)];
        final index = (byte >> (8 - bits - (bit & 7))) & ((1 << bits) - 1);
        final colour = index < layout.palette.length
            ? layout.palette[index]
            : 0;
        r = (colour >> 16) & 0xFF;
        g = (colour >> 8) & 0xFF;
        b = colour & 0xFF;
      } else if (bits == 24) {
        final at = from + x * 3;
        b = dib[at];
        g = dib[at + 1];
        r = dib[at + 2];
      } else {
        final at = from + x * (bits ~/ 8);
        final value = bits == 16
            ? dib[at] | dib[at + 1] << 8
            : dib[at] |
                  dib[at + 1] << 8 |
                  dib[at + 2] << 16 |
                  dib[at + 3] << 24;
        r = red(value);
        g = green(value);
        b = blue(value);
        if (layout.alphaMask != 0) {
          a = alpha(value);
          if (a != 0) anyAlpha = true;
          if (a != 255) allOpaque = false;
        }
      }
      rgba
        ..[to] = r
        ..[to + 1] = g
        ..[to + 2] = b
        ..[to + 3] = a;
    }
  }
  return encodePng(width, height, rgba, opaque: !anyAlpha || allOpaque);
}

/// A PNG of [rgba] (four bytes a pixel, rows top to bottom), written as RGB when [opaque].
Uint8List encodePng(
  int width,
  int height,
  Uint8List rgba, {
  bool opaque = false,
}) {
  final channels = opaque ? 3 : 4;
  final raw = Uint8List(height * (width * channels + 1));
  var to = 0;
  for (var row = 0; row < height; row++) {
    raw[to++] = 0;
    var from = row * width * 4;
    for (var x = 0; x < width; x++, from += 4) {
      raw[to++] = rgba[from];
      raw[to++] = rgba[from + 1];
      raw[to++] = rgba[from + 2];
      if (!opaque) raw[to++] = rgba[from + 3];
    }
  }
  final header = ByteData(13)
    ..setUint32(0, width)
    ..setUint32(4, height)
    ..setUint8(8, 8)
    ..setUint8(9, opaque ? 2 : 6);
  final out = BytesBuilder(copy: false)
    ..add(const [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
  _chunk(out, 'IHDR', header.buffer.asUint8List());
  _chunk(out, 'IDAT', Uint8List.fromList(ZLibEncoder().convert(raw)));
  _chunk(out, 'IEND', Uint8List(0));
  return out.toBytes();
}

final _crcTable = List<int>.generate(256, (n) {
  var c = n;
  for (var k = 0; k < 8; k++) {
    c = c & 1 != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
  }
  return c;
});

void _chunk(BytesBuilder out, String type, Uint8List body) {
  final typed = Uint8List.fromList([...type.codeUnits, ...body]);
  var crc = 0xFFFFFFFF;
  for (final byte in typed) {
    crc = _crcTable[(crc ^ byte) & 0xFF] ^ (crc >> 8);
  }
  out
    ..add((ByteData(4)..setUint32(0, body.length)).buffer.asUint8List())
    ..add(typed)
    ..add((ByteData(4)..setUint32(0, crc ^ 0xFFFFFFFF)).buffer.asUint8List());
}
