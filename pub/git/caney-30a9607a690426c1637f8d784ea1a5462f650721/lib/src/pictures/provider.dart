import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'address.dart';
import 'budget.dart';
import 'checks.dart';
import 'fetches.dart';
import 'header.dart';
import 'limits.dart';

/// The size to decode at for a picture of [intrinsicWidth] by [intrinsicHeight] in a box of [maxWidth] by [maxHeight]
/// screen pixels (null: that side does not bound it): its own shape kept, never larger than it is.
ui.TargetImageSize decodeSizeFor({
  required int intrinsicWidth,
  required int intrinsicHeight,
  required int? maxWidth,
  required int? maxHeight,
  required BoxFit fit,
}) {
  const whole = ui.TargetImageSize();
  if (fit == BoxFit.none) return whole;
  final double? byWidth = maxWidth == null ? null : maxWidth / intrinsicWidth;
  final double? byHeight = maxHeight == null
      ? null
      : maxHeight / intrinsicHeight;
  // What covers or fills its box needs both sides; what stays inside it needs the smaller.
  final scale = switch (fit) {
    BoxFit.cover || BoxFit.fill => _either(byWidth, byHeight, math.max),
    BoxFit.fitWidth => byWidth ?? byHeight,
    BoxFit.fitHeight => byHeight ?? byWidth,
    _ => _either(byWidth, byHeight, math.min),
  };
  if (scale == null || scale >= 1) return whole;
  return ui.TargetImageSize(
    width: math.max(1, (intrinsicWidth * scale).round()),
    height: math.max(1, (intrinsicHeight * scale).round()),
  );
}

double? _either(double? a, double? b, double Function(double, double) pick) =>
    a == null || b == null ? a ?? b : pick(a, b);

/// Refuses [bytes] by their header before the engine sees them, then decodes them.
Future<ui.Codec> decodeSafeBytes({
  required Uint8List bytes,
  required PictureLimits limits,
  required int? targetWidth,
  required int? targetHeight,
  required BoxFit fit,
  required ImageDecoderCallback decode,
  void Function(Size full)? measured,
}) async {
  final over = limits.checkBytes(bytes.length);
  if (over != null) throw PictureFailureException(over);
  const unreadable = PictureFailureException(
    PictureFailure(kind: PictureFailureKind.unreadable),
  );
  if (bytes.isEmpty) throw unreadable;

  final header = inspectPictureHeader(bytes);
  if (header != null) {
    final over = limits.check(
      width: header.width,
      height: header.height,
      frames: header.frames,
    );
    if (over != null) throw PictureFailureException(over);
  } else if (!limits.allowUnreadSizes ||
      // A format that is read and could not be is refused all the same, but for an AVIF or HEIF with no size.
      ![null, PictureFormat.heif].contains(pictureFormatOf(bytes))) {
    // A browser decodes before it says a size: what cannot be read here is not handed to it.
    throw unreadable;
  }

  return _decodeGuarded(
    buffer: await ui.ImmutableBuffer.fromUint8List(bytes),
    limits: limits,
    targetWidth: targetWidth,
    targetHeight: targetHeight,
    fit: fit,
    decode: decode,
    measured: measured,
    // A JPEG of one pass takes only what it is shrunk to, except in a browser.
    scaled: !kIsWeb && (header?.onePass ?? false),
    declared: header == null ? null : header.width * header.height,
    opensDecoded:
        kIsWeb ||
        defaultTargetPlatform == TargetPlatform.android &&
            pictureFormatOf(bytes) == PictureFormat.heif,
  );
}

