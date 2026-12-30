import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'address.dart';
import 'box.dart';
import 'fetches.dart';
import 'limits.dart';
import 'near.dart';
import 'provider.dart';
import 'steps.dart';
import 'watch.dart';
import 'web_element_stub.dart'
    if (dart.library.js_interop) 'web_element_web.dart';

/// What [AppPicture.address] does in a browser with another server's picture that the page may not read (CORS).
enum PictureWebMode {
  /// Fails, with [PictureFailure.corsBlocked].
  decodeOnly,

  /// Shows it in an `<img>` element, where no headers and no fetcher of the app's are set. Its size is checked against
  /// [PictureLimits] only once the browser has it, and its frames and bytes are not.
  elementFallback,
}

enum _SourceKind { address, bytes, provider }

/// Has a test take the element's way after any failure, outside a browser too.
@visibleForTesting
bool debugPictureElement = false;

/// A picture from an address, bytes or any [ImageProvider], refused when too large to decode and decoded no larger
/// than it is drawn.
///
/// Its size is its box, never the picture's: [width] and [height], else all the constraints give; a side with neither
/// takes the other's, else 48. Nothing is fetched before the box is shown and within [preloadMargin] of the screen.
class AppPicture extends StatefulWidget {
  /// The picture at [address]: `http`, `https`, `data:image/*` (not SVG), on the web a path of the app's own server, or
  /// what [allowsAlso] takes (give [fetch] for a scheme of the app's own). Null or blank shows [empty].
  ///
  /// [headers] go with the request and no further than the address's own scheme, host and port. Give [fetch] and
  /// [allowsAlso] as the same function each time (a method, not a closure in `build`), so what was decoded is found.
  const AppPicture.address(
    String? address, {
    super.key,
    this._headers,
    this._allowsAlso,
    this._fetch,
    this._webMode = PictureWebMode.decodeOnly,
    this.width,
    this.height,
    this.fit = BoxFit.contain,
    this.alignment = AlignmentDirectional.center,
    this.matchTextDirection = false,
    this.filterQuality = FilterQuality.medium,
    this.limits = const PictureLimits(),
    this.animate = true,
    this.plate,
    this.platePadding = EdgeInsets.zero,
    this.label,
    this.empty,
    this.loading,
    this.failed,
    this.preloadMargin = 250,
  }) : _kind = _SourceKind.address,
       _address = address,
       _bytes = null,
       _provider = null,
       assert(preloadMargin >= 0);

  /// The picture in [bytes]. Keep the same list object from one build to the next: another one is another picture.
  const AppPicture.bytes(
    Uint8List? bytes, {
    super.key,
    this.width,
    this.height,
    this.fit = BoxFit.contain,
    this.alignment = AlignmentDirectional.center,
    this.matchTextDirection = false,
    this.filterQuality = FilterQuality.medium,
    this.limits = const PictureLimits(),
    this.animate = true,
    this.plate,
    this.platePadding = EdgeInsets.zero,
    this.label,
    this.empty,
    this.loading,
    this.failed,
    this.preloadMargin = 250,
  }) : _kind = _SourceKind.bytes,
       _address = null,
       _headers = null,
       _allowsAlso = null,
       _fetch = null,
       _webMode = PictureWebMode.decodeOnly,
       _bytes = bytes,
       _provider = null,
       assert(preloadMargin >= 0);

  /// The picture of [image], which the app vouches for: no rule of addresses applies to it.
  const AppPicture.provider(
    ImageProvider? image, {
    super.key,
    this.width,
    this.height,
    this.fit = BoxFit.contain,
    this.alignment = AlignmentDirectional.center,
    this.matchTextDirection = false,
    this.filterQuality = FilterQuality.medium,
    this.limits = const PictureLimits(),
    this.animate = true,
    this.plate,
    this.platePadding = EdgeInsets.zero,
    this.label,
    this.empty,
    this.loading,
    this.failed,
    this.preloadMargin = 250,
  }) : _kind = _SourceKind.provider,
       _address = null,
       _headers = null,
       _allowsAlso = null,
       _fetch = null,
       _webMode = PictureWebMode.decodeOnly,
       _bytes = null,
       _provider = image,
       assert(preloadMargin >= 0);

