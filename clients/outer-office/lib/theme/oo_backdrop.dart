import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:caney/sign_in.dart' show recolourSvg;
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show rootBundle;
import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

import 'oo_tokens.dart';

/// The drawing every theme's wallpaper is, and its label's text as outlines.
const ooWallpaperAsset = 'assets/backdrops/wallpaper.svg';
const ooWallpaperLabelAsset = 'assets/backdrops/wallpaper-label.svg';

/// The size the label's outlines are drawn in.
const _labelText = Size(229, 21);

/// The size the wallpaper is drawn in.
const _drawingSize = Size(1920, 1080);

/// The most pixels the wallpaper's picture has, four bytes each: a window of 5120 x 2880.
const ooWallpaperMaxPixels = 5120 * 2880;

/// How long a window that outgrew the picture stands still before it is made again.
const ooWallpaperSettle = Duration(milliseconds: 300);

/// The colours the drawings are made in, each with the colour [wallpaper] paints in its place.
Map<String, Color> ooWallpaperColours(OoWallpaper wallpaper) => {
  '#a00001': wallpaper.centre,
  '#a00002': wallpaper.middle,
  '#a00003': wallpaper.edge,
  '#a00004': wallpaper.grid,
  '#a00005': wallpaper.circle,
  '#a00006': wallpaper.line,
  '#a00007': wallpaper.ring,
  '#a00008': wallpaper.dot,
  '#a00009': wallpaper.label,
};

/// The drawings already loaded: a page opened later paints at once.
final _loaded = <String, String>{};

/// The wallpaper's drawing in [colours] as a picture of [width] by [height] pixels.
@immutable
class OoWallpaperPicture extends ImageProvider<OoWallpaperPicture> {
  const OoWallpaperPicture(this.colours, this.width, this.height);

  final Map<String, Color> colours;
  final int width;
  final int height;

  @override
  Future<OoWallpaperPicture> obtainKey(ImageConfiguration configuration) =>
      SynchronousFuture(this);

  @override
  ImageStreamCompleter loadImage(
    OoWallpaperPicture key,
    ImageDecoderCallback decode,
  ) => OneFrameImageStreamCompleter(key._draw());

  Future<ImageInfo> _draw() async {
    final svg = _loaded[ooWallpaperAsset] ??= await rootBundle.loadString(
      ooWallpaperAsset,
    );
    final drawing = await vg.loadPicture(
      SvgStringLoader(recolourSvg(svg, colours)),
      null,
    );
    final recorder = ui.PictureRecorder();
    Canvas(recorder)
      ..scale(width / drawing.size.width, height / drawing.size.height)
      ..drawPicture(drawing.picture);
    final scaled = recorder.endRecording();
    try {
      return ImageInfo(image: await scaled.toImage(width, height));
    } finally {
      scaled.dispose();
      drawing.picture.dispose();
    }
  }

  @override
  bool operator ==(Object other) =>
      other is OoWallpaperPicture &&
      other.width == width &&
      other.height == height &&
      mapEquals(other.colours, colours);

  @override
  int get hashCode =>
      Object.hash(width, height, Object.hashAll(colours.values));
}

/// The one picture of a wallpaper at a pixel density, shared by every place that paints it.
class _Held extends ChangeNotifier {
  _Held(this.colours);

  final Map<String, Color> colours;

  /// What the places paint: the last picture that was drawn, or the first while it is drawn.
  OoWallpaperPicture? picture;

  /// The scale of the newest picture asked for, against the drawing's own size.
  double _scale = 0;

  /// The places that paint it.
  int users = 0;

  /// Whether a window that needs [scale] has outgrown what there is.
  bool outgrown(double scale) => scale > _scale;

