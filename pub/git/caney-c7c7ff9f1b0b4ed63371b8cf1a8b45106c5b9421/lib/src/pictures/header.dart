import 'package:flutter/foundation.dart';

/// Raster formats whose headers [inspectPictureHeader] reads without decoding.
enum PictureFormat { png, jpeg, gif, webp, bmp, heif }

/// What a picture's header declares, read from its bytes before decoding.
///
/// Use this to refuse oversized pictures early, never to size a decode: a header can lie, so the decoder's own reported
/// dimensions and frame count are checked again before pixels are decoded.
@immutable
final class PictureHeader {
  const PictureHeader({
    required this.format,
    required this.width,
    required this.height,
    this.frames = 1,
    this.onePass = false,
  }) : assert(width > 0),
       assert(height > 0),
       assert(frames > 0);

  final PictureFormat format;
  final int width;
  final int height;

  /// Number of frames declared or found in the container (1 for a still image).
  final int frames;

  /// A JPEG of one sequential scan, which an engine reads and shrinks a few lines at a time. Every other picture is
  /// held whole as it is decoded.
  final bool onePass;

  @override
  bool operator ==(Object other) =>
      other is PictureHeader &&
      other.format == format &&
      other.width == width &&
      other.height == height &&
      other.frames == frames &&
      other.onePass == onePass;

  @override
  int get hashCode => Object.hash(format, width, height, frames, onePass);

  @override
  String toString() =>
      'PictureHeader(${format.name}, ${width}x$height'
      '${frames > 1 ? ', $frames frames' : ''})';
}

/// Reads the declared dimensions and frame count from [bytes] without decoding pixels.
///
/// Supports PNG (with APNG `acTL`/`fcTL` frames), JPEG, GIF (with image descriptors), WebP (`VP8 `, `VP8L`, `VP8X` and
/// `ANMF` frames), BMP, and AVIF and HEIF (the largest `ispe` or track). Returns null when [bytes] is not one of those
/// formats, is truncated before the size, has more parts than are walked, or declares invalid dimensions.
PictureHeader? inspectPictureHeader(Uint8List bytes) =>
    switch (pictureFormatOf(bytes)) {
      PictureFormat.png => _inspectPng(bytes),
      PictureFormat.jpeg => _inspectJpeg(bytes),
      PictureFormat.gif => _inspectGif(bytes),
      PictureFormat.webp => _inspectWebp(bytes),
      PictureFormat.bmp => _inspectBmp(bytes),
      PictureFormat.heif => _inspectHeif(bytes),
      null => null,
    };

/// The format [bytes] begin as, whether or not their header can be read; null for any other.
PictureFormat? pictureFormatOf(Uint8List bytes) {
  if (bytes.length < 2) return null;
  if (_starts(bytes, _pngSig)) return PictureFormat.png;
  if (bytes[0] == 0xff && bytes[1] == 0xd8) return PictureFormat.jpeg;
  if (_starts(bytes, _gif87) || _starts(bytes, _gif89)) {
    return PictureFormat.gif;
  }
  if (_starts(bytes, _riff) && _starts(bytes, _webp, 8)) {
    return PictureFormat.webp;
  }
  if (bytes[0] == 0x42 && bytes[1] == 0x4d) return PictureFormat.bmp;
  return _isHeif(bytes) ? PictureFormat.heif : null;
}

/// The MIME type of the picture [bytes] begin as, whatever a name or a type said; null for what is none.
String? pictureTypeOf(Uint8List bytes) => switch (pictureFormatOf(bytes)) {
  PictureFormat.png => 'image/png',
  PictureFormat.jpeg => 'image/jpeg',
  PictureFormat.gif => 'image/gif',
  PictureFormat.webp => 'image/webp',
  // Two letters alone say little: a text may begin with them.
  PictureFormat.bmp when bytes.take(64).any((byte) => byte < 9 || byte == 0) =>
    'image/bmp',
  PictureFormat.heif =>
    _starts(bytes, 'avif'.codeUnits, 8) ? 'image/avif' : 'image/heic',
  _ => null,
};