  final _SourceKind _kind;
  final String? _address;
  final Map<String, String>? _headers;
  final bool Function(Uri address)? _allowsAlso;
  final PictureFetcher? _fetch;
  final PictureWebMode _webMode;
  final Uint8List? _bytes;
  final ImageProvider? _provider;

  /// The width in logical pixels; null: what the constraints give.
  final double? width;

  /// The height in logical pixels; null: what the constraints give.
  final double? height;

  final BoxFit fit;
  final AlignmentGeometry alignment;

  /// Whether the picture is mirrored where text runs right to left (an arrow drawn for left to right).
  final bool matchTextDirection;

  final FilterQuality filterQuality;
  final PictureLimits limits;

  /// Whether an animation plays; false keeps its first frame, as does the system's "no animations".
  final bool animate;

  /// Drawn behind the picture, over the whole box, once the picture is there: none while it loads, nor where it fails.
  final Decoration? plate;

  /// How much of the box [plate] keeps around the picture. Without a plate there is none.
  final EdgeInsetsGeometry platePadding;

  /// What a screen reader says. Null or empty: decoration, not read out.
  final String? label;

  /// Stands where there is no picture to show: a null or blank address, null bytes or provider.
  final Widget? empty;

  /// Stands there until the picture is.
  final Widget? loading;

  /// Stands there when the picture is refused or does not load. It is not tried again until the source changes.
  final Widget Function(BuildContext context, PictureFailure failure)? failed;

  /// How far outside the screen, or the scrolled view, a picture is fetched already, in logical pixels.
  final double preloadMargin;

  @override
  State<AppPicture> createState() => _AppPictureState();

  @override
  void debugFillProperties(DiagnosticPropertiesBuilder properties) {
    super.debugFillProperties(properties);
    properties.add(EnumProperty<_SourceKind>('source', _kind));
    // No headers, no query and nothing of a `data:` address's content.
    if (_address != null) {
      final String said;
      if (isDataPictureAddress(_address)) {
        said = 'data:image';
      } else {
        final parsed = Uri.tryParse(_address);
        said = parsed == null ? '<invalid>' : redactPictureAddress(parsed);
      }
      properties.add(StringProperty('address', said));
    }
    properties
      ..add(DoubleProperty('width', width, defaultValue: null))
      ..add(DoubleProperty('height', height, defaultValue: null))
      ..add(EnumProperty<BoxFit>('fit', fit));
  }
}

class _AppPictureState extends State<AppPicture> implements PictureWatched {
  ParsedPictureAddress? _parsed;
  bool _hasSource = false;
  PictureFailure? _failure;

  /// Once near the screen, it stays fetched.
  bool _near = false;
  bool _resolving = false;
  PicturePlace _place = PicturePlace.away;

  Size _box = Size.zero;
  double _ratio = 1;
  bool _ticking = true;
  bool _still = false;

  /// Frames from the stream in hand: a second one is an animation, which stands still out of sight.
  int _frames = 0;
  bool _inSight = true;

  /// The box in screen pixels, by steps.
  int? _stepW, _stepH;

  /// What the stream in hand was asked for, and whether its frame is all the picture there is.
  PictureAsk? _asked;
  bool _whole = false;

  /// This widget's share of the request for its address.
  PictureWant? _want;
  ImageStream? _stream;
  bool _listening = false;
  ImageStreamCompleterHandle? _resting;
  ImageInfo? _image;

  /// The scale that draws [_image] as large as the whole picture at its own.
  double _scale = 1;

  bool _element = false;
  bool _elementShown = false;

  late final ImageStreamListener _listener = ImageStreamListener(
    _handleFrame,
    onError: _handleError,
    reportErrors: false,
  );

  bool get _wanted => _hasSource && _failure == null && !_element;

  @override
  void initState() {
    super.initState();
    _syncSource();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _ratio = MediaQuery.maybeDevicePixelRatioOf(context) ?? 1;
    final still = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final changed = still != _still;
    _still = still;
    if (changed && _image != null) {
      if (still) {
        _stopStream();
      } else {
        _asked = null;
        _scheduleResolve();
      }
    }
    _ticking = TickerMode.valuesOf(context).enabled;
    if (_ticking) {
      if (_inSight) _listen();
    } else if (_image != null) {
      _rest();
    }
    _step();
    _watch();
  }

