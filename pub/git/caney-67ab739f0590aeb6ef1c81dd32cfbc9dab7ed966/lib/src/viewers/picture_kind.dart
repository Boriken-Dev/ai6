// A picture as a FileView shows it: fitted or at its own size, zoomed and moved.
import 'dart:math' as math;

import 'package:caney_core/measures.dart';
import 'package:caney_core/text.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../appearance/words.dart';
import '../look/look_tokens.dart';
import '../pictures/header.dart';
import '../pictures/limits.dart';
import '../pictures/picture.dart';
import '../shell/empty_state.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'file.dart';

/// Whether [file] is a picture that can be decoded from its bytes.
bool isPicture(ViewedFile file) =>
    file.bytes != null &&
    file.type.startsWith('image/') &&
    file.type != 'image/svg+xml';

/// The most a picture is enlarged: screen pixels to one of its own.
const _most = 16.0;

/// Whether a JPEG says it lies on its side, so that its width is drawn as its height.
bool _onItsSide(Uint8List b) {
  if (b.length < 4 || b[0] != 0xff || b[1] != 0xd8) return false;
  var at = 2;
  while (at + 4 <= b.length && b[at] == 0xff && b[at + 1] != 0xda) {
    final size = b[at + 2] << 8 | b[at + 3];
    final tiff = at + 10;
    if (b[at + 1] == 0xe1 &&
        tiff + 8 <= b.length &&
        String.fromCharCodes(b, at + 4, at + 8) == 'Exif') {
      final little = b[tiff] == 0x49;
      int short(int i) => i + 2 > b.length
          ? 0
          : little
          ? b[i] | b[i + 1] << 8
          : b[i] << 8 | b[i + 1];
      int long(int i) => little
          ? short(i) | short(i + 2) << 16
          : short(i) << 16 | short(i + 2);
      final list = tiff + long(tiff + 4);
      for (var i = 0; i < short(list); i++) {
        final entry = list + 2 + i * 12;
        if (entry + 12 > b.length) break;
        if (short(entry) == 0x0112) {
          final turned = short(entry + 8);
          return turned >= 5 && turned <= 8;
        }
      }
      return false;
    }
    at += 2 + size;
  }
  return false;
}

/// The picture of [file], in the room it is given.
class PictureKindView extends StatefulWidget {
  const PictureKindView({
    super.key,
    required this.file,
    required this.tools,
    required this.actions,
  });

  final ViewedFile file;
  final ValueNotifier<List<Widget>> tools;
  final List<ShellMenuItem> actions;

  @override
  State<PictureKindView> createState() => _PictureKindViewState();
}

class _PictureKindViewState extends State<PictureKindView> {
  final _node = FocusNode(debugLabel: 'picture');

  /// Screen pixels to one of the picture's, or null while it is fitted.
  final _zoom = ValueNotifier<double?>(null);

  /// The place of the picture, as a part of it, that is in the middle of the room.
  var _middle = const Offset(.5, .5);

  /// The picture's size in pixels, or null where it is refused.
  Size? _size;

  Size _room = Size.zero;
  var _ratio = 1.0;
  var _startScale = 1.0;