/// Whether a JPEG says it lies on its side, so that its width is drawn as its height.
bool pictureOnItsSide(Uint8List b) {
  if (b.length < 4 || b[0] != 0xff || b[1] != 0xd8) return false;
  var at = 2;
  while (at + 4 <= b.length && b[at] == 0xff && b[at + 1] != 0xda) {
    final size = _be16(b, at + 2);
    final tiff = at + 10;
    if (b[at + 1] == 0xe1 &&
        tiff + 8 <= b.length &&
        String.fromCharCodes(b, at + 4, at + 8) == 'Exif') {
      return tiffOrientation(Uint8List.sublistView(b, tiff)) >= 5;
    }
    at += 2 + size;
  }
  return false;
}

/// The orientation, 1 to 8, that [b] says as the TIFF of an EXIF block; 1 where it says none or is no TIFF.
int tiffOrientation(Uint8List b) {
  if (b.length < 8) return 1;
  final little = b[0] == 0x49;
  if (b[1] != b[0] || (!little && b[0] != 0x4d)) return 1;
  int short(int i) => i + 2 > b.length
      ? 0
      : little
      ? _le16(b, i)
      : _be16(b, i);
  int long(int i) =>
      little ? short(i) | short(i + 2) << 16 : short(i) << 16 | short(i + 2);
  if (short(2) != 42) return 1;
  final list = long(4);
  for (var i = 0; i < short(list); i++) {
    final entry = list + 2 + i * 12;
    if (entry + 12 > b.length) break;
    if (short(entry) == 0x0112) {
      final turned = short(entry + 8);
      return short(entry + 2) == 3 && turned >= 1 && turned <= 8 ? turned : 1;
    }
  }
  return 1;
}

const _pngSig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const _ihdr = [0x49, 0x48, 0x44, 0x52];
const _actl = [0x61, 0x63, 0x54, 0x4c];
const _fctl = [0x66, 0x63, 0x54, 0x4c];
const _iend = [0x49, 0x45, 0x4e, 0x44];
const _gif87 = [0x47, 0x49, 0x46, 0x38, 0x37, 0x61];
const _gif89 = [0x47, 0x49, 0x46, 0x38, 0x39, 0x61];
const _riff = [0x52, 0x49, 0x46, 0x46];
const _webp = [0x57, 0x45, 0x42, 0x50];
const _vp8 = [0x56, 0x50, 0x38, 0x20];
const _vp8l = [0x56, 0x50, 0x38, 0x4c];
const _vp8x = [0x56, 0x50, 0x38, 0x58];
const _anmf = [0x41, 0x4e, 0x4d, 0x46];
const _vp8Start = [0x9d, 0x01, 0x2a];

// Upper bound on chunks or blocks walked so a crafted stream cannot stall the UI thread. A picture with more is not
// read at all: what lies past the bound may be larger than what was seen.
const _maxBlocks = 65536;

bool _starts(Uint8List b, List<int> magic, [int at = 0]) {
  if (b.length < at + magic.length) return false;
  for (var i = 0; i < magic.length; i++) {
    if (b[at + i] != magic[i]) return false;
  }
  return true;
}

int _be16(Uint8List b, int at) => (b[at] << 8) | b[at + 1];
int _le16(Uint8List b, int at) => b[at] | (b[at + 1] << 8);
int _le24(Uint8List b, int at) => b[at] | (b[at + 1] << 8) | (b[at + 2] << 16);

int _be32(Uint8List b, int at) =>
    (b[at] << 24) | (b[at + 1] << 16) | (b[at + 2] << 8) | b[at + 3];

int _le32(Uint8List b, int at) =>
    b[at] | (b[at + 1] << 8) | (b[at + 2] << 16) | (b[at + 3] << 24);

int _le32Signed(Uint8List b, int at) =>
    ByteData.sublistView(b, at, at + 4).getInt32(0, Endian.little);