/// Decodes by the engine's own size and frame count, whatever a header said.
Future<ui.Codec> _decodeGuarded({
  required ui.ImmutableBuffer buffer,
  required PictureLimits limits,
  required int? targetWidth,
  required int? targetHeight,
  required BoxFit fit,
  required ImageDecoderCallback decode,
  ui.TargetImageSizeCallback? inner,
  void Function(Size full)? measured,
  bool scaled = false,
  int? declared,
  bool opensDecoded = kIsWeb,
}) async {
  final over = limits.checkBytes(buffer.length);
  if (over != null) {
    buffer.dispose();
    throw PictureFailureException(over);
  }
  var width = 0;
  var height = 0;
  // What a frame takes to decode, for its turn: all there is where nothing says.
  var pixels = 1 << 30;
  Future<ui.Codec> open() => decode(
    buffer,
    getTargetSize: (w, h) {
      final over = limits.check(width: w, height: h);
      if (over != null) throw PictureFailureException(over);
      width = w;
      height = h;
      measured?.call(Size(w.toDouble(), h.toDouble()));
      var size = decodeSizeFor(
        intrinsicWidth: w,
        intrinsicHeight: h,
        maxWidth: targetWidth,
        maxHeight: targetHeight,
        fit: fit,
      );
      if (inner != null) size = _smaller(size, inner(w, h), w, h);
      pixels = scaled ? (size.width ?? w) * (size.height ?? h) : w * h;
      return size;
    },
  );
  final ui.Codec codec;
  try {
    // Where opening decodes (a browser; Android, an AVIF or HEIF), that waits its turn too.
    codec = opensDecoded
        ? await inDecodeTurn(declared ?? pixels, open)
        : await open();
  } on PictureFailureException {
    rethrow;
  } on Object {
    throw const PictureFailureException(
      PictureFailure(kind: PictureFailureKind.unreadable),
    );
  }

  final frames = math.max(1, codec.frameCount);
  final tooMany = width > 0
      ? limits.check(width: width, height: height, frames: frames)
      : frames > limits.maxFrames
      ? PictureFailure(kind: PictureFailureKind.tooLarge, frames: frames)
      : null;
  if (tooMany != null) {
    codec.dispose();
    throw PictureFailureException(tooMany);
  }
  return TurnCodec(codec, pixels);
}

/// Of two sizes asked of a [width] by [height] picture, the one of fewer pixels.
ui.TargetImageSize _smaller(
  ui.TargetImageSize a,
  ui.TargetImageSize b,
  int width,
  int height,
) {
  // A side not said follows the other.
  double pixels(ui.TargetImageSize size) => switch ((size.width, size.height)) {
    (final w?, final h?) => w * h.toDouble(),
    (final w?, null) => w * (w * height / width),
    (null, final h?) => h * (h * width / height),
    _ => width * height.toDouble(),
  };
  return pixels(a) <= pixels(b) ? a : b;
}

/// The bytes of a `data:image/*` address, refused by their length before they are decoded from the text.
Uint8List decodeDataPictureAddress(String address, PictureLimits limits) {
  final least = dataPictureBytes(address);
  final over = least > maxDataPictureBytes
      ? PictureFailure(kind: PictureFailureKind.tooLarge, bytes: least)
      : limits.checkBytes(least);
  if (over != null) throw PictureFailureException(over);
  try {
    return UriData.parse(address).contentAsBytes();
  } on Object {
    throw const PictureFailureException(
      PictureFailure(kind: PictureFailureKind.unreadable),
    );
  }
}

/// A `data:` address in the image cache: two hashes of its text and its length, so the cache holds none of it.
@immutable
final class _DataKey {
  _DataKey(String text, this.ask)
    : first = text.hashCode,
      second = _fnv(text),
      length = text.length;

  final int first, second, length;
  final PictureAsk ask;

  @override
  bool operator ==(Object other) =>
      other is _DataKey &&
      other.first == first &&
      other.second == second &&
      other.length == length &&
      other.ask == ask;

  @override
  int get hashCode => Object.hash(first, second, length, ask);
}

// FNV-1a, its multiplication by 0x01000193 in two parts that a browser's numbers hold exactly.
int _fnv(String text) {
  var hash = 0x811c9dc5;
  for (var i = 0; i < text.length; i++) {
    final mixed = hash ^ text.codeUnitAt(i);
    hash = (mixed * 0x193 + ((mixed << 24) & 0xffffffff)) & 0xffffffff;
  }
  return hash;
}

/// What a decode was asked for; two widgets that ask the same share it.
@immutable
final class PictureAsk {
  const PictureAsk(this.limits, this.width, this.height, this.fit);

  final PictureLimits limits;

  /// The box in screen pixels, by steps; null: that side does not bound it.
  final int? width, height;
  final BoxFit fit;

  @override
  bool operator ==(Object other) =>
      other is PictureAsk &&
      other.limits == limits &&
      other.width == width &&
      other.height == height &&
      other.fit == fit;

  @override
  int get hashCode => Object.hash(limits, width, height, fit);
}

