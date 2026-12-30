import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../text_marks.dart';
import 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';

/// A picture for the pointer: [width] by [height] pixels of four bytes, red, green, blue and alpha, the colours not multiplied by
/// the alpha.
///
/// The system's own pointer made from it is kept with the object, so keep the object of a picture that comes again. Its bytes are
/// not copied: leave them as they are.
final class PointerPicture {
  PointerPicture(
    this.rgba, {
    required this.width,
    required this.height,
    this.hotSpot = Offset.zero,
    this.scale = 1,
  }) {
    if (width <= 0 || height <= 0 || rgba.length != width * height * 4) {
      throw ArgumentError('${rgba.length} bytes for $width by $height pixels');
    }
    if (!(scale > 0 && scale.isFinite)) {
      throw ArgumentError.value(scale, 'scale');
    }
  }

  final Uint8List rgba;
  final int width;
  final int height;

  /// The point of the picture that is where the pointer is, in the picture's pixels.
  final Offset hotSpot;

  /// How many of the picture's pixels make one logical pixel.
  final double scale;

  /// The size shown, in logical pixels.
  Size get size => Size(width / scale, height / scale);

  /// The picture at [ratio] device pixels to a logical one: its size, and its bytes in the same form.
  (int width, int height, Uint8List rgba) at(double ratio) {
    final by = ratio / scale;
    final w = (width * by).round().clamp(1, 4096);
    final h = (height * by).round().clamp(1, 4096);
    if (w == width && h == height) return (w, h, rgba);
    final out = Uint8List(w * h * 4);
    for (var y = 0; y < h; y++) {
      for (var x = 0; x < w; x++) {
        _average(
          Rect.fromLTRB(
            x * width / w,
            y * height / h,
            (x + 1) * width / w,
            (y + 1) * height / h,
          ),
          out,
          (y * w + x) * 4,
        );
      }
    }
    return (w, h, out);
  }

  // The mean of the pixels in [box], each by the part of it that is inside, its colour by its alpha too.
  void _average(Rect box, Uint8List out, int at) {
    var r = 0.0, g = 0.0, b = 0.0, a = 0.0;
    for (var y = box.top.floor(); y < box.bottom && y < height; y++) {
      for (var x = box.left.floor(); x < box.right && x < width; x++) {
        final part = box.intersect(
          Rect.fromLTWH(x.toDouble(), y.toDouble(), 1, 1),
        );
        final from = (y * width + x) * 4;
        final weight = part.width * part.height * rgba[from + 3];
        r += rgba[from] * weight;
        g += rgba[from + 1] * weight;
        b += rgba[from + 2] * weight;
        a += weight;
      }
    }
    if (a <= 0) return;
    out[at] = (r / a).round();
    out[at + 1] = (g / a).round();
    out[at + 2] = (b / a).round();
    out[at + 3] = (a / (box.width * box.height)).round().clamp(0, 255);
  }
}

/// [rgba] with its colours multiplied by the alpha, as an engine's or a drawing library's pictures are.
Uint8List premultiplied(Uint8List rgba) {
  final out = Uint8List(rgba.length);
  for (var at = 0; at < rgba.length; at += 4) {
    final alpha = rgba[at + 3];
    for (var each = 0; each < 3; each++) {
      out[at + each] = (rgba[at + each] * alpha + 127) ~/ 255;
    }
    out[at + 3] = alpha;
  }
  return out;
}

/// How a system makes a pointer of its own from a picture.
abstract interface class PictureCalls {
  /// How many device pixels a logical one is for the pointer over the view [viewId]; null where a picture cannot be shown there.
  double? scaleOf(int viewId);

  /// The system's pointer for [picture] at [scale]; null when it takes no such picture.
  Object? make(PointerPicture picture, double scale);

  /// Shows [pointer], one of [make]'s, over the view [viewId], where the system's pointer is now.
  void show(Object pointer, int viewId);

  void free(Object pointer);
}

typedef _Key = ({PointerPicture picture, double scale});

/// The system's pointers of the pictures shown last.
final class PictureCursors {
  PictureCursors(this.calls, {this.kept = 32});

  final PictureCalls calls;

  /// How many are kept; past it, the one not asked for the longest is freed.
  final int kept;
  final _made = <_Key, Object>{};
  _Key? _shown;

  /// The cursor of [picture] over the view [viewId]; null where the system cannot, and the picture is drawn instead.
  MouseCursor? cursorOf(PointerPicture picture, int viewId) {
    final scale = calls.scaleOf(viewId);
    if (scale == null) return null;
    final key = (picture: picture, scale: scale);
    return _pointer(key) == null ? null : _PictureCursor(this, key, viewId);
  }

