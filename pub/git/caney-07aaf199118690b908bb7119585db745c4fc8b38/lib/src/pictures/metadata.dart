// What a picture says beside its pixels (where, when, by what it was made), taken out of its bytes undecoded.
import 'package:flutter/foundation.dart';

import 'header.dart';

/// A walked picture: its bytes, the source's own list where there was nothing to take out, and the EXIF orientation an
/// engine reads in it, 1 to 8.
typedef Walked = ({Uint8List bytes, int orientation});

/// [b], a JPEG, PNG, WebP or GIF, without its metadata; null for another format and for one whose parts cannot be
/// walked to its end. Without [orient] no EXIF is left to say an orientation: the pixels as they are stored.
/// Every step goes forward, so the work is bounded by the length.
Walked? withoutMetadata(Uint8List b, {bool orient = true}) {
  final walk = switch (pictureFormatOf(b)) {
    PictureFormat.jpeg => _jpeg,
    PictureFormat.png => _png,
    PictureFormat.webp => _webp,
    PictureFormat.gif => _gif,
    _ => null,
  };
  return walk?.call(_Out(b, orient: orient));
}

/// The result as it is put together: never longer than the source and one orientation block.
final class _Out {
  _Out(this.source, {required this.orient})
    : bytes = Uint8List(source.length + 64);

  final Uint8List source;
  final bool orient;
  final Uint8List bytes;
  int length = 0;
  int orientation = 1;

  void keep(int from, int to) {
    bytes.setRange(length, length += to - from, source, from);
  }

  void put(List<int> added) {
    bytes.setRange(length, length += added.length, added);
  }

  /// Whether an EXIF that says the orientation is to stand in the result.
  bool get turns => orient && orientation > 1;

  Walked done() {
    final made = Uint8List.sublistView(bytes, 0, length);
    return (
      bytes: listEquals(made, source) ? source : made.sublist(0),
      orientation: orientation,
    );
  }
}

bool _is(Uint8List b, int at, int end, String text) =>
    at + text.length <= end &&
    String.fromCharCodes(b, at, at + text.length) == text;

int _be16(Uint8List b, int at) => (b[at] << 8) | b[at + 1];

int _be32(Uint8List b, int at) =>
    ByteData.sublistView(b, at, at + 4).getUint32(0);

int _le32(Uint8List b, int at) =>
    ByteData.sublistView(b, at, at + 4).getUint32(0, Endian.little);

/// The smallest TIFF that says [orientation] and nothing else.
List<int> _tiff(int orientation) => [
  0x49, 0x49, 42, 0, 8, 0, 0, 0, // little endian, the list at 8
  1, 0, // one entry
  0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0, //
  0, 0, 0, 0, // no further list
];

Walked? _jpeg(_Out out) {
  final b = out.source;
  out.keep(0, 2);
  var at = 2;
  var exif = false;
  var scanned = false;
  while (true) {
    final from = at;
    while (at < b.length && b[at] == 0xff) {
      at++;
    }
    if (at == from || at >= b.length) return null;
    final marker = b[at++];
    if (marker == 0xd9) {
      // What follows the end is left behind: further pictures, each with an EXIF of its own.
      out.keep(from, at);
      return out.done();
    }
    if (marker == 0x00) return null;
    if (marker == 0x01 || (marker >= 0xd0 && marker <= 0xd8)) {
      out.keep(from, at);
      continue;
    }
    if (at + 2 > b.length) return null;
    final end = at + _be16(b, at);
    if (end < at + 2 || end > b.length) return null;
    final data = at + 2;
    // An engine turns a picture by the first EXIF ahead of its pixels.
    if (marker == 0xe1 &&
        !exif &&
        !scanned &&
        _is(b, data, end, 'Exif\x00\x00')) {
      exif = true;
      out.orientation = tiffOrientation(
        Uint8List.sublistView(b, data + 6, end),
      );
      if (out.turns) {
        out.put([0xff, 0xe1, 0, 34, ...'Exif'.codeUnits, 0, 0]);
        out.put(_tiff(out.orientation));
      }
    } else if (!_jpegSays(b, marker, data, end)) {
      out.keep(from, end);
    }
    at = end;
    if (marker == 0xda) {
      scanned = true;
      final next = _afterScan(b, at);
      if (next < 0) return null;
      out.keep(at, next);
      at = next;
    }
  }
}

/// Whether a segment says something beside the picture: a comment, or an application's segment other than JFIF, the
/// colour profile and Adobe's, which say how the pixels are read.
bool _jpegSays(Uint8List b, int marker, int data, int end) {
  if (marker == 0xfe) return true;
  if (marker < 0xe0 || marker > 0xef) return false;
  return !(marker == 0xe0 && _is(b, data, end, 'JFIF\x00')) &&
      !(marker == 0xe2 && _is(b, data, end, 'ICC_PROFILE\x00')) &&
      !(marker == 0xee && _is(b, data, end, 'Adobe'));
}

