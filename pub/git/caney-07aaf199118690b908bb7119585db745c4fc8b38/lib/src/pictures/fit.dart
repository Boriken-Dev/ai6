// A picture a person gave, made small enough to send, and which of their files are pictures.
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import '../files/window_file.dart';
import '../shell/shell_words.dart';
import 'checks.dart';
import 'header.dart';
import 'jpeg_stub.dart' if (dart.library.js_interop) 'jpeg_web.dart';
import 'limits.dart';
import 'metadata.dart';
import 'provider.dart';

/// What [fitPicture] came back with.
sealed class FitAnswer {}

/// A picture within what was asked.
final class FittedPicture implements FitAnswer {
  const FittedPicture._(this.bytes, this.type, this.width, this.height);

  /// The source's own list where it fitted already and there was nothing to take out.
  final Uint8List bytes;

  /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
  final String type;

  /// As it is drawn: a photograph's EXIF has been taken into account.
  final int width, height;

  @override
  String toString() =>
      'FittedPicture($type, ${width}x$height, ${bytes.length} bytes)';
}

/// Why there is no picture.
enum PictureUnfit implements FitAnswer {
  /// The bytes are no picture that can be read.
  notAPicture,

  /// Over the [PictureLimits] given, so it was not decoded.
  tooLargeToOpen,

  /// Over the bytes asked for however small it was made.
  tooLargeToFit;

  /// One sentence for the person, through [ShellWords].
  String message(BuildContext context) {
    final words = ShellWords.of(context);
    return switch (this) {
      notAPicture => words.pictureNotAPicture,
      tooLargeToOpen => words.pictureTooLargeToOpen,
      tooLargeToFit => words.pictureDoesNotFit,
    };
  }
}

/// The forms a picture is handed on in as it is.
const _kept = {'image/png', 'image/jpeg', 'image/gif', 'image/webp'};

/// A longest edge under which a picture is not shrunk to make its bytes fit: it would show too little.
const _least = 256;

/// [bytes] as a picture of at most [maxBytes] and [maxEdge] pixels on its longest side: the source where it is one
/// already, else scaled down, its shape kept. Its metadata, a photograph's place among it, is taken out unless
/// [keepMetadata], which gives a source that fits as it is. With [upright], for a receiver that does not heed an EXIF
/// orientation, one that is turned by it is written anew, turned. See `AGENTS.md` beside this file for what comes out.
Future<FitAnswer> fitPicture(
  Uint8List bytes, {
  required int maxBytes,
  required int maxEdge,
  bool keepMetadata = false,
  bool upright = false,
  PictureLimits limits = const PictureLimits(),
}) {
  if (maxBytes <= 0) throw ArgumentError.value(maxBytes, 'maxBytes');
  if (maxEdge <= 0) throw ArgumentError.value(maxEdge, 'maxEdge');
  return _fit(bytes, maxBytes, maxEdge, keepMetadata, upright, limits);
}

Future<FitAnswer> _fit(
  Uint8List bytes,
  int maxBytes,
  int maxEdge,
  bool keepMetadata,
  bool upright,
  PictureLimits limits,
) async {
  final type = pictureTypeOf(bytes);
  if (type == null) return PictureUnfit.notAPicture;
  if (limits.checkBytes(bytes.length) != null) {
    return PictureUnfit.tooLargeToOpen;
  }
  final header = inspectPictureHeader(bytes);
  if (header == null) {
    if (!limits.allowUnreadSizes) return PictureUnfit.notAPicture;
  } else if (limits.check(
        width: header.width,
        height: header.height,
        frames: header.frames,
      ) !=
      null) {
    return PictureUnfit.tooLargeToOpen;
  }
  final long = header == null ? null : math.max(header.width, header.height);
  final walked = withoutMetadata(bytes);
  final orientation = walked?.orientation ?? 1;
  // Upright, one that cannot be walked is written anew too: it may be turned.
  final anew = upright && (walked == null || orientation > 1);
  if (header != null && long! <= maxEdge && _kept.contains(type) && !anew) {
    // One that cannot be walked has no stripped form, and is written anew.
    final out = keepMetadata ? bytes : walked?.bytes;
    if (out != null && out.length <= maxBytes) {
      var size = (header.width, header.height);
      if (type == 'image/jpeg') {
        if (pictureOnItsSide(bytes)) size = (header.height, header.width);
      } else if (orientation >= 5) {
        size = await _drawnSize(out, long, limits) ?? size;
      }
      return FittedPicture._(out, type, size.$1, size.$2);
    }
  }

  // Every engine turns a JPEG by its EXIF, and only some a PNG or a WebP: those are turned here, from the pixels as
  // they are stored.
  final turn = type == 'image/jpeg' ? 1 : orientation;
  final source = turn > 1
      ? withoutMetadata(bytes, orient: false)!.bytes
      : bytes;
  var edge = math.min(maxEdge, long ?? maxEdge);
  final least = math.min(edge, _least);
  try {
    // One scaled copy at a time: each try decodes straight to its size and is let go before the next.
    while (true) {
      final codec = await decodeSafeBytes(
        bytes: source,
        limits: limits,
        targetWidth: edge,
        targetHeight: edge,
        fit: BoxFit.contain,
        decode: ui.instantiateImageCodecWithSize,
      );
      final ui.Image image;
      try {
        final stored = (await codec.getNextFrame()).image;
        image = turn > 1 ? await _turned(stored, turn) : stored;
      } finally {
        codec.dispose();
      }
      final Uint8List written;
      try {
        final (out, form) = await _write(image, maxBytes, type);
        if (out.length <= maxBytes) {
          return FittedPicture._(out, form, image.width, image.height);
        }
        written = out;
        // What was asked for may be more than there is.
        edge = math.max(image.width, image.height);
      } finally {
        image.dispose();
      }
      if (edge <= least) return PictureUnfit.tooLargeToFit;
      // Bytes go about as pixels do; a little under, and always a fifth smaller at least.
      final guess = (edge * math.sqrt(maxBytes / written.length) * .95).floor();
      edge = math.max(least, math.min(guess, edge * 4 ~/ 5));
    }
  } on PictureFailureException catch (refused) {
    return refused.failure.kind == PictureFailureKind.tooLarge
        ? PictureUnfit.tooLargeToOpen
        : PictureUnfit.notAPicture;
  } on Object {
    return PictureUnfit.notAPicture;
  }
}