  @override
  void didUpdateWidget(AppPicture old) {
    super.didUpdateWidget(old);
    final headers = !mapEquals(old._headers, widget._headers);
    // [AppPicture._fetch] and [AppPicture._allowsAlso] are not the source: a closure made in `build` is new each time.
    final changed =
        old._kind != widget._kind ||
        old._address != widget._address ||
        old._webMode != widget._webMode ||
        !identical(old._bytes, widget._bytes) ||
        old._provider != widget._provider ||
        old.limits != widget.limits ||
        old.animate != widget.animate;
    if (changed || (headers && _image == null)) {
      _reset();
      _syncSource();
      _step();
      _scheduleResolve();
      _watch();
    } else {
      // What is drawn stays; the next request has the new headers. One on its way is asked for again.
      if (headers) {
        final pending = _want?.fetch.isPending ?? false;
        _drop();
        if (pending) _asked = null;
        if (pending) _scheduleResolve();
      }
      if (old.fit != widget.fit) _scheduleResolve();
    }
  }

  @override
  void dispose() {
    PictureWatch.remove(this);
    _stopStream();
    _image?.dispose();
    _drop();
    super.dispose();
  }

  void _drop() {
    _want?.release();
    _want = null;
  }

  void _syncSource() {
    _parsed = null;
    switch (widget._kind) {
      case _SourceKind.address:
        final raw = widget._address;
        _hasSource = raw != null && raw.trim().isNotEmpty;
        if (!_hasSource) return;
        _parsed = parsePictureAddress(raw!, allowsAlso: widget._allowsAlso);
        if (_parsed == null) {
          _failure = const PictureFailure(
            kind: PictureFailureKind.refusedAddress,
          );
        }
      case _SourceKind.bytes:
        _hasSource = widget._bytes != null;
      case _SourceKind.provider:
        _hasSource = widget._provider != null;
    }
  }

  void _reset() {
    _stopStream();
    _image?.dispose();
    _image = null;
    _drop();
    _asked = null;
    _whole = false;
    _failure = null;
    _element = false;
    _elementShown = false;
  }

  /// Looked at after each frame, whatever moved, until the box is near the screen and what it asked for is here.
  void _watch() {
    if (_wanted && (!_near || (_want?.fetch.isPending ?? false)) || _animated) {
      PictureWatch.add(this);
    } else {
      PictureWatch.remove(this);
    }
  }

  bool get _animated => _frames > 1 && _stream != null;

  @override
  PicturePlace look() => placeOfPicture(context, widget.preloadMargin);

  @override
  void saw(PicturePlace place) {
    if (!mounted) return;
    _place = place;
    _want?.place = place.index;
    if (!_near && place != PicturePlace.away) {
      // A fling passes a picture by: one more frame, to ask again.
      if (Scrollable.recommendDeferredLoadingForContext(context)) {
        WidgetsBinding.instance.scheduleFrame();
        return;
      }
      _near = true;
      _resolve();
    }
    final inSight = place == PicturePlace.shown;
    if (_animated && inSight != _inSight) {
      _inSight = inSight;
      if (!inSight) {
        _rest();
      } else if (_ticking) {
        _listen();
      }
    }
    _watch();
  }

  /// Told from layout.
  void _sized(Size size) {
    if (size == _box) return;
    _box = size;
    _step();
    if (_element) {
      scheduleMicrotask(() {
        if (mounted) setState(() {});
      });
    }
  }

  void _step() {
    if (_box.isEmpty) return;
    // Not under one pixel a point: a picture drawn at its own size would shrink with the screen's.
    final ratio = math.max(1.0, _ratio);
    int next(int? current, double side, int most) {
      final needed = pictureStep(side * ratio, max: most);
      // Larger as soon as it is needed; smaller only at half, so dragging about a step decodes once.
      return current == null || needed > current || needed * 2 <= current
          ? needed
          : current;
    }

    final width = next(_stepW, _box.width, widget.limits.maxWidth);
    final height = next(_stepH, _box.height, widget.limits.maxHeight);
    if (width == _stepW && height == _stepH) return;
    _stepW = width;
    _stepH = height;
    _scheduleResolve();
  }