/// Where the marker after the scan's data at [at] stands; -1 where the data runs to the end.
int _afterScan(Uint8List b, int at) {
  while (true) {
    at = b.indexOf(0xff, at);
    if (at < 0 || at + 1 >= b.length) return -1;
    final next = b[at + 1];
    if (next == 0x00 || (next >= 0xd0 && next <= 0xd7)) {
      at += 2;
    } else if (next == 0xff) {
      at++;
    } else {
      return at;
    }
  }
}

Walked? _png(_Out out) {
  final b = out.source;
  if (b.length < 8) return null;
  out.keep(0, 8);
  var at = 8;
  var exif = false;
  var pixels = false;
  while (at + 12 <= b.length) {
    final end = at + 12 + _be32(b, at);
    if (end > b.length) return null;
    final type = String.fromCharCodes(b, at + 4, at + 8);
    switch (type) {
      // Chrome turns a picture by an eXIf ahead of its pixels, and by no other.
      case 'eXIf' when !exif && !pixels:
        exif = true;
        out.orientation = tiffOrientation(
          Uint8List.sublistView(b, at + 8, end - 4),
        );
        if (out.turns) out.put(_pngExif(out.orientation));
      case 'eXIf' || 'tEXt' || 'zTXt' || 'iTXt' || 'tIME':
        break;
      default:
        out.keep(at, end);
    }
    if (type == 'IEND') return out.done();
    pixels = pixels || type == 'IDAT';
    at = end;
  }
  return null;
}

List<int> _pngExif(int orientation) {
  final named = [...'eXIf'.codeUnits, ..._tiff(orientation)];
  var crc = 0xffffffff;
  for (final byte in named) {
    crc ^= byte;
    for (var i = 0; i < 8; i++) {
      crc = (crc & 1) != 0 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
    }
  }
  crc ^= 0xffffffff;
  return [
    0, 0, 0, named.length - 4, ...named, //
    (crc >>> 24) & 0xff, (crc >>> 16) & 0xff, (crc >>> 8) & 0xff, crc & 0xff,
  ];
}

Walked? _webp(_Out out) {
  final b = out.source;
  if (b.length < 12) return null;
  final total = 8 + _le32(b, 4);
  if (total < 12 || total > b.length) return null;
  out.keep(0, 12);
  var at = 12;
  int? flags;
  var says = false;
  var exif = false;
  while (at < total) {
    if (at + 8 > total) return null;
    final size = _le32(b, at + 4);
    if (at + 8 + size > total) return null;
    // Some writers leave out the last chunk's padding.
    var next = at + 8 + size + (size & 1);
    if (next > total) next = total;
    if (at == 12 && size >= 10 && _is(b, at, next, 'VP8X')) {
      flags = out.length + 8;
      says = b[at + 8] & 0x08 != 0;
      out.keep(at, next);
    } else if (_is(b, at, next, 'EXIF')) {
      // libwebp reads the first one, where the head says there is one.
      if (!exif && says) {
        out.orientation = tiffOrientation(
          Uint8List.sublistView(b, at + 8, at + 8 + size),
        );
        if (out.turns) {
          out.put([...'EXIF'.codeUnits, 26, 0, 0, 0]);
          out.put(_tiff(out.orientation));
        }
      }
      exif = true;
    } else if (!_is(b, at, next, 'XMP ')) {
      out.keep(at, next);
    }
    at = next;
  }
  if (flags != null) {
    out.bytes[flags] = (out.bytes[flags] & ~0x0c) | (out.turns ? 0x08 : 0);
  }
  ByteData.sublistView(out.bytes).setUint32(4, out.length - 8, Endian.little);
  return out.done();
}

Walked? _gif(_Out out) {
  final b = out.source;
  if (b.length < 13) return null;
  var at = 13;
  if (b[10] & 0x80 != 0) at += 3 << ((b[10] & 7) + 1);
  if (at > b.length) return null;
  out.keep(0, at);
  while (at < b.length) {
    final from = at;
    final block = b[at++];
    switch (block) {
      case 0x3b:
        out.keep(from, at);
        return out.done();
      case 0x00:
        out.keep(from, at);
      case 0x2c:
        if (at + 9 > b.length) return null;
        final packed = b[at + 8];
        at += 9;
        if (packed & 0x80 != 0) at += 3 << ((packed & 7) + 1);
        // One byte of code size stands before the data.
        at = _afterSubBlocks(b, at + 1);
        if (at < 0) return null;
        out.keep(from, at);
      case 0x21:
        if (at >= b.length) return null;
        final label = b[at++];
        final data = at;
        at = _afterSubBlocks(b, at);
        if (at < 0) return null;
        final loop =
            label == 0xff &&
            (_is(b, data, at, '\x0bNETSCAPE2.0') ||
                _is(b, data, at, '\x0bANIMEXTS1.0'));
        if (label != 0xfe && (label != 0xff || loop)) out.keep(from, at);
      default:
        return null;
    }
  }
  return null;
}

/// Past the sub-blocks at [at] and the empty one that ends them; -1 where they run past the end.
int _afterSubBlocks(Uint8List b, int at) {
  while (at < b.length) {
    final size = b[at++];
    if (size == 0) return at;
    at += size;
  }
  return -1;
}