PictureHeader? _inspectPng(Uint8List b) {
  if (b.length < 24 || !_starts(b, _ihdr, 12)) return null;
  final ihdrLen = _be32(b, 8);
  if (ihdrLen != 13) return null;
  var maxW = _be32(b, 16);
  var maxH = _be32(b, 20);
  if (maxW <= 0 || maxH <= 0 || maxW >= 0x80000000 || maxH >= 0x80000000) {
    return null;
  }
  var actlFrames = 0;
  var fctlCount = 0;
  var at = 8;
  var walked = 0;
  for (; walked < _maxBlocks && at + 12 <= b.length; walked++) {
    final len = _be32(b, at);
    if (len >= 0x80000000) break;
    final payload = at + 8;
    final next = payload + len + 4;
    if (next <= at || next > b.length) break;
    if (_starts(b, _iend, at + 4)) break;
    if (_starts(b, _actl, at + 4) && len >= 4) {
      final declared = _be32(b, payload);
      if (declared > actlFrames) actlFrames = declared;
    } else if (_starts(b, _fctl, at + 4) && len >= 12) {
      fctlCount++;
      final fw = _be32(b, payload + 4);
      final fh = _be32(b, payload + 8);
      if (fw > maxW && fw < 0x80000000) maxW = fw;
      if (fh > maxH && fh < 0x80000000) maxH = fh;
    }
    at = next;
  }
  if (walked == _maxBlocks && at + 12 <= b.length) return null;
  final frames = fctlCount > actlFrames
      ? (fctlCount > 0 ? fctlCount : 1)
      : (actlFrames > 0 ? actlFrames : 1);
  return PictureHeader(
    format: PictureFormat.png,
    width: maxW,
    height: maxH,
    frames: frames,
  );
}

PictureHeader? _inspectJpeg(Uint8List b) {
  var width = 0;
  var height = 0;
  // The components of a sequential frame; 0 before it, and for a progressive or lossless one.
  var components = 0;
  var onePass = false;
  var at = 2;
  var walked = 0;
  for (; walked < _maxBlocks && at + 2 <= b.length; walked++) {
    // Bytes that are no marker, and `FF 00`, are passed over as decoders pass over them.
    if (b[at] != 0xff) {
      at = b.indexOf(0xff, at);
      if (at < 0) break;
    }
    while (at < b.length && b[at] == 0xff) {
      at++;
    }
    if (at >= b.length) break;
    final marker = b[at++];
    if (marker == 0x00) continue;
    if (marker == 0xd9) break;
    if (marker == 0xda) {
      // A first scan without every component is followed by more, and all are held while they are read.
      onePass =
          components != 0 && at + 3 <= b.length && b[at + 2] == components;
      break;
    }
    if (marker == 0x01 || (marker >= 0xd0 && marker <= 0xd8)) continue;
    if (at + 2 > b.length) break;
    final len = _be16(b, at);
    if (len < 2) break;
    final isSof =
        marker >= 0xc0 &&
        marker <= 0xcf &&
        marker != 0xc4 &&
        marker != 0xc8 &&
        marker != 0xcc;
    if (isSof && width == 0) {
      if (len < 7 || at + 7 > b.length) return null;
      height = _be16(b, at + 3);
      width = _be16(b, at + 5);
      if (width <= 0 || height <= 0) return null;
      final sequential = marker == 0xc0 || marker == 0xc1 || marker == 0xc9;
      if (sequential && len >= 8 && at + 8 <= b.length) components = b[at + 7];
    }
    at += len;
  }
  if (width == 0) return null;
  return PictureHeader(
    format: PictureFormat.jpeg,
    width: width,
    height: height,
    onePass: onePass,
  );
}