/// The size [bytes], of [long] pixels on the longest side, are drawn at: whether an EXIF turns a PNG or a WebP is the
/// engine's to say. Null where it cannot be opened.
Future<(int, int)?> _drawnSize(
  Uint8List bytes,
  int long,
  PictureLimits limits,
) async {
  try {
    final codec = await decodeSafeBytes(
      bytes: bytes,
      limits: limits,
      targetWidth: long,
      targetHeight: long,
      fit: BoxFit.contain,
      decode: ui.instantiateImageCodecWithSize,
    );
    try {
      final image = (await codec.getNextFrame()).image;
      final size = (image.width, image.height);
      image.dispose();
      return size;
    } finally {
      codec.dispose();
    }
  } on Object {
    return null;
  }
}

/// [image] turned and mirrored as the EXIF [orientation], 2 to 8, says. [image] is let go of.
Future<ui.Image> _turned(ui.Image image, int orientation) async {
  final w = image.width.toDouble();
  final h = image.height.toDouble();
  // Where x goes, where y goes, and the move: x' = a x + c y + e, y' = b x + d y + f.
  final (a, b, c, d, e, f) = switch (orientation) {
    2 => (-1.0, 0.0, 0.0, 1.0, w, 0.0),
    3 => (-1.0, 0.0, 0.0, -1.0, w, h),
    4 => (1.0, 0.0, 0.0, -1.0, 0.0, h),
    5 => (0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
    6 => (0.0, 1.0, -1.0, 0.0, h, 0.0),
    7 => (0.0, -1.0, -1.0, 0.0, h, w),
    _ => (0.0, -1.0, 1.0, 0.0, 0.0, w),
  };
  final recorder = ui.PictureRecorder();
  ui.Canvas(recorder)
    ..transform(
      Float64List.fromList([a, b, 0, 0, c, d, 0, 0, 0, 0, 1, 0, e, f, 0, 1]),
    )
    ..drawImage(image, Offset.zero, ui.Paint()..isAntiAlias = false);
  final picture = recorder.endRecording();
  try {
    return orientation >= 5
        ? await picture.toImage(image.height, image.width)
        : await picture.toImage(image.width, image.height);
  } finally {
    picture.dispose();
    image.dispose();
  }
}

/// [image], made of a [source] type, written with its type: the first form within [maxBytes], else the last tried.
Future<(Uint8List, String)> _write(
  ui.Image image,
  int maxBytes,
  String source,
) async {
  Future<Uint8List> bytesAs(ui.ImageByteFormat format) async {
    final data = await image.toByteData(format: format);
    return data!.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes);
  }

  Future<(Uint8List, String)> png() async =>
      (await bytesAs(ui.ImageByteFormat.png), 'image/png');

  // A JPEG stays one where it can: as PNG a photograph is several times its size.
  final photograph = writesJpeg && source == 'image/jpeg';
  (Uint8List, String)? last;
  if (!photograph) {
    last = await png();
    if (last.$1.length <= maxBytes) return last;
  }
  if (writesJpeg) {
    final pixels = await bytesAs(ui.ImageByteFormat.rawRgba);
    // JPEG has no transparency.
    if (photograph || _opaque(pixels)) {
      for (final quality in const [.85, .7]) {
        final jpeg = await writeJpeg(
          pixels,
          image.width,
          image.height,
          quality,
        );
        if (jpeg == null) break;
        last = (jpeg, 'image/jpeg');
        if (jpeg.length <= maxBytes) return last;
      }
    }
  }
  return last ?? await png();
}

bool _opaque(Uint8List rgba) {
  for (var i = 3; i < rgba.length; i += 4) {
    if (rgba[i] != 255) return false;
  }
  return true;
}

/// A picture and the name it goes by.
typedef NamedPicture = ({String name, Uint8List bytes});

/// Which of [files] are pictures, by their first bytes and not by name or type: PNG, JPEG, GIF, WebP, BMP, AVIF and
/// HEIF, each with its bytes; and the names of the others, with why. A file said to be over `limits.maxBytes` is not
/// read. Both in the order of [files].
Future<
  ({
    List<NamedPicture> pictures,
    List<({String name, PictureUnfit why})> others,
  })
>
picturesAmong(
  List<WindowFile> files, {
  PictureLimits limits = const PictureLimits(),
}) async {
  final pictures = <NamedPicture>[];
  final others = <({String name, PictureUnfit why})>[];
  for (final file in files) {
    void not([PictureUnfit why = PictureUnfit.notAPicture]) =>
        others.add((name: file.name, why: why));
    if (limits.checkBytes(file.size ?? 0) != null) {
      not(PictureUnfit.tooLargeToOpen);
      continue;
    }
    try {
      final bytes = await file.readAsBytes();
      if (pictureTypeOf(bytes) == null) {
        not();
      } else {
        pictures.add((name: file.name, bytes: bytes));
      }
    } on Object {
      not();
    }
  }
  return (pictures: pictures, others: others);
}