  /// Draws the picture at [scale] for a window of [pixels]; the one before stays until this
  /// one can be painted.
  void make(double scale, Size pixels) {
    if (!outgrown(scale)) return;
    _scale = scale;
    // As even or odd as the window, so that centring it there moves it by whole pixels and
    // it stays sharp.
    int side(double drawn, double window) {
      final whole = (drawn * scale - 1e-6).ceil();
      return whole + (whole - window.round()).abs() % 2;
    }

    final next = OoWallpaperPicture(
      colours,
      side(_drawingSize.width, pixels.width),
      side(_drawingSize.height, pixels.height),
    );
    if (picture == null) {
      picture = next;
      return;
    }
    if (picture == next) return;
    final stream = next.resolve(ImageConfiguration.empty);
    late final ImageStreamListener listener;
    listener = ImageStreamListener(
      (image, synchronous) {
        image.dispose();
        stream.removeListener(listener);
        // A larger one was asked for meanwhile, or nothing wants this any more.
        if (_scale != scale || !_pictures.containsValue(this)) {
          _evict(next);
          return;
        }
        final old = picture!;
        picture = next;
        notifyListeners();
        _evict(old);
      },
      onError: (_, _) {
        stream.removeListener(listener);
        _evict(next);
      },
    );
    stream.addListener(listener);
  }

  /// If the image cache dropped a picture nothing paints, the next is made for its window.
  void forgetIfGone() {
    final held = picture;
    if (users > 0 || held == null) return;
    if (PaintingBinding.instance.imageCache.containsKey(held)) return;
    picture = null;
    _scale = 0;
  }
}

/// The pictures in use or used last, by colours and pixel density.
final _pictures = <String, _Held>{};

void _evict(OoWallpaperPicture picture) =>
    PaintingBinding.instance.imageCache.evict(picture);

void _drop(String key) {
  final picture = _pictures.remove(key)?.picture;
  if (picture != null) _evict(picture);
}

/// Builds with the picture of the theme's wallpaper, or with null when the theme has none, it
/// is turned off, or high contrast is on.
///
/// The drawing is made into a picture large enough for the window, which is scaled while the
/// window changes size. It is made again only when the window has outgrown it and has stood
/// still for [ooWallpaperSettle].
class OoWallpaperBuilder extends StatefulWidget {
  const OoWallpaperBuilder({
    required this.tokens,
    required this.builder,
    super.key,
  });

  final OoTokens tokens;
  final Widget Function(BuildContext context, ImageProvider? picture) builder;

  @override
  State<OoWallpaperBuilder> createState() => _OoWallpaperBuilderState();
}

class _OoWallpaperBuilderState extends State<OoWallpaperBuilder> {
  String? _key;
  _Held? _held;
  Timer? _settle;

  /// The window's size when last looked at.
  Size _window = Size.zero;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _follow();
  }

  @override
  void didUpdateWidget(OoWallpaperBuilder old) {
    super.didUpdateWidget(old);
    _follow();
  }

  @override
  void dispose() {
    _leave();
    super.dispose();
  }

  void _follow() {
    final tokens = widget.tokens;
    final wallpaper = tokens.decorated ? tokens.backdrop : null;
    if (wallpaper == null) {
      // Left out: the picture goes too, once no other place paints it.
      final key = _key;
      _leave();
      if (key != null && _pictures[key]?.users == 0) _drop(key);
      return;
    }
    final size = MediaQuery.sizeOf(context);
    final density = MediaQuery.devicePixelRatioOf(context);
    final colours = ooWallpaperColours(wallpaper);
    final key = '${colours.values.map((c) => c.toARGB32()).join(' ')} $density';
    final changed = key != _key;
    if (changed) {
      _leave();
      final held = _pictures.putIfAbsent(key, () => _Held(colours))
        ..forgetIfGone();
      held
        ..users += 1
        ..addListener(_repaint);
      _key = key;
      _held = held;
      // Another theme's or density's picture that nothing paints is freed.
      for (final other in _pictures.keys.toList()) {
        if (other != key && _pictures[other]!.users == 0) _drop(other);
      }
    }
    // Enough to cover the window, within the bound on the picture's memory.
    final pixels = size * density;
    final needed = math.min(
      math.max(
        pixels.width / _drawingSize.width,
        pixels.height / _drawingSize.height,
      ),
      math.sqrt(
        ooWallpaperMaxPixels / (_drawingSize.width * _drawingSize.height),
      ),
    );
    // Every new size, whether or not it needs more, starts the wait again.
    if (!changed && size == _window) return;
    _window = size;
    _settle?.cancel();
    final held = _held!;
    if (needed <= 0 || !held.outgrown(needed)) return;
    if (held.picture == null) {
      held.make(needed, pixels);
    } else {
      _settle = Timer(ooWallpaperSettle, () => held.make(needed, pixels));
    }
  }

  void _leave() {
    _settle?.cancel();
    _held
      ?..users -= 1
      ..removeListener(_repaint);
    _held = null;
    _key = null;
  }

  void _repaint() => setState(() {});

  @override
  Widget build(BuildContext context) => widget.builder(context, _held?.picture);
}