  Object? _pointer(_Key key) {
    final pointer = _made.remove(key) ?? calls.make(key.picture, key.scale);
    if (pointer == null) return null;
    _made[key] = pointer;
    if (_made.length > kept) {
      final oldest = _made.keys.firstWhere((each) => each != _shown);
      calls.free(_made.remove(oldest)!);
    }
    return pointer;
  }

  void _show(_Key key, int viewId) {
    final pointer = _pointer(key);
    if (pointer == null) return;
    _shown = key;
    calls.show(pointer, viewId);
  }
}

@immutable
final class _PictureCursor extends MouseCursor {
  const _PictureCursor(this._cursors, this._key, this._view);

  final PictureCursors _cursors;
  final _Key _key;
  final int _view;

  @override
  MouseCursorSession createSession(int device) => _PictureSession(this, device);

  @override
  String get debugDescription => 'PointerPicture';

  @override
  bool operator ==(Object other) =>
      other is _PictureCursor && other._key == _key && other._view == _view;

  @override
  int get hashCode => Object.hash(_key, _view);
}

final class _PictureSession extends MouseCursorSession {
  _PictureSession(_PictureCursor super.cursor, super.device);

  @override
  Future<void> activate() async {
    final cursor = this.cursor as _PictureCursor;
    cursor._cursors._show(cursor._key, cursor._view);
  }

  @override
  void dispose() {}
}

/// This system's pointers; null where it has none of its own and the picture is drawn. Replaced in caney's tests.
PictureCursors? pictureCursors = createPictureCursors();

/// [picture] as the pointer over [child], in place of the system's; with null, the pointer is what it is without this widget.
class PointerPictureArea extends StatefulWidget {
  const PointerPictureArea({
    super.key,
    required this.picture,
    required this.child,
  });

  final PointerPicture? picture;
  final Widget child;

  @override
  State<PointerPictureArea> createState() => _PointerPictureAreaState();
}

class _PointerPictureAreaState extends State<PointerPictureArea> {
  final _at = ValueNotifier<Offset?>(null);
  PointerPicture? _asked;
  (PointerPicture, ui.Image)? _drawn;

  // The picture before stays until the next one is decoded.
  Future<void> _draw(PointerPicture picture) async {
    if (identical(_asked, picture)) return;
    _asked = picture;
    final decoded = Completer<ui.Image>();
    ui.decodeImageFromPixels(
      premultiplied(picture.rgba),
      picture.width,
      picture.height,
      ui.PixelFormat.rgba8888,
      decoded.complete,
    );
    final image = await decoded.future;
    if (!mounted || !identical(_asked, picture)) return image.dispose();
    setState(() {
      _drawn?.$2.dispose();
      _drawn = (picture, image);
    });
  }

  void _move(PointerEvent event) {
    if (event.kind == ui.PointerDeviceKind.mouse) {
      _at.value = event.localPosition;
    }
  }

  @override
  void dispose() {
    _drawn?.$2.dispose();
    _at.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) {
    final picture = widget.picture;
    // Read so that a window moved to a screen of another scale is built again.
    MediaQuery.maybeDevicePixelRatioOf(context);
    final cursor = picture == null
        ? MouseCursor.defer
        : pictureCursors?.cursorOf(picture, View.of(context).viewId);
    if (cursor == null) unawaited(_draw(picture!));
    return MouseRegion(
      cursor: cursor ?? SystemMouseCursors.none,
      onEnter: _move,
      onHover: _move,
      onExit: (_) => _at.value = null,
      child: Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown: _move,
        onPointerMove: _move,
        child: CustomPaint(
          foregroundPainter: switch (_drawn) {
            (final picture, final image) when cursor == null => _PicturePainter(
              picture,
              image,
              _at,
            ),
            _ => null,
          },
          child: widget.child,
        ),
      ),
    );
  }
}

final class _PicturePainter extends CustomPainter {
  _PicturePainter(this.picture, this.image, this.at) : super(repaint: at);

  final PointerPicture picture;
  final ui.Image image;
  final ValueNotifier<Offset?> at;

  @override
  void paint(Canvas canvas, Size size) {
    final at = this.at.value;
    if (at == null) return;
    canvas.drawImageRect(
      image,
      Offset.zero & Size(image.width.toDouble(), image.height.toDouble()),
      (at - picture.hotSpot / picture.scale) & picture.size,
      Paint()..filterQuality = FilterQuality.medium,
    );
  }

  @override
  bool shouldRepaint(_PicturePainter old) => old.image != image;

  @override
  bool? hitTest(Offset position) => false;
}