  void _scheduleResolve() {
    if (_resolving || !_near || !_wanted) return;
    _resolving = true;
    scheduleMicrotask(() {
      _resolving = false;
      if (mounted) _resolve();
    });
  }

  ImageProvider? _providerFor(PictureAsk ask) => switch (widget._kind) {
    _SourceKind.address =>
      _parsed == null
          ? null
          : SafeAddressPictureProvider(
              address: _parsed!,
              headers: widget._headers ?? const {},
              fetch: widget._fetch,
              want: _parsed!.isData ? null : (_want ??= _newWant()),
              ask: ask,
            ),
    _SourceKind.bytes =>
      widget._bytes == null
          ? null
          : SafeBytesPictureProvider(widget._bytes!, ask),
    _SourceKind.provider =>
      widget._provider == null
          ? null
          : SafeWrappedPictureProvider(
              widget._provider!,
              ask,
              want: _want ??= networkPictureWant(widget._provider!, ask.limits)
                ?..place = _place.index,
            ),
  };

  PictureWant _newWant() => PictureWant(
    _parsed!.uri,
    headers: widget._headers ?? const {},
    fetch: widget._fetch,
    limits: widget.limits,
  )..place = _place.index;

  /// Never called while building: a frame already decoded arrives at once and is set as state.
  void _resolve() {
    final width = _stepW;
    final height = _stepH;
    if (!_near || !_wanted || width == null || height == null) return;
    final ask = PictureAsk(widget.limits, width, height, widget.fit);
    final asked = _asked;
    if (asked != null && (_stream != null || _image != null)) {
      if (ask == asked) return;
      // There is no more of it to decode.
      if (_whole &&
          ask.fit == asked.fit &&
          width >= asked.width! &&
          height >= asked.height!) {
        return;
      }
    }
    final provider = _providerFor(ask);
    if (provider == null) return;
    _asked = ask;
    _whole = false;
    final stream = provider.resolve(createLocalImageConfiguration(context));
    if (stream.key == _stream?.key) return;
    _stopStream();
    _stream = stream;
    _frames = 0;
    _inSight = true;
    _listen();
    _watch();
  }

  void _listen() {
    if (_listening || _stream == null) return;
    _listening = true;
    _stream!.addListener(_listener);
    _resting?.dispose();
    _resting = null;
  }

  /// Stops an animation without losing where it was.
  void _rest() {
    if (!_listening) return;
    _listening = false;
    _resting = _stream!.completer?.keepAlive();
    _stream!.removeListener(_listener);
  }

  void _stopStream() {
    if (_listening) _stream?.removeListener(_listener);
    _listening = false;
    _stream = null;
    _resting?.dispose();
    _resting = null;
  }

  void _handleFrame(ImageInfo info, bool synchronousCall) {
    if (!mounted) return info.dispose();
    final ask = _asked;
    final completer = _stream?.completer;
    final full = completer == null ? null : fullPictureSize(completer);
    // Without the engine's word: a decode held back has one side as long as what was asked, or longer.
    _whole = full != null
        ? info.image.width >= full.width
        : ask != null &&
              info.image.width < ask.width! &&
              info.image.height < ask.height!;
    _image?.dispose();
    setState(() {
      _image = info;
      _scale = full == null
          ? info.scale
          : info.scale * info.image.width / full.width;
    });
    _frames++;
    if (!widget.animate || _still) {
      _stopStream();
    } else if (!_ticking) {
      _rest();
    } else if (_frames == 2) {
      _watch();
    }
  }