  @override
  void initState() {
    super.initState();
    _size = _read();
    _zoom.addListener(_drawAgain);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _size != null) _offer();
    });
  }

  @override
  void didUpdateWidget(PictureKindView old) {
    super.didUpdateWidget(old);
    if (!identical(old.file.bytes, widget.file.bytes)) _size = _read();
  }

  @override
  void dispose() {
    _zoom.dispose();
    _node.dispose();
    super.dispose();
  }

  void _drawAgain() => setState(() {});

  Size? _read() {
    final bytes = widget.file.bytes!;
    const limits = PictureLimits();
    final header = inspectPictureHeader(bytes);
    if (header == null ||
        bytes.length > limits.maxBytes ||
        header.width > limits.maxWidth ||
        header.height > limits.maxHeight ||
        header.width * header.height > limits.maxPixels) {
      return null;
    }
    final size = Size(header.width.toDouble(), header.height.toDouble());
    return _onItsSide(bytes) ? size.flipped : size;
  }

  // Where it is.

  /// Its size on the screen at one of its pixels to one of the screen's.
  Size get _natural => _size! / _ratio;

  double get _fit => _room.isEmpty
      ? 1
      : math.min(
          1,
          math.min(
            _room.width / _natural.width,
            _room.height / _natural.height,
          ),
        );

  double get _scale => _zoom.value ?? _fit;

  /// Where the top left of the picture is in the room, at [scale].
  Offset _corner(double scale) {
    final size = _natural * scale;
    double along(double room, double size, double middle) => size <= room
        ? (room - size) / 2
        : (room / 2 - middle * size).clamp(room - size, 0);
    return Offset(
      along(_room.width, size.width, _middle.dx),
      along(_room.height, size.height, _middle.dy),
    );
  }

  /// Zooms to [scale], holding what is under [at] where it is.
  void _zoomTo(double scale, [Offset? at]) {
    final to = scale.clamp(_fit, math.max(_most, _fit)).toDouble();
    final held = at ?? _room.center(Offset.zero);
    final size = _natural * _scale;
    final part = held - _corner(_scale);
    final next = _natural * to;
    _middle = Offset(
      (_room.width / 2 - held.dx + part.dx / size.width * next.width) /
          next.width,
      (_room.height / 2 - held.dy + part.dy / size.height * next.height) /
          next.height,
    );
    final value = to <= _fit + 1e-9 ? null : to;
    if (value == _zoom.value) {
      setState(() {});
    } else {
      _zoom.value = value;
    }
  }

  void _toFit() {
    _middle = const Offset(.5, .5);
    _zoom.value = null;
    setState(() {});
  }

  /// Moves the picture by [by]; false where it cannot go that way.
  bool _move(Offset by) {
    final size = _natural * _scale;
    final from = _corner(_scale);
    _middle = Offset(
      (_room.width / 2 - from.dx - by.dx) / size.width,
      (_room.height / 2 - from.dy - by.dy) / size.height,
    );
    final to = _corner(_scale);
    _middle = Offset(
      (_room.width / 2 - to.dx) / size.width,
      (_room.height / 2 - to.dy) / size.height,
    );
    if ((to - from).distance < .5) return false;
    setState(() {});
    return true;
  }

  void _toggle([Offset? at]) => _zoom.value == null ? _zoomTo(1, at) : _toFit();

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final step = _room.shortestSide / 5;
    final move = switch (key) {
      LogicalKeyboardKey.arrowLeft => Offset(step, 0),
      LogicalKeyboardKey.arrowRight => Offset(-step, 0),
      LogicalKeyboardKey.arrowUp => Offset(0, step),
      LogicalKeyboardKey.arrowDown => Offset(0, -step),
      _ => null,
    };
    // At an edge the arrow goes on to what is beside the picture.
    if (move != null) {
      return _move(move) ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    switch (event.character) {
      case '+' || '=':
        _zoomTo(_scale * 1.25);
      case '-':
        _zoomTo(_scale / 1.25);
      case '0':
        _toFit();
      case '1':
        _zoomTo(1);
      default:
        if (!isOk(key)) return KeyEventResult.ignored;
        _toggle();
    }
    return KeyEventResult.handled;
  }

  void _wheel(PointerSignalEvent event) {
    if (event is! PointerScrollEvent) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (event) {
      final scroll = event as PointerScrollEvent;
      _zoomTo(
        _scale * math.exp(-scroll.scrollDelta.dy / 400),
        scroll.localPosition,
      );
    });
  }

  void _offer() {
    Widget button(
      IconData icon,
      String Function(ShellWords words) tooltip,
      VoidCallback onPressed, {
      bool Function()? selected,
    }) => ValueListenableBuilder(
      valueListenable: _zoom,
      builder: (context, _, _) => ToolButton(
        icon: icon,
        tooltip: tooltip(ShellWords.of(context)),
        selected: selected?.call(),
        onPressed: onPressed,
      ),
    );
    widget.tools.value = [
      button(
        Icons.zoom_out,
        (words) => words.viewZoomOut,
        () => _zoomTo(_scale / 1.25),
      ),
      button(
        Icons.zoom_in,
        (words) => words.viewZoomIn,
        () => _zoomTo(_scale * 1.25),
      ),
      button(
        Icons.fit_screen,
        (words) => words.viewZoomFit,
        _toFit,
        selected: () => _zoom.value == null,
      ),
      button(
        Icons.crop_original,
        (words) => words.viewZoomActual,
        () => _zoomTo(1),
        selected: () => _scale == 1,
      ),
    ];
  }

  Widget _picture(BoxFit fit) => AppPicture.bytes(
    widget.file.bytes,
    fit: fit,
    label: oneLine(widget.file.name, keepEnd: true),
    failed: (context, failure) => EmptyState(
      icon: Icons.broken_image_outlined,
      title: failure.message(context),
      actions: [
        for (final action in widget.actions)
          OutlinedButton(
            onPressed: action.onPressed,
            child: Text(action.label),
          ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final size = _size;
    // Refused by its header: the picture itself says why, over the whole room.
    if (size == null) return _picture(BoxFit.contain);
    final look = LookTokens.of(context);
    final words = AppWords.of(context);
    _ratio = MediaQuery.devicePixelRatioOf(context);
    return Column(
      children: [
        Expanded(
          child: ListenableBuilder(
            listenable: _node,
            builder: (context, child) => FocusRing(
              radius: BorderRadius.zero,
              shown: _node.hasPrimaryFocus && byArrows(context),
              child: child!,
            ),
            child: Focus(
              focusNode: _node,
              autofocus: byArrows(context),
              onKeyEvent: _key,
              child: LayoutBuilder(
                builder: (context, constraints) {
                  _room = constraints.biggest;
                  final corner = _corner(_scale);
                  final shown = _natural * _scale;
                  return Listener(
                    onPointerSignal: _wheel,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      excludeFromSemantics: true,
                      onTap: _node.requestFocus,
                      onDoubleTapDown: (at) => _toggle(at.localPosition),
                      onDoubleTap: () {},
                      onScaleStart: (_) {
                        _node.requestFocus();
                        _startScale = _scale;
                      },
                      onScaleUpdate: (update) {
                        if (update.scale != 1) {
                          _zoomTo(
                            _startScale * update.scale,
                            update.localFocalPoint,
                          );
                        }
                        _move(update.focalPointDelta);
                      },
                      child: ClipRect(
                        child: Stack(
                          children: [
                            const SizedBox.expand(),
                            Positioned(
                              left: corner.dx,
                              top: corner.dy,
                              width: shown.width,
                              height: shown.height,
                              child: _picture(BoxFit.contain),
                            ),
                          ],
                        ),
                      ),
                    ),
                  );
                },
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Text(
            '${size.width.round()} × ${size.height.round()}  ·  '
            '${words.byteSize(widget.file.size ?? widget.file.read)}',
            textDirection: TextDirection.ltr,
            style: TextStyle(color: look.muted, fontSize: 12),
          ),
        ),
      ],
    );
  }
}
