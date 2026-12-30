import 'limits.dart';

/// The limits applied. Not exported: an app only says what they are.
extension PictureChecks on PictureLimits {
  /// Why a picture of [width] by [height] and [frames] is over these limits, or null.
  PictureFailure? check({
    required int width,
    required int height,
    int frames = 1,
  }) {
    if (width <= 0 || height <= 0 || frames <= 0) {
      return const PictureFailure(kind: PictureFailureKind.unreadable);
    }
    // Division avoids 64-bit signed integer overflow for huge 32-bit header values.
    if (width > maxWidth ||
        height > maxHeight ||
        frames > maxFrames ||
        height > maxPixels ~/ width) {
      return PictureFailure(
        kind: PictureFailureKind.tooLarge,
        width: width,
        height: height,
        frames: frames,
      );
    }
    return null;
  }

  /// Why [length] encoded bytes are too many, or null.
  PictureFailure? checkBytes(int length) => length > maxBytes
      ? PictureFailure(kind: PictureFailureKind.tooLarge, bytes: length)
      : null;
}