  void _handleError(Object error, StackTrace? stackTrace) {
    if (!mounted) return;
    _stopStream();
    // The last good frame stays.
    if (_image != null) return;
    // Whoever asks next asks anew.
    _want?.fetch.forget();
    // What another's provider throws may be its load; what ours throws is the decode.
    final ours =
        widget._kind != _SourceKind.provider ||
        readsPictureBytes(widget._provider!);
    final failure = error is PictureFailureException
        ? error.failure
        : PictureFailure(
            kind: ours
                ? PictureFailureKind.unreadable
                : PictureFailureKind.loadFailed,
          );
    final element =
        (debugPictureElement || kIsWeb && failure.corsBlocked) &&
        widget._webMode == PictureWebMode.elementFallback &&
        widget._fetch == null &&
        (widget._headers?.isEmpty ?? true);
    setState(() {
      if (element) {
        _element = true;
      } else {
        _failure = failure;
      }
    });
  }

  /// caney's own drawing: read out as [said], or not at all.
  Widget _ours(Widget child, {String? said, bool image = true}) {
    if (widget.label?.isEmpty ?? true) return ExcludeSemantics(child: child);
    return Semantics(
      container: true,
      image: image,
      label: said ?? widget.label,
      excludeSemantics: true,
      child: child,
    );
  }

  /// The app's own widget, which keeps what it says and does.
  Widget _theirs(Widget child) {
    if (widget.label?.isEmpty ?? true) return child;
    return Semantics(container: true, label: widget.label, child: child);
  }

  Widget _ground([Widget? child]) => DecoratedBox(
    decoration: BoxDecoration(color: LookTokens.of(context).surface),
    child: SizedBox.expand(child: child),
  );

  /// [picture] on its plate, which is drawn once the picture is [there]. The same widgets with a plate and without, so
  /// that an element is not made again.
  Widget _plated(Widget picture, {bool there = true}) {
    final plate = widget.plate;
    return DecoratedBox(
      decoration: there && plate != null ? plate : const BoxDecoration(),
      child: Padding(
        padding: plate == null ? EdgeInsets.zero : widget.platePadding,
        child: picture,
      ),
    );
  }

  Widget _waiting() {
    final own = widget.loading;
    return own == null ? _ours(_ground()) : _theirs(own);
  }

  Widget _content() {
    if (!_hasSource) {
      final own = widget.empty;
      return own == null ? _ours(_ground()) : _theirs(own);
    }
    final failure = _failure;
    if (failure != null) {
      final own = widget.failed;
      if (own != null) return _theirs(own(context, failure));
      return _ours(
        _ground(
          // As large as the box allows, to 32.
          Padding(
            padding: const EdgeInsets.all(4),
            child: FittedBox(
              fit: BoxFit.scaleDown,
              child: Icon(
                Icons.broken_image_outlined,
                size: 32,
                color: LookTokens.of(context).muted,
              ),
            ),
          ),
        ),
        said: '${widget.label}: ${failure.message(context)}',
        image: false,
      );
    }
    if (_element) {
      final stack = Stack(
        fit: StackFit.expand,
        children: [
          if (!_elementShown)
            widget.loading ?? ExcludeSemantics(child: _ground()),
          ExcludeSemantics(
            key: const ValueKey('element'),
            child: _plated(
              there: _elementShown,
              buildWebPictureElement(
                address: _parsed!.uri.toString(),
                box: widget.plate == null
                    ? _box
                    : widget.platePadding
                          .resolve(Directionality.maybeOf(context))
                          .deflateSize(_box),
                fit: widget.fit,
                alignment: widget.alignment,
                matchTextDirection: widget.matchTextDirection,
                limits: widget.limits,
                onLoaded: () {
                  if (mounted && !_elementShown) {
                    setState(() => _elementShown = true);
                  }
                },
                onFailed: (failure) {
                  if (!mounted) return;
                  setState(() {
                    _element = false;
                    _failure = failure;
                  });
                },
              ),
            ),
          ),
        ],
      );
      // Read once, whether the app's own `loading` is there or not.
      final label = widget.label;
      return label == null || label.isEmpty
          ? stack
          : Semantics(container: true, image: true, label: label, child: stack);
    }
    final info = _image;
    if (info == null) return _waiting();
    return _ours(
      _plated(
        RawImage(
          image: info.image,
          scale: _scale,
          fit: widget.fit,
          alignment: widget.alignment,
          matchTextDirection: widget.matchTextDirection,
          filterQuality: widget.filterQuality,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => PictureBox(
    width: widget.width,
    height: widget.height,
    onSize: _sized,
    child: _content(),
  );
}