/// The drawing [asset] in [wallpaper]'s colours; nothing until it has loaded, or if it cannot,
/// and the page's own background shows.
class _Drawing extends StatefulWidget {
  const _Drawing(this.asset, this.colours, {required this.fit});

  final String asset;

  /// Each colour the drawing is made in, with the colour painted in its place.
  final Map<String, Color> colours;
  final BoxFit fit;

  @override
  State<_Drawing> createState() => _DrawingState();
}

class _DrawingState extends State<_Drawing> {
  @override
  void initState() {
    super.initState();
    if (_loaded.containsKey(widget.asset)) return;
    unawaited(
      rootBundle
          .loadString(widget.asset)
          .then((svg) {
            _loaded[widget.asset] = svg;
            if (mounted) setState(() {});
          })
          .catchError((Object _) {}),
    );
  }

  @override
  Widget build(BuildContext context) {
    final svg = _loaded[widget.asset];
    if (svg == null) return const SizedBox.shrink();
    return SvgPicture.string(
      recolourSvg(svg, widget.colours),
      fit: widget.fit,
      excludeFromSemantics: true,
    );
  }
}

/// The theme's wallpaper behind [child], which sits on a `surface` panel at
/// [ooArtPanelOpacity] so text over it keeps its contrast.
///
/// Only for the sign-in page, the Overview header and empty states: never behind tables,
/// terminals, Run pages, dialogs, green ink, briefings or the chat. Paints only the panel
/// when the theme has no wallpaper, it is turned off, or high contrast is on.
class OoBackdrop extends StatelessWidget {
  const OoBackdrop({
    required this.child,
    this.padding = const EdgeInsets.all(24),
    this.alignment,
    super.key,
  });

  final Widget child;

  /// Around the panel, where the wallpaper shows when there is one.
  final EdgeInsets padding;

  /// Where the panel sits at its own size; without one it fills the space it is given.
  final AlignmentGeometry? alignment;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final panel = DecoratedBox(
      decoration: BoxDecoration(
        color: tokens.surface.withValues(alpha: ooArtPanelOpacity),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: tokens.border),
      ),
      child: child,
    );
    final framed = Padding(
      padding: padding,
      child: alignment == null
          ? panel
          : Align(alignment: alignment!, child: panel),
    );
    return OoWallpaperBuilder(
      tokens: tokens,
      builder: (context, picture) {
        if (picture == null) return framed;
        return Stack(
          fit: StackFit.passthrough,
          children: [
            Positioned.fill(
              // The page above it may change every second.
              child: RepaintBoundary(
                child: Image(
                  image: picture,
                  fit: BoxFit.cover,
                  excludeFromSemantics: true,
                  gaplessPlayback: true,
                  errorBuilder: (_, _, _) => const SizedBox.shrink(),
                ),
              ),
            ),
            framed,
          ],
        );
      },
    );
  }
}

/// The wallpaper's label, its text as outlines in the theme's text colour, for
/// `SignInBackground.label`: caney draws it on a panel of the theme's surface.
Widget ooWallpaperLabel(OoWallpaper wallpaper) => Builder(
  builder: (context) => SizedBox.fromSize(
    key: const ValueKey('wallpaper-label'),
    size: _labelText,
    child: _Drawing(ooWallpaperLabelAsset, {
      ...ooWallpaperColours(wallpaper),
      '#a00009': Theme.of(context).colorScheme.onSurface,
    }, fit: BoxFit.contain),
  ),
);