/// A picture of [bytes], by the same list object.
@immutable
final class SafeBytesPictureProvider
    extends ImageProvider<SafeBytesPictureProvider> {
  const SafeBytesPictureProvider(this.bytes, this.ask);

  final Uint8List bytes;
  final PictureAsk ask;

  @override
  Future<SafeBytesPictureProvider> obtainKey(
    ImageConfiguration configuration,
  ) => SynchronousFuture(this);

  @override
  ImageStreamCompleter loadImage(
    SafeBytesPictureProvider key,
    ImageDecoderCallback decode,
  ) {
    late final ImageStreamCompleter completer;
    return completer = _completer(
      key,
      decodeSafeBytes(
        bytes: key.bytes,
        limits: key.ask.limits,
        targetWidth: key.ask.width,
        targetHeight: key.ask.height,
        fit: key.ask.fit,
        decode: decode,
        measured: (full) => _fullSize[completer] = full,
      ),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is SafeBytesPictureProvider &&
      identical(other.bytes, bytes) &&
      other.ask == ask;

  @override
  int get hashCode => Object.hash(identityHashCode(bytes), ask);

  @override
  String toString() => 'SafeBytesPictureProvider(${bytes.length} bytes)';
}

/// A picture at a validated address. Its headers and its query are in no `toString`, label or error.
@immutable
final class SafeAddressPictureProvider extends ImageProvider<Object> {
  const SafeAddressPictureProvider({
    required this.address,
    required this.headers,
    required this.fetch,
    required this.want,
    required this.ask,
  });

  final ParsedPictureAddress address;
  final Map<String, String> headers;
  final PictureFetcher? fetch;

  /// Whose request gets the bytes; null for a `data:` address.
  final PictureWant? want;
  final PictureAsk ask;

  @override
  Future<Object> obtainKey(ImageConfiguration configuration) =>
      SynchronousFuture<Object>(
        address.isData ? _DataKey(address.data!, ask) : this,
      );

  @override
  ImageStreamCompleter loadImage(Object key, ImageDecoderCallback decode) {
    late final ImageStreamCompleter completer;
    return completer = _completer(key, _load(key, decode, () => completer));
  }

  Future<ui.Codec> _load(
    Object key,
    ImageDecoderCallback decode,
    ImageStreamCompleter Function() completer,
  ) async {
    final Uint8List bytes;
    if (address.isData) {
      bytes = decodeDataPictureAddress(address.data!, ask.limits);
    } else {
      bytes = await want!.fetch.bytes(key);
    }
    return decodeSafeBytes(
      bytes: bytes,
      limits: ask.limits,
      targetWidth: ask.width,
      targetHeight: ask.height,
      fit: ask.fit,
      decode: decode,
      measured: (full) => _fullSize[completer()] = full,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is SafeAddressPictureProvider &&
      other.address.uri == address.uri &&
      mapEquals(other.headers, headers) &&
      other.fetch == fetch &&
      other.ask == ask;

  @override
  int get hashCode => Object.hash(
    address.uri,
    Object.hashAllUnordered(
      headers.entries.map((e) => Object.hash(e.key, e.value)),
    ),
    fetch,
    ask,
  );

  @override
  String toString() =>
      'SafeAddressPictureProvider(${redactPictureAddress(address.uri)})';
}

/// Whether the bytes of [provider] can be read here, and so their header.
bool readsPictureBytes(ImageProvider provider) =>
    provider is MemoryImage ||
    provider is NetworkImage ||
    provider is FileImage ||
    provider is AssetBundleImageProvider;

/// The want for a `NetworkImage`'s address, which this part fetches itself; null for any other.
PictureWant? networkPictureWant(ImageProvider provider, PictureLimits limits) {
  if (provider is! NetworkImage) return null;
  final uri = Uri.tryParse(provider.url);
  if (uri == null) return null;
  return PictureWant(
    kIsWeb ? Uri.base.resolveUri(uri) : uri,
    headers: provider.headers ?? const {},
    fetch: null,
    limits: limits,
  );
}

/// Any [ImageProvider], its decode held to the limits and the box. The bytes of memory, a file, an asset and a
/// `NetworkImage` are read here and held to their header first; another provider only to what the engine says, and
/// one that makes its images without the engine's decode callback to nothing.
@immutable
final class SafeWrappedPictureProvider extends ImageProvider<Object> {
  const SafeWrappedPictureProvider(this.provider, this.ask, {this.want});

  final ImageProvider provider;
  final PictureAsk ask;

  /// Whose request gets a `NetworkImage`'s bytes.
  final PictureWant? want;

  @override
  Future<Object> obtainKey(ImageConfiguration configuration) {
    // The key of a synchronous provider stays synchronous, so a decoded picture is drawn at once.
    Object? now;
    // A provider's words may hold its address or its headers: a key that fails is a load that fails, told by this part.
    Object failed() => now = _WrappedKey(_NoKey(), ask);
    final Future<Object> later;
    try {
      later = provider
          .obtainKey(configuration)
          .then<Object>(
            (of) => now = _WrappedKey(of, ask),
            onError: (Object _) => failed(),
          );
    } on Object {
      return SynchronousFuture<Object>(failed());
    }
    final key = now;
    return key == null ? later : SynchronousFuture<Object>(key);
  }

  static const _failed = PictureFailureException(
    PictureFailure(kind: PictureFailureKind.loadFailed),
  );

  @override
  ImageStreamCompleter loadImage(Object key, ImageDecoderCallback decode) {
    final of = (key as _WrappedKey).inner;
    if (of is _NoKey) return _completer(key, Future.error(_failed));
    late final ImageStreamCompleter completer;
    if (!readsPictureBytes(provider)) {
      completer = provider.loadImage(
        of,
        (buffer, {getTargetSize}) => _decodeGuarded(
          buffer: buffer,
          limits: ask.limits,
          targetWidth: ask.width,
          targetHeight: ask.height,
          fit: ask.fit,
          decode: decode,
          inner: getTargetSize,
          measured: (full) => _fullSize[completer] = full,
        ),
      );
      _evictOnError(completer, key);
      return completer;
    }
    Future<ui.Codec> load() async => decodeSafeBytes(
      bytes: await _read(of),
      limits: ask.limits,
      targetWidth: ask.width,
      targetHeight: ask.height,
      fit: ask.fit,
      decode: decode,
      measured: (full) => _fullSize[completer] = full,
    );

    return completer = _completer(
      key,
      load(),
      scale: switch (provider) {
        MemoryImage(:final scale) => scale,
        FileImage(:final scale) => scale,
        NetworkImage(:final scale) => scale,
        _ => of is AssetBundleImageKey ? of.scale : 1,
      },
    );
  }

  Future<Uint8List> _read(Object key) async {
    final of = provider;
    if (of is MemoryImage) return of.bytes;
    // A `NetworkImage` whose address is none has no want.
    if (of is NetworkImage) {
      return want == null ? throw _failed : want!.fetch.bytes(key);
    }
    try {
      if (of is FileImage) {
        final over = ask.limits.checkBytes(await of.file.length());
        if (over != null) throw PictureFailureException(over);
        return await of.file.readAsBytes();
      }
      final asset = key as AssetBundleImageKey;
      return Uint8List.sublistView(await asset.bundle.load(asset.name));
    } on PictureFailureException {
      rethrow;
    } on Object {
      throw _failed;
    }
  }

  @override
  bool operator ==(Object other) =>
      other is SafeWrappedPictureProvider &&
      other.provider == provider &&
      other.ask == ask;

  @override
  int get hashCode => Object.hash(provider, ask);

  // Not the provider's own words: a `NetworkImage`'s hold its address and headers.
  @override
  String toString() => 'SafeWrappedPictureProvider(${provider.runtimeType})';
}

@immutable
final class _WrappedKey {
  const _WrappedKey(this.inner, this.ask);

  final Object inner;
  final PictureAsk ask;

  @override
  bool operator ==(Object other) =>
      other is _WrappedKey && other.inner == inner && other.ask == ask;

  @override
  int get hashCode => Object.hash(inner, ask);
}

/// The key of a provider that gave none: each its own.
final class _NoKey {}

/// The size of the whole picture a completer decodes, once the engine has said it.
final _fullSize = Expando<Size>();

Size? fullPictureSize(ImageStreamCompleter completer) => _fullSize[completer];

ImageStreamCompleter _completer(
  Object key,
  Future<ui.Codec> codec, {
  double scale = 1,
}) {
  final completer = MultiFrameImageStreamCompleter(codec: codec, scale: scale);
  _evictOnError(completer, key);
  return completer;
}

/// A failure is not kept in the image cache, and is told to nobody's log when its widget is gone.
void _evictOnError(ImageStreamCompleter completer, Object key) {
  completer.addEphemeralErrorListener((Object _, StackTrace? _) {
    scheduleMicrotask(() => PaintingBinding.instance.imageCache.evict(key));
  });
}