PictureHeader? _inspectGif(Uint8List b) {
  if (b.length < 10) return null;
  var maxW = _le16(b, 6);
  var maxH = _le16(b, 8);
  var frames = 0;
  if (b.length >= 13) {
    final packed = b[10];
    var at = 13;
    if ((packed & 0x80) != 0) {
      at += 3 * (1 << ((packed & 0x07) + 1));
    }
    var walked = 0;
    for (; walked < _maxBlocks && at < b.length; walked++) {
      final block = b[at++];
      if (block == 0x3b) break;
      if (block == 0x00) continue;
      if (block == 0x21) {
        if (at >= b.length) break;
        at++;
        at = _skipGifSubBlocks(b, at);
      } else if (block == 0x2c) {
        if (at + 9 > b.length) break;
        final fw = _le16(b, at + 4);
        final fh = _le16(b, at + 6);
        final fPacked = b[at + 8];
        at += 9;
        frames++;
        if (fw > maxW) maxW = fw;
        if (fh > maxH) maxH = fh;
        if ((fPacked & 0x80) != 0) {
          at += 3 * (1 << ((fPacked & 0x07) + 1));
        }
        if (at >= b.length) break;
        at++; // LZW minimum code size.
        at = _skipGifSubBlocks(b, at);
      } else {
        break;
      }
    }
    if (walked == _maxBlocks && at < b.length) return null;
  }
  if (maxW <= 0 || maxH <= 0) return null;
  final count = frames > 0 ? frames : 1;
  return PictureHeader(
    format: PictureFormat.gif,
    width: maxW,
    height: maxH,
    frames: count,
  );
}

int _skipGifSubBlocks(Uint8List b, int at) {
  while (at < b.length) {
    final len = b[at++];
    if (len == 0) break;
    at += len;
  }
  return at;
}

PictureHeader? _inspectWebp(Uint8List b) {
  if (b.length < 20) return null;
  if (_starts(b, _vp8, 12)) {
    if (b.length < 30) return null;
    if ((b[20] & 0x01) != 0 || !_starts(b, _vp8Start, 23)) return null;
    final w = _le16(b, 26) & 0x3fff;
    final h = _le16(b, 28) & 0x3fff;
    if (w <= 0 || h <= 0) return null;
    return PictureHeader(format: PictureFormat.webp, width: w, height: h);
  }
  if (_starts(b, _vp8l, 12)) {
    if (b.length < 25 || b[20] != 0x2f) return null;
    final bits = _le32(b, 21);
    final w = (bits & 0x3fff) + 1;
    final h = ((bits >> 14) & 0x3fff) + 1;
    return PictureHeader(format: PictureFormat.webp, width: w, height: h);
  }
  if (_starts(b, _vp8x, 12)) {
    if (b.length < 30) return null;
    final vp8xSize = _le32(b, 16);
    if (vp8xSize < 10) return null;
    var maxW = _le24(b, 24) + 1;
    var maxH = _le24(b, 27) + 1;
    var frames = 0;
    var at = 20 + vp8xSize + (vp8xSize & 1);
    var walked = 0;
    for (; walked < _maxBlocks && at + 8 <= b.length; walked++) {
      final size = _le32(b, at + 4);
      final payload = at + 8;
      if (_starts(b, _anmf, at) && size >= 16 && payload + 16 <= b.length) {
        frames++;
        final fw = _le24(b, payload + 6) + 1;
        final fh = _le24(b, payload + 9) + 1;
        if (fw > maxW) maxW = fw;
        if (fh > maxH) maxH = fh;
      } else if (_starts(b, _vp8, at) &&
          size >= 10 &&
          payload + 10 <= b.length &&
          (b[payload] & 0x01) == 0 &&
          _starts(b, _vp8Start, payload + 3)) {
        final fw = _le16(b, payload + 6) & 0x3fff;
        final fh = _le16(b, payload + 8) & 0x3fff;
        if (fw > maxW) maxW = fw;
        if (fh > maxH) maxH = fh;
      } else if (_starts(b, _vp8l, at) &&
          size >= 5 &&
          payload + 5 <= b.length &&
          b[payload] == 0x2f) {
        final bits = _le32(b, payload + 1);
        final fw = (bits & 0x3fff) + 1;
        final fh = ((bits >> 14) & 0x3fff) + 1;
        if (fw > maxW) maxW = fw;
        if (fh > maxH) maxH = fh;
      }
      final next = payload + size + (size & 1);
      if (next <= at || next > b.length) break;
      at = next;
    }
    if (walked == _maxBlocks && at + 8 <= b.length) return null;
    final count = frames > 0 ? frames : 1;
    return PictureHeader(
      format: PictureFormat.webp,
      width: maxW,
      height: maxH,
      frames: count,
    );
  }
  return null;
}

PictureHeader? _inspectBmp(Uint8List b) {
  if (b.length < 26) return null;
  final dibSize = _le32(b, 14);
  int width;
  int height;
  if (dibSize == 12) {
    width = _le16(b, 18);
    height = _le16(b, 20);
  } else if (dibSize >= 40) {
    width = _le32Signed(b, 18);
    final rawHeight = _le32Signed(b, 22);
    height = rawHeight < 0 ? -rawHeight : rawHeight;
  } else {
    return null;
  }
  if (width <= 0 || height <= 0) return null;
  return PictureHeader(format: PictureFormat.bmp, width: width, height: height);
}

const _ftyp = [0x66, 0x74, 0x79, 0x70];

const _heifBrands = {
  'avif', 'avis', 'heic', 'heix', 'heim', 'heis', //
  'hevc', 'hevx', 'hevm', 'hevs', 'mif1', 'msf1', 'miaf',
};

// Real files nest six deep.
const _maxDepth = 8;

/// Whether [b] opens as an ISO base media file of a still or a sequence, by its major or a compatible brand.
bool _isHeif(Uint8List b) {
  if (b.length < 12 || !_starts(b, _ftyp, 4)) return false;
  var end = _be32(b, 0);
  if (end < 12 || end > b.length) end = b.length;
  for (var at = 8; at + 4 <= end && at < 264; at += 4) {
    // The minor version stands between the major brand and the others.
    if (at != 12 && _heifBrands.contains(String.fromCharCodes(b, at, at + 4))) {
      return true;
    }
  }
  return false;
}

/// The largest size any `ispe`, track or sample entry of [b] says, and the most samples of a track.
PictureHeader? _inspectHeif(Uint8List b) {
  var width = 0;
  var height = 0;
  var frames = 1;
  var walked = 0;

  void atLeast(int w, int h) {
    if (w > width) width = w;
    if (h > height) height = h;
  }

  // False where the boxes cannot all be read.
  bool walk(int from, int to, int depth) {
    if (depth > _maxDepth) return false;
    var at = from;
    while (at + 8 <= to) {
      if (++walked > _maxBlocks) return false;
      var size = _be32(b, at);
      var head = 8;
      if (size == 1) {
        if (at + 16 > to || _be32(b, at + 8) != 0) return false;
        size = _be32(b, at + 12);
        head = 16;
      } else if (size == 0) {
        size = to - at;
      }
      if (size < head) return false;
      final cut = size > to - at;
      final end = cut ? to : at + size;
      final type = String.fromCharCodes(b, at + 4, at + 8);
      final body = at + head;
      switch (type) {
        case 'moov' || 'trak' || 'mdia' || 'minf' || 'stbl' || 'iprp' || 'ipco':
          if (!walk(body, end, depth + 1)) return false;
        case 'meta':
          if (body + 4 > end || !walk(body + 4, end, depth + 1)) return false;
        case 'stsd':
          if (body + 8 > end || !walk(body + 8, end, depth + 1)) return false;
        case 'av01' || 'hvc1' || 'hev1':
          if (at + 36 > end) return false;
          atLeast(_be16(b, at + 32), _be16(b, at + 34));
        case 'ispe':
          if (body + 12 > end) return false;
          atLeast(_be32(b, body + 4), _be32(b, body + 8));
        case 'tkhd':
          // Its last two fields, in 16.16.
          if (cut || end - 8 < body) return false;
          atLeast(_be32(b, end - 8) >> 16, _be32(b, end - 4) >> 16);
        case 'stsz' || 'stz2':
          if (body + 12 > end) return false;
          final samples = _be32(b, body + 8);
          if (samples > frames) frames = samples;
      }
      at = end;
    }
    return true;
  }

  if (!walk(0, b.length, 0) || width <= 0 || height <= 0) return null;
  return PictureHeader(
    format: PictureFormat.heif,
    width: width,
    height: height,
    frames: frames,
  );
}
